//! Confirmations and forms for actions on a selected Kubernetes object.

use gpui::{AnyElement, Context, Entity, Role, SharedString, div, prelude::*};
use k7s_core::kube::{batch, drain, events, mutations, objects, portforward, restart};
use mkit::text_field::TextField;
use serde::Deserialize;
use serde_json::Value;

use super::{Workspace, widgets};
use crate::backend::Backend;
use crate::model::Row;
use crate::scale::px;
use crate::theme::{self, Palette};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Scale,
    Restart,
    UndoRollout,
    Delete,
    Cordon,
    Uncordon,
    Drain,
    Forward,
    Suspend,
    Resume,
    RunNow,
    RetryJob,
}

impl Action {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Scale => "Scale",
            Self::Restart => "Restart",
            Self::UndoRollout => "Roll back",
            Self::Delete => "Delete",
            Self::Cordon => "Cordon",
            Self::Uncordon => "Uncordon",
            Self::Drain => "Drain",
            Self::Forward => "Port-forward",
            Self::Suspend => "Suspend",
            Self::Resume => "Resume",
            Self::RunNow => "Run now",
            Self::RetryJob => "Retry Job",
        }
    }

    pub(super) fn available(kind: &str) -> &'static [Self] {
        match kind {
            "deployments" => &[Self::Scale, Self::Restart, Self::UndoRollout, Self::Delete],
            "statefulsets" => &[Self::Scale, Self::Restart, Self::Delete],
            "daemonsets" => &[Self::Restart, Self::Delete],
            "pods" => &[Self::Restart, Self::Forward, Self::Delete],
            "services" => &[Self::Forward, Self::Delete],
            "nodes" => &[Self::Cordon, Self::Uncordon, Self::Drain],
            "cronjobs" => &[Self::Suspend, Self::Resume, Self::RunNow, Self::Delete],
            "jobs" => &[Self::RetryJob, Self::Delete],
            "releases" | "helm" | "overview" | "problems" | "events" => &[],
            _ => &[Self::Delete],
        }
    }

    pub(super) fn shown(self, row: &Row) -> bool {
        match self {
            Self::Suspend => !row.cron_suspended,
            Self::Resume => row.cron_suspended,
            Self::RetryJob => row.job_failed,
            _ => true,
        }
    }
}

#[derive(Clone)]
struct Target {
    cid: String,
    kind: String,
    namespace: String,
    name: String,
    uid: String,
}

impl Target {
    fn core(&self) -> mutations::Target<'_> {
        mutations::Target {
            cid: &self.cid,
            kind: &self.kind,
            namespace: &self.namespace,
            name: &self.name,
            uid: Some(&self.uid),
        }
    }
}

enum Input {
    None,
    Scale(Entity<TextField>),
    Forward { remote: Entity<TextField>, local: Entity<TextField> },
    Rollout { revisions: Vec<i64>, selected: i64 },
}

enum Command {
    Change(mutations::Action),
    Forward(u16, Option<u16>),
    UndoRollout(i64),
    RunNow,
    RetryJob,
}

enum Preparation {
    Ready,
    Drain(drain::DrainPreview),
    Rollout(Vec<i64>),
}

pub(super) struct Form {
    id: u64,
    target: Target,
    action: Action,
    input: Input,
    checking: bool,
    allowed: bool,
    busy: bool,
    preview: Option<drain::DrainPreview>,
    message: Option<SharedString>,
}

