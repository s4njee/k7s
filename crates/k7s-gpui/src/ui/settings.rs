//! Settings used by the native workspace and stored with Tauri preferences.

use std::path::PathBuf;

use gpui::{AnyElement, Context, Div, Entity, Role, SharedString, Stateful, Toggled, div, prelude::*};
use k7s_core::prefs::{MAX_LOG_LINES, MAX_POLL_SECONDS, MIN_LOG_LINES, MIN_POLL_SECONDS, Prefs};
use mkit::text_field::TextField;

use super::{Workspace, widgets};
use crate::scale::px;
use crate::theme::{self, Palette};

pub(super) fn path() -> Option<PathBuf> {
    let directory = std::env::var_os("K7S_CONFIG_DIR")
        .filter(|directory| !directory.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::config_dir().map(|directory| directory.join("io.k7s.app")))?;
    Some(directory.join("prefs.json"))
}

pub(super) struct Draft {
    original: Prefs,
    log_lines: Entity<TextField>,
    metrics_seconds: Entity<TextField>,
    status_seconds: Entity<TextField>,
    namespace: Entity<TextField>,
    shell: Entity<TextField>,
    timestamps: bool,
    notifications: bool,
    error: Option<SharedString>,
}

fn field(cx: &mut Context<Workspace>, label: &'static str, value: String) -> Entity<TextField> {
    cx.new(|cx| {
        let mut field = TextField::new(cx).with_label(label);
        field.set_value(value, cx);
        field
    })
}

fn number(value: &str, min: u64, max: u64, label: &str) -> Result<u64, SharedString> {
    value
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|value| (min..=max).contains(value))
        .ok_or_else(|| format!("{label} must be a whole number from {min} to {max}.").into())
}

fn switch(id: &'static str, label: &'static str, active: bool, p: Palette) -> Stateful<Div> {
    widgets::keyboard_control(widgets::segment(id, label, active, p), Role::Switch, p).aria_toggled(if active {
        Toggled::True
    } else {
        Toggled::False
    })
}

