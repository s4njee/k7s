//! Rollout operations (B34, B34b): restarting workloads and pods, and undoing a
//! Deployment rollout back to a prior ReplicaSet revision.
//!
//! Kubernetes has no "restart" verb; there are two distinct mechanisms, and which
//! one applies depends on the kind:
//!
//!   - **A pod** is restarted by *deleting* it and letting its controller recreate
//!     a fresh one. This only makes sense when a controller owns it — deleting a
//!     bare, hand-created pod just destroys it, so [`has_controller`] gates that.
//!
//!   - **A workload** (Deployment/StatefulSet/DaemonSet) is restarted the way
//!     `kubectl rollout restart` does it: stamp the pod *template* with a
//!     `restartedAt` annotation. That changes the template hash, which the
//!     controller sees as a spec change and rolls every pod through the normal
//!     update strategy — surge/maxUnavailable respected, no downtime beyond what
//!     the workload already tolerates. The annotation *is* the API; there is no
//!     dedicated endpoint.
//!
//! **Undo** restores the selected ReplicaSet's pod template with a conditional
//! JSON patch. The Deployment controller then rolls to the restored template.

use super::properties::{owned_replicasets, revision_of};
use crate::{AppError, AppResult};
use k8s_openapi::api::apps::v1::{Deployment, ReplicaSet};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{Patch, PatchParams};
use kube::{Api, Client};

/// Kinds that carry a pod template and can therefore be rollout-restarted. A
/// Job's template is immutable and a CronJob restarts by its schedule, so neither
/// belongs here — the set matches `kubectl rollout restart`'s.
pub const ROLLOUT_KINDS: [&str; 3] = ["deployments", "statefulsets", "daemonsets"];

/// Whether `kind` (a built-in table id) supports rollout restart.
pub fn is_rollout_kind(kind: &str) -> bool {
    ROLLOUT_KINDS.contains(&kind)
}

/// Whether a controller owns this pod and would recreate it after a delete.
///
/// A pod created by hand has no controller owner reference; "restarting" it by
/// deleting it would simply remove it, which is a delete, not a restart. The UI
/// offers Delete for that case instead.
pub fn has_controller(pod: &Pod) -> bool {
    pod.metadata
        .owner_references
        .iter()
        .flatten()
        .any(|o| o.controller == Some(true))
}

/// The merge patch `kubectl rollout restart` applies: a `restartedAt` annotation
/// on the pod template, set to `now` (an RFC3339 timestamp). Written as a merge
/// patch so it adds the annotation without touching the rest of the template.
pub fn restart_patch(now: &str) -> serde_json::Value {
    serde_json::json!({
        "spec": { "template": { "metadata": { "annotations": {
            "kubectl.kubernetes.io/restartedAt": now
        }}}}
    })
}

async fn read_deployment(
    client: &Client,
    namespace: &str,
    name: &str,
    expected_uid: Option<&str>,
) -> AppResult<(Api<Deployment>, Deployment)> {
    let api: Api<Deployment> = Api::namespaced(client.clone(), namespace);
    let deployment = api.get(name).await?;
    if expected_uid.is_some() && expected_uid != deployment.metadata.uid.as_deref() {
        return Err(AppError::Other(
            "The selected Deployment was replaced. Reopen it before trying again.".into(),
        ));
    }
    Ok((api, deployment))
}

/// Historical revisions that can be restored, newest first.
pub async fn previous_revisions(
    client: Client,
    namespace: &str,
    name: &str,
    uid: &str,
) -> AppResult<Vec<i64>> {
    let (_, deployment) = read_deployment(&client, namespace, name, Some(uid)).await?;
    let current = deployment
        .metadata
        .annotations
        .as_ref()
        .and_then(|annotations| annotations.get("deployment.kubernetes.io/revision"))
        .and_then(|revision| revision.parse::<i64>().ok());
    let Some(current) = current else {
        return Ok(Vec::new());
    };
    let mut revisions: Vec<_> = owned_replicasets(&client, namespace, uid)
        .await
        .iter()
        .filter(|rs| rs.spec.as_ref().is_some_and(|spec| spec.template.is_some()))
        .filter_map(revision_of)
        .filter(|revision| *revision < current)
        .collect();
    revisions.dedup();
    Ok(revisions)
}

pub async fn undo_rollout(
    client: Client,
    namespace: &str,
    name: &str,
    revision: i64,
    expected_uid: Option<&str>,
) -> AppResult<i64> {
    let (api, deployment) = read_deployment(&client, namespace, name, expected_uid).await?;
    let owned = owned_replicasets(
        &client,
        namespace,
        deployment.metadata.uid.as_deref().unwrap_or_default(),
    )
    .await;
    let template = undo_template_for_revision(&owned, revision).ok_or_else(|| {
        AppError::Other(format!(
            "no ReplicaSet at revision {revision} for {namespace}/{name}"
        ))
    })?;
    let version = deployment
        .metadata
        .resource_version
        .ok_or_else(|| AppError::Other("Deployment has no resource version".into()))?;
    let patch = json_patch::Patch(vec![
        json_patch::PatchOperation::Test(json_patch::TestOperation {
            path: json_patch::jsonptr::PointerBuf::from_tokens(["metadata", "resourceVersion"]),
            value: version.into(),
        }),
        json_patch::PatchOperation::Replace(json_patch::ReplaceOperation {
            path: json_patch::jsonptr::PointerBuf::from_tokens(["spec", "template"]),
            value: serde_json::to_value(template).map_err(anyhow::Error::from)?,
        }),
    ]);
    api.patch(name, &PatchParams::default(), &Patch::Json::<()>(patch))
        .await?;
    Ok(revision)
}

