#!/usr/bin/env node
import { spawn } from "node:child_process";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const url = `http://127.0.0.1:${process.env.PORT ?? "5199"}`;
const out = process.env.K7S_WIKI_SCREENSHOTS ?? "wiki/public/screenshots";
const executable = process.env.CHROME_BIN ?? (process.platform === "darwin"
  ? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" : "google-chrome");
const width = 1440;
const height = 900;

const podTab = (tab) => `await nav("Pods"); await row(5); await detail(${JSON.stringify(tab)});`;
const shots = [
  ["01-pods-table", 'await nav("Pods"); await rowReady(0);'],
  ["02-logs", podTab("Logs")],
  ["03-properties", podTab("Properties")],
  ["04-yaml", podTab("YAML")],
  ["05-shell", podTab("Shell")],
  ["06-metrics", 'await nav("Nodes"); await row(0); await detail("Metrics");'],
  ["07-cluster-overview", 'await nav("Overview"); await find(() => document.querySelector("h2"));'],
  ["08-problems", 'await nav("Problems"); await find(() => document.querySelector("table"));'],
  ["09-deployments", 'await nav("Deployments"); await rowReady(0);'],
  ["10-helm-releases", 'await nav("Releases"); await row(0); await detail("Properties");'],
  ["11-port-forwards", 'await open("[aria-label=\'manage port forwards\']", "[aria-label=\'port forwards\']");'],
  ["12-command-palette", 'key("k", true); await find(() => document.querySelector("[role=combobox]"));'],
  ["13-kubectl-terminal", 'key("t", true); await find(() => document.querySelector(".xterm"));'],
  ["14-events-tab", podTab("Events")],
  ["15-topology-tab", podTab("Topology")],
  ["16-diff-tab", podTab("Diff")],
  ["17-settings-panel", 'await open("[aria-label=settings]", "[aria-label=settings-title], [aria-labelledby=settings-title]");'],
];

const helpers = `
  const find = async (match) => {
    for (let attempt = 0; attempt < 100; attempt++) {
      const element = match();
      if (element) return element;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    throw new Error("No match for " + match);
  };
  const nav = async (label) => {
    const button = await find(() => [...document.querySelectorAll("[role=navigation] button")].find(
      (entry) => [...entry.children].some((child) => child.textContent === label),
    ));
    button.click();
    await find(() => button.getAttribute("aria-current") === "page");
  };
  const rowReady = (index) => find(() => document.querySelector('tbody tr[data-row-index="' + index + '"]'));
  const row = async (index) => (await rowReady(index)).click();
  const detail = async (label) => {
    const tab = await find(() => [...document.querySelectorAll("[role=tab]")].find((element) => element.textContent === label));
    tab.click();
    await find(() => tab.getAttribute("aria-selected") === "true");
  };
  const key = (key, metaKey = false) => document.dispatchEvent(new KeyboardEvent("keydown", { key, metaKey, bubbles: true }));
  const open = async (trigger, result) => {
    (await find(() => document.querySelector(trigger))).click();
    await find(() => document.querySelector(result));
  };
`;

async function target(profile, chrome) {
  const deadline = Date.now() + 30_000;
  let lastError;
  while (Date.now() < deadline) {
    if (chrome.exitCode !== null || chrome.signalCode !== null) {
      throw new Error(`Chrome exited during startup (${chrome.exitCode ?? chrome.signalCode}).`);
    }
    try {
      const [port] = (await readFile(join(profile, "DevToolsActivePort"), "utf8")).split("\n");
      const response = await fetch(`http://127.0.0.1:${port}/json/list`, {
        signal: AbortSignal.timeout(1000),
      });
      if (!response.ok) throw new Error(`Chrome's target list returned HTTP ${response.status}.`);
      const pages = await response.json();
      const page = pages.find((item) => item.type === "page" && item.webSocketDebuggerUrl);
      if (page) return page.webSocketDebuggerUrl;
    } catch (error) {
      lastError = error;
    }
    await sleep(200);
  }
  throw new Error("Chrome did not expose a debugging target within 30 seconds.", { cause: lastError });
}

async function session(address) {
  const ws = new WebSocket(address);
  await new Promise((resolve, reject) => {
    ws.addEventListener("open", resolve, { once: true });
    ws.addEventListener("error", reject, { once: true });
  });

  let next = 0;
  const pending = new Map();
  ws.addEventListener("message", ({ data }) => {
    const message = JSON.parse(data);
    const callback = pending.get(message.id);
    if (!callback) return;
    pending.delete(message.id);
    if (message.error) callback.reject(new Error(message.error.message));
    else callback.resolve(message.result);
  });
  ws.addEventListener("close", () => {
    for (const entry of pending.values()) entry.reject(new Error("Chrome closed the debugger."));
    pending.clear();
  });
  return {
    close: () => ws.close(),
    send: (method, params = {}) => new Promise((resolve, reject) => {
      const id = ++next;
      pending.set(id, { resolve, reject });
      ws.send(JSON.stringify({ id, method, params }));
    }),
  };
}

async function main() {
  const profile = await mkdtemp(join(tmpdir(), "k7s-wiki-shots-"));
  const chrome = spawn(executable, [
    "--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    `--window-size=${width},${height}`, "--hide-scrollbars",
    "--no-first-run", "--no-default-browser-check", "about:blank",
  ], { stdio: ["ignore", "ignore", "pipe"] });
  let chromeLog = "";
  chrome.stderr.setEncoding("utf8").on("data", (chunk) => {
    chromeLog = (chromeLog + chunk).slice(-8192);
  });
  const launchFailure = new Promise((_, reject) => chrome.once("error", reject));
  let client;
  try {
    await mkdir(out, { recursive: true });
    client = await session(await Promise.race([target(profile, chrome), launchFailure]));
    const { send } = client;
    await send("Page.enable");
    await send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 2, mobile: false });
    await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "light" }] });
    await send("Page.addScriptToEvaluateOnNewDocument", { source: 'localStorage.setItem("k7s.theme", "light");' });

    for (const [name, script] of shots) {
      const navigation = await send("Page.navigate", { url });
      if (navigation.errorText) throw new Error(`Could not open the local docs fixture: ${navigation.errorText}`);
      let ready = false;
      for (let attempt = 0; attempt < 80 && !ready; attempt++) {
        const result = await send("Runtime.evaluate", {
          expression: '!!document.querySelector("[role=navigation]")',
          returnByValue: true,
        }).catch(() => null);
        ready = result?.result?.value === true;
        if (!ready) await sleep(100);
      }
      if (!ready) throw new Error("The demo navigation did not render.");
      const result = await send("Runtime.evaluate", {
        expression: `(async () => { ${helpers}\n${script}\nawait document.fonts.ready; })()`,
        awaitPromise: true,
      });
      if (result.exceptionDetails) {
        throw new Error(`${name}: ${result.exceptionDetails.exception?.description ?? result.exceptionDetails.text}`);
      }
      await sleep(350);
      const { data } = await send("Page.captureScreenshot", { format: "png" });
      await writeFile(join(out, `${name}.png`), Buffer.from(data, "base64"));
      console.log(`Captured ${name}.png`);
    }
  } catch (error) {
    if (chromeLog.trim()) console.error(chromeLog.trimEnd());
    throw error;
  } finally {
    client?.close();
    chrome.kill();
    await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 150 });
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
