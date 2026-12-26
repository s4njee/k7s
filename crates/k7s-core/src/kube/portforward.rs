//! Port-forwarding a pod port to a local TCP listener (B6), and resolving a
//! Service down to one of its pods so Services can be forwarded too (B16).
//!
//! A forward binds `127.0.0.1:0` (an OS-assigned local port) and, for each
//! incoming local connection, opens a fresh `portforward` to the pod and pumps
//! bytes bidirectionally. Per-connection tasks live in a JoinSet owned by the
//! accept loop, so aborting the forward (on stop / disconnect) tears down every
//! connection with it.
//!
//! Kubernetes has no "forward to a Service" primitive — `kubectl port-forward
//! svc/x` also just picks a backing pod — so [`resolve_service`] does that pick
//! here and everything downstream is the plain pod path.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::error::{AppError, AppResult};
use super::manager::ForwardDto;
use super::{objects, Cid, ClientManager};
use k8s_openapi::api::core::v1::{Pod, Service};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use kube::api::ListParams;
use kube::{Api, Client};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

static FORWARD_SEQ: AtomicU64 = AtomicU64::new(1);

/// Resolve, bind, and register a user-requested loopback listener with the cluster.
pub async fn start(
    manager: Arc<ClientManager>,
    cid: Cid,
    namespace: String,
    name: String,
    service: bool,
    requested_port: u16,
    local_port: Option<u16>,
) -> AppResult<ForwardDto> {
    if requested_port == 0 {
        return Err(AppError::Other("The remote port must be between 1 and 65535.".into()));
    }
    let client = objects::require_client(&manager, &cid).await?;
    let (pod, remote_port, service) = if service {
        let (pod, port) = resolve_service(client.clone(), &namespace, &name, requested_port).await?;
        (pod, port, Some(name))
    } else {
        ensure_pod(client.clone(), &namespace, &name).await?;
        (name, requested_port, None)
    };
    let (ready_tx, ready_rx) = oneshot::channel::<Result<u16, String>>();
    let (err_tx, mut err_rx) = mpsc::channel::<String>(8);
    let ns = namespace.clone();
    let pod_name = pod.clone();
    let task = tokio::spawn(async move {
        run_port_forward_on(client, ns, pod_name, remote_port, local_port, ready_tx, err_tx).await;
    });
    let local_port = ready_rx
        .await
        .map_err(|_| AppError::Other("port-forward task ended before binding".into()))?
        .map_err(AppError::Other)?;

    let label = service.as_deref().unwrap_or(&pod);
    let id = format!("pf-{}-{}", label, FORWARD_SEQ.fetch_add(1, Ordering::Relaxed));
    let service_port = (service.is_some() && requested_port != remote_port).then_some(requested_port);
    let dto = ForwardDto {
        id: id.clone(),
        cid: cid.clone(),
        namespace,
        pod,
        service,
        remote_port,
        service_port,
        local_port,
        error: None,
    };
    manager.add_forward(cid.clone(), dto.clone(), task).await;

    let relay_manager = manager.clone();
    let relay = tokio::spawn(async move {
        while let Some(error) = err_rx.recv().await {
            relay_manager.set_forward_error(&id, error).await;
        }
    });
    manager.push_task(cid, relay).await;
    Ok(dto)
}

/// Run a port-forward accept loop. Sends the bound local port (or an error) back
/// through `ready` once the listener is up, then serves connections until aborted.
///
/// `errors` reports per-connection failures (the pod died, connection refused) so
/// the UI can flag the forward: those happen long after `ready` has been answered,
/// and would otherwise be invisible — the local port keeps accepting either way.
pub async fn run_port_forward(
    client: Client,
    namespace: String,
    pod: String,
    remote_port: u16,
    ready: oneshot::Sender<Result<u16, String>>,
    errors: mpsc::Sender<String>,
) {
    // B89: a pinned local port (edit-local-port / presets); None = OS-assigned.
    run_port_forward_on(client, namespace, pod, remote_port, None, ready, errors).await;
}