impl Form {
    fn command(&self, cx: &Context<Workspace>) -> Result<Command, &'static str> {
        match (&self.input, self.action) {
            (Input::Scale(field), _) => {
                let count: i32 =
                    field.read(cx).text().trim().parse().map_err(|_| "Enter a whole number of replicas.")?;
                if count < 0 {
                    return Err("Enter zero or more replicas.");
                }
                Ok(Command::Change(mutations::Action::Scale(count)))
            }
            (Input::Forward { remote, local }, _) => {
                let remote = port(remote.read(cx).text()).ok_or("Enter a remote port from 1 to 65535.")?;
                let local = local.read(cx).text().trim();
                let local = if local.is_empty() {
                    None
                } else {
                    Some(port(local).ok_or("Enter a local port from 1 to 65535.")?)
                };
                Ok(Command::Forward(remote, local))
            }
            (Input::Rollout { selected, .. }, _) => Ok(Command::UndoRollout(*selected)),
            (_, Action::Restart) => Ok(Command::Change(mutations::Action::Restart)),
            (_, Action::Delete) => Ok(Command::Change(mutations::Action::Delete)),
            (_, Action::Cordon) => Ok(Command::Change(mutations::Action::Cordon(true))),
            (_, Action::Uncordon) => Ok(Command::Change(mutations::Action::Cordon(false))),
            (_, Action::Drain) => Ok(Command::Change(mutations::Action::Drain)),
            (_, Action::Suspend) => Ok(Command::Change(mutations::Action::SuspendCronJob(true))),
            (_, Action::Resume) => Ok(Command::Change(mutations::Action::SuspendCronJob(false))),
            (_, Action::RunNow) => Ok(Command::RunNow),
            (_, Action::RetryJob) => Ok(Command::RetryJob),
            _ => Err("Reopen the action to try again."),
        }
    }
}

fn port(text: &str) -> Option<u16> {
    text.trim().parse().ok().filter(|port| *port > 0)
}

fn field(cx: &mut Context<Workspace>, label: &'static str, initial: String) -> Entity<TextField> {
    cx.new(|cx| {
        let mut field = TextField::new(cx).with_label(label);
        field.set_value(initial, cx);
        field
    })
}

impl Workspace {
    pub(super) fn action_available(&self) -> bool {
        self.demo_yaml.is_none() && self.active.is_some() && !Action::available(&self.kind).is_empty()
    }

    pub(super) fn toggle_actions(&mut self, cx: &mut Context<Self>) {
        self.actions_open = !self.actions_open;
        self.action_form = None;
        self.action_note = None;
        cx.notify();
    }

    pub(super) fn reset_actions(&mut self) {
        self.actions_open = false;
        self.action_form = None;
        self.action_note = None;
    }

