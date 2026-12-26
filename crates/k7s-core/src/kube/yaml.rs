//! Last-applied configuration and version-checked YAML editing.

use kube::api::{Api, DynamicObject, PostParams};
use serde::Serialize;
use serde_json::Value;

use super::{dto::NavTarget, mutations::Target, objects, properties, Cid, ClientManager, ResourceKind};
use crate::{AppError, AppResult};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffPayload {
    pub live: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline: Option<String>,
}

#[derive(Serialize)]
pub struct YamlDiff {
    pub current: String,
    pub proposed: String,
}

#[derive(Serialize)]
pub struct CreateOutcome {
    pub proposed: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<NavTarget>,
}

/// Dry-run or create a single manifest in its explicit or default namespace.
pub async fn create(
    manager: &ClientManager,
    cid: &Cid,
    text: &str,
    namespace: &str,
    dry_run: bool,
) -> AppResult<CreateOutcome> {
    let client = objects::require_client(manager, cid).await?;
    let mut object: DynamicObject = serde_yaml::from_str(text)?;
    let kinds = object.types.as_ref().filter(|types| !types.kind.is_empty() && !types.api_version.is_empty())
        .ok_or_else(|| AppError::Other("The manifest needs apiVersion and kind.".into()))?;
    let group = kinds.api_version.split_once('/').map_or("", |(group, _)| group);
    let nav = properties::builtin_nav_id(&kinds.kind).filter(|nav| {
        objects::builtin_gvk(nav).is_some_and(|(builtin_group, _, _, _)| builtin_group == group)
    });
    let nav = match nav {
        Some(nav) => nav.to_owned(),
        None => manager.custom_kind_by_name(cid, group, &kinds.kind).await.map(|kind| kind.id)
            .ok_or_else(|| AppError::Other(format!("Cannot create a {} because its API is unavailable.", kinds.kind)))?,
    };
    let (resource, namespaced) = objects::resource_for(&nav, cid, manager).await?;
    let ns = if namespaced {
        let ns = object.metadata.namespace.clone().filter(|ns| !ns.is_empty()).unwrap_or_else(|| namespace.into());
        object.metadata.namespace = Some(ns.clone());
        Some(ns)
    } else {
        object.metadata.namespace = None;
        None
    };
    let api: Api<DynamicObject> = match &ns {
        Some(namespace) => Api::namespaced_with(client, namespace, &resource),
        None => Api::all_with(client, &resource),
    };
    let mut created = api.create(&PostParams { dry_run, ..Default::default() }, &object).await?;
    created.metadata.managed_fields = None;
    if nav == "secrets" {
        objects::redact_secret(&mut created);
    }
    Ok(CreateOutcome {
        proposed: serde_yaml::to_string(&created)?,
        created: (!dry_run).then(|| NavTarget {
            kind: nav, namespace: ns, name: created.metadata.name.unwrap_or_default(),
        }),
    })
}

/// Compare the live configuration with the last apply annotation or the
/// apply manager's owned fields, after removing server-managed metadata.
pub async fn get_diff(manager: &ClientManager, target: Target<'_>) -> AppResult<DiffPayload> {
    let obj = target_api(manager, &target).await?.get(target.name).await?;
    diff_payload(obj, target.kind == "secrets")
}

fn diff_payload(mut obj: DynamicObject, secret: bool) -> AppResult<DiffPayload> {
    let baseline = last_applied_baseline(&obj)
        .map(|value| {
            if secret {
                redact_secret_value(value)
            } else {
                value
            }
        })
        .map(clean_for_diff)
        .map(|value| serde_yaml::to_string(&value))
        .transpose()?;
    if secret {
        objects::redact_secret(&mut obj);
    }
    let live = serde_yaml::to_string(&clean_for_diff(
        serde_json::to_value(obj).map_err(anyhow::Error::from)?,
    ))?;
    Ok(DiffPayload { live, baseline })
}

fn clean_for_diff(mut value: Value) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.remove("status");
    }
    if let Some(metadata) = value.get_mut("metadata").and_then(Value::as_object_mut) {
        for field in [
            "managedFields",
            "creationTimestamp",
            "generation",
            "resourceVersion",
            "uid",
        ] {
            metadata.remove(field);
        }
        if let Some(annotations) = metadata
            .get_mut("annotations")
            .and_then(Value::as_object_mut)
        {
            annotations.remove(objects::LAST_APPLIED);
            if annotations.is_empty() {
                metadata.remove("annotations");
            }
        }
    }
    value.sort_all_objects();
    value
}

