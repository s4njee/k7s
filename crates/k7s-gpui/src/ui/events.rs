//! Event cards and a clipped, zoomable timeline for the selected object.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use chrono::{DateTime, Utc};
use gpui::{
    AnyElement, Bounds, Context, MouseButton, Pixels, Role, ScrollHandle, SharedString, Task, canvas, div, prelude::*,
    relative,
};
use k7s_core::kube::{
    mutations::Target,
    resource_events::{self, EventItem},
};

use super::{DetailTab, Workspace, widgets};
use crate::backend::Backend;
use crate::scale::px;
use crate::theme::{self, Palette};

pub(super) enum State {
    Loading { _task: Task<()> },
    Ready(Viewer),
    Failed(SharedString),
}

pub(super) struct Viewer {
    pub(super) items: Vec<EventItem>,
    timeline: bool,
    zoom: f32,
    offset: f32,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<(Pixels, f32)>,
    scroll: ScrollHandle,
    start: i64,
    end: i64,
}

impl Viewer {
    fn new(items: Vec<EventItem>) -> Self {
        let now = Utc::now().timestamp();
        let mut timestamps = items.iter().filter_map(|event| event.timestamp.map(|time| time.timestamp()));
        let end = timestamps.clone().max().unwrap_or(now);
        let start = timestamps.next().map_or(end, |first| timestamps.fold(first, i64::min)).min(end - 300);
        Self {
            items,
            timeline: false,
            zoom: 1.,
            offset: 0.,
            bounds: Rc::default(),
            drag: None,
            scroll: ScrollHandle::new(),
            start,
            end,
        }
    }

    fn zoom_by(&mut self, factor: f32, anchor: f32) {
        let zoom = (self.zoom * factor).clamp(1., 20.);
        self.offset = (self.offset + anchor / self.zoom - anchor / zoom).clamp(0., 1. - 1. / zoom);
        self.zoom = zoom;
    }

    fn position(&self, event: &EventItem) -> f32 {
        let stamp = event.timestamp.map_or(self.end, |time| time.timestamp());
        let position = (stamp - self.start) as f32 / (self.end - self.start) as f32;
        (position - self.offset) * self.zoom
    }
}

