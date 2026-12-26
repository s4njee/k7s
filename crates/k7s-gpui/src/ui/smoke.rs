//! Live, packaged-app smoke checks enabled only in snapshot builds.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AsyncApp, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PlatformInput, ScrollDelta, ScrollWheelEvent, Window, WindowHandle, point, px,
};
use serde_json::{Value, json};

use super::{DetailTab, Workspace, Yaml};
use crate::dashboard::Target;

#[cfg(target_os = "macos")]
mod wiki;

pub(crate) fn schedule(handle: WindowHandle<Workspace>, cx: &mut App) -> bool {
    #[cfg(target_os = "macos")]
    if let Some(directory) = std::env::var_os("K7S_WIKI_CAPTURE_DIR").map(PathBuf::from) {
        cx.spawn(async move |cx| {
            if let Err(error) = wiki::capture(handle, cx, &directory).await {
                eprintln!("k7s: wiki screenshots failed: {error}");
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
        return true;
    }
    let Some(directory) = std::env::var_os("K7S_NATIVE_SMOKE_DIR").map(PathBuf::from) else { return false };
    cx.spawn(async move |cx| {
        let report = match run(handle, cx, &directory).await {
            Ok(evidence) => evidence,
            Err(error) => json!({ "ok": false, "error": error }),
        };
        let result = serde_json::to_vec_pretty(&report)
            .map_err(std::io::Error::other)
            .and_then(|bytes| std::fs::write(directory.join("report.json"), bytes));
        if let Err(error) = result {
            eprintln!("k7s: could not write the smoke report: {error}");
        }
        cx.update(|cx| cx.quit());
    })
    .detach();
    true
}

async fn run(handle: WindowHandle<Workspace>, cx: &mut AsyncApp, directory: &Path) -> Result<Value, String> {
    let context = setting("K7S_NATIVE_SMOKE_CONTEXT")?;
    let namespace = setting("K7S_NATIVE_SMOKE_NAMESPACE")?;
    let name = setting("K7S_NATIVE_SMOKE_CONFIGMAP")?;
    let original = setting("K7S_NATIVE_SMOKE_ORIGINAL")?;
    let expected = setting("K7S_NATIVE_SMOKE_UPDATED")?;

    let row = |workspace: &Workspace| {
        workspace
            .cluster()?
            .rows_of("configmaps")
            .find(|row| row.name.as_ref() == name && row.namespace.as_deref() == Some(namespace.as_str()))
            .cloned()
    };
    let watch_count = wait_for(handle, cx, "the first ConfigMap snapshot", |workspace, window, cx| {
        if workspace.active.as_deref() != Some(context.as_str()) {
            return None;
        }
        let watch_count = workspace.cluster()?.watch_count;
        let resource = row(workspace)?;
        if watch_count == 0 || resource.cells.get(2)?.text.as_ref() != "1" {
            return None;
        }
        workspace.jump_to(
            Target { kind: "configmaps".into(), name: name.clone().into(), namespace: Some(namespace.clone().into()) },
            cx,
        );
        workspace.set_detail_tab(DetailTab::Yaml, window, cx);
        Some(watch_count)
    })
    .await?;
    wait_for(handle, cx, "YAML from the selected ConfigMap", |workspace, _, _| yaml_contains(workspace, &original))
        .await?;
    std::fs::write(directory.join("initial-yaml"), []).map_err(|error| error.to_string())?;

    wait_for(handle, cx, "the ConfigMap watcher delta", |workspace, _, cx| {
        if row(workspace)?.cells.get(2)?.text.as_ref() != "2" {
            return None;
        }
        workspace.load_yaml(cx);
        Some(())
    })
    .await?;
    wait_for(handle, cx, "the updated ConfigMap YAML", |workspace, _, _| yaml_contains(workspace, &expected)).await?;
    capture_configmap(handle, cx, directory).await?;

    let mut report = json!({
        "ok": true,
        "context": context,
        "namespace": namespace,
        "watchCount": watch_count,
        "checks": ["connected", "initial rows", "selected YAML", "watcher delta", "updated YAML", "rendered frame"]
    });
    if let Ok(name) = std::env::var("K7S_NATIVE_SMOKE_METRICS_POD") {
        let namespace = setting("K7S_NATIVE_SMOKE_METRICS_NAMESPACE")?;
        wait_for(handle, cx, "the Pod for the metrics check", |workspace, _, cx| {
            let row = workspace
                .cluster()?
                .rows_of("pods")
                .find(|row| row.name.as_ref() == name && row.namespace.as_deref() == Some(namespace.as_str()))?;
            let target = Target { kind: "pods".into(), name: row.name.clone(), namespace: row.namespace.clone() };
            workspace.jump_to(target, cx);
            Some(())
        })
        .await?;
        report["podHistory"] = wait_for(handle, cx, "Prometheus Pod history", |workspace, _, _| {
            let Some(super::pod_history::History::Ready(points)) = &workspace.pod_history else { return None };
            let latest = points.last()?;
            Some(json!({ "name": name, "points": points.len(), "cpuMillis": latest.cpu_millis, "memoryBytes": latest.mem_bytes }))
        }).await?;
        let image = handle
            .update(cx, |_, window, _| window.render_to_image())
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        image.save(directory.join("pod-history.png")).map_err(|error| error.to_string())?;
    }
    if let Ok(name) = std::env::var("K7S_NATIVE_SMOKE_TOPOLOGY_DEPLOYMENT") {
        let namespace = setting("K7S_NATIVE_SMOKE_TOPOLOGY_NAMESPACE")?;
        wait_for(handle, cx, "the Deployment for the topology check", |workspace, window, cx| {
            workspace.cluster()?.rows_of("deployments")
                .find(|row| row.name.as_ref() == name && row.namespace.as_deref() == Some(namespace.as_str()))?;
            workspace.jump_to(Target {
                kind: "deployments".into(), name: name.clone().into(), namespace: Some(namespace.clone().into()),
            }, cx);
            workspace.set_detail_tab(DetailTab::Topology, window, cx);
            Some(())
        }).await?;
        let graph = wait_for(handle, cx, "the Deployment topology", |workspace, _, _| {
            let Some(super::topology::State::Ready(graph)) = &workspace.topology else { return None };
            Some(graph.clone())
        }).await?;
        for (from, to, relation) in [
            ("deployments", "replicasets", "ownership"),
            ("replicasets", "pods", "ownership"),
            ("services", "pods", "reference"),
            ("ingresses", "services", "reference"),
        ] {
            if !graph.edges.iter().any(|edge| edge.rel == relation
                && edge.from.starts_with(&format!("{from}:")) && edge.to.starts_with(&format!("{to}:"))) {
                return Err(format!("Expected {from} → {to} ({relation}) in the recorded topology."));
            }
        }
        let image = handle
            .update(cx, |_, window, _| window.render_to_image())
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        image.save(directory.join("topology.png")).map_err(|error| error.to_string())?;

        let linked = graph.nodes.iter().find(|node| node.nav == "services")
            .ok_or_else(|| "The recorded graph did not have a Service.".to_string())?;
        handle.update(cx, |workspace, _, cx| workspace.jump_to(Target {
            kind: linked.nav.clone(), name: linked.name.clone().into(), namespace: Some(linked.namespace.clone().into()),
        }, cx)).map_err(|error| error.to_string())?;
        wait_for(handle, cx, "the linked Service selection", |workspace, _, _| {
            let uid = workspace.selected.as_ref()?;
            let row = workspace.cluster()?.rows.get("services")?.get(uid)?;
            (workspace.kind == "services" && row.name.as_ref() == linked.name).then_some(())
        }).await?;
        report["topology"] = json!({ "graph": graph, "linkedService": linked.name });
    }
    if let Ok(pod) = std::env::var("K7S_NATIVE_SMOKE_EVENTS_POD") {
        let events_namespace = setting("K7S_NATIVE_SMOKE_EVENTS_NAMESPACE")?;
        wait_for(handle, cx, "the Pod for the event timeline", |workspace, window, cx| {
            workspace.cluster()?.rows_of("pods")
                .find(|row| row.name.as_ref() == pod && row.namespace.as_deref() == Some(events_namespace.as_str()))?;
            workspace.jump_to(Target {
                kind: "pods".into(), name: pod.clone().into(), namespace: Some(events_namespace.clone().into()),
            }, cx);
            workspace.set_detail_tab(DetailTab::Events, window, cx);
            Some(())
        }).await?;
        let event_count = wait_for(handle, cx, "the event timeline entries", |workspace, _, cx| {
            let Some(super::events::State::Ready(viewer)) = &workspace.detail_events else { return None };
            let events = &viewer.items;
            if events.len() < 5 || !events.iter().any(|event| event.reason == "Started")
                || !events.iter().any(|event| event.reason == "BackOff")
            {
                return None;
            }
            let count = events.len();
            workspace.set_event_view(true, cx);
            Some(count)
        }).await?;
        let image = handle
            .update(cx, |_, window, _| window.render_to_image())
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        image.save(directory.join("event-timeline.png")).map_err(|error| error.to_string())?;
        let gestures = timeline_gestures(handle, cx).await?;
        report["timeline"] = json!({ "pod": pod, "events": event_count, "gestures": gestures });

        let count = handle.update(cx, |workspace, _, cx| -> Option<usize> {
            workspace.toggle_selected_bookmark(cx);
            let saved = workspace.bookmarks();
            let target = saved.iter().map(|bookmark| bookmark.target()).find(|target| target.name.as_ref() == pod)?;
            let restored = k7s_core::prefs::Prefs::load(workspace.preferences_path.as_ref()?)?;
            if !restored.bookmarks.as_ref()?.get(&context)?.as_array()?.iter()
                .any(|bookmark| bookmark["name"] == pod && bookmark["namespace"] == events_namespace) {
                return None;
            }
            workspace.select_kind("configmaps".into(), cx);
            workspace.jump_to(target, cx);
            let uid = workspace.selected.as_ref()?;
            let row = workspace.cluster()?.rows.get("pods")?.get(uid)?;
            (workspace.kind == "pods" && row.name.as_ref() == pod).then_some(saved.len())
        }).map_err(|error| error.to_string())?.ok_or_else(|| "Could not reopen the bookmarked Pod.".to_string())?;
        report["bookmarks"] = json!({ "count": count, "opened": pod });
    }
    if let Ok(deployment) = std::env::var("K7S_NATIVE_SMOKE_GITOPS_DEPLOYMENT") {
        let namespace = setting("K7S_NATIVE_SMOKE_GITOPS_NAMESPACE")?;
        let link = wait_for(handle, cx, "the Deployment's GitOps status", |workspace, _, cx| {
            let cluster = workspace.cluster()?;
            let row = cluster.rows_of("deployments").find(|row| {
                row.name.as_ref() == deployment && row.namespace.as_deref() == Some(namespace.as_str())
            })?;
            let links = super::gitops::index(cluster, "deployments");
            let link = links.get(&super::gitops::key(row))?;
            let resource = Target { kind: "deployments".into(), name: row.name.clone(), namespace: row.namespace.clone() };
            workspace.jump_to(resource, cx);
            Some((link.status, link.target.clone()))
        }).await?;
        if link.0 != k7s_core::kube::gitops::SyncStatus::OutOfSync {
            return Err(format!("Expected the real Argo CD Deployment to be OutOfSync, got {}.", link.0.label()));
        }
        let image = handle.update(cx, |_, window, _| window.render_to_image())
            .map_err(|error| error.to_string())?.map_err(|error| error.to_string())?;
        image.save(directory.join("gitops-drift.png")).map_err(|error| error.to_string())?;
        report["gitops"] = json!({ "status": link.0.label(), "application": link.1.name.to_string() });
    }
    if let Ok(pod) = std::env::var("K7S_NATIVE_SMOKE_TRIVY_POD") {
        let namespace = setting("K7S_NATIVE_SMOKE_TRIVY_NAMESPACE")?;
        wait_for(handle, cx, "the Pod with Trivy reports", |workspace, window, cx| {
            workspace.cluster()?.rows_of("pods").find(|row| {
                row.name.as_ref() == pod && row.namespace.as_deref() == Some(namespace.as_str())
            })?;
            workspace.jump_to(Target { kind: "pods".into(), name: pod.clone().into(), namespace: Some(namespace.clone().into()) }, cx);
            workspace.set_detail_tab(DetailTab::Overview, window, cx);
            Some(())
        }).await?;
        let reports = wait_for(handle, cx, "the two real Trivy image reports", |workspace, _, _| {
            let Some(super::trivy::Reports::Ready(reports)) = &workspace.image_reports else { return None };
            (reports.len() == 2).then(|| reports.iter().map(|report| (
                json!({ "container": report.container, "image": report.image, "name": report.name, "counts": report.counts.label() }),
                Target { kind: k7s_core::kube::trivy::KIND.into(), name: report.name.clone().into(), namespace: Some(report.namespace.clone().into()) },
            )).collect::<Vec<_>>())
        }).await?;
        let image = handle.update(cx, |_, window, _| window.render_to_image())
            .map_err(|error| error.to_string())?.map_err(|error| error.to_string())?;
        image.save(directory.join("trivy-images.png")).map_err(|error| error.to_string())?;

        let target = reports[0].1.clone();
        handle.update(cx, |workspace, _, cx| workspace.jump_to(target.clone(), cx))
            .map_err(|error| error.to_string())?;
        wait_for(handle, cx, "the lazily watched VulnerabilityReport", |workspace, _, _| {
            let uid = workspace.selected.as_ref()?;
            let row = workspace.cluster()?.rows.get(&target.kind)?.get(uid)?;
            (workspace.kind == target.kind && row.name == target.name).then_some(())
        }).await?;
        report["trivy"] = json!({ "reports": reports.into_iter().map(|(value, _)| value).collect::<Vec<_>>(), "opened": target.name.to_string() });
    }
    if std::env::var_os("K7S_NATIVE_SMOKE_CREATE").is_some() {
        let name = "packaged-create-proof";
        let manifest = format!("apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: {name}\n  namespace: {namespace}\ndata:\n  proof: created-from-review\n");
        handle.update(cx, |workspace, window, cx| {
            workspace.open_create_yaml(window, cx);
            workspace.fill_create_yaml(&manifest, cx);
            workspace.check_create_yaml(cx);
        }).map_err(|error| error.to_string())?;
        wait_for(handle, cx, "the server-side create preview", |workspace, _, _| workspace.create_yaml_reviewed().then_some(())).await?;
        let probe = handle.update(cx, |_, _, cx| cx.global::<crate::backend::Backend>().query({
            let context = context.clone();
            let namespace = namespace.clone();
            move |manager| async move {
                k7s_core::kube::objects::get_yaml(&manager, &context, "configmaps", &namespace, name).await
            }
        })).map_err(|error| error.to_string())?;
        match probe.await {
            Some(Err(error)) if error.envelope().code == k7s_core::error::ErrorCode::NotFound => {}
            _ => return Err("The previewed ConfigMap was already present before Create.".into()),
        }
        cx.background_executor().timer(Duration::from_millis(160)).await;
        let image = handle.update(cx, |_, window, _| window.render_to_image())
            .map_err(|error| error.to_string())?.map_err(|error| error.to_string())?;
        image.save(directory.join("create-yaml-preview.png")).map_err(|error| error.to_string())?;
        handle.update(cx, |workspace, _, cx| workspace.create_reviewed_yaml(cx)).map_err(|error| error.to_string())?;
        wait_for(handle, cx, "the created ConfigMap inspector", |workspace, _, _| {
            let uid = workspace.selected.as_ref()?;
            let row = workspace.cluster()?.rows.get("configmaps")?.get(uid)?;
            (workspace.kind == "configmaps" && row.name.as_ref() == name).then_some(())
        }).await?;
        report["createYaml"] = json!({ "previewPreservedCluster": true, "opened": name });
    }
    if let Ok(secret) = std::env::var("K7S_NATIVE_SMOKE_TLS_SECRET") {
        let namespace = setting("K7S_NATIVE_SMOKE_TLS_NAMESPACE")?;
        wait_for(handle, cx, "the TLS Secret", |workspace, window, cx| {
            workspace.cluster()?.rows_of("secrets").find(|row| {
                row.name.as_ref() == secret && row.namespace.as_deref() == Some(namespace.as_str())
            })?;
            workspace.jump_to(Target { kind: "secrets".into(), name: secret.clone().into(), namespace: Some(namespace.clone().into()) }, cx);
            workspace.set_detail_tab(DetailTab::Properties, window, cx);
            Some(())
        }).await?;
        let public = wait_for(handle, cx, "the expired public certificate", |workspace, _, _| {
            let Some(super::properties::State::Ready { document, .. }) = &workspace.properties else { return None };
            let section = document.sections.iter().find(|section| section.title == "Certificate")?;
            let k7s_core::kube::properties::Body::Fields { fields } = &section.body else { return None };
            let expiry = fields.iter().find(|field| field.label == "expires")?;
            (expiry.value.tone == k7s_core::kube::dto::Tone::Bad).then(|| {
                fields.iter().map(|field| (field.label.clone(), field.value.text.clone())).collect::<std::collections::BTreeMap<_, _>>()
            })
        }).await?;
        let image = handle.update(cx, |_, window, _| window.render_to_image())
            .map_err(|error| error.to_string())?.map_err(|error| error.to_string())?;
        image.save(directory.join("expired-certificate.png")).map_err(|error| error.to_string())?;
        report["tls"] = json!({ "expiryTone": "error", "certificate": public });
    }
    if let Ok(cron) = std::env::var("K7S_NATIVE_SMOKE_CRONJOB") {
        use super::actions::Action;
        let namespace = setting("K7S_NATIVE_SMOKE_CRONJOB_NAMESPACE")?;
        wait_for(handle, cx, "the CronJob for the batch actions", |workspace, _, cx| {
            workspace.cluster()?.rows_of("cronjobs").find(|row| {
                row.name.as_ref() == cron && row.namespace.as_deref() == Some(namespace.as_str())
            })?;
            workspace.jump_to(Target { kind: "cronjobs".into(), name: cron.clone().into(), namespace: Some(namespace.clone().into()) }, cx);
            workspace.choose_action(Action::Suspend, cx);
            Some(())
        }).await?;
        submit_fixture_action(handle, cx, "CronJob suspend permission").await?;
        wait_for(handle, cx, "the suspended CronJob", |workspace, _, cx| {
            let uid = workspace.selected.as_ref()?;
            let row = workspace.cluster()?.rows.get("cronjobs")?.get(uid)?;
            if !row.cron_suspended { return None }
            workspace.choose_action(Action::RunNow, cx);
            Some(())
        }).await?;
        submit_fixture_action(handle, cx, "manual Job create permission").await?;
        let prefix = format!("manual-{cron}-");
        let job = wait_for(handle, cx, "the manual Job", |workspace, _, cx| {
            let row = workspace.cluster()?.rows_of("jobs").find(|row| {
                row.name.starts_with(&prefix) && row.namespace.as_deref() == Some(namespace.as_str())
            })?;
            let name = row.name.to_string();
            workspace.choose_action(Action::Resume, cx);
            Some(name)
        }).await?;
        submit_fixture_action(handle, cx, "CronJob resume permission").await?;
        wait_for(handle, cx, "the resumed CronJob", |workspace, _, _| {
            let uid = workspace.selected.as_ref()?;
            let row = workspace.cluster()?.rows.get("cronjobs")?.get(uid)?;
            (!row.cron_suspended).then_some(())
        }).await?;
        report["batch"] = json!({ "suspended": true, "manualJob": job, "resumed": true });
    }
    if let Ok(job) = std::env::var("K7S_NATIVE_SMOKE_RETRY_JOB") {
        let namespace = setting("K7S_NATIVE_SMOKE_CRONJOB_NAMESPACE")?;
        wait_for(handle, cx, "the failed fixture Job", |workspace, _, cx| {
            workspace.cluster()?.rows_of("jobs").find(|row| {
                row.name.as_ref() == job && row.job_failed && row.namespace.as_deref() == Some(namespace.as_str())
            })?;
            workspace.jump_to(Target { kind: "jobs".into(), name: job.clone().into(), namespace: Some(namespace.clone().into()) }, cx);
            workspace.choose_action(super::actions::Action::RetryJob, cx);
            Some(())
        }).await?;
        submit_fixture_action(handle, cx, "the failed Job retry permission").await?;
        let prefix = format!("{job}-retry-");
        let retry = wait_for(handle, cx, "the failed Job replacement", |workspace, _, _| {
            let cluster = workspace.cluster()?;
            if cluster.rows_of("jobs").any(|row| row.name.as_ref() == job && row.namespace.as_deref() == Some(namespace.as_str())) {
                return None;
            }
            cluster.rows_of("jobs").find(|row| row.name.starts_with(&prefix) && row.namespace.as_deref() == Some(namespace.as_str()))
                .map(|row| row.name.to_string())
        }).await?;
        report["retryJob"] = json!({ "failedJobDeleted": true, "replacement": retry });
    }
    if let Ok(name) = std::env::var("K7S_NATIVE_SMOKE_PRINTER_ROW") {
        let namespace = setting("K7S_NATIVE_SMOKE_PRINTER_NAMESPACE")?;
        let kind = "argoproj.io/applications";
        let cells = wait_for(handle, cx, "custom printer columns on kind", |workspace, _, cx| {
            let row = workspace.cluster()?.rows_of(kind).find(|row| {
                row.name.as_ref() == name && row.namespace.as_deref() == Some(namespace.as_str())
            })?;
            let target = Target { kind: kind.into(), name: row.name.clone(), namespace: row.namespace.clone() };
            let cells: Vec<_> = row.cells.iter().map(|cell| cell.text.to_string()).collect();
            workspace.jump_to(target, cx);
            Some(cells)
        }).await?;
        if !cells.iter().any(|cell| cell == "OutOfSync") || !cells.iter().any(|cell| cell == "Progressing") {
            return Err("The custom printer columns did not show the fixture's sync and health values.".into());
        }
        report["printerColumns"] = json!({ "name": name, "cells": cells });
    }
    if let Ok(name) = std::env::var("K7S_NATIVE_SMOKE_ROLLOUT_DEPLOYMENT") {
        let namespace = setting("K7S_NATIVE_SMOKE_ROLLOUT_NAMESPACE")?;
        wait_for(handle, cx, "the Deployment to roll back", |workspace, _, cx| {
            let row = workspace.cluster()?.rows_of("deployments").find(|row| {
                row.name.as_ref() == name && row.namespace.as_deref() == Some(namespace.as_str())
            })?;
            let target = Target { kind: "deployments".into(), name: row.name.clone(), namespace: row.namespace.clone() };
            workspace.jump_to(target, cx);
            workspace.choose_action(super::actions::Action::UndoRollout, cx);
            Some(())
        }).await?;
        let revision = wait_for(handle, cx, "the previous rollout revision", |workspace, _, _| {
            workspace.rollout_revision()
        }).await?;
        cx.background_executor().timer(Duration::from_millis(160)).await;
        let image = handle.update(cx, |_, window, _| window.render_to_image())
            .map_err(|error| error.to_string())?.map_err(|error| error.to_string())?;
        image.save(directory.join("rollout-confirmation.png")).map_err(|error| error.to_string())?;
        submit_fixture_action(handle, cx, "rollout permission").await?;
        let success = format!("Restored the template from revision {revision}.");
        wait_for(handle, cx, "the restored rollout template", |workspace, _, _| {
            (workspace.action_note.as_deref() == Some(success.as_str())).then_some(())
        }).await?;
        report["rolloutUndo"] = json!({ "deployment": name, "restoredRevision": revision });
    }
    Ok(report)
}

async fn capture_configmap(
    handle: WindowHandle<Workspace>,
    cx: &mut AsyncApp,
    directory: &Path,
) -> Result<(), String> {
    let path = directory.join("configmap.png");
    #[cfg(target_os = "linux")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        // Keep the X11 window open until the smoke driver captures its frame.
        let window_id = handle
            .update(cx, |_, window, _| {
                let handle = HasWindowHandle::window_handle(window).map_err(|error| error.to_string())?;
                match handle.as_raw() {
                    RawWindowHandle::Xcb(handle) => Ok(format!("0x{:x}", handle.window.get())),
                    RawWindowHandle::Xlib(handle) => Ok(format!("0x{:x}", handle.window)),
                    _ => Err("The Linux packaged smoke test requires an X11 window.".to_owned()),
                }
            })
            .map_err(|error| error.to_string())??;
        cx.background_executor().timer(Duration::from_millis(160)).await;
        let request = directory.join("capture-ready.tmp");
        std::fs::write(&request, window_id).map_err(|error| error.to_string())?;
        std::fs::rename(request, directory.join("capture-ready")).map_err(|error| error.to_string())?;
        wait_for(handle, cx, "the X11 window capture", |_, _, _| path.is_file().then_some(())).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let image = handle
            .update(cx, |_, window, _| window.render_to_image())
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        image.save(path).map_err(|error| error.to_string())
    }
}

async fn submit_fixture_action(handle: WindowHandle<Workspace>, cx: &mut AsyncApp, description: &str) -> Result<(), String> {
    wait_for(handle, cx, description, |workspace, _, cx| {
        if !workspace.action_ready() {
            return None;
        }
        workspace.submit_action(cx);
        Some(())
    }).await
}

fn yaml_contains(workspace: &Workspace, value: &str) -> Option<()> {
    match &workspace.yaml {
        Some((uid, Yaml::Ready { text, .. })) if workspace.selected.as_ref() == Some(uid) && text.contains(value) => {
            Some(())
        }
        _ => None,
    }
}

async fn timeline_gestures(handle: WindowHandle<Workspace>, cx: &mut AsyncApp) -> Result<Value, String> {
    let (bounds, _, _) = wait_for(handle, cx, "the rendered timeline bounds", |workspace, _, _| {
        workspace.timeline_viewport()
    }).await?;
    let center = point(bounds.origin.x + bounds.size.width * 0.5, bounds.origin.y + px(8.));
    let shifted = point(center.x - bounds.size.width * 0.12, center.y);
    let window = AnyWindowHandle::from(handle);
    let dispatch = |cx: &mut AsyncApp, event| {
        window.update(cx, |_, window, cx| window.dispatch_event(event, cx))
            .map_err(|error| error.to_string())
    };
    let scroll = |delta| PlatformInput::ScrollWheel(ScrollWheelEvent {
        position: center,
        delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
        modifiers: Default::default(),
        touch_phase: Default::default(),
    });
    dispatch(cx, scroll(48.))?;
    let (zoom, anchor_offset) = wait_for(handle, cx, "wheel zoom around the pointer", |workspace, _, _| {
        let (_, zoom, offset) = workspace.timeline_viewport()?;
        (zoom > 1.25 && (offset + 0.5 / zoom - 0.5).abs() < 0.001).then_some((zoom, offset))
    }).await?;
    dispatch(cx, PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left, position: center, modifiers: Default::default(), click_count: 1, first_mouse: false,
    }))?;
    dispatch(cx, PlatformInput::MouseMove(MouseMoveEvent {
        position: shifted, pressed_button: Some(MouseButton::Left), modifiers: Default::default(),
    }))?;
    dispatch(cx, PlatformInput::MouseUp(MouseUpEvent {
        button: MouseButton::Left, position: shifted, modifiers: Default::default(), click_count: 1,
    }))?;
    let pan_offset = wait_for(handle, cx, "a horizontal timeline drag", |workspace, _, _| {
        let (_, _, offset) = workspace.timeline_viewport()?;
        (offset > anchor_offset + 0.02).then_some(offset)
    }).await?;
    dispatch(cx, scroll(-48.))?;
    wait_for(handle, cx, "the full timeline after reverse scroll", |workspace, _, _| {
        let (_, zoom, offset) = workspace.timeline_viewport()?;
        (zoom <= 1.001 && offset < 0.001).then_some(())
    }).await?;
    Ok(json!({ "wheelZoom": zoom, "cursorAnchorOffset": anchor_offset, "dragOffset": pan_offset, "reset": true }))
}

fn setting(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is required for the packaged smoke test."))
}

async fn wait_for<T>(
    handle: WindowHandle<Workspace>,
    cx: &mut AsyncApp,
    description: &str,
    mut check: impl FnMut(&mut Workspace, &mut Window, &mut Context<Workspace>) -> Option<T>,
) -> Result<T, String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(result) = handle.update(cx, &mut check).map_err(|error| error.to_string())? {
            return Ok(result);
        }
        if Instant::now() >= deadline {
            return Err(format!("Timed out waiting for {description}."));
        }
        cx.background_executor().timer(Duration::from_millis(100)).await;
    }
}
