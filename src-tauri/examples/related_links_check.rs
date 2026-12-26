//! Live verification of the reference links (B40) against a real cluster:
//!
//!   KUBECONFIG=/path/to/kubeconfig cargo run --example related_links_check
//!
//! Read-only. The point of B40 was that references the UI renders should be
//! *openable*, so this checks the links rather than just the new tables: it
//! gathers a real pod's properties and asserts every nav target it produces
//! points at an object that actually exists, resolving each one against the API.
//! A link to a 404 would be worse than the plain text it replaced.

use k7s_lib::kube::helm;
use k7s_lib::kube::mappers::{map_replicaset, map_storageclass};
use k7s_lib::kube::dto::NavTarget;
use k7s_lib::kube::properties::{gather, Body};
use k8s_openapi::api::apps::v1::ReplicaSet;
use k8s_openapi::api::core::v1::{PersistentVolume, PersistentVolumeClaim, Pod, Secret};
use k8s_openapi::api::storage::v1::StorageClass;
use kube::api::{Api, ApiResource, DynamicObject, ListParams};
use kube::core::GroupVersionKind;
use kube::{Client, ResourceExt};

/// The GVK behind each nav id we can emit, for resolving a target back to a real
/// object. Mirrors `resource_for` in commands.rs.
fn gvk_for(kind: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match kind {
        "pods" => ("", "v1", "Pod"),
        "services" => ("", "v1", "Service"),
        "endpoints" => ("", "v1", "Endpoints"),
        "endpointslices" => ("discovery.k8s.io", "v1", "EndpointSlice"),
        "serviceaccounts" => ("", "v1", "ServiceAccount"),
        "ingressclasses" => ("networking.k8s.io", "v1", "IngressClass"),
        "configmaps" => ("", "v1", "ConfigMap"),
        "secrets" => ("", "v1", "Secret"),
        "persistentvolumeclaims" => ("", "v1", "PersistentVolumeClaim"),
        "persistentvolumes" => ("", "v1", "PersistentVolume"),
        "storageclasses" => ("storage.k8s.io", "v1", "StorageClass"),
        "nodes" => ("", "v1", "Node"),
        "deployments" => ("apps", "v1", "Deployment"),
        "replicasets" => ("apps", "v1", "ReplicaSet"),
        "statefulsets" => ("apps", "v1", "StatefulSet"),
        "roles" => ("rbac.authorization.k8s.io", "v1", "Role"),
        "clusterroles" => ("rbac.authorization.k8s.io", "v1", "ClusterRole"),
        "rolebindings" => ("rbac.authorization.k8s.io", "v1", "RoleBinding"),
        "clusterrolebindings" => ("rbac.authorization.k8s.io", "v1", "ClusterRoleBinding"),
        // B80 kind sweep — the pod panel now links to these, so a 404 here would
        // fail the pod-panel walk too.
        "horizontalpodautoscalers" => ("autoscaling", "v2", "HorizontalPodAutoscaler"),
        "poddisruptionbudgets" => ("policy", "v1", "PodDisruptionBudget"),
        "networkpolicies" => ("networking.k8s.io", "v1", "NetworkPolicy"),
        "resourcequotas" => ("", "v1", "ResourceQuota"),
        "limitranges" => ("", "v1", "LimitRange"),
        "mutatingwebhookconfigurations" => ("admissionregistration.k8s.io", "v1", "MutatingWebhookConfiguration"),
        "validatingwebhookconfigurations" => ("admissionregistration.k8s.io", "v1", "ValidatingWebhookConfiguration"),
        _ => return None,
    })
}

