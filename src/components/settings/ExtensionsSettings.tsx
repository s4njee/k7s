import { useState } from "react";
import { useStore } from "../../store";
import { errDisplay } from "../../lib/errors";
import type { ExtensionCatalog, ExtensionWorkflow } from "../../lib/extensions";
import styles from "./MetricsSettings.module.css";

export function ExtensionsSettings({ workflow }: { workflow: ExtensionWorkflow }) {
  const catalog = useStore((state) => state.extensions);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function update(change: () => Promise<ExtensionCatalog>) {
    setBusy(true);
    setError(null);
    try {
      const extensions = await change();
      useStore.setState({ extensions, sortCol: null });
    } catch (failure) {
      setError(errDisplay(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className={styles.settings}>
      {catalog.directory && <p><code>{catalog.directory}</code></p>}
      <div className={styles.row}>
        <button type="button" disabled={busy} onClick={() => void update(() => workflow.list(true))}>
          Reload extensions
        </button>
      </div>
      {(error || catalog.error) && <p className={styles.error} role="alert">{error ?? catalog.error}</p>}
      {catalog.packages.length === 0 && catalog.rejected.length === 0 && <p>No extensions installed.</p>}
      {catalog.packages.map(({ manifest }) => {
        const enabled = !catalog.disabled.includes(manifest.id);
        return (
          <label className={styles.row} key={manifest.id}>
            <input
              type="checkbox" checked={enabled} disabled={busy}
              onChange={(event) => void update(() => workflow.toggle(manifest.id, event.target.checked))}
            />
            {manifest.name} · {manifest.version} · API {manifest.apiVersion}
          </label>
        );
      })}
      {catalog.rejected.map(({ directory, message }) => (
        <p key={directory} className={styles.error} role="alert">{directory} · {message}</p>
      ))}
    </div>
  );
}
