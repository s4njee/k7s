//! Tauri bridge for Helm repository and release operations. Review tickets
//! bind to the cluster and retain the exact chart archive until confirmation.

use crate::commands::single_context_yaml;
use crate::kube::{helm_cli::*, objects::require_client, ClientManager};
use crate::{AppError, AppResult, ErrorCode};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
use tauri::State;
use tokio::sync::Mutex;

#[derive(Default)]
pub struct HelmWorkspace {
    ticket: AtomicU64,
    plan: Mutex<Option<PendingPlan>>,
    apply: Mutex<()>,
    repositories: Mutex<()>,
}

struct PendingPlan {
    id: u64,
    cid: String,
    namespace: String,
    plan: ReleasePlan,
}

#[derive(Serialize)]
pub struct HelmPreview {
    id: u64,
    #[serde(flatten)]
    manifest: ManifestPreview,
}

pub(crate) fn runner(executable: Option<&str>) -> AppResult<HelmCli> {
    let path = std::env::var("PATH").unwrap_or_default();
    HelmCli::new(executable.map(Path::new), path)
}

#[tauri::command]
pub async fn helm_repositories(executable: Option<String>) -> AppResult<Vec<Repository>> {
    runner(executable.as_deref())?.repositories().await
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RepositoryEdit {
    Add { name: String, url: String },
    Remove { name: String },
    Refresh,
}

#[tauri::command]
pub async fn helm_repository_edit(
    executable: Option<String>,
    edit: RepositoryEdit,
    workspace: State<'_, HelmWorkspace>,
) -> AppResult<Vec<Repository>> {
    let cli = runner(executable.as_deref())?;
    let _guard = workspace.repositories.lock().await;
    match edit {
        RepositoryEdit::Add { name, url } => cli.add_repository(&name, &url).await?,
        RepositoryEdit::Remove { name } => cli.remove_repository(&name).await?,
        RepositoryEdit::Refresh => cli.refresh_repositories().await?,
    }
    cli.repositories().await
}

#[tauri::command]
pub async fn helm_chart_search(
    executable: Option<String>,
    query: String,
) -> AppResult<Vec<ChartVersion>> {
    runner(executable.as_deref())?.search(&query).await
}

#[tauri::command]
pub async fn helm_chart_show(
    executable: Option<String>,
    chart: String,
    version: String,
) -> AppResult<ChartInformation> {
    runner(executable.as_deref())?.show(&chart, &version).await
}

pub(crate) async fn target(cid: &String, namespace: String, manager: &ClientManager) -> AppResult<HelmTarget> {
    require_client(manager, cid).await?;
    let kubeconfig = single_context_yaml(cid, manager).await?;
    HelmTarget::new(cid.clone(), namespace, &kubeconfig)
}

#[tauri::command]
pub async fn helm_release_preview(
    executable: Option<String>,
    cid: String,
    namespace: String,
    request: ReleaseRequest,
    mgr: State<'_, Arc<ClientManager>>,
    workspace: State<'_, HelmWorkspace>,
) -> AppResult<HelmPreview> {
    let cli = runner(executable.as_deref())?;
    let target = target(&cid, namespace.clone(), &mgr).await?;
    let plan = cli.preview(&target, request).await?;
    Ok(keep_plan(&workspace, cid, namespace, plan).await)
}

pub(crate) async fn keep_plan(workspace: &HelmWorkspace, cid: String, namespace: String, plan: ReleasePlan) -> HelmPreview {
    let id = workspace.ticket.fetch_add(1, Ordering::Relaxed);
    let manifest = plan.preview.clone();
    *workspace.plan.lock().await = Some(PendingPlan {
        cid,
        namespace,
        id,
        plan,
    });
    HelmPreview { id, manifest }
}

#[tauri::command]
pub async fn helm_release_apply(
    cid: String,
    id: u64,
    mgr: State<'_, Arc<ClientManager>>,
    workspace: State<'_, HelmWorkspace>,
) -> AppResult<ReleaseRevision> {
    let _guard = workspace.apply.lock().await;
    let pending = {
        let mut slot = workspace.plan.lock().await;
        if !slot
            .as_ref()
            .is_some_and(|plan| plan.id == id && plan.cid == cid)
        {
            return Err(AppError::Operation {
                code: ErrorCode::Conflict,
                message: "This Helm preview expired or belongs to a different cluster.".into(),
            });
        }
        slot.take().expect("matching plan in slot")
    };
    let target = target(&cid, pending.namespace, &mgr).await?;
    pending.plan.apply(target).await
}

#[tauri::command]
pub async fn helm_release_discard(id: u64, workspace: State<'_, HelmWorkspace>) -> AppResult<()> {
    let mut slot = workspace.plan.lock().await;
    if slot.as_ref().is_some_and(|plan| plan.id == id) {
        *slot = None;
    }
    Ok(())
}
