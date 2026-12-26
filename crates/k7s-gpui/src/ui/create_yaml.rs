//! Create one Kubernetes resource after a server-side preview.

use std::sync::Arc;

use gpui::{AnyElement, Context, Entity, Focusable, Role, SharedString, Window, div, prelude::*};
use k7s_core::kube::yaml;
use mkit::text_area::TextArea;

use super::{Workspace, widgets, yaml_edit};
use crate::{
    backend::Backend,
    dashboard::Target,
    scale::px,
    theme::{self, Palette},
};

pub(super) struct Draft {
    id: u64,
    context: String,
    namespace: String,
    field: Entity<TextArea>,
    state: State,
    error: Option<SharedString>,
}

enum State {
    Editing,
    Checking,
    Review { text: String, preview: Arc<Vec<yaml_edit::DiffLine>> },
    Creating { text: String, preview: Arc<Vec<yaml_edit::DiffLine>> },
}

impl Workspace {
    pub(super) fn open_create_yaml(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(context) = self.active.clone() else { return };
        if self.demo_yaml.is_some() {
            return;
        }
        if let Some(draft) = &self.create_yaml {
            if matches!(draft.state, State::Editing) {
                draft.field.focus_handle(cx).focus(window, cx);
            }
            return;
        }
        self.menu = None;
        self.settings = None;
        let namespace = self.namespace.clone().unwrap_or_else(|| "default".into());
        let field = cx.new(|cx| TextArea::new(cx).with_label("Resource manifest"));
        field.focus_handle(cx).focus(window, cx);
        self.yaml_seq += 1;
        self.create_yaml =
            Some(Draft { id: self.yaml_seq, context, namespace, field, state: State::Editing, error: None });
        cx.notify();
    }

    pub(super) fn close_create_yaml(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.create_yaml.as_ref().is_some_and(|draft| matches!(draft.state, State::Creating { .. })) {
            return;
        }
        self.create_yaml = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn check_create_yaml(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.create_yaml else { return };
        if !matches!(draft.state, State::Editing) {
            return;
        }
        let text = draft.field.read(cx).text().to_string();
        if text.trim().is_empty() {
            draft.error = Some("Paste a Kubernetes YAML manifest.".into());
            cx.notify();
            return;
        }
        draft.state = State::Checking;
        draft.error = None;
        self.submit_create_yaml(text, true, cx);
    }

    pub(super) fn create_reviewed_yaml(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.create_yaml else { return };
        let State::Review { text, preview } = &draft.state else { return };
        let text = text.clone();
        draft.state = State::Creating { text: text.clone(), preview: preview.clone() };
        draft.error = None;
        self.submit_create_yaml(text, false, cx);
    }

    #[cfg(feature = "snapshot")]
    pub(super) fn fill_create_yaml(&mut self, value: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.create_yaml.as_ref() {
            draft.field.update(cx, |field, cx| field.set_value(value.to_owned(), cx));
        }
    }

    #[cfg(feature = "snapshot")]
    pub(super) fn create_yaml_reviewed(&self) -> bool {
        self.create_yaml.as_ref().is_some_and(|draft| matches!(draft.state, State::Review { .. }))
    }

    fn submit_create_yaml(&mut self, text: String, dry_run: bool, cx: &mut Context<Self>) {
        let Some(draft) = &self.create_yaml else { return };
        let id = draft.id;
        let context = draft.context.clone();
        let namespace = draft.namespace.clone();
        let call = cx.global::<Backend>().call({
            let context = context.clone();
            let text = text.clone();
            move |manager| async move { yaml::create(&manager, &context, &text, &namespace, dry_run).await }
        });
        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                let Some(draft) = workspace.create_yaml.as_mut().filter(|draft| draft.id == id) else { return };
                if workspace.active.as_ref() != Some(&context) {
                    return;
                }
                match result {
                    Some(Ok(outcome)) if dry_run => {
                        draft.state = State::Review { text, preview: yaml_edit::diff_rows("", &outcome.proposed) };
                    }
                    Some(Ok(outcome)) => {
                        workspace.create_yaml = None;
                        if let Some(created) = outcome.created {
                            let target = Target {
                                kind: created.kind,
                                name: created.name.into(),
                                namespace: created.namespace.map(Into::into),
                            };
                            workspace.jump_to(target.clone(), cx);
                            workspace.defer_navigation(target);
                            workspace.resolve_navigation(cx);
                        }
                    }
                    failure => {
                        draft.error = Some(match failure {
                            Some(Err(error)) => error.envelope().message.into(),
                            _ => "The request was cancelled.".into(),
                        });
                        draft.state = match &draft.state {
                            State::Creating { text, preview } => {
                                State::Review { text: text.clone(), preview: preview.clone() }
                            }
                            _ => State::Editing,
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_create_yaml(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let draft = self.create_yaml.as_ref()?;
        let reviewing = matches!(draft.state, State::Review { .. });
        let progress = match draft.state {
            State::Checking => Some("Checking with the Kubernetes API…"),
            State::Creating { .. } => Some("Creating…"),
            _ => None,
        };
        let busy = progress.is_some();
        let body = match &draft.state {
            State::Review { preview, .. } | State::Creating { preview, .. } => {
                yaml_edit::render_diff_rows(preview.clone(), p)
            }
            _ => div().flex_1().min_h_0().child(draft.field.clone()).into_any_element(),
        };
        let actions =
            div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE_8))
                .children((!busy).then(|| {
                    widgets::keyboard_control(widgets::segment("cancel-create", "Cancel", false, p), Role::Button, p)
                        .on_click(cx.listener(|this, _, window, cx| this.close_create_yaml(window, cx)))
                }))
                .children(reviewing.then(|| {
                    widgets::keyboard_control(widgets::segment("edit-create", "Edit YAML", false, p), Role::Button, p)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(draft) = &mut this.create_yaml {
                                draft.state = State::Editing;
                                draft.error = None;
                                draft.field.focus_handle(cx).focus(window, cx);
                                cx.notify();
                            }
                        }))
                }))
                .children((!busy).then(|| {
                    let label = if reviewing { "Create" } else { "Preview" };
                    widgets::keyboard_control(widgets::segment("submit-create", label, true, p), Role::Button, p)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if reviewing { this.create_reviewed_yaml(cx) } else { this.check_create_yaml(cx) }
                        }))
                }))
                .children(progress.map(|label| div().text_color(p.text_muted).child(label)));
        Some(
            div()
                .id("create-resource")
                .role(Role::Dialog)
                .aria_label("Create resource from YAML")
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(theme::SPACE_8))
                .p(px(theme::SPACE_12))
                .child(div().text_color(p.text_primary).child("Create resource from YAML"))
                .child(
                    div()
                        .text_color(p.text_muted)
                        .child(format!("{} · default namespace {}", draft.context, draft.namespace)),
                )
                .children(draft.error.as_ref().map(|error| {
                    div().id("create-error").role(Role::Alert).text_color(p.status_error).child(error.clone())
                }))
                .child(body)
                .child(actions)
                .into_any_element(),
        )
    }
}
