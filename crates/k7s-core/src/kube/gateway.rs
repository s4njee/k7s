//! Gateway API tables and relationships over the cluster's served CRDs.

use super::discovery::{CustomKind, PrinterColumn};
use super::dto::{Cell, NavTarget, Tone};
use super::properties::{ref_cell, Properties};
use super::topology::{Topology, TopologyEdge, TopologyNode};
use k8s_openapi::api::core::v1::{ConfigMap, Secret, Service};
use kube::api::{Api, ListParams};
use kube::core::{ApiResource, DynamicObject};
use kube::{Client, ResourceExt};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

pub const GROUP: &str = "gateway.networking.k8s.io";
pub const KINDS: [(&str, &str); 10] = [
    ("gatewayclasses", "GatewayClass"),
    ("gateways", "Gateway"),
    ("listenersets", "ListenerSet"),
    ("httproutes", "HTTPRoute"),
    ("grpcroutes", "GRPCRoute"),
    ("tcproutes", "TCPRoute"),
    ("udproutes", "UDPRoute"),
    ("tlsroutes", "TLSRoute"),
    ("referencegrants", "ReferenceGrant"),
    ("backendtlspolicies", "BackendTLSPolicy"),
];
const CONDITIONS: [&str; 3] = ["Accepted", "Programmed", "ResolvedRefs"];

pub fn is_gateway_kind(id: &str) -> bool {
    id.split_once('/').is_some_and(|(group, plural)| {
        group == GROUP && KINDS.iter().any(|(known, _)| *known == plural)
    })
}

pub(super) fn add_columns(columns: &mut Vec<PrinterColumn>) {
    columns.retain(|column| {
        !column.name.eq_ignore_ascii_case("Age")
            && !CONDITIONS
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&column.name))
    });
    columns.extend(CONDITIONS.iter().map(|name| PrinterColumn {
        name: (*name).to_owned(),
        type_: "string".to_owned(),
        json_path: format!(".status.conditions[?(@.type==\"{name}\")].status"),
    }));
}

fn array(value: &Value) -> impl Iterator<Item = &Value> + Clone {
    value.as_array().into_iter().flatten()
}

fn condition_sets(status: &Value) -> impl Iterator<Item = (&str, &Value)> {
    std::iter::once(("Resource", &status["conditions"]))
        .chain(array(&status["parents"]).map(|parent| {
            (
                parent["parentRef"]["name"].as_str().unwrap_or("Parent"),
                &parent["conditions"],
            )
        }))
        .chain(array(&status["ancestors"]).map(|ancestor| {
            (
                ancestor["ancestorRef"]["name"]
                    .as_str()
                    .unwrap_or("Ancestor"),
                &ancestor["conditions"],
            )
        }))
        .chain(array(&status["listeners"]).map(|listener| {
            (
                listener["name"].as_str().unwrap_or("Listener"),
                &listener["conditions"],
            )
        }))
}

fn condition_status(condition: &Value, generation: Option<i64>) -> (&'static str, Tone) {
    if matches!((condition["observedGeneration"].as_i64(), generation), (Some(observed), Some(current)) if observed < current)
    {
        return ("Unknown", Tone::Warn);
    }
    match condition["status"].as_str() {
        Some("True") => ("True", Tone::Good),
        Some("False") => ("False", Tone::Bad),
        _ => ("Unknown", Tone::Warn),
    }
}

