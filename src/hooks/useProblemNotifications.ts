/**
 * Native problem notifications (B50): when a problem *transitions into* being a
 * problem — reusing B32's derivation over the store rows — and notifications
 * are opted in, show one native notification per object, debounced per object
 * and never while the window is focused.
 *
 * The diff is against the previous snapshot, so a pod that stays in err tone
 * notifies once, not every poll tick; the cooldown means a problem that
 * recovers and recurs within it stays quiet. The native activation event opens
 * the resource attached to the clicked notification.
 */

import { useEffect } from "react";
import { useStore } from "../store";
import { getProvider } from "../providers";
import { deriveProblems } from "../lib/problems";
import { navIdForKind } from "../lib/kinds";
import type { Row } from "../providers/types";

/** One notification per object per this window, however it recurs. */
export const NOTIFY_COOLDOWN = 10 * 60 * 1000;

function notificationTarget(problem: Row): string {
  const ref = problem.involved;
  if (!ref) return problem.uid;
  const group = ref.apiVersion?.includes("/") ? ref.apiVersion.split("/")[0] : "";
  const kind = navIdForKind(ref.kind, ref.apiVersion, []) ?? `${group}/${ref.kind}`;
  return JSON.stringify([kind, ref.namespace ?? "", ref.name]);
}

/**
 * The problems worth notifying now: ones that weren't in the previous snapshot
 * (a fresh transition into a problem state) and aren't within their cooldown.
 * Pure, so the "a crash-looper notifies once per cooldown" rule is testable.
 */
export function dueProblems(
  problems: Row[],
  prev: Set<string>,
  lastHandled: Map<string, number>,
  now: number,
  cooldown: number,
): Row[] {
  const seen = new Set<string>();
  return problems.filter((p) => {
    const key = notificationTarget(p);
    if (prev.has(key) || seen.has(key)) return false;
    seen.add(key);
    const last = lastHandled.get(key);
    return last === undefined || now - last >= cooldown;
  });
}

interface ProblemTracker {
  previous: Set<string> | null;
  lastHandled: Map<string, number>;
}

export function trackProblemTransitions(
  problems: Row[],
  tracker: ProblemTracker,
  now: number,
  focused: boolean,
): Row[] {
  const due = tracker.previous
    ? dueProblems(problems, tracker.previous, tracker.lastHandled, now, NOTIFY_COOLDOWN)
    : [];
  tracker.previous = new Set(problems.map(notificationTarget));
  for (const [target, at] of tracker.lastHandled) {
    if (now - at > NOTIFY_COOLDOWN * 2) tracker.lastHandled.delete(target);
  }
  // A failure already seen while focused gets the same cooldown. Otherwise a
  // brief recovery during the next restart can turn it into a new background alert.
  for (const problem of due) tracker.lastHandled.set(notificationTarget(problem), now);
  return focused ? [] : due;
}

export function useProblemNotifications(): void {
  const enabled = useStore((s) => s.settings.notifications);

  useEffect(() => getProvider().onProblemNotificationOpen((cid, target) => {
    const store = useStore.getState();
    if (store.connections[cid]?.phase !== "connected") return;
    if (cid !== store.activeCid) store.setActiveCid(cid);
    useStore.getState().navigateTo(target);
  }), []);

  useEffect(() => {
    if (!enabled) return;
    const clusters = new Map<string, ProblemTracker>();

    const notify = () => {
      const s = useStore.getState();
      const cid = s.activeCid;
      if (!cid || s.connection.phase !== "connected") return;
      const problems = deriveProblems(s.rows);
      const tracker = clusters.get(cid) ?? { previous: null, lastHandled: new Map() };
      clusters.set(cid, tracker);
      const due = trackProblemTransitions(problems, tracker, Date.now(), typeof document !== "undefined" && document.hasFocus());
      for (const p of due) {
        const inv = p.involved;
        if (!inv) continue;
        const kind = navIdForKind(inv.kind, inv.apiVersion, s.customKinds);
        if (!kind) continue;
        const reason = p.cells[3]?.text ?? p.cells[0]?.text ?? "problem";
        void getProvider().notifyProblem(cid, { kind, namespace: inv.namespace, name: inv.name }, `[${cid}] ${reason}`);
      }
    };

    const unsub = useStore.subscribe((state, previous) => {
      if (state.rows !== previous.rows || state.activeCid !== previous.activeCid
        || state.connection.phase !== previous.connection.phase) notify();
    });
    notify();
    return unsub;
  }, [enabled]);
}
