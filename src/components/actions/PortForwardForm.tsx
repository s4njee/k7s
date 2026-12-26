/**
 * Port forward form for services and pods.
 */

import { useState } from "react";
import styles from "./ActionList.module.css";
import { KIND_META } from "../../lib/kinds";
import { kubectlCommand } from "../../lib/kubectl";
import { KubectlPreview } from "./KubectlPreview";
import type { KindId, Row } from "../../providers/types";

interface PortForwardFormProps {
  kind: KindId;
  row: Row;
  busy: boolean;
  onCancel: () => void;
  onForward: (port: number) => void;
}

/** A sensible default port: the service's first, else the usual HTTP guess. */
function defaultPort(row: Row, kind: KindId): number {
  if (kind === "services") {
    const ports = row.cells[KIND_META.services.columns.indexOf("PORTS")]?.text ?? "";
    const firstTcpPort = /(?:^|,\s*)(\d{1,5})\/TCP\b/.exec(ports)?.[1];
    if (firstTcpPort) return Number(firstTcpPort);
  }
  return 8080;
}

export function PortForwardForm({ kind, row, busy, onCancel, onForward }: PortForwardFormProps) {
  const [port, setPort] = useState(() => defaultPort(row, kind));

  return (
    <div className={styles.menu}>
      <div className={styles.confirm}>
        <div className={styles.confirmText}>
          {kind === "services" ? "Forward service port" : "Forward pod port"}
        </div>
        <input
          type="number"
          min={1}
          max={65535}
          aria-label={kind === "services" ? "Service port" : "Pod port"}
          value={port}
          onChange={(e) => setPort(Number(e.target.value))}
          style={{
            background: "var(--bg-terminal)",
            border: "1px solid var(--border-control)",
            borderRadius: "var(--radius-sm)",
            color: "var(--text-body)",
            fontFamily: "var(--font-mono)",
            fontSize: 11.5,
            padding: "4px 8px",
          }}
        />
        <div className={styles.confirmRow}>
          <button type="button" className={styles.cancelBtn} onClick={onCancel}>
            Cancel
          </button>
          <button
            type="button"
            className={styles.applyBtn}
            disabled={busy || !Number.isInteger(port) || port < 1 || port > 65535}
            onClick={() => onForward(port)}
          >
            Forward
          </button>
        </div>
        <KubectlPreview commands={kubectlCommand("forward", kind, [row], { port })} note="the local port is picked automatically (the app's port-forward does the same)" />
      </div>
    </div>
  );
}
