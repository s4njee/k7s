//! Settings and status feedback for signed application updates.

use cargo_packager_updater::Update;
use gpui::{AnyElement, Context, Role, SharedString, div, prelude::*};

use super::{Workspace, widgets};
use crate::backend::Backend;
use crate::scale::px;
use crate::theme::{self, Palette};
use crate::update_package::{Package, VERSION};

enum State {
    Idle,
    Checking,
    Current,
    CheckFailed,
    Available(Box<Update>),
    Installing,
    InstallFailed(Box<Update>),
    Installed,
}

pub(super) struct Updates {
    package: Package,
    state: State,
    restart_failed: bool,
}

impl Updates {
    pub(super) fn installed() -> Option<Self> {
        Some(Self { package: Package::installed()?, state: State::Idle, restart_failed: false })
    }

    pub(super) fn update_available(&self) -> bool {
        matches!(self.state, State::Available(_) | State::InstallFailed(_) | State::Installed)
    }
}

impl Workspace {
    pub(super) fn check_updates(&mut self, requested: bool, cx: &mut Context<Self>) {
        let Some(updates) = &mut self.updates else { return };
        if !matches!(updates.state, State::Idle | State::Current | State::CheckFailed) {
            return;
        }
        updates.state = State::Checking;
        let package = updates.package.clone();
        let call = cx
            .global::<Backend>()
            .call(move |_| async move { tokio::task::spawn_blocking(move || package.check()).await });
        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                let Some(updates) = &mut workspace.updates else { return };
                updates.state = match result {
                    Some(Ok(Ok(Some(update)))) => State::Available(Box::new(update)),
                    Some(Ok(Ok(None))) => State::Current,
                    _ if requested => State::CheckFailed,
                    _ => State::Idle,
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(updates) = &mut self.updates else { return };
        if !matches!(updates.state, State::Available(_) | State::InstallFailed(_)) {
            return;
        }
        let (State::Available(update) | State::InstallFailed(update)) =
            std::mem::replace(&mut updates.state, State::Installing)
        else {
            return;
        };
        let installer = update.clone();
        let package = updates.package.clone();
        let call = cx
            .global::<Backend>()
            .call(move |_| async move { tokio::task::spawn_blocking(move || package.install(&installer)).await });
        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                let Some(updates) = &mut workspace.updates else { return };
                updates.state =
                    if matches!(result, Some(Ok(Ok(())))) { State::Installed } else { State::InstallFailed(update) };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn restart_updated_app(&mut self, cx: &mut Context<Self>) {
        let Some(updates) = &mut self.updates else { return };
        #[cfg(not(windows))]
        if updates.package.restart().is_ok() {
            cx.quit();
            return;
        }
        updates.restart_failed = true;
        cx.notify();
    }

    pub(super) fn render_updates(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut row = div()
            .pt(px(theme::SPACE_8))
            .border_t_1()
            .border_color(p.border_default)
            .flex()
            .items_center()
            .gap(px(theme::SPACE_8))
            .child(div().text_color(p.text_muted).child(format!("Version {VERSION}")));
        let Some(updates) = &self.updates else { return row.into_any_element() };
        match &updates.state {
            State::Checking | State::Installing => {
                let status =
                    if matches!(updates.state, State::Checking) { "Checking…" } else { "Installing update…" };
                row = row.child(
                    div()
                        .id("update-progress")
                        .role(Role::Status)
                        .aria_label(status)
                        .text_color(p.text_muted)
                        .child(status),
                );
            }
            State::Idle | State::Current | State::CheckFailed => {
                row = row.child(
                    widgets::keyboard_control(
                        widgets::segment("check-updates", "Check for updates", false, p),
                        Role::Button,
                        p,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.check_updates(true, cx))),
                );
                let status = match updates.state {
                    State::Current => Some("k7s is up to date."),
                    State::CheckFailed => Some("Couldn’t check for updates."),
                    _ => None,
                };
                row = row.children(status.map(|status| {
                    div()
                        .id("update-check-status")
                        .role(Role::Status)
                        .aria_label(status)
                        .text_color(p.text_muted)
                        .child(status)
                }));
            }
            State::Available(update) | State::InstallFailed(update) => {
                let failed = matches!(updates.state, State::InstallFailed(_));
                let label = if failed {
                    "Retry update".into()
                } else {
                    SharedString::from(format!("Install version {}", update.version))
                };
                row = row.child(
                    widgets::keyboard_control(widgets::segment("install-update", label, true, p), Role::Button, p)
                        .on_click(cx.listener(|this, _, _, cx| this.install_update(cx))),
                );
                row = row.children(failed.then(|| {
                    div()
                        .id("update-install-error")
                        .role(Role::Alert)
                        .aria_label("Couldn’t install the update.")
                        .text_color(p.status_error)
                        .child("Couldn’t install the update.")
                }));
            }
            State::Installed => {
                row = row.child(
                    widgets::keyboard_control(
                        widgets::segment("restart-after-update", "Restart k7s", true, p),
                        Role::Button,
                        p,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.restart_updated_app(cx))),
                );
                row = row.children(updates.restart_failed.then(|| {
                    let status = "Couldn’t restart k7s. Reopen it to finish updating.";
                    div()
                        .id("update-restart-error")
                        .role(Role::Alert)
                        .aria_label(status)
                        .text_color(p.status_error)
                        .child(status)
                }));
            }
        }
        row.into_any_element()
    }
}
