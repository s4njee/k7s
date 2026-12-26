//! Keyboard navigation over the workspace's already loaded catalog and rows.

use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable, KeyBinding, MouseButton, Role, ScrollHandle, SharedString,
    Subscription, Window, actions, div, prelude::*,
};
use mkit::text_field::{InputChanged, TextField};

use super::{Workspace, actions::Action, widgets};
use crate::dashboard::Target;
use crate::kinds;
use crate::model::Health;
use crate::scale::px;
use crate::theme::{self, Palette};

actions!(command_palette, [Toggle, Previous, Next, Accept, Dismiss, KeepFocus]);

const CONTEXT: &str = "CommandPalette";
const MAX_RESULTS: usize = 36;

pub(super) fn key_bindings() -> [KeyBinding; 8] {
    [
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" }, Toggle, Some("Workspace")),
        KeyBinding::new(":", Toggle, Some(super::ROW_KEYS)),
        KeyBinding::new("up", Previous, Some(CONTEXT)),
        KeyBinding::new("down", Next, Some(CONTEXT)),
        KeyBinding::new("enter", Accept, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
        KeyBinding::new("tab", KeepFocus, Some(CONTEXT)),
        KeyBinding::new("shift-tab", KeepFocus, Some(CONTEXT)),
    ]
}

#[derive(Clone)]
enum Destination {
    Kind(String),
    Object(Target),
    Context(String),
    Namespace(Option<String>),
    Settings,
    Import,
    Terminal,
    RowAction(Action),
}

struct Entry {
    label: SharedString,
    hint: SharedString,
    icon: Option<&'static str>,
    score: usize,
    destination: Destination,
}

pub(super) struct CommandPalette {
    field: Entity<TextField>,
    previous_focus: Option<FocusHandle>,
    items: Vec<Entry>,
    cursor: usize,
    scroll: ScrollHandle,
    _subscription: Subscription,
}

fn raw_query(input: &str) -> (Option<&str>, &str) {
    let raw = input.trim();
    if let Some(scoped) = raw.strip_prefix("ns:") {
        let (namespace, query) = scoped.split_once(char::is_whitespace).unwrap_or((scoped, ""));
        (Some(namespace), query.trim())
    } else {
        (None, raw)
    }
}

/// Prefer an exact match, then prefixes and contiguous substrings. A final
/// subsequence pass supports quick input such as "cmap" for "ConfigMaps".
fn score(query: &str, value: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
    let value = value.to_lowercase();
    if value == query {
        return Some(500);
    }
    if let Some(index) = value.find(query) {
        return Some(if index == 0 { 400 } else { 300 - index.min(100) });
    }
    let mut rest = value.as_str();
    let mut gap = 0;
    for letter in query.chars() {
        let index = rest.find(letter)?;
        gap += index;
        rest = &rest[index + letter.len_utf8()..];
    }
    Some(180 - gap.min(160))
}

fn best(query: &str, label: &str, alias: &str) -> Option<usize> {
    score(query, label).max(score(query, alias))
}

impl Workspace {
    fn palette_entries(&self, input: &str) -> Vec<Entry> {
        let (namespace, query) = raw_query(input);
        let needle = query.to_lowercase();
        let namespace_query = namespace.map(str::to_lowercase);
        let mut entries = Vec::new();
        if namespace.is_none() {
            self.palette_navigation(&needle, &mut entries);
        }
        if let Some(query) = namespace_query.as_deref().filter(|_| needle.is_empty()) {
            let namespaces = self.namespaces();
            entries.extend(
                std::iter::once((None, SharedString::from("All namespaces")))
                    .chain(namespaces.into_iter().map(|name| (Some(name.to_string()), name)))
                    .filter_map(|(namespace, label)| {
                        Some(Entry {
                            score: score(query, &label)?,
                            label,
                            hint: "Namespace".into(),
                            icon: None,
                            destination: Destination::Namespace(namespace),
                        })
                    }),
            );
        }
        if !needle.is_empty() {
            self.palette_objects(&needle, namespace.filter(|name| !name.is_empty()), &mut entries);
        }
        entries.sort_by(|left, right| {
            right
                .score
                .cmp(&left.score)
                .then_with(|| left.label.cmp(&right.label))
                .then_with(|| left.hint.cmp(&right.hint))
        });
        entries.truncate(MAX_RESULTS);
        entries
    }

    fn palette_navigation(&self, needle: &str, entries: &mut Vec<Entry>) {
        let cluster = self.cluster();
        let kinds = kinds::KINDS
            .iter()
            .filter(|kind| cluster.and_then(|cluster| cluster.health.get(kind.id)) != Some(&Health::Unsupported));
        entries.extend(kinds.filter_map(|kind| {
            Some(Entry {
                score: best(needle, kind.label, kind.id)?,
                label: kind.label.into(),
                hint: kind.group.label().into(),
                icon: Some(kind.group.icon()),
                destination: Destination::Kind(kind.id.into()),
            })
        }));
        if let Some(cluster) = cluster {
            entries.extend(cluster.custom.iter().filter_map(|kind| {
                Some(Entry {
                    score: best(needle, &kind.kind, &kind.id)?,
                    label: kind.kind.clone().into(),
                    hint: kind.group.clone().into(),
                    icon: Some(kinds::Group::Custom.icon()),
                    destination: Destination::Kind(kind.id.clone()),
                })
            }));
        }
        entries.extend(self.contexts.iter().filter_map(|context| {
            Some(Entry {
                score: best(needle, &context.name, &context.cluster)?,
                label: context.name.clone().into(),
                hint: "Cluster".into(),
                icon: None,
                destination: Destination::Context(context.name.clone()),
            })
        }));
        if self.demo_yaml.is_none() {
            let mut commands = vec![
                ("Settings", "preferences", "sliders", Destination::Settings),
                ("Import kubeconfig", "add cluster", "plus", Destination::Import),
            ];
            if self.active.is_some() {
                commands.push(("kubectl terminal", "shell", "terminal", Destination::Terminal));
            }
            entries.extend(commands.into_iter().filter_map(|(label, alias, icon, destination)| {
                Some(Entry {
                    score: best(needle, label, alias)? + 1,
                    label: label.into(),
                    hint: "Command".into(),
                    icon: Some(icon),
                    destination,
                })
            }));
            if self.action_available() && self.settings.is_none() && !needle.is_empty()
                && let Some(row) = self.selected.as_ref().and_then(|uid| self.cluster()?.rows.get(&self.kind)?.get(uid))
            {
                entries.extend(Action::available(&self.kind).iter().filter(|action| action.shown(row)).filter_map(|action| {
                    Some(Entry {
                        score: score(needle, action.label())?,
                        label: action.label().into(),
                        hint: "Selected resource".into(),
                        icon: None,
                        destination: Destination::RowAction(*action),
                    })
                }));
            }
        }
    }

    fn palette_objects(&self, query: &str, namespace: Option<&str>, entries: &mut Vec<Entry>) {
        let Some(cluster) = self.cluster() else { return };
        let bookmarks = self.bookmarks();
        for (kind, rows) in &cluster.rows {
            if kind == "events" || cluster.health.get(kind) == Some(&Health::Unsupported) {
                continue;
            }
            let custom = cluster.custom.iter().find(|custom| &custom.id == kind);
            let label = kinds::builtin(kind)
                .map(|meta| meta.label)
                .or_else(|| custom.map(|meta| meta.kind.as_str()))
                .unwrap_or(kind.as_str());
            entries.extend(
                rows.values().filter(|row| namespace.is_none() || row.namespace.as_deref() == namespace).filter_map(
                    |row| {
                        let rank = if query.contains('/') {
                            let namespace = row.namespace.as_ref()?;
                            score(query, &format!("{namespace}/{}", row.name))?
                        } else {
                            score(query, &row.name)?
                        };
                        let hint = row.namespace.as_ref().map_or_else(|| label.into(), |ns| format!("{label} · {ns}"));
                        let bookmarked = bookmarks.iter().any(|bookmark| bookmark.matches(kind, row));
                        Some(Entry {
                            score: rank + if bookmarked { 55 } else { 0 },
                            label: row.name.clone(),
                            hint: hint.into(),
                            icon: None,
                            destination: Destination::Object(Target {
                                kind: kind.clone(),
                                name: row.name.clone(),
                                namespace: row.namespace.clone(),
                            }),
                        })
                    },
                ),
            );
        }
    }

    pub(super) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.close_palette(window, cx);
            return;
        }
        self.menu = None;
        let previous_focus = window.focused(cx);
        let field = cx.new(|cx| {
            TextField::new(cx)
                .with_label("Search commands and resources")
                .with_placeholder("Search commands and resources")
        });
        let subscription = cx.subscribe(&field, |workspace: &mut Self, _, event: &InputChanged, cx| {
            let items = workspace.palette_entries(&event.0);
            if let Some(palette) = &mut workspace.command_palette {
                palette.items = items;
                palette.cursor = 0;
                palette.scroll.set_offset(gpui::point(px(0.), px(0.)));
                cx.notify();
            }
        });
        field.focus_handle(cx).focus(window, cx);
        self.command_palette = Some(CommandPalette {
            field,
            previous_focus,
            items: self.palette_entries(""),
            cursor: 0,
            scroll: ScrollHandle::new(),
            _subscription: subscription,
        });
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.command_palette.take() {
            palette.previous_focus.as_ref().unwrap_or(&self.focus).focus(window, cx);
            cx.notify();
        }
    }

    fn step_palette(&mut self, offset: isize, cx: &mut Context<Self>) {
        let Some(palette) = &mut self.command_palette else { return };
        palette.cursor = palette.cursor.saturating_add_signed(offset).min(palette.items.len().saturating_sub(1));
        if !palette.items.is_empty() {
            palette.scroll.scroll_to_item(palette.cursor);
        }
        cx.notify();
    }

    fn accept_palette(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.command_palette.as_ref().and_then(|palette| {
            palette.items.get(index.unwrap_or(palette.cursor)).map(|entry| entry.destination.clone())
        }) else {
            return;
        };
        self.close_palette(window, cx);
        self.focus.focus(window, cx);
        match target {
            Destination::Kind(kind) => {
                self.settings = None;
                self.select_kind(kind, cx);
            }
            Destination::Object(target) => {
                self.settings = None;
                self.jump_to(target, cx);
            }
            Destination::Context(context) => {
                self.settings = None;
                self.connect(context, cx);
            }
            Destination::Namespace(namespace) => {
                self.settings = None;
                self.namespace = namespace;
                self.close_detail(window, cx);
            }
            Destination::Settings if self.settings.is_none() => self.toggle_settings(cx),
            Destination::Settings => {}
            Destination::Import => self.pick_kubeconfig(cx),
            Destination::Terminal => {
                self.settings = None;
                self.toggle_kubectl_terminal(window, cx);
            }
            Destination::RowAction(action) => self.choose_action(action, cx),
        }
        cx.notify();
    }

    pub(super) fn render_palette(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let palette = self.command_palette.as_ref()?;
        let field = palette.field.clone();
        let body = div()
            .id("command-palette")
            .role(Role::Dialog)
            .aria_label("Command palette")
            .key_context(CONTEXT)
            .w_full()
            .max_w(px(620.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.step_palette(-1, cx)))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.step_palette(1, cx)))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.close_palette(window, cx)))
            .on_action(cx.listener(|this, _: &Accept, window, cx| this.accept_palette(None, window, cx)))
            .on_action(move |_: &KeepFocus, window, cx| field.focus_handle(cx).focus(window, cx))
            .child(
                widgets::panel(theme::RADIUS_PANEL, p)
                    .bg(p.bg_elevated)
                    .child(div().p(px(theme::SPACE_8)).child(palette.field.clone()))
                    .child(
                        div()
                            .id("command-palette-results")
                            .role(Role::ListBox)
                            .aria_label("Results")
                            .track_scroll(&palette.scroll)
                            .max_h(px(390.))
                            .overflow_y_scroll()
                            .px(px(theme::SPACE_4))
                            .pb(px(theme::SPACE_4))
                            .children(palette.items.iter().enumerate().map(|(index, item)| {
                                let selected = palette.cursor == index;
                                widgets::row(("command-result", index), selected, p)
                                    .role(Role::ListBoxOption)
                                    .aria_label(format!("{}. {}", item.label, item.hint))
                                    .aria_selected(selected)
                                    .when(selected, |row| row.aria_active_descendant())
                                    .children(
                                        item.icon.map(|icon| widgets::icon(icon, theme::ICON_SMALL, p.text_muted)),
                                    )
                                    .child(div().flex_1().min_w_0().truncate().child(item.label.clone()))
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(theme::TEXT_CAPTION))
                                            .text_color(p.text_muted)
                                            .child(item.hint.clone()),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.accept_palette(Some(index), window, cx)
                                    }))
                            }))
                            .children(palette.items.is_empty().then(|| {
                                div()
                                    .id("command-palette-empty")
                                    .role(Role::Status)
                                    .aria_label("No matches")
                                    .p(px(theme::SPACE_12))
                                    .text_color(p.text_muted)
                                    .child("No matches")
                            })),
                    ),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(68.))
                .px(px(theme::SPACE_16))
                .bg(gpui::black().opacity(0.50))
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_palette(window, cx)))
                .child(body)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranking_prefers_a_prefix_over_a_subsequence_and_parses_scope() {
        assert_eq!(raw_query("  ns:staging   wiki "), (Some("staging"), "wiki"));
        assert_eq!(raw_query("ns:sta"), (Some("sta"), ""));
        assert_eq!(raw_query("release ns:staging"), (None, "release ns:staging"));
        assert!(score("wiki", "Wiki") > score("wiki", "wiki-docs"));
        assert!(score("cmap", "cmap-fixture") > score("cmap", "ConfigMaps"));
        assert_eq!(score("wiqx", "wiki"), None);
    }
}
