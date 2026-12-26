//! The main window, laid out as xxplorer Dark lays out Finder: the sidebar sits
//! on the `bg_canvas` window, and everything else lives in one rounded
//! `bg_app` panel inset by `PANEL_GAP`: the toolbar, the table (with the
//! detail pane beside it) and the status bar.

mod actions;
mod bookmarks;
mod contexts;
mod create_yaml;
mod detail;
mod events;
mod gitops;
mod log_json;
mod logs;
mod notifications;
mod overview;
mod palette;
mod pod_history;
mod properties;
mod settings;
mod sidebar;
#[cfg(feature = "snapshot")]
pub(crate) mod smoke;
mod table;
mod terminal;
mod topology;
mod trivy;
mod updates;
pub mod widgets;
mod yaml_edit;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;
use std::{cell::Cell, rc::Rc, sync::Arc};

use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, FontWeight, KeyBinding, MouseButton, MouseDownEvent, Role,
    ScrollHandle, SharedString, Stateful, Subscription, Task, Toggled, UniformListScrollHandle, Window, actions,
    deferred, div, prelude::*,
};
use k7s_core::kube::client::ContextInfo;
use k7s_core::kube::manager::ForwardDto;
use k7s_core::kube::{drain, watchers};
use k7s_core::prefs::Prefs;
use mkit::search_field::{SearchChanged, SearchField};

use crate::backend::{Backend, Event};
use crate::dashboard::Problems;
use crate::kinds;
use crate::model::{Cluster, Row, Store};
use crate::scale::px;
use crate::theme::{self, Palette};
use widgets::{icon, select_button};

actions!(k7s, [SelectNext, SelectPrevious, CloseDetail, FocusNext, FocusPrevious, ToggleTerminal]);

const KEY_CONTEXT: &str = "Workspace";
const WORKSPACE_SHORTCUTS: &str = "Workspace && !CommandPalette";
const NAVIGATION_KEYS: &str = "Workspace && !TerminalInput && !CommandPalette";
const ROW_KEYS: &str = "Workspace && !TerminalInput && !TextField && !TextArea && !CommandPalette";

pub fn key_bindings() -> Vec<KeyBinding> {
    [
        KeyBinding::new("down", SelectNext, Some(ROW_KEYS)),
        KeyBinding::new("j", SelectNext, Some(ROW_KEYS)),
        KeyBinding::new("up", SelectPrevious, Some(ROW_KEYS)),
        KeyBinding::new("k", SelectPrevious, Some(ROW_KEYS)),
        KeyBinding::new("escape", CloseDetail, Some(NAVIGATION_KEYS)),
        KeyBinding::new("tab", FocusNext, Some(NAVIGATION_KEYS)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(NAVIGATION_KEYS)),
        KeyBinding::new(
            if cfg!(target_os = "macos") { "cmd-t" } else { "ctrl-t" },
            ToggleTerminal,
            Some(WORKSPACE_SHORTCUTS),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") { "cmd-f" } else { "ctrl-f" },
            mkit::search_field::FocusSearch,
            Some(WORKSPACE_SHORTCUTS),
        ),
    ]
    .into_iter()
    .chain(palette::key_bindings())
    .collect()
}

/// Which popover is open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Contexts,
    Namespaces,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DetailTab {
    Overview,
    Yaml,
    Diff,
    Properties,
    Topology,
    Events,
    Logs,
    Shell,
}

enum Yaml {
    Loading,
    Ready { text: SharedString, lines: Vec<SharedString>, widest_line: Option<usize> },
    Failed(SharedString),
}

/// A connect that failed, as the error envelope words it.
struct ConnectError {
    context: String,
    message: SharedString,
    hint: Option<SharedString>,
}

/// What a [`View`] was built from: cluster, kind, revision, filter,
/// namespace and sort.
type ViewKey = (String, String, u64, [u64; 3], String, Option<String>, Option<(usize, bool)>);

