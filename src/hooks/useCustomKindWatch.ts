/**
 * Lazy watching for custom (CRD-backed) kinds (B15).
 *
 * A cluster can define hundreds of CRDs — freya alone has 44 — so watching them
 * all on connect would open dozens of streams for data nobody is looking at.
 * Opening a custom kind starts its watch. The cleanup requests a stop when
 * navigating away. The backend keeps GitOps inventory watches active because
 * their rows supply status in other tables.
 *
 * Mounted once at the app root, alongside useBootstrap.
 */

import { useEffect, useRef } from "react";
import { getProvider } from "../providers";
import { useStore } from "../store";
import { isCustomKind } from "../lib/kinds";

export function useCustomKindWatch(): void {
  const nav = useStore((s) => s.nav);
  const definition = useStore((s) => {
    const kind = s.customKinds.find((entry) => entry.id === s.nav);
    return kind ? JSON.stringify(kind) : undefined;
  });
  const phase = useStore((s) => s.connection.phase);
  const activeCid = useStore((s) => s.activeCid);
  const requests = useRef(Promise.resolve());

  useEffect(() => {
    // Built-in kinds are watched eagerly by the backend on connect.
    if (!isCustomKind(nav)) return;
    // Nothing to watch until there's a live client.
    if (phase !== "connected" || !activeCid) return;
    // The kind must actually exist on this cluster. This also covers the ordering
    // on startup: a nav restored from prefs is applied before discovery lands, so
    // the effect re-runs once customKinds arrives and picks it up then.
    if (!definition) return;

    const provider = getProvider();
    let cancelled = false;
    requests.current = requests.current.then(async () => {
      if (!cancelled) await provider.watchCustomKind(nav, activeCid);
    }).catch((e) => {
      // Non-fatal: an RBAC-forbidden CRD simply shows an empty table, matching
      // how built-in kinds degrade.
      if (!cancelled) console.warn(`could not watch ${nav}:`, e);
    });

    return () => {
      cancelled = true;
      requests.current = requests.current.then(() => provider.unwatchCustomKind(nav, activeCid)).catch(() => {
        // Teardown is best-effort; the backend also drops these on reset.
      });
    };
  }, [nav, definition, phase, activeCid]);
}
