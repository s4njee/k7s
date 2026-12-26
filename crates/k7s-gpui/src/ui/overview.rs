use gpui::{AnyElement, Context, Div, FontWeight, Role, SharedString, div, prelude::*, relative};
use k7s_core::kube::{objects, overview};

use super::{Workspace, widgets};
use crate::backend::Backend;
use crate::dashboard::{self, Target};
use crate::model::Tone;
use crate::scale::px;
use crate::theme::{self, Palette};

impl Workspace {
    pub(super) fn load_capacity(&mut self, cx: &mut Context<Self>) {
        self.capacity = None;
        let Some(cid) = self.active.clone().filter(|_| self.demo_yaml.is_none()) else { return };
        let call = cx.global::<Backend>().call({
            let cid = cid.clone();
            move |manager| async move {
                let client = objects::require_client(&manager, &cid).await.ok()?;
                overview::cluster_overview(client).await.ok()
            }
        });
        cx.spawn(async move |this, cx| {
            let Some(capacity) = call.await.flatten() else { return };
            let _ = this.update(cx, |workspace, cx| {
                if workspace.active.as_ref() == Some(&cid) && workspace.kind == "overview" {
                    workspace.capacity = Some((cid, capacity));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn jump_to(&mut self, target: Target, cx: &mut Context<Self>) {
        let uid = self.cluster().and_then(|cluster| {
            cluster
                .rows_of(&target.kind)
                .find(|row| row.name == target.name && row.namespace == target.namespace)
                .map(|row| row.uid.clone())
        });
        self.select_kind(target.kind.clone(), cx);
        self.filter.clear();
        self.search.update(cx, |field, cx| field.set_query("", cx));
        if let Some(namespace) = &target.namespace
            && self.namespace.as_deref().is_some_and(|current| current != namespace.as_ref())
        {
            self.namespace = Some(namespace.to_string());
        }
        if let Some(uid) = uid {
            self.select_row(uid, cx);
        } else if self.cluster().is_some_and(|cluster| !cluster.rows.contains_key(&target.kind)) {
            self.defer_navigation(target);
        }
    }

    pub(super) fn defer_navigation(&mut self, target: Target) {
        self.pending_navigation = Some((target, std::time::Instant::now() + std::time::Duration::from_secs(15)));
    }

    pub(super) fn resolve_navigation(&mut self, cx: &mut Context<Self>) {
        let Some((target, until)) = self.pending_navigation.as_ref() else { return };
        if std::time::Instant::now() >= *until {
            self.pending_navigation = None;
            return;
        }
        let Some(rows) = self.cluster().and_then(|cluster| cluster.rows.get(&target.kind)) else { return };
        let uid = rows.values().find(|row| row.name == target.name && row.namespace == target.namespace)
            .map(|row| row.uid.clone());
        if let Some(uid) = uid {
            self.pending_navigation = None;
            self.select_row(uid, cx);
        }
    }

    pub(super) fn render_cluster_overview(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(cluster) = self.cluster() else {
            let message = self.connecting.as_ref().map_or_else(
                || "Choose a kubeconfig context in the sidebar.".into(),
                |context| format!("Connecting to {context}…"),
            );
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.text_muted)
                .child(message)
                .into_any_element();
        };
        let status = cluster.status.as_ref();
        let capacity =
            self.capacity.as_ref().and_then(|(cid, capacity)| (self.active.as_ref() == Some(cid)).then_some(capacity));
        let requests = dashboard::pod_requests(cluster);
        let mut nodes: Vec<_> = cluster.rows_of("nodes").collect();
        nodes.sort_by(|a, b| a.name.cmp(&b.name));
        let (degraded, healthy) = [("deployments", 2), ("statefulsets", 2), ("daemonsets", 3), ("replicasets", 4)]
            .into_iter()
            .flat_map(|(kind, column)| cluster.rows_of(kind).filter_map(move |row| row.cells.get(column)))
            .fold((0, 0), |(degraded, healthy), cell| match cell.tone {
                Tone::Warn | Tone::Err => (degraded + 1, healthy),
                _ if !cell.text.is_empty() && cell.text != "—" => (degraded, healthy + 1),
                _ => (degraded, healthy),
            });

        let ready = status.map_or_else(
            || "Waiting for cluster status".into(),
            |status| format!("{}/{} ready", status.nodes_ready, status.nodes_total),
        );
        let mut node_card = section("Nodes", p).child(div().text_color(p.text_secondary).child(ready));
        for node in nodes.iter().take(12) {
            let state = node.cells.get(1);
            let value = state.map_or_else(|| "Unknown".into(), |cell| cell.text.clone());
            let tone = state.map_or(Tone::Muted, |cell| cell.tone);
            let target = Target { kind: "nodes".into(), name: node.name.clone(), namespace: None };
            node_card = node_card.child(
                widgets::keyboard_control(
                    widgets::row(SharedString::from(format!("overview-node-{}", node.uid)), false, p),
                    Role::Button,
                    p,
                )
                .child(div().flex_1().truncate().child(node.name.clone()))
                .child(div().text_color(status_color(tone, p)).child(value))
                .on_click(cx.listener(move |this, _, _, cx| this.jump_to(target.clone(), cx))),
            );
        }
        if nodes.len() > 12 {
            node_card = node_card.child(
                widgets::keyboard_control(widgets::row("overview-all-nodes", false, p), Role::Button, p)
                    .text_color(p.accent_text)
                    .child("Open Nodes")
                    .on_click(cx.listener(|this, _, _, cx| this.select_kind("nodes".into(), cx))),
            );
        }

        let mut problems = section("Problems", p);
        if self.problems.rows.is_empty() {
            problems = problems.child(div().text_color(p.text_muted).child("No problems reported"));
        }
        for problem in self.problems.rows.iter().take(5) {
            let uid = problem.uid.clone();
            let severity = &problem.cells[0];
            let reason = problem.cells[3].text.clone();
            problems = problems.child(
                widgets::keyboard_control(
                    widgets::row(SharedString::from(format!("overview-problem-{uid}")), false, p),
                    Role::Button,
                    p,
                )
                .child(div().text_color(status_color(severity.tone, p)).child(severity.text.clone()))
                .child(div().flex_1().min_w_0().truncate().child(problem.name.clone()))
                .child(div().flex_1().min_w_0().truncate().text_color(p.text_muted).child(reason))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(target) = this.problems.target(&uid).cloned() {
                        this.jump_to(target, cx);
                    }
                })),
            );
        }
        problems = problems.child(
            widgets::keyboard_control(widgets::row("overview-all-problems", false, p), Role::Button, p)
                .aria_label("Open Problems")
                .text_color(p.accent_text)
                .child("Open Problems")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.filter.clear();
                    this.search.update(cx, |field, cx| field.set_query("", cx));
                    this.namespace = None;
                    this.select_kind("problems".into(), cx);
                })),
        );

