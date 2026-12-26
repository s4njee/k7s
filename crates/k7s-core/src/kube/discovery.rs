//! CRD discovery (B15). Lists the cluster's CustomResourceDefinitions and turns
//! them into [`CustomKind`]s the frontend can show as extra nav entries.
//!
//! We read CRDs directly rather than sweeping the full discovery API and
//! blocklisting the built-in groups: a CRD *is* the definition of a custom kind,
//! so this yields exactly the right set (with its scope and storage version)
//! without guessing, and it can't accidentally surface built-in resources.
//!
//! Discovery is best-effort. A cluster whose RBAC forbids listing CRDs simply has
//! no Custom section — the twelve built-in kinds are unaffected.

use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::{
    CustomResourceDefinition, CustomResourceDefinitionVersion,
};
use futures::StreamExt;
use kube::api::{Api, ListParams};
use kube::core::{ApiResource, GroupVersionKind};
use kube::runtime::{reflector, watcher, WatchStreamExt};
use kube::{Client, Resource};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;

use super::{Cid, ClientManager};

pub const ADMISSION_GROUP: &str = "admissionregistration.k8s.io";
pub const ADMISSION_POLICIES: [(&str, &str); 4] = [
    ("validatingadmissionpolicies", "ValidatingAdmissionPolicy"),
    ("validatingadmissionpolicybindings", "ValidatingAdmissionPolicyBinding"),
    ("mutatingadmissionpolicies", "MutatingAdmissionPolicy"),
    ("mutatingadmissionpolicybindings", "MutatingAdmissionPolicyBinding"),
];

/// Prefer the server's advertised version. Mutating policies can be served at
/// a different version from validating policies in the same API group.
pub async fn admission_resources(client: &Client) -> kube::Result<HashMap<String, ApiResource>> {
    let groups = client.list_api_groups().await?;
    let Some(group) = groups.groups.into_iter().find(|group| group.name == ADMISSION_GROUP) else {
        return Ok(HashMap::new());
    };
    let preferred = group.preferred_version.as_ref().map(|version| version.group_version.as_str());
    let mut versions = group.versions;
    versions.sort_by_key(|version| Some(version.group_version.as_str()) != preferred);
    let mut resources = HashMap::new();
    for version in versions {
        let discovered = client.list_api_group_resources(&version.group_version).await?;
        for (plural, kind) in ADMISSION_POLICIES {
            if discovered.resources.iter().any(|resource| resource.name == plural && resource.kind == kind) {
                resources.entry(plural.to_owned()).or_insert_with(|| {
                    let gvk = GroupVersionKind::gvk(ADMISSION_GROUP, &version.version, kind);
                    ApiResource::from_gvk_with_plural(&gvk, plural)
                });
            }
        }
    }
    Ok(resources)
}

/// One `additionalPrinterColumn` of a CRD's storage version (B30): the column
/// the kind's table shows between NAMESPACE and AGE. The backend evaluates
/// `json_path` per row; the frontend only reads `name` (and `type`, which is
/// redundant with the cell it gets but documents the column).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PrinterColumn {
    /// Column header, e.g. "Sync Status".
    pub name: String,
    /// kubectl column type: "string", "integer", "date", "boolean", …
    #[serde(rename = "type")]
    pub type_: String,
    /// JSONPath into the object, e.g. ".status.sync.status".
    pub json_path: String,
}

/// A CRD-backed resource kind, as sent to the frontend.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomKind {
    /// Stable frontend id, always "group/plural" (e.g. "argoproj.io/applications").
    /// The slash is what distinguishes a custom kind from a built-in one, whose id
    /// is a bare plural ("pods").
    pub id: String,
    pub group: String,
    /// The version we watch: the storage version, else the first served one.
    pub version: String,
    /// Kind name, e.g. "Application" (the nav label).
    pub kind: String,
    pub plural: String,
    /// False for cluster-scoped CRDs (they ignore the namespace filter).
    pub namespaced: bool,
    /// Printer columns declared by the CRD, in declared order. Empty when the
    /// CRD declares none (most do) — then the kind keeps the generic NAME,
    /// NAMESPACE?, AGE set. Skipped in JSON when empty to keep the payload small.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub printer_columns: Vec<PrinterColumn>,
}

impl CustomKind {
    /// The `ApiResource` used to build dynamic APIs and watchers for this kind.
    pub fn api_resource(&self) -> ApiResource {
        let gvk = GroupVersionKind::gvk(&self.group, &self.version, &self.kind);
        // Use the CRD's declared plural rather than letting kube guess it.
        ApiResource::from_gvk_with_plural(&gvk, &self.plural)
    }
}

