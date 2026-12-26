//! Optional image vulnerability summaries in the Pod inspector.

use gpui::{AnyElement, Context, Role, SharedString, Task, div, prelude::*};
use k7s_core::kube::trivy::{self, ContainerReport};

use super::{Workspace, widgets};
use crate::backend::Backend;
use crate::dashboard::Target;
use crate::scale::px;
use crate::theme::{self, Palette};

pub(super) enum Reports {
    Loading { _task: Task<()> },
    Ready(Vec<ContainerReport>),
}

impl Workspace {
    pub(super) fn load_image_reports(&mut self, cx: &mut Context<Self>) {
        self.image_reports = None;
        if self.kind != "pods"
            || self.demo_yaml.is_some()
            || !self.cluster().is_some_and(|cluster| cluster.custom.iter().any(|kind| kind.id == trivy::KIND))
        {
            return;
        }
        let (Some(cid), Some(uid)) = (self.active.clone(), self.selected.clone()) else { return };
        let Some(row) = self.cluster().and_then(|cluster| cluster.rows.get("pods")?.get(&uid)).cloned() else {
            return;
        };
        let Some(namespace) = row.namespace.as_ref().map(ToString::to_string) else { return };
        let name = row.name.to_string();
        let call = cx.global::<Backend>().query({
            let cid = cid.clone();
            move |manager| async move { trivy::pod_reports(&manager, &cid, &namespace, &name).await.unwrap_or_default() }
        });
        let task = cx.spawn(async move |this, cx| {
            let reports = call.await.unwrap_or_default();
            let _ = this.update(cx, |workspace, cx| {
                if workspace.active.as_ref() == Some(&cid)
                    && workspace.kind == "pods"
                    && workspace.selected.as_ref() == Some(&uid)
                {
                    workspace.image_reports = Some(Reports::Ready(reports));
                    cx.notify();
                }
            });
        });
        self.image_reports = Some(Reports::Loading { _task: task });
    }

    pub(super) fn render_image_reports(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Reports::Ready(reports)) = &self.image_reports else { return None };
        if reports.is_empty() {
            return None;
        }
        Some(
            widgets::panel(theme::RADIUS_CARD, p)
                .flex_none()
                .p(px(theme::SPACE_8))
                .child(widgets::section_label("Container image reports", p))
                .children(reports.iter().map(|report| {
                    let target = Target {
                        kind: trivy::KIND.into(),
                        name: report.name.clone().into(),
                        namespace: Some(report.namespace.clone().into()),
                    };
                    let counts = report.counts.label();
                    let label = format!("{counts} for {}. Open report {}", report.container, report.name);
                    let key = SharedString::from(format!("image-report-{}", report.name));
                    let color = if report.counts.critical_count > 0 { p.status_error } else { p.accent_text };
                    let link = widgets::keyboard_control(
                        widgets::row(key.clone(), false, p).w_auto().text_color(color),
                        Role::Button,
                        p,
                    )
                    .aria_label(label.clone())
                    .child(counts)
                    .on_click(cx.listener(move |this, _, _, cx| this.jump_to(target.clone(), cx)));
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(theme::SPACE_6))
                        .px(px(theme::SPACE_6))
                        .py(px(theme::SPACE_4))
                        .border_t_1()
                        .border_color(p.border_row)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().text_color(p.text_primary).child(report.container.clone()))
                                .child(div().truncate().text_color(p.text_muted).child(report.image.clone())),
                        )
                        .child(mkit::tooltip::Tooltip::new(label, link).id(key))
                }))
                .into_any_element(),
        )
    }
}
