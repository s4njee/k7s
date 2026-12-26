//! The selected resource's read-only log view. Dropping its session aborts the stream.

use std::collections::VecDeque;

use chrono::{DateTime, Utc};
use gpui::{
    AnyElement, Context, Role, ScrollStrategy, SharedString, UniformListScrollHandle, div, prelude::*, uniform_list,
};
use k7s_core::kube::{events, log_patterns::{self, PatternCounts}, logs, objects};
use k7s_core::prefs::Prefs;
use serde::Deserialize;
use serde_json::Value;

use super::{Workspace, widgets};
use super::log_json::JsonTree;
use crate::backend::{AbortTask, Backend};
use crate::scale::px;
use crate::theme::{self, Palette};

#[derive(Deserialize)]
struct Line {
    ts: String,
    level: String,
    msg: String,
    pattern: Option<String>,
    #[serde(default)]
    container: String,
    #[serde(default)]
    pod: String,
}

#[derive(Deserialize)]
struct Batch {
    lines: Vec<Line>,
}

enum Status {
    Connecting,
    Streaming,
    Paused,
    Closed(SharedString),
}

pub(super) fn has_logs(kind: &str) -> bool {
    matches!(kind, "pods" | "deployments" | "statefulsets" | "daemonsets")
}

#[derive(Clone)]
struct Target {
    cid: String,
    kind: String,
    namespace: String,
    name: String,
}

#[derive(Clone, Default)]
pub(super) struct Options {
    container: String,
    previous: bool,
    window: usize,
}

const WINDOWS: [(&str, Option<i64>); 4] =
    [("All time", None), ("5m", Some(300)), ("1h", Some(3600)), ("24h", Some(86400))];

struct Stream {
    id: String,
    line_event: String,
    end_event: String,
    task: Option<AbortTask>,
}

pub(super) struct LogSession {
    key: u64,
    target: Target,
    options: Options,
    stream: Option<Stream>,
    status: Status,
    data: VecDeque<Line>,
    patterns: PatternCounts,
    anomalies_only: bool,
    json_tree: Option<JsonTree>,
    last_activity: Option<DateTime<Utc>>,
    capacity: usize,
    saving: bool,
    save_note: Option<SharedString>,
    scroll: UniformListScrollHandle,
}

impl LogSession {
    pub(super) fn is_streaming(&self) -> bool {
        self.stream.is_some()
    }

    #[cfg(all(feature = "snapshot", target_os = "macos"))]
    pub(super) fn has_output(&self) -> bool {
        !self.data.is_empty()
    }