pub(super) fn condition_cell(object: &DynamicObject, column: &str) -> Option<Cell> {
    if !CONDITIONS.contains(&column) {
        return None;
    }
    let status = &object.data["status"];
    let top_level = array(&status["conditions"]).any(|condition| condition["type"] == column);
    let result = condition_sets(status)
        .filter(|(scope, _)| !top_level || *scope == "Resource")
        .flat_map(|(_, conditions)| array(conditions))
        .filter(|condition| condition["type"] == column)
        .map(|condition| condition_status(condition, object.metadata.generation))
        .max_by_key(|(_, tone)| match tone {
            Tone::Bad => 2,
            Tone::Warn => 1,
            _ => 0,
        });
    Some(match result {
        Some((value, tone)) => Cell::new(value, tone),
        None => Cell::new("—", Tone::Muted),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ObjectId {
    group: String,
    kind: String,
    namespace: String,
    name: String,
}

impl ObjectId {
    fn gateway(kind: &str, namespace: &str, name: &str) -> Self {
        Self {
            group: GROUP.into(),
            kind: kind.into(),
            namespace: namespace.into(),
            name: name.into(),
        }
    }

    fn for_object(kind: &str, object: &DynamicObject) -> Self {
        Self::gateway(
            kind,
            &object.namespace().unwrap_or_default(),
            &object.name_any(),
        )
    }

    fn from_ref(
        reference: &Value,
        namespace: &str,
        default_group: &str,
        default_kind: &str,
    ) -> Option<Self> {
        Some(Self {
            group: text(&reference["group"], default_group).into(),
            kind: text(&reference["kind"], default_kind).into(),
            namespace: text(&reference["namespace"], namespace).into(),
            name: reference["name"].as_str()?.into(),
        })
    }

    fn display(&self) -> String {
        if self.namespace.is_empty() {
            self.name.clone()
        } else {
            format!("{}/{}", self.namespace, self.name)
        }
    }
}

fn text<'a>(value: &'a Value, default: &'a str) -> &'a str {
    value.as_str().unwrap_or(default)
}

fn is_route(kind: &str) -> bool {
    matches!(
        kind,
        "HTTPRoute" | "GRPCRoute" | "TCPRoute" | "UDPRoute" | "TLSRoute"
    )
}

#[derive(Clone)]
struct Attachment {
    parent: ObjectId,
    section: String,
    port: Option<u64>,
}

fn parents(id: &ObjectId, object: &DynamicObject) -> Vec<Attachment> {
    let spec = &object.data["spec"];
    if id.kind == "Gateway" {
        return spec["gatewayClassName"]
            .as_str()
            .map(|name| Attachment {
                parent: ObjectId::gateway("GatewayClass", "", name),
                section: String::new(),
                port: None,
            })
            .into_iter()
            .collect();
    }
    let refs: Vec<_> = if id.kind == "ListenerSet" {
        vec![&spec["parentRef"]]
    } else if is_route(&id.kind) {
        array(&spec["parentRefs"]).collect()
    } else if id.kind == "BackendTLSPolicy" {
        array(&object.data["status"]["ancestors"])
            .map(|ancestor| &ancestor["ancestorRef"])
            .collect()
    } else {
        return Vec::new();
    };
    refs.into_iter()
        .filter_map(|reference| {
            let parent = ObjectId::from_ref(reference, &id.namespace, GROUP, "Gateway")?;
            let section = text(&reference["sectionName"], "").to_owned();
            Some(Attachment {
                parent,
                section,
                port: reference["port"].as_u64(),
            })
        })
        .collect()
}

fn targets(id: &ObjectId, spec: &Value) -> Vec<(&'static str, ObjectId)> {
    let mut targets = Vec::new();
    let mut add = |label, reference: &Value, kind| {
        if let Some(target) = ObjectId::from_ref(reference, &id.namespace, "", kind) {
            targets.push((label, target));
        }
    };
    if is_route(&id.kind) {
        for rule in array(&spec["rules"]) {
            let backends = array(&rule["backendRefs"]);
            for backend in backends.clone() {
                add("Backend", backend, "Service");
            }
            let filters = array(&rule["filters"])
                .chain(backends.flat_map(|backend| array(&backend["filters"])));
            for filter in filters.filter(|filter| filter["type"] == "RequestMirror") {
                add(
                    "Request mirror",
                    &filter["requestMirror"]["backendRef"],
                    "Service",
                );
            }
        }
    }
    if matches!(id.kind.as_str(), "Gateway" | "ListenerSet") {
        for certificate in array(&spec["listeners"])
            .flat_map(|listener| array(&listener["tls"]["certificateRefs"]))
        {
            add("TLS certificate", certificate, "Secret");
        }
    }
    if id.kind == "BackendTLSPolicy" {
        for target in array(&spec["targetRefs"]) {
            add("Policy target", target, "Service");
        }
        for ca in array(&spec["validation"]["caCertificateRefs"]) {
            add("CA certificate", ca, "ConfigMap");
        }
    }
    if id.kind == "ReferenceGrant" {
        for target in array(&spec["to"]) {
            add("Allowed target", target, "Service");
        }
    }
    targets
}

#[derive(Clone)]
enum Lookup {
    Found(Arc<DynamicObject>, NavTarget),
    Missing(NavTarget),
    Unavailable(&'static str),
}

impl Lookup {
    fn cell(&self, id: &ObjectId) -> Cell {
        match self {
            Self::Found(_, nav) => ref_cell(&id.display(), true, nav.clone()),
            Self::Missing(nav) => ref_cell(&id.display(), false, nav.clone()),
            Self::Unavailable(reason) => {
                Cell::new(format!("{} ({reason})", id.display()), Tone::Warn)
            }
        }
    }
}

struct GatewayClient<'a> {
    client: &'a Client,
    catalog: &'a [CustomKind],
    objects: HashMap<ObjectId, Lookup>,
    lists: HashMap<(String, Option<String>), Option<Vec<DynamicObject>>>,
}

impl<'a> GatewayClient<'a> {
    fn new(client: &'a Client, catalog: &'a [CustomKind]) -> Self {
        Self {
            client,
            catalog,
            objects: HashMap::new(),
            lists: HashMap::new(),
        }
    }

    fn resource(&self, id: &ObjectId) -> Option<(ApiResource, NavTarget)> {
        let (resource, nav) = match (id.group.as_str(), id.kind.as_str()) {
            ("", "Service") => (ApiResource::erase::<Service>(&()), "services".into()),
            ("", "Secret") => (ApiResource::erase::<Secret>(&()), "secrets".into()),
            ("", "ConfigMap") => (ApiResource::erase::<ConfigMap>(&()), "configmaps".into()),
            (group, kind) => {
                let definition = self
                    .catalog
                    .iter()
                    .find(|ck| ck.group == group && ck.kind == kind)?;
                (definition.api_resource(), definition.id.clone())
            }
        };
        let namespace = (!id.namespace.is_empty()).then(|| id.namespace.clone());
        Some((
            resource,
            NavTarget {
                kind: nav,
                namespace,
                name: id.name.clone(),
            },
        ))
    }

    async fn get(&mut self, id: &ObjectId) -> Lookup {
        if let Some(object) = self.objects.get(id) {
            return object.clone();
        }
        let Some((resource, nav)) = self.resource(id) else {
            return Lookup::Unavailable("API unavailable");
        };
        let api = if let Some(namespace) = &nav.namespace {
            Api::namespaced_with(self.client.clone(), namespace, &resource)
        } else {
            Api::all_with(self.client.clone(), &resource)
        };
        let object = if nav.kind == "secrets" {
            api.get_metadata_opt(&id.name).await.map(|object| {
                object.map(|meta| DynamicObject {
                    types: meta.types,
                    metadata: meta.metadata,
                    data: Value::Null,
                })
            })
        } else {
            api.get_opt(&id.name).await
        };
        let lookup = match object {
            Ok(Some(object)) => Lookup::Found(Arc::new(object), nav),
            Ok(None) => Lookup::Missing(nav),
            Err(kube::Error::Api(error)) if error.code == 403 => {
                Lookup::Unavailable("permission denied")
            }
            Err(_) => Lookup::Unavailable("lookup failed"),
        };
        self.objects.insert(id.clone(), lookup.clone());
        lookup
    }

    async fn children(&mut self, parent: &ObjectId) -> Vec<(ObjectId, Attachment)> {
        let definitions = self.catalog.iter().filter(|kind| {
            kind.group == GROUP
                && match parent.kind.as_str() {
                    "GatewayClass" => kind.kind == "Gateway",
                    "Gateway" => {
                        matches!(kind.kind.as_str(), "ListenerSet" | "BackendTLSPolicy")
                            || is_route(&kind.kind)
                    }
                    "ListenerSet" => is_route(&kind.kind),
                    _ => false,
                }
        });
        let mut children = Vec::new();
        for kind in definitions {
            let list = list_kind(self.client, &mut self.lists, kind, None).await;
            for object in list.into_iter().flatten() {
                let id = ObjectId::for_object(&kind.kind, object);
                for attachment in parents(&id, object)
                    .into_iter()
                    .filter(|attachment| &attachment.parent == parent)
                {
                    children.push((id.clone(), attachment));
                }
            }
        }
        children
    }

    /// Cross-namespace backend refs require a grant in the destination namespace.
    /// Keep relevant grants on failure so users can inspect what each permits.
    async fn grants(&mut self, source: &ObjectId, target: &ObjectId) -> Grants {
        if source.namespace == target.namespace || target.namespace.is_empty() {
            return Grants {
                allowed: Some(true),
                related: Vec::new(),
            };
        }
        let Some(kind) = self
            .catalog
            .iter()
            .find(|kind| kind.group == GROUP && kind.kind == "ReferenceGrant")
        else {
            return Grants {
                allowed: Some(false),
                related: Vec::new(),
            };
        };
        let Some(list) =
            list_kind(self.client, &mut self.lists, kind, Some(&target.namespace)).await
        else {
            return Grants {
                allowed: None,
                related: Vec::new(),
            };
        };
        let mut allowed = false;
        let mut related = Vec::new();
        for grant in list {
            let spec = &grant.data["spec"];
            let source_matches = array(&spec["from"]).any(|from| {
                from["group"] == source.group
                    && from["kind"] == source.kind
                    && from["namespace"] == source.namespace
            });
            let same_target_kind =
                |to: &Value| to["group"] == target.group && to["kind"] == target.kind;
            let target_matches = array(&spec["to"]).any(|to| {
                same_target_kind(to) && to["name"].as_str().is_none_or(|name| name == target.name)
            });
            let permits = source_matches && target_matches;
            allowed |= permits;
            if source_matches || array(&spec["to"]).any(same_target_kind) {
                related.push((ObjectId::for_object("ReferenceGrant", grant), permits));
            }
        }
        related.sort_by(|(a, a_permits), (b, b_permits)| {
            b_permits.cmp(a_permits).then_with(|| a.name.cmp(&b.name))
        });
        Grants {
            allowed: Some(allowed),
            related,
        }
    }
}

async fn list_kind<'a>(
    client: &Client,
    lists: &'a mut HashMap<(String, Option<String>), Option<Vec<DynamicObject>>>,
    definition: &CustomKind,
    namespace: Option<&str>,
) -> Option<&'a [DynamicObject]> {
    let key = (definition.id.clone(), namespace.map(str::to_owned));
    let list = match lists.entry(key) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(entry) => {
            let resource = definition.api_resource();
            let api = match namespace {
                Some(namespace) => Api::namespaced_with(client.clone(), namespace, &resource),
                None => Api::all_with(client.clone(), &resource),
            };
            let params = ListParams::default();
            let result = tokio::time::timeout(std::time::Duration::from_secs(5), api.list(&params))
                .await
                .ok()
                .and_then(Result::ok)
                .map(|list| list.items);
            entry.insert(result)
        }
    };
    list.as_deref()
}

