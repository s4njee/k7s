//! Capture documentation views against the synthetic kind fixture on macOS.

use std::{path::Path, time::Duration};

use super::{setting, wait_for};
use crate::dashboard::Target;
use crate::model::Health;
use crate::ui::{DetailTab, Workspace, Yaml, actions::Action, events, pod_history, properties, topology, yaml_edit};
use gpui::{AsyncApp, WindowHandle};

type Handle = WindowHandle<Workspace>;

async fn image(handle: Handle, cx: &mut AsyncApp, directory: &Path, name: &str) -> Result<(), String> {
    cx.background_executor().timer(Duration::from_millis(200)).await;
    let frame = handle
        .update(cx, |_, window, _| window.render_to_image())
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    frame.save(directory.join(format!("{name}.png"))).map_err(|error| error.to_string())?;
    println!("Captured {name}.png");
    Ok(())
}

async fn show_kind(handle: Handle, cx: &mut AsyncApp, kind: &str) -> Result<(), String> {
    wait_for(handle, cx, kind, |workspace, window, cx| {
        let cluster = workspace.cluster()?;
        if !matches!(kind, "overview" | "problems") && cluster.rows_of(kind).next().is_none() {
            return None;
        }
        workspace.close_detail(window, cx);
        workspace.select_kind(kind.into(), cx);
        workspace.refresh_view();
        Some(())
    })
    .await
}

async fn select(handle: Handle, cx: &mut AsyncApp, kind: &str, name: &str, tab: DetailTab) -> Result<(), String> {
    wait_for(handle, cx, name, |workspace, window, cx| {
        let row = workspace
            .cluster()?
            .rows_of(kind)
            .filter(|row| row.namespace.as_deref() == Some("prod"))
            .filter(|row| row.name.as_ref() == name || kind == "pods" && row.name.starts_with(&format!("{name}-")))
            .min_by(|first, second| first.name.cmp(&second.name))?;
        let target = Target { kind: kind.into(), name: row.name.clone(), namespace: row.namespace.clone() };
        workspace.close_detail(window, cx);
        workspace.set_detail_tab(DetailTab::Overview, window, cx);
        workspace.jump_to(target, cx);
        workspace.set_detail_tab(tab, window, cx);
        Some(())
    })
    .await
}

