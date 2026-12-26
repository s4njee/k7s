//! The resource table: a 28 px sortable header over a virtualised list of
//! 28 px rows. Colour comes only from each cell's tone, and a status colour
//! always sits next to its word.

use std::cmp::Ordering;
use std::sync::Arc;

use gpui::{AnyElement, Context, FontWeight, MouseButton, Role, SharedString, div, prelude::*, uniform_list};

use super::Workspace;
use super::widgets::{self, icon};
use crate::model::{self, Health, Row, Tone};
use crate::scale::px;
use crate::theme::{self, Palette};

#[derive(Clone, Copy)]
enum Width {
    /// Takes a share of the spare width, never narrower than this.
    Flex(f32),
    Fixed(f32),
}

impl Width {
    fn minimum(self) -> f32 {
        match self {
            Self::Flex(width) | Self::Fixed(width) => width,
        }
    }
}

fn width_of(column: &str) -> Width {
    match column {
        "NAME" => Width::Flex(200.),
        "MESSAGE" | "OBJECT" | "IMAGES" | "LABELS" | "RULES" | "HOSTS" => Width::Flex(160.),
        "REASON" => Width::Flex(220.),
        "AGE" => Width::Fixed(54.),
        "READY" | "CPU" => Width::Fixed(58.),
        "UPDATED" | "LAST SEEN" => Width::Fixed(64.),
        "RESTARTS" | "MEM" => Width::Fixed(68.),
        "COUNT" | "REVISION" => Width::Fixed(72.),
        "TYPE" => Width::Fixed(84.),
        "NAMESPACE" => Width::Fixed(126.),
        "STATUS" => Width::Fixed(138.),
        _ => Width::Fixed(120.),
    }
}

/// kubectl's upper-case headers in the design system's sentence case,
/// keeping acronyms: "APP VERSION" → "App version", "CLUSTER-IP" → "Cluster-IP".
pub(super) fn sentence_case(header: &str) -> SharedString {
    const ACRONYMS: &[&str] =
        &["CPU", "IP", "IPS", "URL", "TLS", "API", "UID", "QOS", "PV", "PVC", "CIDR", "DNS", "TTL"];
    let mut out = String::with_capacity(header.len());
    let mut word = String::new();
    let mut first = true;
    let flush = |word: &mut String, out: &mut String, first: &mut bool| {
        if word.is_empty() {
            return;
        }
        if ACRONYMS.contains(&word.as_str()) {
            out.push_str(word);
        } else if *first {
            let lower = word.to_lowercase();
            let mut chars = lower.chars();
            if let Some(c) = chars.next() {
                out.extend(c.to_uppercase());
                out.push_str(chars.as_str());
            }
        } else {
            out.push_str(&word.to_lowercase());
        }
        *first = false;
        word.clear();
    };
    for c in header.chars() {
        if c.is_alphanumeric() {
            word.push(c);
        } else {
            flush(&mut word, &mut out, &mut first);
            out.push(c);
        }
    }
    flush(&mut word, &mut out, &mut first);
    out.into()
}

fn tone_color(tone: Tone, selected: bool, p: Palette) -> gpui::Rgba {
    match tone {
        // A name lifts to primary only when its row is selected.
        Tone::Primary if selected => p.text_primary,
        Tone::Primary | Tone::Secondary => p.text_muted,
        Tone::Muted if selected => p.text_muted,
        Tone::Muted => p.text_faint,
        Tone::Ok => p.progress_complete,
        Tone::Warn => p.status_warn,
        Tone::Err => p.status_error,
    }
}

fn compare(a: &Row, b: &Row, column: usize) -> Ordering {
    match (a.cells.get(column), b.cells.get(column)) {
        (Some(x), Some(y)) => match (x.sort, y.sort) {
            (Some(l), Some(r)) => l.partial_cmp(&r).unwrap_or(Ordering::Equal),
            // Ages sort by timestamp, newest first when ascending, like kubectl's AGE.
            _ if x.age && y.age => y.text.cmp(&x.text),
            _ => natural(&x.text, &y.text),
        },
        (a, b) => a.is_some().cmp(&b.is_some()),
    }
}