/// List CRD-backed kinds, sorted by id. Returns empty (with a warning) if CRDs
/// can't be listed — a cluster with no CRDs and one that forbids them look the
/// same to the user, and neither is an error worth failing the connection over.
pub async fn discover(client: &Client) -> Vec<CustomKind> {
    let api: Api<CustomResourceDefinition> = Api::all(client.clone());
    let crds = match api.list(&ListParams::default()).await {
        Ok(list) => list,
        Err(e) => {
            tracing::warn!("CRD discovery unavailable; no custom kinds will be shown: {e}");
            return Vec::new();
        }
    };

    catalog(crds.items.iter())
}

fn catalog<'a>(crds: impl Iterator<Item = &'a CustomResourceDefinition>) -> Vec<CustomKind> {
    let mut kinds: Vec<CustomKind> = crds
        .filter(|crd| {
            crd.meta().deletion_timestamp.is_none()
                && crd.status.as_ref().and_then(|status| status.conditions.as_ref())
                    .is_some_and(|conditions| {
                        conditions.iter().any(|c| c.type_ == "Established" && c.status == "True")
                    })
        })
        .filter_map(to_custom_kind)
        .collect();
    kinds.sort_by(|a, b| a.id.cmp(&b.id));
    kinds
}

/// One catalog stream per cluster. Most custom resource watches start when
/// the user opens a kind. Preserve the last catalog during transport errors.
pub async fn watch_catalog(manager: Arc<ClientManager>, cid: Cid, client: Client) {
    let (reader, writer) = reflector::store::<CustomResourceDefinition>();
    let api = Api::all(client.clone());
    let stream = reflector(writer, watcher(api, watcher::Config::default())).default_backoff();
    futures::pin_mut!(stream);
    while let Some(event) = stream.next().await {
        match event {
            Ok(watcher::Event::InitDone | watcher::Event::Apply(_) | watcher::Event::Delete(_)) => {
                let definitions = reader.state();
                let kinds = catalog(definitions.iter().map(AsRef::as_ref));
                manager.set_custom_kinds(&cid, kinds.clone()).await;
                super::watchers::watch_gitops(&manager, &cid, &client, &kinds).await;
            }
            Err(error) => tracing::debug!("CRD catalog watch unavailable: {error}"),
            _ => {}
        }
    }
}

/// Convert one CRD into a [`CustomKind`], or None if it has no usable version.
fn to_custom_kind(crd: &CustomResourceDefinition) -> Option<CustomKind> {
    let spec = &crd.spec;
    let version = storage_version(crd)?;
    let plural = spec.names.plural.clone();
    let group = spec.group.clone();
    let id = format!("{group}/{plural}");
    let mut columns = printer_columns(version);
    if super::gateway::is_gateway_kind(&id) {
        super::gateway::add_columns(&mut columns);
    }
    Some(CustomKind {
        id,
        group,
        version: version.name.clone(),
        kind: spec.names.kind.clone(),
        plural,
        // scope is "Namespaced" or "Cluster".
        namespaced: spec.scope == "Namespaced",
        // Printer columns are per-version; the columns shown are the storage
        // version's, since that's the one whose objects we watch (B30).
        printer_columns: columns,
    })
}

/// The version to watch: the storage version (the one that definitely holds every
/// object), falling back to the first served version.
fn storage_version(crd: &CustomResourceDefinition) -> Option<&CustomResourceDefinitionVersion> {
    let versions = &crd.spec.versions;
    versions
        .iter()
        .find(|v| v.storage && v.served)
        .or_else(|| versions.iter().find(|v| v.served))
}

