//! Pod log streaming.
//!
//! Each stream runs as an abortable task that follows a container's logs, parses
//! every line into `{ ts, level, msg }`, batches them (~80ms) to avoid IPC spam,
//! and emits `log-line:{streamId}`. On end/error it emits `log-closed:{streamId}`.
//! The parser (splitting the RFC3339 prefix and detecting a level) is unit-tested.

use super::{events, Cid};
use crate::error::{AppError, AppResult};
use chrono::{DateTime, Utc};
use futures::{AsyncBufReadExt, StreamExt};
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{Api, ListParams, LogParams};
use kube::Client;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use crate::sink::Events;
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{interval, Duration};

/// Flush cadence for batched log lines.
const FLUSH: Duration = Duration::from_millis(80);

/// A parsed log line sent to the frontend.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    /// "HH:MM:SS.mmm", or "" when no timestamp prefix was present.
    pub ts: String,
    /// Normalized level: "DEBUG" | "INFO" | "WARN" | "ERROR" | "".
    pub level: &'static str,
    pub msg: String,
    /// Identifier for counting equivalent log templates in the visible window.
    pub pattern: String,
    /// Source container name. Empty for a single-container stream; set when
    /// streaming all containers of a pod (B7) so the UI can tag each line.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub container: String,
    /// Source pod name. Empty for a single-pod stream; set by the workload log
    /// bundle (B31) so the UI can tag which of the workload's pods a line came
    /// from.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pod: String,
}

/// Batch payload for a `log-line:{id}` event.
#[derive(Serialize, Clone)]
struct LogBatch {
    lines: Vec<LogLine>,
}

/// Options mirrored from the frontend `LogOptions`.
#[derive(Default, Clone)]
pub struct LogStreamOptions {
    /// Seed with this many historical lines on first open.
    pub tail: Option<i64>,
    /// Resume from this time (used on un-pause), RFC3339.
    pub since_time: Option<String>,
    /// Only lines from the last N seconds (B29). Mutually exclusive with
    /// `since_time` at the API — see [`log_params`] for which wins.
    pub since_seconds: Option<i64>,
    /// Read the *previous* container instead of the current one (B29): what a
    /// crash-looper printed on its way down, which the running container can't
    /// tell you.
    pub previous: bool,
}

/// Run a follow-log stream until the task is aborted or the stream ends.
///
/// Emits `log-line:{stream_id}` batches and a final `log-closed:{stream_id}`.
#[allow(clippy::too_many_arguments)]
pub async fn run_log_stream(
    client: Client,
    app: Events,
    cid: Cid,
    stream_id: String,
    namespace: String,
    pod: String,
    container: String,
    opts: LogStreamOptions,
) {
    let closed_event = events::stream_channel(events::LOG_CLOSED_PREFIX, &cid, &stream_id);
    // Empty container = stream every container of the pod, interleaved (B7).
    let result = if container.is_empty() {
        stream_all(client, &app, &cid, &stream_id, &namespace, &pod, opts).await
    } else {
        stream_one(client, &app, &cid, &stream_id, &namespace, &pod, &container, opts).await
    };
    match result {
        Ok(reason) => {
            let _ = app.emit(&closed_event, reason);
        }
        Err(e) => {
            // Surface the API error as the close reason so the UI can show it.
            let _ = app.emit(&closed_event, e.to_string());
        }
    }
}

/// Build the LogParams shared by single- and multi-container streams.
///
/// Two rules here are the API's, not ours:
///
/// - **`previous` can't be followed.** The previous container is dead; it will
///   never emit another line, so `follow` would hang the task until it's aborted
///   rather than ending the stream. A previous read is a snapshot.
/// - **`since_time` and `since_seconds` are mutually exclusive** — sending both
///   is a 400. The resume anchor wins: it's the more precise of the two, and it's
///   always inside the window the user picked anyway, so honouring it can't show
///   them lines older than they asked for.
pub fn log_params(container: &str, opts: &LogStreamOptions) -> LogParams {
    let mut lp = LogParams {
        follow: !opts.previous,
        timestamps: true,
        container: Some(container.to_string()),
        previous: opts.previous,
        ..Default::default()
    };
    lp.tail_lines = opts.tail;

    match (&opts.since_time, opts.since_seconds) {
        (Some(ts), _) => {
            // Parse the resume time; ignore a malformed value rather than failing.
            if let Ok(dt) = DateTime::parse_from_rfc3339(ts) {
                lp.since_time = Some(dt.with_timezone(&Utc));
            }
        }
        (None, Some(secs)) => lp.since_seconds = Some(secs),
        (None, None) => {}
    }
    lp
}