/// Case-insensitive, with runs of digits compared as numbers ("web-2" < "web-10").
fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut n = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        n.push(c);
                        it.next();
                    }
                    n
                };
                let (l, r) = (take(&mut a), take(&mut b));
                let l = l.trim_start_matches('0');
                let r = r.trim_start_matches('0');
                match l.len().cmp(&r.len()).then_with(|| l.cmp(r)) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(x), Some(y)) => {
                match x.to_lowercase().cmp(y.to_lowercase()) {
                    Ordering::Equal => {}
                    other => return other,
                }
                a.next();
                b.next();
            }
        }
    }
}

impl Workspace {
    /// Rebuild the sorted, filtered rows when anything they depend on moved.
    pub(super) fn refresh_view(&mut self) {
        let Some(cid) = self.active.clone() else {
            self.view = Default::default();
            return;
        };
        let problems = self.kind == "problems";
        let revision =
            if problems { self.problems.revision() } else { self.cluster().map_or(0, |c| c.revision(&self.kind)) };
        let namespace = if self.cluster_scoped() { None } else { self.namespace.clone() };
        let gitops_revision = self.cluster().map(super::gitops::revisions).unwrap_or_default();
        let key = (cid, self.kind.clone(), revision, gitops_revision, self.filter.clone(), namespace.clone(), self.sort);
        if self.view.key.as_ref() == Some(&key) {
            return;
        }
        let needle = self.filter.trim().to_lowercase();
        let include = |row: &Arc<Row>| {
            namespace.as_ref().is_none_or(|ns| row.namespace.as_deref() == Some(ns.as_str()))
                && (needle.is_empty() || row.cells.iter().any(|cell| cell.text.to_lowercase().contains(&needle)))
        };
        let gitops = self.cluster().map(|cluster| super::gitops::index(cluster, &self.kind)).unwrap_or_default();
        let show_sync = !gitops.is_empty() && self.cluster().is_some_and(|cluster| {
            cluster.rows_of(&self.kind).any(|row| gitops.contains_key(&super::gitops::key(row)))
        });
        let mut rows: Vec<Arc<Row>> = if problems {
            self.problems.rows.iter().filter(|row| include(row)).cloned().collect()
        } else {
            self.cluster()
                .into_iter()
                .flat_map(|cluster| cluster.rows_of(&self.kind))
                .cloned()
                .map(|row| {
                    if !show_sync {
                        return row;
                    }
                    let link = gitops.get(&super::gitops::key(&row));
                    let mut row = (*row).clone();
                    row.cells.push(super::gitops::sync_cell(link));
                    Arc::new(row)
                })
                .filter(include)
                .collect()
        };
        match self.sort {
            Some((column, descending)) => rows.sort_by(|a, b| {
                let o = compare(a, b, column).then_with(|| natural(&a.name, &b.name));
                if descending { o.reverse() } else { o }
            }),
            None if !problems => rows.sort_by(|a, b| {
                natural(a.namespace.as_deref().unwrap_or(""), b.namespace.as_deref().unwrap_or(""))
                    .then_with(|| natural(&a.name, &b.name))
            }),
            None => {}
        }
        self.view = super::View { key: Some(key), rows, gitops, show_sync };
    }

    /// Ascending, then descending, then back to the default order.
    fn toggle_sort(&mut self, column: usize, cx: &mut Context<Self>) {
        self.sort = match self.sort {
            Some((c, false)) if c == column => Some((c, true)),
            Some((c, true)) if c == column => None,
            _ => Some((column, false)),
        };
        cx.notify();
    }

    pub(super) fn select_row(&mut self, uid: String, cx: &mut Context<Self>) {
        self.pending_navigation = None;
        if self.kind == "problems" {
            if let Some(target) = self.problems.target(&uid).cloned() {
                self.jump_to(target, cx);
            }
            return;
        }
        if self.selected.as_ref() == Some(&uid) {
            return;
        }
        self.selected = Some(uid);
        self.load_pod_history(cx);
        self.load_image_reports(cx);
        self.yaml = None;
        self.yaml_edit = None;
        self.yaml_diff = None;
        self.properties = None;
        self.topology = None;
        self.detail_events = None;
        self.reset_actions();
        self.log_filter.clear();
        self.log_search.update(cx, |field, cx| field.set_query("", cx));
        match self.detail_tab {
            super::DetailTab::Yaml => self.load_yaml(cx),
            super::DetailTab::Diff => self.load_yaml_diff(cx),
            super::DetailTab::Properties => self.load_properties(cx),
            super::DetailTab::Topology => self.load_topology(cx),
            super::DetailTab::Events => self.load_events(cx),
            super::DetailTab::Logs => self.open_logs(Default::default(), cx),
            super::DetailTab::Shell => {
                self.pod_shell = None;
                self.detail_tab = super::DetailTab::Overview;
            }
            super::DetailTab::Overview => {}
        }
        cx.notify();
    }

