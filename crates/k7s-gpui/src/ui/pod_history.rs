//! CPU and memory history for the selected Pod.

use gpui::{AnyElement, Context, PathBuilder, Pixels, Rgba, Role, SharedString, Task, canvas, div, point, prelude::*};
use k7s_core::kube::{
    objects,
    promql::{self, PodPoint},
};

use super::Workspace;
use crate::backend::Backend;
use crate::model::Row;
use crate::scale::px;
use crate::theme::{self, Palette};

pub(super) enum History {
    Loading { _task: Task<()> },
    Ready(Vec<PodPoint>),
}

impl Workspace {
    pub(super) fn load_pod_history(&mut self, cx: &mut Context<Self>) {
        self.pod_history = None;
        if self.kind != "pods" || self.demo_yaml.is_some() {
            return;
        }
        let (Some(cid), Some(uid)) = (self.active.clone(), self.selected.clone()) else { return };
        let preferences =
            self.preferences.metrics_preferences_by_cid.as_ref().and_then(|preferences| preferences.get(&cid));
        if preferences.and_then(|preferences| preferences.get("showPods")).and_then(|show| show.as_bool())
            == Some(false)
        {
            return;
        }
        let source = preferences
            .and_then(|preferences| preferences.get("source"))
            .and_then(|source| source.as_str())
            .map(str::to_owned);
        let Some(row) = self.cluster().and_then(|cluster| cluster.rows.get("pods")).and_then(|rows| rows.get(&uid))
        else {
            return;
        };
        let (Some(namespace), name) = (row.namespace.clone(), row.name.clone()) else { return };
        let call = cx.global::<Backend>().query({
            let cid = cid.clone();
            move |manager| async move {
                let client = objects::require_client(&manager, &cid).await.ok()?;
                promql::pod_sparkline(&client, source.as_deref(), &namespace, &name).await.ok()
            }
        });
        let task = cx.spawn(async move |this, cx| {
            let points = call.await.flatten().filter(|points| points.len() >= 2);
            let _ = this.update(cx, |workspace, cx| {
                if workspace.active.as_ref() == Some(&cid)
                    && workspace.kind == "pods"
                    && workspace.selected.as_ref() == Some(&uid)
                {
                    workspace.pod_history = points.map(History::Ready);
                    cx.notify();
                }
            });
        });
        self.pod_history = Some(History::Loading { _task: task });
    }

    pub(super) fn render_pod_history(&self, row: &Row, p: Palette) -> Option<AnyElement> {
        let Some(History::Ready(points)) = &self.pod_history else { return None };
        Some(
            div()
                .flex()
                .gap(px(theme::SPACE_12))
                .px(px(theme::SPACE_8))
                .py(px(theme::SPACE_6))
                .border_b_1()
                .border_color(p.border_default)
                .child(
                    Sparkline {
                        label: "CPU",
                        points: points.iter().map(|point| (point.ts, point.cpu_millis)).collect(),
                        request: (row.requests.cpu_millis > 0).then_some(row.requests.cpu_millis as f64),
                        limit: row.limits.cpu_millis.map(|value| value as f64),
                        color: p.focus,
                        format: cpu,
                    }
                    .render(p),
                )
                .child(
                    Sparkline {
                        label: "Memory",
                        points: points.iter().map(|point| (point.ts, point.mem_bytes)).collect(),
                        request: (row.requests.memory_bytes > 0).then_some(row.requests.memory_bytes as f64),
                        limit: row.limits.memory_bytes.map(|value| value as f64),
                        color: p.progress_complete,
                        format: memory,
                    }
                    .render(p),
                )
                .into_any_element(),
        )
    }
}

fn cpu(value: f64) -> String {
    if value < 1000. { format!("{value:.0}m") } else { format!("{:.1} cores", value / 1000.) }
}

fn memory(value: f64) -> String {
    let mib = value / 1048576.;
    if mib < 1024. { format!("{mib:.0} MiB") } else { format!("{:.1} GiB", mib / 1024.) }
}

struct Sparkline {
    label: &'static str,
    points: Vec<(i64, f64)>,
    request: Option<f64>,
    limit: Option<f64>,
    color: Rgba,
    format: fn(f64) -> String,
}

impl Sparkline {
    fn render(self, p: Palette) -> impl IntoElement {
        let Self { label, points, request, limit, color, format } = self;
        let (end, latest) = points.last().copied().unwrap_or_default();
        let start = points.first().map_or(end, |(time, _)| *time);
        let duration = (end - start).max(1) as f64;
        let maximum = points.iter().map(|(_, value)| *value).chain(request).chain(limit).fold(1.0, f64::max);
        let ratio = limit.filter(|value| *value > 0.).map_or(0., |limit| latest / limit);
        let color = if ratio > 0.95 {
            p.status_error
        } else if ratio > 0.8 {
            p.status_warn
        } else {
            color
        };
        let value = format(latest);
        let mut description = format!("{label} history. Current {value}");
        if let Some(request) = request {
            description.push_str(&format!(". Request {}", format(request)));
        }
        if let Some(limit) = limit {
            description.push_str(&format!(". Limit {}", format(limit)));
        }
        let chart = div()
            .id(SharedString::from(format!("pod-history-{label}")))
            .role(Role::Image)
            .aria_label(description.clone())
            .flex()
            .flex_col()
            .w(px(126.))
            .gap(px(theme::SPACE_2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(theme::TEXT_CAPTION))
                    .child(div().text_color(p.text_muted).child(label))
                    .child(div().text_color(p.text_primary).child(value)),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let inset = px(2.);
                        let left = bounds.origin.x + inset;
                        let right = bounds.right() - inset;
                        let bottom = bounds.bottom() - inset;
                        let width = right - left;
                        let height = bounds.size.height - inset * 2.;
                        let y = |value: f64| bottom - height * (value.max(0.) / maximum) as f32;
                        let mut stroke = PathBuilder::stroke(px(1.2));
                        let mut fill = PathBuilder::fill();
                        fill.move_to(point(left, bottom));
                        for (index, &(time, value)) in points.iter().enumerate() {
                            let x = left + width * ((time - start) as f64 / duration) as f32;
                            let point = point(x, y(value));
                            if index == 0 {
                                stroke.move_to(point)
                            } else {
                                stroke.line_to(point)
                            }
                            fill.line_to(point);
                        }
                        fill.line_to(point(right, bottom));
                        fill.close();
                        if let Ok(fill) = fill.build() {
                            window.paint_path(fill, color.opacity(0.16));
                        }
                        for (value, line_color, dashes) in
                            [(request, p.text_muted, &[px(3.), px(2.)][..]), (limit, p.status_error, &[] as &[Pixels])]
                        {
                            if let Some(value) = value {
                                let mut reference = PathBuilder::stroke(px(1.));
                                if !dashes.is_empty() {
                                    reference = reference.dash_array(dashes);
                                }
                                reference.move_to(point(left, y(value)));
                                reference.line_to(point(right, y(value)));
                                if let Ok(reference) = reference.build() {
                                    window.paint_path(reference, line_color.opacity(0.70));
                                }
                            }
                        }
                        if let Ok(stroke) = stroke.build() {
                            window.paint_path(stroke, color);
                        }
                    },
                )
                .w_full()
                .h(px(25.)),
            );
        mkit::tooltip::Tooltip::new(description, chart).id(SharedString::from(format!("pod-history-tooltip-{label}")))
    }
}