/// Stream a single container's logs, tagging each line with the container name.
#[allow(clippy::too_many_arguments)]
async fn stream_one(
    client: Client,
    app: &Events,
    cid: &Cid,
    stream_id: &str,
    namespace: &str,
    pod: &str,
    container: &str,
    opts: LogStreamOptions,
) -> AppResult<String> {
    let api: Api<Pod> = Api::namespaced(client, namespace);
    let reader = api
        .log_stream(pod, &log_params(container, &opts))
        .await
        .map_err(AppError::from)?;
    let mut lines = reader.lines();

    let line_event = events::stream_channel(events::LOG_LINE_PREFIX, cid, stream_id);
    let mut batch: Vec<LogLine> = Vec::new();
    let mut flush = interval(FLUSH);

    loop {
        tokio::select! {
            next = lines.next() => match next {
                Some(Ok(raw)) => {
                    let mut line = parse_log_line(&raw);
                    line.container = container.to_string();
                    batch.push(line);
                }
                None => {
                    flush_batch(app, &line_event, &mut batch);
                    return Ok("stream ended".to_string());
                }
                Some(Err(e)) => {
                    flush_batch(app, &line_event, &mut batch);
                    return Err(AppError::Other(e.to_string()));
                }
            },
            _ = flush.tick() => flush_batch(app, &line_event, &mut batch),
        }
    }
}

/// Stream every container of the pod, interleaved. One reader task per container
/// feeds a shared channel; the batcher drains it. Reader tasks live in a JoinSet
/// so aborting this stream (dropping the JoinSet) aborts them too.
async fn stream_all(
    client: Client,
    app: &Events,
    cid: &Cid,
    stream_id: &str,
    namespace: &str,
    pod: &str,
    opts: LogStreamOptions,
) -> AppResult<String> {
    // Discover the pod's containers.
    let api: Api<Pod> = Api::namespaced(client.clone(), namespace);
    let pod_obj = api.get(pod).await?;
    let containers: Vec<String> = pod_obj
        .spec
        .map(|s| s.containers.into_iter().map(|c| c.name).collect())
        .unwrap_or_default();
    if containers.is_empty() {
        return Ok("no containers".to_string());
    }

    let (tx, mut rx) = tokio::sync::mpsc::channel::<LogLine>(256);
    let mut readers = tokio::task::JoinSet::new();
    for container in containers {
        let api = api.clone();
        let lp = log_params(&container, &opts);
        let tx = tx.clone();
        let pod_name = pod.to_string();
        readers.spawn(async move {
            if let Ok(reader) = api.log_stream(&pod_name, &lp).await {
                let mut lines = reader.lines();
                while let Some(Ok(raw)) = lines.next().await {
                    let mut line = parse_log_line(&raw);
                    line.container = container.clone();
                    if tx.send(line).await.is_err() {
                        break; // batcher gone
                    }
                }
            }
        });
    }
    drop(tx); // so rx closes once all readers finish

    let line_event = events::stream_channel(events::LOG_LINE_PREFIX, cid, stream_id);
    let mut batch: Vec<LogLine> = Vec::new();
    let mut flush = interval(FLUSH);
    loop {
        tokio::select! {
            got = rx.recv() => match got {
                Some(line) => batch.push(line),
                None => {
                    flush_batch(app, &line_event, &mut batch);
                    return Ok("stream ended".to_string());
                }
            },
            _ = flush.tick() => flush_batch(app, &line_event, &mut batch),
        }
    }
}

// ---------------------------------------------------------------------------
// Workload log bundle (B31)
// ---------------------------------------------------------------------------

/// How often the workload's pod set is re-resolved, so scale-ups join the
/// stream and pods that left drop out (ster n-style, one level up from B7).
const POD_RESOLVE: Duration = Duration::from_secs(15);