/// The sorted, filtered rows on screen, and what they were built from.
#[derive(Default)]
struct View {
    key: Option<ViewKey>,
    rows: Vec<Arc<Row>>,
    gitops: gitops::Links,
    show_sync: bool,
}

pub struct Workspace {
    store: Store,
    contexts: Vec<ContextInfo>,
    restoring_contexts: bool,
    importing_contexts: bool,
    context_notice: Option<SharedString>,
    connected_contexts: HashSet<String>,
    pending_contexts: HashSet<String>,
    cluster_views: HashMap<String, contexts::ClusterView>,
    command_palette: Option<palette::CommandPalette>,
    bookmarks_collapsed: bool,
    /// The cluster being shown.
    active: Option<String>,
    connecting: Option<String>,
    connect_error: Option<ConnectError>,
    kind: String,
    namespace: Option<String>,
    filter: String,
    search: Entity<SearchField>,
    /// Column index and descending.
    sort: Option<(usize, bool)>,
    view: View,
    problems: Problems,
    notifications: notifications::Notifications,
    capacity: Option<(String, k7s_core::kube::overview::ClusterOverview)>,
    selected: Option<String>,
    pending_navigation: Option<(crate::dashboard::Target, std::time::Instant)>,
    create_yaml: Option<create_yaml::Draft>,
    detail_tab: DetailTab,
    yaml: Option<(String, Yaml)>,
    yaml_edit: Option<yaml_edit::Editor>,
    yaml_diff: Option<yaml_edit::DiffState>,
    properties: Option<properties::State>,
    topology: Option<topology::State>,
    detail_events: Option<events::State>,
    image_reports: Option<trivy::Reports>,
    yaml_seq: u64,
    pod_history: Option<pod_history::History>,
    log_session: Option<logs::LogSession>,
    log_seq: u64,
    log_search: Entity<SearchField>,
    log_filter: String,
    pod_shell: Option<terminal::Pane>,
    kubectl_terminal: Option<terminal::Pane>,
    terminal_seq: u64,
    actions_open: bool,
    action_form: Option<actions::Form>,
    action_seq: u64,
    action_note: Option<SharedString>,
    forwards: HashMap<String, Vec<ForwardDto>>,
    drains: HashMap<String, HashMap<String, drain::DrainProgress>>,
    menu: Option<Menu>,
    tinted: bool,
    preferences_path: Option<PathBuf>,
    preferences: Prefs,
    settings: Option<settings::Draft>,
    updates: Option<updates::Updates>,
    /// Demo mode's canned YAML, keyed "kind/uid". `Some` means there is no
    /// API server: the detail pane reads from here instead.
    demo_yaml: Option<std::collections::HashMap<String, String>>,
    scroll: UniformListScrollHandle,
    column_scroll: ScrollHandle,
    now: chrono::DateTime<chrono::Utc>,
    focus: FocusHandle,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    /// `demo` replays recorded backend events instead of connecting (see
    /// `dev/gpui/demo-events.mjs`).
    pub fn new(
        events: UnboundedReceiver<Event>,
        demo: Option<Vec<Event>>,
        tinted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|_| SearchField::new("Filter").placeholder("Filter"));
        let subscription = cx.subscribe(&search, |this: &mut Self, _, e: &SearchChanged, cx| {
            this.filter = e.query.clone();
            cx.notify();
        });
        let log_search = cx.new(|_| SearchField::new("Filter logs").placeholder("Filter logs"));
        let log_subscription = cx.subscribe(&log_search, |this: &mut Self, _, e: &SearchChanged, cx| {
            this.log_filter = e.query.clone();
            this.follow_logs();
            cx.notify();
        });

