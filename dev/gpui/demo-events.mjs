// Dump the web app's mock cluster as the backend events k7s-gpui consumes, so
// the GPUI front end can run and be screenshotted without a cluster:
//
//   node --import ./dev/gpui/ts-resolve.mjs dev/gpui/demo-events.mjs > /tmp/demo.json
//   K7S_DEMO=/tmp/demo.json cargo run --manifest-path crates/k7s-gpui/Cargo.toml
//
// Events are [name, payload] pairs, exactly as the backend emits them.
import { KIND_META } from "../../src/lib/kinds.ts";
import { MOCK_CUSTOM_KINDS, buildCustomRows, buildKindRows, mockPodUsage } from "../../src/providers/mock/data.ts";
import { yamlForGeneric, yamlForPodName } from "../../src/providers/mock/yaml.ts";

const cid = process.argv[2] ?? "kind-k7s-demo";
const events = [];
const emit = (name, payload) => events.push([`${name}:${cid}`, payload]);

// Not a backend event: the YAML the detail pane shows for each row in demo
// mode, keyed "kind/uid", since there is no API server to ask.
const yaml = {};
const record = (kind, rows) => {
  for (const r of rows) {
    yaml[`${kind}/${r.uid}`] = kind === "pods" ? yamlForPodName(r.name) : yamlForGeneric(kind, r.namespace, r.name);
  }
};

const health = {};
let podMetrics = {};
let nodeCounts = {};
for (const kind of Object.keys(KIND_META)) {
  if (kind === "problems" || kind === "overview") continue;
  const rows = buildKindRows(kind, cid);
  emit("resource-update", { kind, rows });
  record(kind, rows);
  if (kind === "pods") {
    podMetrics = Object.fromEntries(rows.flatMap((row) => {
      const key = `${row.namespace}/${row.name}`;
      const usage = mockPodUsage(key);
      return usage ? [[key, usage]] : [];
    }));
  }
  if (kind === "nodes") {
    nodeCounts = { nodesReady: rows.filter((row) => row.cells[1]?.text === "Ready").length, nodesTotal: rows.length };
  }
  health[kind] = { state: "live", retries: 0 };
}
emit("custom-kinds", MOCK_CUSTOM_KINDS);
for (const ck of MOCK_CUSTOM_KINDS) {
  const rows = buildCustomRows(ck.id);
  emit("resource-update", { kind: ck.id, rows });
  record(ck.id, rows);
}
emit("demo-yaml", yaml);
// One kind the demo credentials can't list, so the forbidden state shows.
health.secrets = { state: "forbidden", retries: 1 };
emit("resource-update", { kind: "secrets", rows: [] });
emit("watcher-status", health);
emit("watch-status", Object.keys(health).length);
emit("cluster-status", {
  connected: true, version: "v1.31.2", apiLatencyMs: 23, ...nodeCounts,
  cpuPercent: 41, memPercent: 63, stale: false, lastSeenMs: Date.now(),
});
emit("pod-metrics", podMetrics);
process.stdout.write(JSON.stringify(events));
