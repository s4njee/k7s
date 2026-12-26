//! YAML editing, server-validated previews and last-applied diffs.

use std::sync::Arc;

use gpui::{AnyElement, Context, Entity, Role, SharedString, div, prelude::*, uniform_list};
use k7s_core::kube::{mutations, yaml};
use mkit::text_area::TextArea;
use similar::{ChangeTag, TextDiff};

use super::{DetailTab, Workspace, Yaml, widgets};
use crate::backend::Backend;
use crate::scale::px;
use crate::theme::{self, Palette};

#[derive(Clone)]
struct Selection {
    cid: String,
    kind: String,
    namespace: String,
    name: String,
    uid: String,
}

impl Selection {
    fn target(&self) -> mutations::Target<'_> {
        mutations::Target {
            cid: &self.cid,
            kind: &self.kind,
            namespace: &self.namespace,
            name: &self.name,
            uid: Some(&self.uid),
        }
    }

    fn is_current(&self, ws: &Workspace) -> bool {
        ws.active.as_ref() == Some(&self.cid) && ws.kind == self.kind && ws.selected.as_ref() == Some(&self.uid)
    }
}

pub(super) struct DiffLine {
    change: ChangeTag,
    text: SharedString,
}

pub(super) enum DiffState {
    Loading,
    Ready(Arc<Vec<DiffLine>>),
    Missing,
    Error(SharedString),
}

pub(super) struct Editor {
    id: u64,
    selection: Selection,
    field: Entity<TextArea>,
    mode: EditMode,
    note: Option<SharedString>,
}

enum EditMode {
    Draft,
    Checking,
    Review { text: String, rows: Arc<Vec<DiffLine>> },
    Saving,
}

pub(super) fn supports_diff(kind: &str) -> bool {
    !matches!(kind, "helm" | "releases" | "problems" | "overview")
}

pub(super) fn diff_rows(before: &str, after: &str) -> Arc<Vec<DiffLine>> {
    let diff = TextDiff::from_lines(before, after);
    let mut rows = Vec::new();
    for (index, group) in diff.grouped_ops(3).into_iter().enumerate() {
        if index > 0 {
            rows.push(DiffLine { change: ChangeTag::Equal, text: "⋯".into() });
        }
        rows.extend(group.iter().flat_map(|op| diff.iter_changes(op)).map(|line| DiffLine {
            change: line.tag(),
            text: line.value().trim_end_matches(['\r', '\n']).to_owned().into(),
        }));
    }
    Arc::new(rows)
}

pub(super) fn render_diff_rows(rows: Arc<Vec<DiffLine>>, p: Palette) -> AnyElement {
    if rows.is_empty() {
        return div().p(px(theme::SPACE_12)).text_color(p.text_muted).child("No changes.").into_any_element();
    }
    let widest = rows.iter().enumerate().max_by_key(|(_, row)| row.text.len()).map(|(index, _)| index);
    uniform_list("yaml-diff-lines", rows.len(), move |range, _, _| {
        range
            .map(|index| {
                let row = &rows[index];
                let (mark, foreground) = match row.change {
                    ChangeTag::Equal => (" ", p.console_muted),
                    ChangeTag::Delete => ("−", p.status_error),
                    ChangeTag::Insert => ("+", p.progress_complete),
                };
                div()
                    .h(px(18.))
                    .flex()
                    .px(px(theme::SPACE_8))
                    .gap(px(theme::SPACE_8))
                    .whitespace_nowrap()
                    .text_color(foreground)
                    .child(div().flex_none().w(px(12.)).child(mark))
                    .child(div().flex_none().child(row.text.clone()))
            })
            .collect::<Vec<_>>()
    })
    .flex_1()
    .min_h_0()
    .font_family(theme::FONT_MONO)
    .text_size(px(theme::TEXT_MONO))
    .bg(p.console_background)
    .with_width_from_item(widest)
    .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
    .into_any_element()
}

impl Workspace {
    fn yaml_selection(&self) -> Option<Selection> {
        let cid = self.active.clone()?;
        let uid = self.selected.clone()?;
        let row = self.cluster()?.rows.get(&self.kind)?.get(&uid)?;
        Some(Selection {
            cid,
            kind: self.kind.clone(),
            namespace: row.namespace.as_deref().unwrap_or_default().to_owned(),
            name: row.name.to_string(),
            uid,
        })
    }

