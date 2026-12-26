//! Prometheus source settings and the optional kind metrics stack.

use crate::{
    helm_commands::{self, HelmPreview, HelmWorkspace},
    kube::{
        helm,
        helm_cli::{LOCAL_METRICS_RELEASE, LOCAL_METRICS_VERSION},
        objects::{helm_manifest, require_client},
        promql, ClientManager,
    },
    AppError, AppResult, ErrorCode,
};
use serde::Serialize;
use std::sync::Arc;
use tauri::State;

#[tauri::command]
pub async fn prometheus_sources(
    cid: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<Vec<promql::PromService>> {
    let client = require_client(&mgr, &cid).await?;
    promql::discover_candidates(&client).await
}

#[tauri::command]
pub async fn prometheus_probe(
    cid: String,
    source: Option<String>,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<promql::SourceProbe> {
    let client = require_client(&mgr, &cid).await?;
    let service = promql::select_source(&client, source.as_deref())
        .await?
        .ok_or_else(|| AppError::Operation {
            code: ErrorCode::NotFound,
            message: "No Prometheus Service was detected.".into(),
        })?;
    promql::test_source(&client, service).await
}

#[derive(Serialize)]
struct StackObject {
    kind: String,
    name: String,
    namespace: Option<String>,
}

#[derive(Serialize)]
pub struct StackManifest {
    version: String,
    namespace: String,
    objects: Vec<StackObject>,
}

fn summarize(namespace: String, manifest: &str) -> StackManifest {
    let objects = helm::manifest_docs(manifest)
        .into_iter()
        .filter_map(|document| {
            Some(StackObject {
                kind: document.get("kind")?.as_str()?.into(),
                name: document.pointer("/metadata/name")?.as_str()?.into(),
                namespace: document
                    .pointer("/metadata/namespace")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned),
            })
        })
        .collect();
    StackManifest {
        version: LOCAL_METRICS_VERSION.into(),
        namespace,
        objects,
    }
}

async fn local_kind(mgr: &ClientManager, cid: &String) -> AppResult<kube::Client> {
    let client = require_client(mgr, cid).await?;
    let local = mgr.info(cid).await.is_some_and(|info| {
        info.context.starts_with("kind-")
            && info
                .server
                .parse::<http::Uri>()
                .ok()
                .and_then(|uri| uri.host().map(str::to_owned))
                .is_some_and(|host| {
                    host == "localhost"
                        || host
                            .trim_matches(['[', ']'])
                            .parse::<std::net::IpAddr>()
                            .is_ok_and(|ip| ip.is_loopback())
                })
    });
    if !local {
        return Err(AppError::Operation {
            code: ErrorCode::Other,
            message: "The bundled metrics stack is for a local kind cluster.".into(),
        });
    }
    Ok(client)
}

#[derive(Serialize)]
pub struct MetricsStackPreview {
    #[serde(flatten)]
    stack: StackManifest,
    preview: HelmPreview,
}

#[tauri::command]
pub async fn metrics_stack_preview(
    cid: String,
    namespace: String,
    scrape_seconds: u16,
    executable: Option<String>,
    mgr: State<'_, Arc<ClientManager>>,
    workspace: State<'_, HelmWorkspace>,
) -> AppResult<MetricsStackPreview> {
    local_kind(&mgr, &cid).await?;
    let target = helm_commands::target(&cid, namespace.clone(), &mgr).await?;
    let plan = helm_commands::runner(executable.as_deref())?
        .preview_local_metrics(&target, scrape_seconds)
        .await?;
    let stack = summarize(namespace.clone(), &plan.preview.proposed);
    let preview = helm_commands::keep_plan(&workspace, cid, namespace, plan).await;
    Ok(MetricsStackPreview { stack, preview })
}

async fn installed(client: kube::Client, namespace: &str) -> AppResult<Option<String>> {
    if !promql::dns_label(namespace) {
        return Err(AppError::Operation {
            code: ErrorCode::Other,
            message: "Enter a valid namespace for the metrics stack.".into(),
        });
    }
    match helm_manifest(client, namespace, LOCAL_METRICS_RELEASE).await {
        Ok(manifest)
            if helm::manifest_docs(&manifest).iter().any(|doc| {
                doc["kind"] == "Service"
                    && doc
                        .pointer("/metadata/labels/k7s.io~1local-metrics")
                        .and_then(|tag| tag.as_str())
                        == Some("true")
            }) =>
        {
            Ok(Some(manifest))
        }
        Ok(_) => Err(AppError::Operation {
            code: ErrorCode::Conflict,
            message: "Another Helm release uses the local metrics release name.".into(),
        }),
        Err(error) if error.code() == ErrorCode::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[tauri::command]
pub async fn metrics_stack_installed(
    cid: String,
    namespace: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<Option<StackManifest>> {
    let client = local_kind(&mgr, &cid).await?;
    let manifest = installed(client, &namespace).await?;
    Ok(manifest.map(|yaml| summarize(namespace, &yaml)))
}

#[tauri::command]
pub async fn metrics_stack_remove(
    cid: String,
    namespace: String,
    executable: Option<String>,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    let client = local_kind(&mgr, &cid).await?;
    if installed(client, &namespace).await?.is_some() {
        let target = helm_commands::target(&cid, namespace, &mgr).await?;
        helm_commands::runner(executable.as_deref())?
            .remove_local_metrics(&target)
            .await?;
    }
    Ok(())
}
