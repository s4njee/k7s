#!/usr/bin/env node
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

const names = [
  "01-pods-table", "02-logs", "03-properties", "04-yaml", "05-shell", "06-metrics",
  "07-cluster-overview", "08-problems", "09-deployments", "10-helm-releases",
  "11-port-forwards", "12-command-palette", "13-kubectl-terminal", "14-events-tab",
  "15-topology-tab", "16-diff-tab", "17-settings-panel",
].map((name) => `${name}.png`);
const output = resolve(process.env.K7S_WIKI_SCREENSHOTS ?? "wiki/public/screenshots");
const { values } = parseArgs({
  options: {
    check: { type: "boolean" },
    app: { type: "string" },
    kubeconfig: { type: "string" },
    context: { type: "string" },
  },
});

function verify(directory) {
  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  for (const name of names) {
    const image = readFileSync(join(directory, name));
    assert(image.length > 24 && image.subarray(0, 8).equals(signature), `${name} is missing a PNG frame`);
    assert(image.readUInt32BE(16) >= 800 && image.readUInt32BE(20) >= 450, `${name} is smaller than a GPUI window`);
  }
  console.log(`Verified ${names.length} wiki screenshots`);
}

if (values.check) {
  verify(output);
} else {
  assert(process.platform === "darwin" && values.app && values.kubeconfig && values.context?.startsWith("kind-"),
    "Usage on macOS: node dev/wiki-shots.mjs --app <snapshot executable> --kubeconfig <fixture file> --context <kind context>");
  const fixture = mkdtempSync(join(tmpdir(), "k7s-wiki-shots-"));
  try {
    const staged = join(fixture, "screenshots");
    const prefs = join(fixture, "prefs");
    const kubeconfig = join(fixture, "kubeconfig");
    mkdirSync(staged);
    mkdirSync(prefs);
    writeFileSync(join(prefs, "prefs.json"), JSON.stringify({ shellCommand: "/bin/sh" }));
    const config = execFileSync("kubectl", [
      "--kubeconfig", resolve(values.kubeconfig), "--context", values.context,
      "config", "view", "--minify", "--flatten", "--raw",
    ], { timeout: 15_000 });
    writeFileSync(kubeconfig, config, { mode: 0o600 });
    const env = {
      ...process.env,
      HOME: fixture,
      SHELL: "/bin/sh",
      KUBECONFIG: kubeconfig,
      K7S_CONFIG_DIR: prefs,
      K7S_WIKI_CAPTURE_CONTEXT: values.context,
      K7S_WIKI_CAPTURE_DIR: staged,
    };
    delete env.K7S_DEMO;
    const result = spawnSync(resolve(values.app), [], { env, timeout: 300_000, stdio: "inherit" });
    if (result.error) throw result.error;
    assert.equal(result.status, 0, "The native app failed to capture the wiki");
    verify(staged);
    mkdirSync(output, { recursive: true });
    for (const name of names) copyFileSync(join(staged, name), join(output, name));
  } finally {
    rmSync(fixture, { recursive: true, force: true });
  }
}
