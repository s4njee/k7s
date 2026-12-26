/**
 * Properties tab (B13, B18): what the selected object is actually wired to.
 *
 * The backend decides both the content and the shape — it returns an ordered list
 * of sections, each a field grid, a table, or chips. This renders that document
 * generically via SectionView.
 */

import { useEffect, useMemo, useState } from "react";
import styles from "./PropertiesTab.module.css";
import { useStore } from "../../store";
import { getProvider } from "../../providers";
import { useNow } from "../../hooks/useNow";
import { SectionView } from "./properties/SectionView";
import { MetadataEditor } from "./properties/MetadataEditor";
import type { Properties } from "../../providers/types";
import { errDisplay } from "../../lib/errors";
import { deriveApplications, helmApplications } from "../../lib/applications";
import { extensionSections, propertySection } from "../../lib/extensions";
import { tabsFor } from "../../lib/kinds";
import type { Json } from "../../../packages/k7s-extension-api";

export function PropertiesTab() {
  const row = useStore((s) => s.selectedRow);
  const kind = useStore((s) => s.nav);
  const activeCid = useStore((s) => s.activeCid);
  const rows = useStore((s) => (kind === "helm" ? s.rows : null));
  const customKinds = useStore((s) => s.customKinds);
  const catalog = useStore((s) => s.extensions);
  const sections = useMemo(() => extensionSections(catalog, kind), [catalog, kind]);
  const native = tabsFor(kind, !!row?.pod).includes("properties");
  const [extensionObject, setExtensionObject] = useState<Json | undefined>();
  const [extensionError, setExtensionError] = useState<string | null>(null);
  const [props, setProps] = useState<Properties | null>(null);
  const [error, setError] = useState<string | null>(null);
  // Bumped by a rollout undo so the ReplicaSets table refreshes to the new
  // revision the controller is about to create.
  const [refreshKey, setRefreshKey] = useState(0);
  const now = useNow();
  const applications = useMemo(
    () => (rows && row ? helmApplications(deriveApplications(rows, customKinds), row) : []),
    [rows, customKinds, row],
  );

  useEffect(() => {
    if (!row || !native) return;
    let cancelled = false;
    setProps(null);
    setError(null);
    void getProvider()
      .getProperties({ kind, namespace: row.namespace, name: row.name })
      .then((p) => {
        if (!cancelled) setProps(p);
      })
      .catch((e) => {
        if (!cancelled) setError(errDisplay(e));
      });
    return () => {
      cancelled = true;
    };
  }, [row?.uid, row?.namespace, row?.name, kind, refreshKey, activeCid, native]);

  useEffect(() => {
    setExtensionObject(undefined);
    setExtensionError(null);
    const workflow = getProvider().extensions;
    if (!workflow || !activeCid || !sections.length || !row) return;
    let cancelled = false;
    void workflow.object(activeCid, { kind, namespace: row.namespace, name: row.name })
      .then((object) => { if (!cancelled) setExtensionObject(object); })
      .catch((failure) => { if (!cancelled) setExtensionError(errDisplay(failure)); });
    return () => { cancelled = true; };
  }, [row?.uid, row?.namespace, row?.name, kind, refreshKey, activeCid, sections.length]);

  if (native && error && !sections.length) return <div className={styles.state}>{error}</div>;
  if (native && !props && !sections.length) return <div className={styles.state}>loading properties…</div>;

  // Only a Deployment's properties carry a ReplicaSets table, so the rollback
  // action (B34b) is keyed on the selected row being a Deployment.
  const rollout =
    kind === "deployments" && row
      ? {
          namespace: row.namespace ?? "",
          name: row.name,
          onChanged: () => setRefreshKey((k) => k + 1),
        }
      : undefined;

  // Only a Secret's properties carry the Data table, so the per-key copy buttons
  // (B37) are keyed on the selected row being a Secret.
  const secretRef =
    kind === "secrets" && row ? { namespace: row.namespace ?? "", name: row.name } : undefined;

  // A Helm release's History table carries the rollback actions (B81), keyed on
  // the selected row being a Helm release.
  const helmRollback =
    kind === "helm" && row
      ? {
          namespace: row.namespace ?? "",
          name: row.name,
          onChanged: () => setRefreshKey((k) => k + 1),
        }
      : undefined;

  return (
    <div className={styles.wrap}>
      {/* B88/v5 B62: the inline labels/annotations editor; a patch bumps the
          refresh key so the properties document re-gathers. */}
      {row && (
        <MetadataEditor key={row.uid} onChanged={() => setRefreshKey((k) => k + 1)} />
      )}
      {applications.length > 0 && (
        <SectionView
          now={now}
          section={{
            title: "Applications",
            body: {
              type: "table",
              columns: ["INSTANCE", "NAMESPACE"],
              rows: applications.map((target) => [
                { text: target.name, tone: "secondary", nav: target },
                { text: target.namespace ?? "", tone: "muted" },
              ]),
            },
          }}
        />
      )}
      {native && !props && <div className={styles.state}>{error ?? "loading properties…"}</div>}
      {native && props?.sections.map((s) => (
        <SectionView
          key={s.title}
          section={s}
          now={now}
          rollout={rollout}
          secretRef={secretRef}
          helmRollback={helmRollback}
        />
      ))}
      {!!sections.length && row && (
        extensionObject === undefined
          ? <div className={styles.state}>{extensionError ?? "loading extension properties…"}</div>
          : sections.map((section, index) => (
            <SectionView key={index} now={now} section={propertySection(section, extensionObject, { kind, name: row.name, namespace: row.namespace })} />
          ))
      )}
    </div>
  );
}