    pub(super) fn load_yaml_diff(&mut self, cx: &mut Context<Self>) {
        if self.demo_yaml.is_some() {
            self.yaml_diff = Some(DiffState::Missing);
            return;
        }
        let Some(selection) = self.yaml_selection() else { return };
        self.yaml_seq += 1;
        let id = self.yaml_seq;
        let target = selection.clone();
        self.yaml_diff = Some(DiffState::Loading);
        let call = cx.global::<Backend>().call(move |manager| async move {
            yaml::get_diff(&manager, target.target()).await.map_err(|error| error.envelope().message)
        });
        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |ws, cx| {
                if ws.yaml_seq != id || ws.detail_tab != DetailTab::Diff || !selection.is_current(ws) {
                    return;
                }
                ws.yaml_diff = Some(match result {
                    Some(Ok(diff)) => match diff.baseline {
                        Some(baseline) => DiffState::Ready(diff_rows(&baseline, &diff.live)),
                        None => DiffState::Missing,
                    },
                    Some(Err(error)) => DiffState::Error(error.into()),
                    None => DiffState::Error("The diff request was cancelled.".into()),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_yaml_diff(&self, p: Palette) -> AnyElement {
        let message = match &self.yaml_diff {
            Some(DiffState::Ready(rows)) => return render_diff_rows(rows.clone(), p),
            Some(DiffState::Missing) => "No last-applied configuration is available.".into(),
            Some(DiffState::Error(error)) => error.clone(),
            _ => "Loading diff…".into(),
        };
        div().p(px(theme::SPACE_12)).text_color(p.text_muted).child(message).into_any_element()
    }

    pub(super) fn open_yaml_editor(&mut self, cx: &mut Context<Self>) {
        let Some((_, Yaml::Ready { text, .. })) = &self.yaml else { return };
        let Some(selection) = self.yaml_selection() else { return };
        if self.demo_yaml.is_some() || !yaml::can_edit(&selection.kind) {
            return;
        }
        let text = text.to_string();
        let field = cx.new(|cx| {
            let mut input = TextArea::new(cx).with_label("Resource YAML");
            input.set_value(text, cx);
            input
        });
        self.yaml_seq += 1;
        self.yaml_edit = Some(Editor { id: self.yaml_seq, selection, field, mode: EditMode::Draft, note: None });
        cx.notify();
    }

    fn preview_yaml_edit(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.yaml_edit.as_mut().filter(|editor| matches!(editor.mode, EditMode::Draft)) else {
            return;
        };
        let id = editor.id;
        let selection = editor.selection.clone();
        let text = editor.field.read(cx).text().to_owned();
        editor.mode = EditMode::Checking;
        editor.note = None;
        let call = cx.global::<Backend>().call({
            let text = text.clone();
            move |manager| async move {
                yaml::dry_run(&manager, selection.target(), &text).await.map_err(|error| error.envelope().message)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |ws, cx| {
                let Some(editor) = ws.yaml_edit.as_mut().filter(|editor| editor.id == id) else { return };
                match result {
                    Some(Ok(diff)) => {
                        editor.mode = EditMode::Review { text, rows: diff_rows(&diff.current, &diff.proposed) }
                    }
                    Some(Err(error)) => {
                        editor.mode = EditMode::Draft;
                        editor.note = Some(error.into());
                    }
                    None => {
                        editor.mode = EditMode::Draft;
                        editor.note = Some("The preview was cancelled.".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_yaml_edit(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.yaml_edit.as_mut() else { return };
        let EditMode::Review { text, .. } = &editor.mode else { return };
        let id = editor.id;
        let selection = editor.selection.clone();
        let text = text.clone();
        editor.mode = EditMode::Saving;
        let call = cx.global::<Backend>().call(move |manager| async move {
            yaml::apply(&manager, selection.target(), &text).await.map_err(|error| error.envelope().message)
        });
        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |ws, cx| {
                let Some(editor) = ws.yaml_edit.as_mut().filter(|editor| editor.id == id) else { return };
                match result {
                    Some(Ok(())) => {
                        ws.yaml_edit = None;
                        ws.load_yaml(cx);
                    }
                    Some(Err(error)) => {
                        editor.mode = EditMode::Draft;
                        editor.note = Some(error.into());
                    }
                    None => {
                        editor.mode = EditMode::Draft;
                        editor.note = Some("The apply request was cancelled.".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_yaml_editor(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.yaml_edit.as_ref()?;
        let control =
            |id, name, active| widgets::keyboard_control(widgets::segment(id, name, active, p), Role::Button, p);
        let toolbar = match &editor.mode {
            EditMode::Draft => div()
                .flex()
                .gap(px(theme::SPACE_6))
                .child(
                    control("yaml-preview", "Preview", true)
                        .on_click(cx.listener(|ws, _, _, cx| ws.preview_yaml_edit(cx))),
                )
                .child(control("yaml-cancel", "Cancel", false).on_click(cx.listener(|ws, _, _, cx| {
                    ws.yaml_edit = None;
                    ws.load_yaml(cx);
                    cx.notify();
                }))),
            EditMode::Review { .. } => div()
                .flex()
                .gap(px(theme::SPACE_6))
                .child(control("yaml-apply", "Apply", true).on_click(cx.listener(|ws, _, _, cx| ws.save_yaml_edit(cx))))
                .child(control("yaml-back", "Edit", false).on_click(cx.listener(|ws, _, _, cx| {
                    if let Some(editor) = &mut ws.yaml_edit {
                        editor.mode = EditMode::Draft;
                        cx.notify();
                    }
                }))),
            EditMode::Checking => div().child("Checking with the API server…"),
            EditMode::Saving => div().child("Applying…"),
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(theme::SPACE_8))
            .p(px(theme::SPACE_8))
            .child(toolbar)
            .children(editor.note.as_ref().map(|note| div().text_color(p.status_error).child(note.clone())));
        match &editor.mode {
            EditMode::Draft => {
                panel = panel.child(
                    div()
                        .id("yaml-editor-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .font_family(theme::FONT_MONO)
                        .child(editor.field.clone()),
                );
            }
            EditMode::Review { rows, .. } => {
                panel = panel
                    .child(div().text_color(p.text_muted).child("Live YAML vs server dry run"))
                    .child(render_diff_rows(rows.clone(), p));
            }
            EditMode::Checking | EditMode::Saving => {}
        }
        Some(panel.into_any_element())
    }
}
