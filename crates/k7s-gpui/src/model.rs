//! The front end's view of the backend: rows, cluster status and discovered
//! kinds, rebuilt from the JSON events [`crate::backend`] forwards.
//!
//! The payloads are the same ones the webview receives, so the shapes here
//! mirror `src/providers/types.ts`. Parsing is lenient: a field the backend
//! leaves out is a default, never an error.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::SharedString;
use serde::Deserialize;
use serde_json::Value;

/// The backend's single colouring channel for a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Primary,
    Secondary,
    Muted,
    Ok,
    Warn,
    Err,
}

impl Tone {
    fn parse(s: &str) -> Self {
        match s {
            "primary" => Tone::Primary,
            "muted" => Tone::Muted,
            "ok" => Tone::Ok,
            "warn" => Tone::Warn,
            "err" => Tone::Err,
            _ => Tone::Secondary,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub text: SharedString,
    pub tone: Tone,
    /// Draw a status dot before the text.
    pub dot: bool,
    /// `text` is an RFC 3339 timestamp to show as an age ("3d", "14m").
    pub age: bool,
    /// A numeric sort key, for columns whose text doesn't sort.
    pub sort: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub uid: String,
    pub name: SharedString,
    pub namespace: Option<SharedString>,
    pub cells: Vec<Cell>,
    pub labels: Vec<(SharedString, SharedString)>,
    pub containers: Vec<SharedString>,
    pub requests: PodRequests,
    pub limits: PodLimits,
    pub involved: Option<Involved>,
    pub job_failed: bool,
    pub cron_suspended: bool,
    pub managed_resources: Vec<k7s_core::kube::gitops::ManagedResource>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PodRequests {
    pub cpu_millis: i64,
    pub memory_bytes: i64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PodLimits {
    pub cpu_millis: Option<i64>,
    pub memory_bytes: Option<i64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Involved {
    pub kind: String,
    pub name: String,
    pub namespace: Option<String>,
    pub api_version: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PodUsage {
    pub cpu_millis: i64,
    pub mem_bytes: i64,
}

fn str_of(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

impl Row {
    pub fn parse(v: &Value) -> Option<Self> {
        let uid = v.get("uid")?.as_str()?.to_string();
        let cells = v
            .get("cells")
            .and_then(Value::as_array)
            .map(|cells| {
                cells
                    .iter()
                    .map(|c| Cell {
                        text: str_of(c, "text").into(),
                        tone: Tone::parse(c.get("tone").and_then(Value::as_str).unwrap_or("")),
                        dot: c.get("dot").and_then(Value::as_bool).unwrap_or(false),
                        age: c.get("format").and_then(Value::as_str) == Some("age"),
                        sort: c.get("sort").and_then(Value::as_f64),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let labels = v
            .get("labels")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .map(|(k, v)| {
                        (SharedString::from(k.clone()), SharedString::from(v.as_str().unwrap_or_default().to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Row {
            uid,
            name: str_of(v, "name").into(),
            namespace: v.get("namespace").and_then(Value::as_str).map(|s| SharedString::from(s.to_string())),
            cells,
            labels,
            containers: v
                .pointer("/pod/containers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|name| name.to_owned().into())
                .collect(),
            requests: PodRequests {
                cpu_millis: v.pointer("/pod/resources/cpuRequestMillis").and_then(Value::as_i64).unwrap_or_default(),
                memory_bytes: v.pointer("/pod/resources/memRequestBytes").and_then(Value::as_i64).unwrap_or_default(),
            },
            limits: PodLimits {
                cpu_millis: v.pointer("/pod/resources/cpuLimitMillis").and_then(Value::as_i64),
                memory_bytes: v.pointer("/pod/resources/memLimitBytes").and_then(Value::as_i64),
            },
            involved: v.get("involved").and_then(|value| Involved::deserialize(value).ok()),
            job_failed: v.pointer("/job/failed").and_then(Value::as_bool).unwrap_or(false),
            cron_suspended: v.pointer("/cron/suspended").and_then(Value::as_bool).unwrap_or(false),
            managed_resources: v.get("managedResources").and_then(Value::as_array)
                .into_iter().flatten()
                .filter_map(|resource| k7s_core::kube::gitops::ManagedResource::deserialize(resource).ok())
                .collect(),
        })
    }
}

/// A CRD-backed kind discovered on connect (B15).
#[derive(Clone, Debug, PartialEq)]
pub struct CustomKind {
    /// "group/plural", the nav id.
    pub id: String,
    pub group: String,
    pub kind: String,
    pub namespaced: bool,
    pub printer_columns: Vec<String>,
}

impl CustomKind {
    pub fn parse(v: &Value) -> Option<Self> {
        Some(CustomKind {
            id: v.get("id")?.as_str()?.to_string(),
            group: str_of(v, "group"),
            kind: str_of(v, "kind"),
            namespaced: v.get("namespaced").and_then(Value::as_bool).unwrap_or(true),
            printer_columns: v
                .get("printerColumns")
                .and_then(Value::as_array)
                .map(|cols| cols.iter().map(|c| str_of(c, "name")).collect())
                .unwrap_or_default(),
        })
    }
}

/// The status bar's view of a cluster (`cluster-status`).
#[derive(Clone, Debug, Default)]
pub struct ClusterStatus {
    pub version: String,
    pub api_latency_ms: u64,
    pub nodes_ready: i64,
    pub nodes_total: i64,
    pub cpu_percent: Option<f64>,
    pub mem_percent: Option<f64>,
    /// Connected, but the API has stopped answering (B74-L). Rows are kept.
    pub stale: bool,
}

impl ClusterStatus {
    fn parse(v: &Value) -> Self {
        let n = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
        ClusterStatus {
            version: str_of(v, "version"),
            api_latency_ms: n("apiLatencyMs").max(0) as u64,
            nodes_ready: n("nodesReady"),
            nodes_total: n("nodesTotal"),
            cpu_percent: v.get("cpuPercent").and_then(Value::as_f64),
            mem_percent: v.get("memPercent").and_then(Value::as_f64),
            stale: v.get("stale").and_then(Value::as_bool).unwrap_or(false),
        }
    }
}

/// One kind's watcher health (B74-L).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Health {
    Starting,
    Live,
    Backoff,
    Forbidden,
    Unsupported,
    Stopped,
}

impl Health {
    fn parse(s: &str) -> Self {
        match s {
            "live" => Health::Live,
            "backoff" => Health::Backoff,
            "forbidden" => Health::Forbidden,
            "unsupported" => Health::Unsupported,
            "stopped" => Health::Stopped,
            _ => Health::Starting,
        }
    }
}

/// Everything known about one connected cluster.
#[derive(Default)]
pub struct Cluster {
    /// Rows per kind id, keyed by uid.
    pub rows: HashMap<String, HashMap<String, Arc<Row>>>,
    /// Bumped whenever a kind's rows change, so views know to re-sort.
    pub revision: HashMap<String, u64>,
    pub status: Option<ClusterStatus>,
    pub pod_metrics: HashMap<String, PodUsage>,
    pub custom: Vec<CustomKind>,
    pub health: HashMap<String, Health>,
    pub watch_count: u64,
}

impl Cluster {
    pub fn rows_of(&self, kind: &str) -> impl Iterator<Item = &Arc<Row>> {
        self.rows.get(kind).into_iter().flat_map(HashMap::values)
    }

    pub fn count(&self, kind: &str) -> Option<usize> {
        self.rows.get(kind).map(HashMap::len)
    }

    pub fn revision(&self, kind: &str) -> u64 {
        self.revision.get(kind).copied().unwrap_or(0)
    }

    fn bump(&mut self, kind: &str) {
        *self.revision.entry(kind.to_string()).or_default() += 1;
    }

    /// Apply a `resource-update`: a full snapshot (`rows`) or a delta
    /// (`upserts` + `deletes`, B78).
    fn apply_rows(&mut self, v: &Value) {
        let Some(kind) = v.get("kind").and_then(Value::as_str) else { return };
        let parse_all = |key: &str| -> Vec<Arc<Row>> {
            v.get(key)
                .and_then(Value::as_array)
                .map(|rows| rows.iter().filter_map(Row::parse).map(Arc::new).collect())
                .unwrap_or_default()
        };
        let table = self.rows.entry(kind.to_string()).or_default();
        if v.get("rows").is_some() {
            *table = parse_all("rows").into_iter().map(|r| (r.uid.clone(), r)).collect();
        } else {
            for row in parse_all("upserts") {
                table.insert(row.uid.clone(), row);
            }
            if let Some(deletes) = v.get("deletes").and_then(Value::as_array) {
                for uid in deletes.iter().filter_map(Value::as_str) {
                    table.remove(uid);
                }
            }
        }
        self.bump(kind);
    }
}

/// Backend event names, as in `k7s_core::kube::events`.
mod names {
    pub const RESOURCE_UPDATE: &str = "resource-update:";
    pub const CUSTOM_KINDS: &str = "custom-kinds:";
    pub const CLUSTER_STATUS: &str = "cluster-status:";
    pub const POD_METRICS: &str = "pod-metrics:";
    pub const WATCH_STATUS: &str = "watch-status:";
    pub const WATCHER_STATUS: &str = "watcher-status:";
}

/// All clusters the backend has told us about, keyed by context name.
#[derive(Default)]
pub struct Store {
    pub clusters: HashMap<String, Cluster>,
}

impl Store {
    /// Fold one backend event in. Returns the cid it touched, if any.
    pub fn apply(&mut self, event: &str, payload: &Value) -> Option<String> {
        // Cluster channels are `{name}:{cid}`. A context name can itself hold
        // colons (EKS ARNs), so strip the known prefix rather than splitting.
        let (prefix, cid) = [
            names::RESOURCE_UPDATE,
            names::CUSTOM_KINDS,
            names::CLUSTER_STATUS,
            names::POD_METRICS,
            names::WATCH_STATUS,
            names::WATCHER_STATUS,
        ]
        .into_iter()
        .find_map(|p| event.strip_prefix(p).map(|cid| (p, cid)))?;
        let cluster = self.clusters.entry(cid.to_string()).or_default();
        match prefix {
            names::RESOURCE_UPDATE => cluster.apply_rows(payload),
            names::CUSTOM_KINDS => {
                cluster.custom = payload
                    .as_array()
                    .map(|kinds| kinds.iter().filter_map(CustomKind::parse).collect())
                    .unwrap_or_default();
                cluster.custom.sort_by(|a, b| a.kind.cmp(&b.kind));
            }
            names::CLUSTER_STATUS => {
                let status = ClusterStatus::parse(payload);
                if status.cpu_percent.is_none() {
                    cluster.pod_metrics.clear();
                }
                cluster.status = Some(status);
            }
            names::POD_METRICS => {
                cluster.pod_metrics = HashMap::deserialize(payload).unwrap_or_default();
            }
            names::WATCH_STATUS => cluster.watch_count = payload.as_u64().unwrap_or(0),
            names::WATCHER_STATUS => {
                if let Some(map) = payload.as_object() {
                    for (kind, h) in map {
                        let state = h.get("state").and_then(Value::as_str).unwrap_or("");
                        cluster.health.insert(kind.clone(), Health::parse(state));
                    }
                }
            }
            _ => {}
        }
        Some(cid.to_string())
    }
}

/// A Kubernetes-style age: "45s", "12m", "5h", "3d", "2y".
pub fn age(rfc3339: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(rfc3339) else {
        return "—".into();
    };
    let secs = (now - t.with_timezone(&chrono::Utc)).num_seconds().max(0);
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h", s / 3600),
        s if s < 365 * 86_400 => format!("{}d", s / 86_400),
        s => format!("{}y", s / (365 * 86_400)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(uid: &str, name: &str) -> Value {
        json!({ "uid": uid, "name": name, "namespace": "default",
                "cells": [{ "text": name, "tone": "primary" }, { "text": "Running", "tone": "ok", "dot": true }] })
    }

    #[test]
    fn snapshot_then_delta_keeps_rows_keyed_by_uid() {
        let mut store = Store::default();
        let cid = "arn:aws:eks:us-east-1:1:cluster/prod";
        store.apply(
            &format!("resource-update:{cid}"),
            &json!({ "kind": "pods", "rows": [row("a", "web"), row("b", "api")] }),
        );
        let c = &store.clusters[cid];
        assert_eq!(c.count("pods"), Some(2));
        assert_eq!(c.rows["pods"]["a"].cells[1].tone, Tone::Ok);
        assert!(c.rows["pods"]["a"].cells[1].dot);

        store.apply(
            &format!("resource-update:{cid}"),
            &json!({ "kind": "pods", "upserts": [row("c", "db")], "deletes": ["a"] }),
        );
        let c = &store.clusters[cid];
        assert_eq!(c.count("pods"), Some(2));
        assert!(c.rows["pods"].contains_key("c") && !c.rows["pods"].contains_key("a"));
        assert_eq!(c.revision("pods"), 2);
    }

    #[test]
    fn status_and_unknown_events() {
        let mut store = Store::default();
        assert_eq!(store.apply("log-line:ctx:stream-1", &json!({})), None);
        store.apply(
            "cluster-status:ctx",
            &json!({ "connected": true, "version": "v1.31.0", "stale": true, "nodesReady": 1, "nodesTotal": 3 }),
        );
        let s = store.clusters["ctx"].status.clone().unwrap();
        assert!(s.stale);
        assert_eq!((s.nodes_ready, s.nodes_total), (1, 3));
    }

    #[test]
    fn ages_read_like_kubectl() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-17T12:00:00Z").unwrap().with_timezone(&chrono::Utc);
        assert_eq!(age("2026-12-17T11:59:15Z", now), "45s");
        assert_eq!(age("2026-12-17T09:00:00Z", now), "3h");
        assert_eq!(age("2026-12-14T12:00:00Z", now), "3d");
        assert_eq!(age("garbage", now), "—");
    }
}