struct Grants {
    allowed: Option<bool>,
    related: Vec<(ObjectId, bool)>,
}

fn plain(value: impl Into<String>) -> Cell {
    Cell::new(value, Tone::Secondary)
}

fn listener_cells(object: &DynamicObject) -> Vec<Vec<Cell>> {
    let status = &object.data["status"]["listeners"];
    array(&object.data["spec"]["listeners"])
        .map(|listener| {
            let name = text(&listener["name"], "—");
            let attached = array(status)
                .find(|entry| entry["name"] == name)
                .and_then(|entry| entry["attachedRoutes"].as_u64());
            vec![
                plain(name),
                plain(text(&listener["protocol"], "—")),
                plain(
                    listener["port"]
                        .as_u64()
                        .map_or("—".into(), |port| port.to_string()),
                ),
                plain(text(&listener["hostname"], "—")),
                plain(attached.map_or("—".into(), |count| count.to_string())),
            ]
        })
        .collect()
}

fn attachment_label(attachment: &Attachment) -> String {
    match (attachment.section.as_str(), attachment.port) {
        ("", Some(port)) => format!("Port {port}"),
        (section, Some(port)) => format!("{section} ({port})"),
        ("", None) => "—".into(),
        (section, None) => section.into(),
    }
}

/// Read declared relationships alongside the controller's reason and message.
pub async fn properties(
    client: &Client,
    catalog: &[CustomKind],
    kind: &CustomKind,
    object: &DynamicObject,
) -> Properties {
    let mut resources = GatewayClient::new(client, catalog);
    let seed = ObjectId::for_object(&kind.kind, object);
    let spec = &object.data["spec"];
    let mut properties = Properties::default();
    let status = condition_sets(&object.data["status"])
        .flat_map(|(scope, conditions)| {
            array(conditions).map(move |condition| {
                let (value, tone) = condition_status(condition, object.metadata.generation);
                vec![
                    plain(scope),
                    plain(text(&condition["type"], "—")),
                    Cell::new(value, tone),
                    plain(text(&condition["reason"], "—")),
                    plain(text(&condition["message"], "—")),
                ]
            })
        })
        .collect();
    properties.push_table(
        "Conditions",
        None,
        &["SCOPE", "TYPE", "STATUS", "REASON", "MESSAGE"],
        status,
    );
    properties.push_table(
        "Listeners",
        None,
        &["NAME", "PROTOCOL", "PORT", "HOSTNAME", "ATTACHED ROUTES"],
        listener_cells(object),
    );

    let mut attachments = Vec::new();
    for attachment in parents(&seed, object) {
        let parent = &attachment.parent;
        let cell = resources.get(parent).await.cell(parent);
        attachments.push(vec![
            plain("Parent"),
            plain(&parent.kind),
            cell,
            plain(attachment_label(&attachment)),
        ]);
    }
    for (child, attachment) in resources.children(&seed).await {
        let cell = resources.get(&child).await.cell(&child);
        attachments.push(vec![
            plain("Child"),
            plain(&child.kind),
            cell,
            plain(attachment_label(&attachment)),
        ]);
    }
    properties.push_table(
        "Attachments",
        None,
        &["RELATIONSHIP", "KIND", "RESOURCE", "LISTENER"],
        attachments,
    );

    let mut references = Vec::new();
    let mut grants_table = Vec::new();
    for (label, target) in targets(&seed, spec) {
        let grants = resources.grants(&seed, &target).await;
        let (cell, access) = match grants.allowed {
            Some(true) => {
                let access = if target.namespace == seed.namespace {
                    "Same namespace"
                } else {
                    "Permitted"
                };
                (resources.get(&target).await.cell(&target), plain(access))
            }
            Some(false) => (
                plain(target.display()),
                Cell::new("Rejected: no matching ReferenceGrant", Tone::Bad),
            ),
            None => (
                plain(target.display()),
                Cell::new("Could not read ReferenceGrants", Tone::Warn),
            ),
        };
        references.push(vec![plain(label), plain(&target.kind), cell, access]);
        for (grant, permits) in grants.related {
            let state = if permits {
                Cell::new("Permits", Tone::Good)
            } else {
                Cell::new("Does not permit", Tone::Warn)
            };
            grants_table.push(vec![
                plain(target.display()),
                resources.get(&grant).await.cell(&grant),
                state,
            ]);
        }
    }
    properties.push_table(
        "References",
        None,
        &["USE", "KIND", "RESOURCE", "ACCESS"],
        references,
    );
    properties.push_table(
        "ReferenceGrants",
        None,
        &["REFERENCE", "GRANT", "ACCESS"],
        grants_table,
    );

    if seed.kind == "ReferenceGrant" {
        let from = array(&spec["from"])
            .map(|reference| {
                vec![
                    plain(text(&reference["group"], "(core)")),
                    plain(text(&reference["kind"], "—")),
                    plain(text(&reference["namespace"], "—")),
                ]
            })
            .collect();
        let to = array(&spec["to"])
            .map(|reference| {
                vec![
                    plain(text(&reference["group"], "(core)")),
                    plain(text(&reference["kind"], "—")),
                    plain(text(&reference["name"], "Any name")),
                ]
            })
            .collect();
        properties.push_table(
            "Allowed sources",
            None,
            &["GROUP", "KIND", "NAMESPACE"],
            from,
        );
        properties.push_table("Allowed targets", None, &["GROUP", "KIND", "NAME"], to);
    }
    properties
}