/// Follow every pod of a workload (Deployment/StatefulSet/DaemonSet), one log
/// pump per pod, interleaved into a single stream id. The pod set re-resolves
/// on a slow tick; each line carries its `pod` (and `container`) so the UI can
/// tag it. Emits `log-line:{id}` and a final `log-closed:{id}`.
#[allow(clippy::too_many_arguments)]
pub async fn run_workload_log_stream(
    client: Client,
    app: Events,
    cid: Cid,
    stream_id: String,
    kind: String,
    namespace: String,
    name: String,
    opts: LogStreamOptions,
) {
    let closed_event = events::stream_channel(events::LOG_CLOSED_PREFIX, &cid, &stream_id);
    let result =
        workload_stream(client, &app, &cid, &stream_id, &kind, &namespace, &name, opts).await;
    match result {
        Ok(reason) => {
            let _ = app.emit(&closed_event, reason);
        }
        Err(e) => {
            // Surface the API error as the close reason so the UI can show it.
            let _ = app.emit(&closed_event, e.to_string());
        }
    }
}

/// The supervisor: resolve the selector, keep one pump per matching pod running,
/// and multiplex every line into the stream's event. The stream lives until the
/// manager aborts the task (tab close / disconnect); a pod set that shrinks to
/// zero just leaves the stream following an empty set.
#[allow(clippy::too_many_arguments)]
async fn workload_stream(
    client: Client,
    app: &Events,
    cid: &Cid,
    stream_id: &str,
    kind: &str,
    namespace: &str,
    name: &str,
    opts: LogStreamOptions,
) -> AppResult<String> {
    let selector = match workload_selector(client.clone(), kind, namespace, name).await? {
        Some(s) => s,
        // A workload that selects nothing has no pods to stream; ending with a
        // reason beats hanging on an empty stream.
        None => return Ok("workload has no pod selector".to_string()),
    };

    let (tx, mut rx) = tokio::sync::mpsc::channel::<LogLine>(256);
    let mut pumps = HashMap::new();
    let mut tasks = JoinSet::new();
    let line_event = events::stream_channel(events::LOG_LINE_PREFIX, cid, stream_id);
    let mut batch: Vec<LogLine> = Vec::new();
    let mut flush = interval(FLUSH);
    let mut resolve = interval(POD_RESOLVE);

    // Seed the set before the first tick so the stream is live immediately.
    sync_pods(&client, namespace, &selector, &mut pumps, &mut tasks, &tx, &opts).await?;
    resolve.tick().await;

    loop {
        tokio::select! {
            // Scale-ups join and gone pods drop, on the slow tick.
            _ = resolve.tick() => {
                let _ = sync_pods(&client, namespace, &selector, &mut pumps, &mut tasks, &tx, &opts).await;
            }
            _ = tasks.join_next(), if !tasks.is_empty() => {}
            got = rx.recv() => match got {
                Some(line) => batch.push(line),
                // Unreachable while the supervisor holds tx, but if every sender
                // is somehow gone the stream should end rather than hang.
                None => {
                    flush_batch(app, &line_event, &mut batch);
                    return Ok("all pod streams ended".to_string());
                }
            },
            _ = flush.tick() => flush_batch(app, &line_event, &mut batch),
        }
    }
}

/// Re-resolve the workload's pod set: abort pumps for pods that left, spawn
/// pumps for pods that joined. Best-effort — a transient list failure just
/// means the set refreshes on the next tick.
async fn sync_pods(
    client: &Client,
    namespace: &str,
    selector: &str,
    pumps: &mut HashMap<String, AbortHandle>,
    tasks: &mut JoinSet<()>,
    tx: &tokio::sync::mpsc::Sender<LogLine>,
    opts: &LogStreamOptions,
) -> AppResult<()> {
    let pods = list_matching_pods(client.clone(), namespace, selector).await?;
    let current: HashSet<String> = pods.iter().cloned().collect();
    // A pod that left the set drops its pump. Its log stream would end on its
    // own once the pod dies, but a pump for a *replaced* pod could hang, so the
    // abort is what guarantees a gone pod's prefix stops within a tick.
    pumps.retain(|pod, handle| {
        if current.contains(pod) {
            true
        } else {
            handle.abort();
            false
        }
    });
    for pod in &pods {
        if !pumps.contains_key(pod) {
            let api: Api<Pod> = Api::namespaced(client.clone(), namespace);
            let tx = tx.clone();
            let pod_name = pod.clone();
            let opts = opts.clone();
            pumps.insert(
                pod.clone(),
                tasks.spawn(async move {
                    let _ = pump_pod(api, tx, &pod_name, &opts).await;
                }),
            );
        }
    }
    Ok(())
}