/// The printer columns a version declares. Columns with `priority > 0` are
/// dropped: kubectl hides those without `-o wide`, and so do we.
fn printer_columns(version: &CustomResourceDefinitionVersion) -> Vec<PrinterColumn> {
    version
        .additional_printer_columns
        .as_deref()
        .into_iter()
        .flatten()
        .filter(|c| c.priority.unwrap_or(0) <= 0)
        .map(|c| PrinterColumn {
            name: c.name.clone(),
            type_: c.type_.clone(),
            json_path: c.json_path.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Build a CRD fixture with the given versions as (name, served, storage)
    /// and printer columns as (name, type, jsonPath, priority).
    fn crd(
        group: &str,
        kind: &str,
        plural: &str,
        scope: &str,
        versions: &[(&str, bool, bool)],
        columns: &[(&str, &str, &str, i32)],
    ) -> CustomResourceDefinition {
        let versions: Vec<_> = versions
            .iter()
            .map(|(name, served, storage)| {
                let mut v = json!({ "name": name, "served": served, "storage": storage,
                        "schema": { "openAPIV3Schema": { "type": "object" } } });
                if !columns.is_empty() {
                    v["additionalPrinterColumns"] = json!(
                        columns.iter().map(|(n, t, jp, p)| {
                            json!({ "name": n, "type": t, "jsonPath": jp, "priority": p })
                        }).collect::<Vec<_>>()
                    );
                }
                v
            })
            .collect();
        serde_json::from_value(json!({
            "metadata": { "name": format!("{plural}.{group}") },
            "spec": {
                "group": group,
                "scope": scope,
                "names": { "kind": kind, "plural": plural, "singular": kind.to_lowercase() },
                "versions": versions,
            },
        }))
        .unwrap()
    }

    /// The id is "group/plural" and the scope maps to `namespaced`.
    #[test]
    fn maps_crd_to_custom_kind() {
        let c = crd("argoproj.io", "Application", "applications", "Namespaced", &[("v1alpha1", true, true)], &[]);
        let k = to_custom_kind(&c).unwrap();
        assert_eq!(k.id, "argoproj.io/applications");
        assert_eq!(k.kind, "Application");
        assert_eq!(k.version, "v1alpha1");
        assert!(k.namespaced);
    }

    /// Cluster-scoped CRDs are marked so the namespace filter can ignore them.
    #[test]
    fn cluster_scoped_crd() {
        let c = crd("cert-manager.io", "ClusterIssuer", "clusterissuers", "Cluster", &[("v1", true, true)], &[]);
        assert!(!to_custom_kind(&c).unwrap().namespaced);
    }

    /// Multi-version CRDs are watched at the storage version, not merely a served one.
    #[test]
    fn prefers_storage_version() {
        let c = crd("example.com", "Widget", "widgets", "Namespaced",
                    &[("v1alpha1", true, false), ("v1beta1", true, true), ("v2", false, false)], &[]);
        assert_eq!(to_custom_kind(&c).unwrap().version, "v1beta1");
    }

    /// A CRD with no storage version still resolves via the first served version.
    #[test]
    fn falls_back_to_served_version() {
        let c = crd("example.com", "Widget", "widgets", "Namespaced", &[("v1", true, false)], &[]);
        assert_eq!(to_custom_kind(&c).unwrap().version, "v1");
    }

    /// The ApiResource uses the CRD's declared plural rather than a guessed one.
    #[test]
    fn api_resource_uses_declared_plural() {
        let c = crd("traefik.io", "IngressRoute", "ingressroutes", "Namespaced", &[("v1alpha1", true, true)], &[]);
        let ar = to_custom_kind(&c).unwrap().api_resource();
        assert_eq!(ar.plural, "ingressroutes");
        assert_eq!(ar.kind, "IngressRoute");
        assert_eq!(ar.group, "traefik.io");
    }

    /// A kind whose CRD declares printer columns carries them in declared order,
    /// in the frontend's camelCase shape.
    #[test]
    fn carries_printer_columns() {
        let c = crd("argoproj.io", "Application", "applications", "Namespaced", &[("v1alpha1", true, true)],
                    &[("Sync Status", "string", ".status.sync.status", 0),
                       ("Health Status", "string", ".status.health.status", 0)]);
        let k = to_custom_kind(&c).unwrap();
        assert_eq!(k.printer_columns.len(), 2);
        assert_eq!(k.printer_columns[0].name, "Sync Status");
        assert_eq!(k.printer_columns[0].type_, "string");
        assert_eq!(k.printer_columns[0].json_path, ".status.sync.status");
        assert_eq!(k.printer_columns[1].name, "Health Status");
    }

    /// Columns kubectl hides without `-o wide` (priority > 0) are skipped.
    #[test]
    fn skips_priority_columns() {
        let c = crd("example.com", "Widget", "widgets", "Namespaced", &[("v1", true, true)],
                    &[("Name", "string", ".metadata.name", 0),
                       ("Only Wide", "string", ".spec.extra", 1)]);
        let cols = to_custom_kind(&c).unwrap().printer_columns;
        assert_eq!(cols.len(), 1);
        assert_eq!(cols[0].name, "Name");
    }

    /// Printer columns come from the storage version, not the first served one.
    #[test]
    fn columns_follow_the_storage_version() {
        let c = crd("example.com", "Widget", "widgets", "Namespaced",
                    &[("v1alpha1", true, false), ("v1", true, true)],
                    &[("Sync", "string", ".status.sync", 0)]);
        let k = to_custom_kind(&c).unwrap();
        assert_eq!(k.version, "v1");
        assert_eq!(k.printer_columns.len(), 1);
        assert_eq!(k.printer_columns[0].name, "Sync");
    }

    /// A CRD with no printer columns keeps an empty set (the generic NAME,
    /// NAMESPACE?, AGE columns), and it serializes away rather than adding noise.
    #[test]
    fn no_columns_serializes_empty() {
        let c = crd("traefik.io", "IngressRoute", "ingressroutes", "Namespaced", &[("v1alpha1", true, true)], &[]);
        let k = to_custom_kind(&c).unwrap();
        assert!(k.printer_columns.is_empty());
        let json = serde_json::to_value(&k).unwrap();
        assert!(json.get("printerColumns").is_none());
    }
}
