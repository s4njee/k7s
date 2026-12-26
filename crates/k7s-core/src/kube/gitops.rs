//! GitOps resource inventory and per-object status reported by controllers.

use kube::core::DynamicObject;
use serde::{Deserialize, Serialize};

use super::{objects, properties};

pub const ARGO_APPLICATIONS: &str = "argoproj.io/applications";
pub const FLUX_KUSTOMIZATIONS: &str = "kustomize.toolkit.fluxcd.io/kustomizations";
pub const FLUX_HELM_RELEASES: &str = "helm.toolkit.fluxcd.io/helmreleases";
pub const CONTROLLERS: [&str; 3] = [ARGO_APPLICATIONS, FLUX_KUSTOMIZATIONS, FLUX_HELM_RELEASES];

pub fn is_controller(kind: &str) -> bool {
    CONTROLLERS.contains(&kind)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum SyncStatus {
    Unknown,
    Synced,
    OutOfSync,
}

impl SyncStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Unknown",
            Self::Synced => "Synced",
            Self::OutOfSync => "OutOfSync",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ManagedResource {
    pub group: String,
    pub kind: String,
    pub namespace: String,
    pub name: String,
    pub status: SyncStatus,
    pub nav: Option<String>,
}

impl ManagedResource {
    fn new(
        group: &str,
        kind: &str,
        namespace: &str,
        name: &str,
        status: SyncStatus,
    ) -> Option<Self> {
        if kind.is_empty() || name.is_empty() {
            return None;
        }
        let nav = properties::builtin_nav_id(kind).filter(|nav| {
            objects::builtin_gvk(nav)
                .is_some_and(|(expected_group, _, _, _)| expected_group == group)
        });
        Some(Self {
            group: group.into(),
            kind: kind.into(),
            namespace: namespace.into(),
            name: name.into(),
            status,
            nav: nav.map(str::to_owned),
        })
    }
}

pub(super) fn inventory(controller: &str, object: &DynamicObject) -> Vec<ManagedResource> {
    let status = &object.data["status"];
    match controller {
        ARGO_APPLICATIONS if in_cluster_argo(object) => status["resources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|resource| {
                ManagedResource::new(
                    resource["group"].as_str().unwrap_or_default(),
                    resource["kind"].as_str()?,
                    resource["namespace"].as_str().unwrap_or_default(),
                    resource["name"].as_str()?,
                    match resource["status"].as_str() {
                        Some("Synced") => SyncStatus::Synced,
                        Some("OutOfSync") => SyncStatus::OutOfSync,
                        _ => SyncStatus::Unknown,
                    },
                )
            })
            .collect(),
        FLUX_KUSTOMIZATIONS | FLUX_HELM_RELEASES if object.data["spec"]["kubeConfig"].is_null() => {
            status["inventory"]["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|entry| {
                    // Flux inventories identify applied objects. Their Ready condition
                    // describes reconciliation of the controller, not current drift
                    // for a particular entry.
                    let mut parts = entry["id"].as_str()?.split('_');
                    let (namespace, name, group, kind) =
                        (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
                    if parts.next().is_some() {
                        return None;
                    }
                    ManagedResource::new(group, kind, namespace, name, SyncStatus::Unknown)
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

fn in_cluster_argo(app: &DynamicObject) -> bool {
    let destination = &app.data["spec"]["destination"];
    match destination["server"]
        .as_str()
        .filter(|server| !server.is_empty())
    {
        Some(server) => matches!(
            server.trim_end_matches('/'),
            "https://kubernetes.default.svc"
                | "https://kubernetes.default.svc:443"
                | "https://kubernetes.default.svc.cluster.local"
                | "https://kubernetes.default.svc.cluster.local:443"
        ),
        None => destination["name"].as_str() == Some("in-cluster"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_argo_object_status_only_for_local_destinations_and_exact_api_groups() {
        let mut app: DynamicObject = serde_json::from_value(json!({
            "metadata": {"name": "managed"},
            "spec": {"destination": {"server": "https://kubernetes.default.svc"}},
            "status": {"resources": [
                {"group": "apps", "kind": "Deployment", "namespace": "prod", "name": "web", "status": "OutOfSync"},
                {"group": "external.example", "kind": "Deployment", "namespace": "prod", "name": "web", "status": "Synced"}
            ]}
        })).unwrap();
        let managed = inventory(ARGO_APPLICATIONS, &app);
        assert_eq!(managed[0].nav.as_deref(), Some("deployments"));
        assert_eq!(managed[0].status, SyncStatus::OutOfSync);
        assert_eq!(managed[1].nav, None);
        app.data["spec"]["destination"]["server"] = json!("https://other-cluster.example");
        assert!(inventory(ARGO_APPLICATIONS, &app).is_empty());
    }

    #[test]
    fn flux_inventory_tracks_identity_without_inventing_a_sync_result() {
        let mut reconciliation: DynamicObject = serde_json::from_value(json!({
            "metadata": {"name": "managed"},
            "status": {"inventory": {"entries": [
                {"id": "prod_web_apps_Deployment", "v": "v1"},
                {"id": "prod_web__Service", "v": "v1"},
                {"id": "incomplete"}
            ]}, "conditions": [{"type": "Ready", "status": "True"}]}
        }))
        .unwrap();
        let managed = inventory(FLUX_KUSTOMIZATIONS, &reconciliation);
        assert_eq!(managed.len(), 2);
        assert_eq!(managed[0].nav.as_deref(), Some("deployments"));
        assert_eq!(managed[1].group, "");
        assert!(managed
            .iter()
            .all(|entry| entry.status == SyncStatus::Unknown));
        reconciliation.data["spec"] = json!({"kubeConfig": {"secretRef": {"name": "remote"}}});
        assert!(inventory(FLUX_KUSTOMIZATIONS, &reconciliation).is_empty());
    }
}
