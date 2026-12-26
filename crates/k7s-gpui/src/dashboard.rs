//! Cluster-local summaries derived from the live resource tables.

use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use gpui::SharedString;

use crate::kinds;
use crate::model::{Cell, Cluster, Involved, PodRequests, PodUsage, Row, Tone, age};

pub const SOURCE_KINDS: [&str; 6] = ["nodes", "pods", "deployments", "statefulsets", "daemonsets", "jobs"];
const EVENT_CAP: usize = 8;
const EVENT_LAST_SEEN: usize = 4;
const PENDING_SECONDS: i64 = 300;
const TERMINATING_SECONDS: i64 = 60;

#[derive(Clone, Debug)]
pub struct Target {
    pub kind: String,
    pub name: SharedString,
    pub namespace: Option<SharedString>,
}

#[derive(Default)]
pub struct Problems {
    key: Option<(String, [u64; 6], u64, i64)>,
    revision: u64,
    pub rows: Vec<Arc<Row>>,
    targets: std::collections::HashMap<String, Target>,
}

impl Problems {
    pub fn refresh(&mut self, cid: &str, cluster: &Cluster, now: DateTime<Utc>) {
        // Include time because a Pending pod can cross the threshold without a watch update.
        let key = (
            cid.to_owned(),
            SOURCE_KINDS.map(|kind| cluster.revision(kind)),
            cluster.revision("events"),
            now.timestamp(),
        );
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key);
        self.revision += 1;
        (self.rows, self.targets) = derive_problems(cluster, now);
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn target(&self, uid: &str) -> Option<&Target> {
        self.targets.get(uid)
    }
}

fn target(kind: &str, row: &Row) -> Target {
    Target { kind: kind.into(), name: row.name.clone(), namespace: row.namespace.clone() }
}

fn event_target(involved: &Involved, cluster: &Cluster) -> Option<Target> {
    let group = involved.api_version.as_deref().and_then(|version| version.split_once('/')).map(|(group, _)| group);
    let custom = cluster.custom.iter().find(|kind| kind.kind == involved.kind && Some(kind.group.as_str()) == group);
    let lower = involved.kind.to_ascii_lowercase();
    let id = if let Some(custom) = custom {
        custom.id.clone()
    } else {
        let id = match lower.as_str() {
            "endpoints" => lower,
            "ingress" | "ingressclass" | "priorityclass" | "storageclass" | "runtimeclass" => format!("{lower}es"),
            _ if lower.ends_with("policy") => format!("{}ies", lower.strip_suffix('y')?),
            _ => format!("{lower}s"),
        };
        kinds::builtin(&id)?;
        id
    };
    Some(Target { kind: id, name: involved.name.clone().into(), namespace: involved.namespace.clone().map(Into::into) })
}

fn timestamp(cell: Option<&Cell>) -> Option<DateTime<Utc>> {
    let cell = cell.filter(|cell| cell.age)?;
    DateTime::parse_from_rfc3339(&cell.text).ok().map(|time| time.with_timezone(&Utc))
}

fn text(text: impl Into<SharedString>, tone: Tone) -> Cell {
    Cell { text: text.into(), tone, dot: false, age: false, sort: None }
}

type ProblemResults = (Vec<Arc<Row>>, std::collections::HashMap<String, Target>);

