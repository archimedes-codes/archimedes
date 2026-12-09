import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import SubagentDelegatingCard from "./SubagentDelegatingCard";
import { useSubagents } from "../store/subagents";
import { useSubagentSelection } from "../store/subagentSelection";
import { useSessions } from "../store/sessions";
import { useInteractive } from "../store/interactive";
import { useModelCatalog } from "../store/modelCatalog";
import type { SubagentEntry } from "../store/subagents";
import { unmatchedAgentTooltip } from "../lib/subagentActivity";
import { resetStores } from "../test/resetStores";
import {
  absoluteTimeFromInstant,
  relativeTimeFromInstant,
} from "../lib/sessionTime";

const entry = (over: Partial<SubagentEntry>): SubagentEntry => ({
  sessionId: "sub1",
  parentSessionId: "main1",
  agentName: "reviewer",
  task: "review the diff",
  status: "running",
  startedAt: Date.now(),
  ...over,
});

/**
 * Opens the card's collapsed body.
 *
 * `SubagentDelegatingCard` DEFAULTS TO COLLAPSED (`useState(false)`) — a settled
 * delegation is one `Worked · N steps` row until it is clicked — so a test that
 * inspects anything INSIDE the card (the directory rows, the empty state, the
 * ADR 0055 reason line) must expand it first, or it asserts against a body that
 * was never rendered. Same shape as `WorkingGroupCard.test.tsx`, which clicks the
 * header before reading the rows.
 *
 * Targets `ToolCallCardHeader`'s `data-testid` rather than the accessible name:
 * the name is the tool verb plus the caller's `title`, and MEASURED across this
 * file's 30 render sites the verb is `Delegating` or `Delegated` in 23 of them —
 * a `/Delegating|Worked/` regex misses 23 of 30. That is the reason the
 * attribute exists.
 */
function expandCard() {
  fireEvent.click(screen.getByTestId("tool-call-toggle"));
}

beforeEach(() => {
  // THE FILE ISOLATION SEAM, and it is `resetStores()` (`src/test/resetStores.ts`)
  // rather than this block's hand-written `dismiss`-every-entry loop. The loop
  // reset `useSubagents.entries` and NOTHING else, and `zustand`'s `setState`
  // shallow-merges — so `useSessions.messages` (seeded twice below, for the
  // EXPANDED activity line) and `useInteractive.todos` survived from test to test.
  // That was invisible while the card was collapsed and read nothing; the header's
  // aggregate reads both, so a leaked board or transcript became a `Todo: n/m`
  // segment or a tool name in a LATER test's header. `resetStores()` passes
  // `replace = true` per store, so no key is left standing.
  //
  // `useModelCatalog` stays reset HERE and is deliberately outside the seam (its
  // own doc comment explains why: a lazily-loaded cache whose `loadModels()`
  // early-returns once `loadedOk` is set). Verified rather than assumed that the
  // seam does not disturb the tests that depend on a RE-DELIVERED frame keeping
  // the original `startedAt`: no test in this file seeds `startedAt` (`addSession`
  // stamps it), so that branch is unreachable from a reset store.
  resetStores();
  useSubagentSelection.getState().select(null);
  useModelCatalog.setState({ models: [], loadStarted: false, loadedOk: false });
});

// THE DOM IS CLEANED EXPLICITLY: this file renders 33 times and RTL 16's automatic
// cleanup only self-registers when a GLOBAL `afterEach` exists at import time. A
// tree left up is invisible to a selector-scoped single-node pin — `getByText(needle,
// { selector })` throws on ZERO matches and on MANY — and is exactly the kind of
// accident that turns a later test red for a reason its own fixture cannot explain,
// so the file cleans up after every test the way ~55 sibling test files do. This is
// hygiene, NOT the fix for the collapsed-header pins — those are the three name
// assertions below, scoped to the directory row's `text-foreground` because the
// header's aggregate now legitimately repeats the child's NAME in a
// `text-foreground-subtlest` span.
afterEach(() => {
  cleanup();
});

