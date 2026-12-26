import { useEffect, useRef, useState } from "react";
import type { Json, ResourceRef, TabResponse } from "../../../packages/k7s-extension-api";
import { getProvider } from "../../providers";
import { errDisplay } from "../../lib/errors";
import { relatedReferences, type ExtensionTab, type ExtensionWorkflow } from "../../lib/extensions";
import frameScript from "../../extensions/frame.js?raw";
import workerScript from "../../extensions/worker.js?raw";
import styles from "./ExtensionPane.module.css";

// The trusted inline script's hash is also in the parent Tauri CSP.
// A test compares both policies with the exact bytes imported above.
const frameHash = "sha256-CbeDosPfiojJxQ4ARRnB0P2yMmHgawwz2ylFn9YiJpg=";
const frameDocument = `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src '${frameHash}'; worker-src blob:; connect-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<style>
body { margin: 0; padding: 12px; font: 13px system-ui, sans-serif; color: #d8dbe5; background: #15161c; }
h1 { margin: 0 0 8px; font-size: 15px; }
p { margin: 0 0 12px; color: #b8bdcb; }
dl { display: grid; grid-template-columns: minmax(100px, 1fr) 2fr; gap: 8px; }
dt, dd { margin: 0; overflow-wrap: anywhere; }
</style></head><body><main></main><script>${frameScript}</script></body></html>`;

function matchesRef(left: unknown, right: ResourceRef): boolean {
  if (!left || typeof left !== "object") return false;
  const ref = left as Partial<ResourceRef>;
  return ref.kind === right.kind && ref.name === right.name && ref.namespace === right.namespace;
}

export function ExtensionPane({ tab, cid, kind, namespace, name }: ResourceRef & { tab: ExtensionTab; cid: string }) {
  const frame = useRef<HTMLIFrameElement>(null);
  const [status, setStatus] = useState<string | null>("Loading the extension…");

  useEffect(() => {
    const workflow = getProvider().extensions;
    const iframe = frame.current;
    if (!workflow || !iframe) return;
    const selection = { kind, namespace, name };
    const grants = tab.readKinds ?? [];
    const channel = new MessageChannel();
    let live = true;
    let delivered = false;
    let queries = 0;
    let ready = false;
    let timeout = setTimeout(() => setStatus("The extension frame could not start."), 12000);

    async function start(target: Window, provider: ExtensionWorkflow) {
      const [object, topology] = await Promise.all([
        provider.object(cid, selection),
        grants.length && namespace ? provider.topology(cid, selection).catch(() => null) : null,
      ]);
      if (!live) return;
      const refs = topology ? relatedReferences(selection, grants, topology) : [];
      channel.port1.onmessage = async ({ data }) => {
        if (!data || data.apiVersion !== 1 || !Number.isSafeInteger(data.id) || ++queries > 64) return;
        const reply = (value: { result: Json | ResourceRef[] } | { error: "forbidden" | "unavailable" }) => {
          if (live) channel.port1.postMessage({ apiVersion: 1, id: data.id, ...value } satisfies TabResponse);
        };
        if (data.method === "listRelated" && grants.includes(data.kind)) {
          reply({ result: refs.filter((ref) => ref.kind === data.kind) });
          return;
        }
        if (data.method === "get") {
          if (matchesRef(data.ref, selection)) {
            reply({ result: object });
            return;
          }
          const allowed = refs.find((ref) => matchesRef(data.ref, ref));
          if (allowed) {
            try {
              reply({ result: await provider.object(cid, allowed) });
            } catch {
              reply({ error: "unavailable" });
            }
            return;
          }
        }
        reply({ error: "forbidden" });
      };
      target.postMessage({
        type: "k7s-extension-start", bootstrap: workerScript, code: tab.code, selection, object,
      }, "*", [channel.port2]);
      delivered = true;
    }

    const message = (event: MessageEvent) => {
      const target = iframe.contentWindow;
      if (!target || event.source !== target || event.origin !== "null") return;
      if (event.data?.type === "k7s-extension-ready" && !ready) {
        ready = true;
        clearTimeout(timeout);
        timeout = setTimeout(() => setStatus("The extension could not load its data."), 17000);
        void start(target, workflow).catch((error) => {
          clearTimeout(timeout);
          if (live) setStatus(errDisplay(error));
        });
      } else if (event.data?.type === "k7s-extension-displayed" && delivered) {
        clearTimeout(timeout);
        setStatus(null);
      }
    };
    addEventListener("message", message);
    iframe.srcdoc = frameDocument;

    return () => {
      live = false;
      clearTimeout(timeout);
      removeEventListener("message", message);
      channel.port1.close();
      if (!delivered) channel.port2.close();
    };
  }, [cid, kind, namespace, name, tab.code, tab.readKinds]);

  return (
    <div className={styles.pane}>
      {status && <div className={styles.status} role="status">{status}</div>}
      <iframe ref={frame} title={tab.title} className={styles.frame} sandbox="allow-scripts" />
    </div>
  );
}
