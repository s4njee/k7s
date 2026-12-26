/**
 * Detail panel (Design §4). Opens for the selected row. Pods get a header with
 * status/node/age and the full tab strip; other kinds get a simpler header, and
 * their tabs depend on the kind — Logs/Shell need a container, and Properties
 * needs a gatherer (B18). The selected row's kind is the current nav kind, since
 * selection is cleared whenever nav changes.
 *
 * The header also carries transient state for the selected object: action errors,
 * and node drain progress (B20).
 */

import { useState } from "react";
import styles from "./DetailPanel.module.css";
import { useStore } from "../../store";
import { useNow } from "../../hooks/useNow";
import { formatAge } from "../../lib/format";
import { toneColor } from "../../lib/tone";
import { hasLogs, kindMeta } from "../../lib/kinds";
import { detailTabs } from "../../lib/extensions";
import keymap from "../../lib/keymap.json";
import { drainErrors, drainSummary, drainTone, pdbBlocked } from "../../lib/drain";
import { LogsTab } from "./LogsTab";
import { PodSparklines } from "./PodSparklines";
import { PropertiesTab } from "./PropertiesTab";
import { MetricsTab } from "./MetricsTab";
import { PodMetricsTab } from "./PodMetricsTab";
import { ShellTab } from "./ShellTab";
import { NodeShellTab } from "./NodeShellTab";
import { YamlTab } from "./YamlTab";
import { DiffTab } from "./DiffTab";
import { TopologyTab } from "./TopologyTab";
import { EventsTab } from "./EventsTab";
import { ActionsMenu } from "./ActionsMenu";
import { EMPTY_BOOKMARKS } from "../../lib/bookmarks";
import type { DrainProgress } from "../../providers/types";
import { DEFAULT_METRICS_PREFERENCES, showKindMetrics } from "../../lib/settings";
import { ExtensionPane } from "./ExtensionPane";
import { resourceKey, useGitOps } from "../../hooks/useGitOps";