impl Workspace {
    pub(super) fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings.take().is_none() {
            let prefs =
                self.preferences_path.as_deref().and_then(Prefs::load).unwrap_or_else(|| self.preferences.clone());
            let poll = prefs.poll_intervals();
            self.settings = Some(Draft {
                log_lines: field(cx, "Log buffer (lines)", prefs.log_lines().to_string()),
                metrics_seconds: field(cx, "Metrics poll (seconds)", poll.metrics.as_secs().to_string()),
                status_seconds: field(cx, "Status poll (seconds)", poll.status.as_secs().to_string()),
                namespace: field(cx, "Default namespace", prefs.namespace_on_connect().unwrap_or_default().to_owned()),
                shell: field(cx, "Terminal shell command", prefs.shell_command.clone().unwrap_or_default()),
                timestamps: prefs.show_timestamps.unwrap_or(true),
                notifications: prefs.notifications.unwrap_or(false),
                original: prefs,
                error: None,
            });
        }
        cx.notify();
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.settings else { return };
        let values = (|| {
            Ok::<_, SharedString>((
                number(
                    draft.log_lines.read(cx).text(),
                    u64::from(MIN_LOG_LINES),
                    u64::from(MAX_LOG_LINES),
                    "Log buffer",
                )?,
                number(draft.metrics_seconds.read(cx).text(), MIN_POLL_SECONDS, MAX_POLL_SECONDS, "Metrics poll")?,
                number(draft.status_seconds.read(cx).text(), MIN_POLL_SECONDS, MAX_POLL_SECONDS, "Status poll")?,
            ))
        })();
        let result = values.and_then(|(log_lines, metrics, status)| {
            let namespace = draft.namespace.read(cx).text().trim().to_owned();
            let shell = draft.shell.read(cx).text().trim().to_owned();
            let timestamps = draft.timestamps;
            let notifications = draft.notifications;
            let original = &draft.original;
            let original_poll = original.poll_intervals();
            let Some(path) = &self.preferences_path else {
                return Err("No preferences directory is available.".into());
            };
            Prefs::update(path, |prefs| {
                if log_lines != u64::from(original.log_lines()) {
                    prefs.log_buffer_cap = Some(log_lines as u32);
                }
                if metrics != original_poll.metrics.as_secs() {
                    prefs.metrics_interval_secs = Some(metrics);
                }
                if status != original_poll.status.as_secs() {
                    prefs.status_interval_secs = Some(status);
                }
                if namespace != original.namespace_on_connect().unwrap_or_default() {
                    prefs.default_namespace = (!namespace.is_empty()).then_some(namespace);
                }
                if shell != original.shell_command.as_deref().unwrap_or_default() {
                    prefs.shell_command = (!shell.is_empty()).then_some(shell);
                }
                if timestamps != original.show_timestamps.unwrap_or(true) {
                    prefs.show_timestamps = Some(timestamps);
                }
                if notifications != original.notifications.unwrap_or(false) {
                    prefs.notifications = Some(notifications);
                }
            })
            .map_err(|error| error.to_string().into())
        });
        match result {
            Ok(prefs) => {
                self.preferences = prefs;
                if let Some(session) = &mut self.log_session {
                    session.set_capacity(self.preferences.log_lines() as usize);
                }
                self.follow_logs();
                self.settings = None;
            }
            Err(error) => {
                if let Some(draft) = &mut self.settings {
                    draft.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn render_settings(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let draft = self.settings.as_ref()?;
        let field_label = |label| div().text_color(p.text_muted).child(label);
        Some(
            div()
                .id("settings-pane")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(theme::SPACE_16))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_w(px(680.))
                        .gap(px(theme::SPACE_12))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .id("settings-title")
                                        .role(Role::Heading)
                                        .aria_label("Settings")
                                        .text_size(px(theme::TEXT_BODY))
                                        .child("Settings"),
                                )
                                .child(
                                    widgets::icon_button("settings-close", "close", "Close settings", false, p)
                                        .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(cx))),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(theme::SPACE_8))
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .gap(px(theme::SPACE_4))
                                        .child(field_label("Log buffer (lines)"))
                                        .child(draft.log_lines.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .gap(px(theme::SPACE_4))
                                        .child(field_label("Metrics poll (seconds)"))
                                        .child(draft.metrics_seconds.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .gap(px(theme::SPACE_4))
                                        .child(field_label("Status poll (seconds)"))
                                        .child(draft.status_seconds.clone()),
                                ),
                        )
                        .child(div().text_color(p.text_muted).child("Poll intervals apply to new cluster connections."))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(theme::SPACE_4))
                                .child(field_label("Default namespace"))
                                .child(draft.namespace.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(theme::SPACE_4))
                                .child(field_label("Terminal shell command"))
                                .child(draft.shell.clone()),
                        )
                        .child(switch("settings-timestamps", "Show log timestamps", draft.timestamps, p).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(draft) = &mut this.settings {
                                    draft.timestamps = !draft.timestamps;
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(
                            switch("settings-notifications", "Problem notifications", draft.notifications, p).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if let Some(draft) = &mut this.settings {
                                        draft.notifications = !draft.notifications;
                                        cx.notify();
                                    }
                                }),
                            ),
                        )
                        .children(draft.error.as_ref().map(|error| {
                            div()
                                .id("settings-error")
                                .role(Role::Alert)
                                .aria_label(error.clone())
                                .text_color(p.status_error)
                                .child(error.clone())
                        }))
                        .child(
                            div()
                                .flex()
                                .gap(px(theme::SPACE_8))
                                .child(
                                    widgets::keyboard_control(
                                        widgets::segment("settings-save", "Save settings", true, p),
                                        Role::Button,
                                        p,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| this.save_settings(cx))),
                                )
                                .child(
                                    widgets::keyboard_control(
                                        widgets::segment("settings-cancel", "Cancel", false, p),
                                        Role::Button,
                                        p,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(cx))),
                                ),
                        )
                        .child(self.render_updates(p, cx)),
                )
                .into_any_element(),
        )
    }
}