        let pump = cx.spawn(async move |this, cx| {
            let mut events = events;
            while let Some(first) = events.next().await {
                // Watchers emit in bursts; fold a burst in with one repaint.
                let mut batch = vec![first];
                while batch.len() < 4096 {
                    match events.try_recv() {
                        Ok(event) => batch.push(event),
                        _ => break,
                    }
                }
                let alive = this.update(cx, |ws, cx| {
                    for (name, payload) in &batch {
                        ws.handle_log_event(name, payload);
                        ws.handle_terminal_event(name, payload);
                        ws.handle_action_event(name, payload);
                        ws.store.apply(name, payload);
                    }
                    ws.close_missing_logs();
                    ws.close_missing_shell();
                    ws.resolve_navigation(cx);
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        // Ages are relative to now; refresh them without waiting for data.
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let alive = this.update(cx, |ws, cx| {
                    ws.now = chrono::Utc::now();
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        let preferences_path = demo.is_none().then(settings::path).flatten();
        let preferences = preferences_path.as_deref().and_then(Prefs::load).unwrap_or_default();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut ws = Self {
            store: Store::default(),
            contexts: Vec::new(),
            restoring_contexts: demo.is_none(),
            importing_contexts: false,
            context_notice: None,
            connected_contexts: HashSet::new(),
            pending_contexts: HashSet::new(),
            cluster_views: HashMap::new(),
            command_palette: None,
            bookmarks_collapsed: false,
            active: None,
            connecting: None,
            connect_error: None,
            kind: "pods".into(),
            namespace: None,
            filter: String::new(),
            search,
            sort: None,
            view: View::default(),
            problems: Problems::default(),
            notifications: notifications::Notifications::default(),
            capacity: None,
            selected: None,
            pending_navigation: None,
            create_yaml: None,
            detail_tab: DetailTab::Overview,
            yaml: None,
            yaml_edit: None,
            yaml_diff: None,
            properties: None,
            topology: None,
            detail_events: None,
            image_reports: None,
            yaml_seq: 0,
            pod_history: None,
            log_session: None,
            log_seq: 0,
            log_search,
            log_filter: String::new(),
            pod_shell: None,
            kubectl_terminal: None,
            terminal_seq: 0,
            actions_open: false,
            action_form: None,
            action_seq: 0,
            action_note: None,
            forwards: HashMap::new(),
            drains: HashMap::new(),
            menu: None,
            tinted,
            preferences_path,
            preferences,
            settings: None,
            updates: demo.is_none().then(updates::Updates::installed).flatten(),
            demo_yaml: None,
            scroll: UniformListScrollHandle::new(),
            column_scroll: ScrollHandle::new(),
            now: chrono::Utc::now(),
            focus,
            _tasks: vec![pump, ticker],
            _subscriptions: vec![subscription, log_subscription],
        };
        if let Some(demo) = demo {
            ws.demo_yaml = Some(Default::default());
            for (name, payload) in &demo {
                if name.starts_with("demo-yaml:") {
                    ws.demo_yaml = serde_json::from_value(payload.clone()).ok();
                    continue;
                }
                if let Some(cid) = ws.store.apply(name, payload)
                    && !ws.contexts.iter().any(|c| c.name == cid)
                {
                    ws.contexts.push(ContextInfo { name: cid, cluster: "demo".into(), current: true });
                }
            }
            ws.active = ws.contexts.first().map(|c| c.name.clone());
            ws.apply_dev_overrides(cx);
            return ws;
        }
        ws.discover_contexts(cx);
        ws.check_updates(false, cx);
        ws
    }

    /// Put the window in a given state for a screenshot: `K7S_KIND` (a kind
    /// id), `K7S_NAMESPACE`, `K7S_SELECT` (a row index), `K7S_TAB=yaml` and
    /// `K7S_MENU` (`contexts` or `namespaces`).
    fn apply_dev_overrides(&mut self, cx: &mut Context<Self>) {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        if let Some(kind) = var("K7S_KIND") {
            self.select_kind(kind, cx);
        }
        self.namespace = var("K7S_NAMESPACE");
        if var("K7S_TAB").as_deref() == Some("yaml") {
            self.detail_tab = DetailTab::Yaml;
        }
        if let Some(ix) = var("K7S_SELECT").and_then(|v| v.parse::<usize>().ok()) {
            self.refresh_view();
            if let Some(row) = self.view.rows.get(ix) {
                self.select_row(row.uid.clone(), cx);
            }
        }
        self.menu = match var("K7S_MENU").as_deref() {
            Some("contexts") => Some(Menu::Contexts),
            Some("namespaces") => Some(Menu::Namespaces),
            _ => None,
        };
    }

    fn cluster(&self) -> Option<&Cluster> {
        self.active.as_ref().and_then(|cid| self.store.clusters.get(cid))
    }

    fn select_kind(&mut self, kind: String, cx: &mut Context<Self>) {
        self.pending_navigation = None;
        if self.kind == kind {
            return;
        }
        self.kind = kind.clone();
        self.pod_history = None;
        self.log_session = None;
        self.pod_shell = None;
        self.reset_actions();
        if (self.detail_tab == DetailTab::Logs && !logs::has_logs(&kind))
            || (self.detail_tab == DetailTab::Shell && kind != "pods")
            || (self.detail_tab == DetailTab::Diff && !yaml_edit::supports_diff(&kind))
            || (self.detail_tab == DetailTab::Topology && !topology::supports(&kind))
            || (self.detail_tab == DetailTab::Events && kind == "helm")
            || (self.detail_tab == DetailTab::Properties && !properties::supports(&kind))
        {
            self.detail_tab = DetailTab::Overview;
        }
        if kind == "overview" {
            self.load_capacity(cx);
        }
        self.sort = None;
        self.selected = None;
        self.yaml = None;
        self.yaml_edit = None;
        self.yaml_diff = None;
        self.properties = None;
        self.topology = None;
        self.detail_events = None;
        self.image_reports = None;
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
        self.column_scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.watch_selected_kind(cx);
        cx.notify();
    }

    fn watch_selected_kind(&self, cx: &mut Context<Self>) {
        // CRD watchers start when their kind is first opened (B15).
        if self.demo_yaml.is_none()
            && self.kind.contains('/')
            && let Some(cid) = self.active.clone()
        {
            let kind = self.kind.clone();
            let call = cx.global::<Backend>().call(move |manager| async move {
                if manager.has_custom_watcher(&cid, &kind).await {
                    return;
                }
                if let (Some(client), Some(ck)) = (manager.client(&cid).await, manager.custom_kind(&cid, &kind).await) {
                    watchers::spawn_custom(&manager, &cid, client, &ck).await;
                }
            });
            cx.background_executor().spawn(call).detach();
        }
    }

    fn toggle_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu = if self.menu == Some(menu) { None } else { Some(menu) };
        cx.notify();
    }

    fn toggle_background_tint(&mut self, cx: &mut Context<Self>) {
        self.tinted = !self.tinted;
        theme::install(self.tinted, cx);
        if self.demo_yaml.is_none()
            && let Err(error) = crate::appearance::save_tint(self.tinted)
        {
            eprintln!("k7s: couldn't save the background tint: {error}");
        }
        cx.notify();
    }

    /// The column headers of the open kind.
    fn columns(&self) -> Vec<SharedString> {
        if let Some(meta) = kinds::builtin(&self.kind) {
            return meta.columns.iter().map(|c| SharedString::from(*c)).collect();
        }
        self.cluster()
            .and_then(|c| c.custom.iter().find(|k| k.id == self.kind))
            .map(|ck| kinds::custom_columns(ck).into_iter().map(SharedString::from).collect())
            .unwrap_or_default()
    }

    fn kind_label(&self) -> SharedString {
        if let Some(meta) = kinds::builtin(&self.kind) {
            return meta.label.into();
        }
        self.cluster()
            .and_then(|c| c.custom.iter().find(|k| k.id == self.kind))
            .map(|ck| SharedString::from(ck.kind.clone()))
            .unwrap_or_else(|| self.kind.clone().into())
    }

    fn group_label(&self) -> &'static str {
        kinds::builtin(&self.kind).map_or(kinds::Group::Custom, |m| m.group).label()
    }

    fn cluster_scoped(&self) -> bool {
        if let Some(meta) = kinds::builtin(&self.kind) {
            return meta.cluster_scoped;
        }
        self.cluster().and_then(|c| c.custom.iter().find(|k| k.id == self.kind)).is_some_and(|ck| !ck.namespaced)
    }

    /// Namespace names, from the Namespaces watcher.
    fn namespaces(&self) -> Vec<SharedString> {
        let mut names: Vec<SharedString> = self
            .cluster()
            .and_then(|c| c.rows.get("namespaces"))
            .map(|rows| rows.values().map(|r| r.name.clone()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    fn on_select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_none() {
            self.step_selection(1, cx);
        }
    }

    fn on_select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_none() {
            self.step_selection(-1, cx);
        }
    }

    fn on_close_detail(&mut self, _: &CloseDetail, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.take().is_some() || self.menu.take().is_some() {
            self.focus.focus(window, cx);
        } else if self.create_yaml.is_some() {
            self.close_create_yaml(window, cx);
        } else if self.actions_open {
            self.reset_actions();
            self.focus.focus(window, cx);
        } else {
            self.close_detail(window, cx);
        }
        cx.notify();
    }

    fn render_toolbar(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let crumb = |text: SharedString, current: bool| {
            div()
                .min_w_0()
                .truncate()
                .text_color(if current { p.text_primary } else { p.text_muted })
                .when(current, |d| d.font_weight(FontWeight::MEDIUM))
                .child(text)
        };
        let context: SharedString = self.active.clone().unwrap_or_else(|| "No cluster".into()).into();
        let ns_label: SharedString = if self.cluster_scoped() {
            "Cluster-wide".into()
        } else {
            self.namespace.clone().map_or("All namespaces".into(), SharedString::from)
        };
        let ns_open = self.menu == Some(Menu::Namespaces);
        let scoped = self.cluster_scoped();
        let namespace_button = select_button("namespace", ns_label, None, ns_open, p)
            .max_w(px(220.))
            .when(scoped, |d| d.text_color(p.text_muted).cursor_default())
            .when(!scoped, |d| {
                widgets::keyboard_control(d, Role::Button, p)
                    .aria_expanded(ns_open)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Namespaces, cx)))
            });

        div()
            .id("toolbar")
            .h(px(theme::H_TOOLBAR))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE_12))
            .px(px(theme::SPACE_12))
            .border_b_1()
            .border_color(p.border_strong)
            .on_mouse_down(MouseButton::Left, |e: &MouseDownEvent, window, _| {
                if e.click_count == 2 {
                    window.titlebar_double_click();
                }
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE_4))
                    .child(crumb(context, false))
                    .child(icon("chevron-right", theme::ICON_SMALL, p.text_faint))
                    .child(crumb(self.group_label().into(), false))
                    .child(icon("chevron-right", theme::ICON_SMALL, p.text_faint))
                    .child(crumb(self.kind_label(), true)),
            )
            .child(popover(namespace_button, ns_open.then(|| self.namespace_menu(p, cx)), self.dismiss_menu(cx)))
            .children(self.active.as_ref().filter(|_| self.demo_yaml.is_none()).map(|_| {
                widgets::keyboard_control(widgets::segment("create-yaml", "Create YAML", self.create_yaml.is_some(), p), Role::Button, p)
                    .on_click(cx.listener(|this, _, window, cx| this.open_create_yaml(window, cx)))
            }))
            .when(self.kind != "overview", |toolbar| {
                toolbar.child(div().w(px(200.)).flex_none().child(self.search.clone()))
            })
            .children(self.active.as_ref().filter(|_| self.demo_yaml.is_none()).map(|_| {
                widgets::icon_button(
                    "kubectl-terminal-button",
                    "terminal",
                    "kubectl terminal",
                    self.kubectl_terminal.is_some(),
                    p,
                )
                .on_click(cx.listener(|this, _, window, cx| this.toggle_kubectl_terminal(window, cx)))
            }))
            .child(
                widgets::icon_button(
                    "command-palette-toggle",
                    "search",
                    "Command palette",
                    self.command_palette.is_some(),
                    p,
                )
                .on_click(cx.listener(|this, _, window, cx| this.toggle_palette(window, cx))),
            )
            .children(self.demo_yaml.is_none().then(|| {
                widgets::icon_button("settings", "sliders", "Settings", self.settings.is_some(), p)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(cx)))
            }))
            .children(
                (self.settings.is_none() && self.updates.as_ref().is_some_and(updates::Updates::update_available))
                    .then(|| {
                        widgets::keyboard_control(
                            widgets::segment("updates-available", "Software update", true, p),
                            Role::Button,
                            p,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(cx)))
                    }),
            )
            .child(
                widgets::icon_button("background-tint", "palette", "Tint background", self.tinted, p)
                    .aria_toggled(if self.tinted { Toggled::True } else { Toggled::False })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_background_tint(cx))),
            )
    }

    fn namespace_menu(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let current = self.namespace.clone();
        let mut items = vec![(None, SharedString::from("All namespaces"))];
        items.extend(self.namespaces().into_iter().map(|n| (Some(n.to_string()), n)));
        let list = div()
            .id("namespace-list")
            .max_h(px(360.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(theme::SPACE_2))
            .children(items.into_iter().enumerate().map(|(ix, (ns, label))| {
                let selected = ns == current;
                widgets::keyboard_control(widgets::row(("ns", ix), selected, p), Role::MenuItem, p)
                    .w(px(240.))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .when(selected, |d| d.child(icon("check", theme::ICON_SMALL, p.text_primary)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.namespace = ns.clone();
                        this.menu = None;
                        this.focus.focus(window, cx);
                        cx.notify();
                    }))
            }));
        widgets::menu_surface(p).child(list)
    }

    fn dismiss_menu(&self, cx: &Context<Self>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        cx.listener(|this, _, _, cx| {
            this.menu = None;
            cx.notify();
        })
    }

    fn render_status_bar(&self, p: Palette) -> impl IntoElement {
        let sep = || div().text_color(p.text_ghost).child("·");
        let mut left = div().flex().items_center().gap(px(theme::SPACE_8)).min_w_0();
        let mut right = div().flex().items_center().gap(px(theme::SPACE_8)).flex_none();
        if let Some(cid) = &self.active {
            left = left.child(div().truncate().child(cid.clone()));
        }
        if let Some(status) = self.cluster().and_then(|c| c.status.as_ref()) {
            if !status.version.is_empty() {
                left = left.child(sep()).child(status.version.clone());
            }
            left = left.child(sep()).child(format!("{}/{} nodes ready", status.nodes_ready, status.nodes_total));
            if status.stale {
                left = left.child(sep()).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_4))
                        .text_color(p.status_warn)
                        .child(widgets::dot(p.status_warn))
                        .child("Stale"),
                );
            }
            if let (Some(cpu), Some(mem)) = (status.cpu_percent, status.mem_percent) {
                right =
                    right.child(format!("CPU {cpu:.0}%")).child(sep()).child(format!("Memory {mem:.0}%")).child(sep());
            }
            right = right.child(format!("{} ms", status.api_latency_ms));
        }
        if let Some(cluster) = self.cluster() {
            if self.kind != "overview" {
                let total = if self.kind == "problems" {
                    self.problems.rows.len()
                } else {
                    cluster.count(&self.kind).unwrap_or(0)
                };
                let shown = self.view.rows.len();
                let label = match self.kind.split_once('/') {
                    Some((_, plural)) => plural.to_string(),
                    None => self.kind_label().to_lowercase(),
                };
                let count =
                    if shown == total { format!("{total} {label}") } else { format!("{shown} of {total} {label}") };
                right = right.child(sep()).child(count);
            }
            let log_streams = u64::from(self.log_session.as_ref().is_some_and(logs::LogSession::is_streaming));
            right = right.child(sep()).child(format!("{} streams", cluster.watch_count + log_streams));
        }
        div()
            .h(px(theme::H_ROW))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(theme::SPACE_12))
            .px(px(theme::SPACE_12))
            .border_t_1()
            .border_color(p.border_strong)
            .text_size(px(theme::TEXT_CAPTION))
            .text_color(p.text_muted)
            .child(left)
            .child(right)
    }
}