#[derive(Default)]
struct Graph {
    result: Topology,
    nodes: HashSet<String>,
    edges: HashSet<(String, String)>,
}

const NODE_LIMIT: usize = 36;

impl Graph {
    fn node(&mut self, target: &NavTarget, id: &ObjectId, section: &str) -> Option<String> {
        let key = format!("{}:{}/{}#{section}", target.kind, id.namespace, id.name);
        if !self.nodes.contains(&key) {
            if self.nodes.len() >= NODE_LIMIT {
                return None;
            }
            self.nodes.insert(key.clone());
            let kind = if section.is_empty() {
                id.kind.clone()
            } else {
                format!("Listener {section}")
            };
            self.result.nodes.push(TopologyNode {
                id: key.clone(),
                kind,
                nav: target.kind.clone(),
                name: id.name.clone(),
                namespace: id.namespace.clone(),
            });
        }
        Some(key)
    }

    fn edge(&mut self, from: &str, to: &str, rel: &'static str) {
        if self.edges.insert((from.into(), to.into())) {
            self.result.edges.push(TopologyEdge {
                from: from.into(),
                to: to.into(),
                rel,
            });
        }
    }

    fn attachment(
        &mut self,
        attachment: &Attachment,
        object: &DynamicObject,
        target: &NavTarget,
        to: &str,
    ) {
        let parent = &attachment.parent;
        let Some(from) = self.node(target, parent, "") else {
            return;
        };
        let listeners: Vec<_> = array(&object.data["spec"]["listeners"])
            .filter(|listener| {
                (attachment.port.is_some() || !attachment.section.is_empty())
                    && attachment
                        .port
                        .is_none_or(|port| listener["port"].as_u64() == Some(port))
                    && (attachment.section.is_empty() || listener["name"] == attachment.section)
            })
            .filter_map(|listener| listener["name"].as_str())
            .collect();
        if listeners.is_empty() {
            self.edge(&from, to, "reference");
        } else {
            for section in listeners {
                if let Some(listener) = self.node(target, parent, section) {
                    self.edge(&from, &listener, "ownership");
                    self.edge(&listener, to, "reference");
                }
            }
        }
    }
}