/// The same accept loop with an explicit local port choice. Keeping this the
/// shared body means the old five-arg call sites (nodestats, examples) and the
/// new pinned-port path can't drift.
pub async fn run_port_forward_on(
    client: Client,
    namespace: String,
    pod: String,
    remote_port: u16,
    local_port: Option<u16>,
    ready: oneshot::Sender<Result<u16, String>>,
    errors: mpsc::Sender<String>,
) {
    let listener = match TcpListener::bind(("127.0.0.1", local_port.unwrap_or(0))).await {
        Ok(l) => l,
        Err(e) => {
            let _ = ready.send(Err(e.to_string()));
            return;
        }
    };
    let local_port = match listener.local_addr() {
        Ok(a) => a.port(),
        Err(e) => {
            let _ = ready.send(Err(e.to_string()));
            return;
        }
    };
    // Report success (with the chosen local port) before entering the accept loop.
    if ready.send(Ok(local_port)).is_err() {
        return; // caller went away
    }

    let api: Api<Pod> = Api::namespaced(client, &namespace);
    let mut conns = JoinSet::new();

    while let Ok((mut tcp, _)) = listener.accept().await {
        let api = api.clone();
        let pod = pod.clone();
        let errors = errors.clone();
        conns.spawn(async move {
            // One portforward stream per local connection.
            match api.portforward(&pod, &[remote_port]).await {
                Ok(mut pf) => match pf.take_stream(remote_port) {
                    // Pump until either side closes.
                    Some(mut upstream) => {
                        let _ = tokio::io::copy_bidirectional(&mut tcp, &mut upstream).await;
                    }
                    None => {
                        let _ = errors.try_send(format!("port {remote_port} not open on {pod}"));
                    }
                },
                Err(e) => {
                    // try_send, not send: never block the accept loop on a full
                    // error channel — one reported failure is enough to flag it.
                    let _ = errors.try_send(e.to_string());
                }
            }
        });
    }
}

/// Resolve a Service to a Ready backing pod and the container port to forward to.
///
/// `service_port` is the port as published by the Service; the returned port is
/// its `targetPort` on the pod, which is often different and may be *named* (in
/// which case it's looked up in the chosen pod's container ports).
pub async fn resolve_service(
    client: Client,
    namespace: &str,
    service: &str,
    service_port: u16,
) -> Result<(String, u16), AppError> {
    let svc_api: Api<Service> = Api::namespaced(client.clone(), namespace);
    let svc = svc_api
        .get_opt(service)
        .await
        .map_err(AppError::from)?
        .ok_or_else(|| AppError::NotFound(format!("service {service} not found")))?;
    let spec = svc
        .spec
        .ok_or_else(|| AppError::Other(format!("service {service} has no spec")))?;

    // Selector-less Services (ExternalName, or manually-managed Endpoints) have no
    // pods of their own to forward to.
    let selector = spec.selector.unwrap_or_default();
    if selector.is_empty() {
        return Err(AppError::Other(format!(
            "service {service} has no selector, so it has no pods to forward to"
        )));
    }

    // Find the requested port's spec to learn its targetPort.
    let ports = spec.ports.unwrap_or_default();
    let port_spec = ports
        .iter()
        .find(|p| p.port == i32::from(service_port))
        .ok_or_else(|| {
            let available: Vec<String> = ports.iter().map(|p| p.port.to_string()).collect();
            AppError::Other(format!(
                "service {service} has no port {service_port} (has: {})",
                if available.is_empty() { "none".into() } else { available.join(", ") }
            ))
        })?;

    // Pick a Ready pod: an unready pod would accept the forward and fail the traffic.
    let label_selector =
        selector.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(",");
    let pods: Api<Pod> = Api::namespaced(client, namespace);
    let list = pods
        .list(&ListParams::default().labels(&label_selector))
        .await
        .map_err(AppError::from)?;
    let pod = list
        .items
        .iter()
        .find(|p| is_ready(p))
        .ok_or_else(|| {
            AppError::NotFound(format!(
                "service {service} has no ready pods ({} matched its selector)",
                list.items.len()
            ))
        })?;
    let pod_name = pod.metadata.name.clone().unwrap_or_default();

    // targetPort defaults to the service port when unset; a named one is resolved
    // against the pod we just chose.
    let target = match &port_spec.target_port {
        None => service_port,
        Some(IntOrString::Int(n)) => u16::try_from(*n)
            .map_err(|_| AppError::Other(format!("invalid targetPort {n}")))?,
        Some(IntOrString::String(name)) => named_container_port(pod, name).ok_or_else(|| {
            AppError::Other(format!(
                "service {service} targets port \"{name}\", which pod {pod_name} does not declare"
            ))
        })?,
    };

    Ok((pod_name, target))
}