    pub(super) fn choose_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let (Some(cid), Some(uid)) = (self.active.clone(), self.selected.as_ref()) else { return };
        let Some(row) = self.cluster().and_then(|cluster| cluster.rows.get(&self.kind)).and_then(|rows| rows.get(uid))
        else {
            return;
        };
        if !Action::available(&self.kind).contains(&action) || !action.shown(row) {
            return;
        }
        let target = Target {
            cid,
            kind: self.kind.clone(),
            namespace: row.namespace.as_deref().unwrap_or_default().to_owned(),
            name: row.name.to_string(),
            uid: row.uid.clone(),
        };
        let input = match action {
            Action::Scale => {
                // The Ready cell's denominator is the desired replica count.
                let initial =
                    row.cells.get(2).and_then(|cell| cell.text.split_once('/')).map_or("", |(_, count)| count);
                Input::Scale(field(cx, "Replicas", initial.to_owned()))
            }
            Action::Forward => Input::Forward {
                remote: field(cx, "Remote port", String::new()),
                local: field(cx, "Local port (optional)", String::new()),
            },
            _ => Input::None,
        };
        self.action_seq += 1;
        self.actions_open = true;
        let id = self.action_seq;
        self.action_form = Some(Form {
            id,
            target: target.clone(),
            action,
            input,
            checking: true,
            allowed: false,
            busy: false,
            preview: None,
            message: None,
        });
        let call = cx.global::<Backend>().call(move |manager| async move {
            let client =
                objects::require_client(&manager, &target.cid).await.map_err(|error| error.envelope().message)?;
            let (api, namespaced) = objects::resource_for(&target.kind, &target.cid, &manager)
                .await
                .map_err(|error| error.envelope().message)?;
            let namespace = namespaced.then(|| target.namespace.clone());
            let (group, resource, verb) = match action {
                Action::Forward => (String::new(), "pods/portforward".to_owned(), "create"),
                Action::Delete => (api.group, api.plural, "delete"),
                Action::RunNow | Action::RetryJob => ("batch".into(), "jobs".into(), "create"),
                Action::Restart if target.kind == "pods" => (api.group, api.plural, "delete"),
                _ => (api.group, api.plural, "patch"),
            };
            let allowed = mutations::can_i(client.clone(), group, resource, verb, namespace).await;
            if !allowed {
                return Err("Your Kubernetes identity cannot perform this action.".to_owned());
            }
            match action {
                Action::Drain => {
                    let eviction_allowed =
                        mutations::can_i(client.clone(), String::new(), "pods/eviction".into(), "create", None).await;
                    if !eviction_allowed {
                        return Err("Your Kubernetes identity cannot evict Pods across namespaces.".to_owned());
                    }
                    drain::preview(client, &target.name).await.map(Preparation::Drain)
                        .map_err(|error| error.envelope().message)
                }
                Action::UndoRollout => {
                    let can_read_history = mutations::can_i(
                        client.clone(), "apps".into(), "replicasets".into(), "list", Some(target.namespace.clone()),
                    ).await;
                    if !can_read_history {
                        return Err("Your Kubernetes identity cannot read rollout history.".to_owned());
                    }
                    let revisions = restart::previous_revisions(client, &target.namespace, &target.name, &target.uid)
                        .await.map_err(|error| error.envelope().message)?;
                    if revisions.is_empty() {
                        return Err("No previous rollout revisions are available.".to_owned());
                    }
                    Ok(Preparation::Rollout(revisions))
                }
                _ => Ok(Preparation::Ready),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                let Some(form) = workspace.action_form.as_mut().filter(|form| form.id == id) else { return };
                form.checking = false;
                match result {
                    Some(Ok(preparation)) => {
                        form.allowed = true;
                        match preparation {
                            Preparation::Ready => {}
                            Preparation::Drain(preview) => form.preview = Some(preview),
                            Preparation::Rollout(revisions) => {
                                form.input = Input::Rollout { selected: revisions[0], revisions };
                            }
                        }
                    }
                    Some(Err(message)) => form.message = Some(message.into()),
                    None => form.message = Some("The permission check was cancelled.".into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn submit_action(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.action_form.as_mut().filter(|form| form.allowed && !form.busy) else { return };
        if self.active.as_ref() != Some(&form.target.cid) || self.selected.as_ref() != Some(&form.target.uid) {
            return;
        }
        let command = match form.command(cx) {
            Ok(command) => command,
            Err(error) => {
                form.message = Some(error.into());
                cx.notify();
                return;
            }
        };
        let id = form.id;
        let action = form.action;
        let target = form.target.clone();
        form.busy = true;
        form.message = None;

        let call = cx.global::<Backend>().call(move |manager| async move {
            match command {
                Command::Change(change) => {
                    mutations::apply(manager, target.core(), change).await.map_err(|error| error.envelope().message)?;
                    let message = match action {
                        Action::Drain => "Drain started.",
                        Action::Delete => "Delete requested.",
                        _ => "Change applied.",
                    };
                    Ok::<_, String>(message.to_owned())
                }
                Command::Forward(remote, local) => {
                    let service = target.kind == "services";
                    let forward =
                        portforward::start(manager, target.cid, target.namespace, target.name, service, remote, local)
                            .await
                            .map_err(|error| error.envelope().message)?;
                    Ok(format!("Forward started on 127.0.0.1:{}", forward.local_port))
                }
                Command::UndoRollout(revision) => {
                    let client = objects::require_client(&manager, &target.cid).await.map_err(|error| error.envelope().message)?;
                    restart::undo_rollout(client, &target.namespace, &target.name, revision, Some(&target.uid))
                        .await.map(|revision| format!("Restored the template from revision {revision}."))
                        .map_err(|error| error.envelope().message)
                }
                Command::RunNow | Command::RetryJob => {
                    let client = objects::require_client(&manager, &target.cid).await.map_err(|error| error.envelope().message)?;
                    let result = match command {
                        Command::RunNow => batch::run_cronjob(client, &target.namespace, &target.name, Some(&target.uid)).await,
                        _ => batch::retry_job(client, &target.namespace, &target.name, Some(&target.uid)).await,
                    };
                    result.map(|name| format!("Created Job {name}.")).map_err(|error| error.envelope().message)
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                let Some(form) = workspace.action_form.as_mut().filter(|form| form.id == id) else { return };
                match result {
                    Some(Ok(message)) => {
                        workspace.action_form = None;
                        workspace.actions_open = false;
                        workspace.action_note = (action != Action::Drain).then(|| message.into());
                    }
                    Some(Err(error)) => {
                        form.busy = false;
                        form.message = Some(error.into());
                    }
                    None => {
                        form.busy = false;
                        form.message = Some("The action was cancelled.".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(feature = "snapshot")]
    pub(super) fn action_ready(&self) -> bool {
        self.action_form.as_ref().is_some_and(|form| form.allowed && !form.busy)
    }

    #[cfg(feature = "snapshot")]
    pub(super) fn rollout_revision(&self) -> Option<i64> {
        let Input::Rollout { selected, .. } = &self.action_form.as_ref()?.input else { return None };
        Some(*selected)
    }

    pub(super) fn handle_action_event(&mut self, name: &str, payload: &Value) {
        let Some((event, cid)) = name.split_once(':') else { return };
        match event {
            events::FORWARDS_UPDATE => {
                if let Ok(forwards) = serde_json::from_value(payload.clone()) {
                    self.forwards.insert(cid.to_owned(), forwards);
                }
            }
            events::DRAIN_PROGRESS => {
                if let Ok(progress) = drain::DrainProgress::deserialize(payload) {
                    self.drains.entry(cid.to_owned()).or_default().insert(progress.node.clone(), progress);
                }
            }
            _ => {}
        }
    }

    pub(super) fn render_actions(&self, row: &Row, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let progress = self
            .active
            .as_ref()
            .filter(|_| self.kind == "nodes")
            .and_then(|cid| self.drains.get(cid))
            .and_then(|drains| drains.get(row.name.as_ref()));
        if !self.actions_open && self.action_note.is_none() && progress.is_none() {
            return None;
        }
        let mut surface = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(theme::SPACE_8))
            .p(px(theme::SPACE_8))
            .border_b_1()
            .border_color(p.border_default);
        if let Some(note) = self.action_note.clone() {
            surface = surface.child(div().text_color(p.text_muted).child(note));
        }
        if let Some(progress) = progress {
            let label = if progress.done { "Drain finished" } else { "Draining" };
            surface = surface.child(format!("{label}. {} of {} evicted.", progress.evicted, progress.total)).children(
                progress.failures.iter().map(|failure| {
                    div().text_color(p.status_warn).child(format!("{}: {}", failure.pod, failure.message))
                }),
            );
        }
        if self.actions_open {
            if let Some(form) = &self.action_form {
                let target = if form.target.namespace.is_empty() {
                    format!("{} in {}", form.target.name, form.target.cid)
                } else {
                    format!("{}/{} in {}", form.target.namespace, form.target.name, form.target.cid)
                };
                let input = match &form.input {
                    Input::None => None,
                    Input::Scale(field) => Some(div().w_full().child(field.clone())),
                    Input::Forward { remote, local } => Some(
                        div()
                            .flex()
                            .gap(px(theme::SPACE_6))
                            .child(div().flex_1().min_w_0().child(remote.clone()))
                            .child(div().flex_1().min_w_0().child(local.clone())),
                    ),
                    Input::Rollout { revisions, selected } => Some(
                        div().flex().flex_col().gap(px(theme::SPACE_4)).child("Restore the Pod template from revision")
                            .child(div().flex().flex_wrap().gap(px(theme::SPACE_4)).children(revisions.iter().map(|revision| {
                                let revision = *revision;
                                widgets::keyboard_control(
                                    widgets::segment(("rollout-revision", revision as usize), revision.to_string(), revision == *selected, p),
                                    Role::Button,
                                    p,
                                )
                                .aria_label(format!("Restore revision {revision}"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let Some(form) = this.action_form.as_mut().filter(|form| !form.busy) else { return };
                                    if let Input::Rollout { selected, .. } = &mut form.input {
                                        *selected = revision;
                                        cx.notify();
                                    }
                                }))
                            }))),
                    ),
                };
                surface = surface
                    .child(format!("{} {target}", form.action.label()))
                    .children(input)
                    .children(form.preview.as_ref().map(|preview| {
                        div()
                            .text_color(p.text_muted)
                            .child(format!(
                                "Pods eligible for eviction: {}. The node will be cordoned.",
                                preview.pod_count
                            ))
                            .children(preview.pdbs.iter().map(|pdb| {
                                div().text_color(p.status_warn).child(format!(
                                    "{}/{} allows {} disruption(s)",
                                    pdb.namespace, pdb.name, pdb.disruptions_allowed,
                                ))
                            }))
                    }))
                    .children(form.checking.then(|| div().text_color(p.text_muted).child("Checking permissions…")))
                    .children(
                        form.message.as_ref().map(|message| div().text_color(p.status_error).child(message.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(theme::SPACE_6))
                            .children((!form.busy).then(|| {
                                widgets::keyboard_control(
                                    widgets::segment("cancel-action", "Cancel", false, p),
                                    Role::Button,
                                    p,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_form = None;
                                    cx.notify();
                                }))
                            }))
                            .children((form.allowed && !form.busy).then(|| {
                                widgets::keyboard_control(
                                    widgets::segment("apply-action", form.action.label(), true, p),
                                    Role::Button,
                                    p,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.submit_action(cx)))
                            }))
                            .children(form.busy.then(|| div().text_color(p.text_muted).child("Applying…"))),
                    );
            } else {
                surface = surface.child(div().flex().flex_wrap().gap(px(theme::SPACE_4)).children(
                    Action::available(&self.kind).iter().copied().filter(|action| action.shown(row)).enumerate().map(|(index, action)| {
                        widgets::keyboard_control(
                            widgets::segment(("resource-action", index), action.label(), false, p),
                            Role::Button,
                            p,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.choose_action(action, cx)))
                    }),
                ).children(self.bookmark_available().then(|| self.render_bookmark_button(row, false, p, cx))));
            }
        }
        Some(surface.into_any_element())
    }

    pub(super) fn render_forwards(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let forwards =
            self.active.as_ref().and_then(|cid| self.forwards.get(cid)).filter(|forwards| !forwards.is_empty())?;
        Some(
            div()
                .flex_none()
                .flex()
                .flex_wrap()
                .gap(px(theme::SPACE_8))
                .p(px(theme::SPACE_8))
                .border_t_1()
                .border_color(p.border_default)
                .children(forwards.iter().map(|forward| {
                    let id = forward.id.clone();
                    let resource = forward.service.as_deref().unwrap_or(&forward.pod);
                    let remote = forward.service_port.unwrap_or(forward.remote_port);
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE_6))
                        .child(format!(
                            "127.0.0.1:{} → {}/{}:{}",
                            forward.local_port, forward.namespace, resource, remote
                        ))
                        .children(
                            forward.error.as_ref().map(|error| div().text_color(p.status_warn).child(error.clone())),
                        )
                        .child(
                            widgets::keyboard_control(
                                widgets::segment(SharedString::from(format!("stop-{id}")), "Stop", false, p),
                                Role::Button,
                                p,
                            )
                            .on_click(cx.listener(move |_, _, _, cx| {
                                let id = id.clone();
                                let call = cx
                                    .global::<Backend>()
                                    .call(move |manager| async move { manager.remove_forward(&id).await });
                                cx.background_executor().spawn(call).detach();
                            })),
                        )
                }))
                .into_any_element(),
        )
    }
}
