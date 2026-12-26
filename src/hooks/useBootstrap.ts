/**
 * App bootstrap hook: subscribes the store to the data provider's push events and
 * kicks off the initial connection. Mounted once at the app root.
 *
 * Kept provider-agnostic — it works identically for MockProvider (demo) and
 * TauriProvider (real cluster). The subscriptions are torn down on unmount so a
 * hot reload or window close doesn't leak listeners.
 */

import { useEffect } from "react";
import { getProvider, IS_DEMO } from "../providers";
import type { Prefs } from "../providers/types";
import { useStore } from "../store";
import { connectTo } from "../lib/connect";
import { errDisplay } from "../lib/errors";
import { isCustomKind, KIND_META } from "../lib/kinds";
import { sanitizeSettings } from "../lib/settings";

function preferencesFromStore(state: ReturnType<typeof useStore.getState>) {
  return {
    context: state.activeCid,
    nav: state.nav,
    namespace: state.namespace,
    showTimestamps: state.showTimestamps,
    importedFiles: state.importedFiles,
    bookmarks: state.bookmarksByContext,
    savedViews: state.savedViewsByCid,
    columnPrefs: state.columnPrefsByCid,
    forwardPresets: state.forwardPresetsByCid,
    clusterColors: state.clusterColors,
    clusterNamespaces: state.clusterNamespaces,
    metricsPreferencesByCid: state.metricsPreferencesByCid,
    ...state.settings,
  } satisfies Prefs;
}