describe("SubagentDelegatingCard (the subagent tool card with the nested list)", () => {
  it("renders a short structured reason line for a failed child (ADR 0055)", () => {
    // `reason` is the machine-readable why (`SubagentFailureReason`, snake_case
    // over the wire); `error` is the PARENT-FACING salvage prose the parent
    // model reads. The card is a one-line row: it renders the short label and
    // must NOT dump the prose.
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        status: "failed",
        error: "subagent worker exited unexpectedly (code 137)",
        reason: "crashed",
      }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "review the diff" }}
        sessionId="main1"
      />,
    );
    expandCard();
    expect(screen.getByText("Crashed")).toBeTruthy();
    expect(screen.queryByText(/subagent worker exited unexpectedly/)).toBeNull();
  });

  it("names the **Dead bound** in words, not the timeout prose", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        status: "failed",
        error: "unresponsive",
        reason: "unresponsive",
      }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "review the diff" }}
        sessionId="main1"
      />,
    );
    expandCard();
    expect(
      screen.getByText("Unresponsive — no output for a long period"),
    ).toBeTruthy();
    // The raw `error` wire text must never reach this row (the label comes from
    // `reason`). Asserting the CURRENT wire string keeps the pin real.
    expect(screen.queryByText("unresponsive")).toBeNull();
  });

  it("renders `Cancelled` for a cancelled child", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        status: "failed",
        error: "some prose the row must not show",
        reason: "cancelled",
      }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "review the diff" }}
        sessionId="main1"
      />,
    );
    expandCard();
    expect(screen.getByText("Cancelled")).toBeTruthy();
    expect(screen.queryByText("some prose the row must not show")).toBeNull();
  });

  it("renders `Failed` for the `other` reason (a preflight failure)", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        status: "failed",
        error: "spawn the subagent worker: no such file",
        reason: "other",
      }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "review the diff" }}
        sessionId="main1"
      />,
    );
    expandCard();
    expect(screen.getByText("Failed")).toBeTruthy();
    expect(screen.queryByText(/no such file/)).toBeNull();
  });

  it("falls back to `error` when the payload carries no `reason` (older backend)", () => {
    // `reason` is optional: a `subagent-closed` from a backend predating
    // ADR 0055 has only `error`, and showing nothing would hide the failure.
    useSubagents.getState().addSession(
      entry({ sessionId: "sub1", status: "failed", error: "boom" }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "review the diff" }}
        sessionId="main1"
      />,
    );
    expandCard();
    expect(screen.getByText("boom")).toBeTruthy();
  });

  it("renders nested rows for subagents delegated in the tool call (name + task)", () => {
    useSubagents.getState().addSession(
      entry({ sessionId: "sub1", agentName: "reviewer", task: "review the diff" }),
    );
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub2",
        agentName: "explorer",
        task: "explore the codebase",
      }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{
          tasks: [
            { task: "review the diff" },
            { task: "explore the codebase" },
          ],
        }}
        sessionId="main1"
      />,
    );
    expandCard();
    // Both agent names + both tasks render once the card is expanded.
    expect(screen.getByText("reviewer")).toBeTruthy();
    expect(screen.getByText("review the diff")).toBeTruthy();
    expect(screen.getByText("explorer")).toBeTruthy();
    expect(screen.getByText("explore the codebase")).toBeTruthy();
  });

  it("does NOT show subagent entries from previous tool calls in the same parent session", () => {
    // S1 was dispatched in a previous tool call (Task 1)
    useSubagents.getState().addSession(
      entry({ sessionId: "sub1", agentName: "coder", task: "Task 1: UserPartyRestrictionDao fix" }),
    );
    // S2 was dispatched in a previous tool call (Task 2)
    useSubagents.getState().addSession(
      entry({ sessionId: "sub2", agentName: "coder", task: "Task 2: SqlLikeEscaper utility" }),
    );
    // S3 is dispatched in the current tool call (Task 3)
    useSubagents.getState().addSession(
      entry({ sessionId: "sub3", agentName: "coder", task: "Task 3: ClaimHeaderAutoDao registration" }),
    );

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "Task 3: ClaimHeaderAutoDao registration" }}
        sessionId="main1"
      />,
    );
    expandCard();

    // Only Task 3 from this tool call must be displayed, and ONCE: the collapsed
    // header no longer echoes the task prompt — its summary is the child's
    // aggregate (`coder · <clock>`, pinned in
    // `SubagentDelegatingCard.headerSummary.test.tsx`) — so the directory row is
    // the only node carrying the task text.
    expect(screen.getAllByText("Task 3: ClaimHeaderAutoDao registration")).toHaveLength(1);
    expect(screen.queryByText("Task 1: UserPartyRestrictionDao fix")).toBeNull();
    expect(screen.queryByText("Task 2: SqlLikeEscaper utility")).toBeNull();
  });

  it("renders model, thinking level, and tokens/stats in the metadata line (no redundant 'running' text)", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        agentName: "reviewer",
        task: "review the diff",
        model: "anthropic/claude-3-7-sonnet",
        thinkingLevel: "high",
        status: "running",
      }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "review the diff" }}
        sessionId="main1"
        rawOutput={{
          details: {
            progress: [
              {
                agent: "reviewer",
                task: "review the diff",
                status: "running",
                model: "claude-3-7-sonnet",
                tokens: 15400,
                percent: 8,
                currentTool: "read",
                currentToolArgs: "docs/foo.md",
              },
            ],
          },
        }}
      />,
    );
    expandCard();

    // Shows model and formatted thinking indicator
    expect(screen.getByText("claude-3-7-sonnet")).toBeTruthy();
    expect(screen.getByText("◕ high")).toBeTruthy();
    // Shows context percentage / tokens
    expect(screen.getByText("15.4k tok (8%)")).toBeTruthy();
    // Does NOT render "running" chip text
    expect(screen.queryByText("running")).toBeNull();
  });

  it("reads live accumulated cost and tokens from useInteractive.cost", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        agentName: "coder",
        task: "Task 5: UserDao case normalization",
        status: "running",
        model: "protector/gemini-3.8-flash",
      }),
    );

    useInteractive.getState().applyCost("sub1", {
      inputTokens: 25000,
      outputTokens: 5000,
      cost: 0.035,
    });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "Task 5: UserDao case normalization" }}
        sessionId="main1"
      />,
    );
    expandCard();

    // Shows 30k tokens with calculated 3% context window for Gemini (1M context) and cost
    expect(screen.getByText("30k tok (3%)")).toBeTruthy();
    expect(screen.getByText("$0.04")).toBeTruthy();
  });

  it("computes the context % against the CATALOG window, not the name table (#85)", () => {
    // The reported bug, exactly: the hardcoded table scores every deepseek model
    // at 64k, so a 1M-window model's 250k read as 391% — clamped to a red bar
    // and a number three digits off. The catalog says 1M, so it is 25%.
    useModelCatalog.setState({
      models: [
        {
          id: "deepseek-v4.1-flash",
          provider: "litellm",
          contextWindow: 1_000_000,
          supportsThinking: true,
          thinkingLevels: ["high"],
          supportsTools: true,
          selectable: true,
        },
      ],
      loadStarted: true,
      loadedOk: true,
    });
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        agentName: "coder",
        task: "Task 9",
        status: "running",
        model: "litellm/deepseek-v4.1-flash",
      }),
    );
    useInteractive.getState().applyCost("sub1", {
      inputTokens: 200_000,
      outputTokens: 50_000,
    });
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "Task 9" }}
        sessionId="main1"
      />,
    );
    expandCard();
    // 250k of 1M = 25%.
    expect(screen.getByText("250k tok (25%)")).toBeTruthy();
    // The old table would have said 64k → 391%; the clamp and the raw number
    // are both wrong, so assert the ABSENCE of the name-table answer.
    expect(screen.queryByText(/391%/)).toBeNull();
  });

  it("renders NO rows for entries whose parentSessionId does not match", () => {
    useSubagents.getState().addSession(
      entry({ sessionId: "sub1", parentSessionId: "other-main" }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        sessionId="main1"
      />,
    );
    expandCard();
    expect(screen.queryByText("reviewer")).toBeNull();
    expect(screen.queryByText("review the diff")).toBeNull();
  });

  it("renders the empty state when there are no matching entries", () => {
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        sessionId="main1"
      />,
    );
    expandCard();
    expect(screen.getByText("No subagents yet.")).toBeTruthy();
  });

  it("updates the activity preview live when the tool call's details change", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        task: "review the diff",
        status: "running",
      }),
    );
    const { rerender } = render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        sessionId="main1"
        rawInput={{ task: "review the diff" }}
        rawOutput={{
          details: {
            progress: [
              {
                agent: "reviewer",
                task: "review the diff",
                status: "running",
                currentTool: "read",
                currentToolArgs: "docs/foo.md",
              },
            ],
          },
        }}
      />,
    );
    expandCard();
    // The one-line activity renders for the matching entry.
    expect(screen.getByText("read: docs/foo.md")).toBeTruthy();
    // The details change (a new tool) → the preview re-renders.
    rerender(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        sessionId="main1"
        rawInput={{ task: "review the diff" }}
        rawOutput={{
          details: {
            progress: [
              {
                agent: "reviewer",
                task: "review the diff",
                status: "running",
                currentTool: "grep",
                currentToolArgs: "TODO",
              },
            ],
          },
        }}
      />,
    );
    expect(screen.getByText("grep: TODO")).toBeTruthy();
    expect(screen.queryByText("read: docs/foo.md")).toBeNull();
  });

  it("clicking a row selects the subagent in useSubagentSelection", () => {
    useSubagents.getState().addSession(
      entry({ sessionId: "sub1", task: "review the diff" }),
    );
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub2",
        agentName: "explorer",
        task: "explore the codebase",
      }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{
          tasks: [
            { task: "review the diff" },
            { task: "explore the codebase" },
          ],
        }}
        sessionId="main1"
      />,
    );
    expandCard();
    // Nothing is selected yet.
    expect(useSubagentSelection.getState().selectedSessionId).toBeNull();
    act(() => {
      fireEvent.click(
        screen.getByRole("button", { name: "Open reviewer transcript" }),
      );
    });
    expect(useSubagentSelection.getState().selectedSessionId).toBe("sub1");
    // Selecting another row replaces the selection.
    act(() => {
      fireEvent.click(
        screen.getByRole("button", { name: "Open explorer transcript" }),
      );
    });
    expect(useSubagentSelection.getState().selectedSessionId).toBe("sub2");
  });

  it("renders live tool duration and tool calls in the activity line", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        agentName: "coder",
        task: "run tests",
        status: "running",
      }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "run tests" }}
        sessionId="main1"
        rawOutput={{
          details: {
            progress: [
              {
                agent: "coder",
                task: "run tests",
                status: "running",
                currentTool: "bash",
                currentToolArgs: "cargo test",
                currentToolStartedAt: Date.now() - 4000,
              },
            ],
          },
        }}
      />,
    );
    expandCard();

    // Shows current tool and args
    expect(screen.getByText("bash: cargo test")).toBeTruthy();
    // Shows live duration in the activity line
    expect(screen.getByText("· 4s")).toBeTruthy();
  });

  it("renders completed Done status in activity line when finished", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        agentName: "coder",
        task: "run tests",
        status: "completed",
      }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "run tests" }}
        sessionId="main1"
        rawOutput={{
          details: {
            results: [
              {
                agent: "coder",
                task: "run tests",
                childSessionId: "sub1",
                exitCode: 0,
              },
            ],
          },
        }}
      />,
    );
    expandCard();

    // Expanded, a completed child shows its status and final reply.
    expect(screen.getByText("Done")).toBeTruthy();
  });

  it("keeps the subagent final response minimized by default and expands formatted markdown on click", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub-msg",
        agentName: "explore",
        task: "count AGENTS.md lines",
        status: "completed",
      }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "count AGENTS.md lines", agent: "explore" }}
        sessionId="main1"
        rawOutput={{
          content: [
            {
              type: "text",
              text: "## Findings\n\n**AGENTS.md** has 414 lines (28,057 bytes).",
            },
          ],
        }}
      />,
    );
    expandCard();

    const toggle = screen.getByTestId("subagent-response-toggle");
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(toggle.textContent).toContain("Response");
    expect(toggle.textContent).toContain("Findings");
    expect(screen.queryByTestId("subagent-final-message")).toBeNull();
    expect(screen.queryByText("Done")).toBeNull();

    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    const body = screen.getByTestId("subagent-final-message");
    expect(body.querySelector("h2")?.textContent).toBe("Findings");
    expect(body.querySelector("strong")?.textContent).toBe("AGENTS.md");
    expect(body.textContent).toContain("has 414 lines (28,057 bytes).");
  });

  it("renders bottom-left Copy + relative timestamp (with hover date/time) OUTSIDE the subagent bubble", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    const sentAt = Date.now() - 4 * 60_000;
    const rawReply = "## Summary\n\nAll checks passed.";

    useSubagents.getState().addSession(
      entry({
        sessionId: "sub-actions",
        agentName: "explore",
        task: "inspect repo",
        status: "completed",
        startedAt: sentAt - 10_000,
        endedAt: sentAt,
      }),
    );

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "inspect repo", agent: "explore" }}
        sessionId="main1"
        rawOutput={{
          content: [{ type: "text", text: rawReply }],
        }}
      />,
    );
    expandCard();

    const bubble = screen.getByTestId("subagent-card-bubble");
    const actions = screen.getByTestId("message-actions");
    // Action bar sits OUTSIDE the bg-composer bubble, aligned with its inner padding.
    expect(bubble.contains(actions)).toBe(false);
    const actionTokens = actions.className.split(/\s+/);
    expect(actionTokens).toContain("self-start");
    expect(actionTokens).toContain("pl-3");

    const timestamp = screen.getByTestId("message-timestamp");
    expect(timestamp.textContent).toBe(relativeTimeFromInstant(sentAt));
    expect(timestamp.getAttribute("title")).toBe(absoluteTimeFromInstant(sentAt));

    fireEvent.click(screen.getByTestId("copy-response"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(writeText).toHaveBeenCalledWith(rawReply);
    expect(screen.getByRole("button", { name: "Copied" })).toBeTruthy();
  });

  it("stays open when a running subagent finishes cleanly and collapses on click", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub-live",
        agentName: "coder",
        task: "implement feature",
        status: "running",
      }),
    );
    const { rerender } = render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "implement feature" }}
        sessionId="main1"
      />,
    );
    expandCard();
    // SCOPED to the directory row's name span (`text-foreground`), because the
    // collapsed header prints this child's name as segment 1 of its aggregate.
    // Within this test's synchronous body the card's `now` is the
    // `useState(() => Date.now())` taken at mount, stamped AFTER `addSession`
    // wrote `startedAt`, so `now - startedAt` is sub-millisecond: the header's
    // summary span reads `"coder · <0.1s>"` (or bare `"coder"` when the span is
    // exactly 0 and the `> 0` guard skips the segment). CSS class tokens are
    // EXACT, so `span.text-foreground` matches the row's name span and never the
    // header's `text-foreground-subtlest` summary span — the pin resolves to one
    // node in either case. The subject is unchanged: the row is there.
    expect(
      screen.getByText("coder", { selector: "span.text-foreground" }),
    ).toBeTruthy();

    act(() => {
      useSubagents.getState().markClosed("sub-live", "completed");
    });
    rerender(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "implement feature" }}
        sessionId="main1"
      />,
    );
    expect(
      screen.getByText("coder", { selector: "span.text-foreground" }),
    ).toBeTruthy();

    // Still collapsible manually via the header toggle.
    fireEvent.click(screen.getAllByRole("button")[0]);
    expect(
      screen.queryByText("coder", { selector: "span.text-foreground" }),
    ).toBeNull();
  });

  it("falls back to 'subagent' when agent name is empty string or absent", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        agentName: "",
        task: "Task 5: UserDao case normalization",
        status: "running",
      }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "Task 5: UserDao case normalization", agent: "" }}
        sessionId="main1"
      />,
    );
    expandCard();

    // THE PIN THIS CHANGE SCOPES, and it stays a single-node `getByText` whose
    // needle is the SAME string as segment 1 of the new aggregate. RTL matches a
    // node whose DIRECT text children concatenate to the needle (`getNodeText`
    // takes text-node children only), and the collapsed header's summary span
    // reads either `"subagent · <0.1s>"` or bare `"subagent"` for this fixture —
    // the card's `now` is the `useState(() => Date.now())` taken at mount, and
    // `addSession` stamped `startedAt` before it, so `now - startedAt` is
    // sub-millisecond and `formatDuration` answers `"<0.1s"`; a span of exactly 0
    // is skipped by the `durationMs > 0` guard, leaving the bare name. A BARE
    // `getByText("subagent")` therefore matches the summary span in the second
    // case and the needle resolves to TWO nodes. Scoping to the directory row's
    // own class is immune to both: CSS class tokens are exact, so
    // `span.text-foreground` matches the row's name span and never the header's
    // `text-foreground-subtlest` summary span. The subject — the literal default,
    // never a blank segment — is unchanged. Pinned from the header's side in
    // `SubagentDelegatingCard.headerSummary.test.tsx`.
    expect(
      screen.getByText("subagent", { selector: "span.text-foreground" }),
    ).toBeTruthy();
    expect(screen.getAllByText("Task 5: UserDao case normalization")).toHaveLength(1);
  });

  it("reads live tool activity directly from subagent's session transcript in useSessions", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        agentName: "coder",
        task: "Task 5: UserDao case normalization",
        status: "running",
      }),
    );

    // Populate subagent's session messages with an active tool call
    useSessions.setState({
      messages: {
        sub1: [
          {
            kind: "tool-call",
            id: "tc1",
            title: "read",
            status: "pending",
            rawInput: { path: "src/UserDao.java" },
            at: Date.now() - 3000,
          },
        ],
      },
    });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "Task 5: UserDao case normalization" }}
        sessionId="main1"
      />,
    );
    expandCard();

    // Resolves tool call from useSessions messages
    expect(screen.getByText("read: src/UserDao.java")).toBeTruthy();
    expect(screen.getByText("· 3s")).toBeTruthy();
  });

  it("reads thinking activity from subagent's session transcript in useSessions", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        agentName: "coder",
        task: "Task 5: UserDao case normalization",
        status: "running",
      }),
    );

    useSessions.setState({
      messages: {
        sub1: [
          {
            kind: "agent-thought",
            messageId: "m1",
            text: "Analyzing database query case sensitivity\nChecking UserDao implementation",
            at: Date.now() - 1000,
          },
        ],
      },
    });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "Task 5: UserDao case normalization" }}
        sessionId="main1"
      />,
    );
    expandCard();

    expect(screen.getByText("[thinking] Checking UserDao implementation")).toBeTruthy();
  });
});

