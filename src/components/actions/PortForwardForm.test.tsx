import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import type { Row } from "../../providers/types";
import { PortForwardForm } from "./PortForwardForm";

it("defaults to the first TCP service port even when its name and IP contain numbers", () => {
  const row: Row = {
    uid: "service",
    name: "http2-gateway",
    namespace: "staging",
    cells: ["http2-gateway", "staging", "ClusterIP", "10.96.14.22", "53/UDP, 8081/TCP, 8443/TCP", "1d"]
      .map((text) => ({ text, tone: "secondary" })),
  };
  render(<PortForwardForm kind="services" row={row} busy={false} onCancel={() => {}} onForward={() => {}} />);
  expect(screen.getByRole("spinbutton", { name: "Service port" })).toHaveValue(8081);
});
