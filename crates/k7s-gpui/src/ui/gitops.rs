//! GitOps table badges derived from the active cluster's controller rows.

use std::collections::HashMap;

use gpui::{AnyElement, Context, Role, SharedString, div, prelude::*};
use k7s_core::kube::gitops::{ARGO_APPLICATIONS, CONTROLLERS, FLUX_KUSTOMIZATIONS, SyncStatus};

use super::{Workspace, widgets};
use crate::dashboard::Target;
use crate::model::{Cell, Cluster, Row, Tone};
use crate::scale::px;
use crate::theme::{self, Palette};

pub(super) struct Link {
    title: SharedString,
    pub(super) status: SyncStatus,
    pub(super) target: Target,
}

type Key = (SharedString, SharedString);
pub(super) type Links = HashMap<Key, Link>;

pub(super) fn key(row: &Row) -> Key {
    (row.namespace.clone().unwrap_or_default(), row.name.clone())
}

pub(super) fn revisions(cluster: &Cluster) -> [u64; 3] {
    CONTROLLERS.map(|kind| cluster.revision(kind))
}

pub(super) fn index(cluster: &Cluster, kind: &str) -> Links {
    let visible_kind = cluster.custom.iter().find(|custom| custom.id == kind);
    let mut links: Links = HashMap::new();
    for controller_kind in CONTROLLERS {
        if !cluster.custom.iter().any(|custom| custom.id == controller_kind) {
            continue;
        }
        let controller_label = match controller_kind {
            ARGO_APPLICATIONS => "Argo CD Application",
            FLUX_KUSTOMIZATIONS => "Flux Kustomization",
            _ => "Flux HelmRelease",
        };
        for controller in cluster.rows_of(controller_kind) {
            let location = controller
                .namespace
                .as_ref()
                .map_or_else(|| controller.name.to_string(), |ns| format!("{ns}/{}", controller.name));
            let title = SharedString::from(format!("{controller_label} {location}"));
            let target = Target {
                kind: controller_kind.into(),
                name: controller.name.clone(),
                namespace: controller.namespace.clone(),
            };
            for resource in &controller.managed_resources {
                let matched = visible_kind.map_or_else(
                    || resource.nav.as_deref() == Some(kind),
                    |ck| resource.group == ck.group && resource.kind == ck.kind,
                );
                if !matched {
                    continue;
                }
                let key = (resource.namespace.clone().into(), resource.name.clone().into());
                if links.get(&key).is_some_and(|previous| {
                    previous.status > resource.status || (previous.status == resource.status && previous.title <= title)
                }) {
                    continue;
                }
                links.insert(key, Link { title: title.clone(), status: resource.status, target: target.clone() });
            }
        }
    }
    links
}

pub(super) fn sync_cell(link: Option<&Link>) -> Cell {
    let (text, tone) = match link.map(|link| link.status) {
        Some(SyncStatus::OutOfSync) => ("OutOfSync", Tone::Warn),
        Some(SyncStatus::Synced) => ("Synced", Tone::Ok),
        Some(SyncStatus::Unknown) => ("Unknown", Tone::Muted),
        None => ("—", Tone::Muted),
    };
    Cell { text: text.into(), tone, dot: false, age: false, sort: None }
}

impl Workspace {
    pub(super) fn render_gitops_link(&self, row: &Row, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let link = self.view.gitops.get(&key(row))?;
        let target = link.target.clone();
        let title = format!("Managed by {}", link.title);
        let button = widgets::keyboard_control(
            widgets::row("gitops-manager", false, p).truncate().text_color(p.accent_text),
            Role::Button,
            p,
        )
        .aria_label(title.clone())
        .child(title.clone())
        .on_click(cx.listener(move |this, _, _, cx| this.jump_to(target.clone(), cx)));
        Some(
            div()
                .px(px(theme::SPACE_8))
                .py(px(theme::SPACE_4))
                .child(mkit::tooltip::Tooltip::new(title, button).id("gitops-manager-name"))
                .into_any_element(),
        )
    }
}
