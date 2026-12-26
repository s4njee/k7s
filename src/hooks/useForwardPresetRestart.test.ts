import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { getProvider } from "../providers";
import type { ClusterStatus, ForwardInfo, ForwardPreset } from "../providers/types";
import { useStore } from "../store";
import { resetStore } from "../test/bootstrap";
import { useForwardPresetRestart } from "./useForwardPresetRestart";

const cid = "freya";
const preset: ForwardPreset = {
  id: "web", name: "Web", kind: "services", target: "web", namespace: "prod",
  remotePort: 80, localPort: 18881, autoRestart: true,
};
const forward: ForwardInfo = {
  id: "existing", cid, namespace: "prod", service: "web", pod: "web-old",
  servicePort: 80, remotePort: 8080, localPort: 18881,
};
const live: ClusterStatus = {
  connected: true, version: "v1.35.0", apiLatencyMs: 1, nodesReady: 1, nodesTotal: 1,
  cpuPercent: null, memPercent: null, stale: false, lastSeenMs: 1,
};

beforeEach(resetStore);
afterEach(() => vi.restoreAllMocks());

it("restores only opted-in presets after this cluster connects, even while another cluster is viewed", async () => {
  const provider = getProvider();
  const started = vi.spyOn(provider, "startPortForward").mockResolvedValue(forward);
  const list = vi.spyOn(provider, "listPortForwards").mockResolvedValue([]);
  useStore.setState({
    activeCid: "odin-staging",
    forwardPresetsByCid: { [cid]: [preset, { ...preset, id: "manual", autoRestart: false }] },
  });
  renderHook(useForwardPresetRestart);
  expect(started).not.toHaveBeenCalled();

  act(() => useStore.getState().setConnection(cid, { phase: "connected" }));
  await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
  expect(started).toHaveBeenCalledExactlyOnceWith(
    { kind: "services", namespace: "prod", name: "web" }, 80, 18881, cid,
  );
  expect(list.mock.calls).toEqual([[cid], [cid]]);
});

it("replaces the existing listener after recovery so the Service resolves again", async () => {
  const provider = getProvider();
  vi.spyOn(provider, "listPortForwards").mockResolvedValueOnce([forward]).mockResolvedValue([]);
  const stopped = vi.spyOn(provider, "stopPortForward").mockResolvedValue();
  const started = vi.spyOn(provider, "startPortForward").mockResolvedValue(forward);
  useStore.getState().setConnection(cid, { phase: "connected" });
  useStore.getState().setClusterStatus(cid, { ...live, connected: false, stale: true });
  useStore.setState({ forwardPresetsByCid: { [cid]: [preset] } });
  renderHook(useForwardPresetRestart);

  act(() => useStore.getState().setClusterStatus(cid, live));
  await waitFor(() => expect(started).toHaveBeenCalledTimes(1));
  expect(stopped).toHaveBeenCalledExactlyOnceWith(forward.id);
  expect(stopped.mock.invocationCallOrder[0]).toBeLessThan(started.mock.invocationCallOrder[0]);
});
