import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import FileSummaryCard from "./FileSummaryCard";

/** Build a single-hunk unified patch from added/removed content lines. */
const patch = (added: string[], removed: string[]) =>
  [
    "@@ -1 +1",
    ...removed.map((l) => `-${l}`),
    ...added.map((l) => `+${l}`),
  ].join("\n");

describe("FileSummaryCard", () => {
  it("sums the per-file stats into the header totals", () => {
    // file 1: +2 −1; file 2: +0 −3 → totals +2 −4
    render(
      <FileSummaryCard
        diffs={[
          { path: "src/a.ts", patch: patch(["x1", "x2"], ["y1"]) },
          { path: "src/b.ts", patch: patch([], ["z1", "z2", "z3"]) },
        ]}
      />,
    );
    expect(screen.getByText("2 files changed")).toBeTruthy();
    // The header totals render while collapsed.
    expect(screen.getByText("+2")).toBeTruthy();
    expect(screen.getByText("−4")).toBeTruthy();
    // Expand to check the per-file rows.
    fireEvent.click(screen.getByRole("button"));
    const rowA = screen.getByText("src/a.ts").parentElement!;
    expect(rowA.textContent).toContain("+2");
    expect(rowA.textContent).toContain("−1");
    const rowB = screen.getByText("src/b.ts").parentElement!;
    expect(rowB.textContent).toContain("+0");
    expect(rowB.textContent).toContain("−3");
  });

  it("renders one row for a single-file patch", () => {
    const { container } = render(
      <FileSummaryCard diffs={[{ path: "src/a.ts", patch: patch(["x"], ["y"]) }]} />,
    );
    expect(screen.getByText("1 file changed")).toBeTruthy();
    // Collapsed by default: no rows yet.
    expect(container.querySelectorAll(".h-8")).toHaveLength(0);
    // Expand to check the single row.
    fireEvent.click(screen.getByRole("button"));
    expect(container.querySelectorAll(".h-8")).toHaveLength(1);
    expect(screen.getByText("src/a.ts")).toBeTruthy();
  });

  it("renders +0 −0 for a malformed patch (no crash)", () => {
    render(
      <FileSummaryCard
        diffs={[{ path: "src/a.ts", patch: "no plus or minus lines here" }]}
      />,
    );
    expect(screen.getByText("1 file changed")).toBeTruthy();
    // Header totals read +0 −0.
    expect(screen.getAllByText("+0")).toHaveLength(1);
    expect(screen.getAllByText("−0")).toHaveLength(1);
  });

  it("dedupes by path (last wins) before computing stats", () => {
    // The store re-emits a standalone `diff` on every `tool_call_update`
    // carrying content: the same file appears twice in a turn.
    render(
      <FileSummaryCard
        diffs={[
          { path: "src/a.ts", patch: patch(["x"], ["y"]) }, // +1 −1
          { path: "src/a.ts", patch: patch(["x1", "x2"], ["y1", "y2", "y3"]) }, // +2 −3
        ]}
      />,
    );
    expect(screen.getByText("1 file changed")).toBeTruthy();
    // The LATEST patch wins: header total +2 −3.
    expect(screen.getAllByText("+2")).toHaveLength(1);
    expect(screen.getAllByText("−3")).toHaveLength(1);
    expect(screen.queryByText("+1")).toBeNull();
    expect(screen.queryByText("−1")).toBeNull();
  });

  it("starts collapsed and toggles open on click", () => {
    render(
      <FileSummaryCard
        diffs={[{ path: "src/a.ts", patch: patch(["x"], ["y"]) }]}
      />,
    );
    // Collapsed by default: the file row is not in the DOM.
    expect(screen.queryByText("src/a.ts")).toBeNull();
    const button = screen.getByRole("button");
    expect(button.getAttribute("aria-expanded")).toBe("false");
    // Click to expand.
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("src/a.ts")).toBeTruthy();
    // Click again to collapse.
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText("src/a.ts")).toBeNull();
  });
});