/// The names of the pods a label selector matches, in the namespace.
async fn list_matching_pods(client: Client, namespace: &str, selector: &str) -> AppResult<Vec<String>> {
    let api: Api<Pod> = Api::namespaced(client, namespace);
    let list = api.list(&ListParams::default().labels(selector)).await?;
    Ok(list.items.into_iter().filter_map(|p| p.metadata.name).collect())
}

/// One pod's logs, interleaved across its containers, each line tagged with the
/// pod and the container. A pod that died between resolution and pump start is
/// a silent no-op — the next resolve tick drops it from the set.
async fn pump_pod(
    api: Api<Pod>,
    tx: tokio::sync::mpsc::Sender<LogLine>,
    pod: &str,
    opts: &LogStreamOptions,
) -> AppResult<()> {
    let pod_obj = match api.get(pod).await {
        Ok(p) => p,
        Err(_) => return Ok(()),
    };
    let containers: Vec<String> = pod_obj
        .spec
        .map(|s| s.containers.into_iter().map(|c| c.name).collect())
        .unwrap_or_default();
    if containers.is_empty() {
        return Ok(());
    }

    let mut readers = tokio::task::JoinSet::new();
    for container in containers {
        let api = api.clone();
        let lp = log_params(&container, opts);
        let tx = tx.clone();
        let pod_name = pod.to_string();
        let container_name = container.clone();
        readers.spawn(async move {
            if let Ok(reader) = api.log_stream(&pod_name, &lp).await {
                let mut lines = reader.lines();
                while let Some(Ok(raw)) = lines.next().await {
                    let mut line = parse_log_line(&raw);
                    line.container = container_name.clone();
                    line.pod = pod_name.clone();
                    if tx.send(line).await.is_err() {
                        break; // bundle gone
                    }
                }
            }
        });
    }
    while readers.join_next().await.is_some() {}
    Ok(())
}

/// The pod label selector of a workload, as the `k=v,k2=v2` string a ListParams
/// takes, or None when the workload selects nothing (no `matchLabels`).
async fn workload_selector(
    client: Client,
    kind: &str,
    namespace: &str,
    name: &str,
) -> AppResult<Option<String>> {
    let labels = match kind {
        "applications" => return application_selector(namespace, name).map(Some),
        "deployments" => {
            let api: Api<Deployment> = Api::namespaced(client, namespace);
            api.get(name).await?.spec.and_then(|s| s.selector.match_labels)
        }
        "statefulsets" => {
            let api: Api<StatefulSet> = Api::namespaced(client, namespace);
            api.get(name).await?.spec.and_then(|s| s.selector.match_labels)
        }
        "daemonsets" => {
            let api: Api<DaemonSet> = Api::namespaced(client, namespace);
            api.get(name).await?.spec.and_then(|s| s.selector.match_labels)
        }
        other => return Err(AppError::Other(format!("not a loggable workload: {other}"))),
    };
    Ok(labels.map(|m| selector_str(&m)))
}

fn application_selector(namespace: &str, instance: &str) -> AppResult<String> {
    // A label value may contain ._- inside, but a comma or equals sign would
    // change the selector. Reject empty values and require a namespace.
    let bytes = instance.as_bytes();
    let valid = bytes.len() <= 63
        && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
        && bytes.iter().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
    if namespace.is_empty() || !valid {
        return Err(AppError::Other("application logs require a namespace and a valid instance label".into()));
    }
    Ok(format!("app.kubernetes.io/instance={instance}"))
}

/// `{app: wiki, tier: web}` → `"app=wiki,tier=web"`, the form a label selector
/// takes. Iteration order is deterministic (BTreeMap).
fn selector_str(map: &BTreeMap<String, String>) -> String {
    map.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(",")
}