/// Recover the previous Deployment template from its owned ReplicaSet. The
/// Deployment controller adds a hash label to the ReplicaSet's copy.
pub fn undo_template_for_revision(
    owned: &[ReplicaSet],
    revision: i64,
) -> Option<k8s_openapi::api::core::v1::PodTemplateSpec> {
    let rs = owned.iter().find(|rs| revision_of(rs) == Some(revision))?;
    let mut template = rs.spec.as_ref()?.template.clone()?;
    if let Some(labels) = template
        .metadata
        .as_mut()
        .and_then(|metadata| metadata.labels.as_mut())
    {
        labels.remove("pod-template-hash");
    }
    Some(template)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pod_json(v: serde_json::Value) -> Pod {
        serde_json::from_value(v).unwrap()
    }

    /// A Deployment-managed pod (via its ReplicaSet) has a controller — restart is
    /// a safe delete-and-recreate.
    #[test]
    fn controller_owned_pod_has_controller() {
        let p = pod_json(json!({
            "metadata": { "name": "api", "namespace": "prod",
                          "ownerReferences": [{ "apiVersion": "apps/v1", "kind": "ReplicaSet",
                                                "name": "api-1", "uid": "u1", "controller": true }] },
        }));
        assert!(has_controller(&p));
    }

    /// A hand-created pod has no owner references at all — restarting it would just
    /// delete it, so the command refuses.
    #[test]
    fn bare_pod_has_no_controller() {
        let p = pod_json(json!({ "metadata": { "name": "debug", "namespace": "default" } }));
        assert!(!has_controller(&p));
    }

    /// An owner reference that isn't the *controller* (controller absent or false)
    /// doesn't count — only the managing controller recreates the pod.
    #[test]
    fn non_controller_owner_does_not_count() {
        let p = pod_json(json!({
            "metadata": { "name": "x", "namespace": "default",
                          "ownerReferences": [{ "apiVersion": "v1", "kind": "Pod",
                                                "name": "owner", "uid": "u9" }] },
        }));
        assert!(!has_controller(&p));
    }

    /// The rollout patch is exactly the template-annotation shape kubectl writes —
    /// under spec.template.metadata, never spec.metadata, or it would annotate the
    /// workload without rolling its pods.
    #[test]
    fn restart_patch_stamps_the_template() {
        let patch = restart_patch("2026-07-17T12:00:00+00:00");
        assert_eq!(
            patch,
            json!({
                "spec": { "template": { "metadata": { "annotations": {
                    "kubectl.kubernetes.io/restartedAt": "2026-07-17T12:00:00+00:00"
                }}}}
            })
        );
    }

    /// Only pod-template controllers roll; Jobs/CronJobs and everything else don't.
    #[test]
    fn rollout_kinds_are_the_template_controllers() {
        assert!(is_rollout_kind("deployments"));
        assert!(is_rollout_kind("statefulsets"));
        assert!(is_rollout_kind("daemonsets"));
        assert!(!is_rollout_kind("jobs"));
        assert!(!is_rollout_kind("cronjobs"));
        assert!(!is_rollout_kind("pods"));
    }

    // ---- rollout undo (B34b) ----

    /// A ReplicaSet with the revision annotation, as the controller leaves them.
    fn rs(name: &str, uid: &str, revision: i64, image: &str) -> ReplicaSet {
        serde_json::from_value(json!({
            "apiVersion": "apps/v1",
            "kind": "ReplicaSet",
            "metadata": { "name": name, "namespace": "prod", "uid": uid,
                          "annotations": { "deployment.kubernetes.io/revision": revision.to_string() } },
            "spec": {
                "replicas": 3,
                "selector": { "matchLabels": { "app": "wiki" } },
                "template": { "metadata": { "labels": { "app": "wiki", "pod-template-hash": uid } },
                              "spec": { "containers": [{ "name": "wiki", "image": image }] } },
            },
        }))
        .unwrap()
    }

    #[test]
    fn undo_copies_the_target_revisions_template() {
        let owned = vec![
            rs("wiki-6c8d9", "rs2", 2, "wiki:2.0"),
            rs("wiki-5b7f2", "rs1", 1, "wiki:1.0"),
        ];
        let restored = undo_template_for_revision(&owned, 1).expect("revision 1 exists");
        assert_eq!(
            serde_json::to_value(restored).unwrap(),
            json!({
                "metadata": { "labels": { "app": "wiki" } },
                "spec": { "containers": [{ "name": "wiki", "image": "wiki:1.0" }] }
            })
        );
    }

    /// A revision that isn't among the owned ReplicaSets resolves to no patch —
    /// already rolled past it, or a filtered list.
    #[test]
    fn undo_returns_none_for_an_unknown_revision() {
        let owned = vec![rs("wiki-6c8d9", "rs2", 2, "wiki:2.0")];
        assert_eq!(undo_template_for_revision(&owned, 1), None);
    }
}