/// A popover anchored just below its trigger, closed by a click outside it.
fn popover(
    trigger: Stateful<Div>,
    content: Option<Div>,
    on_dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let wrapper = div().relative().child(trigger);
    let Some(content) = content else { return wrapper };
    let trigger_bounds = Rc::new(Cell::new(None));
    let bounds_for_dismiss = trigger_bounds.clone();
    wrapper.on_children_prepainted(move |bounds, _, _| trigger_bounds.set(bounds.first().copied())).child(
        div().absolute().top_full().left_0().mt(px(theme::SPACE_4)).child(deferred(
            gpui::anchored().snap_to_window_with_margin(px(theme::PANEL_GAP)).child(
                content.occlude().on_mouse_down_out(move |event, window, cx| {
                    if !bounds_for_dismiss.get().is_some_and(|bounds| bounds.contains(&event.position)) {
                        on_dismiss(event, window, cx);
                    }
                }),
            ),
        )),
    )
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        if let Some((cid, cluster)) =
            self.active.as_ref().and_then(|cid| self.store.clusters.get(cid).map(|c| (cid, c)))
        {
            self.problems.refresh(cid, cluster, self.now);
        }
        self.notify_problems(window, cx);
        self.refresh_view();
        window.set_window_title(&match &self.active {
            Some(cid) => format!("{} — {} — k7s", self.kind_label(), cid),
            None => "k7s".into(),
        });

        let mut panel = widgets::panel(theme::RADIUS_PANEL, p)
            .flex_1()
            .min_w_0()
            .m(px(theme::PANEL_GAP))
            .child(self.render_toolbar(p, cx));
        if let Some(err) = &self.connect_error {
            panel = panel.child(div().p(px(theme::SPACE_12)).child(widgets::banner(
                format!("Couldn't connect to {}: {}", err.context, err.message),
                err.hint.clone(),
                p.error_tint,
                p.error_text,
                p,
            )));
        }
        if let Some(message) = &self.context_notice {
            panel = panel.child(
                div()
                    .id("context-notice")
                    .role(Role::Alert)
                    .aria_label(message.clone())
                    .p(px(theme::SPACE_12))
                    .child(widgets::banner(message.clone(), None, p.error_tint, p.error_text, p)),
            );
        }
        panel = panel
            .child(if let Some(settings) = self.render_settings(p, cx) {
                settings
            } else if let Some(create) = self.render_create_yaml(p, cx) {
                create
            } else if self.kind == "overview" {
                self.render_cluster_overview(p, cx)
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.render_table(p, cx))
                    .children(self.render_detail(p, cx))
                    .into_any_element()
            })
            .children(self.kubectl_terminal.as_ref().map(|_| self.render_terminal(terminal::Mode::Kubectl, p, cx)))
            .children(self.render_forwards(p, cx))
            .child(self.render_status_bar(p));

        div()
            .id("workspace")
            .relative()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_select_next))
            .on_action(cx.listener(Self::on_select_previous))
            .on_action(cx.listener(Self::on_close_detail))
            .on_action(cx.listener(|this, _: &palette::Toggle, window, cx| this.toggle_palette(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleTerminal, window, cx| this.toggle_kubectl_terminal(window, cx)))
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|this, _: &mkit::search_field::FocusSearch, window, cx| {
                this.search.focus_handle(cx).focus(window, cx);
            }))
            .size_full()
            .flex()
            .bg(p.bg_canvas)
            .font_family(theme::FONT_SANS)
            .text_size(px(theme::TEXT_BODY))
            .line_height(px(theme::LINE_BODY))
            .text_color(p.text_primary)
            .child(self.render_sidebar(p, cx))
            .child(panel)
            .children(self.render_palette(p, cx))
    }
}