/// Read a Pod's full logs for the requested time window and container generation.
/// An empty container collects every container in labelled blocks.
pub async fn export_pod_text(
    client: Client,
    namespace: &str,
    pod: &str,
    container: &str,
    since_seconds: Option<i64>,
    previous: bool,
) -> AppResult<String> {
    let api: Api<Pod> = Api::namespaced(client, namespace);
    let opts = LogStreamOptions { since_seconds, previous, ..Default::default() };
    let containers = if container.is_empty() {
        api.get(pod)
            .await?
            .spec
            .map(|spec| spec.containers.into_iter().map(|container| container.name).collect::<Vec<_>>())
            .unwrap_or_default()
    } else {
        vec![container.to_owned()]
    };

    let mut out = String::new();
    for name in &containers {
        let mut params = log_params(name, &opts);
        params.follow = false;
        let text = api.logs(pod, &params).await?;
        if containers.len() > 1 {
            out.push_str(&format!("===== container: {name} =====\n"));
        }
        out.push_str(&text);
        if !text.ends_with('\n') {
            out.push('\n');
        }
    }
    Ok(out)
}

/// Read the full logs of every pod a workload selects, labelled by pod and
/// container — the save path for a workload stream (B31), mirroring how
/// `export_logs` labels a pod's containers. No tail cap and no follow: this is
/// the whole log, written once.
pub async fn export_workload_text(
    client: Client,
    kind: &str,
    namespace: &str,
    name: &str,
    since_seconds: Option<i64>,
) -> AppResult<String> {
    let selector = match workload_selector(client.clone(), kind, namespace, name).await? {
        Some(s) => s,
        None => return Err(AppError::Other("workload has no pod selector".to_string())),
    };
    let pods = list_matching_pods(client.clone(), namespace, &selector).await?;
    let api: Api<Pod> = Api::namespaced(client, namespace);
    let opts = LogStreamOptions { tail: None, since_time: None, since_seconds, previous: false };

    let mut out = String::new();
    for pod in &pods {
        let pod_obj = match api.get(pod).await {
            Ok(p) => p,
            Err(_) => continue, // gone mid-export
        };
        let containers: Vec<String> = pod_obj
            .spec
            .map(|s| s.containers.into_iter().map(|c| c.name).collect())
            .unwrap_or_default();
        for container in containers {
            let mut lp = log_params(&container, &opts);
            lp.follow = false;
            let text = api.logs(pod, &lp).await.map_err(AppError::from)?;
            out.push_str(&format!("===== pod: {pod} / container: {container} =====\n"));
            out.push_str(&text);
            if !text.ends_with('\n') {
                out.push('\n');
            }
        }
    }
    Ok(out)
}

/// Emit and clear the batch if non-empty.
fn flush_batch(app: &Events, line_event: &str, batch: &mut Vec<LogLine>) {
    if !batch.is_empty() {
        let _ = app.emit(line_event, LogBatch { lines: std::mem::take(batch) });
    }
}

/// Parse one raw log line (with a leading RFC3339 timestamp from `timestamps:true`)
/// into `{ ts, level, msg }`. Never drops content: an unparseable timestamp leaves
/// the whole line as the message with an empty ts.
pub fn parse_log_line(raw: &str) -> LogLine {
    // kube prefixes "<rfc3339> <message>"; split on the first space.
    let (ts, msg) = match raw.split_once(' ') {
        Some((maybe_ts, rest)) => match DateTime::parse_from_rfc3339(maybe_ts) {
            Ok(dt) => (dt.with_timezone(&Utc).format("%H:%M:%S%.3f").to_string(), rest),
            // No parseable timestamp: keep the whole line as the message.
            Err(_) => (String::new(), raw),
        },
        None => (String::new(), raw),
    };
    LogLine {
        ts, level: detect_level(msg), pattern: super::log_patterns::pattern_id(msg),
        msg: msg.to_string(), container: String::new(), pod: String::new(),
    }
}

