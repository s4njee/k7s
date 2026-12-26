//! Read existing Trivy reports for images used by a Pod.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{DynamicObject, ListParams};
use kube::{Api, Client, ResourceExt};
use serde::Deserialize;
use serde_json::Value;

use super::{discovery::CustomKind, objects, properties, Cid, ClientManager};
use crate::AppResult;

pub const KIND: &str = "aquasecurity.github.io/vulnerabilityreports";
const CONTAINER_LABEL: &str = "trivy-operator.container.name";
const OWNER_LABEL: &str = "trivy-operator.resource.name";

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeverityCounts {
    pub critical_count: u64,
    pub high_count: u64,
    pub medium_count: u64,
    pub low_count: u64,
}

impl SeverityCounts {
    pub fn label(&self) -> String {
        format!(
            "{}C / {}H / {}M / {}L",
            self.critical_count, self.high_count, self.medium_count, self.low_count
        )
    }
}

pub struct ContainerReport {
    pub container: String,
    pub image: String,
    pub namespace: String,
    pub name: String,
    pub counts: SeverityCounts,
}

pub async fn pod_reports(
    manager: &ClientManager,
    cid: &Cid,
    namespace: &str,
    name: &str,
) -> AppResult<Vec<ContainerReport>> {
    let Some(kind) = manager.custom_kind(cid, KIND).await else {
        return Ok(Vec::new());
    };
    let client = objects::require_client(manager, cid).await?;
    let pod = Api::<Pod>::namespaced(client.clone(), namespace)
        .get(name)
        .await?;
    reports_for(&client, manager, cid, &kind, namespace, &pod).await
}

pub(super) async fn reports_for(
    client: &Client,
    manager: &ClientManager,
    cid: &Cid,
    kind: &CustomKind,
    namespace: &str,
    pod: &Pod,
) -> AppResult<Vec<ContainerReport>> {
    let Some(spec) = &pod.spec else {
        return Ok(Vec::new());
    };
    let containers: BTreeMap<_, _> = spec
        .containers
        .iter()
        .chain(spec.init_containers.iter().flatten())
        .map(|container| (&container.name, container.image.as_deref()))
        .chain(
            spec.ephemeral_containers
                .iter()
                .flatten()
                .map(|container| (&container.name, container.image.as_deref())),
        )
        .filter_map(|(name, image)| Some((name.as_str(), image?)))
        .collect();
    if containers.is_empty() {
        return Ok(Vec::new());
    }

    let mut owners = HashMap::new();
    let pod_name = pod.name_any();
    if let Some(uid) = pod.uid() {
        owners.insert(uid, (0, pod_name));
    }
    if let Some(owner) = pod
        .metadata
        .owner_references
        .iter()
        .flatten()
        .find(|owner| owner.controller == Some(true))
    {
        owners.insert(owner.uid.clone(), (1, owner.name.clone()));
        if let Some((uid, name)) = parent_owner(client, manager, cid, namespace, owner).await {
            owners.insert(uid, (2, name));
        }
    }
    if owners.is_empty() {
        return Ok(Vec::new());
    }
    let containers_selector = containers.keys().copied().collect::<Vec<_>>().join(",");
    let mut selector = format!("{CONTAINER_LABEL} in ({containers_selector})");
    if owners.values().all(|(_, name)| name.len() <= 63) {
        let names = owners
            .values()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(",");
        selector.push_str(&format!(",{OWNER_LABEL} in ({names})"));
    }
    let api: Api<DynamicObject> =
        Api::namespaced_with(client.clone(), namespace, &kind.api_resource());
    let reports = api
        .list(&ListParams::default().labels(&selector))
        .await?
        .items;
    let mut selected = BTreeMap::new();
    for report in reports {
        let Some(container) = report.labels().get(CONTAINER_LABEL) else {
            continue;
        };
        let Some(&image) = containers.get(container.as_str()) else {
            continue;
        };
        let Some(distance) = report
            .metadata
            .owner_references
            .iter()
            .flatten()
            .filter_map(|owner| owners.get(&owner.uid).map(|(distance, _)| *distance))
            .min()
        else {
            continue;
        };
        let data = &report.data["report"];
        if !image_matches(image, data) {
            continue;
        }
        let Ok(counts) = SeverityCounts::deserialize(&data["summary"]) else {
            continue;
        };
        let name = report.name_any();
        let updated = data["updateTimestamp"]
            .as_str()
            .and_then(|time| time.parse::<DateTime<Utc>>().ok())
            .or_else(|| report.creation_timestamp().map(|time| super::utc_time(time.0)));
        let rank = (std::cmp::Reverse(distance), updated, name.clone());
        let item = ContainerReport {
            container: container.clone(),
            image: image.into(),
            namespace: namespace.into(),
            name,
            counts,
        };
        if selected
            .get(container)
            .is_some_and(|(known, _)| *known >= rank)
        {
            continue;
        }
        selected.insert(container.clone(), (rank, item));
    }
    Ok(selected.into_values().map(|(_, report)| report).collect())
}

