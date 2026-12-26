/**
 * Topology tab (B55): the ownership/reference graph around the selected
 * resource, drawn on a <canvas> — nodes are rounded rects with the kind and a
 * short name, ownership edges are solid, references are dashed. A simple
 * left-to-right layered layout places the graph; clicking a node navigates to
 * it. Colours come from the live design tokens, so both themes render correctly.
 */

import { useEffect, useMemo, useRef, useState } from "react";
import styles from "./TopologyTab.module.css";
import { useStore } from "../../store";
import { getProvider } from "../../providers";
import { useResolvedTheme } from "../../hooks/useTheme";
import { layoutGraph, graphSize, type LayoutNode } from "../../lib/topology";
import { plotColors } from "../../lib/theme";
import type { Topology, TopologyEdge } from "../../providers/types";
import { errDisplay } from "../../lib/errors";
import { applicationTopology, deriveApplications } from "../../lib/applications";

const FONT = "10px 'JetBrains Mono', ui-monospace, monospace";

export function TopologyTab() {
  const row = useStore((s) => s.selectedRow);
  const kind = useStore((s) => s.nav);
  const activeCid = useStore((s) => s.activeCid);
  const inventory = useStore((s) => (kind === "applications" ? s.rows : null));
  const customKinds = useStore((s) => s.customKinds);
  const navigateTo = useStore((s) => s.navigateTo);
  const theme = useResolvedTheme();
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [topo, setTopo] = useState<Topology | null>(null);
  const [error, setError] = useState<string | null>(null);
  const layoutRef = useRef<LayoutNode[]>([]);
  const appTopology = useMemo(() => {
    if (!inventory || !row) return null;
    const app = deriveApplications(inventory, customKinds).find(
      (entry) => entry.instance === row.name && entry.namespace === row.namespace,
    );
    return app ? applicationTopology(app, customKinds) : null;
  }, [inventory, customKinds, row]);
  const graph = kind === "applications" ? appTopology : topo;

  useEffect(() => {
    if (!row || kind === "applications") return;
    let cancelled = false;
    setTopo(null);
    setError(null);
    void getProvider()
      .getTopology({ kind, namespace: row.namespace, name: row.name })
      .then((t) => {
        if (!cancelled) setTopo(t);
      })
      .catch((e) => {
        if (!cancelled) setError(errDisplay(e));
      });
    return () => {
      cancelled = true;
    };
  }, [row?.uid, row?.namespace, row?.name, kind, activeCid]);

  // Lay out and draw whenever the graph or the theme changes.
  useEffect(() => {
    if (!graph) return;
    const layout = layoutGraph(graph.nodes, graph.edges);
    layoutRef.current = layout;
    const size = graphSize(layout);
    const canvas = canvasRef.current;
    if (!canvas) return;
    drawGraph(canvas, layout, graph.edges, size.width, size.height, graph.nodes[0]?.id);
  }, [graph, theme]);

  if (!row) return null;
  if (error && kind !== "applications") return <div className={styles.state}>{error}</div>;
  if (!graph) return <div className={styles.state}>{kind === "applications" ? "no retained application resources" : "loading topology…"}</div>;

  return (
    <div className={styles.wrap}>
      {!!graph.omitted && <div className={styles.state}>{graph.omitted} more resources in the inventory</div>}
      <canvas
        ref={canvasRef}
        className={styles.canvas}
        onClick={(e) => {
          const canvas = canvasRef.current;
          if (!canvas) return;
          const rect = canvas.getBoundingClientRect();
          const x = e.clientX - rect.left;
          const y = e.clientY - rect.top;
          for (const n of layoutRef.current) {
            if (x >= n.x && x <= n.x + n.w && y >= n.y && y <= n.y + n.h) {
              if (n.nav !== "applications") {
                navigateTo({ kind: n.nav, namespace: n.namespace || undefined, name: n.name });
              }
              return;
            }
          }
        }}
      />
      {/* B84: the graph is canvas; give assistive tech the same data as text —
          every node, then every edge as an "owns"/"references" sentence. */}
      <ul className="visuallyHidden" aria-label="topology graph">
        {graph.nodes.map((n) => (
          <li key={n.id}>
            {`${n.kind} ${n.namespace ? `${n.namespace}/` : ""}${n.name}`}
          </li>
        ))}
        {graph.edges.map((e, i) => {
          const from = graph.nodes.find((n) => n.id === e.from);
          const to = graph.nodes.find((n) => n.id === e.to);
          return (
            <li key={i}>
              {`${from?.kind ?? e.from} ${from?.name ?? ""} ${
                e.rel === "ownership" ? "owns" : "references"
              } ${to?.kind ?? e.to} ${to?.name ?? ""}`}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

/** The short form of a name for a node: the pod hash suffix, else the name. */
function shortName(name: string): string {
  const i = name.lastIndexOf("-");
  return i === -1 || name.length - i > 8 ? name : name.slice(i + 1);
}

/** Draw the graph at 1:1 CSS pixels (with device-pixel-ratio crispness). */
function drawGraph(
  canvas: HTMLCanvasElement,
  layout: LayoutNode[],
  edges: TopologyEdge[],
  width: number,
  height: number,
  seedId: string | undefined,
) {
  const dpr = window.devicePixelRatio || 1;
  canvas.width = Math.round(width * dpr);
  canvas.height = Math.round(height * dpr);
  canvas.style.width = `${width}px`;
  canvas.style.height = `${height}px`;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, width, height);

  const colors = plotColors(canvas);
  const byId = new Map(layout.map((n) => [n.id, n]));

  // Edges: a horizontal line from the source's right edge to the target's left,
  // dashed for references (selector/backend) and solid for ownership.
  for (const e of edges) {
    const from = byId.get(e.from);
    const to = byId.get(e.to);
    if (!from || !to) continue;
    ctx.strokeStyle = e.rel === "reference" ? colors.grid : colors.axis;
    ctx.lineWidth = 1.5;
    ctx.setLineDash(e.rel === "reference" ? [4, 3] : []);
    ctx.beginPath();
    ctx.moveTo(from.x + from.w, from.y + from.h / 2);
    ctx.lineTo(to.x, to.y + to.h / 2);
    ctx.stroke();
    ctx.setLineDash([]);
  }

  // Nodes: rounded rects; the seed is highlighted with the accent.
  for (const n of layout) {
    const isSeed = n.id === seedId;
    ctx.fillStyle = isSeed ? colors.accent2 : colors.surface;
    ctx.strokeStyle = isSeed ? colors.accent : colors.grid;
    ctx.lineWidth = isSeed ? 2 : 1;
    roundRect(ctx, n.x, n.y, n.w, n.h, 6);
    ctx.fill();
    ctx.stroke();

    ctx.font = isSeed ? "600 10px 'JetBrains Mono', ui-monospace, monospace" : FONT;
    ctx.fillStyle = isSeed ? "#0a0a0c" : colors.axis;
    ctx.fillText(n.kind, n.x + 8, n.y + 13);
    ctx.font = FONT;
    ctx.fillStyle = isSeed ? "#121216" : colors.axis;
    ctx.fillText(shortName(n.name), n.x + 8, n.y + 27);
  }
}

function roundRect(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number) {
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.arcTo(x + w, y, x + w, y + h, r);
  ctx.arcTo(x + w, y + h, x, y + h, r);
  ctx.arcTo(x, y + h, x, y, r);
  ctx.arcTo(x, y, x + w, y, r);
  ctx.closePath();
}