/// Detect a log level from the message: a JSON `"level"` field first, then a
/// word-boundary token scan of the head of the line. Returns "" if none found.
fn detect_level(msg: &str) -> &'static str {
    // Only inspect the head — levels appear near the start of a line.
    let mut head_len = msg.len().min(200);
    while !msg.is_char_boundary(head_len) {
        head_len -= 1;
    }
    let head = &msg[..head_len];

    if let Some(l) = json_level(head) {
        return l;
    }

    let upper = head.to_ascii_uppercase();
    // Order matters: error-family first, then warn, info, debug/trace.
    const TOKENS: [(&str, &str); 8] = [
        ("PANIC", "ERROR"),
        ("FATAL", "ERROR"),
        ("ERROR", "ERROR"),
        ("ERR", "ERROR"),
        ("WARNING", "WARN"),
        ("WARN", "WARN"),
        ("INFO", "INFO"),
        ("DEBUG", "DEBUG"),
    ];
    for (needle, level) in TOKENS {
        if contains_word(&upper, needle) {
            return level;
        }
    }
    // TRACE maps to DEBUG (checked last so it can't shadow the others).
    if contains_word(&upper, "TRACE") {
        return "DEBUG";
    }
    ""
}

/// Extract a level from a JSON `"level":"…"` field if present.
fn json_level(head: &str) -> Option<&'static str> {
    let idx = head.find("\"level\"")?;
    // Find the value string after the colon.
    let after = &head[idx + 7..];
    let colon = after.find(':')?;
    let rest = after[colon + 1..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(normalize_level(&rest[..end]))
}

/// Map an arbitrary level word to one of our four buckets (or "").
fn normalize_level(word: &str) -> &'static str {
    match word.to_ascii_uppercase().as_str() {
        "ERROR" | "ERR" | "FATAL" | "PANIC" | "CRITICAL" => "ERROR",
        "WARN" | "WARNING" => "WARN",
        "INFO" | "INFORMATION" | "NOTICE" => "INFO",
        "DEBUG" | "TRACE" | "VERBOSE" => "DEBUG",
        _ => "",
    }
}

