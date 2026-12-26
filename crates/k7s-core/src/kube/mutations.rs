//! Resource mutations shared by the action surfaces.

use std::sync::Arc;

use chrono::Utc;
use k8s_openapi::api::authorization::v1::{
    ResourceAttributes, SelfSubjectAccessReview, SelfSubjectAccessReviewSpec,
};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{DeleteParams, Patch, PatchParams, PostParams, Preconditions};
use kube::{Api, Client};
use serde_json::{json, Value};

use super::{batch, drain, objects, restart, Cid, ClientManager};
use crate::{AppError, AppResult};

pub struct Target<'a> {
    pub cid: &'a Cid,
    pub kind: &'a str,
    pub namespace: &'a str,
    pub name: &'a str,
    pub uid: Option<&'a str>,
}

pub enum Action {
    Scale(i32),
    Restart,
    Delete,
    Cordon(bool),
    Drain,
    SuspendCronJob(bool),
}

fn delete_params(uid: Option<&str>) -> DeleteParams {
    DeleteParams {
        preconditions: uid.map(|uid| Preconditions {
            uid: Some(uid.to_owned()),
            resource_version: None,
        }),
        ..Default::default()
    }
}

pub async fn apply(
    manager: Arc<ClientManager>,
    target: Target<'_>,
    action: Action,
) -> AppResult<()> {
    let client = objects::require_client(&manager, target.cid).await?;
    let patch = match action {
        Action::Delete => {
            let api =
                objects::dynamic_api(client, target.kind, target.namespace, target.cid, &manager)
                    .await?;
            api.delete(target.name, &delete_params(target.uid)).await?;
            return Ok(());
        }
        Action::Restart if target.kind == "pods" => {
            let api: Api<Pod> = Api::namespaced(client, target.namespace);
            let pod = api.get(target.name).await?;
            if !restart::has_controller(&pod) {
                return Err(AppError::Other(format!(
                    "{} has no controller to recreate it. Use Delete to remove it.",
                    target.name
                )));
            }
            api.delete(
                target.name,
                &delete_params(target.uid.or(pod.metadata.uid.as_deref())),
            )
            .await?;
            return Ok(());
        }
        Action::Restart if restart::is_rollout_kind(target.kind) => {
            restart::restart_patch(&Utc::now().to_rfc3339())
        }
        Action::Scale(replicas) if replicas >= 0 => json!({ "spec": { "replicas": replicas } }),
        Action::Cordon(unschedulable) if target.kind == "nodes" => {
            json!({ "spec": { "unschedulable": unschedulable } })
        }
        Action::Drain if target.kind == "nodes" => json!({ "spec": { "unschedulable": true } }),
        Action::SuspendCronJob(suspended) if target.kind == "cronjobs" => batch::suspend_patch(suspended),
        _ => {
            return Err(AppError::Other(format!(
                "This action is unavailable for {}",
                target.kind
            )))
        }
    };
    patch_target(&manager, client.clone(), &target, patch).await?;
    if matches!(action, Action::Drain) {
        let app = manager.events();
        let cid = target.cid.clone();
        let name = target.name.to_owned();
        let task_cid = cid.clone();
        let task = tokio::spawn(async move { drain::run_drain(client, app, task_cid, name).await });
        manager.push_task(cid, task).await;
    }
    Ok(())
}

async fn patch_target(
    manager: &ClientManager,
    client: Client,
    target: &Target<'_>,
    mut patch: Value,
) -> AppResult<()> {
    let api =
        objects::dynamic_api(client, target.kind, target.namespace, target.cid, manager).await?;
    if let Some(uid) = target.uid {
        // The API requires metadata.uid to stay immutable for this object.
        patch["metadata"] = json!({ "uid": uid });
    }
    api.patch(target.name, &PatchParams::default(), &Patch::Merge(patch))
        .await?;
    Ok(())
}

pub async fn can_i(
    client: Client,
    group: String,
    resource: String,
    verb: &str,
    namespace: Option<String>,
) -> bool {
    let api: Api<SelfSubjectAccessReview> = Api::all(client);
    let (resource, subresource) = resource
        .split_once('/')
        .map_or((resource.as_str(), None), |(resource, sub)| {
            (resource, Some(sub.to_owned()))
        });
    let request = SelfSubjectAccessReview {
        spec: SelfSubjectAccessReviewSpec {
            resource_attributes: Some(ResourceAttributes {
                group: Some(group),
                resource: Some(resource.to_owned()),
                subresource,
                verb: Some(verb.to_owned()),
                namespace,
                ..Default::default()
            }),
            ..Default::default()
        },
        ..Default::default()
    };
    api.create(&PostParams::default(), &request)
        .await
        .ok()
        .and_then(|review| review.status)
        .is_some_and(|status| status.allowed)
}
