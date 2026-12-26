//! Live verification of the properties gatherers (B13, B18) against a real
//! cluster, calling the same `properties::gather` the command calls:
//!
//!   KUBECONFIG=/path/to/kubeconfig cargo run --example properties_check
//!
//! Prints each kind's rendered sections, so the column contract and the values
//! can be eyeballed against the cluster, and asserts the sections the backlog
//! names actually appear (ReplicaSets + conditions for Deployments, endpoints for
//! Services, taints + capacity for Nodes).

use k7s_lib::kube::properties::{self, Body, Properties};
use k8s_openapi::api::apps::v1::{Deployment, StatefulSet};
use k8s_openapi::api::coordination::v1::Lease;
use k8s_openapi::api::core::v1::{Endpoints, Node, Pod, Service};
use k8s_openapi::api::discovery::v1::EndpointSlice;
use kube::api::{Api, DynamicObject, ListParams};
use kube::{Client, ResourceExt};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let client = Client::try_default().await?;

    // Pick a real object of each kind rather than hard-coding names (B45).
    let pod = first_named::<Pod>(&client).await;
    let dep = first_named::<Deployment>(&client).await;
    let svc = first_named::<Service>(&client).await;
    let sts = first_named::<StatefulSet>(&client).await;
    let lease = Api::<Lease>::namespaced(client.clone(), "kube-node-lease")
        .list(&ListParams::default().limit(1))
        .await?
        .items
        .first()
        .map(|lease| ("kube-node-lease".into(), lease.name_any()));
    let node = Api::<Node>::all(client.clone())
        .list(&ListParams::default().limit(1))
        .await?
        .items
        .first()
        .map(|n| (String::new(), n.name_any()));

    for (kind, target) in [
        ("pods", pod),
        ("deployments", dep),
        ("services", svc),
        ("statefulsets", sts),
        ("leases", lease),
        ("nodes", node),
    ] {
        let Some((ns, name)) = target else {
            println!("\n=== {kind}: none on this cluster, skipping ===");
            continue;
        };
        println!("\n=== {kind}: {ns}/{name} ===");
        match properties::gather(client.clone(), kind, &ns, &name).await {
            Ok(props) => {
                print_props(&props);
                check(kind, &props);
                if kind == "services" {
                    check_endpoint_links(&client, &ns, &name, &props).await?;
                }
            }
            Err(e) => panic!("{kind} properties failed: {e}"),
        }
    }

    // A kind with no gatherer must error, so the tab is never offered for it.
    assert!(
        properties::gather(client.clone(), "configmaps", "default", "x").await.is_err(),
        "kinds without a gatherer must error"
    );

    check_vpa(&client).await?;
    check_admission(&client).await?;
    println!("\nAll properties checks passed.");
    Ok(())
}

async fn check_admission(client: &Client) -> anyhow::Result<()> {
    use k7s_lib::kube::{discovery, ClientManager};
    let resources = discovery::admission_resources(client).await?;
    let cid = "properties-check".to_owned();
    let manager = ClientManager::new(k7s_core::Events::noop());
    manager.set_admission_resources(cid.clone(), resources.clone()).await;
    for (kind, resource) in resources {
        let api = Api::<DynamicObject>::all_with(client.clone(), &resource);
        for object in api.list(&ListParams::default()).await? {
            let name = object.name_any();
            println!("\n=== {kind} ({}) / {name} ===", resource.api_version);
            let props = properties::gather_admission(client.clone(), &kind, &name, &cid, &manager).await?;
            print_props(&props);
            if let Some(expressions) = props.sections.iter().find(|section| section.title == "CEL expressions") {
                let Body::Table { rows, .. } = &expressions.body else {
                    panic!("CEL expressions should render as a table");
                };
                assert!(rows.iter().all(|row| row[1].format == Some("cel")));
            }
            if name == "k7s-fixture-team-binding" {
                let links = props.sections.iter().flat_map(|section| match &section.body {
                    Body::Fields { fields } => fields.as_slice(),
                    _ => &[],
                }).filter_map(|field| field.nav.as_ref()).collect::<Vec<_>>();
                assert!(links.iter().any(|nav| nav.kind == "mutatingadmissionpolicies" && nav.name == "k7s-fixture-team"));
                assert!(links.iter().any(|nav| nav.kind == "configmaps" && nav.name == "mutation-params"));
            }
        }
    }
    Ok(())
}

