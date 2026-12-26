/**
 * Top bar (Design §2): breadcrumb (cluster / group / Kind) on the left and the
 * namespace filter dropdown on the right. The namespace list is live — derived
 * from the Namespaces the backend is watching, plus the "all" option.
 */

import { useMemo, useRef, useState } from "react";
import styles from "./TopBar.module.css";
import { useStore } from "../../store";
import { useClickOutside } from "../../hooks/useClickOutside";
import { kindMeta } from "../../lib/kinds";
import { getProvider } from "../../providers";
import { HelmWorkspace } from "../helm/HelmWorkspace";

export function TopBar() {
  const nav = useStore((s) => s.nav);
  const namespace = useStore((s) => s.namespace);
  const connection = useStore((s) => s.connection);
  const nsRows = useStore((s) => s.rows.namespaces);
  const open = useStore((s) => s.openMenu === "ns");
  const toggleMenu = useStore((s) => s.toggleMenu);
  const closeMenus = useStore((s) => s.closeMenus);
  const setNamespace = useStore((s) => s.setNamespace);
  const customKinds = useStore((s) => s.customKinds);
  const setCreateOpen = useStore((s) => s.setCreateOpen);
  const activeCid = useStore((s) => s.activeCid);
  const selectedRow = useStore((s) => s.selectedRow);
  const [helmOpen, setHelmOpen] = useState(false);
  const [helmExecutable, setHelmExecutable] = useState<string | null>(null);
  const helm = getProvider().helm;

  const ref = useRef<HTMLDivElement>(null);
  useClickOutside(ref, closeMenus, open);

  const cluster = connection.clusterName ?? connection.context ?? "k7s";
  // Runtime lookup: custom (CRD-backed) kinds aren't in the static table (B15).
  const meta = kindMeta(nav, customKinds);

  // "all" plus the live namespace names (sorted for stable display).
  const namespaces = useMemo(() => {
    const names = nsRows.map((r) => r.name).sort();
    return ["all", ...names];
  }, [nsRows]);

  return (
    <div className={styles.topbar}>
      <div className={styles.breadcrumb}>
        {cluster} <span className={styles.sep}>/</span> {meta?.group ?? "custom"}{" "}
        <span className={styles.sep}>/</span>{" "}
        <span className={styles.kind}>{meta?.label ?? nav}</span>
      </div>

      <div className={styles.spacer} />

      {nav === "helm" && connection.phase === "connected" && helm && (
        <button type="button" className={styles.nsButton} onClick={() => setHelmOpen(true)}>Manage charts</button>
      )}
      {helmOpen && helm && activeCid && (
        <HelmWorkspace
          key={activeCid}
          workflow={helm}
          cid={activeCid}
          namespace={namespace}
          release={nav === "helm" ? selectedRow : null}
          executable={helmExecutable}
          onExecutable={setHelmExecutable}
          onClose={() => setHelmOpen(false)}
        />
      )}

      {/* B36: create an object from pasted YAML. Only while connected — a
          disconnected top bar has nothing to create against. */}
      {connection.phase === "connected" && (
        <button type="button" className={styles.createBtn} onClick={() => setCreateOpen(true)} title="create from YAML">
          + Create
        </button>
      )}

      <div className={styles.nsWrap} ref={ref}>
        <button
          type="button"
          className={styles.nsButton}
          onClick={() => toggleMenu("ns")}
          aria-haspopup="listbox"
          aria-expanded={open}
        >
          <span className={styles.nsPrefix}>ns:</span>
          <span className={styles.nsValue}>{namespace}</span>
          <span className={styles.nsChevron} aria-hidden="true">▼</span>
        </button>

        {open && (
          <div className={styles.nsMenu} role="listbox" aria-label="namespace">
            {namespaces.map((ns) => {
              const selected = ns === namespace;
              return (
                <button
                  type="button"
                  key={ns}
                  className={`${styles.nsRow} ${selected ? styles.nsRowSelected : ""}`}
                  onClick={() => setNamespace(ns)}
                  aria-current={selected ? "true" : undefined}
                >
                  <span className={styles.nsCheck} aria-hidden="true">{selected ? "✓" : ""}</span>
                  {ns}
                </button>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
