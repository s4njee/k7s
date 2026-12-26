import { useEffect } from "react";
import { useStore } from "../store";
import { getProvider } from "../providers";
import type { ForwardInfo, ForwardPreset } from "../providers/types";

type State = ReturnType<typeof useStore.getState>;

function reachable(state: State, cid: string): boolean {
  return state.connections[cid]?.phase === "connected" && !state.clusterStatusByCid[cid]?.stale;
}

function matchesPreset(forward: ForwardInfo, preset: ForwardPreset): boolean {
  return forward.namespace === preset.namespace
    && (preset.kind === "services" ? forward.service === preset.target : !forward.service && forward.pod === preset.target)
    && (forward.servicePort ?? forward.remotePort) === preset.remotePort
    && (preset.localPort === undefined || forward.localPort === preset.localPort);
}

async function restorePresets(cid: string, presets: ForwardPreset[]): Promise<void> {
  const provider = getProvider();
  for (const preset of presets) {
    if (!reachable(useStore.getState(), cid)) return;
    try {
      const old = (await provider.listPortForwards(cid)).find((forward) => matchesPreset(forward, preset));
      if (old) await provider.stopPortForward(old.id);
      await provider.startPortForward(
        { kind: preset.kind, namespace: preset.namespace, name: preset.target },
        preset.remotePort,
        preset.localPort ?? old?.localPort,
        cid,
      );
    } catch {
      // Other presets can still restart. The failed preset remains available.
    }
  }
  const forwards = await provider.listPortForwards(cid);
  useStore.getState().setPortForwards(cid, forwards);
}

/** Restore opted-in presets after a successful connection or outage recovery. */
export function useForwardPresetRestart(): void {
  useEffect(() => {
    const restoring = new Set<string>();
    return useStore.subscribe((state, previous) => {
      for (const [cid, presets] of Object.entries(state.forwardPresetsByCid)) {
        if (restoring.has(cid) || !reachable(state, cid) || reachable(previous, cid)) continue;
        const enabled = presets.filter((preset) => preset.autoRestart);
        if (enabled.length === 0) continue;
        restoring.add(cid);
        void restorePresets(cid, enabled)
          .catch(() => {}) // the cluster can disconnect while a restore is in progress
          .finally(() => restoring.delete(cid));
      }
    });
  }, []);
}