async fn parent_owner(
    client: &Client,
    manager: &ClientManager,
    cid: &Cid,
    namespace: &str,
    owner: &k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference,
) -> Option<(String, String)> {
    if !matches!(owner.kind.as_str(), "ReplicaSet" | "Job") {
        return None;
    }
    let nav = properties::builtin_nav_id(&owner.kind)?;
    let api = objects::dynamic_api(client.clone(), nav, namespace, cid, manager)
        .await
        .ok()?;
    let parent = api.get(&owner.name).await.ok()?;
    if parent.metadata.uid.as_ref() != Some(&owner.uid) {
        return None;
    }
    let ancestor = parent
        .metadata
        .owner_references?
        .into_iter()
        .find(|owner| owner.controller == Some(true))?;
    Some((ancestor.uid, ancestor.name))
}

fn image_matches(image: &str, report: &Value) -> bool {
    let (image, digest) = image
        .split_once('@')
        .map_or((image, None), |(name, digest)| (name, Some(digest)));
    let (registry, path) = image
        .split_once('/')
        .filter(|(host, _)| host.contains(['.', ':']) || *host == "localhost")
        .unwrap_or(("docker.io", image));
    let (path, tag) = path
        .rsplit_once(':')
        .map_or((path, None), |(path, tag)| (path, Some(tag)));
    let Some(repository) = report["artifact"]["repository"].as_str() else {
        return false;
    };
    let report_registry = report["registry"]["server"].as_str().unwrap_or("docker.io");
    let registry = normalize_registry(registry);
    let report_registry = normalize_registry(report_registry);
    if registry != report_registry
        || normalize_repository(registry, path) != normalize_repository(report_registry, repository)
    {
        return false;
    }
    if let Some(digest) = digest {
        return report["artifact"]["digest"].as_str() == Some(digest);
    }
    report["artifact"]["tag"].as_str() == Some(tag.unwrap_or("latest"))
}

fn normalize_registry(registry: &str) -> &str {
    match registry {
        "" | "index.docker.io" | "registry-1.docker.io" => "docker.io",
        host => host,
    }
}

fn normalize_repository(registry: &str, repository: &str) -> String {
    if registry == "docker.io" && !repository.contains('/') {
        format!("library/{repository}")
    } else {
        repository.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scan_must_match_the_current_image_tag_or_pinned_digest() {
        let report = json!({
            "registry": {"server": "index.docker.io"},
            "artifact": {"repository": "library/nginx", "tag": "1.16", "digest": "sha256:abcdef"}
        });
        assert!(image_matches("nginx:1.16", &report));
        assert!(image_matches("nginx@sha256:abcdef", &report));
        assert!(!image_matches("nginx:1.17", &report));
        assert!(!image_matches("nginx@sha256:111111", &report));
        assert!(!image_matches("example.org/library/nginx:1.16", &report));
    }
}
