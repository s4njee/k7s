/**
 * App-level keyboard shortcuts (B10, B28):
 *   ⌘K / ⌃K  open the command palette
 *   :        the same, in the k9s idiom (ignored while typing)
 *   Esc      cascade — close the palette, else a menu, else clear the filter,
 *            else close the detail panel
 *   [ / ]    cycle the detail panel's tabs (when a row is selected)
 *
 * Esc works even while typing (so it can clear the filter field); the other keys
 * are ignored there, or `:` would be unusable in a filter.
 */

import { useEffect } from "react";
import { useStore } from "../store";
import keymap from "../lib/keymap.json";
import { isTypingTarget } from "../lib/dom";
import { detailTabs } from "../lib/extensions";
import { DEFAULT_METRICS_PREFERENCES, showKindMetrics } from "../lib/settings";

export function useGlobalKeys(): void {
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      const s = useStore.getState();
      const typing = isTypingTarget(document.activeElement);

      // ⌘K is the near-universal binding for this; ⌃K covers non-Mac habits.
      if ((e.metaKey || e.ctrlKey) && keymap.palette.keys.includes(e.key.toLowerCase())) {
        e.preventDefault();
        s.setPaletteOpen(!s.paletteOpen);
        return;
      }

      // ⌘T opens a kubectl terminal for the viewed cluster (B82). Safe while
      // typing, like ⌘K: the modifier is unambiguous. The store no-ops when no
      // cluster is connected.
      if ((e.metaKey || e.ctrlKey) && keymap.terminal.keys.includes(e.key.toLowerCase())) {
        e.preventDefault();
        s.openTerminal(s.activeCid ?? "");
        return;
      }

      // ⌘1–9 switch to the Nth connected cluster (B77). Safe while typing: the
      // meta modifier is unambiguous, and digits alone are a legal filter char.
      if (e.metaKey || e.ctrlKey) {
        const n = Number(e.key);
        if (n >= keymap.cluster.range[0] && n <= keymap.cluster.range[1]) {
          const cids = Object.keys(s.connections);
          const target = cids[n - 1];
          if (target && target !== s.activeCid) {
            e.preventDefault();
            s.setActiveCid(target);
          }
          return;
        }
      }

      // k9s muscle memory. Only outside a text field — it's a legal character.
      if (keymap.commandMode.keys.includes(e.key) && !typing && !s.paletteOpen) {
        e.preventDefault();
        s.setPaletteOpen(true);
        return;
      }

      if (keymap.dismiss.keys.includes(e.key)) {
        // The palette handles its own Escape (and stops it here), so that closing
        // it doesn't also clear the filter underneath. This is the fallback for
        // when focus has escaped the input.
        if (s.paletteOpen) s.setPaletteOpen(false);
        else if (s.openMenu) s.closeMenus();
        // A multi-row selection outranks the filter and the panel (B39): it's
        // the most recent thing you did, it's armed for a destructive action,
        // and there is otherwise no keyboard way to stand it down.
        // (An open row context menu consumes Escape itself, so it closes first.)
        else if (s.selection.selected.length > 1) s.clearSelection();
        else if (s.tableFilter) s.setTableFilter("");
        else if (s.selectedRow) s.closeDetail();
        return;
      }

      if ((keymap.previousTab.keys.includes(e.key) || keymap.nextTab.keys.includes(e.key)) && s.selectedRow && !typing) {
        // Cycle the tabs this kind actually has. The list is shared with the tab
        // strip (lib/kinds.ts) — when it was duplicated here, it drifted, and
        // cycling landed on tabs that no longer existed.
        const metrics = s.metricsPreferencesByCid[s.activeCid ?? ""] ?? DEFAULT_METRICS_PREFERENCES;
        const tabs = detailTabs(s.extensions, s.nav, !!s.selectedRow.pod, showKindMetrics(s.nav, metrics)).map((tab) => tab.id);
        if (tabs.length === 0) return;
        const i = Math.max(0, tabs.indexOf(s.activeTab));
        const next = keymap.nextTab.keys.includes(e.key) ? (i + 1) % tabs.length : (i - 1 + tabs.length) % tabs.length;
        s.setActiveTab(tabs[next]);
      }
    }
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);
}