async fn check_endpoint_links(client: &Client, namespace: &str, name: &str, props: &Properties) -> anyhow::Result<()> {
    let legacy = Api::<Endpoints>::namespaced(client.clone(), namespace).get_opt(name).await?;
    let slices = Api::<EndpointSlice>::namespaced(client.clone(), namespace)
        .list(&ListParams::default().labels(&format!("kubernetes.io/service-name={name}")))
        .await?;
    let sources = props.sections.iter().find_map(|section| match &section.body {
        Body::Table { rows, .. } if section.title == "Endpoint resources" => Some(rows.as_slice()),
        _ => None,
    }).unwrap_or_default();
    assert_eq!(sources.len(), usize::from(legacy.is_some()) + slices.items.len());
    let links = sources.iter().flatten().filter_map(|cell| cell.nav.as_ref()).collect::<Vec<_>>();
    if legacy.is_some() {
        assert!(links.iter().any(|link| link.kind == "endpoints" && link.name == name));
    }
    for slice in slices {
        assert!(links.iter().any(|link| link.kind == "endpointslices" && link.name == slice.name_any()));
    }
    Ok(())
}

async fn check_vpa(client: &Client) -> anyhow::Result<()> {
    let Some(kind) = k7s_lib::kube::discovery::discover(client).await.into_iter()
        .find(|kind| kind.id == properties::VPA_KIND)
    else {
        println!("VPA CRD unavailable; skipping its properties check.");
        return Ok(());
    };
    let api = Api::<DynamicObject>::all_with(client.clone(), &kind.api_resource());
    let Some(vpa) = api.list(&ListParams::default().limit(1)).await?.items.into_iter().next() else {
        println!("No VPA objects; skipping their properties check.");
        return Ok(());
    };
    let namespace = vpa.namespace().unwrap_or_default();
    let props = properties::gather_vpa(client.clone(), &namespace, &vpa).await;
    print_props(&props);
    let rendered = props.sections.iter().find_map(|section| match &section.body {
        Body::Table { rows, .. } if section.title == "Container recommendations" => Some(rows),
        _ => None,
    }).expect("VPA properties include container recommendations");
    let recommendation_count = vpa.data.pointer("/status/recommendation/containerRecommendations")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);
    assert_eq!(rendered.len(), recommendation_count);
    Ok(())
}

/// The first object of kind `K` in the cluster, as (namespace, name).
async fn first_named<K>(client: &Client) -> Option<(String, String)>
where
    K: kube::Resource<DynamicType = ()> + Clone + serde::de::DeserializeOwned + std::fmt::Debug,
{
    let api: Api<K> = Api::all(client.clone());
    let list = api.list(&ListParams::default().limit(1)).await.ok()?;
    let obj = list.items.into_iter().next()?;
    Some((obj.namespace().unwrap_or_default(), obj.name_any()))
}

/// Print a properties document roughly as the tab lays it out.
fn print_props(props: &Properties) {
    for s in &props.sections {
        match &s.body {
            Body::Fields { fields } => {
                println!("  [{}]", s.title);
                for f in fields {
                    println!("      {:<18} {}", f.label, f.value.text);
                }
            }
            Body::Table { columns, rows } => {
                println!("  [{}] ({})", s.title, rows.len());
                if rows.is_empty() {
                    println!("      — {}", s.empty_note.clone().unwrap_or_default());
                } else {
                    println!("      {}", columns.join(" | "));
                    for r in rows.iter().take(6) {
                        let cells: Vec<String> = r
                            .iter()
                            .map(|c| c.text.chars().take(38).collect::<String>())
                            .collect();
                        println!("      {}", cells.join(" | "));
                    }
                }
            }
            Body::Chips { chips } => {
                println!("  [{}] ({})", s.title, chips.len());
                for kv in chips.iter().take(4) {
                    println!("      {}={}", kv.key, kv.value);
                }
            }
        }
    }
}

/// True when a section with this title exists.
fn has(props: &Properties, title: &str) -> bool {
    props.sections.iter().any(|s| s.title == title)
}

/// Assert the sections the backlog's accept criteria name for each kind.
fn check(kind: &str, props: &Properties) {
    assert!(has(props, "Overview"), "{kind} should always have an Overview");
    match kind {
        "deployments" => {
            assert!(has(props, "ReplicaSets"), "deployment properties must show ReplicaSets");
            assert!(has(props, "Conditions"), "deployment properties must show conditions");
        }
        "services" => {
            assert!(has(props, "Endpoints"), "service properties must list endpoints");
            assert!(has(props, "Ports"));
        }
        "nodes" => {
            assert!(has(props, "Taints"), "node properties must show taints");
            assert!(has(props, "Capacity"), "node properties must show capacity/allocatable");
            assert!(has(props, "Conditions"));
        }
        "statefulsets" => assert!(has(props, "Volume claim templates") || has(props, "Conditions")),
        "pods" => assert!(has(props, "Containers")),
        "leases" => {
            let Body::Fields { fields } = &props.sections[0].body else {
                panic!("lease overview should contain fields");
            };
            assert!(fields.iter().any(|field| field.label == "holder"
                && field.nav.as_ref().is_some_and(|nav| nav.kind == "nodes")));
        }
        _ => {}
    }
}