export function DetailPanel() {
  const row = useStore((s) => s.selectedRow);
  const nav = useStore((s) => s.nav);
  const requestedTab = useStore((s) => s.activeTab);
  const setActiveTab = useStore((s) => s.setActiveTab);
  const closeDetail = useStore((s) => s.closeDetail);
  const navigateTo = useStore((s) => s.navigateTo);
  const gitOps = useGitOps(nav);
  const customKinds = useStore((s) => s.customKinds);
  const drains = useStore((s) => s.drains);
  const now = useNow();

  // Error from an action (delete/scale/cordon), shown as a header banner.
  const [actionError, setActionError] = useState<string | null>(null);

  // The current context's bookmarks, for the ☆ toggle (B56).
  const context = useStore((s) => s.activeCid ?? "");
  const metrics = useStore((s) => s.metricsPreferencesByCid[context] ?? DEFAULT_METRICS_PREFERENCES);
  const catalog = useStore((s) => s.extensions);
  const cluster = useStore((s) => s.connection.clusterName ?? s.activeCid ?? "");
  const bookmarks = useStore((s) => s.bookmarksByContext[context] ?? EMPTY_BOOKMARKS);
  const toggleBookmark = useStore((s) => s.toggleBookmark);

  // Panel is closed when nothing is selected.
  if (!row) return null;
  const manager = gitOps.get(resourceKey(row.name, row.namespace));

  // Drain progress for this node, if one has run this session (B20).
  const drain = nav === "nodes" ? drains[row.name] : undefined;

  const meta = row.pod; // present only for pods
  const isPod = !!meta;
  // Which tabs this kind gets — shared with the `[`/`]` cycle keys, so the strip
  // and the keyboard can't disagree about what exists (see lib/kinds.ts).
  const showMetrics = showKindMetrics(nav, metrics);
  const tabs = detailTabs(catalog, nav, isPod, showMetrics);
  const tabIds = tabs.map((tab) => tab.id);
  const activeTab = tabIds.includes(requestedTab) ? requestedTab : tabIds[0];
  const chosen = tabs.find((tab) => tab.id === activeTab);
  const extension = chosen && "extension" in chosen ? chosen.extension : undefined;
  // Logs for a workload (Deployment/STS/DS) is the pod bundle (B31), not a pod.
  const logs = hasLogs(nav, isPod);
  const statusColor = meta ? toneColor(meta.statusTone) : "var(--text-muted)";
  // Custom kinds resolve their label from discovery, so this is a runtime lookup.
  const kindLabel = kindMeta(nav, customKinds)?.label ?? nav;

  const isBookmarked = bookmarks.some(
    (b) => b.kind === nav && (b.namespace ?? "") === (row.namespace ?? "") && b.name === row.name,
  );

  // data-surface="panel": in light mode the inspector is dark chrome (tokens.css).
  return (
    <div className={styles.panel} data-surface="panel">
      <div className={styles.header}>
        <div className={styles.titleRow}>
          <span className={styles.statusDot} style={{ background: statusColor }} />
          <div className={styles.name} title={row.name}>
            {row.name}
          </div>
          {/* B56: bookmark this resource for the sidebar's quick access. */}
          {nav !== "applications" && <button
            type="button"
            className={`${styles.bookmark} ${isBookmarked ? styles.bookmarkOn : ""}`}
            title={isBookmarked ? "remove bookmark" : "bookmark for quick access"}
            aria-pressed={isBookmarked}
            onClick={() =>
              toggleBookmark({ kind: nav, namespace: row.namespace, name: row.name })
            }
          >
            {isBookmarked ? "★" : "☆"}
          </button>}
          {nav !== "applications" && (
            <ActionsMenu kind={nav} row={row} onError={setActionError} onDeleted={closeDetail} />
          )}
          <button
            type="button"
            className={styles.close}
            onClick={closeDetail}
            title="close"
            aria-label="close detail"
          >
            ×
          </button>
        </div>

        {actionError && (
          <div role="alert" className={styles.actionError} onClick={() => setActionError(null)}>
            {actionError}
          </div>
        )}

        {/* Drain progress for this node (B20) — a drain runs for minutes, so it
            reports here rather than blocking the action menu. */}
        {drain && <DrainBanner progress={drain} />}

        {isPod ? (
          <div className={styles.meta}>
            <span>
              cluster: <span className={styles.metaVal}>{cluster}</span>
            </span>
            <span>
              ns: <span className={styles.metaVal}>{row.namespace}</span>
            </span>
            <span>
              node: <span className={styles.metaVal}>{meta.node}</span>
            </span>
            <span>
              age: <span className={styles.metaVal}>{ageText(meta.creationTs, now)}</span>
            </span>
            <span style={{ color: statusColor }}>{meta.status}</span>
          </div>
        ) : (
          <div className={styles.meta}>
            <span>
              cluster: <span className={styles.metaVal}>{cluster}</span>
            </span>
            <span>
              kind: <span className={styles.metaVal}>{kindLabel}</span>
            </span>
            {row.namespace && (
              <span>
                ns: <span className={styles.metaVal}>{row.namespace}</span>
              </span>
            )}
          </div>
        )}

        {manager && (
          <button
            type="button"
            className={styles.gitOpsLink}
            onClick={() => navigateTo(manager.target)}
            title={manager.title}
          >
            Managed by {manager.title}
          </button>
        )}

        {/* B44: backfilled CPU/MEM history in the pod header, from Prometheus.
            Renders nothing (and fires no queries) on a cluster without it. */}
        {isPod && showMetrics && (
          <PodSparklines
            namespace={row.namespace ?? ""}
            name={row.name}
            resources={row.pod?.resources}
          />
        )}

        <div
          className={styles.tabs}
          role="tablist"
          aria-label="detail sections"
          onKeyDown={(e) => {
            if (!keymap.tabArrows.keys.includes(e.key)) return;
            e.preventDefault();
            const idx = tabs.findIndex((t) => t.id === activeTab);
            const dir = e.key === keymap.tabArrows.keys[1] ? 1 : tabs.length - 1;
            const next = tabs[(idx + dir) % tabs.length];
            setActiveTab(next.id);
          }}
        >
          {tabs.map((t) => (
            <button
              key={t.id}
              type="button"
              role="tab"
              id={`detail-tab-${t.id}`}
              className={`${styles.tab} ${activeTab === t.id ? styles.tabActive : ""}`}
              onClick={() => setActiveTab(t.id)}
              aria-selected={activeTab === t.id}
              aria-controls="detail-tabpanel"
            >
              {t.label}
            </button>
          ))}
        </div>
      </div>

      <div id="detail-tabpanel" role="tabpanel" className={styles.tabPanel}>
      {activeTab === "logs" && logs && <LogsTab />}
      {/* Mirrors the tab list above: Properties is no longer pod-only (B18). */}
      {activeTab === "properties" && tabIds.includes("properties") && <PropertiesTab />}
      {/* Mounting is what starts the scraper, so this must mirror the tab list. A
          node's Metrics come from its node-exporter; a pod's from metrics.k8s.io. */}
      {activeTab === "metrics" && nav === "nodes" && <MetricsTab />}
      {activeTab === "metrics" && isPod && <PodMetricsTab />}
      {activeTab === "shell" && isPod && <ShellTab />}
      {/* A node's shell is a privileged debug pod rather than a container exec
          (B53), so it's a different component behind the same tab. */}
      {activeTab === "shell" && nav === "nodes" && <NodeShellTab />}
      {activeTab === "yaml" && <YamlTab />}
      {activeTab === "diff" && <DiffTab />}
      {activeTab === "topology" && <TopologyTab />}
      {activeTab === "events" && <EventsTab />}
      {extension && context && (
        <ExtensionPane
          key={JSON.stringify([context, extension.key, extension.code, extension.readKinds, row.uid, row.namespace, row.name])}
          tab={extension} cid={context} kind={nav} name={row.name} namespace={row.namespace}
        />
      )}
      </div>
    </div>
  );
}

/**
 * Node drain progress (B20): evicted/total, plus the pods that wouldn't go.
 * The judgement about how it reads (a PDB block is not a failure) lives in
 * lib/drain.ts, where it's tested.
 */
function DrainBanner({ progress }: { progress: DrainProgress }) {
  const tone = drainTone(progress);
  const blocked = pdbBlocked(progress);
  const errored = drainErrors(progress);

  return (
    <div className={styles.drainBanner} style={{ borderColor: toneColor(tone) }}>
      <div className={styles.drainLine}>
        <span style={{ color: toneColor(tone) }}>{drainSummary(progress)}</span>
        {!progress.done && <span className={styles.drainSpinner}>…</span>}
      </div>
      {blocked.length > 0 && (
        <div className={styles.drainDetail}>
          {blocked.length} pod{blocked.length > 1 ? "s" : ""} held by a PodDisruptionBudget —
          they need more replicas elsewhere, or the budget relaxed:{" "}
          {blocked.map((f) => f.pod).join(", ")}
        </div>
      )}
      {errored.map((f) => (
        <div key={f.pod} className={styles.drainDetail} style={{ color: toneColor("err") }}>
          {f.pod}: {f.message}
        </div>
      ))}
    </div>
  );
}

/**
 * Age for the header: format an RFC3339 timestamp (real mode), or fall back to the
 * raw string (demo mode stores a literal age like "4d2h").
 */
function ageText(creationTs: string, now: number): string {
  const formatted = formatAge(creationTs, now);
  return formatted || creationTs;
}
