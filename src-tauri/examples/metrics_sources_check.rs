//! Live B95 acceptance. Installs the bundled Helm stack on the local kind
//! fixture, queries it through auto and manual selection, then removes it.

use anyhow::{ensure, Context, Result};
use k7s_lib::kube::{
    client, helm,
    helm_cli::{HelmCli, HelmTarget, LOCAL_METRICS_RELEASE},
    promql::{self, PromService},
};
use k8s_openapi::api::{
    apps::v1::{DaemonSet, Deployment},
    core::v1::{Node, Pod, Service},
    rbac::v1::{ClusterRole, ClusterRoleBinding},
};
use kube::{api::ListParams, Api, Client, ResourceExt};
use std::time::Duration;

const NAMESPACE: &str = "monitoring";

#[tokio::main]
async fn main() -> Result<()> {
    let context = client::list_contexts()?
        .into_iter()
        .find(|entry| entry.current)
        .context("select the local kind fixture")?
        .name;
    ensure!(
        context.starts_with("kind-"),
        "select the local kind fixture"
    );
    let yaml = client::extract_context_yaml(
        &std::fs::read_to_string(client::default_kubeconfig_path())?,
        &context,
    )?;
    let target = || HelmTarget::new(context.clone(), NAMESPACE.into(), &yaml);
    let cli = HelmCli::new(None, std::env::var("PATH")?)?;
    let client = Client::try_default().await?;
    let services: Api<Service> = Api::namespaced(client.clone(), NAMESPACE);
    ensure!(
        services.get_opt(LOCAL_METRICS_RELEASE).await?.is_none(),
        "remove the prior fixture release first"
    );
    let preview = cli.preview_local_metrics(&target()?, 5).await?;
    let objects = helm::manifest_docs(&preview.preview.proposed);
    assert_eq!(objects.len(), 9);
    assert!(objects
        .iter()
        .filter(|item| item.pointer("/metadata/namespace").is_some())
        .all(|item| item
            .pointer("/metadata/namespace")
            .and_then(|ns| ns.as_str())
            == Some(NAMESPACE)));
    assert!(services.get_opt(LOCAL_METRICS_RELEASE).await?.is_none());
    assert_eq!(preview.apply(target()?).await?.version, 1);
    println!("Preview enumerated 9 objects, with no writes before confirmation");

    let outcome = verify(&client).await;
    let cleanup = cli.remove_local_metrics(&target()?).await;
    outcome?;
    cleanup?;
    let deployment: Api<Deployment> = Api::namespaced(client.clone(), NAMESPACE);
    let daemonsets: Api<DaemonSet> = Api::namespaced(client.clone(), NAMESPACE);
    let roles: Api<ClusterRole> = Api::all(client.clone());
    let bindings: Api<ClusterRoleBinding> = Api::all(client);
    assert!(services.get_opt(LOCAL_METRICS_RELEASE).await?.is_none());
    assert!(deployment.get_opt(LOCAL_METRICS_RELEASE).await?.is_none());
    assert!(daemonsets
        .get_opt(&format!("{LOCAL_METRICS_RELEASE}-node-exporter"))
        .await?
        .is_none());
    assert!(roles
        .get_opt(&format!("{LOCAL_METRICS_RELEASE}-{NAMESPACE}"))
        .await?
        .is_none());
    assert!(bindings
        .get_opt(&format!("{LOCAL_METRICS_RELEASE}-{NAMESPACE}"))
        .await?
        .is_none());
    println!("Helm uninstall removed the Service, workloads and cluster-scoped RBAC");
    Ok(())
}

async fn api_metrics_count(client: &Client) -> Result<usize> {
    let request = http::Request::get("/apis/metrics.k8s.io/v1beta1/nodes").body(Vec::new())?;
    let response: serde_json::Value = client.request(request).await?;
    Ok(response["items"]
        .as_array()
        .context("metrics-server returned no node list")?
        .len())
}

async fn verify(client: &Client) -> Result<()> {
    let manual = format!("{NAMESPACE}/{LOCAL_METRICS_RELEASE}:9090");
    let manual = promql::select_source(client, Some(&manual))
        .await?
        .context("manual source is missing")?;
    let automatic = promql::select_source(client, None)
        .await?
        .context("auto source is missing")?;
    assert_eq!(manual, automatic);
    wait_for_targets(client, &manual).await?;

    let bad = promql::parse_source("monitoring/k7s-missing-prometheus:9090")?;
    let before = api_metrics_count(client).await?;
    assert!(before > 0);
    assert!(promql::test_source(client, bad).await.is_err());
    assert_eq!(api_metrics_count(client).await?, before);

    let node = Api::<Node>::all(client.clone())
        .list(&ListParams::default())
        .await?
        .items
        .into_iter()
        .next()
        .context("kind has no nodes")?
        .name_any();
    let pod = Api::<Pod>::namespaced(client.clone(), "prod")
        .list(&ListParams::default().fields("status.phase=Running"))
        .await?
        .items
        .into_iter()
        .find(|pod| {
            !pod.spec
                .as_ref()
                .is_none_or(|spec| spec.containers.is_empty())
        })
        .context("no running fixture pod in prod")?
        .name_any();
    let end = chrono::Utc::now().timestamp();
    let auto_nodes = promql::node_history(client, &automatic, &node, end, 60, 5).await?;
    let manual_nodes = promql::node_history(client, &manual, &node, end, 60, 5).await?;
    assert!(auto_nodes.iter().any(|sample| sample.mem_total_bytes > 0.0));
    assert_eq!(
        serde_json::to_value(&auto_nodes)?,
        serde_json::to_value(&manual_nodes)?
    );
    let auto_pods = promql::pod_history(client, &automatic, "prod", &pod, end, 60, 5).await?;
    let manual_pods = promql::pod_history(client, &manual, "prod", &pod, end, 60, 5).await?;
    assert!(auto_pods.iter().any(|sample| sample.mem_bytes > 0.0));
    assert_eq!(auto_pods, manual_pods);
    println!("Automatic and manual selection returned identical node and pod history. Bad source left metrics-server available");
    Ok(())
}

async fn wait_for_targets(client: &Client, source: &PromService) -> Result<()> {
    for _ in 0..30 {
        if let Ok(probe) = promql::test_source(client, source.clone()).await {
            if probe.up_targets >= 2 {
                return Ok(());
            }
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    anyhow::bail!("Prometheus did not report the node-exporter and cAdvisor targets up");
}
