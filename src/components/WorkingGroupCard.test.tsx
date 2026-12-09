import { act, fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { ToolCallMessage } from "../lib/toolGroups";
import WorkingGroupCard, { formatWorkDuration } from "./WorkingGroupCard";

const tool = (
  id: string,
  title: string,
  at: number,
  status: "pending" | "completed" | "failed" = "completed",
  rawInput?: unknown,
): ToolCallMessage => ({ kind: "tool-call", id, title, status, at, rawInput });

function stubMatchMedia() {
  vi.stubGlobal(
    "matchMedia",
    (q: string) => ({
      matches: false,
      media: q,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }),
  );
}

describe("WorkingGroupCard", () => {
  it("renders 'Working' with shimmer and the latest tool call inline while pending", () => {
    stubMatchMedia();
    const { container } = render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 1, "completed", { command: "git status" }),
          tool("t2", "bash", 2, "pending", { command: "pnpm test" }),
        ]}
      />,
    );

    const label = screen.getByText("Working");
    expect(label.className).toContain("animated-gradient-text");
    expect(container.querySelector(".text-row-icon")).not.toBeNull();
    // Shows the latest tool call inline, not the earlier one
    expect(screen.getByText("Running")).toBeTruthy();
    expect(screen.getByText("pnpm test")).toBeTruthy();
    expect(screen.queryByText("git status")).toBeNull();
    // Starts collapsed
    expect(container.querySelector(".border-l")).toBeNull();
  });

  it("renders 'Worked · N steps' with no inline tool call once settled", () => {
    stubMatchMedia();
    const { container } = render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 1, "completed", { command: "git status" }),
          tool("t2", "read", 2, "completed", { path: "/a/b/stages.rs" }),
          tool("t3", "bash", 3, "completed", { command: "pnpm test" }),
        ]}
      />,
    );

    const label = screen.getByText("Worked");
    expect(label.className).toContain("text-row-verb");
    expect(screen.getByText("3 steps").className).toContain("text-foreground-subtlest");
    expect(screen.queryByText("pnpm test")).toBeNull();
    expect(screen.queryByText("stages.rs")).toBeNull();
    expect(container.querySelector(".border-l")).toBeNull();
  });

  it("stays 'Working' when current tools have completed but isStreaming is true", () => {
    stubMatchMedia();
    const { rerender } = render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 1, "completed", { command: "git status" }),
          tool("t2", "read", 2, "completed", { path: "/a/b/stages.rs" }),
        ]}
        isStreaming={true}
      />,
    );

    const label = screen.getByText("Working");
    expect(label.className).toContain("animated-gradient-text");
    expect(screen.queryByText("Worked")).toBeNull();

    // Switches to 'Worked' once streaming stops (turn settled or next non-work message rendered)
    rerender(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 1, "completed", { command: "git status" }),
          tool("t2", "read", 2, "completed", { path: "/a/b/stages.rs" }),
        ]}
        isStreaming={false}
      />,
    );

    expect(screen.getByText("Worked")).toBeTruthy();
    expect(screen.queryByText("Working")).toBeNull();
  });

  it("does not show a failure cue in the header when only some members failed", () => {
    stubMatchMedia();
    render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 1, "completed", { command: "ls" }),
          tool("t2", "bash", 2, "failed", { command: "false" }),
        ]}
      />,
    );
    expect(screen.queryByLabelText("All steps failed")).toBeNull();
  });

  it("shows a failure cue in the header only when all members failed", () => {
    stubMatchMedia();
    render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 1, "failed", { command: "false" }),
          tool("t2", "bash", 2, "failed", { command: "exit 1" }),
        ]}
      />,
    );
    expect(screen.getByLabelText("All steps failed")).toBeTruthy();
  });

  it("does not show the failure cue when no member failed", () => {
    stubMatchMedia();
    render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 1, "completed", { command: "ls" }),
          tool("t2", "read", 2, "completed", { path: "/a/b.ts" }),
        ]}
      />,
    );
    expect(screen.queryByLabelText("All steps failed")).toBeNull();
  });

  it("expands to show all member ToolCallCards indented under a left border", () => {
    stubMatchMedia();
    const { container } = render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 1, "completed", { command: "git status" }),
          tool("t2", "read", 2, "completed", { path: "/a/b/stages.rs" }),
        ]}
      />,
    );

    expect(container.querySelector(".border-l")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Worked/ }));

    expect(container.querySelector(".border-l")).not.toBeNull();
    expect(screen.getByText("git status")).toBeTruthy();
    expect(screen.getByText("stages.rs")).toBeTruthy();
  });

  it("keeps 'N steps' ALONGSIDE the inline tool call while working", () => {
    // The header used to be EITHER the inline latest-step line OR the
    // `N steps · duration` pair, never both — so a running group showed
    // `Working · Ran pnpm test` with no count, and you could not tell how far
    // into a long run you were. The count and the elapsed time stay; the inline
    // line is appended after them.
    stubMatchMedia();
    render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 1, "completed", { command: "git status" }),
          tool("t2", "bash", 2, "completed", { command: "ls" }),
          tool("t3", "bash", 3, "pending", { command: "pnpm test" }),
        ]}
        isStreaming
      />,
    );

    expect(screen.getByText("Working")).toBeTruthy();
    // THE COUNT IS THERE while running…
    expect(screen.getByText("3 steps")).toBeTruthy();
    // …AND the inline latest step is still there.
    expect(screen.getByText("Running")).toBeTruthy();
    expect(screen.getByText("pnpm test")).toBeTruthy();
  });

  it("orders the running header as verb · steps · time · Ran: …", () => {
    stubMatchMedia();
    render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 1, "completed", { command: "git status" }),
          tool("t2", "bash", 2, "pending", { command: "pnpm test" }),
        ]}
        isStreaming
      />,
    );
    const header = screen.getByRole("button").textContent ?? "";
    // The three facts appear, in that order, with the prose LAST so a long
    // command is what truncates rather than the count.
    const iVerb = header.indexOf("Working");
    const iSteps = header.indexOf("2 steps");
    const iRan = header.indexOf("Running");
    expect(iVerb).toBeGreaterThanOrEqual(0);
    expect(iSteps).toBeGreaterThan(iVerb);
    expect(iRan).toBeGreaterThan(iSteps);
  });

  it("counts elapsed time UP while the group is still running", () => {
    // The live timer was seeded on the pending edge but only ever RENDERED once
    // the group settled, so a running row showed `Working · 3 steps` with no
    // clock — the one moment you would want it.
    stubMatchMedia();
    vi.useFakeTimers();
    try {
      const start = 1_700_000_000_000;
      vi.setSystemTime(start);
      render(
        <WorkingGroupCard
          messages={[
            tool("t1", "bash", 1, "completed", { command: "git status" }),
            tool("t2", "bash", 2, "pending", { command: "pnpm test" }),
          ]}
          isStreaming
        />,
      );
      // At t=0 nothing has elapsed, so the clock reads its floor.
      expect(screen.getByText("Working")).toBeTruthy();
      expect(screen.getByText("1 second")).toBeTruthy();

      // …and it ADVANCES while running. `act` wraps each advance because the
      // interval's `setState` must flush before the assertion reads the DOM.
      act(() => {
        vi.advanceTimersByTime(5_000);
      });
      expect(screen.getByText("5 seconds")).toBeTruthy();

      act(() => {
        vi.advanceTimersByTime(10_000);
      });
      expect(screen.getByText("15 seconds")).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it("formats durations cleanly in seconds and minutes", () => {
    expect(formatWorkDuration(1)).toBe("1 second");
    expect(formatWorkDuration(12)).toBe("12 seconds");
    expect(formatWorkDuration(60)).toBe("1 minute");
    expect(formatWorkDuration(120)).toBe("2 minutes");
    expect(formatWorkDuration(84)).toBe("1m 24s");
  });

  it("displays elapsed duration from timestamps on settled groups", () => {
    stubMatchMedia();
    render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 10_000, "completed", { command: "git status" }),
          tool("t2", "read", 24_000, "completed", { path: "/a/b.ts" }),
        ]}
      />,
    );
    expect(screen.getByText("Worked")).toBeTruthy();
    expect(screen.getByText("2 steps")).toBeTruthy();
    expect(screen.getByText("14 seconds")).toBeTruthy();
  });

  it("stays collapsed across the pending → completed edge and preserves manual open state", () => {
    stubMatchMedia();
    const { container, rerender } = render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 1, "completed", { command: "git status" }),
          tool("t2", "bash", 2, "pending", { command: "pnpm test" }),
        ]}
      />,
    );
    expect(container.querySelector(".border-l")).toBeNull();

    rerender(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 1, "completed", { command: "git status" }),
          tool("t2", "bash", 2, "completed", { command: "pnpm test" }),
        ]}
      />,
    );
    expect(container.querySelector(".border-l")).toBeNull();
    expect(screen.getByText("Worked")).toBeTruthy();
    expect(screen.queryByText("pnpm test")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /Worked/ }));
    expect(container.querySelector(".border-l")).not.toBeNull();
    expect(screen.getByText("pnpm test")).toBeTruthy();
  });

  it("preserves original start time across sequential pending -> settled -> pending -> settled transitions", () => {
    stubMatchMedia();
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-01-01T00:00:00Z"));
    try {
      const { rerender } = render(
        <WorkingGroupCard
          messages={[
            tool("t1", "bash", 1, "completed", { command: "git status" }),
            tool("t2", "bash", 2, "pending", { command: "pnpm test" }),
          ]}
        />,
      );

      vi.advanceTimersByTime(3000);
      rerender(
        <WorkingGroupCard
          messages={[
            tool("t1", "bash", 1, "completed", { command: "git status" }),
            tool("t2", "bash", 2, "completed", { command: "pnpm test" }),
          ]}
        />,
      );
      expect(screen.getByText("3 seconds")).toBeTruthy();

      rerender(
        <WorkingGroupCard
          messages={[
            tool("t1", "bash", 1, "completed", { command: "git status" }),
            tool("t2", "bash", 2, "completed", { command: "pnpm test" }),
            tool("t3", "read", 3, "pending", { path: "/a/b.ts" }),
          ]}
        />,
      );

      vi.advanceTimersByTime(2000);
      rerender(
        <WorkingGroupCard
          messages={[
            tool("t1", "bash", 1, "completed", { command: "git status" }),
            tool("t2", "bash", 2, "completed", { command: "pnpm test" }),
            tool("t3", "read", 3, "completed", { path: "/a/b.ts" }),
          ]}
        />,
      );
      expect(screen.getByText("5 seconds")).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });
});