pub(super) async fn capture(handle: Handle, cx: &mut AsyncApp, directory: &Path) -> Result<(), String> {
    let context = setting("K7S_WIKI_CAPTURE_CONTEXT")?;
    if !context.starts_with("kind-") {
        return Err("Wiki screenshots require a synthetic kind fixture.".into());
    }
    wait_for(handle, cx, "the wiki fixture connection", |workspace, _, _| {
        let cluster = workspace.cluster()?;
        (workspace.active.as_deref() == Some(context.as_str())
            && cluster.health.values().any(|health| *health == Health::Live))
        .then_some(())
    })
    .await?;

    for (kind, name) in [
        ("pods", "01-pods-table"),
        ("deployments", "09-deployments"),
        ("helm", "10-helm-releases"),
        ("overview", "07-cluster-overview"),
        ("problems", "08-problems"),
    ] {
        show_kind(handle, cx, kind).await?;
        if kind == "overview" {
            wait_for(handle, cx, "cluster capacity", |ws, _, _| ws.capacity.as_ref().map(|_| ())).await?;
        }
        if kind == "problems" {
            wait_for(handle, cx, "fixture alerts", |ws, _, _| (!ws.problems.rows.is_empty()).then_some(())).await?;
        }
        image(handle, cx, directory, name).await?;
    }
    select(handle, cx, "pods", "valkyrie-api", DetailTab::Logs).await?;
    wait_for(handle, cx, "pod logs", |ws, _, _| ws.log_session.as_ref()?.has_output().then_some(())).await?;
    image(handle, cx, directory, "02-logs").await?;

    select(handle, cx, "ingresses", "api-public", DetailTab::Properties).await?;
    wait_for(handle, cx, "Ingress properties", |ws, _, _| {
        matches!(ws.properties, Some(properties::State::Ready { .. })).then_some(())
    })
    .await?;
    image(handle, cx, directory, "03-properties").await?;

    select(handle, cx, "deployments", "valkyrie-api", DetailTab::Yaml).await?;
    wait_for(handle, cx, "Deployment YAML", |ws, _, cx| {
        matches!(ws.yaml, Some((_, Yaml::Ready { .. }))).then(|| ws.open_yaml_editor(cx))
    })
    .await?;
    image(handle, cx, directory, "04-yaml").await?;

    select(handle, cx, "pods", "valkyrie-api", DetailTab::Shell).await?;
    wait_for(handle, cx, "the pod shell", |ws, _, _| {
        let shell = ws.pod_shell.as_ref()?;
        shell.contains_output("#").then(|| shell.capture_command(b"ls /\r"))
    })
    .await??;
    wait_for(handle, cx, "pod shell output", |ws, _, _| ws.pod_shell.as_ref()?.contains_output("etc").then_some(()))
        .await?;
    image(handle, cx, directory, "05-shell").await?;

    select(handle, cx, "pods", "valkyrie-api", DetailTab::Overview).await?;
    wait_for(handle, cx, "pod metrics", |ws, _, _| {
        let cluster = ws.cluster()?;
        let row = cluster.rows.get("pods")?.get(ws.selected.as_ref()?)?;
        let key = format!("{}/{}", row.namespace.as_deref()?, row.name);
        (cluster.pod_metrics.contains_key(&key)
            && !matches!(ws.pod_history, Some(pod_history::History::Loading { .. })))
        .then_some(())
    })
    .await?;
    image(handle, cx, directory, "06-metrics").await?;

    select(handle, cx, "pods", "heimdall-auth", DetailTab::Events).await?;
    wait_for(handle, cx, "pod events", |ws, _, cx| {
        let Some(events::State::Ready(viewer)) = &ws.detail_events else { return None };
        (!viewer.items.is_empty()).then(|| ws.set_event_view(true, cx))
    })
    .await?;
    image(handle, cx, directory, "14-events-tab").await?;

    select(handle, cx, "deployments", "valkyrie-api", DetailTab::Topology).await?;
    wait_for(handle, cx, "Deployment topology", |ws, _, _| {
        matches!(ws.topology, Some(topology::State::Ready(_))).then_some(())
    })
    .await?;
    image(handle, cx, directory, "15-topology-tab").await?;

    select(handle, cx, "deployments", "valkyrie-api", DetailTab::Diff).await?;
    wait_for(handle, cx, "Deployment diff baseline", |ws, _, _| {
        matches!(ws.yaml_diff, Some(yaml_edit::DiffState::Ready(_))).then_some(())
    })
    .await?;
    image(handle, cx, directory, "16-diff-tab").await?;

    show_kind(handle, cx, "pods").await?;
    handle.update(cx, |ws, window, cx| ws.toggle_palette(window, cx)).map_err(|error| error.to_string())?;
    image(handle, cx, directory, "12-command-palette").await?;
    handle
        .update(cx, |ws, window, cx| {
            ws.toggle_palette(window, cx);
            ws.toggle_kubectl_terminal(window, cx);
        })
        .map_err(|error| error.to_string())?;
    wait_for(handle, cx, "the kubectl shell", |ws, _, _| {
        Some(ws.kubectl_terminal.as_ref()?.capture_command(b"kubectl get pods -n prod\r"))
    })
    .await??;
    wait_for(handle, cx, "kubectl output", |ws, _, _| {
        ws.kubectl_terminal.as_ref()?.contains_output("RESTARTS").then_some(())
    })
    .await?;
    image(handle, cx, directory, "13-kubectl-terminal").await?;

    handle
        .update(cx, |ws, window, cx| {
            ws.toggle_kubectl_terminal(window, cx);
            ws.toggle_settings(cx);
        })
        .map_err(|error| error.to_string())?;
    image(handle, cx, directory, "17-settings-panel").await?;
    handle.update(cx, |ws, _, cx| ws.toggle_settings(cx)).map_err(|error| error.to_string())?;
    select(handle, cx, "services", "valkyrie-api", DetailTab::Overview).await?;
    handle.update(cx, |ws, _, cx| ws.choose_action(Action::Forward, cx)).map_err(|error| error.to_string())?;
    wait_for(handle, cx, "the Service port-forward form", |ws, _, _| ws.action_ready().then_some(())).await?;
    image(handle, cx, directory, "11-port-forwards").await
}