/**
 * D3 — the two row derivations must agree.
 *
 * Until this task the card built its rows TWICE: the `taskKeys.map` block and a
 * second `matchingStoreEntries.map` block with its own, DRIFTED copy of every
 * `??` chain. The second block only runs when the first produced no key at all,
 * which in practice means "the store entry carries no `task`" — so one child,
 * reached through the two derivations, rendered different numbers.
 *
 * These tests drive the SAME delegation (same child, same metrics, same tool
 * envelope) through both derivations and pin that the metadata line is now the
 * SAME string. The session ids are unique to this block: the file has no
 * `useSessions` reset, and the metadata line reads that store.
 */
describe("SubagentDelegatingCard (D3: one row derivation, no drift)", () => {
  const METRICS = { inputTokens: 500, outputTokens: 400, cost: 0.02, durationMs: 5000 };

  const metadataLine = () => {
    if (document.querySelectorAll("div.font-mono.text-ui-xs").length === 0) {
      const header = document.querySelector<HTMLButtonElement>("button");
      if (header) fireEvent.click(header);
    }
    const lines = Array.from(
      document.querySelectorAll("div.font-mono.text-ui-xs"),
    ).map((n) => n.textContent);
    expect(lines).toHaveLength(1);
    return lines[0];
  };

  const child = (over: Partial<SubagentEntry>) =>
    useSubagents.getState().addSession(
      entry({
        sessionId: "d3-child",
        agentName: "coder",
        task: "run tests",
        status: "running",
        model: "protector/gemini-3.8-flash",
        ...over,
      }),
    );

  beforeEach(() => {
    for (const id of Object.keys(useSubagents.getState().entries)) {
      useSubagents.getState().dismiss(id);
    }
    useInteractive.setState({ cost: {} });
  });

  /**
   * The `progressSummary.tokens` arm: `result.usage` is absent and the child's
   * `subagent-closed` metrics snapshot says 900, so the two chains disagree on
   * which number the row prints. The `taskKeys` chain reads `progressSummary`
   * and wins 700; the `matchingStoreEntries` chain skipped that arm and fell
   * through to the snapshot, printing 900.
   */
  it("reads result.progressSummary.tokens when the row comes from the tool envelope", () => {
    child({ sessionId: "d3-env" });
    useSubagents.getState().markClosed("d3-env", "completed", undefined, METRICS);
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "run tests" }}
        rawOutput={{
          details: {
            results: [
              {
                agent: "coder",
                task: "run tests",
                childSessionId: "d3-env",
                exitCode: 0,
                progressSummary: { tokens: 700 },
              },
            ],
          },
        }}
        sessionId="main1"
      />,
    );
    expandCard();
    expect(metadataLine()).toBe("protector/gemini-3.8-flash·700 tok (0.1%)·5s·$0.02");
  });

  it("reads the same tokens when the row comes from the store entry alone", () => {
    // The same child and the same envelope, but the store entry carries no
    // `task` and the envelope addresses the child by `childSessionId` only —
    // the one shape that used to fall through to the SECOND derivation.
    child({ sessionId: "d3-orphan", task: "" });
    useSubagents.getState().markClosed("d3-orphan", "completed", undefined, METRICS);
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawOutput={{
          details: {
            results: [
              {
                agent: "coder",
                childSessionId: "d3-orphan",
                exitCode: 0,
                progressSummary: { tokens: 700 },
              },
            ],
          },
        }}
        sessionId="main1"
      />,
    );
    expandCard();
    // IDENTICAL to the envelope-driven row above — one derivation, one answer.
    expect(metadataLine()).toBe("protector/gemini-3.8-flash·700 tok (0.1%)·5s·$0.02");
  });

  it("still renders a row for a store entry that carries no task", () => {
    // The ONLY job the deleted second derivation did in anger: a delegation
    // with no `task` produces no task key, so it must still get a row.
    child({ sessionId: "d3-blank", task: "" });
    render(
      <SubagentDelegatingCard title="subagent" status="pending" sessionId="main1" />,
    );
    expandCard();
    expect(screen.getByRole("button", { name: "Open coder transcript" })).toBeTruthy();
  });

  it("renders no rows and the empty state when nothing was delegated", () => {
    render(
      <SubagentDelegatingCard title="subagent" status="pending" sessionId="main1" />,
    );
    expandCard();
    expect(screen.getByText("No subagents yet.")).toBeTruthy();
  });
});