pub fn can_edit(kind: &str) -> bool {
    kind != "secrets" && kind != ResourceKind::Helm.id()
}

fn edited_object(target: &Target<'_>, text: &str) -> AppResult<DynamicObject> {
    if !can_edit(target.kind) {
        return Err(AppError::Other(
            "This resource does not support YAML edits.".into(),
        ));
    }
    let obj: DynamicObject = serde_yaml::from_str(text)?;
    if obj
        .metadata
        .resource_version
        .as_deref()
        .map_or(true, str::is_empty)
    {
        return Err(AppError::Other(
            "Keep metadata.resourceVersion to detect concurrent changes.".into(),
        ));
    }
    if target
        .uid
        .is_some_and(|uid| obj.metadata.uid.as_deref() != Some(uid))
    {
        return Err(AppError::Other(
            "The resource UID changed. Reload the YAML before editing.".into(),
        ));
    }
    Ok(obj)
}

async fn target_api(manager: &ClientManager, target: &Target<'_>) -> AppResult<Api<DynamicObject>> {
    let client = objects::require_client(manager, target.cid).await?;
    objects::dynamic_api(client, target.kind, target.namespace, target.cid, manager).await
}

pub async fn apply(manager: &ClientManager, target: Target<'_>, text: &str) -> AppResult<()> {
    let obj = edited_object(&target, text)?;
    target_api(manager, &target)
        .await?
        .replace(target.name, &PostParams::default(), &obj)
        .await?;
    Ok(())
}

pub async fn dry_run(
    manager: &ClientManager,
    target: Target<'_>,
    text: &str,
) -> AppResult<YamlDiff> {
    let obj = edited_object(&target, text)?;
    let api = target_api(manager, &target).await?;
    let mut current = api.get(target.name).await?;
    let params = PostParams {
        dry_run: true,
        ..Default::default()
    };
    let mut proposed = api.replace(target.name, &params, &obj).await?;
    current.metadata.managed_fields = None;
    proposed.metadata.managed_fields = None;
    Ok(YamlDiff {
        current: serde_yaml::to_string(&current)?,
        proposed: serde_yaml::to_string(&proposed)?,
    })
}

/// The last-applied configuration of an object, or None when there's no source:
/// the client-side-apply annotation first, then a managed-fields reconstruction.
fn last_applied_baseline(obj: &DynamicObject) -> Option<serde_json::Value> {
    if let Some(ann) = obj
        .metadata
        .annotations
        .as_ref()
        .and_then(|a| a.get(objects::LAST_APPLIED))
    {
        if let Ok(v) = serde_yaml::from_str::<serde_json::Value>(ann) {
            return Some(v);
        }
    }
    // Server-side apply: the apply-manager's fieldsV1 gives the shape; the live
    // object's values are the only surviving copy of what was applied.
    let fields = obj
        .metadata
        .managed_fields
        .as_ref()?
        .iter()
        .find(|m| m.operation.as_deref() == Some("Apply"))
        .and_then(|m| m.fields_v1.clone())?;
    let full = serde_json::to_value(obj).ok()?;
    reconstruct_from_managed(&full, &fields.0)
}

/// Reconstruct an applied object from a fieldsV1 tree: keep the live values only
/// where the tree marks a field as applied. Objects recurse (owning their
/// sub-fields); leaves and atomic lists are taken wholesale.
fn reconstruct_from_managed(
    live: &serde_json::Value,
    fields: &serde_json::Value,
) -> Option<serde_json::Value> {
    let obj = fields.as_object()?;
    let mut out = serde_json::Map::new();
    for (key, marker) in obj {
        let Some(name) = key.strip_prefix("f:") else {
            continue;
        };
        let Some(live_v) = live.get(name) else {
            continue;
        };
        if marker.is_object() && live_v.is_object() {
            if let Some(recon) = reconstruct_from_managed(live_v, marker) {
                out.insert(name.to_string(), recon);
            }
        } else {
            out.insert(name.to_string(), live_v.clone());
        }
    }
    if out.is_empty() {
        return None;
    }
    Some(serde_json::Value::Object(out))
}

