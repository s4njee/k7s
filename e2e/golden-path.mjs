/**
 * Packaged-app golden path (B83): drives the built k7s binary through the
 * WebDriver session tauri-driver serves, against the kind fixture cluster.
 *
 *   connect → overview → pod → logs → YAML dry run → safe mutation → recovery
 *   after a simulated outage.
 *
 * Run via dev/e2e.mjs (which starts tauri-driver), or directly once a driver is
 * on 127.0.0.1:4444:
 *
 *   node e2e/golden-path.mjs --app src-tauri/target/release/k7s [--skip-outage]
 *
 * Every step is recorded to e2e-results.json (the flake ledger for the nightly
 * job); a step that times out fails red. The outage step stops and starts the
 * kind control-plane container to simulate the API going away — the B74-L stale
 * badge must appear and then clear on recovery.
 */

import { execFileSync } from "node:child_process";
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { remote } from "webdriverio";

const APP = resolve(process.argv.find((a, i) => process.argv[i - 1] === "--app") ?? "src-tauri/target/release/k7s");
const SKIP_OUTAGE = process.argv.includes("--skip-outage");
const DRIVER_PORT = Number(process.env.TAURI_DRIVER_PORT ?? "4444");

/** The kind cluster's control-plane container name (cluster name + -control-plane). */
const CLUSTER_CONTAINER = process.env.K7S_E2E_CLUSTER ?? "k7s-dev-control-plane";
const CONTEXT = "kind-k7s-dev";

const steps = [];

function kubectl(...args) {
  return execFileSync("kubectl", ["--context", CONTEXT, "--namespace", "prod", ...args], {
    encoding: "utf8",
    timeout: 120000,
  }).trim();
}

function record(name, fn) {
  const start = Date.now();
  return fn()
    .then(() => {
      steps.push({ name, status: "pass", duration_ms: Date.now() - start });
      console.log(`  PASS   ${name}`);
    })
    .catch((e) => {
      steps.push({ name, status: "fail", duration_ms: Date.now() - start, error: String(e?.message ?? e) });
      console.error(`  FAIL   ${name}: ${e?.message ?? e}`);
      throw e;
    });
}