/**
 * D4 (issue #47) — a name that matched no Agent definition is VISIBLE.
 *
 * `subagent({ agentName: "reviewr" })` is a typo in a correctly-spelled key, so
 * nothing else in the app announces it: T9's checker fires on unknown KEYS, and
 * `agentName` is a known one. `resolve_launch` still hands back the launch
 * verbatim (ADR 0020) and the child still runs — so the row must gain ONE quiet
 * caption and change NOTHING else: not the name, not the status glyph, not the
 * metadata line, not the click handler.
 *
 * The second case is the half that keeps the tri-state a tri-state: `"no_name"`
 * is ADR 0020's DELIBERATE config-less dispatch, and a UI that flags it is a new
 * bug. An absent field (an older backend) renders today's output too.
 */
describe("SubagentDelegatingCard (the resolve-miss marker, issue #47)", () => {
  it("renders the resolve-miss caption for an unmatched name, and everything else unchanged", () => {
    useSubagents.getState().addSession(
      entry({
        sessionId: "sub1",
        agentName: "reviewr",
        nameResolution: "unmatched",
      }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "review the diff", agent: "reviewr" }}
        sessionId="main1"
      />,
    );
    expandCard();
    expect(screen.getByText("no matching Agent")).toBeTruthy();
    // The tooltip is the SHARED sentence, asserted THROUGH the helper
    // (issue #47 review): the point of `unmatchedAgentTooltip` is that the
    // directory row and the transcript sheet cannot carry different words, so
    // a literal here would re-create the copy it replaces. The sentence itself
    // is pinned verbatim in `subagentActivity.test.ts`.
    expect(screen.getByText("no matching Agent").getAttribute("title")).toBe(
      unmatchedAgentTooltip("reviewr"),
    );
    // ADDITIVE: the name is never replaced by the marker.
    //
    // Scoped to the directory row's name span: the COLLAPSED HEADER also prints
    // this child's name as segment 1 of its aggregate, and that span carries
    // `text-foreground-subtlest` while the row's carries `text-foreground` — CSS
    // class tokens are exact, so the selector cannot match the header. It has to
    // be scoped rather than bare because the header's summary span text for this
    // fixture is `"reviewr · <0.1s"` OR bare `"reviewr"` (the card's `now` is
    // taken at mount and `addSession` stamped `startedAt` before it, so the span
    // is sub-millisecond), and a BARE needle would match it in the second case.
    // The assertion this test OWNS — the caption, and that the name is never
    // REPLACED by it — is unchanged.
    expect(
      screen.getByText("reviewr", { selector: "span.text-foreground" }),
    ).toBeTruthy();
    // Click-to-open survives — the caption sits INSIDE the `<Button>`, and the
    // explicit `aria-label` wins the accname computation, so the accessible
    // name is unchanged.
    expect(
      screen.getByRole("button", { name: "Open reviewr transcript" }),
    ).toBeTruthy();
    // The status glyph is UNCHANGED: the child is running, not failed — a miss
    // never fails a dispatch.
    expect(document.querySelector("[data-braille-spinner]")).toBeTruthy();
    expect(screen.queryByText("Crashed")).toBeNull();
  });

  it("renders NOTHING extra for a matched name, a config-less dispatch, or an older payload", () => {
    // Three arms, one assertion each. `matched` is a working dispatch;
    // `no_name` is the DELIBERATE config-less case (flagging it would be the
    // bug the tri-state exists to prevent); the absent field is a backend that
    // predates it, which must render exactly what it rendered before.
    for (const over of [
      { nameResolution: "matched" as const },
      { nameResolution: "no_name" as const },
      {},
    ]) {
      for (const id of Object.keys(useSubagents.getState().entries)) {
        useSubagents.getState().dismiss(id);
      }
      useSubagents.getState().addSession(
        entry({ sessionId: "sub1", agentName: "reviewr", ...over }),
      );
      const { unmount } = render(
        <SubagentDelegatingCard
          title="subagent"
          status="pending"
          rawInput={{ task: "review the diff", agent: "reviewr" }}
          sessionId="main1"
        />,
      );
      expandCard();
      expect(screen.queryByText("no matching Agent")).toBeNull();
      expect(
        screen.getByRole("button", { name: "Open reviewr transcript" }),
      ).toBeTruthy();
      unmount();
    }
  });
});

