/**
 * Logs tab UI (Design §4-Logs, B29): filter/search, container cycler, timestamp
 * toggle, follow/pause, the previous-container toggle and since window, save to
 * file, the streaming viewport (auto-scrolls while following), and the footer.
 * The stream lifecycle lives in useLogStream.
 */

import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import styles from "./LogsTab.module.css";
import { useStore } from "../../store";
import { getProvider } from "../../providers";
import { useLogStream } from "../../hooks/useLogStream";
import { hasLogs } from "../../lib/kinds";
import {
  hasPrevious,
  shortPod,
  sinceSeconds,
  SINCE_OPTIONS,
  sourceColor,
} from "../../lib/logview";
import type { LogLine } from "../../providers/types";
import { errDisplay } from "../../lib/errors";

/** Color per log level for the level column. */
const LEVEL_COLOR: Record<string, string> = {
  INFO: "var(--accent)",
  WARN: "var(--status-warn)",
  ERROR: "var(--status-err)",
  DEBUG: "var(--text-muted)",
};

/** Message tint: ERROR/WARN get soft tints, everything else is secondary. */
function msgColor(level: string): string {
  if (level === "ERROR") return "var(--status-err-msg)";
  if (level === "WARN") return "var(--status-warn-msg)";
  return "var(--text-secondary)";
}

