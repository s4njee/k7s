import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { Row } from "../../providers/types";
import { useStore } from "../../store";
import { ScaleForm } from "./ScaleForm";

it("uses the latest desired replicas when reopening Scale for a selected deployment", () => {
  const row: Row = {
    uid: "deployment",
    name: "gateway",
    namespace: "prod",
    cells: [{ text: "1/1", tone: "secondary" }],
  };
  const previousRows = useStore.getState().rows;
  useStore.setState({
    rows: { ...previousRows, deployments: [{ ...row, cells: [{ text: "1/2", tone: "warn" }] }] },
  });

  try {
    const onApply = vi.fn();
    render(<ScaleForm kind="deployments" row={row} busy={false} onCancel={() => {}} onApply={onApply} />);
    fireEvent.click(screen.getByRole("button", { name: "Apply" }));
    expect(onApply).toHaveBeenCalledWith(2);
  } finally {
    useStore.setState({ rows: previousRows });
  }
});