impl Workspace {
    pub(super) fn load_events(&mut self, cx: &mut Context<Self>) {
        let (Some(cid), Some(uid)) = (self.active.clone(), self.selected.clone()) else { return };
        let kind = self.kind.clone();
        let Some(row) = self.cluster().and_then(|cluster| cluster.rows.get(&kind)?.get(&uid)).cloned() else {
            return;
        };
        let call = cx.global::<Backend>().query({
            let cid = cid.clone();
            let kind = kind.clone();
            let uid = uid.clone();
            move |manager| async move {
                resource_events::list(
                    &manager,
                    Target {
                        cid: &cid,
                        kind: &kind,
                        namespace: row.namespace.as_deref().unwrap_or_default(),
                        name: &row.name,
                        uid: Some(&uid),
                    },
                )
                .await
            }
        });
        let task = cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                if workspace.active.as_ref() != Some(&cid)
                    || workspace.kind != kind
                    || workspace.selected.as_ref() != Some(&uid)
                    || workspace.detail_tab != DetailTab::Events
                {
                    return;
                }
                workspace.detail_events = Some(match result {
                    Some(Ok(events)) => State::Ready(Viewer::new(events)),
                    Some(Err(error)) => State::Failed(error.envelope().message.into()),
                    None => State::Failed("The request was cancelled.".into()),
                });
                cx.notify();
            });
        });
        self.detail_events = Some(State::Loading { _task: task });
    }

    fn event_viewer(&mut self) -> Option<&mut Viewer> {
        match self.detail_events.as_mut()? {
            State::Ready(viewer) => Some(viewer),
            _ => None,
        }
    }

    pub(super) fn set_event_view(&mut self, timeline: bool, cx: &mut Context<Self>) {
        if let Some(viewer) = self.event_viewer() {
            viewer.timeline = timeline;
            viewer.drag = None;
            cx.notify();
        }
    }

    #[cfg(feature = "snapshot")]
    pub(super) fn timeline_viewport(&self) -> Option<(Bounds<Pixels>, f32, f32)> {
        let State::Ready(viewer) = self.detail_events.as_ref()? else { return None };
        let bounds = viewer.bounds.get();
        (viewer.timeline && bounds.size.width > px(20.)).then_some((bounds, viewer.zoom, viewer.offset))
    }

    pub(super) fn render_events(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let viewer = match &self.detail_events {
            Some(State::Ready(viewer)) => viewer,
            Some(State::Failed(message)) => return message_panel(message.clone(), p),
            Some(State::Loading { .. }) | None => return message_panel("Loading events…".into(), p),
        };
        if viewer.items.is_empty() {
            return message_panel("No recent events. Kubernetes events expire after about an hour.".into(), p);
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children((viewer.items.len() >= 5).then(|| {
                div().flex().flex_none().justify_end().gap(px(theme::SPACE_4)).p(px(theme::SPACE_6)).children(
                    [("Cards", false), ("Timeline", true)].map(|(label, timeline)| {
                        widgets::keyboard_control(
                            widgets::segment(label, label, viewer.timeline == timeline, p),
                            Role::Button,
                            p,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.set_event_view(timeline, cx)))
                    }),
                )
            }))
            .child(if viewer.timeline { self.render_event_timeline(viewer, p, cx) } else { render_cards(viewer, p) })
            .into_any_element()
    }

    fn render_event_timeline(&self, viewer: &Viewer, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let labels =
            div().flex().justify_between().text_size(px(theme::TEXT_CAPTION)).text_color(p.text_muted).children(
                (0..=3).filter_map(|index| {
                    let fraction = viewer.offset + index as f32 / 3. / viewer.zoom;
                    let seconds = viewer.start + ((viewer.end - viewer.start) as f32 * fraction) as i64;
                    let time = DateTime::from_timestamp(seconds, 0)?;
                    Some(time.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
                }),
            );
        let mut lanes: BTreeMap<String, Vec<_>> = BTreeMap::new();
        for (index, event) in viewer.items.iter().enumerate() {
            let label = format!("{} {}", event.involved.kind, event.involved.name);
            lanes.entry(label.trim().into()).or_default().push((index, event));
        }
        let bounds = viewer.bounds.clone();
        let plot = div()
            .id("event-timeline")
            .relative()
            .flex()
            .flex_col()
            .gap(px(theme::SPACE_6))
            .cursor_grab()
            .child(canvas(move |area, _, _| bounds.set(area), |_, (), _, _| {}).absolute().inset_0())
            .child(labels)
            .children(lanes.into_iter().map(|(label, events)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(theme::SPACE_2))
                    .child(div().text_size(px(theme::TEXT_CAPTION)).text_color(p.text_muted).child(label))
                    .child(div().relative().h(px(24.)).border_b_1().border_color(p.border_row).children(
                        events.into_iter().filter_map(|(index, event)| {
                            let fraction = viewer.position(event);
                            if !(0. ..=1.).contains(&fraction) {
                                return None;
                            }
                            let label = format!(
                                "{} {} · {} · count {}\n{}",
                                event.type_, event.reason, event.age, event.count, event.message
                            );
                            let dot = div()
                                .id(("event-mark", index))
                                .role(Role::Image)
                                .aria_label(label.clone())
                                .size(px((6. + (event.count.max(1) as f32).log2()).min(12.)))
                                .rounded_full()
                                .bg(event_color(event, p));
                            Some(
                                div()
                                    .absolute()
                                    .left(relative(fraction))
                                    .top(px(6.))
                                    .ml(px(-3.))
                                    .child(mkit::tooltip::Tooltip::new(label, dot).id(("event-tooltip", index))),
                            )
                        }),
                    ))
            }))
            .on_scroll_wheel(cx.listener(|this, event: &gpui::ScrollWheelEvent, window, cx| {
                let Some(viewer) = this.event_viewer() else { return };
                let delta = f32::from(event.delta.pixel_delta(px(16.)).y);
                if delta == 0. {
                    return;
                }
                let bounds = viewer.bounds.get();
                let width = f32::from(bounds.size.width).max(1.);
                let anchor = (f32::from(event.position.x - bounds.origin.x) / width).clamp(0., 1.);
                viewer.zoom_by((delta / 90.).clamp(-0.4, 0.4).exp(), anchor);
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, _| {
                    if let Some(viewer) = this.event_viewer() {
                        viewer.drag = Some((event.position.x, viewer.offset));
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                let Some(viewer) = this.event_viewer() else { return };
                let Some((x, offset)) = viewer.drag else { return };
                if event.pressed_button != Some(MouseButton::Left) {
                    viewer.drag = None;
                    return;
                }
                let width = f32::from(viewer.bounds.get().size.width).max(1.);
                let dx = f32::from(event.position.x - x) / (width * viewer.zoom);
                viewer.offset = (offset - dx).clamp(0., 1. - 1. / viewer.zoom);
                cx.notify();
            }));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(theme::SPACE_8))
            .p(px(theme::SPACE_12))
            .child(div().flex().flex_wrap().gap(px(theme::SPACE_4)).children(
                [("Zoom in", 1.3), ("Zoom out", 1. / 1.3), ("Reset view", 0.)].map(|(label, factor)| {
                    widgets::keyboard_control(widgets::segment(label, label, false, p), Role::Button, p).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(viewer) = this.event_viewer() {
                                viewer.zoom_by(factor, 0.5);
                                cx.notify();
                            }
                        }),
                    )
                }),
            ))
            .child(div().id("timeline-lanes").flex_1().min_h_0().overflow_y_scroll().child(plot))
            .into_any_element()
    }
}

fn render_cards(viewer: &Viewer, p: Palette) -> AnyElement {
    div()
        .id("event-cards")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&viewer.scroll)
        .flex()
        .flex_col()
        .gap(px(theme::SPACE_6))
        .p(px(theme::SPACE_8))
        .children(viewer.items.iter().map(|event| {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(theme::SPACE_4))
                .p(px(theme::SPACE_8))
                .rounded(px(theme::RADIUS_CONTROL))
                .border_1()
                .border_color(p.border_default)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(theme::SPACE_8))
                        .child(div().text_color(event_color(event, p)).child(event.type_.clone()))
                        .child(div().text_color(p.text_primary).child(event.reason.clone()))
                        .child(div().text_color(p.text_muted).child(format!("{} · ×{}", event.age, event.count))),
                )
                .child(div().text_color(p.text_secondary).child(event.message.clone()))
        }))
        .into_any_element()
}

fn event_color(event: &EventItem, p: Palette) -> gpui::Rgba {
    if event.type_ == "Warning" { p.status_error } else { p.progress_complete }
}

fn message_panel(message: SharedString, p: Palette) -> AnyElement {
    div().flex_1().min_h_0().p(px(theme::SPACE_12)).text_color(p.text_muted).child(message).into_any_element()
}