/**
 * Issue #107 — the card stops collapsing "no figure" with "a real zero".
 *
 * `SubagentMetrics.cost` became `number | null` (the Rust `Option<f64>`), so the
 * two states reach this row as two different values, and the row must render two
 * different things: a REAL zero is a figure and prints `$0.00`; a `null` is the
 * wire spelling of "no call ever reported a cost" and prints NOTHING. The old
 * gate (`row.cost !== undefined && row.cost > 0`) could not tell them apart — it
 * skipped both, so a free child and an unpriced child looked identical, and the
 * `??` chain would happily fall through a live `null` to a stored figure.
 *
 * The precedence rule is the tree's own (`lib/sessionCost.ts`'s `costUsdOf`,
 * pinned by `SessionCostLine.test.tsx`'s "#105's precedence" case): a LIVE entry
 * that exists holding `null` is a REPORT, not a gap — it STOPS the row.
 */
describe("SubagentDelegatingCard (the nullable cost, issue #107)", () => {
  const METRICS = { inputTokens: 500, outputTokens: 400, cost: 0.02, durationMs: 5000 };

  const metadataLine = () => {
    if (document.querySelectorAll("div.font-mono.text-ui-xs").length === 0) {
      const header = document.querySelector<HTMLButtonElement>("button");
      if (header) fireEvent.click(header);
    }
    const lines = Array.from(
      document.querySelectorAll("div.font-mono.text-ui-xs"),
    ).map((n) => n.textContent);
    expect(lines).toHaveLength(1);
    return lines[0];
  };

  const closedChild = (sessionId: string, metrics: Record<string, unknown>) => {
    useSubagents.getState().addSession(
      entry({
        sessionId,
        agentName: "coder",
        task: "run tests",
        status: "running",
        model: "protector/gemini-3.8-flash",
      }),
    );
    useSubagents.getState().markClosed(sessionId, "completed", undefined, metrics as never);
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "run tests" }}
        sessionId="main1"
      />,
    );
    expandCard();
  };

  beforeEach(() => {
    for (const id of Object.keys(useSubagents.getState().entries)) {
      useSubagents.getState().dismiss(id);
    }
    useInteractive.setState({ cost: {} });
  });

  it("renders $0.00 for a real-zero child's metrics", () => {
    // A child whose calls reported a genuine `$0.00` IS priced — the figure is
    // zero, and D5 says a real zero renders as `$0.00`, never as nothing.
    closedChild("cost-zero", { ...METRICS, cost: 0 });
    expect(metadataLine()).toBe("protector/gemini-3.8-flash·900 tok (0.1%)·5s·$0.00");
  });

  it("renders no cost segment for a never-priced child", () => {
    // The OTHER spelling: `null` = no call reported a cost. The row keeps its
    // tokens and its duration and loses the money segment entirely — the
    // sibling test above proves `0` and `null` are NOT interchangeable.
    closedChild("cost-null", { ...METRICS, cost: null });
    const line = metadataLine();
    expect(line).not.toContain("$");
    expect(line).toBe("protector/gemini-3.8-flash·900 tok (0.1%)·5s");
  });

  it("the live entry null does not fall through to the closed metrics", () => {
    // REGRESSION GUARD (the `??` chain's one wrong answer). A LIVE interactive
    // entry exists for the child and reports `null` — "frames arrived, none
    // carried a figure". That is a REPORT about this child, right now, and it
    // must STOP the row. A bare `??` chain treats `null` as a gap and falls
    // through to the CLOSED snapshot's `0.02`, resurrecting a figure over a live
    // session that reports nothing — the exact defect #105 pinned for the
    // session line and #107 pins here.
    const childId = "cost-live-null";
    useSubagents.getState().addSession(
      entry({
        sessionId: childId,
        agentName: "coder",
        task: "run tests",
        status: "running",
        model: "protector/gemini-3.8-flash",
      }),
    );
    useSubagents.getState().markClosed(childId, "completed", undefined, {
      ...METRICS,
      cost: 0.02,
    });
    // The store's own entry shape for "frames arrived, none carried a figure"
    // (`applyCost` normalises a `null` frame into BOTH money keys).
    useInteractive.getState().applyCost(childId, { costUsd: null });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "run tests" }}
        sessionId="main1"
      />,
    );
    expandCard();

    const line = metadataLine();
    expect(line).not.toContain("$0.02");
    expect(line).not.toContain("$");
  });
});

