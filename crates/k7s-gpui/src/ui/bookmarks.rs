//! Per-context bookmarks shared with the webview preferences.

use gpui::{AnyElement, Context, Role, SharedString, div, prelude::*};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Workspace, widgets};
use crate::dashboard::Target;
use crate::kinds::{self, Group};
use crate::model::{Row, Tone};
use crate::scale::px;
use crate::theme::{self, Palette};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(super) struct Bookmark {
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    namespace: Option<String>,
    name: String,
}

impl Bookmark {
    fn from_row(kind: &str, row: &Row) -> Self {
        Self { kind: kind.into(), namespace: row.namespace.as_deref().map(str::to_owned), name: row.name.to_string() }
    }

    pub(super) fn matches(&self, kind: &str, row: &Row) -> bool {
        self.kind == kind
            && self.name == row.name.as_ref()
            && self.namespace.as_deref().unwrap_or_default() == row.namespace.as_deref().unwrap_or_default()
    }

    fn equivalent(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.name == other.name
            && self.namespace.as_deref().unwrap_or_default() == other.namespace.as_deref().unwrap_or_default()
    }

    pub(super) fn target(&self) -> Target {
        Target {
            kind: self.kind.clone(),
            name: self.name.clone().into(),
            namespace: self.namespace.as_ref().filter(|ns| !ns.is_empty()).cloned().map(Into::into),
        }
    }
}

fn toggle(bookmarks: &mut Option<Value>, context: &str, target: &Bookmark) {
    let value = bookmarks.get_or_insert_with(|| json!({}));
    if !value.is_object() {
        *value = json!({});
    }
    let entries = &mut value[context];
    if !entries.is_array() {
        *entries = json!([]);
    }
    let Some(entries) = entries.as_array_mut() else { return };
    let before = entries.len();
    entries.retain(|entry| {
        !serde_json::from_value::<Bookmark>(entry.clone()).is_ok_and(|bookmark| target.equivalent(&bookmark))
    });
    if entries.len() == before {
        entries.push(json!(target));
    }
}

impl Workspace {
    pub(super) fn bookmark_available(&self) -> bool {
        self.active.is_some()
            && self.demo_yaml.is_none()
            && self.preferences_path.is_some()
            && !matches!(self.kind.as_str(), "overview" | "problems")
    }

    pub(super) fn bookmarks(&self) -> Vec<Bookmark> {
        self.active
            .as_ref()
            .and_then(|cid| self.preferences.bookmarks.as_ref()?.get(cid)?.as_array())
            .into_iter()
            .flatten()
            .filter_map(|entry| serde_json::from_value(entry.clone()).ok())
            .collect()
    }

    pub(super) fn toggle_selected_bookmark(&mut self, cx: &mut Context<Self>) {
        let (Some(cid), Some(uid)) = (self.active.clone(), self.selected.as_ref()) else { return };
        let Some(row) = self.cluster().and_then(|cluster| cluster.rows.get(&self.kind)?.get(uid)) else { return };
        let target = Bookmark::from_row(&self.kind, row);
        self.update_context_preferences(|prefs| toggle(&mut prefs.bookmarks, &cid, &target));
        cx.notify();
    }

    pub(super) fn render_bookmark_button(
        &self,
        row: &Row,
        compact: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bookmarked = self.bookmarks().iter().any(|bookmark| bookmark.matches(&self.kind, row));
        let label = if bookmarked { "Remove bookmark" } else { "Bookmark resource" };
        let glyph = if bookmarked { "★" } else { "☆" };
        let key = if compact { "bookmark-inspector" } else { "bookmark-action" };
        let button = widgets::keyboard_control(
            widgets::segment(key, if compact { glyph } else { label }, bookmarked, p),
            Role::Button,
            p,
        )
        .aria_label(label)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_selected_bookmark(cx)));
        mkit::tooltip::Tooltip::new(label, button).id(key).into_any_element()
    }

    pub(super) fn render_bookmarks(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bookmarks = self.bookmarks();
        if bookmarks.is_empty() {
            return None;
        }
        let expanded = !self.bookmarks_collapsed;
        let heading = widgets::keyboard_control(widgets::row("bookmarks-heading", false, p), Role::Button, p)
            .aria_label("Bookmarks")
            .aria_expanded(expanded)
            .child(widgets::icon(
                if expanded { "chevron-down" } else { "chevron-right" },
                theme::ICON_SMALL,
                p.text_faint,
            ))
            .child(div().text_color(p.text_secondary).child("Bookmarks"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.bookmarks_collapsed = !this.bookmarks_collapsed;
                cx.notify();
            }));
        let group = div().flex().flex_col().child(heading).when(expanded, |group| {
            group.children(bookmarks.into_iter().map(|bookmark| {
                let live = self.cluster().and_then(|cluster| {
                    cluster.rows_of(&bookmark.kind).find(|row| bookmark.matches(&bookmark.kind, row))
                });
                let status = live.and_then(|row| {
                    row.cells.iter().find_map(|cell| match cell.tone {
                        Tone::Ok => Some(p.progress_complete),
                        Tone::Warn => Some(p.status_warn),
                        Tone::Err => Some(p.status_error),
                        _ => None,
                    })
                });
                let icon = kinds::builtin(&bookmark.kind).map_or(Group::Custom, |kind| kind.group).icon();
                let target = bookmark.target();
                let location = target
                    .namespace
                    .as_deref()
                    .map_or_else(|| target.name.to_string(), |ns| format!("{ns}/{}", target.name));
                let label = if live.is_none() {
                    format!("{} {location}, not found", target.kind)
                } else {
                    format!("{} {location}", target.kind)
                };
                let key = SharedString::from(format!("bookmark-{}-{location}", target.kind));
                let button = widgets::keyboard_control(widgets::row(key.clone(), false, p), Role::Button, p)
                    .aria_label(label.clone())
                    .pl(px(theme::SPACE_12))
                    .child(widgets::icon(icon, theme::ICON_UI, p.text_faint))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(if live.is_some() { p.text_secondary } else { p.text_faint })
                            .child(target.name.clone()),
                    )
                    .child(if live.is_some() {
                        widgets::dot(status.unwrap_or(p.text_faint)).into_any_element()
                    } else {
                        widgets::icon("close", theme::ICON_SMALL, p.text_faint).into_any_element()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.jump_to(target.clone(), cx)));
                mkit::tooltip::Tooltip::new(label, button).id(key)
            }))
        });
        Some(group.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_webview_bookmarks_without_replacing_other_contexts() {
        let another_context = json!([{ "kind": "pods", "namespace": "prod", "name": "web" }]);
        let mut bookmarks = Some(json!({ "old": [{ "kind": "nodes", "namespace": "", "name": "worker" }],
            "another": another_context }));
        let worker = Bookmark { kind: "nodes".into(), namespace: None, name: "worker".into() };
        toggle(&mut bookmarks, "old", &worker);
        assert_eq!(bookmarks.as_ref().unwrap()["old"], json!([]));
        toggle(&mut bookmarks, "old", &worker);
        assert_eq!(bookmarks.as_ref().unwrap()["old"], json!([{ "kind": "nodes", "name": "worker" }]));
        assert_eq!(bookmarks.unwrap()["another"], another_context);
    }
}