    pub(super) fn step_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.view.rows.is_empty() {
            return;
        }
        let current = self.selected.as_ref().and_then(|uid| self.view.rows.iter().position(|r| &r.uid == uid));
        let next = match current {
            Some(ix) => (ix as isize + delta).clamp(0, self.view.rows.len() as isize - 1) as usize,
            None => 0,
        };
        self.scroll.scroll_to_item(next, gpui::ScrollStrategy::Nearest);
        let uid = self.view.rows[next].uid.clone();
        self.select_row(uid, cx);
    }

    pub(super) fn render_table(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut columns = self.columns();
        if self.view.show_sync {
            columns.push("Sync".into());
        }
        let widths: Arc<[Width]> = columns.iter().map(|c| width_of(c)).collect();
        let min_width = widths.iter().map(|width| width.minimum()).sum::<f32>()
            + columns.len().saturating_sub(1) as f32 * theme::SPACE_8
            + 2. * (theme::SPACE_4 + theme::SPACE_8);
        // Every row and the header share these boxes, so a long value
        // truncates rather than pushing its row's columns out of line.
        let cell_box = |width: Width| match width {
            Width::Flex(min) => div().flex_1().min_w(px(min)).overflow_hidden(),
            Width::Fixed(w) => div().w(px(w)).flex_none().overflow_hidden(),
        };

        let header = div()
            .h(px(theme::H_HEADER))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE_8))
            .mx(px(theme::SPACE_4))
            .px(px(theme::SPACE_8))
            .border_b_1()
            .border_color(p.border_default)
            .text_size(px(theme::TEXT_CAPTION))
            .text_color(p.text_muted)
            .children(columns.iter().enumerate().map(|(ix, name)| {
                let sorted = self.sort.filter(|(c, _)| *c == ix).map(|(_, d)| d);
                let cell = cell_box(widths[ix])
                    .id(("column", ix))
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE_2))
                    .cursor_pointer()
                    .hover(|s| s.text_color(p.text_secondary))
                    .when(sorted.is_some(), |d| d.text_color(p.text_secondary).font_weight(FontWeight::MEDIUM))
                    .child(div().min_w_0().truncate().child(sentence_case(name)))
                    .children(sorted.map(|descending| {
                        icon(if descending { "chevron-down" } else { "chevron-up" }, theme::ICON_SORT, p.text_muted)
                    }));
                widgets::keyboard_control(cell, Role::Button, p)
                    .aria_description(match sorted {
                        Some(true) => "Sorted descending",
                        Some(false) => "Sorted ascending",
                        None => "Sort column",
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_sort(ix, cx)))
            }));

        let inner = div().h_full().min_w(px(min_width)).flex().flex_col().child(header);
        let (table, empty) = if let Some(message) = self.empty_state(p) {
            (inner, Some(message))
        } else {
            let selected = self.selected.clone();
            let rows = uniform_list(
                "rows",
                self.view.rows.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                    let p = theme::palette(cx);
                    range
                        .filter_map(|ix| this.view.rows.get(ix).cloned().map(|r| (ix, r)))
                        .map(|(ix, row)| {
                            let is_selected = selected.as_ref() == Some(&row.uid);
                            let uid = row.uid.clone();
                            let context_uid = uid.clone();
                            let row = widgets::row(("row", ix), is_selected, p)
                                .h(px(theme::H_ROW - theme::SPACE_2))
                                .gap(px(theme::SPACE_8))
                                .children(row.cells.iter().take(widths.len()).enumerate().map(|(c, cell)| {
                                    let color = tone_color(cell.tone, is_selected, p);
                                    let text: SharedString = if cell.age {
                                        model::age(&cell.text, this.now).into()
                                    } else {
                                        cell.text.clone()
                                    };
                                    cell_box(widths[c])
                                        .flex()
                                        .items_center()
                                        .gap(px(theme::SPACE_6))
                                        .text_color(color)
                                        .children(cell.dot.then(|| widgets::dot(color)))
                                        .child(div().min_w_0().truncate().child(text))
                                }))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, _, window, cx| {
                                        if this.action_available() || this.bookmark_available() {
                                            this.focus.focus(window, cx);
                                            this.select_row(context_uid.clone(), cx);
                                            if !this.actions_open {
                                                this.toggle_actions(cx);
                                            }
                                        }
                                    }),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.focus.focus(window, cx);
                                    this.select_row(uid.clone(), cx);
                                }));
                            div().h(px(theme::H_ROW)).w_full().py(px(theme::SPACE_2 / 2.)).child(row)
                        })
                        .collect()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h_0()
            .px(px(theme::SPACE_4))
            .py(px(theme::SPACE_4));
            (inner.child(rows), None)
        };

        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(p.bg_app)
            .child(
                div()
                    .id("table-columns")
                    .when(empty.is_some(), |d| d.h(px(theme::H_HEADER)).flex_none())
                    .when(empty.is_none(), |d| d.flex_1().min_h_0())
                    .overflow_x_scroll()
                    .overflow_y_hidden()
                    .track_scroll(&self.column_scroll)
                    .child(table),
            )
            .children(empty)
            .into_any_element()
    }

    /// What the table shows instead of rows, and why. An empty list is only
    /// "no pods" once the watcher has said so.
    fn empty_state(&self, p: Palette) -> Option<AnyElement> {
        let label = self.kind_label().to_lowercase();
        let message =
            |title: String, detail: Option<&str>| {
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(theme::SPACE_4))
                    .child(div().text_color(p.text_muted).child(title))
                    .children(detail.map(|d| {
                        div().text_size(px(theme::TEXT_CAPTION)).text_color(p.text_faint).child(d.to_string())
                    }))
                    .into_any_element()
            };
        let Some(cluster) = self.cluster() else {
            return Some(match &self.connecting {
                Some(c) => message(format!("Connecting to {c}…"), None),
                None => message("No cluster connected".into(), Some("Choose a kubeconfig context in the sidebar.")),
            });
        };
        if !self.view.rows.is_empty() {
            return None;
        }
        if self.kind == "problems" {
            let title = if !self.filter.trim().is_empty() {
                "No problems match the filter"
            } else if self.namespace.is_some() {
                "No problems in this namespace"
            } else {
                "No problems reported"
            };
            return Some(message(title.into(), None));
        }
        Some(match (cluster.health.get(&self.kind), cluster.rows.contains_key(&self.kind)) {
            (Some(Health::Forbidden), _) => div()
                .flex_1()
                .p(px(theme::SPACE_12))
                .child(widgets::banner(
                    format!("Not allowed to list {label}"),
                    Some("Your credentials can't watch this kind. Ask an admin for list and watch access.".into()),
                    p.error_tint,
                    p.error_text,
                    p,
                ))
                .into_any_element(),
            (Some(Health::Backoff), _) => message(format!("Couldn't load {label}"), Some("Retrying…")),
            (_, false) => message(format!("Loading {label}…"), None),
            (_, true) if !self.filter.trim().is_empty() => {
                message(format!("No {label} match “{}”", self.filter.trim()), None)
            }
            (_, true) => message(format!("No {label}"), self.namespace.as_ref().map(|_| "Try All namespaces.")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_read_in_sentence_case() {
        assert_eq!(sentence_case("APP VERSION"), "App version");
        assert_eq!(sentence_case("CLUSTER-IP"), "Cluster-IP");
        assert_eq!(sentence_case("CPU"), "CPU");
        assert_eq!(sentence_case("NAME"), "Name");
    }

    #[test]
    fn natural_order_compares_numbers_as_numbers() {
        assert_eq!(natural("web-2", "web-10"), Ordering::Less);
        assert_eq!(natural("Api", "api"), Ordering::Equal);
        assert_eq!(natural("a", "ab"), Ordering::Less);
    }
}