/// True if `needle` appears in `haystack` bounded by non-alphanumeric characters
/// (so "ERROR" doesn't match inside "TERROR" and "ERR" doesn't match "ERROR").
fn contains_word(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let i = start + pos;
        let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let after_idx = i + nlen;
        let after_ok = after_idx >= bytes.len() || !bytes[after_idx].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = i + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc3339_prefix_into_hms_millis() {
        let line = parse_log_line("2026-07-15T13:04:05.678901234Z hello world");
        assert_eq!(line.ts, "13:04:05.678");
        assert_eq!(line.msg, "hello world");
    }

    #[test]
    fn line_without_timestamp_keeps_full_message() {
        let line = parse_log_line("no timestamp here");
        assert_eq!(line.ts, "");
        assert_eq!(line.msg, "no timestamp here");
        assert_eq!(line.level, "");
    }

    #[test]
    fn detects_klog_style_levels() {
        assert_eq!(parse_log_line("2026-07-15T13:04:05Z INFO started ok").level, "INFO");
        assert_eq!(parse_log_line("2026-07-15T13:04:05Z ERROR boom").level, "ERROR");
        assert_eq!(parse_log_line("2026-07-15T13:04:05Z WARN careful").level, "WARN");
        assert_eq!(parse_log_line("2026-07-15T13:04:05Z DEBUG noisy").level, "DEBUG");
    }

    #[test]
    fn detects_json_level_field() {
        let l = parse_log_line(r#"2026-07-15T13:04:05Z {"level":"error","msg":"nope"}"#);
        assert_eq!(l.level, "ERROR");
        let w = parse_log_line(r#"2026-07-15T13:04:05Z {"ts":1,"level": "warning"}"#);
        assert_eq!(w.level, "WARN");
    }

    #[test]
    fn word_boundary_avoids_false_positives() {
        // "TERROR" should not be read as ERROR; "information" not as INFO-token
        // via boundaries (it still normalizes via json only). Here plain text:
        assert_eq!(detect_level("the TERROR of substrings"), "");
        assert_eq!(detect_level("reticulating splines"), "");
    }

    #[test]
    fn fatal_and_panic_map_to_error() {
        assert_eq!(detect_level("FATAL could not bind"), "ERROR");
        assert_eq!(detect_level("PANIC nil deref"), "ERROR");
        assert_eq!(detect_level("TRACE entering fn"), "DEBUG");
    }

    // ---- LogParams construction (B29) ----

    /// The default read follows the running container, seeded by tail.
    #[test]
    fn default_params_follow_the_current_container() {
        let lp = log_params("app", &LogStreamOptions { tail: Some(200), ..Default::default() });
        assert!(lp.follow);
        assert!(!lp.previous);
        assert_eq!(lp.tail_lines, Some(200));
        assert_eq!(lp.container.as_deref(), Some("app"));
        assert!(lp.timestamps, "the parser needs the RFC3339 prefix");
    }

    /// A previous read must not follow: that container is dead and will never emit
    /// another line, so following it would hang the task instead of ending it.
    #[test]
    fn previous_never_follows() {
        let lp = log_params("app", &LogStreamOptions { previous: true, ..Default::default() });
        assert!(lp.previous);
        assert!(!lp.follow, "a terminated container is a snapshot, not a stream");
    }

    /// The API rejects since_time and since_seconds together, so only one is set.
    #[test]
    fn since_time_and_since_seconds_are_never_both_sent() {
        let lp = log_params(
            "app",
            &LogStreamOptions {
                since_time: Some("2026-07-17T12:00:00Z".into()),
                since_seconds: Some(300),
                ..Default::default()
            },
        );
        assert!(lp.since_time.is_some());
        assert_eq!(lp.since_seconds, None, "sending both is a 400");
    }

    /// The resume anchor wins, because it's more precise — and it's always inside
    /// the window the user picked, so this can't show them older lines than asked.
    #[test]
    fn the_resume_anchor_wins_over_the_window() {
        let lp = log_params(
            "app",
            &LogStreamOptions {
                since_time: Some("2026-07-17T12:00:00Z".into()),
                ..Default::default()
            },
        );
        assert!(lp.since_time.is_some());
    }

    /// A window with no anchor is the plain "last 5 minutes" case.
    #[test]
    fn a_window_alone_sets_since_seconds() {
        let lp = log_params("app", &LogStreamOptions { since_seconds: Some(300), ..Default::default() });
        assert_eq!(lp.since_seconds, Some(300));
        assert!(lp.since_time.is_none());
    }

    /// A malformed resume anchor is ignored rather than failing the stream — the
    /// worst case is re-showing a few lines, which beats no logs at all.
    #[test]
    fn a_malformed_anchor_is_ignored() {
        let lp = log_params("app", &LogStreamOptions { since_time: Some("nonsense".into()), ..Default::default() });
        assert!(lp.since_time.is_none());
        assert!(lp.follow);
    }

    // ---- workload log bundle (B31) ----

    #[test]
    fn application_logs_select_one_instance_in_a_namespace() {
        assert_eq!(application_selector("staging", "orders.v2").unwrap(), "app.kubernetes.io/instance=orders.v2");
        assert!(application_selector("", "orders").is_err());
        assert!(application_selector("staging", "").is_err());
        assert!(application_selector("staging", "orders,environment=prod").is_err());
    }

    /// A selector map becomes the `k=v,k2=v2` string a ListParams wants,
    /// deterministically ordered.
    #[test]
    fn selector_map_to_string() {
        let mut m = BTreeMap::new();
        m.insert("app".to_string(), "wiki".to_string());
        m.insert("tier".to_string(), "web".to_string());
        assert_eq!(selector_str(&m), "app=wiki,tier=web");
    }

    /// An empty selector map is an empty selector string (selects nothing).
    #[test]
    fn empty_selector_map_is_empty_string() {
        assert_eq!(selector_str(&BTreeMap::new()), "");
    }

    /// A parsed line has no pod until the workload pump tags one; the pod field
    /// serializes away when empty, like container before it.
    #[test]
    fn pod_field_skips_when_empty() {
        let line = parse_log_line("2026-07-15T13:04:05Z hello");
        assert_eq!(line.pod, "");
        let json = serde_json::to_value(&line).unwrap();
        assert!(json.get("pod").is_none());
        assert!(json.get("container").is_none());

        let tagged = LogLine { pod: "wiki-abc123-x1y2".into(), ..line };
        let json = serde_json::to_value(&tagged).unwrap();
        assert_eq!(json["pod"], "wiki-abc123-x1y2");
    }
}