async function main() {
  console.log(`app: ${APP}`);
  console.log(`driver: 127.0.0.1:${DRIVER_PORT}`);
  console.log("connecting to tauri-driver…");

  let browser;
  try {
    await record("webdriver-session", async () => {
      browser = await remote({
        hostname: "127.0.0.1",
        port: DRIVER_PORT,
        logLevel: "error",
        capabilities: {
          "tauri:options": { application: APP },
        },
      });
    });

    async function displayed(selector, timeout = 15000) {
      const el = await browser.$(selector);
      await el.waitForDisplayed({ timeout });
      return el;
    }

    function nav(label) {
      return displayed(`//*[@role="navigation"]//button[span[.=${JSON.stringify(label)}]]`);
    }

    // ---- connect (the app auto-connects the kubeconfig's current context) ----
    await record("connect", async () => {
      await displayed(`//span[.="kubectl ctx: ${CONTEXT}"]`, 45000);
    });

    // ---- overview ----
    await record("overview", async () => {
      await (await nav("Overview")).click();
      await displayed('//*[@aria-current="page" and span[.="Overview"]]');
      await displayed('//h2[.="Capacity"]');
      await displayed('//span[.="nodes 1/1 ready"]');
    });

    let selectedPod = "";
    await record("pod", async () => {
      kubectl("rollout", "status", "deployment/bifrost-gateway", "--timeout=90s");
      selectedPod = kubectl("get", "pods", "-l", "app=bifrost-gateway",
        "-o", "jsonpath={.items[0].metadata.name}");
      assert.ok(selectedPod, "fixture pod is present");
      await (await nav("Pods")).click();
      await (await displayed(`//table//td[.=${JSON.stringify(selectedPod)}]`, 20000)).click();
      await displayed(`//*[@title=${JSON.stringify(selectedPod)}]`);
    });

    await record("logs", async () => {
      await displayed('//*[@role="tab" and @aria-selected="true" and .="Logs"]');
      await displayed('//*[@role="tabpanel"]//*[contains(text(), "gateway route matched /api")]', 25000);
    });

    await record("yaml-dry-run", async () => {
      const key = "k7s.io/e2e-preview";
      const manifest = JSON.parse(kubectl("get", "pod", selectedPod, "-o", "json"));
      manifest.metadata.annotations ??= {};
      assert.equal(manifest.metadata.annotations[key], undefined);
      manifest.metadata.annotations[key] = "preview-only";

      await (await displayed('//*[@role="tab" and .="YAML"]')).click();
      await displayed(`//*[@role="tabpanel"]//span[.="pods/prod/${selectedPod}.yaml"]`);
      await displayed('//*[@role="tabpanel"]//*[contains(@class, "cm-line") and contains(., "apiVersion:")]');
      await (await displayed('//button[.="✎ Edit"]')).click();
      const editor = await displayed('.cm-content[contenteditable="true"]');
      await editor.click();
      await browser.keys(["Control", "a", "NULL"]);
      await browser.execute((target, manifestText) => {
        const clipboard = new DataTransfer();
        clipboard.setData("text/plain", manifestText);
        target.dispatchEvent(new ClipboardEvent("paste", { clipboardData: clipboard, bubbles: true, cancelable: true }));
      }, editor, JSON.stringify(manifest, null, 2));
      await (await displayed('//button[contains(., "Preview changes")]')).click();
      await displayed('//button[.="Apply for real"]');
      await displayed('//*[@role="tabpanel"]//span[contains(text(), "k7s.io/e2e-preview: preview-only")]');
      await (await displayed('//button[.="Back to editing"]')).click();
      await (await displayed('//*[@role="tabpanel"]//button[.="Cancel"]')).click();
      const live = JSON.parse(kubectl("get", "pod", selectedPod, "-o", "json"));
      assert.equal(live.metadata.annotations?.[key], undefined);
    });

    await record("safe-mutation", async () => {
      const restartTime = () => JSON.parse(kubectl("get", "deployment", "valkyrie-api", "-o", "json"))
        .spec.template.metadata.annotations?.["kubectl.kubernetes.io/restartedAt"];
      const previous = restartTime();
      await (await nav("Deployments")).click();
      await (await displayed('//table//td[.="valkyrie-api"]', 20000)).click();
      await (await displayed('button[aria-label="actions"]')).click();
      await (await displayed('//button[normalize-space(.)="Restart…"]')).click();
      const dialog = '//*[@role="dialog" and @aria-label="confirm action"]';
      await (await displayed(`${dialog}//button[.="Restart"]`)).click();
      await browser.waitUntil(
        () => browser.execute(() => !document.querySelector('[role="dialog"][aria-label="confirm action"]')),
        { timeout: 10000, timeoutMsg: "restart confirmation did not close" },
      );
      assert.notEqual(restartTime(), previous, "rollout restart changed the live pod template");
    });

    // ---- recovery after a simulated outage (B74-L) ----
    if (!SKIP_OUTAGE) {
      await record("outage-recovery", async () => {
        const staleBadge = '//button[contains(., "stale · retry")]';
        execFileSync("docker", ["stop", CLUSTER_CONTAINER], { stdio: "pipe" });
        try {
          await displayed(staleBadge, 60000);
        } finally {
          // Bring the API back no matter how the assertion above went.
          execFileSync("docker", ["start", CLUSTER_CONTAINER], { stdio: "pipe" });
        }
        // Staleness clears automatically once the probe succeeds again.
        await (await browser.$(staleBadge)).waitForExist({ timeout: 120000, reverse: true });
        await displayed('//span[.="nodes 1/1 ready"]', 120000);
      });
    } else {
      steps.push({ name: "outage-recovery", status: "skip", duration_ms: 0 });
      console.log("  SKIP   outage-recovery (--skip-outage)");
    }

    console.log(`\ngolden path OK (${steps.filter((s) => s.status === "pass").length} steps passed)`);
  } catch (e) {
    // Re-throw after recording; the JSON ledger always lands.
    console.error(`\ngolden path FAILED: ${e?.message ?? e}`);
    process.exitCode = 1;
  } finally {
    writeFileSync("e2e-results.json", JSON.stringify({ date: new Date().toISOString(), steps }, null, 2));
    try {
      await browser?.deleteSession();
    } catch {
      /* the app may already be gone */
    }
  }
}

main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
