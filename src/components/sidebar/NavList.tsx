/**
 * Sidebar navigation (Design §1). Renders the built-in groups (Workloads, Network,
 * Config, Storage, Cluster, Helm, Access) and their kind items with live row counts.
 * Clicking a kind switches the active resource and clears any pod selection.
 * Discovered CRD kinds are rendered in CustomSection.
 */

import { useEffect, useMemo, useState } from "react";
import styles from "./Sidebar.module.css";
import { useStore } from "../../store";
import {
  GROUP_LABELS,
  GROUP_ORDER,
  GATEWAY_ORDER,
  isGatewayKind,
  kindMeta,
  KIND_META,
  KIND_ORDER,
  type NavGroup,
  type ResourceKind,
} from "../../lib/kinds";
import { CustomSection } from "./CustomSection";
import { ProblemsBadge } from "./ProblemsBadge";
import { extensionNavigation } from "../../lib/extensions";
import type { KindId } from "../../providers/types";

export function NavList() {
  const nav = useStore((s) => s.nav);
  const rows = useStore((s) => s.rows);
  const setNav = useStore((s) => s.setNav);
  const customKinds = useStore((s) => s.customKinds);
  const extensions = useStore((s) => s.extensions);
  const navigation = useMemo(() => extensionNavigation(extensions), [extensions]);
  const order = (a: KindId, b: KindId) => (navigation.get(a)?.order ?? 0) - (navigation.get(b)?.order ?? 0);
  const unmoved = customKinds.filter((kind) => !navigation.get(kind.id)?.group);
  const gatewayKinds = GATEWAY_ORDER.flatMap((id) => unmoved.find((kind) => kind.id === id) ?? [])
    .sort((a, b) => order(a.id, b.id));
  const otherKinds = unmoved.filter((kind) => !isGatewayKind(kind.id));
  const [gatewayOpen, setGatewayOpen] = useState(true);
  useEffect(() => {
    if (isGatewayKind(nav)) setGatewayOpen(true);
  }, [nav]);
  // B74-L: a kind whose watcher is Forbidden or Backoff gets a warning dot, so
  // "secrets can't be read" is visible at a glance — never a quiet empty count.
  const watcherHealth = useStore((s) => s.watcherHealth);
  const extraGroups = new Map<string, KindId[]>();
  for (const kind of [...KIND_ORDER, ...customKinds.map((entry) => entry.id)]) {
    const group = navigation.get(kind)?.group;
    if (!group || watcherHealth[kind]?.state === "unsupported") continue;
    const list = extraGroups.get(group) ?? [];
    list.push(kind);
    extraGroups.set(group, list);
  }

  function navButton(kind: KindId) {
    const active = nav === kind;
    const meta = kindMeta(kind, customKinds);
    const health = watcherHealth[kind]?.state;
    return (
      <button
        key={kind} type="button"
        className={`${styles.navItem} ${active ? styles.navItemActive : ""}`}
        onClick={() => setNav(kind)} aria-current={active ? "page" : undefined}
      >
        <span className={styles.navIcon}>{navigation.get(kind)?.icon ?? meta?.icon}</span>
        <span className={styles.navLabel}>{meta?.label ?? kind}</span>
        {kind === "problems" ? <ProblemsBadge rows={rows.problems} /> : kind !== "applications" && (
          <span className={styles.navCount}>{rows[kind]?.length ?? 0}</span>
        )}
        {!["problems", "overview", "events"].includes(kind) && (health === "forbidden" || health === "backoff") && (
          <span
            className={`${styles.navHealthDot} ${health === "forbidden" ? styles.navHealthDotErr : styles.navHealthDotWarn}`}
            title={health === "forbidden" ? `${kind}: permission denied — can't read this kind`
              : `${kind}: watcher reconnecting — last update ${watcherHealth[kind].lastSuccessMs != null ? "a while ago" : "never"}`}
          />
        )}
      </button>
    );
  }

  return (
    <div className={styles.nav}>
      {GROUP_ORDER.map((group) =>
        group === "custom" ? (
          // Hidden entirely on clusters with no CRDs (and while disconnected).
          otherKinds.length === 0 ? null : (
            <CustomSection key={group} kinds={otherKinds} nav={nav} setNav={setNav} navigation={navigation} />
          )
        ) : (
          <div key={group}>
            <div className={styles.sectionHeader}>{GROUP_LABELS[group]}</div>
            {/* B90: a kind whose API the cluster doesn't serve is hidden, not
                shown as a broken table. */}
            {kindsInGroup(group)
              .filter((kind) => watcherHealth[kind]?.state !== "unsupported" && !navigation.get(kind)?.group)
              .sort(order)
              .map((kind) => navButton(kind))}
            {group === "network" && gatewayKinds.length > 0 && (
              <div>
                <button
                  type="button"
                  className={styles.navGroup}
                  aria-expanded={gatewayOpen}
                  onClick={() => setGatewayOpen((open) => !open)}
                >
                  <span className={styles.navGroupChevron} aria-hidden="true">{gatewayOpen ? "⌄" : "›"}</span>
                  <span className={styles.navGroupLabel}>Gateway</span>
                </button>
                {gatewayOpen && gatewayKinds.map((kind) => (
                  <button
                    key={kind.id}
                    type="button"
                    className={`${styles.navItem} ${styles.navItemNested} ${nav === kind.id ? styles.navItemActive : ""}`}
                    aria-current={nav === kind.id ? "page" : undefined}
                    onClick={() => setNav(kind.id)}
                  >
                    {navigation.get(kind.id)?.icon && <span className={styles.navIcon}>{navigation.get(kind.id)?.icon}</span>}
                    <span className={styles.navLabel}>{kind.kind}</span>
                    {watcherHealth[kind.id]?.state === "live" && (
                      <span className={styles.navCount}>{rows[kind.id]?.length ?? 0}</span>
                    )}
                  </button>
                ))}
              </div>
            )}
          </div>
        ),
      )}
      {[...extraGroups].map(([group, kinds]) => (
        <div key={group}>
          <div className={styles.sectionHeader}>{group}</div>
          {kinds.sort(order).map((kind) => navButton(kind))}
        </div>
      ))}
    </div>
  );
}

/** Built-in kinds belonging to a group, in sidebar order. */
function kindsInGroup(group: NavGroup): ResourceKind[] {
  return KIND_ORDER.filter((k) => KIND_META[k].group === group);
}