/// Resolve a nav target against the API — does the thing we'd navigate to exist?
async fn resolves(client: &Client, t: &NavTarget) -> bool {
    let Some((g, v, k)) = gvk_for(&t.kind) else { return false };
    let ar = ApiResource::from_gvk_with_plural(&GroupVersionKind::gvk(g, v, k), &t.kind);
    let api: Api<DynamicObject> = match &t.namespace {
        Some(ns) => Api::namespaced_with(client.clone(), ns, &ar),
        None => Api::all_with(client.clone(), &ar),
    };
    api.get(&t.name).await.is_ok()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let client = Client::try_default().await?;

    // ---- the two new tables ----
    let rss: Api<ReplicaSet> = Api::all(client.clone());
    let rs_list = rss.list(&ListParams::default()).await?;
    let live = rs_list.items.iter().filter(|r| r.spec.as_ref().and_then(|s| s.replicas).unwrap_or(0) > 0).count();
    println!("ReplicaSets: {} total, {live} with desired > 0 ({} superseded generations)", rs_list.items.len(), rs_list.items.len() - live);
    for r in rs_list.items.iter().take(3) {
        let row = map_replicaset(r);
        println!("  {:<44} {:>3} {:>3} {:>3}", row.name, row.cells[2].text, row.cells[3].text, row.cells[4].text);
    }
    assert_eq!(map_replicaset(&rs_list.items[0]).cells.len(), 6);

    let scs: Api<StorageClass> = Api::all(client.clone());
    let sc_list = scs.list(&ListParams::default()).await?;
    println!("\nStorageClasses ({}):", sc_list.items.len());
    for s in &sc_list.items {
        let row = map_storageclass(s);
        println!("  {:<24} {:<26} {:<8} {}", row.cells[0].text, row.cells[1].text, row.cells[2].text, row.cells[3].text);
        assert!(row.namespace.is_none(), "StorageClasses are cluster-scoped");
    }
    assert!(
        sc_list.items.iter().any(|s| s.metadata.annotations.as_ref()
            .and_then(|a| a.get("storageclass.kubernetes.io/is-default-class")).is_some_and(|v| v == "true")),
        "freya's local-path is the default class"
    );

    // ---- every link a real pod's properties emit must resolve ----
    // Prefer a pod with the most references — volumes plus image pull secrets
    // and env/envFrom ConfigMap/Secret sources (B46) — since that's where the
    // links live.
    let pods: Api<Pod> = Api::all(client.clone());
    let all = pods.list(&ListParams::default()).await?;
    let refs = |p: &Pod| -> usize {
        let spec = p.spec.as_ref();
        let volumes = spec.and_then(|s| s.volumes.as_ref()).map(|v| v.len()).unwrap_or(0);
        let secrets = spec.and_then(|s| s.image_pull_secrets.as_ref()).map(|x| x.len()).unwrap_or(0);
        let envs = spec
            .map(|s| {
                s.containers
                    .iter()
                    .map(|c| {
                        let keyed = c
                            .env
                            .as_ref()
                            .map(|e| {
                                e.iter()
                                    .filter(|x| {
                                        x.value_from
                                            .as_ref()
                                            .is_some_and(|v| v.config_map_key_ref.is_some() || v.secret_key_ref.is_some())
                                    })
                                    .count()
                            })
                            .unwrap_or(0);
                        keyed + c.env_from.as_ref().map(|e| e.len()).unwrap_or(0)
                    })
                    .sum::<usize>()
            })
            .unwrap_or(0);
        volumes + secrets + envs
    };
    let target = all.items.iter().max_by_key(|p| refs(p)).expect("the cluster has pods");
    let ns = target.namespace().unwrap_or_default();
    println!("\nchecking every link the properties panels emit:");

    let mut checked = 0usize;
    let mut broken = Vec::new();

    // Every gatherer that emits links, not just the pod panel: the Service and
    // StatefulSet tables were wired later and are easy to leave behind.
    let mut panels: Vec<(&str, String, String)> =
        vec![("pods", ns.clone(), target.name_any())];
    if let Some(s) = Api::<k8s_openapi::api::core::v1::Service>::all(client.clone())
        .list(&ListParams::default())
        .await?
        .items
        .into_iter()
        .find(|s| s.spec.as_ref().and_then(|sp| sp.selector.as_ref()).is_some())
    {
        panels.push(("services", s.namespace().unwrap_or_default(), s.name_any()));
    }
    // Prefer a StatefulSet that actually declares storage — its claim/volume/class
    // links are the ones worth checking, and a StatefulSet without templates
    // exercises none of them.
    let stss = Api::<k8s_openapi::api::apps::v1::StatefulSet>::all(client.clone())
        .list(&ListParams::default())
        .await?
        .items;
    let with_storage = stss.iter().find(|s| {
        s.spec
            .as_ref()
            .and_then(|sp| sp.volume_claim_templates.as_ref())
            .is_some_and(|t| !t.is_empty())
    });
    if let Some(s) = with_storage.or_else(|| stss.first()) {
        panels.push(("statefulsets", s.namespace().unwrap_or_default(), s.name_any()));
    }
    if let Some(i) = Api::<k8s_openapi::api::networking::v1::Ingress>::all(client.clone())
        .list(&ListParams::default())
        .await?
        .items
        .into_iter()
        .next()
    {
        panels.push(("ingresses", i.namespace().unwrap_or_default(), i.name_any()));
    }
    // B46: the storage kinds, ReplicaSets and Helm releases grew panels of their
    // own — walk them so their links (volume/class/claim, owner, mounted-by pods,
    // the Objects table) are checked too.
    if let Some(pvc) = Api::<PersistentVolumeClaim>::all(client.clone())
        .list(&ListParams::default())
        .await?
        .items
        .into_iter()
        .next()
    {
        panels.push(("persistentvolumeclaims", pvc.namespace().unwrap_or_default(), pvc.name_any()));
    }
    if let Some(pv) = Api::<PersistentVolume>::all(client.clone())
        .list(&ListParams::default())
        .await?
        .items
        .into_iter()
        .next()
    {
        // PVs are cluster-scoped; the gatherer ignores the namespace.
        panels.push(("persistentvolumes", String::new(), pv.name_any()));
    }
    if let Some(rs) = Api::<ReplicaSet>::all(client.clone())
        .list(&ListParams::default())
        .await?
        .items
        .into_iter()
        .next()
    {
        panels.push(("replicasets", rs.namespace().unwrap_or_default(), rs.name_any()));
    }
    // Prefer a release whose manifest installs objects we can link — one with a
    // Deployment/Service/ConfigMap in it — so the Objects table is exercised.
    let releases: Api<Secret> = Api::all(client.clone());
    let release_secrets = releases
        .list(&ListParams::default().fields(&format!("type={}", helm::RELEASE_SECRET_TYPE)))
        .await?;
    if let Some(rel) = release_secrets
        .items
        .iter()
        .filter_map(helm::decode_release)
        .max_by_key(|r| r.manifest.matches("kind: ").count())
    {
        panels.push(("helm", rel.namespace.clone(), rel.name.clone()));
    }
    // B49: the ServiceAccount panel walks the RBAC chain (bindings → roles), so
    // it joins the walk. Prefer the freya `prometheus` SA the backlog names.
    let sas: Api<k8s_openapi::api::core::v1::ServiceAccount> = Api::all(client.clone());
    let sa_list = sas.list(&ListParams::default()).await?;
    if let Some(sa) = sa_list
        .items
        .iter()
        .find(|s| s.metadata.name.as_deref() == Some("prometheus"))
        .or_else(|| sa_list.items.first())
    {
        panels.push(("serviceaccounts", sa.namespace().unwrap_or_default(), sa.name_any()));
    }
    // B80 kind sweep: the new panels emit links (HPA→workload, PDB/NetworkPolicy
    // →pods, namespace→quota/limits, webhook→service), so they join the walk.
    // Each is best-effort — a cluster without one simply skips.
    let hpas: Api<k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler> = Api::all(client.clone());
    if let Some(h) = hpas.list(&ListParams::default()).await?.items.into_iter().next() {
        panels.push(("horizontalpodautoscalers", h.namespace().unwrap_or_default(), h.name_any()));
    }
    let pdbs: Api<k8s_openapi::api::policy::v1::PodDisruptionBudget> = Api::all(client.clone());
    if let Some(p) = pdbs.list(&ListParams::default()).await?.items.into_iter().next() {
        panels.push(("poddisruptionbudgets", p.namespace().unwrap_or_default(), p.name_any()));
    }
    let nps: Api<k8s_openapi::api::networking::v1::NetworkPolicy> = Api::all(client.clone());
    if let Some(np) = nps.list(&ListParams::default()).await?.items.into_iter().next() {
        panels.push(("networkpolicies", np.namespace().unwrap_or_default(), np.name_any()));
    }
    let rqs: Api<k8s_openapi::api::core::v1::ResourceQuota> = Api::all(client.clone());
    if let Some(rq) = rqs.list(&ListParams::default()).await?.items.into_iter().next() {
        panels.push(("resourcequotas", rq.namespace().unwrap_or_default(), rq.name_any()));
    }
    let lrs: Api<k8s_openapi::api::core::v1::LimitRange> = Api::all(client.clone());
    if let Some(lr) = lrs.list(&ListParams::default()).await?.items.into_iter().next() {
        panels.push(("limitranges", lr.namespace().unwrap_or_default(), lr.name_any()));
    }
    let mwcs: Api<k8s_openapi::api::admissionregistration::v1::MutatingWebhookConfiguration> = Api::all(client.clone());
    if let Some(w) = mwcs.list(&ListParams::default()).await?.items.into_iter().next() {
        panels.push(("mutatingwebhookconfigurations", String::new(), w.name_any()));
    }
    let vwcs: Api<k8s_openapi::api::admissionregistration::v1::ValidatingWebhookConfiguration> = Api::all(client.clone());
    if let Some(w) = vwcs.list(&ListParams::default()).await?.items.into_iter().next() {
        panels.push(("validatingwebhookconfigurations", String::new(), w.name_any()));
    }
    // Namespaces gained a panel (the quota fill) that links to its quotas.
    // Prefer a namespace that actually has a quota so those links are walked.
    let nss: Api<k8s_openapi::api::core::v1::Namespace> = Api::all(client.clone());
    let all_nss = nss.list(&ListParams::default()).await?.items;
    let mut chosen_ns = all_nss.first();
    for ns in &all_nss {
        let quotas: Api<k8s_openapi::api::core::v1::ResourceQuota> =
            Api::namespaced(client.clone(), &ns.name_any());
        if quotas.list(&ListParams::default()).await.map(|l| !l.items.is_empty()).unwrap_or(false) {
            chosen_ns = Some(ns);
            break;
        }
    }
    if let Some(ns) = chosen_ns {
        panels.push(("namespaces", String::new(), ns.name_any()));
    }

    for (kind, pns, pname) in &panels {
    let props = gather(client.clone(), kind, pns, pname).await?;
    println!("  -- {kind} {pns}/{pname}");
    for section in &props.sections {
        match &section.body {
            Body::Fields { fields } => {
                for f in fields {
                    if let Some(t) = &f.nav {
                        let ok = resolves(&client, t).await;
                        println!("  [{}] {:<16} → {} {} {}", section.title, f.label, t.kind, t.name, if ok { "✓" } else { "✗" });
                        checked += 1;
                        if !ok { broken.push(format!("{}/{}", t.kind, t.name)); }
                    }
                }
            }
            Body::Table { rows, .. } => {
                for row in rows {
                    for cell in row {
                        if let Some(t) = &cell.nav {
                            let ok = resolves(&client, t).await;
                            println!("  [{}] {:<16} → {} {} {}", section.title, cell.text, t.kind, t.name, if ok { "✓" } else { "✗" });
                            checked += 1;
                            if !ok { broken.push(format!("{}/{}", t.kind, t.name)); }
                        }
                    }
                }
            }
            Body::Chips { .. } => {}
        }
    }
    }

    println!("\n{checked} link(s) checked, {} broken", broken.len());
    assert!(checked > 0, "the pod panel must emit some links, or B40 did nothing");
    assert!(broken.is_empty(), "every link must resolve; broken: {broken:?}");

    println!("\nReference links OK.");
    Ok(())
}