        let warnings = dashboard::warning_count(cluster, self.now);
        let mut consumers = section("Top CPU consumers", p);
        let usage = dashboard::cpu_consumers(cluster);
        if usage.is_empty() {
            consumers = consumers.child(div().text_color(p.text_muted).child("Pod metrics unavailable"));
        }
        for (pod, value) in usage {
            consumers = consumers.child(
                div().flex().gap(px(theme::SPACE_8)).child(div().flex_1().truncate().child(pod.to_owned())).child(
                    div().text_color(p.text_muted).child(format!(
                        "{} m · {}",
                        value.cpu_millis,
                        memory(value.mem_bytes)
                    )),
                ),
            );
        }

        div()
            .id("cluster-overview")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(theme::SPACE_12))
            .p(px(theme::SPACE_16))
            .children(status.filter(|status| status.stale).map(|_| {
                widgets::banner(
                    "Cluster unreachable".to_owned(),
                    Some("Showing the last available cluster data.".into()),
                    p.error_tint,
                    p.error_text,
                    p,
                )
            }))
            .child(
                section("Capacity", p).child(
                    div()
                        .flex()
                        .gap(px(theme::SPACE_12))
                        .child(gauge(
                            "CPU",
                            requests.cpu_millis,
                            capacity.map(|x| x.cpu_allocatable_millis),
                            status.and_then(|s| s.cpu_percent),
                            |v| format!("{v} m"),
                            p,
                        ))
                        .child(gauge(
                            "Memory",
                            requests.memory_bytes,
                            capacity.map(|x| x.mem_allocatable_bytes),
                            status.and_then(|s| s.mem_percent),
                            memory,
                            p,
                        )),
                ),
            )
            .child(div().flex().gap(px(theme::SPACE_12)).child(node_card.flex_1()).child(problems.flex_1()))
            .child(
                div()
                    .flex()
                    .gap(px(theme::SPACE_12))
                    .child(
                        section("Workloads", p)
                            .flex_1()
                            .child(div().text_color(p.progress_complete).child(format!("{healthy} healthy")))
                            .child(div().text_color(p.status_warn).child(format!("{degraded} degraded"))),
                    )
                    .child(section("Warning events", p).flex_1().child(format!("{warnings} in the last 24 hours"))),
            )
            .child(consumers)
            .into_any_element()
    }
}

fn section(title: &'static str, p: Palette) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_8))
        .p(px(theme::SPACE_12))
        .rounded(px(theme::RADIUS_CARD))
        .bg(p.bg_elevated)
        .child(div().font_weight(FontWeight::MEDIUM).child(title))
}

fn status_color(status: Tone, p: Palette) -> gpui::Rgba {
    match status {
        Tone::Ok => p.progress_complete,
        Tone::Warn => p.status_warn,
        Tone::Err => p.status_error,
        _ => p.text_muted,
    }
}

fn gauge(
    label: &'static str,
    requested: i64,
    capacity: Option<i64>,
    usage: Option<f64>,
    format: fn(i64) -> String,
    p: Palette,
) -> Div {
    let fraction = capacity.filter(|total| *total > 0).map(|total| (requested as f32 / total as f32).clamp(0., 1.));
    let request = match capacity {
        Some(total) => format!("{} of {} requested", format(requested), format(total)),
        None => format!("{} requested · capacity unavailable", format(requested)),
    };
    let current = usage.map_or_else(|| "No usage metrics".into(), |percent| format!("{percent:.1}% used"));
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_4))
        .child(div().text_color(p.text_primary).child(label))
        .child(
            div().h(px(4.)).rounded(px(theme::RADIUS_CHIP)).bg(p.bg_track).children(
                fraction.map(|ratio| {
                    div().w(relative(ratio)).h_full().rounded(px(theme::RADIUS_CHIP)).bg(p.progress_active)
                }),
            ),
        )
        .child(div().text_color(p.text_muted).child(request))
        .child(div().text_color(p.text_muted).child(current))
}

fn memory(bytes: i64) -> String {
    format!("{:.1} MiB", bytes as f64 / (1024. * 1024.))
}
