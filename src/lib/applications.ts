import type { Cell, CustomKind, KindId, NavTarget, Row, Tone, Topology, TopologyEdge, TopologyNode } from "../providers/types";
import { kindMeta, navIdForKind } from "./kinds";

const INSTANCE = "app.kubernetes.io/instance";
const NAME = "app.kubernetes.io/name";
const VERSION = "app.kubernetes.io/version";
const MANAGER = "app.kubernetes.io/managed-by";
const WORKLOADS = new Set(["pods", "deployments", "replicasets", "statefulsets", "daemonsets", "jobs", "cronjobs", "replicationcontrollers"]);
const GRAPH_RESOURCES = 60;

interface Member {
  kind: KindId;
  row: Row;
}

interface Application {
  id: string;
  namespace: string;
  instance: string;
  members: Member[];
  health: Tone;
}

function applicationId(namespace: string, instance: string): string {
  return `${namespace}/${instance}`;
}

function resourceKey(kind: KindId, namespace: string, name: string): string {
  return `${kind}:${namespace}/${name}`;
}

/** The inventory uses the active cluster's retained rows and current Problems. */
export function deriveApplications(rows: Record<string, Row[]>, customKinds: CustomKind[]): Application[] {
  const groups = new Map<string, Application>();
  const byResource = new Map<string, Application>();
  for (const [kind, resources] of Object.entries(rows)) {
    for (const row of resources) {
      const instance = row.labels?.[INSTANCE];
      if (!instance || !row.namespace) continue;
      const namespace = row.namespace;
      const id = applicationId(namespace, instance);
      let group = groups.get(id);
      if (!group) {
        group = { id, namespace, instance, members: [], health: "muted" };
        groups.set(id, group);
      }
      group.members.push({ kind, row });
      if (WORKLOADS.has(kind)) group.health = "ok";
      byResource.set(resourceKey(kind, namespace, row.name), group);
    }
  }
  for (const problem of rows.problems ?? []) {
    const ref = problem.involved;
    // Historical warning events remain after the current workload recovers.
    if (!ref?.namespace || problem.cells[1]?.text === "Event") continue;
    const kind = navIdForKind(ref.kind, ref.apiVersion, customKinds);
    if (!kind) continue;
    const group = byResource.get(resourceKey(kind, ref.namespace, ref.name));
    if (!group) continue;
    const tone = problem.cells[0]?.tone;
    if (tone === "err" || (tone === "warn" && group.health !== "err")) group.health = tone;
  }
  return [...groups.values()].sort((a, b) => a.instance.localeCompare(b.instance) || a.namespace.localeCompare(b.namespace));
}

function labels(members: Member[], key: string): string {
  const values = new Set(members.flatMap(({ row }) => row.labels?.[key] || []));
  return [...values].sort().join(", ") || "—";
}

function cell(text: string, tone: Tone = "secondary"): Cell {
  return { text, tone };
}

export function applicationRow(app: Application): Row {
  const pods = app.members.filter(({ kind }) => kind === "pods").length;
  const health = app.health === "err" ? "Unhealthy" : app.health === "warn" ? "Degraded" : app.health === "ok" ? "Healthy" : "—";
  return {
    uid: app.id,
    name: app.instance,
    namespace: app.namespace,
    cells: [
      cell(app.instance, "primary"),
      cell(app.namespace, "muted"),
      cell(labels(app.members, NAME)),
      cell(labels(app.members, VERSION)),
      cell(labels(app.members, MANAGER)),
      { ...cell(String(app.members.length)), sort: app.members.length },
      { ...cell(String(pods)), sort: pods },
      { ...cell(health, app.health), dot: app.health !== "muted" },
    ],
  };
}

/** Match a Helm release through its owned live objects' instance labels. */
export function helmApplications(apps: Application[], release: Row): NavTarget[] {
  if (!release.namespace) return [];
  return apps.filter((app) => app.members.some(({ row }) => {
    const ownerName = row.annotations?.["meta.helm.sh/release-name"];
    const ownerNamespace = row.annotations?.["meta.helm.sh/release-namespace"];
    if (ownerName || ownerNamespace) {
      return ownerName === release.name && ownerNamespace === release.namespace;
    }
    return row.labels?.[MANAGER] === "Helm" && app.namespace === release.namespace && app.instance === release.name;
  })).map((app) => ({ kind: "applications", namespace: app.namespace, name: app.instance }));
}

export function applicationTopology(app: Application, customKinds: CustomKind[]): Topology {
  const root = `application:${app.id}`;
  const nodes: TopologyNode[] = [{ id: root, name: app.instance, namespace: app.namespace, kind: "Application", nav: "applications" }];
  const edges: TopologyEdge[] = [];
  // Keep controllers and Services visible first for large applications.
  const members = [...app.members].sort((a, b) =>
    Number(a.kind === "pods") - Number(b.kind === "pods") ||
    a.kind.localeCompare(b.kind) || a.row.name.localeCompare(b.row.name),
  ).slice(0, GRAPH_RESOURCES);
  const membersByUid = new Map(members.map(({ kind, row }) => [row.uid, resourceKey(kind, app.namespace, row.name)]));
  const pods = members.filter(({ kind }) => kind === "pods");
  for (const { kind, row } of members) {
    const id = resourceKey(kind, app.namespace, row.name);
    nodes.push({ id, kind: kindMeta(kind, customKinds)?.label ?? kind, nav: kind, name: row.name, namespace: app.namespace });
    const parents = (row.owners ?? []).flatMap((owner) => membersByUid.get(owner) ?? []);
    for (const parent of parents.length ? parents : [root]) {
      edges.push({ from: parent, to: id, rel: parents.length ? "ownership" : "reference" });
    }
    if (kind === "services" && row.selector) {
      const selector = Object.entries(row.selector);
      for (const { row: pod } of pods) {
        if (selector.length && selector.every(([key, value]) => pod.labels?.[key] === value)) {
          edges.push({ from: id, to: resourceKey("pods", app.namespace, pod.name), rel: "reference" });
        }
      }
    }
  }
  return { nodes, edges, omitted: app.members.length - members.length };
}