/**
 * The default `open` state is the contract every `expandCard()` call above
 * depends on, and nothing pinned it: #256 flipped it to collapsed and these
 * tests only caught up afterwards. Without this pin, flipping the default back
 * would silently turn every `expandCard()` into a TOGGLE that CLOSES the card —
 * a red suite whose cause points at 30 unrelated tests.
 */
describe("SubagentDelegatingCard (the collapsed-by-default contract)", () => {
  it("ships COLLAPSED: the body mounts only after the header is clicked", () => {
    useSubagents.getState().addSession(
      entry({ sessionId: "sub1", agentName: "reviewer", task: "review the diff" }),
    );
    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "review the diff" }}
        sessionId="main1"
      />,
    );

    // Collapsed: the BODY's two markers are absent — the directory row and the
    // empty state. This is NOT "the header says nothing": the collapsed header now
    // carries the child's aggregate, and for a child with no board and no
    // transcript its first segment IS the agent name, so the header's summary span
    // reads exactly `"reviewer"` OR `"reviewer · <0.1s>"` — the card's `now` is
    // taken at mount and `addSession` stamped `startedAt` before it, so the span
    // is sub-millisecond, and a span of exactly 0 is skipped by the `> 0` guard.
    // Either way the needle below is the DIRECTORY ROW's own class, not the bare
    // name: CSS class tokens are exact, so `span.text-foreground` matches the row's
    // name span and never the header's `text-foreground-subtlest` summary span.
    // Pinned from the header's side, and the whole-string/`getNodeText` reason
    // written out, in `SubagentDelegatingCard.headerSummary.test.tsx`.
    expect(
      screen.queryByText("reviewer", { selector: "span.text-foreground" }),
    ).toBeNull();
    expect(screen.queryByText("No subagents yet.")).toBeNull();

    expandCard();

    expect(
      screen.getByText("reviewer", { selector: "span.text-foreground" }),
    ).toBeTruthy();
    expect(screen.getAllByText("review the diff")).toHaveLength(1);
  });
});
