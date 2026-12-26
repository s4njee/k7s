//! Instance-scoped Kubernetes events for the resource inspector.

use std::cmp::Reverse;

use chrono::{DateTime, Utc};
use k8s_openapi::api::core::v1::Event;
use kube::ResourceExt;
use kube::api::{Api, ListParams};
use serde::Serialize;

use super::{ClientManager, dto::EventInvolved, mappers, mutations::Target, objects, utc_time};
use crate::AppResult;

#[derive(Clone, Debug, Serialize)]
pub struct EventItem {
    #[serde(rename = "type")]
    pub type_: String,
    pub reason: String,
    pub message: String,
    pub count: i32,
    pub age: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<DateTime<Utc>>,
    pub involved: EventInvolved,
}

pub async fn list(manager: &ClientManager, target: Target<'_>) -> AppResult<Vec<EventItem>> {
    let client = objects::require_client(manager, target.cid).await?;
    let mut selector = format!(
        "involvedObject.name={},involvedObject.namespace={}",
        target.name, target.namespace
    );
    if let Ok((resource, _)) = objects::resource_for(target.kind, target.cid, manager).await {
        selector.push_str(&format!(",involvedObject.kind={}", resource.kind));
    }
    if let Some(uid) = target.uid {
        selector.push_str(&format!(",involvedObject.uid={uid}"));
    }
    let api: Api<Event> = if target.namespace.is_empty() {
        Api::all(client)
    } else {
        Api::namespaced(client, target.namespace)
    };
    let mut events = api
        .list(&ListParams::default().fields(&selector))
        .await?
        .items;
    events.sort_by_key(|event| Reverse(last_seen(event)));
    let now = Utc::now();
    Ok(events
        .into_iter()
        .map(|event| {
            let age = mappers::humanize_duration((now - last_seen(&event)).num_seconds().max(0));
            let timestamp = event
                .first_timestamp
                .as_ref()
                .map(|time| time.0)
                .or_else(|| event.event_time.as_ref().map(|time| time.0))
                .or_else(|| event.last_timestamp.as_ref().map(|time| time.0))
                .or_else(|| event.creation_timestamp().map(|time| time.0))
                .map(utc_time);
            let involved = event.involved_object;
            EventItem {
                type_: event.type_.unwrap_or_else(|| "Normal".into()),
                reason: event.reason.unwrap_or_default(),
                message: event.message.unwrap_or_default(),
                count: event.count.unwrap_or(1),
                age,
                timestamp,
                involved: EventInvolved {
                    kind: involved.kind.unwrap_or_default(),
                    name: involved.name.unwrap_or_default(),
                    namespace: involved.namespace,
                    api_version: involved.api_version,
                },
            }
        })
        .collect())
}

fn last_seen(event: &Event) -> DateTime<Utc> {
    event
        .last_timestamp
        .as_ref()
        .map(|time| time.0)
        .or_else(|| event.event_time.as_ref().map(|time| time.0))
        .or_else(|| event.creation_timestamp().map(|time| time.0))
        .map(utc_time)
        .unwrap_or(DateTime::UNIX_EPOCH)
}
