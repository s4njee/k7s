import { useEffect, useRef, useState } from "react";
import { getProvider } from "../../providers";
import { useStore } from "../../store";
import { errDisplay } from "../../lib/errors";
import { DEFAULT_METRICS_PREFERENCES } from "../../lib/settings";
import type { HelmPreview, MetricsStackManifest, PrometheusProbe, PrometheusService } from "../../providers/types";
import styles from "./MetricsSettings.module.css";

function serviceAddress(service: PrometheusService) {
  return `${service.namespace}/${service.name}:${service.port}`;
}

export function MetricsSettings({ cid }: { cid: string }) {
  const provider = getProvider();
  const { metrics, helm } = provider;
  const preferences = useStore((s) => s.metricsPreferencesByCid[cid] ?? DEFAULT_METRICS_PREFERENCES);
  const setPreferences = useStore((s) => s.setMetricsPreferences);
  const namespaces = useStore((s) => s.rows.namespaces);
  const [manualSource, setManualSource] = useState(preferences.source ?? "");
  const [candidates, setCandidates] = useState<PrometheusService[]>([]);
  const [probe, setProbe] = useState<PrometheusProbe | null>(null);
  const [sourceError, setSourceError] = useState<string | null>(null);
  const [sourceBusy, setSourceBusy] = useState(false);
  const [namespace, setNamespace] = useState(namespaces.some((row) => row.name === "monitoring") ? "monitoring" : "default");
  const [scrapeSeconds, setScrapeSeconds] = useState(15);
  const [executable, setExecutable] = useState<string | null>(null);
  const [stack, setStack] = useState<MetricsStackManifest | null>(null);
  const [preview, setPreview] = useState<(MetricsStackManifest & { preview: HelmPreview }) | null>(null);
  const [remove, setRemove] = useState<MetricsStackManifest | null>(null);
  const [stackBusy, setStackBusy] = useState(false);
  const [stackStatus, setStackStatus] = useState<string | null>(null);
  const [stackError, setStackError] = useState<string | null>(null);
  const ticket = useRef<number | null>(null);
  const alive = useRef(true);
  const kind = cid.startsWith("kind-");

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      if (ticket.current !== null) void helm?.discard(ticket.current).catch(() => {});
    };
  }, [helm]);

  useEffect(() => {
    if (!metrics) return;
    let active = true;
    void metrics.sources(cid).then((found) => {
      if (active) setCandidates(found);
    }).catch((error) => {
      if (active) setSourceError(errDisplay(error));
    });
    return () => { active = false; };
  }, [metrics, cid]);

  useEffect(() => {
    if (!metrics || !kind) return;
    let active = true;
    setStack(null);
    void metrics.installedStack(cid, namespace).then((activeStack) => {
      if (active) setStack(activeStack);
    }).catch(() => {});
    return () => { active = false; };
  }, [metrics, cid, namespace, kind]);

  const testSource = async (save: boolean) => {
    if (!metrics) return;
    setSourceBusy(true);
    setSourceError(null);
    setProbe(null);
    const source = manualSource.trim() || null;
    try {
      const result = await metrics.probe(cid, source);
      setProbe(result);
      if (save) {
        const current = useStore.getState().metricsPreferencesByCid[cid] ?? DEFAULT_METRICS_PREFERENCES;
        setPreferences(cid, { ...current, source: serviceAddress(result.source) });
      }
    } catch (error) {
      setSourceError(errDisplay(error));
    } finally {
      setSourceBusy(false);
    }
  };

  const runStack = async (work: () => Promise<void>) => {
    setStackBusy(true);
    setStackError(null);
    setStackStatus(null);
    try {
      await work();
    } catch (error) {
      if (alive.current) setStackError(errDisplay(error));
    } finally {
      if (alive.current) setStackBusy(false);
    }
  };

  const refresh = async () => {
    if (metrics) {
      const [found, installed] = await Promise.all([metrics.sources(cid), metrics.installedStack(cid, namespace)]);
      setCandidates(found);
      setStack(installed);
    }
  };

  const discard = () => {
    if (ticket.current !== null) void helm?.discard(ticket.current).catch(() => {});
    ticket.current = null;
    setPreview(null);
    setRemove(null);
  };

  return (
    <div className={styles.settings}>
      <fieldset className={styles.fields}>
        <legend>Metrics visibility</legend>
        <label><input type="checkbox" checked={preferences.showPods} onChange={(event) => setPreferences(cid, { ...preferences, showPods: event.target.checked })} /> Pod metrics</label>
        <label><input type="checkbox" checked={preferences.showNodes} onChange={(event) => setPreferences(cid, { ...preferences, showNodes: event.target.checked })} /> Node metrics</label>
      </fieldset>
      {metrics && (
        <fieldset className={styles.fields}>
          <legend>Prometheus</legend>
          <div className={styles.status}>
            {preferences.source
              ? `Manual source ${preferences.source}`
              : candidates.length > 0 ? `Automatic source ${serviceAddress(candidates[0])}` : "Automatic source"}
          </div>
          {candidates.length > 0 && (
            <label className={styles.labeled}>Detected providers
              <select value="" disabled={sourceBusy} onChange={(event) => setManualSource(event.target.value)}>
                <option value="">Choose a detected Service</option>
                {candidates.map((service) => {
                  const address = serviceAddress(service);
                  return <option key={address}>{address}</option>;
                })}
              </select>
            </label>
          )}
          <label className={styles.labeled}>Manual Prometheus source
            <input placeholder="namespace/service:port" value={manualSource} onChange={(event) => setManualSource(event.target.value)} />
          </label>
          <div className={styles.row}>
            <button type="button" disabled={sourceBusy} onClick={() => void testSource(false)}>Test source</button>
            <button type="button" disabled={sourceBusy || !manualSource.trim()} onClick={() => void testSource(true)}>Use manual source</button>
            {preferences.source && <button type="button" disabled={sourceBusy} onClick={() => {
              setPreferences(cid, { ...preferences, source: null });
              setManualSource("");
              setProbe(null);
              setSourceError(null);
            }}>Use automatic source</button>}
          </div>
          {sourceBusy && <p role="status">Running the up query…</p>}
          {sourceError && <p role="alert" className={styles.error}>{sourceError}</p>}
          {probe && <p role="status">Query up returned {probe.upTargets} of {probe.targets} targets up.</p>}
        </fieldset>
      )}
      {metrics && helm && kind && (
        <fieldset className={styles.fields}>
          <legend>Local kind metrics stack</legend>
          <div className={styles.row}>
            <label className={styles.labeled}>Stack namespace
              <select value={namespace} disabled={stackBusy || !!preview || !!remove} onChange={(event) => setNamespace(event.target.value)}>
                {[...new Set(["default", ...namespaces.map((row) => row.name)])].sort().map((name) => <option key={name}>{name}</option>)}
              </select>
            </label>
            <label className={styles.labeled}>Prometheus scrape seconds
              <input type="number" min={5} max={300} value={scrapeSeconds} disabled={stackBusy || !!preview || !!remove} onChange={(event) => setScrapeSeconds(Number(event.target.value))} />
            </label>
          </div>
          <div className={styles.row}>
            <button type="button" disabled={stackBusy || !!preview || !!remove} onClick={() => void runStack(async () => {
              const picked = await helm.pickExecutable();
              if (picked) setExecutable(picked);
            })}>Choose Helm executable</button>
            {stack
              ? <button type="button" disabled={stackBusy || !!remove} onClick={() => void runStack(async () => {
                const found = await metrics.installedStack(cid, namespace);
                setStack(found);
                setRemove(found);
              })}>Review stack removal</button>
              : <button type="button" disabled={stackBusy || !!preview || !namespace.trim() || scrapeSeconds < 5 || scrapeSeconds > 300 || !Number.isInteger(scrapeSeconds)} onClick={() => void runStack(async () => {
                const staged = await metrics.previewStack(cid, namespace.trim(), scrapeSeconds, executable);
                if (!alive.current) {
                  await helm.discard(staged.preview.id);
                  return;
                }
                ticket.current = staged.preview.id;
                setPreview(staged);
              })}>Preview local stack</button>}
          </div>
          {stackBusy && <p role="status">Working with the local metrics stack…</p>}
          {stackStatus && <p role="status">{stackStatus}</p>}
          {stackError && <p role="alert" className={styles.error}>{stackError}</p>}
          {preview && (
            <div className={styles.review}>
              <StackObjects stack={preview} />
              <details><summary>Rendered manifest</summary><pre>{preview.preview.proposed}</pre></details>
              <div className={styles.row}>
                <button type="button" disabled={stackBusy} onClick={discard}>Cancel</button>
                <button type="button" disabled={stackBusy} onClick={() => void runStack(async () => {
                  try {
                    await helm.apply(cid, preview.preview.id);
                    setStackStatus("Installed the local metrics stack.");
                    await refresh();
                  } finally {
                    ticket.current = null;
                    setPreview(null);
                  }
                })}>Install local stack</button>
              </div>
            </div>
          )}
          {remove && (
            <div className={styles.review}>
              <StackObjects stack={remove} />
              <div className={styles.row}>
                <button type="button" disabled={stackBusy} onClick={discard}>Cancel</button>
                <button type="button" disabled={stackBusy} onClick={() => void runStack(async () => {
                  await metrics.removeStack(cid, remove.namespace, executable);
                  setRemove(null);
                  setStackStatus("Removed the Helm release and its resources.");
                  await refresh();
                })}>Uninstall local stack</button>
              </div>
            </div>
          )}
        </fieldset>
      )}
    </div>
  );
}

function StackObjects({ stack }: { stack: MetricsStackManifest }) {
  return (
    <div>
      <p>Chart {stack.version} · {stack.namespace}</p>
      <ul className={styles.objects}>
        {stack.objects.map((object) => (
          <li key={`${object.kind}:${object.namespace}/${object.name}`}>
            {object.kind} · {object.namespace ?? "cluster scope"} · {object.name}
          </li>
        ))}
      </ul>
    </div>
  );
}
