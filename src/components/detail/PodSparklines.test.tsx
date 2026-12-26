import { render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { PodSparklines } from "./PodSparklines";

const { podHistory } = vi.hoisted(() => ({ podHistory: vi.fn() }));
vi.mock("../../providers", async (importOriginal) => ({
  ...await importOriginal<typeof import("../../providers")>(),
  getProvider: () => ({ podHistory }),
}));

beforeEach(() => podHistory.mockReset());

describe("pod history resource limits (B58)", () => {
  it.each([
    [400, "var(--accent)"],
    [440, "var(--status-warn)"],
    [480, "var(--status-err)"],
  ])("renders the CPU references and expected tint at %i millicores", async (cpuMillis, color) => {
    podHistory.mockResolvedValue([
      { ts: 1, cpuMillis: 100, memBytes: 1024 },
      { ts: 2, cpuMillis, memBytes: 2048 },
    ]);
    render(
      <PodSparklines
        namespace="fixture"
        name="limited"
        resources={{ cpuLimitMillis: 500, cpuRequestMillis: 100, memLimitBytes: null, memRequestBytes: null }}
      />,
    );

    const chart = await screen.findByRole("img", { name: "CPU history" });
    const lines = chart.querySelectorAll("line");
    expect(lines).toHaveLength(2);
    expect(lines[0]).not.toHaveAttribute("stroke-dasharray");
    expect(lines[1]).toHaveAttribute("stroke-dasharray", "3 2");
    expect(Number(lines[0].getAttribute("y1"))).toBeLessThan(Number(lines[1].getAttribute("y1")));
    expect(chart.querySelector("path")).toHaveStyle({ fill: color });
    expect(screen.getByTitle(`CPU ${cpuMillis}m · request 100m · limit 500m`)).toBeVisible();
  });

  it("draws sampled history without references for an unrestricted pod", async () => {
    podHistory.mockResolvedValue([
      { ts: 1, cpuMillis: 10, memBytes: 1024 },
      { ts: 2, cpuMillis: 19, memBytes: 2048 },
    ]);
    render(<PodSparklines namespace="fixture" name="unrestricted" />);
    expect((await screen.findByRole("img", { name: "CPU history" })).querySelectorAll("line")).toHaveLength(0);
  });

  it("leaves the header unchanged when Prometheus has no history", async () => {
    podHistory.mockResolvedValue([]);
    const { container } = render(<PodSparklines namespace="fixture" name="unavailable" />);
    await waitFor(() => expect(podHistory).toHaveBeenCalledOnce());
    expect(container).toBeEmptyDOMElement();
  });
});
