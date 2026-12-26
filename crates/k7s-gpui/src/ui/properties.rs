//! Resource properties and the native clipboard action for Secret keys.

use gpui::{AnyElement, ClipboardItem, Context, Role, SharedString, Task, div, prelude::*};
use k7s_core::kube::{dto, mutations, objects, properties};

use super::{DetailTab, Workspace, widgets};
use crate::{
    backend::Backend,
    dashboard::Target,
    model::age,
    scale::px,
    theme::{self, Palette},
};

pub(super) enum State {
    Loading { _task: Task<()> },
    Ready { document: properties::Properties, clipboard: Option<SharedString> },
    Failed(SharedString),
}

pub(super) fn supports(kind: &str) -> bool {
    matches!(kind, "secrets" | "ingresses")
}

impl Workspace {
    pub(super) fn load_properties(&mut self, cx: &mut Context<Self>) {
        let (Some(cid), Some(uid)) = (self.active.clone(), self.selected.clone()) else { return };
        let kind = self.kind.clone();
        let Some(row) = self.cluster().and_then(|cluster| cluster.rows.get(&kind)?.get(&uid)).cloned() else {
            return;
        };
        let call = cx.global::<Backend>().query({
            let cid = cid.clone();
            let kind = kind.clone();
            move |manager| async move {
                let client = objects::require_client(&manager, &cid).await?;
                properties::gather(client, &kind, row.namespace.as_deref().unwrap_or_default(), &row.name).await
            }
        });
        let task = cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                if workspace.active.as_ref() != Some(&cid)
                    || workspace.kind != kind
                    || workspace.selected.as_ref() != Some(&uid)
                    || workspace.detail_tab != DetailTab::Properties
                {
                    return;
                }
                workspace.properties = Some(match result {
                    Some(Ok(document)) => State::Ready { document, clipboard: None },
                    Some(Err(error)) => State::Failed(error.envelope().message.into()),
                    None => State::Failed("The request was cancelled.".into()),
                });
                cx.notify();
            });
        });
        self.properties = Some(State::Loading { _task: task });
    }

    pub(super) fn copy_secret(&mut self, key: String, cx: &mut Context<Self>) {
        let (Some(cid), Some(uid)) = (self.active.clone(), self.selected.clone()) else { return };
        if self.kind != "secrets" || self.detail_tab != DetailTab::Properties {
            return;
        }
        let Some(row) = self.cluster().and_then(|cluster| cluster.rows.get("secrets")?.get(&uid)).cloned() else {
            return;
        };
        let call = cx.global::<Backend>().query({
            let cid = cid.clone();
            let uid = uid.clone();
            let key = key.clone();
            move |manager| async move {
                let target = mutations::Target {
                    cid: &cid,
                    kind: "secrets",
                    namespace: row.namespace.as_deref().unwrap_or_default(),
                    name: &row.name,
                    uid: Some(&uid),
                };
                objects::read_secret_value(&manager, target, &key).await
            }
        });
        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                if workspace.active.as_ref() != Some(&cid)
                    || workspace.kind != "secrets"
                    || workspace.selected.as_ref() != Some(&uid)
                    || workspace.detail_tab != DetailTab::Properties
                {
                    return;
                }
                let Some(State::Ready { clipboard, .. }) = &mut workspace.properties else { return };
                *clipboard = Some(match result {
                    Some(Ok(value)) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(value));
                        format!("Copied {key}.").into()
                    }
                    Some(Err(error)) => error.envelope().message.into(),
                    None => "The clipboard request was cancelled.".into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_properties(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let (document, clipboard) = match &self.properties {
            Some(State::Ready { document, clipboard }) => (document, clipboard),
            Some(State::Failed(message)) => return message_panel(message.clone(), p),
            Some(State::Loading { .. }) | None => return message_panel("Loading properties…".into(), p),
        };
        div()
            .id("resource-properties")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(theme::SPACE_8))
            .p(px(theme::SPACE_8))
            .children(clipboard.as_ref().map(|notice| div().text_color(p.text_muted).child(notice.clone())))
            .children(document.sections.iter().enumerate().map(|(index, section)| {
                let heading = widgets::section_label(section.title.clone(), p);
                let copy_keys = self.kind == "secrets" && section.title == "Data";
                let content = match &section.body {
                    properties::Body::Fields { fields } => div()
                        .flex()
                        .flex_col()
                        .children(fields.iter().enumerate().map(|(row, field)| {
                            div()
                                .flex()
                                .gap(px(theme::SPACE_8))
                                .py(px(theme::SPACE_4))
                                .child(
                                    div().w(px(105.)).flex_none().text_color(p.text_muted).child(field.label.clone()),
                                )
                                .child(div().flex_1().min_w_0().child(self.property_cell(
                                    (index, row, 0),
                                    &field.value,
                                    field.nav.as_ref(),
                                    p,
                                    cx,
                                )))
                        }))
                        .into_any_element(),
                    properties::Body::Chips { chips } => div()
                        .flex()
                        .flex_wrap()
                        .gap(px(theme::SPACE_4))
                        .children(chips.iter().map(|chip| {
                            div()
                                .text_size(px(theme::TEXT_MONO))
                                .text_color(p.text_secondary)
                                .child(format!("{}={}", chip.key, chip.value))
                        }))
                        .into_any_element(),
                    properties::Body::Table { columns, rows } => {
                        if rows.is_empty() {
                            div()
                                .text_color(p.text_muted)
                                .child(section.empty_note.clone().unwrap_or_default())
                                .into_any_element()
                        } else {
                            let column = |value| div().flex_none().w(px(112.)).min_w_0().child(value);
                            div()
                                .id(("properties-table", index))
                                .overflow_x_scroll()
                                .flex()
                                .flex_col()
                                .child(div().flex().gap(px(theme::SPACE_4)).text_color(p.text_muted).children(
                                    columns.iter().map(|label| column(div().child(label.clone()).into_any_element())),
                                ))
                                .children(rows.iter().enumerate().map(|(row_index, row)| {
                                    div()
                                        .flex()
                                        .gap(px(theme::SPACE_4))
                                        .items_center()
                                        .border_t_1()
                                        .border_color(p.border_row)
                                        .py(px(theme::SPACE_4))
                                        .children(row.iter().enumerate().map(|(col, cell)| {
                                            column(self.property_cell(
                                                (index, row_index, col),
                                                cell,
                                                cell.nav.as_ref(),
                                                p,
                                                cx,
                                            ))
                                        }))
                                        .children(copy_keys.then(|| row.first()).flatten().map(|cell| {
                                            let key = cell.text.clone();
                                            widgets::keyboard_control(
                                                widgets::segment(("copy-secret", row_index), "Copy value", false, p),
                                                Role::Button,
                                                p,
                                            )
                                            .aria_label(format!("Copy Secret key {key}"))
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| this.copy_secret(key.clone(), cx)),
                                            )
                                        }))
                                }))
                                .into_any_element()
                        }
                    }
                };
                widgets::panel(theme::RADIUS_CARD, p).flex_none().p(px(theme::SPACE_8)).child(heading).child(content)
            }))
            .into_any_element()
    }

    fn property_cell(
        &self,
        id: (usize, usize, usize),
        cell: &dto::Cell,
        nav: Option<&dto::NavTarget>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text: SharedString = if cell.format == Some("age") {
            format!("{} ({})", age(&cell.text, self.now), cell.text).into()
        } else {
            cell.text.clone().into()
        };
        let tone = match cell.tone {
            dto::Tone::Bad => p.status_error,
            dto::Tone::Warn => p.status_warn,
            dto::Tone::Good => p.progress_complete,
            dto::Tone::Muted => p.text_muted,
            _ => p.text_secondary,
        };
        let Some(nav) = nav else { return div().text_color(tone).child(text).into_any_element() };
        let target = Target {
            kind: nav.kind.clone(),
            namespace: nav.namespace.clone().map(Into::into),
            name: nav.name.clone().into(),
        };
        let label = format!("Open {} {}", target.kind, target.name);
        let button = widgets::keyboard_control(
            div()
                .id(SharedString::from(format!("property-link-{}-{}-{}", id.0, id.1, id.2)))
                .cursor_pointer()
                .text_color(tone)
                .hover(|button| button.text_color(p.accent_text))
                .child(text),
            Role::Button,
            p,
        )
        .aria_label(label)
        .on_click(cx.listener(move |this, _, _, cx| this.jump_to(target.clone(), cx)));
        button.into_any_element()
    }
}

fn message_panel(message: SharedString, p: Palette) -> AnyElement {
    div().p(px(theme::SPACE_12)).text_color(p.text_muted).child(message).into_any_element()
}
