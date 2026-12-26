import { describe, expect, it, vi } from "vitest";
import { TauriProvider } from "./TauriProvider";

const { handlers, listen, invoke } = vi.hoisted(() => {
  const handlers = new Map<string, (event: { payload: unknown }) => void>();
  return {
    handlers,
    listen: vi.fn(async (name: string, handler: (event: { payload: unknown }) => void) => {
      handlers.set(name, handler);
      return () => { handlers.delete(name); };
    }),
    invoke: vi.fn(async (command: string, args: { cid: string; streamId?: string }) => {
      if (command === "start_log_stream" || command === "start_workload_logs") {
        const suffix = `${args.cid}:${args.streamId}`;
        handlers.get(`log-line:${suffix}`)?.({ payload: { lines: [{ ts: "", level: "", msg: "first historical line" }] } });
        handlers.get(`log-closed:${suffix}`)?.({ payload: "stream ended" });
      }
      return args.streamId;
    }),
  };
});

vi.mock("@tauri-apps/api/event", () => ({ listen }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

describe("Tauri log IPC", () => {
  it("receives the first batch and close event before starting a fast previous-container stream", async () => {
    const provider = new TauriProvider();
    await provider.connect("kind-fixture");
    const onLines = vi.fn();
    const onClosed = vi.fn();
    const stream = await provider.startLogs({ kind: "pods", name: "crash-loop" }, "web", { previous: true }, onLines, onClosed);
    expect(onLines).toHaveBeenCalledWith([{ ts: "", level: "", msg: "first historical line" }]);
    expect(onClosed).toHaveBeenCalledWith("stream ended");
    expect(listen).toHaveBeenCalledTimes(2);
    const call = invoke.mock.calls.find(([command]) => command === "start_log_stream");
    stream.stop();
    expect(invoke).toHaveBeenLastCalledWith("stop_log_stream", {
      cid: "kind-fixture", streamId: call?.[1].streamId,
    });
  });
});

it("routes a native notification to the resource and cluster attached to that notification", async () => {
  const provider = new TauriProvider();
  const opened = vi.fn();
  const unsubscribe = provider.onProblemNotificationOpen(opened);
  const ref = { kind: "pods", namespace: "fixture", name: "earlier-alert" };
  try {
    await provider.connect("kind-current");
    await provider.notifyProblem("kind-original", ref, "BackOff");
    expect(invoke).toHaveBeenLastCalledWith("notify_problem", { ...ref, cid: "kind-original", reason: "BackOff" });
    expect(opened).not.toHaveBeenCalled();
    handlers.get("problem-notification-open")?.({ payload: { ...ref, cid: "kind-original" } });
    expect(opened).toHaveBeenCalledExactlyOnceWith("kind-original", ref);
  } finally {
    unsubscribe();
  }
  expect(handlers.has("problem-notification-open")).toBe(false);
});
