//! Reading arbitrary objects by kind id: the kind → API resource table, the
//! dynamic API built on it, Secret redaction and Helm manifests. Shared by the
//! Tauri commands and the GPUI front end.

use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::Secret;
use kube::api::{Api, ApiResource, DynamicObject, ListParams};
use kube::core::GroupVersionKind;

use crate::error::{AppError, AppResult};
use crate::kube::{discovery, helm, ClientManager, Cid, ResourceKind};

/// Map a frontend kind id to its `ApiResource` and whether it is namespaced. The
/// kind id doubles as the resource plural, so we build the ApiResource directly
/// (avoiding fragile plural-guessing).
///
/// A custom (CRD-backed) kind id contains a slash ("group/plural", B15) and is
/// resolved from the kinds discovered on connect, so YAML/delete/events work on
/// CRDs through the same path as built-ins.
pub async fn resource_for(kind: &str, cid: &Cid, mgr: &ClientManager) -> AppResult<(ApiResource, bool)> {
    if kind.contains('/') {
        return match mgr.custom_kind(cid, kind).await {
            Some(ck) => Ok((ck.api_resource(), ck.namespaced)),
            None => Err(AppError::Other(format!("unknown custom kind: {kind}"))),
        };
    }
    if discovery::ADMISSION_POLICIES.iter().any(|(plural, _)| *plural == kind) {
        if let Some(resource) = mgr.admission_resource(cid, kind).await {
            return resource.map(|resource| (resource, false))
                .ok_or_else(|| AppError::NotFound(format!("{kind} is unsupported on this cluster")));
        }
    }
    let (group, version, k, namespaced) = builtin_gvk(kind)
        .ok_or_else(|| AppError::Other(format!("unknown kind: {kind}")))?;
    let gvk = GroupVersionKind::gvk(group, version, k);
    Ok((ApiResource::from_gvk_with_plural(&gvk, kind), namespaced))
}

/// (API group, version, Kind, namespaced) for a built-in navigation ID.
pub(super) fn builtin_gvk(kind: &str) -> Option<(&'static str, &'static str, &'static str, bool)> {
    Some(match kind {
        "pods" => ("", "v1", "Pod", true),
        "deployments" => ("apps", "v1", "Deployment", true),
        "replicasets" => ("apps", "v1", "ReplicaSet", true),
        "statefulsets" => ("apps", "v1", "StatefulSet", true),
        "daemonsets" => ("apps", "v1", "DaemonSet", true),
        "jobs" => ("batch", "v1", "Job", true),
        "cronjobs" => ("batch", "v1", "CronJob", true),
        "services" => ("", "v1", "Service", true),
        "ingresses" => ("networking.k8s.io", "v1", "Ingress", true),
        "ingressclasses" => ("networking.k8s.io", "v1", "IngressClass", false),
        "configmaps" => ("", "v1", "ConfigMap", true),
        "secrets" => ("", "v1", "Secret", true),
        "serviceaccounts" => ("", "v1", "ServiceAccount", true),
        "roles" => ("rbac.authorization.k8s.io", "v1", "Role", true),
        "clusterroles" => ("rbac.authorization.k8s.io", "v1", "ClusterRole", false),
        "rolebindings" => ("rbac.authorization.k8s.io", "v1", "RoleBinding", true),
        "clusterrolebindings" => ("rbac.authorization.k8s.io", "v1", "ClusterRoleBinding", false),
        "persistentvolumeclaims" => ("", "v1", "PersistentVolumeClaim", true),
        "persistentvolumes" => ("", "v1", "PersistentVolume", false),
        "storageclasses" => ("storage.k8s.io", "v1", "StorageClass", false),
        "nodes" => ("", "v1", "Node", false),
        "namespaces" => ("", "v1", "Namespace", false),
        // B80 kind sweep.
        "horizontalpodautoscalers" => ("autoscaling", "v2", "HorizontalPodAutoscaler", true),
        "poddisruptionbudgets" => ("policy", "v1", "PodDisruptionBudget", true),
        "networkpolicies" => ("networking.k8s.io", "v1", "NetworkPolicy", true),
        "resourcequotas" => ("", "v1", "ResourceQuota", true),
        "limitranges" => ("", "v1", "LimitRange", true),
        "mutatingwebhookconfigurations" => ("admissionregistration.k8s.io", "v1", "MutatingWebhookConfiguration", false),
        "validatingwebhookconfigurations" => ("admissionregistration.k8s.io", "v1", "ValidatingWebhookConfiguration", false),
        // B90: built-in resource coverage, wave 2.
        "priorityclasses" => ("scheduling.k8s.io", "v1", "PriorityClass", false),
        "runtimeclasses" => ("node.k8s.io", "v1", "RuntimeClass", false),
        "leases" => ("coordination.k8s.io", "v1", "Lease", true),
        "replicationcontrollers" => ("", "v1", "ReplicationController", true),
        "endpoints" => ("", "v1", "Endpoints", true),
        "endpointslices" => ("discovery.k8s.io", "v1", "EndpointSlice", true),
        "validatingadmissionpolicies" => ("admissionregistration.k8s.io", "v1", "ValidatingAdmissionPolicy", false),
        "validatingadmissionpolicybindings" => ("admissionregistration.k8s.io", "v1", "ValidatingAdmissionPolicyBinding", false),
        "mutatingadmissionpolicies" => ("admissionregistration.k8s.io", "v1alpha1", "MutatingAdmissionPolicy", false),
        "mutatingadmissionpolicybindings" => ("admissionregistration.k8s.io", "v1alpha1", "MutatingAdmissionPolicyBinding", false),
        _ => return None,
    })
}