export function useBootstrap(): void {
  useEffect(() => {
    const provider = getProvider();
    let disposed = false;
    void provider.extensions?.list(false).then((extensions) => {
      if (!disposed) useStore.setState({ extensions });
    }).catch((error) => {
      if (!disposed) useStore.setState((state) => ({ extensions: { ...state.extensions, error: errDisplay(error) } }));
    });
    const {
      setRows,
      setRowsDelta,
      setPodMetrics,
      setNodeMetrics,
      setClusterStatus,
      setWatchCount,
      setWatcherHealth,
      setConnection,
      setContexts,
      setCustomKinds,
      setPortForwards,
      setDrain,
      addNodeSample,
      setNodeStatsError,
      addPodSample,
    } = useStore.getState();

    // Reconcile cluster-status into the store (B74-L): a live cluster going
    // unreachable is marked *stale* (rows retained, age shown, auto-clears when
    // the next probe succeeds) rather than flipping the whole connection to
    // "error" — a single probe failure must not make the cluster look
    // disconnected. The connection phase stays "connected"; the switcher and
    // status bar read `status.stale`. Metrics that disappear drop their cached
    // values so CPU/MEM fall back to "—".
    const onClusterStatus = (cid: string, status: Parameters<typeof setClusterStatus>[1]) => {
      setClusterStatus(cid, status);
      const { setPodMetrics: setPM, setNodeMetrics: setNM } = useStore.getState();
      if (status.cpuPercent == null) {
        // metrics-server gone: drop cached usage so nothing stale lingers.
        setPM(cid, {});
        setNM(cid, {});
      }
    };

    // Wire every push channel to its store setter. Each returns an unsubscribe fn.
    const unsubs = [
      // The native File > Settings… item opens the dialog.
      provider.onOpenSettings(() => useStore.getState().setSettingsOpen(true)),
      provider.onResourceUpdate((cid, kind, update) => {
        // B78: a full snapshot or a delta of upserts/deletes keyed by uid.
        if ("rows" in update) setRows(cid, kind, update.rows);
        else setRowsDelta(cid, kind, update.upserts, update.deletes);
      }),
      provider.onPodMetrics(setPodMetrics),
      provider.onNodeMetrics(setNodeMetrics),
      provider.onClusterStatus(onClusterStatus),
      provider.onWatchStatus(setWatchCount),
      // Per-kind watcher health (B74-L): a forbidden kind is different from an
      // empty table, and a backoff kind from a healthy one.
      provider.onWatcherHealth(setWatcherHealth),
      // CRD-backed kinds, re-emitted on every connect (B15).
      provider.onCustomKinds(setCustomKinds),
      // Forwards are pushed on add/remove/failure, so a forward that starts
      // failing turns red without the strip polling for it (B16).
      provider.onForwards(setPortForwards),
      // Node drain progress (B20) — lands in the store so it survives navigation.
      provider.onDrainProgress(setDrain),
      // node-exporter samples (B27). Subscribed for the app's lifetime, but the
      // backend only emits for nodes whose Metrics tab is open.
      provider.onNodeStats(addNodeSample),
      provider.onNodeStatsError((cid, e) => setNodeStatsError(cid, e.node, e.message)),
      // Per-pod samples, emitted only for the pod whose Metrics tab is open.
      provider.onPodStats(addPodSample),
    ];

    let hydrated = false;
    let saveTimer: ReturnType<typeof setTimeout> | undefined;
    let pending: Prefs = {};
    const queueSave = (changes: Prefs) => {
      if (IS_DEMO || disposed) return;
      Object.assign(pending, changes);
      clearTimeout(saveTimer);
      saveTimer = setTimeout(() => {
        const changes = pending;
        pending = {};
        void provider.savePrefs(changes);
      }, 500);
    };
    const unsubSave = useStore.subscribe((state, previous) => {
      if (!hydrated || IS_DEMO) return;
      const current = preferencesFromStore(state);
      const old = preferencesFromStore(previous);
      const keys = Object.keys(current) as (keyof typeof current)[];
      const changes = keys.filter((key) => !Object.is(current[key], old[key]));
      if (changes.length) {
        queueSave(Object.fromEntries(changes.map((key) => [key, current[key]])));
      }
    });

    // Discover contexts, restore saved preferences, then connect (B11).
    void (async () => {
      try {
        // Prefs first: imported kubeconfigs must be re-registered *before* the
        // context list is fetched, or their contexts wouldn't be in it (B17).
        const prefs = await provider.loadPrefs();

        if (prefs?.importedFiles?.length) {
          // Files that no longer parse are dropped from what we persist, so a
          // deleted kubeconfig prunes itself instead of warning forever.
          const alive = await provider.restoreImports(prefs.importedFiles);
          useStore.getState().setImportedFiles(alive);
          if (alive.length !== prefs.importedFiles.length) queueSave({ importedFiles: alive });
        }

        const contexts = await provider.listContexts();
        setContexts(contexts);

        // Restore last nav/namespace/timestamps before connecting.
        if (prefs) {
          const restore: Partial<ReturnType<typeof useStore.getState>> = {};
          // Settings first: the default namespace below is only a fallback for
          // when no namespace was persisted, and it comes from here (B23).
          restore.settings = sanitizeSettings({
            logBufferCap: prefs.logBufferCap ?? undefined,
            metricsIntervalSecs: prefs.metricsIntervalSecs ?? undefined,
            statusIntervalSecs: prefs.statusIntervalSecs ?? undefined,
            defaultNamespace: prefs.defaultNamespace ?? undefined,
            shellCommand: prefs.shellCommand ?? undefined,
            theme: prefs.theme ?? undefined,
            uiFont: prefs.uiFont ?? undefined,
            accent: prefs.accent ?? undefined,
            reduceMotion: prefs.reduceMotion ?? undefined,
            notifications: prefs.notifications ?? undefined,
            nodeShellImage: prefs.nodeShellImage ?? undefined,
          });
          // Custom kinds aren't in KIND_META and aren't discovered yet at this
          // point, so accept a custom-looking id until the catalog confirms
          // the kind is available.
          if (prefs.nav && (prefs.nav in KIND_META || isCustomKind(prefs.nav))) {
            restore.nav = prefs.nav;
          }
          // Where you left off wins; the configured default is what a fresh
          // profile (or a cleared namespace) falls back to.
          restore.namespace =
            typeof prefs.namespace === "string" ? prefs.namespace : restore.settings.defaultNamespace;
          if (typeof prefs.showTimestamps === "boolean") restore.showTimestamps = prefs.showTimestamps;
          // Bookmarks are keyed by context, so each context keeps its own list (B56).
          if (prefs.bookmarks) restore.bookmarksByContext = prefs.bookmarks;
          // Saved views are per-cluster too (B60).
          if (prefs.savedViews) restore.savedViewsByCid = prefs.savedViews;
          // Column config is per-{cluster, kind} (B87).
          if (prefs.columnPrefs) restore.columnPrefsByCid = prefs.columnPrefs;
          // Port-forward presets are per-cluster too (B89).
          if (prefs.forwardPresets) restore.forwardPresetsByCid = prefs.forwardPresets;
          // Per-cluster rail colour + default namespace (B77).
          if (prefs.clusterColors) restore.clusterColors = prefs.clusterColors;
          if (prefs.clusterNamespaces) restore.clusterNamespaces = prefs.clusterNamespaces;
          if (prefs.metricsPreferencesByCid) restore.metricsPreferencesByCid = prefs.metricsPreferencesByCid;
          if (Object.keys(restore).length) useStore.setState(restore);
        }

        hydrated = true;
        // Prefer the saved context if it still exists, else the current-context.
        const saved = prefs?.context ? contexts.find((c) => c.name === prefs.context) : undefined;
        const target = saved ?? contexts.find((c) => c.current) ?? contexts[0];
        if (!target) {
          setConnection("", { phase: "error", error: "no kubeconfig contexts found" });
          return;
        }
        await connectTo(target.name);
      } catch (e) {
        hydrated = true;
        // The typed error envelope (B74-L): show the safe message, never a raw
        // backend string.
        setConnection("", { phase: "error", error: errDisplay(e) });
      }
    })();

    return () => {
      disposed = true;
      for (const off of unsubs) off();
      unsubSave();
      clearTimeout(saveTimer);
    };
    // Empty deps: run exactly once for the app's lifetime.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
}
