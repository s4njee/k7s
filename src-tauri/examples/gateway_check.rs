//! Live Gateway API acceptance after dev/cluster/gateway-fixture.sh.
//! Run with the kubeconfig for the isolated kind fixture.

use anyhow::{bail, Result};
use k7s_lib::kube::{
    discovery::{discover, CustomKind},
    gateway,
    mappers::map_dynamic,
    topology::Topology,
};
use kube::{api::Api, core::DynamicObject, Client};
use serde_json::Value;

async fn object(
    client: &Client,
    kind: &CustomKind,
    name: &str,
    namespace: &str,
) -> Result<DynamicObject> {
    let resource = kind.api_resource();
    let api = if kind.namespaced {
        Api::namespaced_with(client.clone(), namespace, &resource)
    } else {
        Api::all_with(client.clone(), &resource)
    };
    Ok(api.get(name).await?)
}

fn cells<'a>(properties: &'a Value, title: &'a str) -> impl Iterator<Item = &'a Value> {
    properties["sections"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(move |section| section["title"] == title)
        .flat_map(|section| section["body"]["rows"].as_array().into_iter().flatten())
        .flat_map(|row| row.as_array().into_iter().flatten())
}

fn links(properties: &Value, section: &str, kind: &str, name: &str) -> bool {
    cells(properties, section)
        .any(|cell| cell["nav"]["kind"] == kind && cell["nav"]["name"] == name)
}

fn edge(graph: &Topology, from_kind: &str, from_name: &str, to_kind: &str, to_name: &str) -> bool {
    graph.edges.iter().any(|edge| {
        graph
            .nodes
            .iter()
            .any(|node| node.id == edge.from && node.kind == from_kind && node.name == from_name)
            && graph
                .nodes
                .iter()
                .any(|node| node.id == edge.to && node.kind == to_kind && node.name == to_name)
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    let client = Client::try_default().await?;
    let catalog = discover(&client).await;
    if !catalog
        .iter()
        .any(|kind| gateway::is_gateway_kind(&kind.id))
    {
        println!("SKIP: no Gateway API CRDs found");
        return Ok(());
    }
    let mut route_kinds = Vec::new();
    for (_, name) in gateway::KINDS {
        let Some(kind) = catalog
            .iter()
            .find(|kind| kind.group == gateway::GROUP && kind.kind == name)
        else {
            if matches!(name, "TCPRoute" | "UDPRoute") {
                continue;
            }
            bail!("{name} missing from the standard Gateway API catalog");
        };
        let (fixture, namespace) = match name {
            "Gateway" | "GatewayClass" => ("k7s-fixture", "staging"),
            "ListenerSet" => ("k7s-fixture-listeners", "staging"),
            "ReferenceGrant" => ("k7s-fixture-share", "prod"),
            "HTTPRoute" => ("k7s-fixture-http", "staging"),
            "GRPCRoute" => ("k7s-fixture-grpc", "staging"),
            "TCPRoute" => ("k7s-fixture-tcp", "staging"),
            "UDPRoute" => ("k7s-fixture-udp", "staging"),
            "TLSRoute" => ("k7s-fixture-tls", "staging"),
            "BackendTLSPolicy" => ("k7s-fixture-backend-tls", "staging"),
            _ => unreachable!(),
        };
        let resource = object(&client, kind, fixture, namespace).await?;
        let row = map_dynamic(&resource, kind.namespaced, &kind.printer_columns);
        assert_eq!(
            row.cells.len(),
            2 + usize::from(kind.namespaced) + kind.printer_columns.len()
        );
        let accepted = kind
            .printer_columns
            .iter()
            .position(|column| column.name == "Accepted")
            .unwrap();
        let expected = if name == "ReferenceGrant" {
            "—"
        } else {
            "True"
        };
        assert_eq!(
            row.cells[1 + usize::from(kind.namespaced) + accepted].text,
            expected
        );
        if name.ends_with("Route") {
            route_kinds.push((name, fixture));
        }
        println!("{name} {}: {fixture}, Accepted={expected}", kind.version);
    }

    let http = catalog
        .iter()
        .find(|kind| kind.kind == "HTTPRoute")
        .unwrap();
    let healthy = object(&client, http, "k7s-fixture-http", "staging").await?;
    let props = serde_json::to_value(gateway::properties(&client, &catalog, http, &healthy).await)?;
    assert!(links(
        &props,
        "References",
        "services",
        "k7s-gateway-shared"
    ));
    assert!(links(
        &props,
        "ReferenceGrants",
        "gateway.networking.k8s.io/referencegrants",
        "k7s-fixture-share"
    ));
    let denied = object(&client, http, "k7s-fixture-http-denied", "staging").await?;
    let missing = object(&client, http, "k7s-fixture-http-missing", "staging").await?;
    let refs = http
        .printer_columns
        .iter()
        .position(|column| column.name == "ResolvedRefs")
        .unwrap();
    for (route, reason) in [(&denied, "RefNotPermitted"), (&missing, "BackendNotFound")] {
        let row = map_dynamic(route, http.namespaced, &http.printer_columns);
        assert_eq!(row.cells[2 + refs].text, "False");
        let props =
            serde_json::to_value(gateway::properties(&client, &catalog, http, route).await)?;
        assert!(cells(&props, "Conditions").any(|cell| cell["text"] == reason));
        assert!(!cells(&props, "References").any(|cell| !cell["nav"].is_null()));
    }
    let denied_props =
        serde_json::to_value(gateway::properties(&client, &catalog, http, &denied).await)?;
    assert!(links(
        &denied_props,
        "ReferenceGrants",
        "gateway.networking.k8s.io/referencegrants",
        "k7s-fixture-share"
    ));
    println!("HTTPRoute Properties resolved shared Service and reported both rejecting conditions");

    let class = catalog
        .iter()
        .find(|kind| kind.kind == "GatewayClass")
        .unwrap();
    let resource = object(&client, class, "k7s-fixture", "").await?;
    let graph = gateway::topology(&client, &catalog, class, &resource).await;
    assert!(edge(
        &graph,
        "GatewayClass",
        "k7s-fixture",
        "Gateway",
        "k7s-fixture"
    ));
    assert!(edge(
        &graph,
        "ListenerSet",
        "k7s-fixture-listeners",
        "Listener tenant",
        "k7s-fixture-listeners"
    ));
    assert!(edge(
        &graph,
        "Listener tenant",
        "k7s-fixture-listeners",
        "HTTPRoute",
        "k7s-fixture-http"
    ));
    assert!(edge(
        &graph,
        "HTTPRoute",
        "k7s-fixture-http",
        "Service",
        "k7s-gateway-shared"
    ));
    assert!(edge(
        &graph,
        "HTTPRoute",
        "k7s-fixture-http-denied",
        "ReferenceGrant",
        "k7s-fixture-share"
    ));
    assert!(!graph.nodes.iter().any(|node| matches!(
        node.name.as_str(),
        "k7s-gateway-private" | "k7s-gateway-missing"
    )));
    for (kind, fixture) in route_kinds {
        assert!(
            edge(&graph, kind, fixture, "Service", "k7s-gateway-local"),
            "{kind} backend edge missing"
        );
    }
    println!(
        "Topology resolved {} nodes and {} edges",
        graph.nodes.len(),
        graph.edges.len()
    );
    Ok(())
}
