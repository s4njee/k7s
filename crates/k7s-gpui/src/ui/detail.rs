//! The detail pane beside the table: the selected object's fields and labels,
//! and its YAML in the mono face.

use gpui::{AnyElement, Context, FontWeight, Role, SharedString, Window, div, prelude::*, relative, uniform_list};
use k7s_core::kube::{objects, yaml};

use super::widgets::{self, icon_button};
use super::{DetailTab, Workspace, Yaml};
use crate::backend::Backend;
use crate::model;
use crate::scale::px;
use crate::theme::{self, Palette};

const DETAIL_WIDTH: f32 = 400.;
const DETAIL_MIN_WIDTH: f32 = 296.;
const PROPERTY_LABEL_WIDTH: f32 = 112.;
const CODE_LINE_HEIGHT: f32 = 18.;

impl Yaml {
    fn ready(text: &str) -> Self {
        let lines: Vec<_> = text.lines().map(|line| SharedString::from(line.to_owned())).collect();
        let widest_line = lines.iter().enumerate().max_by_key(|(_, line)| line.len()).map(|(index, _)| index);
        Self::Ready { text: text.to_owned().into(), lines, widest_line }
    }
}

impl Workspace {
    pub(super) fn close_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = None;
        self.pending_navigation = None;
        self.pod_history = None;
        self.yaml = None;
        self.yaml_edit = None;
        self.yaml_diff = None;
        self.properties = None;
        self.topology = None;
        self.detail_events = None;
        self.image_reports = None;
        self.log_session = None;
        self.pod_shell = None;
        self.reset_actions();
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn set_detail_tab(&mut self, tab: DetailTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.detail_tab == tab {
            return;
        }
        self.detail_tab = tab;
        self.log_session = None;
        self.pod_shell = None;
        self.topology = None;
        self.properties = None;
        self.detail_events = None;
        match tab {
            DetailTab::Logs => self.open_logs(Default::default(), cx),
            DetailTab::Shell => self.open_pod_shell(None, window, cx),
            DetailTab::Yaml if self.yaml.is_none() => self.load_yaml(cx),
            DetailTab::Diff => self.load_yaml_diff(cx),
            DetailTab::Properties => self.load_properties(cx),
            DetailTab::Topology => self.load_topology(cx),
            DetailTab::Events => self.load_events(cx),
            _ => {}
        }
        cx.notify();
    }