export function LogsTab() {
  // Drive the stream for as long as this tab is mounted.
  useLogStream();

  const row = useStore((s) => s.selectedRow);
  const nav = useStore((s) => s.nav);
  const logBuffer = useStore((s) => s.logBuffer);
  const logSearch = useStore((s) => s.logSearch);
  const setLogSearch = useStore((s) => s.setLogSearch);
  const showTimestamps = useStore((s) => s.showTimestamps);
  const toggleTimestamps = useStore((s) => s.toggleTimestamps);
  const following = useStore((s) => s.following);
  const toggleFollow = useStore((s) => s.toggleFollow);
  const containerIndex = useStore((s) => s.containerIndex);
  const cycleContainer = useStore((s) => s.cycleContainer);
  const previous = useStore((s) => s.logPrevious);
  const setLogPrevious = useStore((s) => s.setLogPrevious);
  const since = useStore((s) => s.logSince);
  const setLogSince = useStore((s) => s.setLogSince);

  // Transient save feedback: which file was written, or why it wasn't.
  const [saveNote, setSaveNote] = useState<string | null>(null);
  const [anomaliesOnly, setAnomaliesOnly] = useState(false);

  // A pod streams its containers; a workload (Deployment/STS/DS) streams the
  // bundle of every matching pod's logs, tagged per line with its pod (B31).
  const isPod = !!row?.pod;
  const workload = !isPod && hasLogs(nav, isPod);

  // Multi-container pods get an "all" option ("") first; "(all)" is its label and
  // turns on the per-line container tag column.
  const containers = row?.pod?.containers ?? [];
  const options = containers.length > 1 ? [...containers, ""] : containers;
  const current = options.length ? options[containerIndex % options.length] : "";
  const containerLabel = current === "" ? "(all)" : current;
  const showContainerTag = current === "" && containers.length > 1;

  const anomalies = useMemo(() => {
    const counts = new Map<string, number>();
    for (const line of logBuffer) {
      if (line.pattern) counts.set(line.pattern, (counts.get(line.pattern) ?? 0) + 1);
    }
    if (![...counts.values()].some((count) => count > 3)) return new Set<string>();
    return new Set([...counts].filter(([, count]) => count <= 3).map(([pattern]) => pattern));
  }, [logBuffer]);

  // Client-side filter on message + level (buffer itself is untouched).
  const filtered = useMemo(() => {
    const q = logSearch.trim().toLowerCase();
    if (!q && !anomaliesOnly) return logBuffer;
    return logBuffer.filter(
      (l) => (!anomaliesOnly || (!!l.pattern && anomalies.has(l.pattern))) &&
        (!q || l.msg.toLowerCase().includes(q) || l.level.toLowerCase().includes(q)),
    );
  }, [logBuffer, logSearch, anomaliesOnly, anomalies]);

  // Offered only when a container has actually restarted — see hasPrevious.
  const showPrevious = hasPrevious(row?.pod?.restarts);

  /** Save the *full* log (not the ring buffer) to a file the user picks. */
  async function save() {
    if (!row) return;
    setSaveNote("saving…");
    try {
      const ref = { kind: nav, namespace: row.namespace, name: row.name };
      const result = workload
        ? await getProvider().saveWorkloadLogs(ref, { sinceSeconds: sinceSeconds(since) })
        : await getProvider().saveLogs(ref, current, {
            sinceSeconds: sinceSeconds(since),
            previous,
          });
      // null means the dialog was cancelled — not an error, and not worth a note.
      setSaveNote(result ? `saved ${result.lines} lines` : null);
    } catch (e) {
      setSaveNote(`save failed: ${errDisplay(e)}`);
    }
  }

  // The note is feedback, not state; it shouldn't linger over the next question.
  useEffect(() => {
    if (!saveNote || saveNote === "saving…") return;
    const t = setTimeout(() => setSaveNote(null), 4000);
    return () => clearTimeout(t);
  }, [saveNote]);

  // Auto-scroll to the bottom on new lines, but only while following.
  const viewportRef = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (following && viewportRef.current) {
      const el = viewportRef.current;
      el.scrollTop = el.scrollHeight;
    }
  }, [filtered, following]);

  // When resuming (following flips on), jump to bottom immediately.
  useEffect(() => {
    if (following && viewportRef.current) {
      viewportRef.current.scrollTop = viewportRef.current.scrollHeight;
    }
  }, [following]);

  return (
    <>
      <div className={styles.toolbar}>
        <div className={styles.search}>
          <span className={styles.searchIcon} aria-hidden="true">⌕</span>
          <input
            className={styles.searchInput}
            value={logSearch}
            onChange={(e) => setLogSearch(e.target.value)}
            placeholder="filter logs…"
          />
        </div>

        <button
          type="button"
          className={`${styles.toggle} ${anomaliesOnly ? styles.toggleActive : ""}`}
          onClick={() => setAnomaliesOnly(!anomaliesOnly)}
          aria-pressed={anomaliesOnly}
        >
          anomalies only
        </button>

        {/* Container cycler (cycles through the pod's containers, plus "all").
            A workload bundle has no container to pick — it's every pod already. */}
        {!workload && (
          <button
            type="button"
            className={styles.button}
            onClick={cycleContainer}
            title="container"
            aria-label="container"
          >
            <span className={styles.buttonGlyph} aria-hidden="true">▣</span>
            {containerLabel}
            {options.length > 1 && <span className={styles.buttonChevron} aria-hidden="true">▼</span>}
          </button>
        )}

        {/* Timestamp toggle. */}
        <button
          type="button"
          className={`${styles.toggle} ${showTimestamps ? styles.toggleActive : ""}`}
          onClick={toggleTimestamps}
          aria-pressed={showTimestamps}
        >
          ts
        </button>

        {/* How far back to read. */}
        <select
          className={styles.select}
          value={since}
          onChange={(e) => setLogSince(e.target.value as (typeof SINCE_OPTIONS)[number])}
          aria-label="how far back to read"
        >
          {SINCE_OPTIONS.map((o) => (
            <option key={o} value={o}>
              {o === "all" ? "all time" : `last ${o}`}
            </option>
          ))}
        </select>

        {/* Previous container — only offered when there *is* one to read (B29).
            A pod that has never restarted has no previous generation, and asking
            for one is a 400. A workload bundle has no single container either. */}
        {!workload && showPrevious && (
          <button
            type="button"
            className={`${styles.toggle} ${previous ? styles.toggleActive : ""}`}
            onClick={() => setLogPrevious(!previous)}
            title="read the previous container — what it printed before it died"
            aria-pressed={previous}
          >
            ↺ previous
          </button>
        )}

        <button
          type="button"
          className={styles.button}
          onClick={() => void save()}
          title="save the full log to a file"
        >
          <span className={styles.buttonGlyph} aria-hidden="true">⇩</span>
          save
        </button>

        {/* Follow / pause. Meaningless for a previous read: that container is
            dead, so there is nothing to follow. */}
        {!previous && (
          <button
            type="button"
            className={`${styles.follow} ${following ? styles.following : styles.paused}`}
            onClick={toggleFollow}
            aria-pressed={following}
          >
            {following ? "⏸ pause" : "▶ follow"}
          </button>
        )}
      </div>

      <div className={styles.viewport} ref={viewportRef}>
        {filtered.map((line, i) => (
          <LogRow
            key={i}
            line={line}
            anomaly={!!line.pattern && anomalies.has(line.pattern)}
            showTs={showTimestamps}
            showPod={workload}
            showContainer={showContainerTag || workload}
          />
        ))}
      </div>

      <div className={styles.footer}>
        <span role="status">{filtered.length} lines</span>
        <span>{workload ? "pods: all" : `container: ${containerLabel}`}</span>
        {saveNote && <span className={styles.saveNote} role="status">{saveNote}</span>}
        {previous ? (
          <span style={{ color: "var(--status-warn)" }}>↺ previous container</span>
        ) : (
          <span style={{ color: following ? "var(--status-ok)" : "var(--status-warn)" }}>
            {following ? "● streaming" : "⏸ paused"}
          </span>
        )}
      </div>
    </>
  );
}