/// True when the pod's Ready condition is True.
fn is_ready(pod: &Pod) -> bool {
    pod.status
        .as_ref()
        .and_then(|s| s.conditions.as_ref())
        .map(|cs| cs.iter().any(|c| c.type_ == "Ready" && c.status == "True"))
        .unwrap_or(false)
}

/// Look up a named container port (e.g. targetPort: "http") in a pod's containers.
fn named_container_port(pod: &Pod, name: &str) -> Option<u16> {
    let spec = pod.spec.as_ref()?;
    for c in &spec.containers {
        for p in c.ports.iter().flatten() {
            if p.name.as_deref() == Some(name) {
                return u16::try_from(p.container_port).ok();
            }
        }
    }
    None
}

/// Ensure a pod exists (friendly error otherwise) before forwarding to it.
pub async fn ensure_pod(client: Client, namespace: &str, pod: &str) -> Result<(), AppError> {
    let api: Api<Pod> = Api::namespaced(client, namespace);
    match api.get_opt(pod).await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(AppError::NotFound(format!("pod {pod} not found"))),
        Err(e) => Err(AppError::from(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A pod with the given Ready condition and named container ports.
    fn pod(ready: bool, ports: &[(&str, i32)]) -> Pod {
        let ports: Vec<_> =
            ports.iter().map(|(n, p)| json!({ "name": n, "containerPort": p })).collect();
        serde_json::from_value(json!({
            "metadata": { "name": "p1", "namespace": "prod" },
            "spec": { "containers": [{ "name": "app", "ports": ports }] },
            "status": {
                "conditions": [
                    { "type": "Ready", "status": if ready { "True" } else { "False" } }
                ]
            },
        }))
        .unwrap()
    }

    /// Only pods whose Ready condition is True are forwardable: an unready pod
    /// would accept the connection and then fail the traffic.
    #[test]
    fn readiness_is_read_from_conditions() {
        assert!(is_ready(&pod(true, &[])));
        assert!(!is_ready(&pod(false, &[])));
    }

    /// A pod with no status at all (just scheduled) is not ready.
    #[test]
    fn pod_without_status_is_not_ready() {
        let p: Pod = serde_json::from_value(json!({ "metadata": { "name": "p" } })).unwrap();
        assert!(!is_ready(&p));
    }

    /// Named targetPorts resolve to the container port that declares the name.
    #[test]
    fn resolves_named_container_port() {
        let p = pod(true, &[("http", 8080), ("metrics", 9090)]);
        assert_eq!(named_container_port(&p, "metrics"), Some(9090));
        assert_eq!(named_container_port(&p, "http"), Some(8080));
    }

    /// An unknown port name resolves to nothing (caller turns this into an error
    /// naming the pod, rather than forwarding to a wrong port).
    #[test]
    fn unknown_port_name_is_none() {
        assert_eq!(named_container_port(&pod(true, &[("http", 8080)]), "grpc"), None);
    }

    /// Containers without declared ports don't panic the lookup.
    #[test]
    fn pod_without_ports_is_none() {
        assert_eq!(named_container_port(&pod(true, &[]), "http"), None);
    }
}