fn derive_problems(cluster: &Cluster, now: DateTime<Utc>) -> ProblemResults {
    let mut rows = Vec::<Arc<Row>>::new();
    let mut targets = std::collections::HashMap::new();
    let mut add =
        |source: &Row, target: Target, severity: Tone, kind: &str, reason: SharedString, seen: Option<&Cell>| {
            let uid = format!("{kind}/{}", source.uid);
            let name = if kind == "Event" {
                source.cells.get(2).map_or_else(|| source.name.clone(), |cell| cell.text.clone())
            } else {
                source.name.clone()
            };
            let cells = vec![
                Cell { dot: true, ..text(if severity == Tone::Err { "Error" } else { "Warning" }, severity) },
                text(kind.to_owned(), Tone::Secondary),
                text(name.clone(), Tone::Primary),
                text(reason, Tone::Secondary),
                seen.filter(|cell| cell.age).cloned().unwrap_or_else(|| text("—", Tone::Muted)),
            ];
            targets.insert(uid.clone(), target);
            rows.push(Arc::new(Row { uid, name, namespace: source.namespace.clone(), cells, ..Row::default() }));
        };

    for row in cluster.rows_of("nodes").filter(|row| row.cells.get(1).is_some_and(|cell| cell.tone == Tone::Err)) {
        add(row, target("nodes", row), Tone::Err, "Node", "NotReady".into(), None);
    }
    for row in cluster.rows_of("pods") {
        let (Some(status), seen) = (row.cells.get(7), row.cells.get(6)) else { continue };
        let elapsed = timestamp(seen).map_or(0, |time| (now - time).num_seconds());
        if status.tone == Tone::Err {
            add(row, target("pods", row), Tone::Err, "Pod", status.text.clone(), seen);
        } else if let Some(seen) = seen
            && ((status.text == "Pending" && elapsed > PENDING_SECONDS)
                || (status.text == "Terminating" && elapsed > TERMINATING_SECONDS))
        {
            add(
                row,
                target("pods", row),
                Tone::Warn,
                "Pod",
                format!("{} for {}", status.text, age(&seen.text, now)).into(),
                Some(seen),
            );
        }
    }
    for (id, label, ready) in
        [("deployments", "Deployment", 2), ("statefulsets", "StatefulSet", 2), ("daemonsets", "DaemonSet", 3)]
    {
        for row in cluster.rows_of(id) {
            if let Some(cell) = row.cells.get(ready).filter(|cell| cell.tone == Tone::Warn) {
                add(row, target(id, row), Tone::Warn, label, format!("{} ready", cell.text).into(), row.cells.last());
            }
        }
    }
    for row in cluster.rows_of("jobs").filter(|row| row.job_failed) {
        add(row, target("jobs", row), Tone::Err, "Job", "Job failed".into(), row.cells.last());
    }

    let mut warnings: Vec<_> = cluster.rows_of("events").filter(|row| warning(row)).collect();
    warnings.sort_by_key(|row| std::cmp::Reverse(timestamp(row.cells.get(EVENT_LAST_SEEN))));
    for row in warnings.into_iter().take(EVENT_CAP) {
        let reason = row
            .cells
            .get(6)
            .filter(|cell| !cell.text.is_empty())
            .or_else(|| row.cells.get(1))
            .map(|cell| cell.text.chars().take(160).collect::<String>())
            .unwrap_or_default();
        let to = row
            .involved
            .as_ref()
            .and_then(|involved| event_target(involved, cluster))
            .unwrap_or_else(|| target("events", row));
        add(row, to, Tone::Warn, "Event", reason.into(), row.cells.get(EVENT_LAST_SEEN));
    }

    rows.sort_by(|a, b| {
        let rank = |row: &Row| row.cells[0].tone != Tone::Err;
        rank(a)
            .cmp(&rank(b))
            .then_with(|| timestamp(b.cells.last()).cmp(&timestamp(a.cells.last())))
            .then_with(|| a.uid.cmp(&b.uid))
    });
    (rows, targets)
}

fn warning(row: &Row) -> bool {
    row.cells.first().is_some_and(|cell| cell.text == "Warning")
}

pub fn warning_count(cluster: &Cluster, now: DateTime<Utc>) -> usize {
    cluster
        .rows_of("events")
        .filter(|row| {
            warning(row) && timestamp(row.cells.get(EVENT_LAST_SEEN)).is_some_and(|time| now - time < Duration::days(1))
        })
        .count()
}

pub fn pod_requests(cluster: &Cluster) -> PodRequests {
    cluster.rows_of("pods").fold(PodRequests::default(), |total, row| PodRequests {
        cpu_millis: total.cpu_millis.saturating_add(row.requests.cpu_millis),
        memory_bytes: total.memory_bytes.saturating_add(row.requests.memory_bytes),
    })
}

