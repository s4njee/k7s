//! The sidebar, straight on the `bg_canvas` window with no fill of its own:
//! the cluster switcher, then the kinds by group with their live counts.

use gpui::{Context, MouseButton, MouseDownEvent, Role, SharedString, div, prelude::*};

use super::widgets::{self, icon};
use super::{Menu, Workspace, popover};
use crate::kinds::{self, Group};
use crate::model::Health;
use crate::scale::px;
use crate::theme::{self, Palette};

/// Room for the macOS window buttons above the sidebar's content.
const LIGHTS_CLEARANCE: f32 = if cfg!(target_os = "macos") { 36. } else { theme::PANEL_GAP };

impl Workspace {
    pub(super) fn render_sidebar(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let cluster = self.cluster();
        let mut list = div()
            .id("kinds")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(theme::SPACE_2))
            .pb(px(theme::SPACE_8))
            .children(self.render_bookmarks(p, cx));

        for group in Group::ALL {
            let entries: Vec<(String, SharedString)> = if group == Group::Custom {
                cluster
                    .map(|c| c.custom.iter().map(|ck| (ck.id.clone(), SharedString::from(ck.kind.clone()))).collect())
                    .unwrap_or_default()
            } else {
                kinds::KINDS
                    .iter()
                    .filter(|k| k.group == group)
                    .map(|k| (k.id.to_string(), SharedString::from(k.label)))
                    .collect()
            };
            // Kinds the cluster doesn't serve (B90) drop out rather than show as empty.
            let entries: Vec<_> = entries
                .into_iter()
                .filter(|(id, _)| cluster.and_then(|c| c.health.get(id)) != Some(&Health::Unsupported))
                .collect();
            if entries.is_empty() {
                continue;
            }
            list = list.child(widgets::section_label(group.label(), p));
            for (id, label) in entries {
                let selected = self.kind == id;
                let count =
                    cluster.and_then(|c| if id == "problems" { Some(self.problems.rows.len()) } else { c.count(&id) });
                let health = cluster.and_then(|c| c.health.get(&id)).cloned();
                let kind = id.clone();
                list = list.child(
                    widgets::keyboard_control(
                        widgets::row(SharedString::from(format!("kind-{id}")), selected, p),
                        Role::Button,
                        p,
                    )
                    .aria_label(label.clone())
                    .child(icon(group.icon(), theme::ICON_UI, if selected { p.text_primary } else { p.text_faint }))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .children(match health {
                        // A forbidden kind is never a trustworthy empty table.
                        Some(Health::Forbidden) => {
                            Some(icon("lock", theme::ICON_SMALL, p.status_error).into_any_element())
                        }
                        Some(Health::Backoff) => {
                            Some(icon("clock", theme::ICON_SMALL, p.status_warn).into_any_element())
                        }
                        _ => None,
                    })
                    .children(count.map(|n| {
                        div()
                            .flex_none()
                            .text_size(px(theme::TEXT_CAPTION))
                            .text_color(if selected { p.text_muted } else { p.text_faint })
                            .child(n.to_string())
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_kind(kind.clone(), cx))),
                );
            }
        }

        div()
            .w(px(theme::SIDEBAR_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .pl(px(theme::SPACE_12))
            .pr(px(theme::SPACE_4))
            .child(
                // The title area: drags the window on macOS, where the buttons sit.
                div().id("sidebar-top").h(px(LIGHTS_CLEARANCE)).flex_none().on_mouse_down(
                    MouseButton::Left,
                    |e: &MouseDownEvent, window, _| {
                        if e.click_count == 2 {
                            window.titlebar_double_click();
                        } else {
                            window.start_window_move();
                        }
                    },
                ),
            )
            .child(self.cluster_switcher(p, cx))
            .when(self.connected_contexts.len() > 1, |sidebar| sidebar.child(self.connected_clusters(p, cx)))
            .child(list)
    }

    fn connected_clusters(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("connected-clusters")
            .flex_none()
            .max_h(px(140.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py(px(theme::SPACE_4))
            .border_b_1()
            .border_color(p.border_default)
            .children(self.contexts.iter().filter(|context| self.connected_contexts.contains(&context.name)).map(
                |context| {
                    let name = context.name.clone();
                    let active = self.active.as_ref() == Some(&name);
                    let stale = self
                        .store
                        .clusters
                        .get(&name)
                        .and_then(|cluster| cluster.status.as_ref())
                        .is_some_and(|status| status.stale);
                    widgets::keyboard_control(
                        widgets::row(SharedString::from(format!("connected-cluster-{name}")), active, p),
                        Role::Button,
                        p,
                    )
                    .aria_label(format!("Switch to {name}"))
                    .child(widgets::dot(if stale { p.status_warn } else { p.progress_complete }))
                    .child(div().min_w_0().truncate().child(name.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus.focus(window, cx);
                        this.connect(name.clone(), cx);
                    }))
                },
            ))
    }

    fn cluster_switcher(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.menu == Some(Menu::Contexts);
        let label: SharedString = match (&self.connecting, &self.active) {
            (Some(c), _) => format!("Connecting to {c}…").into(),
            (None, _) if self.restoring_contexts => "Reading kubeconfigs…".into(),
            (None, Some(c)) => c.clone().into(),
            (None, None) if self.contexts.is_empty() => "No kubeconfig contexts".into(),
            (None, None) => "Choose a cluster…".into(),
        };
        let stale = self.cluster().and_then(|c| c.status.as_ref()).is_some_and(|s| s.stale);
        let dot = if self.connecting.is_some() {
            p.progress_active
        } else if stale {
            p.status_warn
        } else if self.active.is_some() {
            p.progress_complete
        } else {
            p.text_ghost
        };

        let button = widgets::keyboard_control(
            widgets::select_button(
                "cluster-switcher",
                label.clone(),
                Some(widgets::dot(dot).into_any_element()),
                open,
                p,
            )
            .h(px(theme::H_CONTROL_LARGE))
            .w_full(),
            Role::Button,
            p,
        )
        .aria_expanded(open)
        .aria_label(format!("Cluster switcher. {label}"))
        .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Contexts, cx)));
        let menu = open.then(|| {
            let items = self.contexts.iter().enumerate().map(|(ix, c)| {
                let selected = self.active.as_deref() == Some(c.name.as_str());
                let name = c.name.clone();
                let connected = self.connected_contexts.contains(&name);
                widgets::keyboard_control(widgets::row(("context", ix), selected, p), Role::MenuItem, p)
                    .w(px(theme::SIDEBAR_WIDTH + 40.))
                    .aria_label(name.clone())
                    .when(connected, |d| d.child(widgets::dot(p.progress_complete)))
                    .child(div().flex_1().min_w_0().truncate().child(c.name.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(theme::TEXT_CAPTION))
                            .text_color(p.text_muted)
                            .child(c.cluster.clone()),
                    )
                    .when(selected, |d| d.child(icon("check", theme::ICON_SMALL, p.text_primary)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus.focus(window, cx);
                        this.connect(name.clone(), cx);
                    }))
            });
            widgets::menu_surface(p)
                .child(widgets::section_label("Kubeconfig contexts", p))
                .child(div().id("context-list").max_h(px(360.)).overflow_y_scroll().flex().flex_col().children(items))
                .children((self.demo_yaml.is_none() && !self.restoring_contexts).then(|| {
                    let label =
                        if self.importing_contexts { "Importing kubeconfig…" } else { "Import kubeconfig…" };
                    widgets::keyboard_control(widgets::row("import-kubeconfig", false, p), Role::MenuItem, p)
                        .w(px(theme::SIDEBAR_WIDTH + 40.))
                        .aria_label(label)
                        .child(icon("plus", theme::ICON_SMALL, p.text_muted))
                        .child(label)
                        .when(!self.importing_contexts, |row| {
                            row.on_click(cx.listener(|this, _, _, cx| this.pick_kubeconfig(cx)))
                        })
                }))
        });
        div().pb(px(theme::SPACE_8)).border_b_1().border_color(p.border_default).child(popover(
            button,
            menu,
            self.dismiss_menu(cx),
        ))
    }
}