/// Build a dynamic API for `kind`, namespaced or cluster-scoped as appropriate.
pub async fn dynamic_api(
    client: kube::Client,
    kind: &str,
    namespace: &str,
    cid: &Cid,
    mgr: &ClientManager,
) -> AppResult<Api<DynamicObject>> {
    let (ar, namespaced) = resource_for(kind, cid, mgr).await?;
    Ok(if namespaced {
        Api::namespaced_with(client, namespace, &ar)
    } else {
        Api::all_with(client, &ar)
    })
}

/// The rendered manifest of a Helm release, newest revision (B26).
///
/// Finds the release by label rather than reconstructing the Secret's name:
/// `sh.helm.release.v1.<name>.v<revision>` requires knowing the revision, and the
/// labels are what Helm itself queries on.
pub async fn helm_manifest(client: kube::Client, namespace: &str, name: &str) -> AppResult<String> {
    let api: Api<k8s_openapi::api::core::v1::Secret> = Api::namespaced(client, namespace);
    let lp = ListParams::default()
        .fields(&format!("type={}", helm::RELEASE_SECRET_TYPE))
        .labels(&format!("name={name},owner=helm"));
    let list = api.list(&lp).await?;

    let latest = list
        .items
        .iter()
        .filter_map(helm::decode_release)
        .max_by_key(|r| r.revision)
        .ok_or_else(|| AppError::NotFound(format!("helm release {name} not found in {namespace}")))?;

    if latest.manifest.trim().is_empty() {
        return Err(AppError::Other(format!("release {name} has no rendered manifest")));
    }
    Ok(latest.manifest)
}

pub(super) const LAST_APPLIED: &str = "kubectl.kubernetes.io/last-applied-configuration";

pub(super) fn redact_secret_annotations(annotations: &mut Option<BTreeMap<String, String>>) {
    if let Some(current) = annotations.as_mut() {
        current.remove(LAST_APPLIED);
        if current.is_empty() {
            *annotations = None;
        }
    }
}

/// Redact Secret values and exclude the annotation that can contain a second
/// copy of the complete manifest.
pub fn redact_secret(obj: &mut DynamicObject) {
    redact_secret_annotations(&mut obj.metadata.annotations);
    for field in ["data", "stringData"] {
        if let Some(serde_json::Value::Object(map)) = obj.data.get_mut(field) {
            for v in map.values_mut() {
                *v = serde_json::Value::String("<redacted>".into());
            }
        }
    }
}

/// Get the active client or a friendly "not connected" error.
pub async fn require_client(mgr: &ClientManager, cid: &Cid) -> AppResult<kube::Client> {
    mgr.client(cid)
        .await
        .ok_or_else(|| AppError::NotFound("not connected to a cluster".into()))
}

/// An object's YAML for the detail panel (any kind). Strips
/// `metadata.managedFields`; Secret values are redacted. A Helm release isn't an
/// API object, so its YAML is the manifest the chart rendered (B26).
pub async fn get_yaml(mgr: &ClientManager, cid: &Cid, kind: &str, namespace: &str, name: &str) -> AppResult<String> {
    let client = require_client(mgr, cid).await?;
    if kind == ResourceKind::Helm.id() {
        return helm_manifest(client, namespace, name).await;
    }
    let api = dynamic_api(client, kind, namespace, cid, mgr).await?;
    let mut obj = api.get(name).await?;
    // Drop server-managed noise before rendering.
    obj.metadata.managed_fields = None;
    // Never surface Secret values; redact them for display (Secrets are read-only,
    // see apply_yaml). Documented in docs/verification.md.
    if kind == "secrets" {
        redact_secret(&mut obj);
    }
    Ok(serde_yaml::to_string(&obj)?)
}

/// Fetch one explicitly requested value for a native clipboard write.
pub async fn read_secret_value(
    manager: &ClientManager,
    target: super::mutations::Target<'_>,
    key: &str,
) -> AppResult<String> {
    let client = require_client(manager, target.cid).await?;
    let secret = Api::<Secret>::namespaced(client, target.namespace).get(target.name).await?;
    if target.uid.is_some() && target.uid != secret.metadata.uid.as_deref() {
        return Err(AppError::Other("The selected Secret was replaced. Reopen it before trying again.".into()));
    }
    secret_value(&secret, key)
        .ok_or_else(|| AppError::NotFound(format!("no key {key} in {}/{}", target.namespace, target.name)))
}

pub fn secret_value(secret: &Secret, key: &str) -> Option<String> {
    if let Some(bytes) = secret.data.as_ref().and_then(|data| data.get(key)) {
        return Some(match String::from_utf8(bytes.0.clone()) {
            Ok(text) => text,
            Err(_) => {
                use base64::Engine as _;
                base64::engine::general_purpose::STANDARD.encode(&bytes.0)
            }
        });
    }
    secret.string_data.as_ref().and_then(|data| data.get(key)).cloned()
}
