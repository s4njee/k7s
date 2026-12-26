/**
 * Manages a log stream lifecycle for the Logs tab: a pod's containers, or a
 * workload's bundle of every matching pod's logs (B31).
 *
 * Behavior (Design §4-Logs, B29):
 *  - Streams only while `following` is true; pausing stops the backend stream
 *    entirely (no lines arrive) and freezes the buffer.
 *  - Resuming backfills from the last received line's wall-clock time (`sinceTime`)
 *    so the gap is filled without duplicating lines already shown.
 *  - Changing pod, container, the since window, or the previous toggle resets the
 *    backfill anchor and re-seeds via `tail` — each is a different set of lines,
 *    not a continuation of the last one.
 *  - **Previous is a snapshot, not a stream** (B29): the previous container is
 *    dead, so the read dumps what it printed and ends. Following it is
 *    meaningless, so it ignores the pause state and its ending isn't an error.
 *
 * Mounted by LogsTab, so the stream also stops when the user leaves the Logs tab.
 */

import { useEffect, useRef } from "react";
import { getProvider } from "../providers";
import { useStore } from "../store";
import { hasLogs } from "../lib/kinds";
import { sinceSeconds } from "../lib/logview";
import { errDisplay } from "../lib/errors";
import type { LogHandle, LogLine } from "../providers/types";

export function useLogStream(): void {
  const row = useStore((s) => s.selectedRow);
  const nav = useStore((s) => s.nav);
  const activeCid = useStore((s) => s.activeCid);
  const following = useStore((s) => s.following);
  const containerIndex = useStore((s) => s.containerIndex);
  const previous = useStore((s) => s.logPrevious);
  const since = useStore((s) => s.logSince);
  const appendLogs = useStore((s) => s.appendLogs);
  const setFollowing = useStore((s) => s.setFollowing);

  // A pod streams its containers; a workload (Deployment/STS/DS) streams the
  // bundle of its pods' logs (B31). Everything else has no Logs tab at all.
  const isPod = !!row?.pod;
  const logs = hasLogs(nav, isPod);

  // For multi-container pods, add an "all" option ("") after each container, so the
  // default (index 0) is still the first container.
  const containers = row?.pod?.containers ?? [];
  const options = containers.length > 1 ? [...containers, ""] : containers;
  // null → no pod; "" → all containers; else a specific container name.
  const container = options.length ? options[containerIndex % options.length] : null;

  // Wall-clock time of the last received line, used as the resume anchor. Reset
  // whenever the read itself changes — a new pod, container, window or generation
  // is a genuinely new stream, not a resume.
  const lastActivity = useRef(0);
  useEffect(() => {
    lastActivity.current = 0;
  }, [activeCid, row?.uid, container, previous, since]);

  useEffect(() => {
    // container === "" is valid (all containers); only null means "no pod". A
    // workload has no container at all — the bundle is the whole read.
    if (!row || !logs) return;
    if (isPod && container === null) return;
    // Pausing stops a live stream. A previous read has nothing to pause: it's a
    // finite dump, and gating it on `following` would leave the tab empty for a
    // user who paused before switching to it.
    if (!previous && !following) return;

    const provider = getProvider();
    let handle: LogHandle | null = null;
    let cancelled = false;

    // First open (no prior activity) seeds via tail; a resume backfills via
    // sinceTime from where we left off.
    const sinceTime = lastActivity.current
      ? new Date(lastActivity.current).toISOString()
      : undefined;
    const opts = {
      tail: sinceTime ? undefined : useStore.getState().settings.logBufferCap,
      sinceTime,
      sinceSeconds: sinceSeconds(since),
    };
    const ref = { kind: nav, namespace: row.namespace, name: row.name };

    const onLines = (lines: LogLine[]) => {
      if (cancelled || useStore.getState().activeCid !== activeCid) return;
      lastActivity.current = Date.now();
      appendLogs(lines);
    };
    const onClosed = (reason: string) => {
      if (cancelled || useStore.getState().activeCid !== activeCid) return;
      if (previous) {
        // Reaching the end of a dead container's log is the expected outcome,
        // not a failure — say so, and leave the follow state alone.
        appendLogs([{ ts: "", level: "", msg: "— end of previous container's log" }]);
        return;
      }
      // Surface the close reason as a muted line and flip to paused so the
      // user can retry (Story 6.2).
      appendLogs([{ ts: "", level: "", msg: `— stream closed: ${reason}` }]);
      setFollowing(false);
    };

    void (async () => {
      if (isPod) {
        // null is impossible here (guarded above); "" means "all containers".
        handle = await provider.startLogs(ref, container ?? "", { ...opts, previous }, onLines, onClosed);
      } else {
        // A workload bundle has no container or previous — those are pod notions.
        handle = await provider.startWorkloadLogs(ref, opts, onLines, onClosed);
      }
      // If the effect was torn down before the stream attached, stop it now.
      if (cancelled) handle.stop();
    })().catch((error) => onClosed(errDisplay(error)));

    return () => {
      cancelled = true;
      handle?.stop();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeCid, row?.uid, isPod, nav, container, following, previous, since]);
}