    fn new(key: u64, target: Target, options: Options, capacity: usize) -> Self {
        Self {
            key,
            target,
            options,
            stream: None,
            status: Status::Connecting,
            data: VecDeque::new(),
            patterns: PatternCounts::default(),
            anomalies_only: false,
            json_tree: None,
            last_activity: None,
            capacity,
            saving: false,
            save_note: None,
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub(super) fn set_capacity(&mut self, capacity: usize) {
        self.capacity = capacity;
        for line in self.data.drain(..self.data.len().saturating_sub(capacity)) {
            if let Some(pattern) = line.pattern {
                self.patterns.remove(&pattern);
            }
        }
    }

    fn append(&mut self, lines: Vec<Line>) {
        for mut line in lines {
            let pattern = line.pattern.get_or_insert_with(|| log_patterns::pattern_id(&line.msg));
            self.patterns.add(pattern);
            self.data.push_back(line);
        }
        self.set_capacity(self.capacity);
        self.status = Status::Streaming;
        self.last_activity = Some(Utc::now());
    }

    fn is_anomaly(&self, line: &Line) -> bool {
        line.pattern.as_deref().is_some_and(|pattern| self.patterns.is_anomaly(pattern))
    }
}

impl Workspace {
    pub(super) fn open_logs(&mut self, options: Options, cx: &mut Context<Self>) {
        self.log_session = None;
        if !has_logs(&self.kind) || self.demo_yaml.is_some() {
            cx.notify();
            return;
        }
        let (Some(cid), Some(uid)) = (self.active.clone(), self.selected.as_ref()) else { return };
        let Some(row) = self.cluster().and_then(|cluster| cluster.rows.get(&self.kind)).and_then(|rows| rows.get(uid))
        else {
            return;
        };
        let Some(namespace) = &row.namespace else { return };
        let target =
            Target { cid, kind: self.kind.clone(), namespace: namespace.to_string(), name: row.name.to_string() };
        self.log_seq += 1;
        self.log_session = Some(LogSession::new(self.log_seq, target, options, self.preferences.log_lines() as usize));
        self.start_log_stream(cx);
    }

    fn toggle_log_timestamps(&mut self, cx: &mut Context<Self>) {
        let timestamps = !self.preferences.show_timestamps.unwrap_or(true);
        let Some(path) = &self.preferences_path else {
            self.preferences.show_timestamps = Some(timestamps);
            cx.notify();
            return;
        };
        match Prefs::update(path, |prefs| prefs.show_timestamps = Some(timestamps)) {
            Ok(prefs) => self.preferences = prefs,
            Err(error) => {
                if let Some(session) = &mut self.log_session {
                    session.save_note = Some(error.to_string().into());
                }
            }
        }
        cx.notify();
    }

    fn start_log_stream(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.log_session else { return };
        self.log_seq += 1;
        let id = format!("gpui-{}", self.log_seq);
        let target = session.target.clone();
        let options = session.options.clone();
        let tail = i64::from(self.preferences.log_lines());
        let since_time = session.last_activity.map(|time| time.to_rfc3339());
        session.stream = Some(Stream {
            line_event: events::stream_channel(events::LOG_LINE_PREFIX, &target.cid, &id),
            end_event: events::stream_channel(events::LOG_CLOSED_PREFIX, &target.cid, &id),
            id: id.clone(),
            task: None,
        });
        session.status = Status::Connecting;
        let call = cx.global::<Backend>().call({
            let id = id.clone();
            move |manager| async move {
                let Target { cid, kind, namespace, name } = target;
                let client = objects::require_client(&manager, &cid).await.map_err(|error| error.envelope().message)?;
                let sink = manager.events();
                let opts = logs::LogStreamOptions {
                    tail: since_time.is_none().then_some(tail),
                    since_time,
                    since_seconds: WINDOWS[options.window].1,
                    previous: options.previous,
                };
                let task = if kind == "pods" {
                    tokio::spawn(logs::run_log_stream(client, sink, cid, id, namespace, name, options.container, opts))
                } else {
                    tokio::spawn(logs::run_workload_log_stream(client, sink, cid, id, kind, namespace, name, opts))
                };
                Ok::<_, String>(AbortTask(task.abort_handle()))
            }
        });

        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                let Some(session) = &mut workspace.log_session else { return };
                let Some(stream) = session.stream.as_mut().filter(|stream| stream.id == id) else { return };
                match result {
                    Some(Ok(task)) => stream.task = Some(task),
                    Some(Err(message)) => {
                        session.stream = None;
                        session.status = Status::Closed(message.into());
                    }
                    None => {
                        session.stream = None;
                        session.status = Status::Closed("The log request was cancelled.".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn toggle_follow(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.log_session else { return };
        if session.stream.take().is_some() {
            session.status = Status::Paused;
            cx.notify();
        } else {
            self.start_log_stream(cx);
            self.follow_logs();
        }
    }

    pub(super) fn handle_log_event(&mut self, name: &str, payload: &Value) {
        let Some(session) = self.log_session.as_mut() else { return };
        let Some(stream) = &session.stream else { return };
        if name == stream.line_event {
            if let Ok(batch) = Batch::deserialize(payload) {
                session.append(batch.lines);
                self.follow_logs();
            }
        } else if name == stream.end_event {
            let reason = payload.as_str().filter(|reason| !reason.is_empty()).unwrap_or("Log stream closed.");
            let note = match (session.options.previous, reason) {
                (true, "stream ended") => "End of previous container logs.",
                _ => reason,
            };
            session.status = Status::Closed(note.to_owned().into());
            session.stream = None;
        }
    }

    pub(super) fn close_missing_logs(&mut self) {
        if self.log_session.is_some()
            && !self.selected.as_ref().is_some_and(|uid| {
                self.cluster()
                    .and_then(|cluster| cluster.rows.get(&self.kind))
                    .is_some_and(|rows| rows.contains_key(uid))
            })
        {
            self.log_session = None;
        }
    }

    pub(super) fn follow_logs(&self) {
        if let Some(session) = self.log_session.as_ref().filter(|session| session.is_streaming()) {
            let count = log_indices(session, &self.log_filter).len();
            if count > 0 {
                session.scroll.scroll_to_item(count - 1, ScrollStrategy::Bottom);
            }
        }
    }

    pub(super) fn show_log_json(&mut self, message: &str, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.log_session {
            session.json_tree = Some(JsonTree::new(message));
            cx.notify();
        }
    }

    pub(super) fn close_log_json(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.log_session {
            session.json_tree = None;
            cx.notify();
        }
    }

    pub(super) fn toggle_log_json_key(&mut self, path: Vec<String>, cx: &mut Context<Self>) {
        if let Some(tree) = self.log_session.as_mut().and_then(|session| session.json_tree.as_mut()) {
            tree.toggle(path);
            cx.notify();
        }
    }

    fn save_logs(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.log_session.as_mut().filter(|session| !session.saving) else { return };
        let key = session.key;
        let target = session.target.clone();
        let options = session.options.clone();
        let label = if options.container.is_empty() { "all" } else { &options.container };
        let suffix = if options.previous { ".previous.log" } else { ".log" };
        let name = format!("{}.{label}{suffix}", target.name);
        let directory = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir);
        let picker = cx.prompt_for_new_path(&directory, Some(&name));
        session.saving = true;
        session.save_note = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let note = match picker.await {
                Ok(Ok(Some(path))) => {
                    let call = cx.update(|cx| {
                        cx.global::<Backend>().call(move |manager| async move {
                            let Target { cid, kind, namespace, name } = target;
                            let client = objects::require_client(&manager, &cid)
                                .await
                                .map_err(|error| error.envelope().message)?;
                            let since = WINDOWS[options.window].1;
                            let text = if kind == "pods" {
                                logs::export_pod_text(
                                    client,
                                    &namespace,
                                    &name,
                                    &options.container,
                                    since,
                                    options.previous,
                                )
                                .await
                            } else {
                                logs::export_workload_text(client, &kind, &namespace, &name, since).await
                            }
                            .map_err(|error| error.envelope().message)?;
                            let count = text.lines().count();
                            std::fs::write(path, text).map_err(|error| error.to_string())?;
                            Ok::<_, String>(count)
                        })
                    });
                    match call.await {
                        Some(Ok(count)) => Some(format!("Saved {count} lines").into()),
                        Some(Err(error)) => Some(format!("Save failed: {error}").into()),
                        None => Some("The log export was cancelled.".into()),
                    }
                }
                Ok(Err(error)) => Some(format!("Save failed: {error}").into()),
                Ok(Ok(None)) | Err(_) => None,
            };
            let _ = this.update(cx, |workspace, cx| {
                if let Some(session) = workspace.log_session.as_mut().filter(|session| session.key == key) {
                    session.saving = false;
                    session.save_note = note;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn render_logs(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = &self.log_session else {
            let state = if self.demo_yaml.is_some() {
                "Connect to a live cluster to stream logs."
            } else {
                "Waiting for logs…"
            };
            return div().p(px(theme::SPACE_12)).text_color(p.text_muted).child(state).into_any_element();
        };
        let pod = session.target.kind == "pods";
        let containers = self
            .selected
            .as_ref()
            .and_then(|uid| self.cluster()?.rows.get("pods")?.get(uid))
            .map(|row| row.containers.as_slice())
            .unwrap_or_default();
        let options = &session.options;
        let container_buttons = std::iter::once(SharedString::default())
            .chain(containers.iter().cloned())
            .enumerate()
            .map(|(index, container)| {
                let label = if container.is_empty() { "All containers".into() } else { container.clone() };
                let selected = container.as_ref() == options.container;
                let opts = Options { container: container.to_string(), ..options.clone() };
                widgets::keyboard_control(
                    widgets::segment(("log-container", index), label, selected, p),
                    Role::Button,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !selected {
                        this.open_logs(opts.clone(), cx);
                    }
                }))
            });
        let previous = options.previous;
        let following = session.is_streaming();
        let previous_options = Options { previous: !previous, ..options.clone() };
        let windows = WINDOWS.into_iter().enumerate().map(|(index, (label, _))| {
            let selected = options.window == index;
            let opts = Options { window: index, ..options.clone() };
            widgets::keyboard_control(widgets::segment(("log-window", index), label, selected, p), Role::Button, p)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !selected {
                        this.open_logs(opts.clone(), cx);
                    }
                }))
        });
        let state = match &session.status {
            Status::Connecting => "Connecting…".into(),
            Status::Streaming if previous => "Previous container logs".into(),
            Status::Streaming => "Streaming".into(),
            Status::Paused => "Paused".into(),
            Status::Closed(reason) => reason.clone(),
        };
        let timestamps = self.preferences.show_timestamps.unwrap_or(true);
        let controls = div()
            .flex()
            .flex_col()
            .gap(px(theme::SPACE_4))
            .p(px(theme::SPACE_8))
            .border_b_1()
            .border_color(p.border_default)
            .children(pod.then(|| div().flex().flex_wrap().gap(px(theme::SPACE_4)).children(container_buttons)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE_6))
                    .child(div().flex_1().min_w_0().child(self.log_search.clone()))
                    .children(pod.then(|| {
                        widgets::keyboard_control(
                            widgets::segment("previous-logs", "Previous", previous, p),
                            Role::Button,
                            p,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.open_logs(previous_options.clone(), cx)))
                    }))
                    .children((!previous).then(|| {
                        let label = if following { "Pause" } else { "Follow" };
                        widgets::keyboard_control(widgets::segment("follow-logs", label, following, p), Role::Button, p)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_follow(cx)))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(theme::SPACE_4))
                    .children(windows)
                    .child(
                        widgets::keyboard_control(
                            widgets::segment("log-anomalies", "Anomalies only", session.anomalies_only, p),
                            Role::Button, p,
                        ).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(session) = &mut this.log_session {
                                session.anomalies_only = !session.anomalies_only;
                                this.follow_logs();
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        widgets::keyboard_control(
                            widgets::segment("log-timestamps", "Timestamps", timestamps, p),
                            Role::Button,
                            p,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_log_timestamps(cx))),
                    )
                    .child(
                        widgets::keyboard_control(
                            widgets::segment("save-logs", if session.saving { "Saving…" } else { "Save" }, false, p),
                            Role::Button,
                            p,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.save_logs(cx))),
                    ),
            )
            .child(div().text_color(p.text_muted).truncate().child(state))
            .children(session.save_note.as_ref().map(|note| div().text_color(p.text_muted).child(note.clone())));

        let visible = log_indices(session, &self.log_filter);
        let widest_line = visible
            .iter()
            .enumerate()
            .max_by_key(|(_, index)| {
                let line = &session.data[**index];
                usize::from(timestamps) * line.ts.chars().count()
                    + pod_tag(&line.pod).chars().count()
                    + line.container.chars().count()
                    + line.msg.chars().count()
            })
            .map(|(index, _)| index);
        let empty_search = visible.is_empty() && (!self.log_filter.trim().is_empty() || session.anomalies_only) && !session.data.is_empty();
        let rows = uniform_list(
            "resource-log-lines",
            visible.len(),
            cx.processor(move |workspace, range: std::ops::Range<usize>, _, cx| {
                let Some(session) = &workspace.log_session else { return Vec::new() };
                range
                    .filter_map(|index| Some((index, session.data.get(*visible.get(index)?)?)))
                    .map(|(index, line)| {
                        let color = match line.level.as_str() {
                            "ERROR" => p.status_error,
                            "WARN" => p.status_warn,
                            _ => p.text_secondary,
                        };
                        div()
                            .h(px(theme::H_ROW))
                            .border_l_2()
                            .border_color(if session.is_anomaly(line) { p.status_warn } else { p.bg_elevated })
                            .px(px(theme::SPACE_8))
                            .flex()
                            .items_center()
                            .gap(px(theme::SPACE_8))
                            .whitespace_nowrap()
                            .children(
                                timestamps.then(|| div().flex_none().text_color(p.text_faint).child(line.ts.clone())),
                            )
                            .children((!line.pod.is_empty()).then(|| {
                                div()
                                    .flex_none()
                                    .text_color(p.text_muted)
                                    .child(pod_tag(&line.pod).to_owned())
                            }))
                            .children(
                                (!line.container.is_empty())
                                    .then(|| div().flex_none().text_color(p.text_muted).child(line.container.clone())),
                            )
                            .children(line.msg.trim_start().starts_with(['{', '[']).then(|| {
                                let message = line.msg.clone();
                                widgets::keyboard_control(
                                    widgets::segment(("log-json", index), "JSON", false, p), Role::Button, p,
                                ).flex_none().on_click(cx.listener(move |this, _, _, cx| this.show_log_json(&message, cx)))
                            }))
                            .child(div().flex_none().text_color(color).child(line.msg.clone()))
                    })
                    .collect()
            }),
        )
        .track_scroll(&session.scroll)
        .with_width_from_item(widest_line)
        .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
        .flex_1()
        .min_h_0()
        .font_family(theme::FONT_MONO)
        .text_size(px(theme::TEXT_MONO));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(controls)
            .children(
                empty_search
                    .then(|| div().p(px(theme::SPACE_8)).text_color(p.text_muted).child("No lines match the filter.")),
            )
            .child(rows)
            .children(session.json_tree.as_ref().map(|tree| tree.render(p, cx)))
            .into_any_element()
    }
}

fn pod_tag(name: &str) -> &str {
    name.rsplit('-').next().unwrap_or(name)
}

fn log_indices(session: &LogSession, filter: &str) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    session.data
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            ((!session.anomalies_only || session.is_anomaly(line)) && (needle.is_empty()
                || [&line.msg, &line.level, &line.container, &line.pod]
                    .iter()
                    .any(|value| value.to_lowercase().contains(&needle))))
            .then_some(index)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buffer_drops_oldest_lines_and_filters_case_insensitively() {
        let target =
            Target { cid: "kind-fixture".into(), kind: "pods".into(), namespace: "default".into(), name: "app".into() };
        let mut session = LogSession::new(1, target, Options::default(), 60);
        let lines = (0..62)
            .map(|index| Line {
                ts: String::new(),
                level: "INFO".into(),
                container: "app".into(),
                pod: String::new(),
                msg: format!("Line {index}"),
                pattern: None,
            })
            .collect();
        session.append(lines);
        assert_eq!(session.data.len(), 60);
        assert_eq!(session.data.front().unwrap().msg, "Line 2");
        assert_eq!(log_indices(&session, "LiNe 61"), vec![59]);
        session.set_capacity(50);
        assert_eq!(session.data.front().unwrap().msg, "Line 12");
    }
}
