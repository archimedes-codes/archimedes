import { fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import SubagentDelegatingCard from "./SubagentDelegatingCard";
import { useSubagents, type SubagentEntry } from "../store/subagents";
import { useSubagentSelection } from "../store/subagentSelection";
import { useSessions } from "../store/sessions";
import { useInteractive } from "../store/interactive";
import { useModelCatalog } from "../store/modelCatalog";
import type { ChecklistItem } from "../store/interactive";
import type { Message } from "../lib/sessionTypes";

/**
 * THE COLLAPSED HEADER'S AGGREGATE — `agentName · elapsed · Todo: n/m · tool`.
 *
 * A NEW FILE on purpose, and the reason is SIZE, not ADR 0113 (0113 binds an
 * extracted `tests/` directory and is silent on a dotted sibling).
 * `SubagentDelegatingCard.test.tsx` measures 961 CODE LINES after this change's
 * own edit — 950 before it — against the 1,000-line TEST gate
 * (`scripts/check-file-size.sh`, ADR 0112). This file adds 287, so folding it in
 * would put the pair at 1,248 and TRIP the gate; that sum is why these tests live
 * here, with the fixture helper copied from that file rather than imported (a
 * test file is not a module anything else may import from). The dotted name is
 * the house style: `MessageList.emptyFilm.test.tsx`,
 * `SpacesList.stageDividers.test.tsx`, `TaskDetailDialog.edit.test.tsx`, and
 * `*.test.tsx` is the TEST class to the size script, so this file is gated on its
 * own 1,000 rather than being ledgered below it.
 *
 * WHAT IS PINNED HERE, and why it is the header rather than the body: the card
 * ships COLLAPSED, so EVERY test in this file except the one that pins the two
 * clocks agreeing renders WITHOUT clicking `tool-call-toggle`. That absence IS
 * an assertion — the whole point of the aggregate is that a settled
 * `Delegating researcher · 5m34s · Todo: 3/5 · bash` row answers "what is the
 * child doing" WITHOUT expanding, and a future refactor that moved the string
 * into the expanded body would leave every test in
 * `SubagentDelegatingCard.test.tsx` green while the header went back to the task
 * prompt. The one test that DOES expand does so to read the EXPANDED clock and
 * compare it against the collapsed one (the drift pin on `childDurationMs`); it
 * reads the header first, while still collapsed.
 *
 * THE CLOCK IS EXACT BECAUSE THE FIXTURE MAKES IT SO. `now` starts at
 * `Date.now()` and the 1 s interval never fires inside a synchronous test, so a
 * `startedAt` a known number of ms in the past yields exactly one
 * `formatDuration` reading. That is why these pins spell out `5m34s` rather than
 * matching a shape.
 */

const TASK =
  "You are implementing Task 1 of 6 of an approved plan for the subagent header";

/** The card's fixture (copied from `SubagentDelegatingCard.test.tsx`). */
const entry = (over: Partial<SubagentEntry>): SubagentEntry => ({
  sessionId: "sub1",
  parentSessionId: "main1",
  agentName: "researcher",
  task: TASK,
  status: "running",
  // Ignored: `addSession` takes `Omit<SubagentEntry, "startedAt" | "endedAt">`
  // and stamps `startedAt: Date.now()` itself (keeping the ORIGINAL on a
  // re-delivered frame). Age a child with `runningSince()` below, not here.
  startedAt: Date.now(),
  ...over,
});

/**
 * Seed a child AND age it, so the header's clock segment is exact.
 *
 * `addSession` stamps `startedAt: Date.now()` (`src/store/subagents.ts`), so the
 * only way to make `now - startedAt` a known span is to rewrite the entry after
 * the store call — which is what a real frame does over time anyway.
 */
function runningSince(ageMs: number, over: Partial<SubagentEntry> = {}): void {
  useSubagents.getState().addSession(entry({ status: "running", ...over }));
  useSubagents.setState((state) => ({
    entries: {
      ...state.entries,
      sub1: {
        ...state.entries.sub1,
        startedAt: Date.now() - ageMs,
      },
    },
  }));
}

const todo = (
  status: ChecklistItem["status"],
  content = "step",
): ChecklistItem => ({ content, status });

/** A 3-of-5 board: the shape the aggregate reports as `Todo: 3/5`. */
const board3of5 = (): ChecklistItem[] => [
  todo("completed", "read the plan"),
  todo("completed", "write the selector"),
  todo("completed", "pin the header"),
  todo("in_progress", "run the suite"),
  todo("pending", "write the doc"),
];

/**
 * The child's transcript, ending in an OPEN tool-call row — the only shape
 * `currentToolTitle` (`src/lib/subagentActivity.ts`) answers a name for. It
 * returns the name and nothing else: the per-tool CLOCK beside it is not
 * safe in a collapsed header, because an orphaned tool row strands it and the
 * transcript alone cannot tell an orphan from a genuine mid-batch wait.
 */
const toolMessages = (title: string): Message[] => [
  { kind: "agent-text", messageId: "m1", text: "Starting on the board.", at: 1 },
  {
    kind: "tool-call",
    id: "tc1",
    title,
    status: "pending",
    rawInput: { command: "pnpm test" },
    at: 2,
  },
];

/**
 * The header row: the first `<button>` in the card. `ToolCallCardHeader` renders
 * it with `data-testid="tool-call-toggle"`, but `getByRole` is what the row's
 * consumers read, and the first-button assertion below is the same claim from
 * the other side.
 */
function headerButton(): HTMLButtonElement {
  return screen.getAllByRole("button")[0] as HTMLButtonElement;
}

/**
 * THE AGGREGATE ITSELF, as one string: `ToolCallCardHeader`'s summary span
 * (`min-w-0 truncate text-ui-sm text-foreground-subtlest`).
 *
 * Pinned by CLASS, not by the whole row's text, for a measured reason: the
 * button's `textContent` is `Delegatingresearcher · 5m34s` with NO space between
 * the verb span and the summary span, so a pin written as
 * `getByText("Delegating researcher · 5m34s")` can never match — RTL compares a
 * node's OWN normalised text and the verb and the aggregate are two nodes. The
 * summary span is the one node that holds exactly the aggregate, which is also
 * what the plan's acceptance criterion asks for (verb from the row, then the
 * aggregate), so asserting on it is the narrower and truer claim.
 */
function summarySlot(): string | null {
  return headerButton().querySelector(".text-foreground-subtlest")?.textContent ?? null;
}

beforeEach(() => {
  for (const id of Object.keys(useSubagents.getState().entries)) {
    useSubagents.getState().dismiss(id);
  }
  useSubagentSelection.getState().select(null);
  useSessions.setState({ messages: {} });
  useInteractive.setState({ cost: {}, todos: {} });
  useModelCatalog.setState({ models: [], loadStarted: false, loadedOk: false });
});

describe("SubagentDelegatingCard (the collapsed header's aggregate)", () => {
  it("reads agent · elapsed · Todo · current tool on a running child with a board and a transcript", () => {
    runningSince(334_000);
    useInteractive
      .getState()
      .applyTodoUpdate("sub1", { source: "native", todos: board3of5() });
    useSessions.setState({ messages: { sub1: toolMessages("bash") } });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: TASK }}
        sessionId="main1"
      />,
    );

    // NO `expandCard()` — the collapsed row is the whole feature.
    expect(screen.getByText("Delegating")).toBeTruthy();
    // The four segments are ONE ` · `-joined string in the header's summary
    // slot, so they are adjacent and in order — not four separate elements that
    // could reorder or drop out independently. The verb is the row's own span and
    // is never IN the string.
    expect(summarySlot()).toBe("researcher · 5m34s · Todo: 3/5 · bash");
  });

  it("drops the Todo and tool segments when the running child has NO board (the gate)", () => {
    runningSince(334_000);
    // A transcript AND no board: the gate is "running AND has a board", so the
    // tool name is not read at all — a child with no board is not worth a scan
    // over a transcript averaging 179 frames.
    useSessions.setState({ messages: { sub1: toolMessages("bash") } });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: TASK }}
        sessionId="main1"
      />,
    );

    expect(summarySlot()).toBe("researcher · 5m34s");
    expect(screen.queryByText(/Todo:/)).toBeNull();
    expect(screen.queryByText("bash")).toBeNull();
  });

  it("omits the clock when the child's elapsed span is not positive", () => {
    // `startedAt` is REQUIRED on `SubagentEntry` and `addSession` stamps it, so
    // the "no clock" arm is reached through a NON-POSITIVE span — a `startedAt`
    // in the future, which a re-delivered frame or a skewed clock can produce:
    // `durationMs` is <= 0, so the segment is omitted rather than printing a
    // negative duration. The genuinely `undefined` arm (`storeEntry` absent, so
    // no `startedAt` at all) is the no-child case pinned further down.
    runningSince(-60_000);

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: TASK }}
        sessionId="main1"
      />,
    );

    expect(summarySlot()).toBe("researcher");
    expect(summarySlot()).not.toMatch(/\d+m\d*s/);
  });

  it("omits the tool segment for a COMPLETED child even when a transcript exists", () => {
    // A completed child's tool row that never settled is an ORPHAN, not the thing
    // the child is doing now — naming it would report a tool no longer running.
    //
    // The clock here is the SETTLED duration, and reaching it needs the close
    // frame: the card's duration chain for a NON-running child is
    // `result.progressSummary.durationMs ?? storeEntry.metrics.durationMs ??
    // (endedAt - startedAt)`, and a completed entry with no close frame and no
    // result carries NONE of the three — it would fall back to nothing, not to
    // `now - startedAt` (that live read is the running arm only). So `markClosed`
    // supplies the metrics a real `subagent-closed` frame carries.
    useSubagents.getState().addSession(entry({ status: "completed" }));
    useSubagents.getState().markClosed("sub1", "completed", undefined, {
      inputTokens: 0,
      outputTokens: 0,
      cost: null,
      durationMs: 334_000,
    });
    useInteractive
      .getState()
      .applyTodoUpdate("sub1", { source: "native", todos: board3of5() });
    useSessions.setState({ messages: { sub1: toolMessages("bash") } });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: TASK }}
        sessionId="main1"
      />,
    );

    expect(summarySlot()).toBe("researcher · 5m34s · Todo: 3/5");
    expect(screen.queryByText("bash")).toBeNull();
  });

  it("reports `Todo: 3/5` for a board of five with three completed", () => {
    runningSince(334_000);
    useInteractive
      .getState()
      .applyTodoUpdate("sub1", { source: "native", todos: board3of5() });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: TASK }}
        sessionId="main1"
      />,
    );

    // No transcript seeded and no board age pinned, so this test's SUBJECT is the
    // board segment and the other two are substring claims: the aggregate always
    // carries `agentName`, and the clock only when the child's span is positive.
    expect(summarySlot()).toContain("Todo: 3/5");
    expect(summarySlot()?.startsWith("researcher ·")).toBe(true);
  });

  it("reports `Todo: 0/5` for a board of five with NONE completed — information, not noise", () => {
    runningSince(334_000);
    // The tempting "fix" is to hide a zero-progress board. It is the OPPOSITE
    // end of the run: `Todo: 0/5` says the child has a plan and has started
    // nothing, which is exactly what a stalled delegate looks like from the
    // outside.
    useInteractive.getState().applyTodoUpdate("sub1", {
      source: "native",
      todos: [
        todo("pending", "read the plan"),
        todo("pending", "write the selector"),
        todo("pending", "pin the header"),
        todo("in_progress", "run the suite"),
        todo("pending", "write the doc"),
      ],
    });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: TASK }}
        sessionId="main1"
      />,
    );

    expect(summarySlot()).toContain("Todo: 0/5");
  });

  it("renders the BARE verb when no child resolved — the slot is empty, not the word 'undefined'", () => {
    // No child AND no `rawInput` at all. The `rawInput` half matters: with a
    // `task` in the input and no store entry to resolve, `rows` is EMPTY but
    // `summarizeToolCall("subagent", rawInput)` still answers the task prompt —
    // which is the pre-change behaviour this card is replacing, and a fixture
    // that carried a task would be pinning that instead of the bare verb.
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        sessionId="main1"
      />,
    );

    // `rows` is empty (`matchingStoreEntries` names nothing), so the card has no
    // aggregate and the header falls back to today's text. The summary span is
    // NOT rendered, so the row's only text is the verb — the two
    // `textContent` pins above are the whole claim.
    //
    // A document-wide assertion about `subagent` is worthless here: it is BOTH the
    // tool's title (`title="subagent"`) and this fixture's `agentName` default, so
    // `getByText("subagent")` matches the header's own button through the title.
    // The row is the pin.
    expect(headerButton().textContent).toBe("Delegating");
    expect(headerButton().textContent).not.toContain("undefined");
  });

  it("caps a 40-char agent name so `Todo:` survives in the slot", () => {
    // The slot is `min-w-0 truncate`, which cuts the TAIL, so an unbounded segment
    // 1 would eat the informative segments behind it, tool name FIRST, then
    // `Todo:` — the very boilerplate-occupies-the-slot defect this aggregate
    // exists to fix. Measured, this is DEFENSIVE, not a live bug: 2,069
    // `agentName` values across 5 distinct names, longest 10 chars
    // (`docs/research/subagent-delegating-header-summary-text.md`). A 40-char
    // name is a fixture, and the pin it buys is that segment 1 has a budget at
    // all.
    const longName = "a-really-quite-long-subagent-agent-names";
    runningSince(334_000, { agentName: longName });
    useInteractive
      .getState()
      .applyTodoUpdate("sub1", { source: "native", todos: board3of5() });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: TASK }}
        sessionId="main1"
      />,
    );

    expect(longName.length).toBe(40);
    // Segment 1 is capped at 24 (23 chars + the ellipsis), so the informative
    // segments are still in the string rather than cut off by the tail.
    expect(summarySlot()).toContain("…");
    expect(summarySlot()).toContain("Todo: 3/5");
    expect(summarySlot()).toContain("5m34s");
    expect(summarySlot()).not.toContain(longName);
  });

  it("falls back to the literal `subagent` for an unresolved agent name, never a blank segment", () => {
    // `agent` is `""`, so every one of the card's five name sources is empty and
    // `agentName` defaults to `"subagent"`. Segment 1 is never omitted — an
    // aggregate that began with a separator would read ` · 5m34s · …`.
    runningSince(334_000, { agentName: "" });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: TASK, agent: "" }}
        sessionId="main1"
      />,
    );

    expect(summarySlot()).toBe("subagent · 5m34s");
    expect(summarySlot()).not.toMatch(/^\s*·/);
  });

  it("contains NO task prose at any length", () => {
    runningSince(334_000);
    useInteractive
      .getState()
      .applyTodoUpdate("sub1", { source: "native", todos: board3of5() });
    useSessions.setState({ messages: { sub1: toolMessages("bash") } });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: TASK }}
        sessionId="main1"
      />,
    );

    // The operator's original complaint: a collapsed card echoed the model's
    // 60-character task prompt in the summary slot. The aggregate is built from
    // the child's NAME, CLOCK, BOARD and TOOL — never from `row.task`.
    expect(screen.queryByText(/You are implementing/)).toBeNull();
    const card = screen.getByTestId("tool-call-toggle").closest("div");
    expect(card?.textContent).not.toContain("You are implementing");
    expect(card?.textContent).not.toContain("Task 1 of 6");
  });

  it("prints the SAME duration in the collapsed header and the expanded metadata chip", () => {
    // THE DRIFT PIN. The collapsed header's clock segment and the expanded row's
    // metadata chip used to be two copies of one five-input expression
    // (`status`, `storeEntry`, `progress`, `result`, `now`); a future edit to one
    // and not the other would let the two clocks disagree about the same frame.
    // They now both call `childDurationMs`, and this asserts the AGREEMENT rather
    // than trusting it, so the derivation cannot be split again without going red.
    runningSince(334_000);

    const { container } = render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: TASK }}
        sessionId="main1"
      />,
    );

    // COLLAPSED: the aggregate's clock segment, read straight out of the summary
    // slot rather than asserted as a whole string — the point of this test is the
    // two clocks agreeing, not the segment's absolute value (another test pins
    // that). The fixture seeds NO transcript, so the slot is TWO segments,
    // `"researcher · 5m34s"`. `toContain` is what makes the claim self-evidently
    // about a DURATION; `?? []` only keeps the next line from crashing if the
    // slot is gone. Reading the clock positionally on its own would NOT: were
    // the clock segment ever to disappear, `"researcher".split(" · ")[1]` is
    // `undefined`, the comparison below would degrade to `undefined ===
    // undefined`, and the pin would go GREEN on a header printing no clock.
    const segments = summarySlot()?.split(" · ") ?? [];
    expect(segments).toContain("5m34s");
    const collapsedClock = segments[1];

    // EXPANDED, same frame, same entry: the row's metadata strip. The header's own
    // span is `min-w-0 truncate text-ui-sm text-foreground-subtlest` and the strip
    // is `div.font-mono.text-ui-xs`, so the strip is the one node carrying
    // `font-mono` — the selector `SubagentDelegatingCard.test.tsx`'s own
    // `metadataLine()` helper uses. Inside it, the clock is the span with no
    // de-emphasis class: `model`, `thinking` and the token/cost chips all carry
    // `text-foreground-subtle`, while the tool count and the duration do not.
    fireEvent.click(screen.getByTestId("tool-call-toggle"));
    const strip = container.querySelector("div.font-mono.text-ui-xs");
    expect(strip).toBeTruthy();
    const chips = Array.from(strip?.querySelectorAll("span") ?? []);
    const expandedClock = chips
      .filter((n) => n.textContent?.trim() && n.children.length === 0)
      .map((n) => n.textContent);
    // Exactly ONE leaf on this fixture: no model, no thinking level, no tokens and
    // no cost are seeded, so the duration is the only `metadataParts` entry and
    // there is no `·` separator. `children.length === 0` is what excludes the
    // per-entry wrapper (it carries the leaf as an element child); the leaf is
    // the `span` a `metadataParts` entry renders its text in.
    expect(expandedClock).toHaveLength(1);
    expect(expandedClock[0]).toBe(collapsedClock);
  });

  it("keeps the header the first button and puts no button, link or input inside it", () => {
    // `ToolCallCard.test.tsx` pins `button button, button a, button input` at 0
    // document-wide; the aggregate is a plain string in the header's EXISTING
    // summary span, so it adds no element of any kind.
    runningSince(334_000);
    useInteractive
      .getState()
      .applyTodoUpdate("sub1", { source: "native", todos: board3of5() });
    useSessions.setState({ messages: { sub1: toolMessages("bash") } });

    const { container } = render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: TASK }}
        sessionId="main1"
      />,
    );

    const buttons = screen.getAllByRole("button");
    expect(buttons).toHaveLength(1);
    expect(buttons[0]).toBe(screen.getByTestId("tool-call-toggle"));
    expect(within(buttons[0]).queryByRole("button")).toBeNull();
    expect(within(buttons[0]).queryByRole("link")).toBeNull();
    expect(
      container.querySelectorAll("button button, button a, button input"),
    ).toHaveLength(0);
    // Collapsed: the body's directory rows are not mounted, so the aggregate is
    // the card's only text.
    expect(screen.queryByTestId("subagent-card-bubble")).toBeNull();
  });
});