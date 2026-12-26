//! Live verification for the resource template workspace against local kind.

use anyhow::{ensure, Result};
use k7s_lib::kube::{client, create, templates, ClientManager};
use k8s_openapi::api::{
    apps::v1::Deployment,
    core::v1::{ConfigMap, Service},
};
use kube::api::{Api, DeleteParams};
use kube::Client;
use std::collections::BTreeMap;

#[tokio::main]
async fn main() -> Result<()> {
    let cid = client::list_contexts()?
        .into_iter()
        .find(|entry| entry.current)
        .map(|entry| entry.name)
        .unwrap_or_default();
    ensure!(
        cid.starts_with("kind-"),
        "the template check needs a local kind context"
    );
    let client = Client::try_default().await?;
    let manager = ClientManager::new(k7s_core::sink::Events::noop());
    let name = format!("k7s-template-{}", std::process::id());
    let namespace = "staging";
    let params = BTreeMap::from([
        ("name".into(), name.clone()),
        ("namespace".into(), namespace.into()),
        ("replicas".into(), "0".into()),
        ("image".into(), "busybox:1.36".into()),
        ("port".into(), "8080".into()),
    ]);
    let rendered = templates::render_yaml(templates::BUNDLED[0].1, &params)?;
    let deployments: Api<Deployment> = Api::namespaced(client.clone(), namespace);
    let services: Api<Service> = Api::namespaced(client.clone(), namespace);
    let preview = create::batch(&client, &manager, &cid, &rendered, namespace, true, &[]).await;
    assert_eq!(preview.len(), 2);
    assert!(preview
        .iter()
        .all(|doc| doc.error.is_none() && doc.proposed.is_some() && doc.created.is_none()));
    assert!(deployments.get_opt(&name).await?.is_none());
    assert!(services.get_opt(&name).await?.is_none());

    let created = create::batch(&client, &manager, &cid, &rendered, namespace, false, &[]).await;
    assert!(created
        .iter()
        .all(|doc| doc.created.is_some() && doc.error.is_none()));
    assert_eq!(
        deployments.get(&name).await?.spec.unwrap().replicas,
        Some(0)
    );
    assert_eq!(
        services.get(&name).await?.spec.unwrap().ports.unwrap()[0].port,
        8080
    );
    let complete: Vec<_> = created.into_iter().filter_map(|doc| doc.id).collect();
    let retry = create::batch(
        &client, &manager, &cid, &rendered, namespace, false, &complete,
    )
    .await;
    assert!(retry.iter().all(|doc| doc.skipped && doc.error.is_none()));
    println!("Preview left both resources absent. Create set the requested replicas and port");
    deployments.delete(&name, &DeleteParams::default()).await?;
    services.delete(&name, &DeleteParams::default()).await?;

    let failed = format!(
        "apiVersion: v1\nkind: ConfigMap\nmetadata: {{name: {name}}}\ndata: {{color: blue}}\n---\napiVersion: apps/v99\nkind: Deployment\nmetadata: {{name: {name}}}\n",
    );
    let outcome = create::batch(&client, &manager, &cid, &failed, namespace, false, &[]).await;
    assert_eq!(outcome.len(), 2);
    assert!(outcome[0].proposed.is_some() && outcome[0].created.is_none());
    let failure = outcome[1].error.as_ref().unwrap();
    assert_eq!(failure.code, k7s_lib::ErrorCode::NotFound);
    assert!(failure.message.contains("apps/v99"));
    assert!(Api::<ConfigMap>::namespaced(client, namespace)
        .get_opt(&name)
        .await?
        .is_none());
    println!("Unsupported API blocked both writes and identified the affected document");
    Ok(())
}
