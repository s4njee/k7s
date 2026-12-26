#!/usr/bin/env node

import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, renameSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout } from "node:timers/promises";
import { parseArgs } from "node:util";

const { values } = parseArgs({
  options: { app: { type: "string" }, kubeconfig: { type: "string" }, context: { type: "string" }, output: { type: "string" } },
});
if (!values.app || !values.kubeconfig || !values.context) {
  console.error("Usage: node dev/gpui/e2e.mjs --app <snapshot app or executable> --kubeconfig <fixture file> --context <kind context> [--output <directory>]");
  process.exit(2);
}

const app = resolve(values.app);
const executable = app.endsWith(".app") ? join(app, "Contents", "MacOS", "k7s-gpui") : app;
const kubeconfig = resolve(values.kubeconfig);
assert(existsSync(executable), `App executable not found at ${executable}`);
assert(existsSync(kubeconfig), `Fixture kubeconfig not found at ${kubeconfig}`);
assert(values.context.startsWith("kind-"), "Choose an isolated kind context for this smoke test.");
const namespace = `k7s-native-e2e-${randomUUID().slice(0, 8)}`;
const name = "packaged-configmap";
const original = "native-smoke-initial";
const updated = "native-smoke-watcher-delta";

if (values.output) mkdirSync(resolve(values.output), { recursive: true });
const output = values.output
  ? mkdtempSync(join(resolve(values.output), "gpui-smoke-"))
  : mkdtempSync(join(tmpdir(), "k7s-gpui-smoke-"));
const logPath = join(output, "app.log");
const kube = (...args) => execFileSync("kubectl", [
  "--kubeconfig", kubeconfig, "--context", values.context, "--request-timeout=15s", ...args,
], { stdio: "inherit", timeout: 45000 });

let ownsNamespace = false;
let child;
let ended;
let exitError;
const waitForFile = async (filename) => {
  const path = join(output, filename);
  const deadline = Date.now() + 35000;
  while (!existsSync(path)) {
    if (exitError) throw exitError;
    if (child.exitCode !== null || child.signalCode !== null) {
      const report = join(output, "report.json");
      if (existsSync(report)) throw new Error(JSON.parse(readFileSync(report, "utf8")).error ?? `Missing ${filename}`);
      throw new Error(`The packaged app exited before producing ${filename}`);
    }
    if (Date.now() >= deadline) throw new Error(`Timed out waiting for ${filename}`);
    await setTimeout(100);
  }
  if (filename.endsWith(".json")) {
    await Promise.race([
      ended,
      setTimeout(5000, null, { ref: false }).then(() => { throw new Error("The app stayed open after writing its smoke report"); }),
    ]);
  }
  return path;
};

try {
  kube("create", "namespace", namespace);
  ownsNamespace = true;
  kube("-n", namespace, "create", "configmap", name, `--from-literal=proof=${original}`);
  const prefs = join(output, "prefs");
  mkdirSync(prefs);
  const env = {
    ...process.env,
    KUBECONFIG: kubeconfig,
    K7S_CONFIG_DIR: prefs,
    K7S_NATIVE_SMOKE_DIR: output,
    K7S_NATIVE_SMOKE_CONTEXT: values.context,
    K7S_NATIVE_SMOKE_NAMESPACE: namespace,
    K7S_NATIVE_SMOKE_CONFIGMAP: name,
    K7S_NATIVE_SMOKE_ORIGINAL: original,
    K7S_NATIVE_SMOKE_UPDATED: updated,
  };
  delete env.K7S_DEMO;
  delete env.K7S_SNAPSHOT;
  if (process.platform === "linux") {
    delete env.WAYLAND_DISPLAY;
    delete env.ZED_HEADLESS;
    assert(env.DISPLAY, "Run the Linux packaged smoke test under X11 or Xvfb");
  }
  const log = openSync(logPath, "wx");
  try {
    child = spawn(executable, [], { env, stdio: ["ignore", log, log] });
  } finally {
    closeSync(log);
  }
  ended = new Promise((resolveExit) => {
    child.once("error", (error) => { exitError = error; resolveExit(null); });
    child.once("exit", (code) => resolveExit(code));
  });
  await waitForFile("initial-yaml");
  kube("-n", namespace, "patch", "configmap", name, "--type=merge", "-p",
    JSON.stringify({ data: { proof: updated, secondKey: "watcher row changed from one key to two" } }));
  if (process.platform === "linux") {
    const window = readFileSync(await waitForFile("capture-ready"), "utf8");
    assert.match(window, /^0x[0-9a-f]+$/, "Expected the GPUI smoke window's X11 ID");
    const capture = join(output, "capture.png");
    execFileSync("import", ["-window", window, capture], { stdio: "inherit", timeout: 10000 });
    renameSync(capture, join(output, "configmap.png"));
  }
  const report = JSON.parse(readFileSync(await waitForFile("report.json"), "utf8"));
  assert(report.ok, report.error);
  assert.equal(await ended, 0);
  assert.equal(report.context, values.context);
  assert.equal(report.namespace, namespace);
  assert(report.watchCount > 0);
  assert(report.checks.includes("watcher delta"));
  const png = readFileSync(join(output, "configmap.png"));
  assert(png.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])), "Expected a rendered PNG");
  assert(png.readUInt32BE(16) >= 800 && png.readUInt32BE(20) >= 450, "Expected a full window frame");
  console.log(`Packaged GPUI smoke passed. Report, frame and log are in ${output}`);
} finally {
  if (child && child.exitCode === null && child.signalCode === null) {
    child.kill("SIGTERM");
  }
  if (ownsNamespace) kube("delete", "namespace", namespace, "--timeout=30s");
  console.log(`App log: ${logPath}`);
}
