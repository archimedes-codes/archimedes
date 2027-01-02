import { render, screen } from "@testing-library/react";
import { fireEvent } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import type { ToolCallMessage } from "../lib/toolGroups";
import ChangesGroupCard from "./ChangesGroupCard";

// Fixture helper (same shape as `toolGroups.test.ts`, but the NARROWED
// `ToolCallMessage` type — the component's prop is `ToolCallMessage[]`,
// not the `Message` union): the `tool-call` variant needs `id`, `title`,
// `status`, `at`.
const tool = (
  id: string,
  title: string,
  at: number,
  status: "pending" | "completed" | "failed" = "completed",
  rawInput?: unknown,
): ToolCallMessage => ({ kind: "tool-call", id, title, status, at, rawInput });

describe("ChangesGroupCard", () => {
  it("renders the Changes header with the file count", () => {
    const { container } = render(
      <ChangesGroupCard
        messages={[
          tool("t1", "write", 1, "completed", { path: "/a/b/c.ts" }),
          tool("t2", "write", 2, "completed", { path: "/a/b/d.ts" }),
        ]}
      />,
    );
    expect(screen.getByText("Edited")).toBeTruthy();
    expect(screen.getByText("2 files")).toBeTruthy();
    // The row token family (ADR 0062): this row is one of the three
    // `TRANSCRIPT_ROW` consumers, so the glyph and the verb take the
    // row utilities. Everything else on the row keeps its own token — the count
    // below is de-emphasis TEXT, not decoration, and repainting it would make a
    // file count read as the verb.
    expect(screen.getByText("Edited").className).toContain("text-row-verb");
    expect(screen.getByText("2 files").className).toContain("text-foreground-subtlest");
    expect(container.querySelector(".text-row-icon")).not.toBeNull();
    // Both basenames are present in the DOM — in the header chip list AND
    // the (now auto-open) member cards — so `getAllByText`, never
    // `getByText`. (In jsdom all measurements are 0, so the header chips
    // carry the `invisible` class — do NOT assert visibility, assert
    // presence only; hidden chips stay MOUNTED.)
    expect(screen.getAllByText("c.ts").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("d.ts").length).toBeGreaterThanOrEqual(1);
  });

  it("counts every path in a multi-file edit toward the group summary", () => {
    render(
      <ChangesGroupCard
        messages={[
          tool("t1", "edit", 1, "completed", {
            path: "/repo/a.ts",
            paths: ["/repo/a.ts", "/repo/b.ts"],
            edits: [
              { path: "/repo/a.ts", oldText: "a", newText: "b" },
              { path: "/repo/b.ts", oldText: "b", newText: "c" },
            ],
          }),
          tool("t2", "edit", 2, "completed", {
            path: "/repo/c.ts",
            edits: [{ path: "/repo/c.ts", oldText: "c", newText: "d" }],
          }),
        ]}
      />,
    );
    expect(screen.getByText("3 files")).toBeTruthy();
    expect(screen.getAllByText("a.ts").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("b.ts").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("c.ts").length).toBeGreaterThanOrEqual(1);
  });

  it("renders total edit stats", () => {
    const { container } = render(
      <ChangesGroupCard
        messages={[
          tool("t1", "edit", 1, "completed", {
            path: "/a/b/c.ts",
            edits: [{ oldText: "a", newText: "x\ny\nz" }], // +3 -1
          }),
          tool("t2", "edit", 2, "completed", {
            path: "/a/b/d.ts",
            edits: [{ oldText: "b", newText: "p\nq" }], // +2 -1
          }),
        ]}
      />,
    );
    // `+5` / `-2` are split across nested elements (`DiffCount` renders `+`
    // and the number separately) — assert via `textContent`, NOT `getByText`.
    expect(container.textContent).toContain("+5");
    expect(container.textContent).toContain("-2");
  });

  it("collapses chips to +N when they do not fit", () => {
    render(
      <ChangesGroupCard
        messages={[
          tool("t1", "write", 1, "completed", { path: "/a/b/c.ts" }),
          tool("t2", "write", 2, "completed", { path: "/a/b/d.ts" }),
          tool("t3", "write", 3, "completed", { path: "/a/b/e.ts" }),
        ]}
      />,
    );
    // jsdom measures zero widths → `visibleCount` 0 → the overflow label is
    // present. The visible `+{hiddenCount}` span AND the invisible measuring
    // marker both read `+3` — hence `getAllByText`, never `getByText`.
    const matches = screen.getAllByText("+3");
    expect(matches.length).toBeGreaterThanOrEqual(1);
    // The chip basenames are present in the DOM but HIDDEN (the wrapper span
    // is `aria-hidden` + `invisible`) — assert the hidden state, never
    // absence. The FIRST match is the header chip list's entry (the member
    // cards' chips render later in the DOM).
    expect(
      screen.getAllByText("c.ts")[0].closest("[aria-hidden]")?.getAttribute("aria-hidden"),
    ).toBe("true");
  });

  it("collapses chips to +N when total stats are present", () => {
    render(
      <ChangesGroupCard
        messages={[
          tool("t1", "edit", 1, "completed", {
            path: "/a/b/c.ts",
            edits: [{ oldText: "a", newText: "x" }],
          }),
          tool("t2", "edit", 2, "completed", {
            path: "/a/b/d.ts",
            edits: [{ oldText: "b", newText: "y" }],
          }),
          tool("t3", "edit", 3, "completed", {
            path: "/a/b/e.ts",
            edits: [{ oldText: "c", newText: "z" }],
          }),
        ]}
      />,
    );
    // The trailing content (stats + chevron) is measured via `trailingRef`
    // — jsdom measures 0 for everything → `available` 0 → `visibleCount` 0
    // → the overflow label is present (same pattern as the chips-collapse
    // test above; assert via `getAllByText`).
    const matches = screen.getAllByText("+3");
    expect(matches.length).toBeGreaterThanOrEqual(1);
  });

  it("shows a failure cue in the header when a member failed", () => {
    render(
      <ChangesGroupCard
        messages={[
          tool("t1", "write", 1, "completed", { path: "/a/b/c.ts" }),
          tool("t2", "write", 2, "failed", { path: "/a/b/d.ts" }),
        ]}
      />,
    );
    expect(screen.getByLabelText("Some changes failed")).toBeTruthy();
  });

  it("does not show the failure cue when no member failed", () => {
    render(
      <ChangesGroupCard
        messages={[
          tool("t1", "write", 1, "completed", { path: "/a/b/c.ts" }),
          tool("t2", "write", 2, "completed", { path: "/a/b/d.ts" }),
        ]}
      />,
    );
    expect(screen.queryByLabelText("Some changes failed")).toBeNull();
  });

  it("shows the latest member's chip while any member is pending", () => {
    render(
      <ChangesGroupCard
        messages={[
          tool("t1", "write", 1, "pending", { path: "/a/b/c.ts" }),
          tool("t2", "write", 2, "pending", { path: "/a/b/d.ts" }),
        ]}
      />,
    );
    // While pending, the verb shimmers as `Editing` and the full chip list is
    // replaced by the latest member's chip (all members are pending, so the
    // group starts CLOSED and no member card double-renders the chip either).
    expect(screen.getByText("Editing").className).toContain("animated-gradient-text");
    expect(screen.getAllByText("d.ts").length).toBe(1);
    expect(screen.queryByText("c.ts")).toBeNull();
  });

  it("renders the member cards indented when expanded", () => {
    const { container } = render(
      <ChangesGroupCard
        messages={[
          tool("t1", "write", 1, "pending", { path: "/a/b/c.ts" }),
          tool("t2", "write", 2, "pending", { path: "/a/b/d.ts" }),
        ]}
      />,
    );
    // All pending → the group starts CLOSED — the member cards (the
    // indented container) are not rendered. (The header shows the latest
    // pending member's live chip — that is the header, not the member
    // cards.)
    expect(container.querySelector(".border-l")).toBeNull();
    // Unique before expansion — the member cards' buttons render only when
    // open.
    fireEvent.click(screen.getByRole("button"));
    // The member cards' verbs render.
    expect(screen.getAllByText("Writing").length).toBe(2);
    // The indented container exists.
    expect(container.querySelector(".border-l")).not.toBeNull();
  });

  it("starts COLLAPSED even when every member is already finished", () => {
    const { container } = render(
      <ChangesGroupCard
        messages={[
          tool("t1", "write", 1, "completed", { path: "/a/b/c.ts" }),
          tool("t2", "write", 2, "completed", { path: "/a/b/d.ts" }),
        ]}
      />,
    );
    // The group used to start OPEN here so a standalone card that had
    // auto-opened would not lose its visible state on being folded into a
    // group. With the auto-open gone the premise is gone too: a finished run
    // of edits is a `N files` row, and nothing else.
    expect(container.querySelector(".border-l")).toBeNull();
    expect(screen.queryByText("Wrote")).toBeNull();
    // One click reveals the member cards.
    fireEvent.click(screen.getByRole("button", { name: /Edited/ }));
    expect(container.querySelector(".border-l")).not.toBeNull();
    expect(screen.getAllByText("Wrote").length).toBe(2);
  });

  it("stays collapsed across the pending → finished edge", () => {
    const input = {
      t1: { path: "/a/b/c.ts" },
      t2: { path: "/a/b/d.ts" },
    };
    const { container, rerender } = render(
      <ChangesGroupCard
        messages={[
          tool("t1", "write", 1, "pending", input.t1),
          tool("t2", "write", 2, "pending", input.t2),
        ]}
      />,
    );
    expect(container.querySelector(".border-l")).toBeNull();
    // The LAST member finishes (`anyPending` true → false) — the edge that
    // used to auto-open the group once. Now nothing opens it at any point.
    rerender(
      <ChangesGroupCard
        messages={[
          tool("t1", "write", 1, "completed", input.t1),
          tool("t2", "write", 2, "completed", input.t2),
        ]}
      />,
    );
    expect(container.querySelector(".border-l")).toBeNull();
    // And a manual open works afterwards and STICKS across re-renders (what
    // the old `hasAutoOpenedRef` guard protected: the user's click, not the
    // status edge, owns the state).
    fireEvent.click(screen.getByRole("button", { name: /Edited/ }));
    expect(container.querySelector(".border-l")).not.toBeNull();
    rerender(
      <ChangesGroupCard
        messages={[
          tool("t1", "write", 1, "completed", input.t1),
          tool("t2", "write", 2, "completed", input.t2),
        ]}
      />,
    );
    expect(container.querySelector(".border-l")).not.toBeNull();
    // A manual close sticks too.
    fireEvent.click(screen.getByRole("button", { name: /Edited/ }));
    rerender(
      <ChangesGroupCard
        messages={[
          tool("t1", "write", 1, "completed", input.t1),
          tool("t2", "write", 2, "completed", input.t2),
        ]}
      />,
    );
    expect(container.querySelector(".border-l")).toBeNull();
  });
});
