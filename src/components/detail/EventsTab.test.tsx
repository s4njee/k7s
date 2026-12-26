import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { EventItem } from "../../providers/types";
import { EventsTab } from "./EventsTab";
import styles from "./EventsTab.module.css";

const { getEvents } = vi.hoisted(() => ({ getEvents: vi.fn() }));
vi.mock("../../providers", () => ({ getProvider: () => ({ getEvents }) }));
vi.mock("../../store", () => ({
  useStore: (select: (state: unknown) => unknown) =>
    select({
      selectedRow: { uid: "fixture-uid", namespace: "fixture", name: "crash-loop" },
      nav: "pods",
      activeCid: "kind-fixture",
    }),
}));
vi.mock("./EventTimeline", () => ({
  EventTimeline: ({ events }: { events: EventItem[] }) => <div>timeline of {events.length} events</div>,
}));

function fixtureEvents(count: number): EventItem[] {
  return Array.from({ length: count }, (_, i) => ({
    type: "Warning",
    reason: "BackOff",
    message: `fixture event ${i + 1}`,
    count: 1,
    age: "1m",
  }));
}

describe("event views", () => {
  it("leaves the timeline unavailable for fewer than five events", async () => {
    getEvents.mockResolvedValueOnce(fixtureEvents(4));
    render(<EventsTab />);
    expect(await screen.findByText("fixture event 4")).toBeVisible();
    expect(screen.queryByRole("button", { name: "timeline" })).toBeNull();
  });

  it("restores the cards scroll position after viewing the timeline", async () => {
    getEvents.mockResolvedValueOnce(fixtureEvents(12));
    const { container } = render(<EventsTab />);
    const timeline = await screen.findByRole("button", { name: "timeline" });
    const list = container.querySelector<HTMLDivElement>(`.${styles.list}`);
    expect(list).not.toBeNull();
    list!.scrollTop = 90;

    fireEvent.click(timeline);
    expect(screen.getByText("timeline of 12 events")).toBeVisible();
    expect(timeline).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: "cards" }));
    expect(container.querySelector<HTMLDivElement>(`.${styles.list}`)?.scrollTop).toBe(90);
  });
});