pub fn cpu_consumers(cluster: &Cluster) -> Vec<(&str, PodUsage)> {
    let mut usage: Vec<_> = cluster.pod_metrics.iter().map(|(name, usage)| (name.as_str(), *usage)).collect();
    usage.sort_by(|(left, a), (right, b)| b.cpu_millis.cmp(&a.cpu_millis).then_with(|| left.cmp(right)));
    usage.truncate(5);
    usage
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Store;
    use serde_json::json;

    #[test]
    fn problems_update_as_rows_age_and_keep_their_jump_targets() {
        let mut store = Store::default();
        let now = DateTime::parse_from_rfc3339("2026-12-26T10:00:00Z").unwrap().with_timezone(&Utc);
        store.apply(
            "resource-update:fixture",
            &json!({
                "kind": "pods",
                "rows": [
                    { "uid": "pending", "name": "pending", "namespace": "prod", "cells": [
                        {}, {}, {}, {}, {}, {}, {"text": "2026-12-26T09:57:00Z", "format": "age"}, {"text": "Pending"}
                    ] },
                    { "uid": "failed", "name": "failed", "namespace": "staging", "cells": [
                        {}, {}, {}, {}, {}, {}, {"text": "2026-12-26T09:59:00Z", "format": "age"},
                        {"text": "CrashLoopBackOff", "tone": "err"}
                    ] }
                ]
            }),
        );
        let cluster = &store.clusters["fixture"];
        let mut problems = Problems::default();
        problems.refresh("fixture", cluster, now);
        assert_eq!(problems.rows.len(), 1);
        assert_eq!(problems.rows[0].name, "failed");

        problems.refresh("fixture", cluster, now + Duration::minutes(3));
        assert_eq!(problems.rows.len(), 2);
        assert_eq!(problems.rows[0].name, "failed");
        assert_eq!(problems.rows[1].name, "pending");
        let pending = problems.target(&problems.rows[1].uid).unwrap();
        assert_eq!(pending.kind, "pods");
        assert_eq!(pending.namespace.as_deref(), Some("prod"));
    }

    #[test]
    fn summarizes_cluster_local_metrics_and_pod_requests() {
        let mut store = Store::default();
        store.apply(
            "resource-update:fixture",
            &json!({
                "kind": "pods",
                "rows": [{"uid": "one", "name": "one", "pod": {
                    "resources": { "cpuRequestMillis": 55, "memRequestBytes": 120 }
                }}]
            }),
        );
        store.apply(
            "pod-metrics:fixture",
            &json!({
                "prod/one": { "cpuMillis": 30, "memBytes": 80 },
                "prod/two": { "cpuMillis": 60, "memBytes": 300 }
            }),
        );
        store.apply(
            "pod-metrics:other",
            &json!({
                "prod/four": { "cpuMillis": 1000, "memBytes": 500 }
            }),
        );
        let cluster = &store.clusters["fixture"];
        assert_eq!(pod_requests(cluster).cpu_millis, 55);
        assert_eq!(pod_requests(cluster).memory_bytes, 120);
        assert_eq!(cpu_consumers(cluster)[0].0, "prod/two");
        assert_eq!(cpu_consumers(cluster)[1].1.mem_bytes, 80);
    }

    #[test]
    fn event_recency_uses_the_last_seen_column() {
        let mut store = Store::default();
        let now = DateTime::parse_from_rfc3339("2026-12-26T10:00:00Z").unwrap().with_timezone(&Utc);
        let event = |id: &str, seen: &str| {
            json!({
                "uid": id, "name": id, "namespace": "prod",
                "cells": [{"text": "Warning"}, {"text": "BackOff"}, {"text": "Pod/demo"}, {"text": "prod"},
                    {"text": seen, "format": "age"}, {"text": "×1"}, {"text": "Fixture warning"}]
            })
        };
        store.apply("resource-update:fixture", &json!({
            "kind": "events", "rows": [event("old", "2026-12-24T09:00:00Z"), event("recent", "2026-12-26T09:00:00Z")]
        }));
        let cluster = &store.clusters["fixture"];
        assert_eq!(warning_count(cluster, now), 1);
        let (rows, _) = derive_problems(cluster, now);
        assert_eq!(rows[0].uid, "Event/recent");
        assert_eq!(rows[0].cells[4].text, "2026-12-26T09:00:00Z");
    }
}
