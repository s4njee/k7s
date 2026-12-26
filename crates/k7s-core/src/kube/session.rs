//! Connecting to a cluster: the one sequence both front ends run.

use std::collections::HashSet;
use std::sync::Arc;

use crate::error::{AppError, AppResult};
use crate::kube::client::{self, ClusterInfo, ContextInfo};
use crate::kube::manager::ImportedContext;
use crate::kube::{discovery, metrics, watchers, Cid, ClientManager};

/// The context switcher lists default contexts before imported ones.
pub async fn list_contexts(manager: &ClientManager) -> Vec<ContextInfo> {
    let mut contexts = client::list_contexts().unwrap_or_default();
    let defaults: HashSet<_> = contexts
        .iter()
        .map(|context| context.name.clone())
        .collect();
    let mut imports: Vec<_> = manager
        .imports()
        .await
        .into_iter()
        .filter(|(name, _)| !defaults.contains(name))
        .map(|(name, imported)| ContextInfo {
            name,
            cluster: imported.cluster,
            current: false,
        })
        .collect();
    imports.sort_by(|first, second| first.name.cmp(&second.name));
    contexts.extend(imports);
    contexts
}

/// Registers contexts from a user-selected file in both front ends.
pub async fn import_kubeconfig(manager: &ClientManager, path: &str) -> AppResult<Vec<ContextInfo>> {
    let defaults = client::list_contexts()?
        .into_iter()
        .map(|context| context.name)
        .collect();
    register_import(manager, path, &defaults).await?;
    Ok(list_contexts(manager).await)
}

/// Restores parseable imports in their saved order and reports the paths that survived.
pub async fn restore_imports(manager: &ClientManager, paths: Vec<String>) -> Vec<String> {
    let defaults = client::list_contexts()
        .unwrap_or_default()
        .into_iter()
        .map(|context| context.name)
        .collect();
    let mut alive = Vec::new();
    for path in paths {
        match register_import(manager, &path, &defaults).await {
            Ok(()) => alive.push(path),
            Err(error) => tracing::warn!("dropping imported kubeconfig {path}: {error}"),
        }
    }
    alive
}

async fn register_import(
    manager: &ClientManager,
    path: &str,
    defaults: &HashSet<String>,
) -> AppResult<()> {
    let contexts = client::contexts_from_file(path)?;
    if contexts.is_empty() {
        return Err(AppError::Other(
            "The kubeconfig contains no contexts.".into(),
        ));
    }
    for context in contexts {
        if !defaults.contains(&context.name) {
            manager
                .add_import(
                    context.name,
                    ImportedContext {
                        path: path.to_owned(),
                        cluster: context.cluster,
                    },
                )
                .await;
        }
    }
    Ok(())
}

/// Export the exact context the client uses, including imported kubeconfigs.
pub async fn single_context_yaml(context: &str, manager: &ClientManager) -> AppResult<String> {
    let kubeconfig = match manager.import_path(context).await {
        Some(path) => kube::config::Kubeconfig::read_from(path)?,
        None => kube::config::Kubeconfig::read()?,
    };
    client::extract_context_yaml(&serde_yaml::to_string(&kubeconfig)?, context)
}

/// Connect `context`, or reuse its live connection.
///
/// A live connection is reused (B76): the manager re-emits its retained
/// snapshots on `{event}:{cid}` and the cached info comes back, which makes a
/// cluster switch instant. Other clusters are never touched.
///
/// A fresh connection builds the client (from an imported kubeconfig file when
/// the context came from one), starts a watcher per built-in kind and the
/// metrics/status pollers, and discovers CRD-backed kinds. Their watchers start
/// lazily when a kind is opened, so dozens of CRDs cost nothing up front.
pub async fn connect(
    manager: Arc<ClientManager>,
    context: &str,
    intervals: metrics::PollIntervals,
) -> AppResult<ClusterInfo> {
    let cid: Cid = context.to_string();

    if manager.is_connected(&cid).await {
        manager.refresh(&cid).await;
        return manager
            .info(&cid)
            .await
            .ok_or_else(|| crate::error::AppError::Other("connection state missing".into()));
    }

    let (kube_client, server) = match manager.import_path(context).await {
        Some(path) => client::build_client_from_file(&path, context).await?,
        None => client::build_client(context).await?,
    };
    let version = client::probe_version(&kube_client).await?;

    let watcher_count =
        watchers::spawn_all(manager.clone(), cid.clone(), kube_client.clone()).await;

    let (metrics_task, status_task) =
        metrics::spawn_pollers(manager.clone(), cid.clone(), kube_client.clone(), intervals);
    manager.push_task(cid.clone(), metrics_task).await;
    manager.push_task(cid.clone(), status_task).await;

    let custom = discovery::discover(&kube_client).await;
    manager.set_custom_kinds(&cid, custom.clone()).await;
    let catalog_task = tokio::spawn(discovery::watch_catalog(
        manager.clone(),
        cid.clone(),
        kube_client.clone(),
    ));
    manager.push_task(cid.clone(), catalog_task).await;

    // Record the live connection (also emits the initial watch-status count).
    let info = ClusterInfo {
        context: context.to_string(),
        cluster_name: context.to_string(),
        server,
        version,
    };
    manager
        .set_connected(cid.clone(), kube_client.clone(), info.clone(), watcher_count + 1)
        .await;
    watchers::watch_gitops(&manager, &cid, &kube_client, &custom).await;
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn imported_names_cannot_rebind_an_existing_context() {
        let fixture = tempfile::tempdir().unwrap();
        let first = fixture.path().join("first.yaml");
        let second = fixture.path().join("second.yaml");
        let config = "apiVersion: v1\nkind: Config\ncontexts:\n  - name: default-context\n    context:\n      cluster: fixture\n  - name: imported-context\n    context:\n      cluster: fixture\n";
        std::fs::write(&first, config).unwrap();
        std::fs::write(&second, config).unwrap();
        let defaults = HashSet::from(["default-context".into()]);
        let manager = ClientManager::new(crate::Events::noop());

        register_import(&manager, first.to_str().unwrap(), &defaults)
            .await
            .unwrap();
        register_import(&manager, second.to_str().unwrap(), &defaults)
            .await
            .unwrap();

        assert!(manager.import_path("default-context").await.is_none());
        assert_eq!(
            manager.import_path("imported-context").await.as_deref(),
            first.to_str()
        );
    }
}