/// A bounded graph of declared Gateway attachments and resolved references.
/// Expand siblings only when a class, Gateway or ListenerSet is the seed.
pub async fn topology(
    client: &Client,
    catalog: &[CustomKind],
    kind: &CustomKind,
    object: &DynamicObject,
) -> Topology {
    let mut resources = GatewayClient::new(client, catalog);
    let seed = ObjectId::for_object(&kind.kind, object);
    let Some((_, target)) = resources.resource(&seed) else {
        return Topology::default();
    };
    resources.objects.insert(
        seed.clone(),
        Lookup::Found(Arc::new(object.clone()), target),
    );
    let mut graph = Graph::default();
    let mut visited = HashSet::new();
    let mut queue = VecDeque::from([(seed, true)]);

    while let Some((id, expand_children)) = queue.pop_front() {
        if graph.nodes.len() >= NODE_LIMIT {
            break;
        }
        if !visited.insert(id.clone()) {
            continue;
        }
        let Lookup::Found(object, nav) = resources.get(&id).await else {
            continue;
        };
        let Some(node) = graph.node(&nav, &id, "") else {
            break;
        };
        let spec = &object.data["spec"];

        for listener in array(&spec["listeners"]).filter_map(|listener| listener["name"].as_str()) {
            if let Some(listener) = graph.node(&nav, &id, listener) {
                graph.edge(&node, &listener, "ownership");
            }
        }
        for attachment in parents(&id, &object) {
            if let Lookup::Found(parent, target) = resources.get(&attachment.parent).await {
                graph.attachment(&attachment, &parent, &target, &node);
                queue.push_back((attachment.parent, false));
            }
        }
        if expand_children {
            for (child, attachment) in resources.children(&id).await {
                if let Lookup::Found(_, target) = resources.get(&child).await {
                    if let Some(child_node) = graph.node(&target, &child, "") {
                        graph.attachment(&attachment, &object, &nav, &child_node);
                        queue.push_back((child, true));
                    }
                }
            }
        }
        for (_, target) in targets(&id, spec) {
            let grants = resources.grants(&id, &target).await;
            for (grant, _) in grants.related {
                if let Some((_, nav)) = resources.resource(&grant) {
                    if let Some(grant_node) = graph.node(&nav, &grant, "") {
                        graph.edge(&node, &grant_node, "reference");
                    }
                }
            }
            if grants.allowed == Some(true) {
                if let Lookup::Found(_, target_nav) = resources.get(&target).await {
                    if let Some(target_node) = graph.node(&target_nav, &target, "") {
                        graph.edge(&node, &target_node, "reference");
                    }
                }
            }
        }
    }
    graph.result
}
