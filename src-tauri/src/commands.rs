//! Tauri commands invoked by the frontend. These are the only entry points from
//! the webview into Kubernetes. Live data (tables, metrics, status, logs) is
//! pushed back via events (see kube::events); these commands cover the one-shot
//! request/response operations plus starting/stopping log streams.

use crate::crash_reporting;
use crate::diagnostics;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::kube::client::{self, ClusterInfo, ContextInfo};
use crate::logging;
use crate::kube::manager::{ForwardDto, ShellSession};
use crate::kube::objects::{self, dynamic_api, require_client};
use crate::kube::session;
use crate::kube::{
    batch, drain, exec, exporter, helm, logs, metrics, mutations, nodeshell, nodestats,
    overview, portforward, promql, properties, resource_events, restart, terminal, topology, watchers, yaml,
    ClientManager,
};
use k7s_core::prefs::Prefs;
use tokio::sync::mpsc;
use k8s_openapi::api::authorization::v1::{
    ResourceAttributes, SelfSubjectAccessReview, SelfSubjectAccessReviewSpec,
};
use k8s_openapi::api::core::v1::{Pod, Service};
use k8s_openapi::api::networking::v1::NetworkPolicy;
use k8s_openapi::api::policy::v1::PodDisruptionBudget;
use kube::api::{
    Api, DeleteParams, ListParams, ObjectMeta, Patch, PatchParams, PostParams,
};
use kube::ResourceExt;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tauri::State;

/// Monotonic counter for generating unique log-stream ids.
static STREAM_SEQ: AtomicU64 = AtomicU64::new(1);

/// Read persisted prefs, or defaults when absent/unreadable.
///
/// The backend reads the same prefs file the frontend writes rather than having
/// settings passed in per call: there's then exactly one copy of the truth, and
/// no way for a command to be invoked with settings that disagree with what the
/// user last saved. `pub(crate)` so `run()` can apply the log level and crash
/// consent at boot (B73).
pub(crate) fn read_prefs(app: &tauri::AppHandle) -> Prefs {
    prefs_path(app)
        .ok()
        .and_then(|path| Prefs::load(&path))
        .unwrap_or_default()
}

/// Poll intervals from prefs, clamped to the same bounds the settings panel
/// enforces — a hand-edited prefs.json shouldn't be able to hammer the API server.
fn poll_intervals(app: &tauri::AppHandle) -> metrics::PollIntervals {
    read_prefs(app).poll_intervals()
}

/// Path to the prefs file under the app config dir (created on demand).
fn prefs_path(app: &tauri::AppHandle) -> AppResult<std::path::PathBuf> {
    use tauri::Manager;
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| AppError::Other(format!("no config dir: {e}")))?;
    Ok(dir.join("prefs.json"))
}

/// Load persisted preferences, or None if absent/unreadable.
#[tauri::command]
pub fn load_prefs(app: tauri::AppHandle) -> Option<Prefs> {
    Prefs::load(&prefs_path(&app).ok()?)
}

/// Save preferences (best-effort; creates the config dir if needed).
///
/// The backend-visible fields are applied immediately (B73): the log level
/// reloads the tracing filter without a restart, and the crash-report consent +
/// endpoint arm or disarm the reporter. The rest is the frontend's business.
#[tauri::command]
pub fn save_prefs(app: tauri::AppHandle, prefs: serde_json::Map<String, serde_json::Value>) -> AppResult<()> {
    let prefs = Prefs::patch(&prefs_path(&app)?, prefs)?;

    if let Some(level) = &prefs.log_level {
        if logging::is_valid_level(level) {
            logging::set_level(level);
        }
    }
    crash_reporting::set_config(
        prefs.crash_reporting.unwrap_or(false),
        prefs.crash_report_endpoint.unwrap_or_default(),
    );
    Ok(())
}

/// List contexts for the cluster switcher: the default kubeconfig's plus any
/// imported ones (B17 — imports are restored on boot, so this must be merged or
/// they'd vanish on relaunch).
#[tauri::command]
pub async fn list_contexts(mgr: State<'_, Arc<ClientManager>>) -> AppResult<Vec<ContextInfo>> {
    Ok(session::list_contexts(&mgr).await)
}