    /// Fetch the selected object's YAML (Secrets come back redacted).
    pub(super) fn load_yaml(&mut self, cx: &mut Context<Self>) {
        let (Some(cid), Some(uid)) = (self.active.clone(), self.selected.clone()) else { return };
        let Some(row) = self.cluster().and_then(|c| c.rows.get(&self.kind)).and_then(|rows| rows.get(&uid)).cloned()
        else {
            return;
        };
        if let Some(demo) = &self.demo_yaml {
            let state = match demo.get(&format!("{}/{uid}", self.kind)) {
                Some(text) => Yaml::ready(text),
                None => Yaml::Failed("This demo has no YAML for the object.".into()),
            };
            self.yaml = Some((uid, state));
            return;
        }
        self.yaml = Some((uid.clone(), Yaml::Loading));
        let kind = self.kind.clone();
        let requested_context = cid.clone();
        let requested_kind = kind.clone();
        let call = cx.global::<Backend>().call(move |manager| async move {
            let namespace = row.namespace.as_deref().unwrap_or_default().to_string();
            objects::get_yaml(&manager, &cid, &kind, &namespace, &row.name).await.map_err(|e| e.envelope().message)
        });
        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |ws, cx| {
                // The selection may have moved on while this was in flight.
                if ws.active.as_ref() == Some(&requested_context)
                    && ws.kind == requested_kind
                    && ws.yaml.as_ref().is_some_and(|(u, _)| *u == uid)
                {
                    let state = match result {
                        Some(Ok(text)) => Yaml::ready(&text),
                        Some(Err(message)) => Yaml::Failed(message.into()),
                        None => Yaml::Failed("The request was cancelled.".into()),
                    };
                    ws.yaml = Some((uid, state));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn render_detail(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let uid = self.selected.as_ref()?;
        let row = self.cluster()?.rows.get(&self.kind)?.get(uid)?.clone();
        let tab = self.detail_tab;

        let title = div()
            .h(px(theme::H_TOOLBAR))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE_8))
            .px(px(theme::SPACE_12))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().font_weight(FontWeight::MEDIUM).child(row.name.clone()))
                    .children(row.namespace.clone().map(|ns| {
                        div()
                            .text_size(px(theme::TEXT_CAPTION))
                            .line_height(px(theme::LINE_CAPTION))
                            .text_color(p.text_muted)
                            .truncate()
                            .child(ns)
                    })),
            )
            .children(self.bookmark_available().then(|| self.render_bookmark_button(&row, true, p, cx)))
            .children(self.action_available().then(|| {
                icon_button("resource-actions", "more", "Resource actions", self.actions_open, p)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_actions(cx)))
            }))
            .child(
                icon_button("close-detail", "close", "Close inspector", false, p)
                    .on_click(cx.listener(|this, _, window, cx| this.close_detail(window, cx))),
            );
        let tabs = div()
            .id("detail-tabs")
            .role(Role::TabList)
            .aria_label("Inspector tabs")
            .flex()
            .flex_wrap()
            .p(px(theme::SPACE_2))
            .gap(px(theme::SPACE_2))
            .rounded(px(theme::RADIUS_CONTROL))
            .border_1()
            .border_color(p.border_default)
            .bg(p.bg_app)
            .children(super::logs::has_logs(&self.kind).then(|| {
                widgets::keyboard_control(widgets::segment("tab-logs", "Logs", tab == DetailTab::Logs, p), Role::Tab, p)
                    .aria_selected(tab == DetailTab::Logs)
                    .on_click(cx.listener(|this, _, window, cx| this.set_detail_tab(DetailTab::Logs, window, cx)))
            }))
            .children((self.kind == "pods" && !row.containers.is_empty() && self.demo_yaml.is_none()).then(|| {
                widgets::keyboard_control(
                    widgets::segment("tab-shell", "Shell", tab == DetailTab::Shell, p),
                    Role::Tab,
                    p,
                )
                .aria_selected(tab == DetailTab::Shell)
                .on_click(cx.listener(|this, _, window, cx| this.set_detail_tab(DetailTab::Shell, window, cx)))
            }))
            .child(
                widgets::keyboard_control(
                    widgets::segment("tab-overview", "Overview", tab == DetailTab::Overview, p),
                    Role::Tab,
                    p,
                )
                .aria_selected(tab == DetailTab::Overview)
                .on_click(cx.listener(|this, _, window, cx| this.set_detail_tab(DetailTab::Overview, window, cx))),
            )
            .child(
                widgets::keyboard_control(
                    widgets::segment("tab-yaml", "YAML", tab == DetailTab::Yaml, p),
                    Role::Tab,
                    p,
                )
                .aria_selected(tab == DetailTab::Yaml)
                .on_click(cx.listener(|this, _, window, cx| this.set_detail_tab(DetailTab::Yaml, window, cx))),
            )
            .children(super::yaml_edit::supports_diff(&self.kind).then(|| {
                widgets::keyboard_control(widgets::segment("tab-diff", "Diff", tab == DetailTab::Diff, p), Role::Tab, p)
                    .aria_selected(tab == DetailTab::Diff)
                    .on_click(cx.listener(|this, _, window, cx| this.set_detail_tab(DetailTab::Diff, window, cx)))
            }))
            .children((self.demo_yaml.is_none() && super::topology::supports(&self.kind)).then(|| {
                widgets::keyboard_control(
                    widgets::segment("tab-topology", "Topology", tab == DetailTab::Topology, p),
                    Role::Tab,
                    p,
                )
                .aria_selected(tab == DetailTab::Topology)
                .on_click(cx.listener(|this, _, window, cx| this.set_detail_tab(DetailTab::Topology, window, cx)))
            }))
            .children((self.demo_yaml.is_none() && self.kind != "helm").then(|| {
                widgets::keyboard_control(
                    widgets::segment("tab-events", "Events", tab == DetailTab::Events, p),
                    Role::Tab,
                    p,
                )
                .aria_selected(tab == DetailTab::Events)
                .on_click(cx.listener(|this, _, window, cx| this.set_detail_tab(DetailTab::Events, window, cx)))
            }))
            .children((self.demo_yaml.is_none() && super::properties::supports(&self.kind)).then(|| {
                widgets::keyboard_control(
                    widgets::segment("tab-properties", "Properties", tab == DetailTab::Properties, p),
                    Role::Tab,
                    p,
                ).aria_selected(tab == DetailTab::Properties)
                .on_click(cx.listener(|this, _, window, cx| this.set_detail_tab(DetailTab::Properties, window, cx)))
            }));
        let header = div()
            .flex()
            .flex_col()
            .flex_none()
            .border_b_1()
            .border_color(p.border_strong)
            .child(title)
            .child(div().px(px(theme::SPACE_8)).pb(px(theme::SPACE_6)).child(tabs));

        let body = match tab {
            DetailTab::Overview => self.render_overview(&row, p, cx),
            DetailTab::Yaml => self.render_yaml(p, cx),
            DetailTab::Diff => self.render_yaml_diff(p),
            DetailTab::Properties => self.render_properties(p, cx),
            DetailTab::Topology => self.render_topology(p, cx),
            DetailTab::Events => self.render_events(p, cx),
            DetailTab::Logs => self.render_logs(p, cx),
            DetailTab::Shell => self.render_terminal(super::terminal::Mode::Pod, p, cx),
        };

        Some(
            widgets::panel(theme::RADIUS_PANEL, p)
                .w(px(DETAIL_WIDTH))
                .max_w(relative(0.54))
                .min_w(px(DETAIL_MIN_WIDTH))
                .flex_shrink_0()
                .m(px(theme::PANEL_GAP))
                .bg(p.bg_elevated)
                .border_color(p.border_strong)
                .child(header)
                .children(self.render_gitops_link(&row, p, cx))
                .children(self.render_pod_history(&row, p))
                .children(self.render_actions(&row, p, cx))
                .child(body)
                .into_any_element(),
        )
    }

    fn render_overview(&self, row: &model::Row, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let columns = self.columns();
        let fields = columns.iter().zip(&row.cells).skip(1).enumerate().map(|(index, (name, cell))| {
            let text: SharedString = if cell.age {
                format!("{} ({})", model::age(&cell.text, self.now), cell.text).into()
            } else {
                cell.text.clone()
            };
            let color = match cell.tone {
                model::Tone::Ok => p.progress_complete,
                model::Tone::Warn => p.status_warn,
                model::Tone::Err => p.status_error,
                model::Tone::Muted => p.text_muted,
                _ => p.text_secondary,
            };
            div()
                .flex()
                .gap(px(theme::SPACE_12))
                .px(px(theme::SPACE_12))
                .py(px(theme::SPACE_6))
                .when(index > 0, |d| d.border_t_1().border_color(p.border_row))
                .child(
                    div()
                        .w(px(PROPERTY_LABEL_WIDTH))
                        .flex_none()
                        .text_color(p.text_muted)
                        .child(super::table::sentence_case(name)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_6))
                        .text_color(color)
                        .children(cell.dot.then(|| widgets::dot(color)))
                        .child(div().min_w_0().child(text)),
                )
        });

        let labels = (!row.labels.is_empty()).then(|| {
            widgets::panel(theme::RADIUS_CARD, p)
                .flex_none()
                .child(
                    div()
                        .px(px(theme::SPACE_4))
                        .pb(px(theme::SPACE_4))
                        .border_b_1()
                        .border_color(p.border_row)
                        .child(widgets::section_label("Labels", p)),
                )
                .child(div().flex().flex_wrap().gap(px(theme::SPACE_4)).p(px(theme::SPACE_12)).children(
                    row.labels.iter().map(|(k, v)| {
                        div()
                            .max_w_full()
                            .px(px(theme::SPACE_6))
                            .py(px(theme::SPACE_2))
                            .rounded(px(theme::RADIUS_CHIP))
                            .border_1()
                            .border_color(p.border_control)
                            .bg(p.bg_control)
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::TEXT_MONO))
                            .text_color(p.text_secondary)
                            .child(format!("{k}={v}"))
                    }),
                ))
        });

        div()
            .id("overview")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(theme::SPACE_12))
            .p(px(theme::SPACE_12))
            .when(columns.len().min(row.cells.len()) > 1, |d| {
                d.child(widgets::panel(theme::RADIUS_CARD, p).flex_none().children(fields))
            })
            .children(self.render_image_reports(p, cx))
            .children(labels)
            .into_any_element()
    }

    fn render_yaml(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(editor) = self.render_yaml_editor(p, cx) {
            return editor;
        }
        let centred = |text: SharedString, color| {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .p(px(theme::SPACE_16))
                .text_color(color)
                .child(text)
                .into_any_element()
        };
        match self.yaml.as_ref().map(|(_, y)| y) {
            None | Some(Yaml::Loading) => centred("Loading YAML…".into(), p.text_muted),
            Some(Yaml::Failed(message)) => div()
                .p(px(theme::SPACE_12))
                .child(widgets::banner("Couldn't load the YAML", Some(message.clone()), p.error_tint, p.error_text, p))
                .into_any_element(),
            Some(Yaml::Ready { lines, .. }) if lines.is_empty() => centred("No YAML returned".into(), p.text_muted),
            Some(Yaml::Ready { lines, widest_line, .. }) => {
                let count = lines.len();
                let gutter = px(count.to_string().len() as f32 * 7.5 + theme::SPACE_8);
                let lines = uniform_list(
                    "yaml",
                    count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                        let p = theme::palette(cx);
                        let Some((_, Yaml::Ready { lines, .. })) = &this.yaml else { return Vec::new() };
                        range
                            .filter_map(|ix| lines.get(ix).map(|l| (ix, l.clone())))
                            .map(|(ix, line)| {
                                div()
                                    .h(px(CODE_LINE_HEIGHT))
                                    .flex()
                                    .gap(px(theme::SPACE_8))
                                    .whitespace_nowrap()
                                    .child(
                                        div()
                                            .w(gutter)
                                            .flex_none()
                                            .text_right()
                                            .text_color(p.console_muted)
                                            .child((ix + 1).to_string()),
                                    )
                                    .child(div().text_color(p.console_text).child(line))
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .min_h_0()
                .with_width_from_item(*widest_line)
                .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
                .py(px(theme::SPACE_8))
                .pr(px(theme::SPACE_8))
                .into_any_element();
                let body = widgets::panel(theme::RADIUS_CARD, p)
                    .m(px(theme::SPACE_12))
                    .min_h_0()
                    .flex_1()
                    .bg(p.console_background)
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::TEXT_MONO))
                    .line_height(px(CODE_LINE_HEIGHT))
                    .child(lines);
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .children((self.demo_yaml.is_none() && yaml::can_edit(&self.kind)).then(|| {
                        div().flex().px(px(theme::SPACE_12)).pt(px(theme::SPACE_8)).child(
                            widgets::keyboard_control(widgets::segment("yaml-edit", "Edit", false, p), Role::Button, p)
                                .on_click(cx.listener(|this, _, _, cx| this.open_yaml_editor(cx))),
                        )
                    }))
                    .child(body)
                    .into_any_element()
            }
        }
    }
}
