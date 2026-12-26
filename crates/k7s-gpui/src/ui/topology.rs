//! Ownership and reference graph for the selected resource.

use std::collections::HashMap;

use gpui::{AnyElement, Context, PathBuilder, Role, SharedString, Task, canvas, div, point, prelude::*};
use k7s_core::kube::topology::{self, Topology};

use super::{DetailTab, Workspace, widgets};
use crate::backend::Backend;
use crate::dashboard::Target;
use crate::kinds::{Group, KINDS};
use crate::scale::px;
use crate::theme::{self, Palette};

const NODE_WIDTH: f32 = 108.;
const NODE_HEIGHT: f32 = 42.;
const COLUMN_GAP: f32 = 20.;
const ROW_GAP: f32 = 14.;
const PADDING: f32 = 12.;

pub(super) enum State {
    Loading { _task: Task<()> },
    Ready(Topology),
    Failed(SharedString),
}

pub(super) fn supports(kind: &str) -> bool {
    matches!(
        kind,
        "pods"
            | "deployments"
            | "replicasets"
            | "statefulsets"
            | "daemonsets"
            | "jobs"
            | "cronjobs"
            | "services"
            | "ingresses"
    ) || k7s_core::kube::gateway::is_gateway_kind(kind)
}

impl Workspace {
    pub(super) fn load_topology(&mut self, cx: &mut Context<Self>) {
        let (Some(cid), Some(uid)) = (self.active.clone(), self.selected.clone()) else { return };
        let kind = self.kind.clone();
        let Some(row) = self.cluster().and_then(|cluster| cluster.rows.get(&kind)?.get(&uid)).cloned() else {
            return;
        };
        let call = cx.global::<Backend>().query({
            let cid = cid.clone();
            let kind = kind.clone();
            move |manager| async move {
                let namespace = row.namespace.as_deref().unwrap_or_default();
                topology::get_topology(&manager, &cid, &kind, namespace, &row.name).await
            }
        });
        let task = cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                if workspace.active.as_ref() != Some(&cid)
                    || workspace.kind != kind
                    || workspace.selected.as_ref() != Some(&uid)
                    || workspace.detail_tab != DetailTab::Topology
                {
                    return;
                }
                workspace.topology = Some(match result {
                    Some(Ok(graph)) => State::Ready(graph),
                    Some(Err(error)) => State::Failed(error.envelope().message.into()),
                    None => State::Failed("The request was cancelled.".into()),
                });
                cx.notify();
            });
        });
        self.topology = Some(State::Loading { _task: task });
    }

    pub(super) fn render_topology(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let graph = match &self.topology {
            Some(State::Ready(graph)) => graph,
            Some(State::Failed(message)) => return message_panel(message.clone(), p),
            Some(State::Loading { .. }) | None => return message_panel("Loading topology…".into(), p),
        };
        if graph.nodes.is_empty() {
            return message_panel("No related resources found.".into(), p);
        }

        let positions = layout(graph);
        let width = positions.iter().map(|(x, _)| x + NODE_WIDTH).fold(0., f32::max) + PADDING;
        let height = positions.iter().map(|(_, y)| y + NODE_HEIGHT).fold(0., f32::max) + PADDING;
        let indices: HashMap<_, _> = graph.nodes.iter().enumerate().map(|(i, node)| (node.id.as_str(), i)).collect();
        let edges: Vec<_> = graph
            .edges
            .iter()
            .filter_map(|edge| {
                let source = positions[*indices.get(edge.from.as_str())?];
                let target = positions[*indices.get(edge.to.as_str())?];
                Some((source, target, edge.rel == "reference"))
            })
            .collect();

        let connections = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                for &((from_x, from_y), (to_x, to_y), reference) in &edges {
                    let mut path = PathBuilder::stroke(px(1.4));
                    if reference {
                        path = path.dash_array(&[px(4.), px(3.)]);
                    }
                    path.move_to(bounds.origin + point(px(from_x + NODE_WIDTH), px(from_y + NODE_HEIGHT * 0.5)));
                    path.line_to(bounds.origin + point(px(to_x), px(to_y + NODE_HEIGHT * 0.5)));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, if reference { p.text_muted } else { p.accent });
                    }
                }
            },
        )
        .absolute()
        .inset_0();

        let mut map = div().relative().w(px(width)).h(px(height)).flex_none().child(connections);
        for (index, node) in graph.nodes.iter().enumerate() {
            let (x, y) = positions[index];
            let target = Target {
                kind: node.nav.clone(),
                name: node.name.clone().into(),
                namespace: (!node.namespace.is_empty()).then(|| node.namespace.clone().into()),
            };
            let icon = KINDS.iter().find(|kind| kind.id == node.nav).map_or(Group::Custom, |kind| kind.group).icon();
            let key = SharedString::from(format!("topology-{}", node.id));
            let label = format!(
                "{} {}{}",
                node.kind,
                target.namespace.as_ref().map_or_else(String::new, |ns| format!("{ns}/")),
                node.name
            );
            let related: Vec<_> = graph
                .edges
                .iter()
                .filter(|edge| edge.from == node.id)
                .filter_map(|edge| {
                    let peer = &graph.nodes[*indices.get(edge.to.as_str())?];
                    let relation = if edge.rel == "reference" { "References" } else { "Owns" };
                    Some(format!("{relation} {} {}", peer.kind, peer.name))
                })
                .collect();
            let button = widgets::keyboard_control(
                div()
                    .id(key.clone())
                    .w_full()
                    .h(px(NODE_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE_6))
                    .px(px(theme::SPACE_8))
                    .cursor_pointer()
                    .rounded(px(theme::RADIUS_CONTROL))
                    .border_1()
                    .border_color(if index == 0 { p.accent } else { p.border_default })
                    .bg(if index == 0 { p.accent_tint } else { p.bg_app })
                    .hover(|node| node.border_color(p.focus)),
                Role::Button,
                p,
            )
            .aria_label(label.clone())
            .aria_description(related.join(". "))
            .child(widgets::icon(icon, theme::ICON_SMALL, p.text_muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .text_size(px(theme::TEXT_CAPTION))
                    .child(div().truncate().text_color(p.text_muted).child(node.kind.clone()))
                    .child(div().truncate().text_color(p.text_primary).child(node.name.clone())),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.jump_to(target.clone(), cx)));
            map = map.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(NODE_WIDTH))
                    .child(mkit::tooltip::Tooltip::new(label, button).id(key)),
            );
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(PADDING))
                    .pt(px(theme::SPACE_8))
                    .text_size(px(theme::TEXT_CAPTION))
                    .text_color(p.text_muted)
                    .child("Solid · owns     Dashed · references"),
            )
            .child(div().id("topology-scroll").flex_1().min_h_0().overflow_scroll().child(map))
            .into_any_element()
    }
}

