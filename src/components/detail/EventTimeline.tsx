/**
 * Event timeline (B57): a canvas-rendered timeline of Kubernetes events.
 * - Time axis (horizontal)
 * - Events as colored marks (Normal=green, Warning=red)
 * - Swim-lanes by involved object (when viewing workload-level)
 * - Wheel-zoom + drag-pan
 * - Hover tooltip with full event details
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useResolvedTheme } from "../../hooks/useTheme";
import styles from "./EventTimeline.module.css";
import type { EventItem } from "../../providers/types";

interface EventTimelineProps {
  events: EventItem[];
}

interface RenderedDot {
  x: number;
  y: number;
  radius: number;
  event: EventItem;
}

const LEFT_PAD = 120;
const RIGHT_PAD = 30;
const TOP_PAD = 40;
const BOTTOM_PAD = 30;

function clamp(value: number, min: number, max: number) {
  return Math.max(min, Math.min(max, value));
}

export function EventTimeline({ events }: EventTimelineProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const theme = useResolvedTheme();

  // Offset is the fraction of the full time range before the left plot edge.
  const [{ zoom, offset }, setView] = useState({ zoom: 1, offset: 0 });
  const dragStartRef = useRef<{ x: number; offset: number } | null>(null);

  // Hover state for tooltips
  const [hovered, setHovered] = useState<{
    event: EventItem;
    x: number;
    y: number;
  } | null>(null);

  const dotsRef = useRef<RenderedDot[]>([]);

  // Parse event timestamps (falling back to age or now)
  const parsedEvents = useMemo(() => {
    const now = Date.now();
    return events.map((e) => {
      let ts = e.timestamp ? new Date(e.timestamp).getTime() : NaN;
      if (isNaN(ts)) {
        ts = now;
      }
      return { event: e, time: ts };
    });
  }, [events]);

  const { minTime, maxTime } = useMemo(() => {
    const times = parsedEvents.map((p) => p.time);
    if (times.length === 0) {
      const now = Date.now();
      return { minTime: now - 3600000, maxTime: now };
    }
    const min = Math.min(...times);
    const max = Math.max(...times);
    // At least 5 minutes range so points don't collapse to one spot
    const span = Math.max(max - min, 300000);
    return { minTime: max - span, maxTime: max };
  }, [parsedEvents]);

  // Group events by involved object (swim lanes)
  const lanes = useMemo(() => {
    const map = new Map<string, { label: string; items: typeof parsedEvents }>();
    for (const item of parsedEvents) {
      const inv = item.event.involved;
      const key = inv?.kind && inv?.name ? `${inv.kind}/${inv.name}` : "Events";
      if (!map.has(key)) {
        map.set(key, { label: key, items: [] });
      }
      map.get(key)!.items.push(item);
    }
    return Array.from(map.values());
  }, [parsedEvents]);

  // Redraw canvas
  const draw = useCallback(() => {
    const canvas = canvasRef.current;
    const container = containerRef.current;
    if (!canvas || !container) return;

    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const dpr = window.devicePixelRatio || 1;
    const width = container.clientWidth;
    const height = container.clientHeight;

    if (canvas.width !== width * dpr || canvas.height !== height * dpr) {
      canvas.width = width * dpr;
      canvas.height = height * dpr;
    }

    ctx.save();
    ctx.scale(dpr, dpr);
    ctx.clearRect(0, 0, width, height);

    const plotWidth = Math.max(1, width - LEFT_PAD - RIGHT_PAD);
    const timeSpan = maxTime - minTime || 1;
    const palette = getComputedStyle(canvas);
    const warn = palette.getPropertyValue("--status-err").trim();
    const normal = palette.getPropertyValue("--status-ok").trim();

    // Time to X coordinate mapper
    const timeToX = (t: number) => {
      const fraction = (t - minTime) / timeSpan;
      return LEFT_PAD + (fraction - offset) * plotWidth * zoom;
    };

    // Draw horizontal lane guides and labels
    const laneHeight = Math.max(40, (height - TOP_PAD - BOTTOM_PAD) / Math.max(lanes.length, 1));

    ctx.font = "10px JetBrains Mono, monospace";
    ctx.fillStyle = palette.getPropertyValue("--text-secondary").trim();
    ctx.strokeStyle = palette.getPropertyValue("--border-default").trim();
    ctx.lineWidth = 1;

    // Time axis top line
    ctx.beginPath();
    ctx.moveTo(LEFT_PAD, TOP_PAD - 10);
    ctx.lineTo(width - RIGHT_PAD, TOP_PAD - 10);
    ctx.stroke();

    // Time ticks
    const tickCount = Math.max(1, Math.floor(plotWidth / 75));
    for (let i = 0; i <= tickCount; i++) {
      const fraction = i / tickCount;
      const t = minTime + timeSpan * (offset + fraction / zoom);
      const x = LEFT_PAD + plotWidth * fraction;
      ctx.beginPath();
      ctx.moveTo(x, TOP_PAD - 15);
      ctx.lineTo(x, TOP_PAD - 8);
      ctx.stroke();

      const date = new Date(t);
      const timeStr = date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
      ctx.fillText(timeStr, x - 25, TOP_PAD - 20);
    }

    const dots: RenderedDot[] = [];

    lanes.forEach((lane, laneIdx) => {
      const laneY = TOP_PAD + laneIdx * laneHeight + laneHeight / 2;

      // Lane line
      ctx.beginPath();
      ctx.strokeStyle = palette.getPropertyValue("--border-row").trim();
      ctx.moveTo(LEFT_PAD, laneY);
      ctx.lineTo(width - RIGHT_PAD, laneY);
      ctx.stroke();

      // Lane label (truncated)
      ctx.fillStyle = palette.getPropertyValue("--text-secondary").trim();
      const label = lane.label.length > 14 ? lane.label.slice(0, 13) + "…" : lane.label;
      ctx.fillText(label, 12, laneY + 3);

      // Event dots
      for (const item of lane.items) {
        const x = timeToX(item.time);
        if (x < LEFT_PAD - 10 || x > width - RIGHT_PAD + 10) continue;

        const color = item.event.type === "Warning" ? warn : normal;
        const dotRadius = Math.min(8, Math.max(4, 3 + Math.log2(item.event.count || 1)));

        // Outer glow/ring for multiple counts
        if (item.event.count > 1) {
          ctx.beginPath();
          ctx.arc(x, laneY, dotRadius + 3, 0, Math.PI * 2);
          ctx.fillStyle = color;
          ctx.globalAlpha = 0.2;
          ctx.fill();
          ctx.globalAlpha = 1;
        }

        // Dot fill
        ctx.beginPath();
        ctx.arc(x, laneY, dotRadius, 0, Math.PI * 2);
        ctx.fillStyle = color;
        ctx.fill();

        dots.push({
          x,
          y: laneY,
          radius: dotRadius + 4,
          event: item.event,
        });
      }
    });

    dotsRef.current = dots;
    ctx.restore();
  }, [lanes, minTime, maxTime, zoom, offset]);

  useEffect(() => {
    draw();
  }, [draw, theme]);

  // Window resize observer
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    const ro = new ResizeObserver(() => draw());
    ro.observe(container);
    return () => ro.disconnect();
  }, [draw]);

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    const handleWheel = (e: WheelEvent) => {
      if (e.deltaY === 0) return;
      e.preventDefault();
      const rect = container.getBoundingClientRect();
      const plotWidth = Math.max(1, rect.width - LEFT_PAD - RIGHT_PAD);
      const cursor = clamp((e.clientX - rect.left - LEFT_PAD) / plotWidth, 0, 1);
      const factor = e.deltaY < 0 ? 1.15 : 1 / 1.15;
      setView((current) => {
        const zoom = clamp(current.zoom * factor, 1, 20);
        const offset = clamp(current.offset + cursor / current.zoom - cursor / zoom, 0, 1 - 1 / zoom);
        return { zoom, offset };
      });
      setHovered(null);
    };
    container.addEventListener("wheel", handleWheel, { passive: false });
    return () => container.removeEventListener("wheel", handleWheel);
  }, []);

  // Mouse interaction handlers
  const handleMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return;
    dragStartRef.current = { x: e.clientX, offset };
    setHovered(null);
  };

  const handleMouseMove = (e: React.MouseEvent) => {
    const rect = canvasRef.current?.getBoundingClientRect();
    if (!rect) return;

    const dragStart = dragStartRef.current;
    if (dragStart) {
      const plotWidth = Math.max(1, rect.width - LEFT_PAD - RIGHT_PAD);
      const dx = (e.clientX - dragStart.x) / (plotWidth * zoom);
      setView({ zoom, offset: clamp(dragStart.offset - dx, 0, 1 - 1 / zoom) });
      return;
    }

    const mouseX = e.clientX - rect.left;
    const mouseY = e.clientY - rect.top;

    // Check hit test against dots
    const hit = dotsRef.current.find((dot) => {
      const dx = dot.x - mouseX;
      const dy = dot.y - mouseY;
      return Math.sqrt(dx * dx + dy * dy) <= dot.radius;
    });

    if (hit) {
      setHovered({ event: hit.event, x: mouseX + 12, y: mouseY + 12 });
    } else {
      setHovered(null);
    }
  };

  const handleMouseUp = () => {
    dragStartRef.current = null;
  };

  return (
    <div className={styles.wrap}>
      <div className={styles.toolbar}>
        <span className={styles.count}>{events.length} events</span>
        <div className={styles.controls}>
          <span>scroll to zoom · drag to pan</span>
          {zoom > 1 && (
            <button className={styles.resetBtn} onClick={() => setView({ zoom: 1, offset: 0 })}>
              reset view
            </button>
          )}
        </div>
      </div>
      <div
        className={styles.canvasWrap}
        ref={containerRef}
        onMouseDown={handleMouseDown}
        onMouseMove={handleMouseMove}
        onMouseUp={handleMouseUp}
        onMouseLeave={() => {
          handleMouseUp();
          setHovered(null);
        }}
      >
        <canvas ref={canvasRef} className={styles.canvas} />
        {hovered && (
          <div
            className={styles.tooltip}
            role="tooltip"
            style={{
              left: Math.max(8, Math.min(hovered.x, (containerRef.current?.clientWidth ?? 400) - 290)),
              top: Math.max(10, hovered.y),
            }}
          >
            <div className={styles.tooltipHeadline}>
              <span
                className={styles.tooltipType}
                style={{
                  color: hovered.event.type === "Warning" ? "var(--status-err)" : "var(--status-ok)",
                }}
              >
                {hovered.event.type}
              </span>
              <span className={styles.tooltipReason}>{hovered.event.reason}</span>
            </div>
            <div className={styles.tooltipMsg}>{hovered.event.message}</div>
            <div className={styles.tooltipMeta}>
              {hovered.event.age} · count: {hovered.event.count}
            </div>
          </div>
        )}
      </div>
      {/* B84: the timeline is canvas; give assistive tech the same data as text. */}
      <ul className="visuallyHidden">
        {events.map((e, i) => (
          <li key={i}>
            {`${e.type} ${e.reason} · ${e.age} ×${e.count} — ${e.message}`}
          </li>
        ))}
      </ul>
    </div>
  );
}
