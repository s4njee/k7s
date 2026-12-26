/**
 * Events tab (Design §4-Events, B57). Fetches events for the selected pod on open (and
 * on pod change) and renders them as cards (Normal green / Warning red) or as an interactive
 * canvas timeline.
 */

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import styles from "./EventsTab.module.css";
import { useStore } from "../../store";
import { getProvider } from "../../providers";
import { EventTimeline } from "./EventTimeline";
import type { EventItem } from "../../providers/types";

export function EventsTab() {
  const row = useStore((s) => s.selectedRow);
  const kind = useStore((s) => s.nav);
  const activeCid = useStore((s) => s.activeCid);
  const [events, setEvents] = useState<EventItem[] | null>(null);

  useEffect(() => {
    if (!row) return;
    let cancelled = false;
    setEvents(null); // show loading while fetching
    void getProvider()
      .getEvents({ kind, namespace: row.namespace, name: row.name })
      .then((items) => {
        if (!cancelled) setEvents(items);
      })
      .catch(() => {
        if (!cancelled) setEvents([]);
      });
    return () => {
      cancelled = true;
    };
  }, [row?.uid, row?.namespace, row?.name, kind, activeCid]);

  if (events === null) {
    return <div className={styles.empty}>loading events…</div>;
  }
  if (events.length === 0) {
    // Empty is the normal case for a healthy, long-running object: the API server
    // drops events after ~1h, so silence here means "nothing lately", not "never".
    // Say so, and point at the cluster feed which is where problems surface (B14).
    return (
      <div className={styles.empty}>
        no recent events — events expire after ~1h
        <div className={styles.emptyHint}>see Cluster → Events for the live feed</div>
      </div>
    );
  }

  return <EventViews key={JSON.stringify([activeCid, kind, row?.uid])} events={events} />;
}

function EventViews({ events }: { events: EventItem[] }) {
  const [viewMode, setViewMode] = useState<"list" | "timeline">("list");
  const listRef = useRef<HTMLDivElement>(null);
  const listScrollTop = useRef(0);

  useLayoutEffect(() => {
    if (viewMode === "list" && listRef.current) {
      listRef.current.scrollTop = listScrollTop.current;
    }
  }, [viewMode]);

  return (
    <div className={styles.wrap}>
      {events.length >= 5 && (
        <div className={styles.toolbar}>
          <div className={styles.viewToggle}>
            <button
              className={`${styles.toggleBtn} ${viewMode === "list" ? styles.toggleActive : ""}`}
              aria-pressed={viewMode === "list"}
              onClick={() => setViewMode("list")}
            >
              cards
            </button>
            <button
              className={`${styles.toggleBtn} ${viewMode === "timeline" ? styles.toggleActive : ""}`}
              aria-pressed={viewMode === "timeline"}
              onClick={() => {
                if (listRef.current) listScrollTop.current = listRef.current.scrollTop;
                setViewMode("timeline");
              }}
            >
              timeline
            </button>
          </div>
        </div>
      )}

      {viewMode === "timeline" ? (
        <EventTimeline events={events} />
      ) : (
        <div className={styles.list} ref={listRef}>
          {events.map((ev, i) => (
            <div key={i} className={styles.card}>
              <span
                className={styles.type}
                style={{ color: ev.type === "Warning" ? "var(--status-err)" : "var(--status-ok)" }}
              >
                {ev.type}
              </span>
              <div className={styles.body}>
                <div className={styles.headline}>
                  <span className={styles.reason}>{ev.reason}</span>
                  <span className={styles.meta}>
                    {ev.age} · ×{ev.count}
                  </span>
                </div>
                <div className={styles.message}>{ev.message}</div>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