/**
 * A single log line row: timestamp (optional), pod tag (workload bundle, B31 —
 * tinted with the pod's per-source colour), container tag (in "all" mode),
 * level column, message.
 */
function LogRow({
  line,
  anomaly,
  showTs,
  showPod,
  showContainer,
}: {
  line: LogLine;
  anomaly: boolean;
  showTs: boolean;
  showPod: boolean;
  showContainer: boolean;
}) {
  return (
    <div className={`${styles.line} ${anomaly ? styles.anomaly : ""}`}>
      {showTs && <span className={styles.lineTs}>{line.ts}</span>}
      {showPod && line.pod && (
        <span
          className={styles.linePod}
          style={{ color: sourceColor(line.pod) }}
          title={line.pod}
        >
          {shortPod(line.pod)}
        </span>
      )}
      {showContainer && line.container && (
        <span className={styles.lineContainer}>{line.container}</span>
      )}
      <span className={styles.lineLevel} style={{ color: LEVEL_COLOR[line.level] ?? "var(--text-muted)" }}>
        {line.level}
      </span>
      <div className={styles.lineMsg} style={{ color: msgColor(line.level) }}>
        <span>{line.msg}</span>
        {/^[\s]*[\[{]/.test(line.msg) && <StructuredLog key={line.msg} message={line.msg} />}
      </div>
    </div>
  );
}

function StructuredLog({ message }: { message: string }) {
  const [open, setOpen] = useState(false);
  const entry: unknown = useMemo(() => {
    if (!open) return undefined;
    try {
      return JSON.parse(message) as unknown;
    } catch {
      return undefined;
    }
  }, [open, message]);
  return (
    <details className={styles.structured} onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary>JSON</summary>
      {open && (entry === undefined ? <div>Incomplete or invalid JSON</div> : <JsonValue label="root" value={entry} initialOpen />)}
    </details>
  );
}

function JsonValue({ label, value, initialOpen = false }: { label: string; value: unknown; initialOpen?: boolean }) {
  const [expanded, setExpanded] = useState(initialOpen);
  if (typeof value !== "object" || value === null) {
    return <div>{label}: {JSON.stringify(value)}</div>;
  }
  const entries = Object.entries(value);
  const description = Array.isArray(value) ? `[${entries.length} items]` : `{${entries.length} keys}`;
  return (
    <details open={expanded} onToggle={(event) => setExpanded(event.currentTarget.open)}>
      <summary>{label} {description}</summary>
      {expanded && <div className={styles.jsonChildren}>
        {entries.map(([key, child]) => <JsonValue key={key} label={key} value={child} />)}
      </div>}
    </details>
  );
}