/// Re-register kubeconfig files imported in a previous session (B17), returning
/// the paths that still parse.
///
/// Files that have moved or become unreadable are dropped rather than failing the
/// boot: the user deleting a kubeconfig shouldn't leave the app stuck on an error
/// about it. The caller persists the returned list, which prunes them for good.
#[tauri::command]
pub async fn restore_imports(
    paths: Vec<String>,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<Vec<String>> {
    Ok(session::restore_imports(&mgr, paths).await)
}

/// The default kubeconfig path (kubectl's), used to pre-point the import dialog.
#[tauri::command]
pub fn default_kubeconfig_path() -> String {
    client::default_kubeconfig_path()
}

/// Import contexts from a kubeconfig file at `path`. Records each context's source
/// file so it can be connected to later, and returns the merged switcher list
/// (default kubeconfig contexts + all imported ones, de-duplicated by name).
#[tauri::command]
pub async fn import_kubeconfig(
    path: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<Vec<ContextInfo>> {
    session::import_kubeconfig(&mgr, &path).await
}

/// Standalone kubeconfig YAML for one context (M9 QR handoff).
///
/// Same winner as the switcher: a name that exists in the default kubeconfig
/// is read from there, not from an imported file of the same name.
#[tauri::command]
pub async fn export_context_kubeconfig(
    context: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<String> {
    single_context_yaml(&context, &mgr).await
}

/// A single-context kubeconfig (only the named context's cluster/user) as YAML —
/// the QR feature's payload (M9) and the body of a terminal's temp KUBECONFIG
/// (B82). Shared so both write paths resolve the source file the same way.
pub(crate) use crate::kube::session::single_context_yaml;

/// Connect to a context: tear down any previous connection, build a client, probe
/// the version, then start all watchers and the metric/status pollers.
#[tauri::command]
pub async fn connect(
    app: tauri::AppHandle,
    context: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<ClusterInfo> {
    let manager: Arc<ClientManager> = (*mgr).clone();
    // Poll intervals come from the user's settings (B23). Read at connect, so a
    // change takes effect on the next connection rather than restarting live
    // pollers for a value measured in seconds.
    session::connect(manager, &context, poll_intervals(&app)).await
}

/// Cluster-wide allocatable capacity for the Overview dashboard (B79). The
/// frontend derives pod requests (from pod rows) and usage (from cluster-status
/// percentages); this supplies the absolute allocatable that is only read here.
#[tauri::command]
pub async fn cluster_overview(cid: String, mgr: State<'_, Arc<ClientManager>>) -> AppResult<overview::ClusterOverview> {
    let client = require_client(&mgr, &cid).await?;
    overview::cluster_overview(client).await.map_err(AppError::from)
}

/// Tear down one cluster's connection: its watchers, pollers, streams and
/// forwards. Other connected clusters are untouched (B76).
#[tauri::command]
pub async fn disconnect(cid: String, mgr: State<'_, Arc<ClientManager>>) -> AppResult<()> {
    mgr.disconnect(&cid).await;
    Ok(())
}

/// Re-probe a cluster's reachability now and re-arm its watchers (B74-L),
/// without dropping retained rows or UI state. A stale cluster comes back the
/// moment its API answers; a forbidden kind stays forbidden until RBAC changes.
/// The watchers' own backoff does the actual re-sync — this is the user-facing
/// "try again" that gives immediate feedback on the retained rows.
#[tauri::command]
pub async fn retry_cluster(cid: String, mgr: State<'_, Arc<ClientManager>>) -> AppResult<()> {
    let manager: Arc<ClientManager> = (*mgr).clone();
    let client = require_client(&mgr, &cid).await?;

    // Build on the cached status so metrics/readiness survive the retry; only
    // the reachability fields change.
    let mut payload = manager.last_status(&cid).await.unwrap_or_else(metrics::ClusterStatusPayload::default);
    let start = std::time::Instant::now();
    match client.apiserver_version().await {
        Ok(info) => {
            payload.connected = true;
            payload.version = info.git_version;
            payload.stale = false;
            payload.last_seen_ms = now_ms();
            payload.error = None;
        }
        Err(e) => {
            payload.connected = false;
            payload.stale = true;
            payload.error = Some(AppError::envelope_for_code(ErrorCode::Unreachable, e.to_string(), None));
        }
    }
    payload.api_latency_ms = start.elapsed().as_millis() as u64;

    // Retained rows re-emit first, then the updated status wins (refresh would
    // otherwise replay the cached pre-retry status).
    manager.refresh(&cid).await;
    manager.emit_status(&cid, payload).await;
    manager.reset_all_watchers(&cid).await;
    Ok(())
}

/// Retry one kind's watcher (B74-L): reset its health to `Starting` and re-emit
/// its retained rows. Custom (CRD-backed) kinds are aborted and respawned so a
/// genuinely stopped watcher actually restarts; built-ins rely on their own
/// backoff. Retained rows are never dropped.
#[tauri::command]
pub async fn retry_kind(cid: String, kind: String, mgr: State<'_, Arc<ClientManager>>) -> AppResult<()> {
    let manager: Arc<ClientManager> = (*mgr).clone();
    // Custom kinds restart their watcher outright (it may have stopped entirely).
    if kind.contains('/') {
        if let Some(ck) = manager.custom_kind(&cid, &kind).await {
            manager.remove_custom_watcher(&cid, &kind).await;
            if let Some(client) = manager.client(&cid).await {
                watchers::spawn_custom(&manager, &cid, client, &ck).await;
            }
        }
    }
    manager.reset_watcher(&cid, &kind).await;
    manager.reemit_kind(&cid, &kind).await;
    Ok(())
}

/// Current unix time in milliseconds (retry's `last_seen`).
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}




/// Fetch an object's YAML for the detail panel (any kind). Strips
/// `metadata.managedFields`; Secret values are redacted (see below).
#[tauri::command]
pub async fn get_yaml(cid: String, 
    kind: String,
    namespace: String,
    name: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<String> {
    objects::get_yaml(&mgr, &cid, &kind, &namespace, &name).await
}

/// Compare the live object to its last-applied configuration (B54).
#[tauri::command]
pub async fn get_diff(
    cid: String,
    kind: String,
    namespace: String,
    name: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<yaml::DiffPayload> {
    yaml::get_diff(&mgr, mutations::Target { cid: &cid, kind: &kind, namespace: &namespace, name: &name, uid: None }).await
}

/// Copy one Secret value to the system clipboard (B37). The value is decoded and
/// written entirely in Rust — it never crosses into the webview, so the UI only
/// ever learns that the copy succeeded, not what it copied.
#[tauri::command]
pub async fn copy_secret_value(cid: String, 
    namespace: String,
    name: String,
    key: String,
    app: tauri::AppHandle,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    let value = objects::read_secret_value(&mgr, mutations::Target {
        cid: &cid, kind: "secrets", namespace: &namespace, name: &name, uid: None,
    }, &key).await?;
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard()
        .write_text(value)
        .map_err(|e| AppError::Other(format!("clipboard write failed: {e}")))?;
    Ok(())
}

/// Show a native notification with the resource to open on activation (B50).
#[tauri::command]
pub async fn notify_problem(
    cid: String,
    kind: String,
    namespace: String,
    name: String,
    reason: String,
    app: tauri::AppHandle,
) -> AppResult<()> {
    let namespace = (!namespace.is_empty()).then_some(namespace);
    crate::notifications::show(&app, crate::notifications::ProblemTarget { cid, kind, namespace, name }, reason);
    Ok(())
}

/// Store edited YAML while preserving the edit's resource version.
#[tauri::command]
pub async fn apply_yaml(
    cid: String,
    kind: String,
    namespace: String,
    name: String,
    yaml: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    let target = mutations::Target { cid: &cid, kind: &kind, namespace: &namespace, name: &name, uid: None };
    crate::kube::yaml::apply(&mgr, target, &yaml).await
}

/// Preview an edit with the API server's dry-run admission (B36).
#[tauri::command]
pub async fn dry_run_yaml(
    cid: String,
    kind: String,
    namespace: String,
    name: String,
    yaml: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<yaml::YamlDiff> {
    let target = mutations::Target { cid: &cid, kind: &kind, namespace: &namespace, name: &name, uid: None };
    crate::kube::yaml::dry_run(&mgr, target, &yaml).await
}

/// Create an object from pasted YAML (B36). The manifest's apiVersion/kind
/// select the resource (built-in, or a discovered CRD by group+kind);
/// metadata.namespace — or the supplied namespace — places it. With
/// `dry_run`, nothing is written: the server returns the object as it would
/// store it (defaulting + admission applied), which is the preview.
#[tauri::command]
pub async fn create_resource(
    yaml: String,
    namespace: String,
    dry_run: bool,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<yaml::CreateOutcome> {
    crate::kube::yaml::create(&mgr, &cid, &yaml, &namespace, dry_run).await
}

/// Delete a resource of any kind. The frontend confirms first; API errors are
/// returned verbatim.
#[tauri::command]
pub async fn delete_resource(cid: String, 
    kind: String,
    namespace: String,
    name: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    mutations::apply(
        (*mgr).clone(),
        mutations::Target { cid: &cid, kind: &kind, namespace: &namespace, name: &name, uid: None },
        mutations::Action::Delete,
    )
    .await
}

/// Scale a Deployment/StatefulSet by patching `spec.replicas`.
#[tauri::command]
pub async fn scale_resource(cid: String, 
    kind: String,
    namespace: String,
    name: String,
    replicas: i32,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    mutations::apply(
        (*mgr).clone(),
        mutations::Target { cid: &cid, kind: &kind, namespace: &namespace, name: &name, uid: None },
        mutations::Action::Scale(replicas),
    )
    .await
}

/// Cordon or uncordon a node by patching `spec.unschedulable`.
#[tauri::command]
pub async fn set_cordon(
    name: String,
    unschedulable: bool,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<()> {
    mutations::apply(
        (*mgr).clone(),
        mutations::Target { cid: &cid, kind: "nodes", namespace: "", name: &name, uid: None },
        mutations::Action::Cordon(unschedulable),
    )
    .await
}

/// Restart a pod (B34) by deleting it so its controller recreates a fresh one.
///
/// Refuses a pod with no controlling owner: deleting *that* would just remove it,
/// which is a delete, not a restart. The check happens here, where we have the
/// full object, rather than trusting the frontend to have hidden the action.
#[tauri::command]
pub async fn restart_pod(cid: String, 
    namespace: String,
    name: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    mutations::apply(
        (*mgr).clone(),
        mutations::Target { cid: &cid, kind: "pods", namespace: &namespace, name: &name, uid: None },
        mutations::Action::Restart,
    )
    .await
}

/// Rollout-restart a Deployment/StatefulSet/DaemonSet (B34) the way `kubectl
/// rollout restart` does: patch the pod template's `restartedAt` annotation to
/// now, which the controller rolls through its normal update strategy.
#[tauri::command]
pub async fn restart_rollout(cid: String, 
    kind: String,
    namespace: String,
    name: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    mutations::apply(
        (*mgr).clone(),
        mutations::Target { cid: &cid, kind: &kind, namespace: &namespace, name: &name, uid: None },
        mutations::Action::Restart,
    )
    .await
}

/// Undo a Deployment rollout (B34b): copy the ReplicaSet at `revision`'s pod
/// template back onto the Deployment, so the controller rolls to that revision's
/// pods again. The safety net restart (B34) never had.
///
/// The target ReplicaSet is found the same way the properties panel lists them —
/// owned by uid, resolved by the `deployment.kubernetes.io/revision` annotation —
/// and the copy replaces `spec.template`, including fields absent from the old template.
#[tauri::command]
pub async fn undo_rollout(cid: String, 
    namespace: String,
    name: String,
    revision: i64,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<i64> {
    let client = require_client(&mgr, &cid).await?;
    restart::undo_rollout(client, &namespace, &name, revision, None).await
}

/// Roll a Helm release back to an earlier revision (B81 Phase 1): apply that
/// revision's stored manifest, mark the current one superseded, and write a new
/// revision Secret the way `helm rollback` does — so `helm history` shows it.
/// Resolves to the new revision.
#[tauri::command]
pub async fn rollback_release(
    namespace: String,
    name: String,
    revision: i64,
    cid: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<i64> {
    let client = require_client(&mgr, &cid).await?;
    helm::rollback(client, &namespace, &name, revision).await
}

/// Uninstall a Helm release (B81 Phase 1): delete the objects its manifest
/// installs and the release's revision Secrets.
#[tauri::command]
pub async fn uninstall_release(
    namespace: String,
    name: String,
    cid: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<helm::UninstallOutcome> {
    let client = require_client(&mgr, &cid).await?;
    helm::uninstall(client, &namespace, &name).await
}

/// Suspend or resume a CronJob by patching `spec.suspend` (B47).
#[tauri::command]
pub async fn set_cronjob_suspend(cid: String, 
    namespace: String,
    name: String,
    suspended: bool,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    mutations::apply((*mgr).clone(), mutations::Target {
        cid: &cid, kind: "cronjobs", namespace: &namespace, name: &name, uid: None,
    }, mutations::Action::SuspendCronJob(suspended)).await
}

/// Run a CronJob's jobTemplate now (B47): create a Job from it, the exact
/// mechanic of `kubectl create job --from=cronjob/x`. The Job is owned by
/// nothing, so it can be deleted on its own. Returns the new Job's name.
#[tauri::command]
pub async fn run_cronjob(cid: String, 
    namespace: String,
    name: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<String> {
    let client = require_client(&mgr, &cid).await?;
    batch::run_cronjob(client, &namespace, &name, None).await
}

/// Retry a failed Job (B47). Create a fresh, unowned Job from its spec before
/// deleting the failed Job, preserving it if creation fails. Refuses a
/// Job that hasn't failed. Returns the new Job's name.
#[tauri::command]
pub async fn retry_job(cid: String, 
    namespace: String,
    name: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<String> {
    let client = require_client(&mgr, &cid).await?;
    batch::retry_job(client, &namespace, &name, None).await
}

/// Start watching a custom (CRD-backed) kind (B15), if it isn't already watched.
///
/// Called when the user opens a custom kind. Watching is lazy and reference-free:
/// a cluster can define hundreds of CRDs, and watching them all on connect would
/// open a stream per CRD for data nobody is looking at.
#[tauri::command]
pub async fn watch_custom_kind(kind: String, cid: String, mgr: State<'_, Arc<ClientManager>>) -> AppResult<()> {
    let manager: Arc<ClientManager> = (*mgr).clone();
    // Already open — nothing to do (navigating back to a kind is common).
    if manager.has_custom_watcher(&cid, &kind).await {
        return Ok(());
    }
    let client = require_client(&mgr, &cid).await?;
    let ck = manager
        .custom_kind(&cid, &kind)
        .await
        .ok_or_else(|| AppError::Other(format!("unknown custom kind: {kind}")))?;
    watchers::spawn_custom(&manager, &cid, client, &ck).await;
    Ok(())
}

/// Stop watching a custom kind (B15). Idempotent: unknown ids are a no-op, so the
/// frontend can call this unconditionally when navigating away.
#[tauri::command]
pub async fn unwatch_custom_kind(kind: String, cid: String, mgr: State<'_, Arc<ClientManager>>) -> AppResult<()> {
    if !k7s_core::kube::gitops::is_controller(&kind) {
        mgr.remove_custom_watcher(&cid, &kind).await;
    }
    Ok(())
}

/// Drain a node (B20): cordon it, then evict its pods in the background.
///
/// Cordoning happens inline so an RBAC/not-found failure surfaces as a rejected
/// command rather than a silent no-op. The eviction pass then runs as a
/// connection-scoped task reporting via [`kube::events::DRAIN_PROGRESS`] — it can
/// take minutes, so blocking the command on it would freeze the UI.
#[tauri::command]
pub async fn drain_node(name: String, cid: String, mgr: State<'_, Arc<ClientManager>>) -> AppResult<()> {
    mutations::apply(
        (*mgr).clone(),
        mutations::Target { cid: &cid, kind: "nodes", namespace: "", name: &name, uid: None },
        mutations::Action::Drain,
    )
    .await
}

/// Preview what draining a node would touch (B61/B80): its evictable pods and
/// the PDBs whose disruption math constrains them — shown *before* the user
/// confirms, so a drain that would stall on a PDB is visible in advance.
#[tauri::command]
pub async fn drain_preview(
    name: String,
    cid: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<drain::DrainPreview> {
    let client = require_client(&mgr, &cid).await?;
    drain::preview(client, &name).await
}

/// Backfill a node's charts from Prometheus (B38), or an empty list when the
/// cluster has no Prometheus we recognise.
///
/// Empty is a normal answer, not an error: B27's live scraper is the source of
/// truth and works without any of this, so a cluster with no Prometheus (or one
/// whose scrape targets have drifted) simply opens the charts empty and fills
/// them as it goes, exactly as before.
#[tauri::command]
pub async fn node_history(
    node: String,
    source: Option<String>,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<Vec<exporter::NodeSample>> {
    let client = require_client(&mgr, &cid).await?;
    let Some(svc) = promql::select_source(&client, source.as_deref()).await? else {
        return Ok(Vec::new());
    };
    let now = chrono::Utc::now().timestamp();
    // An hour at 30s is 120 points — enough to open with a populated chart
    // without crowding out the live samples that follow (the series is capped).
    promql::node_history(&client, &svc, &node, now, 3600, 30).await
}

/// Backfill a pod's CPU/MEM history for the detail-header sparklines (B44),
/// or empty when the cluster has no Prometheus we recognise.
///
/// Empty is a normal answer, not an error: a cluster without Prometheus renders
/// the panel exactly as before, and nothing surfaces as a failure. Two range
/// queries max — one per sparkline — fired when the pod is opened.
#[tauri::command]
pub async fn pod_history(
    namespace: String,
    pod: String,
    source: Option<String>,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<Vec<promql::PodPoint>> {
    let client = require_client(&mgr, &cid).await?;
    promql::pod_sparkline(&client, source.as_deref(), &namespace, &pod).await
}

/// Start scraping a node's node-exporter for plots (B27), if not already running.
///
/// Called when a node's Metrics tab opens. Lazy for the same reason CRD watchers
/// are: each scrape moves a few hundred KB and holds a port-forward, which is not
/// something to run for every node in the background.
#[tauri::command]
pub async fn watch_node_stats(
    app: tauri::AppHandle,
    node: String,
    cid: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    let manager: Arc<ClientManager> = (*mgr).clone();
    if manager.has_node_scraper(&cid, &node).await {
        return Ok(());
    }
    let client = require_client(&mgr, &cid).await?;
    // Reuses the metrics poll interval from settings (B23): it's the same question
    // ("how often should we ask the cluster how it's doing"), so it would be odd
    // for the plots to march to a different drum than the table's CPU column.
    let every = poll_intervals(&app).metrics;
    let events = manager.events();
    let n = node.clone();
    let cid_task = cid.clone();
    let task = tokio::spawn(async move {
        nodestats::run_node_stats(client, events, cid_task, n, every).await;
    });
    manager.add_node_scraper(cid, node, task).await;
    Ok(())
}

/// Stop scraping a node (B27). Idempotent, so the frontend can call it
/// unconditionally when the tab closes; drops the port-forward with it.
#[tauri::command]
pub async fn unwatch_node_stats(node: String, cid: String, mgr: State<'_, Arc<ClientManager>>) -> AppResult<()> {
    mgr.remove_node_scraper(&cid, &node).await;
    Ok(())
}

/// Gather an object's properties as a generic section document (B13, B18).
/// Errors for kinds with no gatherer — the frontend only offers the tab for the
/// kinds that have one.
#[tauri::command]
pub async fn get_properties(cid: String, 
    kind: String,
    namespace: String,
    name: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<properties::Properties> {
    let client = require_client(&mgr, &cid).await?;
    if kind == "pods" {
        return properties::gather_pod(client, &namespace, &name, Some((&mgr, &cid))).await;
    }
    if k7s_core::kube::gateway::is_gateway_kind(&kind) {
        let catalog = mgr.custom_catalog(&cid).await;
        let definition = catalog.iter().find(|entry| entry.id == kind)
            .ok_or_else(|| AppError::NotFound(format!("{kind} is unsupported on this cluster")))?;
        let api = dynamic_api(client.clone(), &kind, &namespace, &cid, &mgr).await?;
        let object = api.get(&name).await?;
        return Ok(k7s_core::kube::gateway::properties(&client, &catalog, definition, &object).await);
    }
    if kind == properties::VPA_KIND {
        let api = dynamic_api(client.clone(), &kind, &namespace, &cid, &mgr).await?;
        let vpa = api.get(&name).await?;
        return Ok(properties::gather_vpa(client, &namespace, &vpa).await);
    }
    if k7s_core::kube::discovery::ADMISSION_POLICIES.iter().any(|(plural, _)| *plural == kind) {
        return properties::gather_admission(client, &kind, &name, &cid, &mgr).await;
    }
    properties::gather(client, &kind, &namespace, &name).await
}

/// The ownership/reference graph around a resource (B55).
#[tauri::command]
pub async fn get_topology(
    kind: String,
    namespace: String,
    name: String,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<topology::Topology> {
    topology::get_topology(&mgr, &cid, &kind, &namespace, &name).await
}

/// List events for an object, newest first, field-selected by involvedObject.
#[tauri::command]
pub async fn get_events(
    kind: Option<String>,
    namespace: String,
    name: String,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<Vec<resource_events::EventItem>> {
    resource_events::list(&mgr, mutations::Target {
        cid: &cid, kind: kind.as_deref().unwrap_or_default(), namespace: &namespace, name: &name, uid: None,
    }).await
}

/// Start following a container's logs; returns the new stream id.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn start_log_stream(
    namespace: String,
    pod: String,
    container: String,
    tail: Option<i64>,
    since_time: Option<String>,
    since_seconds: Option<i64>,
    previous: bool,
    stream_id: Option<String>,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<String> {
    let client = require_client(&mgr, &cid).await?;
    let manager: Arc<ClientManager> = (*mgr).clone();

    // Unique id per stream (pod name + sequence).
    let stream_id = log_stream_id(stream_id, &pod)?;
    let app = manager.events();

    let opts = logs::LogStreamOptions { tail, since_time, since_seconds, previous };
    let id_for_task = stream_id.clone();
    let cid_task = cid.clone();
    let handle = tokio::spawn(async move {
        logs::run_log_stream(client, app, cid_task, id_for_task, namespace, pod, container, opts).await;
    });
    manager.add_log(cid, stream_id.clone(), handle).await;
    Ok(stream_id)
}

/// Write a pod's full logs to `path` (B29).
///
/// Deliberately not "save what's on screen": the view holds a ring buffer of the
/// last few hundred lines, and the reason you're exporting is usually that you
/// want the part that scrolled away. This re-reads with no tail cap.
///
/// The backend writes the file itself rather than handing the text back for the
/// frontend to save — a container's whole log can be tens of megabytes, and
/// there's no reason to move that through the IPC bridge and into the webview's
/// heap just to write it straight back out to disk.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn export_logs(cid: String, 
    namespace: String,
    pod: String,
    container: String,
    since_seconds: Option<i64>,
    previous: bool,
    path: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<usize> {
    let client = require_client(&mgr, &cid).await?;
    let out = logs::export_pod_text(client, &namespace, &pod, &container, since_seconds, previous).await?;
    let lines = out.lines().count();
    std::fs::write(&path, out).map_err(|e| AppError::Other(format!("could not write {path}: {e}")))?;
    Ok(lines)
}

/// Write a frontend-built CSV document (B87) to a path the user picked in the
/// native save dialog. The content originates in the webview (the filtered table
/// result), so the backend only does the disk write and reports the line count.
#[tauri::command]
pub fn export_csv(path: String, content: String) -> AppResult<usize> {
    let lines = content.lines().count();
    std::fs::write(&path, content).map_err(|e| AppError::Other(format!("could not write {path}: {e}")))?;
    Ok(lines)
}

/// Ask the API server whether the current identity may perform `verb` on
/// `resource` in `namespace` (SelfSubjectAccessReview, B88). Used to disable
/// forbidden actions before the user clicks. The review's own error denies.
#[tauri::command]
pub async fn subject_access_review(
    cid: String,
    verb: String,
    resource: String,
    namespace: Option<String>,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<bool> {
    let client = require_client(&mgr, &cid).await?;
    let ssar = SelfSubjectAccessReview {
        spec: SelfSubjectAccessReviewSpec {
            resource_attributes: Some(ResourceAttributes {
                verb: Some(verb),
                namespace,
                resource: Some(resource),
                ..Default::default()
            }),
            ..Default::default()
        },
        ..Default::default()
    };
    let api: Api<SelfSubjectAccessReview> = Api::all(client);
    match api.create(&PostParams::default(), &ssar).await {
        Ok(created) => Ok(created.status.map(|s| s.allowed).unwrap_or(false)),
        // The review itself was refused (403) or the resource is unknown — deny.
        Err(_) => Ok(false),
    }
}

/// Apply a focused metadata change (B88, v5 B62): add/remove label and annotation
/// entries via RFC 6902 JSON Patch — not a full object PUT — so the object's
/// resourceVersion and unrelated fields are untouched. Refuses Helm-managed
/// metadata (the object carries `app.kubernetes.io/managed-by: Helm`, or managed
/// fields owned by manager "helm").
#[tauri::command]
pub async fn patch_metadata(
    cid: String,
    kind: String,
    namespace: Option<String>,
    name: String,
    labels: Option<serde_json::Value>,
    annotations: Option<serde_json::Value>,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    let client = require_client(&mgr, &cid).await?;
    let api = dynamic_api(client, &kind, namespace.as_deref().unwrap_or(""), &cid, &mgr).await?;

    // Helm guard: metadata owned by Helm is changed through Helm, not here.
    let obj = api.get(&name).await.map_err(AppError::from)?;
    if helm_owns_metadata(&obj.metadata) {
        return Err(AppError::HelmManaged);
    }

    let mut ops: Vec<json_patch::PatchOperation> = Vec::new();
    collect_metadata_ops(&mut ops, "/metadata/labels", labels.as_ref());
    collect_metadata_ops(&mut ops, "/metadata/annotations", annotations.as_ref());
    if ops.is_empty() {
        return Ok(());
    }

    api.patch(&name, &PatchParams::default(), &Patch::Json::<()>(json_patch::Patch(ops)))
        .await
        .map_err(AppError::from)?;
    Ok(())
}

fn helm_owns_metadata(meta: &ObjectMeta) -> bool {
    let managed_by_helm = meta.labels.as_ref()
        .and_then(|labels| labels.get("app.kubernetes.io/managed-by"))
        .map(String::as_str)
        == Some("Helm");
    let helm_release = meta.annotations.as_ref().is_some_and(|annotations| {
        annotations.contains_key("meta.helm.sh/release-name")
            && annotations.contains_key("meta.helm.sh/release-namespace")
    });
    let helm_managed_field = meta.managed_fields.iter().flatten().any(|field| {
        field.manager.as_deref() == Some("helm") && field.operation.as_deref() == Some("Apply")
    });
    managed_by_helm || helm_release || helm_managed_field
}

fn collect_metadata_ops(
    ops: &mut Vec<json_patch::PatchOperation>,
    root: &str,
    patch: Option<&serde_json::Value>,
) {
    let Some(patch) = patch else { return };
    if let Some(add) = patch.get("add").and_then(|a| a.as_object()) {
        for (key, value) in add {
            ops.push(json_patch::PatchOperation::Add(json_patch::AddOperation {
                path: pointer(format!("{root}/{}", escape_json_pointer_key(key))),
                value: value.clone(),
            }));
        }
    }
    if let Some(remove) = patch.get("remove").and_then(|r| r.as_array()) {
        for key in remove {
            if let Some(key) = key.as_str() {
                ops.push(json_patch::PatchOperation::Remove(json_patch::RemoveOperation {
                    path: pointer(format!("{root}/{}", escape_json_pointer_key(key))),
                }));
            }
        }
    }
}

/// Build an RFC 6901 PointerBuf from a pointer string (json-patch v4's path type).
/// The string is always a valid pointer (keys are escaped), so parse cannot fail.
fn pointer(p: String) -> json_patch::jsonptr::PointerBuf {
    json_patch::jsonptr::PointerBuf::parse(&p).expect("metadata patch path is a valid pointer")
}

/// RFC 6902 reference-token escaping for keys that contain `/` or `~`
/// (e.g. `k8s.io/owner`).
fn escape_json_pointer_key(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// The dependents that would stop selecting the pod if `label_key` were removed
/// (B88): Services/PDBs/NetworkPolicies whose selectors contain the key and
/// currently match.
#[derive(serde::Serialize)]
pub struct LabelDependencies {
    pub services: Vec<String>,
    pub pdbs: Vec<String>,
    pub network_policies: Vec<String>,
}

#[tauri::command]
pub async fn label_dependencies(
    cid: String,
    namespace: String,
    pod: String,
    label_key: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<LabelDependencies> {
    let client = require_client(&mgr, &cid).await?;
    let pods: Api<Pod> = Api::namespaced(client.clone(), &namespace);
    let p = pods.get(&pod).await.map_err(AppError::from)?;
    let labels = p.metadata.labels.clone().unwrap_or_default();
    if !labels.contains_key(&label_key) {
        return Ok(LabelDependencies { services: vec![], pdbs: vec![], network_policies: vec![] });
    }

    // A selector depends on the key when it names it and matches the pod today.
    let depends = |selector: &BTreeMap<String, String>| {
        selector.contains_key(&label_key)
            && selector.iter().all(|(k, v)| labels.get(k).map(|lv| lv == v).unwrap_or(false))
    };

    let mut services = Vec::new();
    let svcs: Api<Service> = Api::namespaced(client.clone(), &namespace);
    for s in svcs.list(&ListParams::default()).await?.items {
        if let Some(sel) = s.spec.as_ref().and_then(|sp| sp.selector.clone()) {
            if depends(&sel) {
                services.push(s.name_any());
            }
        }
    }

    let mut pdbs = Vec::new();
    let pdb_api: Api<PodDisruptionBudget> = Api::namespaced(client.clone(), &namespace);
    for pdb in pdb_api.list(&ListParams::default()).await?.items {
        if let Some(sel) = pdb.spec.as_ref().and_then(|sp| sp.selector.clone()) {
            if depends(&sel.match_labels.clone().unwrap_or_default()) {
                pdbs.push(pdb.name_any());
            }
        }
    }

    let mut network_policies = Vec::new();
    let np_api: Api<NetworkPolicy> = Api::namespaced(client.clone(), &namespace);
    for np in np_api.list(&ListParams::default()).await?.items {
        let selector = np.spec.as_ref()
            .and_then(|spec| spec.pod_selector.as_ref())
            .and_then(|selector| selector.match_labels.as_ref());
        if selector.is_some_and(depends) {
            network_policies.push(np.name_any());
        }
    }

    Ok(LabelDependencies { services, pdbs, network_policies })
}

/// Stop a log stream (idempotent). Called on pause and panel close.
#[tauri::command]
pub async fn stop_log_stream(
    stream_id: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    mgr.remove_log(&stream_id).await;
    Ok(())
}

/// Start following every pod of a workload (Deployment/StatefulSet/DaemonSet),
/// multiplexed into one stream id (B31). Resolves the workload's selector and
/// re-resolves the pod set on a slow tick, so scale-ups join and gone pods drop;
/// the bundle registers as a single manager entry, so one abort tears it all down.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn start_workload_logs(
    kind: String,
    namespace: String,
    name: String,
    tail: Option<i64>,
    since_time: Option<String>,
    since_seconds: Option<i64>,
    stream_id: Option<String>,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<String> {
    let client = require_client(&mgr, &cid).await?;
    let manager: Arc<ClientManager> = (*mgr).clone();

    // A distinct id namespace ("wl-") so a workload bundle can't collide with a
    // pod stream that happens to share the name.
    let stream_id = log_stream_id(stream_id, "wl")?;
    let app = manager.events();
    let opts = logs::LogStreamOptions { tail, since_time, since_seconds, previous: false };
    let id_for_task = stream_id.clone();
    let cid_task = cid.clone();
    let handle = tokio::spawn(async move {
        logs::run_workload_log_stream(client, app, cid_task, id_for_task, kind, namespace, name, opts).await;
    });
    manager.add_log(cid, stream_id.clone(), handle).await;
    Ok(stream_id)
}

fn log_stream_id(requested: Option<String>, prefix: &str) -> AppResult<String> {
    match requested {
        Some(id) if !id.is_empty() && id.len() <= 128
            && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')) => Ok(id),
        Some(_) => Err(AppError::Other("Invalid log stream identifier.".into())),
        None => Ok(format!("{prefix}-{}", STREAM_SEQ.fetch_add(1, Ordering::Relaxed))),
    }
}

/// Write the full logs of every pod a workload selects to `path` (B31), labelled
/// by pod and container — the save path for a workload stream.
#[tauri::command]
pub async fn export_workload_logs(cid: String, 
    kind: String,
    namespace: String,
    name: String,
    since_seconds: Option<i64>,
    path: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<usize> {
    let client = require_client(&mgr, &cid).await?;
    let text = logs::export_workload_text(client, &kind, &namespace, &name, since_seconds).await?;
    let lines = text.lines().count();
    std::fs::write(&path, text).map_err(|e| AppError::Other(format!("could not write {path}: {e}")))?;
    Ok(lines)
}

// --------------------------------------------------------------------------
// Shell / exec (B4)
// --------------------------------------------------------------------------

/// Start an interactive shell in a pod container; returns the session id.
#[tauri::command]
pub async fn start_shell(
    app: tauri::AppHandle,
    namespace: String,
    pod: String,
    container: String,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<String> {
    let client = require_client(&mgr, &cid).await?;
    let manager: Arc<ClientManager> = (*mgr).clone();

    let id = format!("sh-{}-{}", pod, STREAM_SEQ.fetch_add(1, Ordering::Relaxed));
    let (input_tx, input_rx) = mpsc::channel::<Vec<u8>>(64);
    let (resize_tx, resize_rx) = mpsc::channel::<(u16, u16)>(8);
    let events = manager.events();
    // Read per-session, so changing the override applies to the next shell you
    // open rather than needing a reconnect (B23).
    let shell_override = read_prefs(&app).shell_command.unwrap_or_default();
    let id_for_task = id.clone();
    let cid_task = cid.clone();
    let task = tokio::spawn(async move {
        exec::run_shell(
            client,
            events,
            cid_task,
            id_for_task,
            namespace,
            pod,
            container,
            shell_override,
            input_rx,
            resize_rx,
        )
        .await;
    });

    manager
        .add_shell(cid, id.clone(), ShellSession { task, input_tx, resize_tx })
        .await;
    Ok(id)
}

// --------------------------------------------------------------------------
// Node debug shell (B53)
// --------------------------------------------------------------------------

/// What the frontend needs to drive and clean up a node shell session.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeShellInfo {
    pub stream_id: String,
    pub namespace: String,
    /// Surfaced in the UI so the pod is never invisible: if cleanup somehow fails,
    /// the user has the exact name to delete by hand.
    pub pod: String,
}

/// How long to wait for the debug pod before giving up and explaining why.
///
/// Generous, because the first run on a node pulls the image over whatever link
/// the node has. Bounded, because a NotReady node will never start it at all and
/// waiting forever just looks like a hang.
const NODE_SHELL_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

/// Wait for the debug pod to reach Running, or explain what it's stuck on.
async fn await_debug_pod(api: &Api<k8s_openapi::api::core::v1::Pod>, name: &str) -> AppResult<()> {
    let deadline = tokio::time::Instant::now() + NODE_SHELL_READY_TIMEOUT;
    let mut last = String::from("the pod was never observed");
    while tokio::time::Instant::now() < deadline {
        let pod = api.get(name).await?;
        let status = pod.status.unwrap_or_default();
        let phase = status.phase.clone().unwrap_or_default();
        if phase == "Running" {
            return Ok(());
        }
        // A container waiting reason (ImagePullBackOff, CreateContainerError) is far
        // more actionable than the phase, so prefer it when there is one.
        let waiting = status
            .container_statuses
            .as_ref()
            .and_then(|cs| cs.first())
            .and_then(|c| c.state.as_ref())
            .and_then(|s| s.waiting.as_ref())
            .map(|w| {
                (
                    w.reason.clone().unwrap_or_default(),
                    w.message.clone().unwrap_or_default(),
                )
            });
        last = nodeshell::pending_reason(&phase, waiting.as_ref().map(|(r, m)| (r.as_str(), m.as_str())));
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    }
    Err(AppError::Other(format!("timed out starting the debug pod: {last}")))
}

/// Delete a debug pod, best effort. Used by both the sweep and session teardown.
async fn delete_debug_pod(api: &Api<k8s_openapi::api::core::v1::Pod>, name: &str) {
    // Grace period 0: there is nothing to flush, and every second it lingers is a
    // second a privileged pod is still on the node.
    let dp = DeleteParams { grace_period_seconds: Some(0), ..Default::default() };
    if let Err(e) = api.delete(name, &dp).await {
        tracing::warn!("failed to delete debug pod {name}: {e}");
    }
}

/// Open a root shell on a node's host OS (B53).
///
/// This creates a privileged pod — see kube/nodeshell.rs for what that grants and
/// why each piece is needed. It is only ever called from an explicit user action.
#[tauri::command]
pub async fn start_node_shell(
    app: tauri::AppHandle,
    node: String,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<NodeShellInfo> {
    let client = require_client(&mgr, &cid).await?;
    let manager: Arc<ClientManager> = (*mgr).clone();
    let api: Api<k8s_openapi::api::core::v1::Pod> =
        Api::namespaced(client.clone(), nodeshell::DEBUG_NAMESPACE);

    // Sweep this node's leftovers first. A previous session that died without
    // cleaning up would otherwise collide on the name or, worse, quietly leave a
    // privileged pod running alongside the new one.
    if let Ok(old) = api
        .list(&ListParams::default().labels(&nodeshell::node_selector(&node)))
        .await
    {
        for pod in old.items {
            delete_debug_pod(&api, &pod.name_any()).await;
        }
    }

    let seq = STREAM_SEQ.fetch_add(1, Ordering::Relaxed);
    let pod_name = nodeshell::pod_name(&node, seq);
    let image = read_prefs(&app)
        .node_shell_image
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| nodeshell::DEFAULT_IMAGE.to_string());

    api.create(&PostParams::default(), &nodeshell::debug_pod_spec(&node, &image, &pod_name))
        .await?;

    // From here on the pod exists, so any failure must clean up after itself rather
    // than leave a privileged pod behind on the strength of an error return.
    if let Err(e) = await_debug_pod(&api, &pod_name).await {
        delete_debug_pod(&api, &pod_name).await;
        return Err(e);
    }

    let id = format!("nsh-{pod_name}");
    let events = manager.events();
    let (input_tx, input_rx) = mpsc::channel::<Vec<u8>>(64);
    let (resize_tx, resize_rx) = mpsc::channel::<(u16, u16)>(8);
    let id_for_task = id.clone();
    let pod_for_task = pod_name.clone();
    let cid_task = cid.clone();
    let task = tokio::spawn(async move {
        exec::run_argv(
            client,
            events,
            cid_task,
            id_for_task,
            nodeshell::DEBUG_NAMESPACE.to_string(),
            pod_for_task,
            "debug".to_string(),
            nodeshell::nsenter_cmd(),
            input_rx,
            resize_rx,
        )
        .await;
    });
    manager.add_shell(cid, id.clone(), ShellSession { task, input_tx, resize_tx }).await;
    Ok(NodeShellInfo {
        stream_id: id,
        namespace: nodeshell::DEBUG_NAMESPACE.to_string(),
        pod: pod_name,
    })
}

/// Stop a node shell and delete its pod (idempotent).
///
/// Deliberately separate from `stop_shell`: that only aborts the pump task, and an
/// aborted task cannot run async cleanup on the way out. Deleting here — outside
/// the task — is what makes teardown actually reliable. The pod's
/// `activeDeadlineSeconds` remains the backstop for the case where this never runs
/// at all.
#[tauri::command]
pub async fn stop_node_shell(cid: String, 
    stream_id: String,
    pod: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    mgr.remove_shell(&stream_id).await;
    if let Some(client) = mgr.client(&cid).await {
        let api: Api<k8s_openapi::api::core::v1::Pod> =
            Api::namespaced(client, nodeshell::DEBUG_NAMESPACE);
        delete_debug_pod(&api, &pod).await;
    }
    Ok(())
}

/// Send keystrokes to a shell session.
#[tauri::command]
pub async fn shell_input(
    stream_id: String,
    data: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    mgr.shell_input(&stream_id, data.into_bytes()).await;
    Ok(())
}

/// Resize a shell session's terminal.
#[tauri::command]
pub async fn shell_resize(
    stream_id: String,
    cols: u16,
    rows: u16,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    mgr.shell_resize(&stream_id, cols, rows).await;
    Ok(())
}

/// Stop a shell session (idempotent).
#[tauri::command]
pub async fn stop_shell(stream_id: String, mgr: State<'_, Arc<ClientManager>>) -> AppResult<()> {
    mgr.remove_shell(&stream_id).await;
    Ok(())
}

// --------------------------------------------------------------------------
// Local kubectl terminal (B82)
// --------------------------------------------------------------------------

/// Start a local kubectl terminal: spawn the user's shell on a pty with
/// `KUBECONFIG` pointed at a temp single-context file for the viewed cluster, so
/// `kubectl` targets it with zero setup (and a machine whose default context
/// differs doesn't matter — the temp file names the viewed cluster). Returns the
/// stream id; input/resize ride the same `shell_input`/`shell_resize` commands
/// as every other shell.
#[tauri::command]
pub async fn start_kubectl_terminal(
    app: tauri::AppHandle,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<String> {
    let manager: Arc<ClientManager> = (*mgr).clone();

    // Sweep first, then write: a crashed earlier session left a kubeconfig that
    // must not outlive this one (the nodeshell discipline).
    terminal::sweep_orphan_kubeconfigs();
    let yaml = single_context_yaml(&cid, &manager).await?;
    let kubeconfig_path = terminal::write_temp_kubeconfig(&yaml)?;
    let login_path = terminal::login_shell_path();

    let id = format!("term-{}", STREAM_SEQ.fetch_add(1, Ordering::Relaxed));
    let (input_tx, input_rx) = mpsc::channel::<Vec<u8>>(64);
    let (resize_tx, resize_rx) = mpsc::channel::<(u16, u16)>(8);
    let events = manager.events();
    let shell = terminal::default_shell_command(read_prefs(&app).shell_command.as_deref().unwrap_or(""));
    let id_for_task = id.clone();
    let cid_task = cid.clone();
    let path_for_task = kubeconfig_path.clone();
    let task = tokio::spawn(async move {
        terminal::run_terminal(events, cid_task, id_for_task, shell, path_for_task, login_path, input_rx, resize_rx).await;
    });

    manager
        .add_shell(cid.clone(), id.clone(), ShellSession { task, input_tx, resize_tx })
        .await;
    manager.add_terminal(cid, id.clone(), kubeconfig_path).await;
    Ok(id)
}

/// Stop a local kubectl terminal: abort the pty task and delete its temp
/// kubeconfig. Deliberately separate from `stop_shell` — an aborted task can't
/// run async cleanup, so the file delete happens here, outside the task (the
/// same reason `stop_node_shell` deletes its pod outside the task).
#[tauri::command]
pub async fn stop_kubectl_terminal(
    stream_id: String,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    mgr.remove_shell(&stream_id).await;
    if let Some(path) = mgr.take_terminal_path(&stream_id).await {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

// --------------------------------------------------------------------------
// Port-forwarding (B6, B16)
// --------------------------------------------------------------------------

/// Start forwarding a pod port to a local TCP port; returns the forward (with the
/// chosen local port). Errors if the pod doesn't exist or the listener can't bind.
#[tauri::command]
pub async fn start_port_forward(
    namespace: String,
    pod: String,
    remote_port: u16,
    local_port: Option<u16>,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<ForwardDto> {
    portforward::start((*mgr).clone(), cid, namespace, pod, false, remote_port, local_port).await
}

/// Start forwarding a *Service* port (B16): pick a Ready backing pod and resolve
/// the service port's targetPort, then forward to that pod exactly as above.
///
/// This is what `kubectl port-forward svc/x` does — Kubernetes has no service-level
/// forward — so the forward follows one pod and does not load-balance.
#[tauri::command]
pub async fn start_service_port_forward(
    namespace: String,
    service: String,
    remote_port: u16,
    local_port: Option<u16>,
    mgr: State<'_, Arc<ClientManager>>,
    cid: String,
) -> AppResult<ForwardDto> {
    portforward::start((*mgr).clone(), cid, namespace, service, true, remote_port, local_port).await
}

/// Stop a port-forward (idempotent).
#[tauri::command]
pub async fn stop_port_forward(id: String, mgr: State<'_, Arc<ClientManager>>) -> AppResult<()> {
    mgr.remove_forward(&id).await;
    Ok(())
}

/// List active port-forwards.
#[tauri::command]
pub async fn list_port_forwards(cid: String, mgr: State<'_, Arc<ClientManager>>) -> AppResult<Vec<ForwardDto>> {
    Ok(mgr.list_forwards(&cid).await)
}

/// Forward a frontend (React/window) error to the backend log and, when armed,
/// to crash reporting (B73). Never fails — the UI must not depend on it.
#[tauri::command]
pub fn log_frontend_error(source: String, message: String, stack: Option<String>) {
    let detail = format!("[{source}] {message}\n{}", stack.as_deref().unwrap_or(""));
    tracing::error!(target: "frontend", "frontend {source}: {detail}");
    crash_reporting::frontend_error(&source, &message, stack.as_deref());
}

/// Export the diagnostics bundle with the viewed cluster's watcher health.
#[tauri::command]
pub async fn export_diagnostics(
    app: tauri::AppHandle,
    path: String,
    cid: Option<String>,
    boundary_trace: Option<String>,
    mgr: State<'_, Arc<ClientManager>>,
) -> AppResult<()> {
    let health = match cid {
        Some(cid) => diagnostics::Health::capture(&mgr, &cid).await,
        None => diagnostics::Health::default(),
    };
    tauri::async_runtime::spawn_blocking(move || {
        diagnostics::export(&app, std::path::Path::new(&path), &health, boundary_trace.as_deref())
    })
    .await
    .map_err(|e| AppError::Other(format!("diagnostics export task: {e}")))?
}

// --------------------------------------------------------------------------
// helpers
// --------------------------------------------------------------------------


#[cfg(test)]
mod tests {
    use crate::kube::objects::secret_value;
    use k8s_openapi::api::core::v1::Secret;
    use serde_json::json;

    /// A text value in `data` (base64) decodes to its plaintext — the thing
    /// `kubectl get secret … | base64 -d` yields.
    #[test]
    fn data_text_value_decodes() {
        let s: Secret = serde_json::from_value(json!({
            "metadata": { "name": "creds", "namespace": "prod" },
            "data": { "password": "aHVudGVyMg==" }, // "hunter2"
        }))
        .unwrap();
        assert_eq!(secret_value(&s, "password").as_deref(), Some("hunter2"));
    }

    /// A binary value (a TLS key) stays in its base64 form — copying raw bytes to
    /// a text clipboard would be useless.
    #[test]
    fn binary_value_stays_base64() {
        let s: Secret = serde_json::from_value(json!({
            "metadata": { "name": "tls", "namespace": "prod" },
            "data": { "tls.key": "AP////8=" }, // 0x00ff ffff, not UTF-8 text
        }))
        .unwrap();
        assert_eq!(secret_value(&s, "tls.key").as_deref(), Some("AP////8="));
    }

    /// `stringData` values are already plain; an unknown key is None.
    #[test]
    fn string_data_is_plain_and_missing_key_is_none() {
        let s: Secret = serde_json::from_value(json!({
            "metadata": { "name": "creds", "namespace": "prod" },
            "stringData": { "username": "admin" },
        }))
        .unwrap();
        assert_eq!(secret_value(&s, "username").as_deref(), Some("admin"));
        assert_eq!(secret_value(&s, "nope"), None);
    }
}

#[cfg(test)]
mod metadata_patch_tests {
    use super::*;
    use kube::api::DynamicObject;

    #[test]
    fn escapes_rfc6901_reference_tokens() {
        // Only `~` and `/` are escaped; dots are literal pointer tokens.
        assert_eq!(escape_json_pointer_key("k8s.io/owner"), "k8s.io~1owner");
        assert_eq!(escape_json_pointer_key("a~b"), "a~0b");
        assert_eq!(escape_json_pointer_key("plain"), "plain");
    }

    #[test]
    fn builds_add_and_remove_ops() {
        let patch = serde_json::json!({
            "add": { "app": "web", "k8s.io/team": "platform" },
            "remove": ["old"]
        });
        let mut ops = Vec::new();
        collect_metadata_ops(&mut ops, "/metadata/labels", Some(&patch));
        assert_eq!(ops.len(), 3);
        // The key's slash is escaped in the pointer path; its dot is not.
        assert!(ops.iter().any(|op| matches!(
            op,
            json_patch::PatchOperation::Add(a)
                if a.path == "/metadata/labels/k8s.io~1team"
        )));
        assert!(ops.iter().any(|op| matches!(
            op,
            json_patch::PatchOperation::Remove(r) if r.path == "/metadata/labels/old"
        )));
    }

    #[test]
    fn detects_helm_managed_metadata() {
        let deployment = |metadata| -> DynamicObject {
            serde_json::from_value(serde_json::json!({
                "apiVersion": "apps/v1", "kind": "Deployment", "metadata": metadata,
            })).unwrap()
        };
        let labelled = deployment(serde_json::json!({
            "labels": { "app.kubernetes.io/managed-by": "Helm" }
        }));
        let annotated = deployment(serde_json::json!({
            "annotations": { "meta.helm.sh/release-name": "web", "meta.helm.sh/release-namespace": "prod" }
        }));
        let applied = deployment(serde_json::json!({
            "managedFields": [{ "manager": "helm", "operation": "Apply" }]
        }));
        let ordinary = deployment(serde_json::json!({
            "labels": { "app": "web" }
        }));
        assert!(helm_owns_metadata(&labelled.metadata));
        assert!(helm_owns_metadata(&annotated.metadata));
        assert!(helm_owns_metadata(&applied.metadata));
        assert!(!helm_owns_metadata(&ordinary.metadata));
    }
}