fn message_panel(message: SharedString, p: Palette) -> AnyElement {
    div().flex_1().min_h_0().p(px(PADDING)).text_color(p.text_muted).child(message).into_any_element()
}

fn layout(graph: &Topology) -> Vec<(f32, f32)> {
    let node_indices: HashMap<_, _> = graph.nodes.iter().enumerate().map(|(i, node)| (node.id.as_str(), i)).collect();
    let mut parents = vec![Vec::new(); graph.nodes.len()];
    for edge in &graph.edges {
        if let (Some(&from), Some(&to)) = (node_indices.get(edge.from.as_str()), node_indices.get(edge.to.as_str())) {
            parents[to].push(from);
        }
    }
    // Resolve a layer after the node's deepest ancestor. Recording layer zero
    // before traversal prevents an unexpected cyclic reference from recursing.
    fn depth(node: usize, parents: &[Vec<usize>], depths: &mut [Option<usize>]) -> usize {
        if let Some(layer) = depths[node] {
            return layer;
        }
        depths[node] = Some(0);
        let layer = parents[node].iter().map(|parent| depth(*parent, parents, depths) + 1).max().unwrap_or(0);
        depths[node] = Some(layer);
        layer
    }
    let mut depths = vec![None; graph.nodes.len()];
    let mut rows = vec![0; graph.nodes.len() + 1];
    (0..graph.nodes.len())
        .map(|index| {
            let column = depth(index, &parents, &mut depths);
            let row = rows[column];
            rows[column] += 1;
            (PADDING + column as f32 * (NODE_WIDTH + COLUMN_GAP), PADDING + row as f32 * (NODE_HEIGHT + ROW_GAP))
        })
        .collect()
}