/// Mask the values of a Secret's data/stringData maps, for a baseline YAML.
fn redact_secret_value(mut v: serde_json::Value) -> serde_json::Value {
    for field in ["data", "stringData"] {
        if let Some(serde_json::Value::Object(map)) = v.get_mut(field) {
            for val in map.values_mut() {
                *val = serde_json::Value::String("<redacted>".into());
            }
        }
    }
    if let Some(annotations) = v
        .pointer_mut("/metadata/annotations")
        .and_then(Value::as_object_mut)
    {
        annotations.remove(objects::LAST_APPLIED);
    }
    v
}

#[cfg(test)]
mod diff_tests {
    use super::*;
    use kube::core::DynamicObject;
    use serde_json::json;

    #[test]
    fn a_secret_apply_annotation_cannot_surface_through_yaml_diff_or_rows() {
        let raw = json!({
            "apiVersion": "v1",
            "kind": "Secret",
            "metadata": {
                "name": "fixture",
                "annotations": {
                    "kubectl.kubernetes.io/last-applied-configuration":
                        r#"{"apiVersion":"v1","kind":"Secret","stringData":{"proof":"synthetic-baseline-value"}}"#,
                    "example.io/note": "safe metadata",
                },
            },
            "data": { "proof": "c3ludGhldGljLXZhbHVl" },
        });
        let secret = serde_json::from_value(raw.clone()).unwrap();
        let row = serde_json::to_string(&super::super::mappers::map_secret(&secret)).unwrap();
        assert!(row.contains("safe metadata"));
        assert!(!row.contains("synthetic-baseline-value"));

        let obj = serde_json::from_value(raw).unwrap();
        let diff = diff_payload(obj, true).unwrap();
        let baseline = diff.baseline.unwrap();
        assert!(baseline.contains("<redacted>"));
        assert!(!baseline.contains("synthetic-baseline-value"));
        assert!(diff.live.contains("<redacted>"));
        assert!(!diff.live.contains("synthetic-baseline-value"));
        assert!(!diff.live.contains("c3ludGhldGljLXZhbHVl"));
    }

    /// The client-side-apply annotation is the baseline, verbatim.
    #[test]
    fn baseline_from_last_applied_annotation() {
        let obj: DynamicObject = serde_json::from_value(json!({
            "apiVersion": "apps/v1",
            "kind": "Deployment",
            "metadata": {
                "name": "api", "namespace": "prod",
                "annotations": {
                    "kubectl.kubernetes.io/last-applied-configuration":
                        "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: api\nspec:\n  replicas: 2\n"
                },
            },
            "spec": { "replicas": 3 },
        }))
        .unwrap();
        let baseline = last_applied_baseline(&obj).expect("the annotation is the baseline");
        assert_eq!(
            baseline["spec"]["replicas"], 2,
            "the applied value, not the live one"
        );
    }

    /// No annotation: a server-side-apply object reconstructs its applied shape
    /// from the apply-manager's fieldsV1, taking values from the live object.
    #[test]
    fn baseline_reconstructed_from_managed_fields() {
        let obj: DynamicObject = serde_json::from_value(json!({
            "apiVersion": "apps/v1",
            "kind": "Deployment",
            "metadata": {
                "name": "api",
                "labels": { "app": "api" },
                "managedFields": [{
                    "manager": "kubectl-client-side-apply",
                    "operation": "Apply",
                    "fieldsType": "FieldsV1",
                    "fieldsV1": {
                        "f:metadata": { "f:labels": { "f:app": {} } },
                        "f:spec": { "f:replicas": {} },
                    },
                }],
            },
            "spec": { "replicas": 5, "selector": { "matchLabels": { "app": "api" } } },
        }))
        .unwrap();
        let baseline = last_applied_baseline(&obj).expect("managed fields reconstruct a baseline");
        assert_eq!(
            baseline["spec"]["replicas"], 5,
            "an applied field keeps its live value"
        );
        assert_eq!(baseline["metadata"]["labels"]["app"], "api");
        // serde_json's index returns Null for a missing key, so this covers
        // both "absent" and "explicitly null": either way it wasn't applied.
        assert!(
            baseline["spec"]["selector"].is_null(),
            "an unapplied field (selector) is not part of the baseline"
        );
    }

    /// Neither annotation nor apply-managed-fields: no baseline.
    #[test]
    fn no_baseline_without_annotation_or_apply_fields() {
        let obj: DynamicObject = serde_json::from_value(json!({
            "apiVersion": "v1", "kind": "ConfigMap",
            "metadata": { "name": "c", "namespace": "prod" },
            "data": { "k": "v" },
        }))
        .unwrap();
        assert!(last_applied_baseline(&obj).is_none());
    }
}
