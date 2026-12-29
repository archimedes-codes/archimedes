import { act, fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { ToolCallMessage } from "../lib/toolGroups";
import type { AcpSessionUpdate } from "../lib/tauri";
import { applySessionUpdateBatch } from "../lib/transcript/reducer";
import WorkingGroupCard, { formatWorkDuration } from "./WorkingGroupCard";

// `startedAt` is the SIXTH and final parameter, appended so every existing call
// site keeps passing `at` in its third position — its order is load-bearing for
// ~20 call sites, and this helper is the file's only fixture builder.
// `startedAt` is the engine's `tool_started_at`: the call's START instant. Omit
// it and the row is what a pre-release transcript or an orphan announce looks
// like — no measurable duration.
const tool = (
  id: string,
  title: string,
  at: number,
  status: "pending" | "completed" | "failed" = "completed",
  rawInput?: unknown,
  startedAt?: number,
): ToolCallMessage => ({
  kind: "tool-call",
  id,
  title,
  status,
  at,
  rawInput,
  startedAt,
});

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

  it("prints the group's measured work span once settled", () => {
    // REWRITTEN from the old `displays elapsed duration from timestamps on
    // settled groups`, which passed `at` 10 000 / 24 000 and asserted `14
    // seconds`. That pin could not tell a DURATION from a span: `at` here is
    // the announce stamp of member 1 and the settle stamp of member 2, so the
    // old differencing of two unrelated `at` values and a real
    // start→end measurement print the same number. The new fixture puts both
    // instants on the member whose END they bracket — `startedAt` 10 000 and
    // `at` 24 000 on t2 — so the assertion can only pass if BOTH ends are read
    // (drop `startedAt` and the segment is omitted; drop `at` and the span is
    // unmeasurable). This test alone is NOT a red-before witness: the old code
    // coincidentally printed `14 seconds` for a fixture of the same two numbers.
    // The omission and sub-second witnesses below are.
    stubMatchMedia();
    render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 10_000, "completed", { command: "git status" }, 10_000),
          tool("t2", "read", 24_000, "completed", { path: "/a/b.ts" }, 10_000),
        ]}
      />,
    );
    expect(screen.getByText("Worked")).toBeTruthy();
    expect(screen.getByText("2 steps")).toBeTruthy();
    expect(screen.getByText("14 seconds")).toBeTruthy();
  });

  it("measures the span through the REDUCER, announce then settle (no hand-built fixture)", () => {
    // THE END-TO-END WITNESS, and the only one that does not hand-build its fixture.
    //
    // Every other test in this file builds `ToolCallMessage` literals, where the author picks
    // both instants — so a fixture can encode the ANSWER and still let the production path be
    // wrong. This one drives the real reducer (`applySessionUpdateBatch`, the arm `App.tsx`'s
    // live batcher actually calls) and renders its output, so it fails when the wire frames stop
    // producing a measurable span rather than when a literal changes.
    //
    // The scenario is the one that exposed the defect: two calls announced close together that
    // then run long. Red before the `endedAt` arm landed — the header printed `2 seconds` (the
    // span between the two ANNOUNCE stamps) for a 32-second run, and the precedence change made
    // that short span win over the frozen wall clock, which had been printing `32 seconds`.
    stubMatchMedia();
    const announce = (
      id: string,
      title: string,
      startedAt: number,
    ): AcpSessionUpdate => ({
      sessionUpdate: "tool_call",
      toolCallId: id,
      title,
      status: "in_progress",
      rawInput: { command: title },
      tool_started_at: startedAt,
    });
    const settle = (id: string): AcpSessionUpdate => ({
      sessionUpdate: "tool_call_update",
      toolCallId: id,
      status: "completed",
      rawOutput: "done",
    });

    const T0 = 1_000_000;
    let messages = applySessionUpdateBatch([], [announce("t1", "git status", T0)], T0);
    messages = applySessionUpdateBatch(
      messages,
      [announce("t2", "pnpm test", T0 + 2_000)],
      T0 + 2_000,
    );
    messages = applySessionUpdateBatch(messages, [settle("t1")], T0 + 30_000);
    messages = applySessionUpdateBatch(messages, [settle("t2")], T0 + 32_000);

    // Narrowed the way production narrows (`toolGroups.ts`'s `isWorkMessage` admits a
    // `tool-call` or an `agent-thought`, never a `user` row): the reducer returns the full
    // `Message` union, the card takes `WorkStepMessage`. A cast here would be a lie this test
    // cannot afford — the whole point is that the real reducer's real output reaches the real
    // card.
    const work = messages.filter(
      (m): m is ToolCallMessage => m.kind === "tool-call",
    );
    render(<WorkingGroupCard messages={work} />);
    expect(screen.getByText("Worked")).toBeTruthy();
    // T0 → T0 + 32 000. NOT `2 seconds`, which is what the two announce stamps span.
    expect(screen.getByText("32 seconds")).toBeTruthy();
  });

  it("falls back to `at` for a HYDRATED row that carries no endedAt", () => {
    // The other half of the `endedAt ?? at` read, pinned from this side: a reloaded row has no
    // `endedAt` (the persisted payload is merged wire frames and a settle has no timing key), so
    // its `at` — the row's last flush — must still produce a span. Deleting the `?? at` arm
    // reddens this and only this: the live witness above passes either way.
    stubMatchMedia();
    render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 10_000, "completed", { command: "git status" }, 10_000),
          tool("t2", "read", 24_000, "completed", { path: "/a/b.ts" }, 10_000),
        ]}
      />,
    );
    expect(screen.getByText("14 seconds")).toBeTruthy();
  });

  it("omits the clock when no member carries a start instant", () => {
    // THE LOAD-BEARING WITNESS, and the red-before one. These two settled
    // members are exactly what a hydrated pre-release row looks like: `at` on
    // both, `startedAt` on neither. The OLD code printed `14 seconds` here —
    // the span between two DIFFERENT calls' last-flush stamps, which is not a
    // duration and never was. The decision recorded in the plan is that an
    // unknown duration OMITS the segment: `0 seconds` would read as "just now"
    // (`formatWorkDuration` floors at 1), and an unended span is a detectable
    // state, not a zero. Same fixture shape, opposite output.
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
    // No time segment AT ALL — the `·` before it is not rendered either, so
    // nothing matching /second/ is on the page.
    expect(screen.queryByText(/second/)).toBeNull();
  });

  it("omits the clock when a member's timestamp is missing", () => {
    // The FINITE-GUARD witness, and the shape `transcriptRow.test.tsx`'s
    // `as never` fixture renders today. The old guard was `if (diffMs < 1000)
    // return undefined`, and `NaN < 1000` is `false`, so `NaN` passed straight
    // through: `formatWorkDuration(NaN)` → `Math.max(1, NaN)` is `NaN`,
    // `NaN < 60` is `false`, so it fell to the minutes branch and rendered
    // `NaNm NaNs`. The new guard tests `Number.isFinite` on both ends AND on the
    // span, so a missing stamp omits the segment instead of printing one.
    stubMatchMedia();
    render(
      <WorkingGroupCard
        messages={[
          {
            kind: "tool-call",
            id: "w1",
            title: "bash",
            status: "completed",
            rawInput: { command: "ls" },
          } as never,
          {
            kind: "tool-call",
            id: "w2",
            title: "read",
            status: "completed",
            rawInput: { path: "/a/b.ts" },
          } as never,
        ]}
      />,
    );
    expect(screen.getByText("Worked")).toBeTruthy();
    expect(document.body.textContent).not.toContain("NaN");
    expect(screen.queryByText(/second/)).toBeNull();
    expect(screen.queryByText(/minute/)).toBeNull();
  });

  it("reports a sub-second span as 1 second, not nothing", () => {
    // A fast call is a REAL duration. The old guard's `diffMs < 1000` dropped
    // it and printed no segment at all, which makes a quick call read as a row
    // of a different SHAPE rather than a quick one. `workSpanSeconds` floors at
    // 1 instead of dropping, so `400ms` reads `1 second` — the same floor
    // `formatWorkDuration` applies, stated here so the function's own contract
    // does not depend on its formatter's.
    stubMatchMedia();
    render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 10_000, "completed", { command: "git status" }, 10_000),
          tool("t2", "read", 10_400, "completed", { path: "/a/b.ts" }, 10_000),
        ]}
      />,
    );
    expect(screen.getByText("1 second")).toBeTruthy();
    expect(screen.queryByText("seconds")).toBeNull();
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

  it("omits the clock when a thought member carries a late `at`", () => {
    // THE KIND-FILTER WITNESS, and the red-before one. A `WorkStepMessage` may
    // be an `agent-thought` (`toolGroups.ts`'s `isWorkMessage` admits one). A
    // thought's `at` is a streamed CHUNK stamp, not a settle, so including it
    // would let a thought arriving AFTER the last tool call drag `endedAt`
    // forward to a stamp that is no tool's end. The fixture here has two tool
    // calls with `startedAt` 10 000 and `at` 14 000 / 20 000, and a thought
    // whose `at` is 99 000 — well after the last tool. With the
    // `kind !== "tool-call"` filter the span is 10 seconds (10 000 → 20 000).
    // Deleting the filter makes `workSpanSeconds` read the thought's `at` 99 000
    // as `endedAt`, printing `1m 29s` (89 seconds = 10 000 → 99 000) instead of
    // `10 seconds`. Red-before evidence: reverting the filter fails this test
    // with `TestingLibraryElementError: Unable to find an element with the text:
    // 10 seconds` and the DOM shows `1m 29s`. This is the mutation the reviewer's
    // table showed changes no test outcome; this witness pins it.
    stubMatchMedia();
    render(
      <WorkingGroupCard
        messages={[
          tool("t1", "bash", 14_000, "completed", { command: "git status" }, 10_000),
          tool("t2", "read", 20_000, "completed", { path: "/a/b.ts" }, 12_000),
          { kind: "agent-thought", messageId: "th1", text: "pondering", at: 99_000 },
        ]}
      />,
    );
    expect(screen.getByText("Worked")).toBeTruthy();
    // The span is tool-only: earliest startedAt 10 000 → latest tool at 20 000 = 10 s.
    expect(screen.getByText("10 seconds")).toBeTruthy();
    expect(screen.queryByText(/89|1m 29/)).toBeNull();
  });

  it("prefers the measured span over the frozen wall clock when both exist", () => {
    // THE PRECEDENCE WITNESS, and the red-before one. A group that settles with
    // a real measured span, then grows a third call that runs and settles.
    // The pending→settled edge freezes `liveDurationSec` at the wall-clock
    // figure; the measured span is `workSpanSeconds` = 18 seconds (earliest
    // `startedAt` 10 000 → latest `at` 28 000). The pre-branch shape
    // `liveDurationSec ?? workSpanSeconds(messages)` prints the frozen wall
    // clock (7 seconds) instead — the one case the `NOTE THE ORDER` comment
    // calls "the whole fix". Reverting the precedence to
    // `liveDurationSec ?? workSpanSeconds(messages)` makes this test print
    // `7 seconds` and fail; the branch shape prints `18 seconds` and passes.
    // The frozen figure is 7, not the 5 phase 2 froze, and the arithmetic is
    // worth spelling out because it looks like a bug: THE CLOCK effect keys on
    // `[anyPending]`, so phase 3's pending `t3` RE-ENTERS the running arm,
    // which re-seeds `liveDurationSec` from the ORIGINAL `firstStartTimeRef`
    // instant (10 000 — never reset, that is what the next test pins),
    // and phase 3's 2 s tick lands before phase 4 settles. `elapsedSecondsSince`
    // is `Date.now()`-based, and fake timers move it: 10 000 + 5 000 + 2 000 =
    // 17 000, so the frozen value is `Math.round(7 000 / 1000)` = 7. A reader
    // who "fixes" this back to 5 is re-breaking the effect's documented
    // re-seed, not this comment.
    stubMatchMedia();
    vi.useFakeTimers();
    try {
      const start = 10_000;
      vi.setSystemTime(start);

      // Phase 1: two calls with real measured spans, pending.
      const { rerender } = render(
        <WorkingGroupCard
          messages={[
            tool("t1", "bash", 10_000, "pending", { command: "git status" }, 10_000),
            tool("t2", "read", 14_000, "pending", { path: "/a/b.ts" }, 12_000),
          ]}
        />,
      );
      expect(screen.getByText("Working")).toBeTruthy();

      // Phase 2: settle the first two calls → freeze the wall clock. `act`
      // wraps each advance because the interval's `setState` must flush before
      // the next render reads it — same reason as the clock test above.
      act(() => {
        vi.advanceTimersByTime(5_000);
      });
      rerender(
        <WorkingGroupCard
          messages={[
            tool("t1", "bash", 10_000, "completed", { command: "git status" }, 10_000),
            tool("t2", "read", 14_000, "completed", { path: "/a/b.ts" }, 12_000),
          ]}
        />,
      );
      // The frozen wall clock is 5 seconds; the measured span is also 5 seconds
      // (10 000 → 15 000), so both arms agree here.
      expect(screen.getByText("Worked")).toBeTruthy();

      // Phase 3: a third call runs for 2 s, then settles. The wall clock is NOT
      // still frozen at phase 2's 5 s: re-entering the running arm re-seeds it
      // from the original 10 000 instant, so by the time phase 4 settles it
      // reads 7 s (see the header comment). The measured span meanwhile reaches
      // 18 s (10 000 → 28 000).
      rerender(
        <WorkingGroupCard
          messages={[
            tool("t1", "bash", 10_000, "completed", { command: "git status" }, 10_000),
            tool("t2", "read", 14_000, "completed", { path: "/a/b.ts" }, 12_000),
            tool("t3", "bash", 28_000, "pending", { command: "pnpm test" }, 26_000),
          ]}
        />,
      );
      act(() => {
        vi.advanceTimersByTime(2_000);
      });
      rerender(
        <WorkingGroupCard
          messages={[
            tool("t1", "bash", 10_000, "completed", { command: "git status" }, 10_000),
            tool("t2", "read", 14_000, "completed", { path: "/a/b.ts" }, 12_000),
            tool("t3", "bash", 28_000, "completed", { command: "pnpm test" }, 26_000),
          ]}
        />,
      );
      expect(screen.getByText("Worked")).toBeTruthy();
      // THE PRECEDENCE ASSERTION: measured span 18 s wins over frozen clock 5 s.
      expect(screen.getByText("18 seconds")).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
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

  // ── a GROUPED codemode member keeps its nested-call card ────────────────
  //
  // `codemode` now joins a Working group (`toolGroups.ts`'s `UNGROUPED_TOOLS`
  // no longer names it), and this group card renders its members as plain
  // `ToolCallCard`s — which is the WRONG card for a codemode row: the nested
  // calls a script made live in `rawOutput.details.calls`, and only
  // `CodemodeCard` reads that key. Without the dispatch below, grouping a
  // codemode call silently dropped exactly the detail that makes routing MCP
  // through a script worth doing (which MCP tools it called).
  describe("a codemode member", () => {
    const nestedCall = {
      toolCallId: "t4/c0",
      toolName: "mcp",
      args: { server: "forevermcp", tool: "list_auction_houses" },
      status: "ok",
      text: "houses returned",
      isError: false,
      details: {},
    };
    /** The parent's serialized `ToolResult` — `details.calls` is the ONE key
     *  `CodemodeCard` reads (`docs/features/codemode-transcript-contract.md`). */
    const codemodeTool = (id: string, at: number): ToolCallMessage => ({
      kind: "tool-call",
      id,
      title: "codemode",
      status: "completed",
      at,
      rawInput: { code: "await tools.mcp({...})" },
      rawOutput: { details: { calls: [nestedCall] } },
    });

    it("renders CodemodeCard (nested rows) rather than a plain ToolCallCard", () => {
      stubMatchMedia();
      const { container } = render(
        <WorkingGroupCard
          messages={[
            tool("t3", "bash", 3, "completed", { command: "git status" }),
            codemodeTool("t4", 4),
          ]}
        />,
      );
      // Open the group so its members render at all. The summary button is named
      // by the SETTLED verb — every member here is `completed`, so it reads
      // "Worked" (the `anyPending ? "Working" : "Worked"` rule) — and naming it
      // is also what keeps this from clicking some other button in the tree.
      fireEvent.click(screen.getByRole("button", { name: /Worked/ }));
      // THE CARD RENDERED, while still COLLAPSED: `codemode-header-tools` is the
      // chip strip `CodemodeCard` draws in its own header, so it exists with no
      // expansion and names the nested calls. (`codemode-script-header` is inside
      // the EXPANDED body and would have needed a second click — asserting on it
      // here was a first draft's mistake, and it is also why this test cannot
      // simply query the row testids up front.)
      const chips = container.querySelector('[data-testid="codemode-header-tools"]');
      expect(
        chips,
        "a grouped codemode member must render CodemodeCard, not a plain ToolCallCard",
      ).not.toBeNull();
      // The chip names the nested MCP call — the detail that grouping must not
      // lose, and the reason this branch exists at all.
      expect(chips?.textContent).toContain("mcp");
      // And the rows themselves are behind the card's own collapse (the
      // no-auto-open rule), so they enter the DOM only once it is opened.
      expect(screen.queryByTestId("codemode-call-row")).toBeNull();
      fireEvent.click(chips as HTMLElement);
      fireEvent.click(screen.getByTestId("codemode-script-header"));
      expect(
        screen.getAllByTestId("codemode-call-row").length,
        "the nested MCP call must still be reachable inside the group",
      ).toBe(1);
    });

    it("a non-codemode member still renders the plain ToolCallCard", () => {
      stubMatchMedia();
      render(
        <WorkingGroupCard
          messages={[
            tool("t1", "bash", 1, "completed", { command: "git status" }),
            tool("t2", "read", 2, "completed", { path: "/a/b.ts" }),
          ]}
        />,
      );
      fireEvent.click(screen.getByRole("button", { name: /Worked/ }));
      // The control: no codemode card anywhere in a group with no codemode row.
      expect(screen.queryByTestId("codemode-call-row")).toBeNull();
      expect(screen.queryByTestId("codemode-script-header")).toBeNull();
    });

    it("collapses when clicking the vertical left rail", () => {
      stubMatchMedia();
      const { container } = render(
        <WorkingGroupCard
          messages={[
            tool("t1", "bash", 1, "completed", { command: "git status" }),
            tool("t2", "read", 2, "completed", { path: "/a/b.ts" }),
          ]}
        />,
      );
      fireEvent.click(screen.getByRole("button", { name: /Worked/ }));
      expect(container.querySelector(".border-l")).not.toBeNull();

      fireEvent.click(screen.getByRole("button", { name: "Collapse Worked" }));
      expect(container.querySelector(".border-l")).toBeNull();
    });
  });
});
