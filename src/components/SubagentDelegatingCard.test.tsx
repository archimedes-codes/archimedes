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
  fireEvent.click(screen.getAllByTestId("tool-call-toggle")[0]);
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

    // Only Task 3's subagent (sub3) is wired to this tool call — clicking its
    // transcript link selects sub3, and neither previous task's text appears.
    expect(screen.queryByText("Task 1: UserPartyRestrictionDao fix")).toBeNull();
    expect(screen.queryByText("Task 2: SqlLikeEscaper utility")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Open coder transcript" }));
    expect(useSubagentSelection.getState().selectedSessionId).toBe("sub3");
  });

  it("renders model:reasoning, context %, and current tool in the header chips (no redundant 'running' text)", () => {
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

    expect(screen.getByText("claude-3-7-sonnet:high")).toBeTruthy();
    expect(screen.getByText("8%")).toBeTruthy();
    expect(screen.getByText("read")).toBeTruthy();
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

    // Shows calculated 3% context window for Gemini (1M context) and cost in the header chips
    expect(screen.getByText("3%")).toBeTruthy();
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
    // 250k of 1M = 25%.
    expect(screen.getByText("25%")).toBeTruthy();
    // The old table would have said 64k → 391%; assert the ABSENCE of the name-table answer.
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

  it("renders the subagent final response directly as a regular chat message bubble", () => {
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

    expect(screen.queryByTestId("subagent-response-toggle")).toBeNull();
    expect(screen.queryByText("Done")).toBeNull();
    const body = screen.getByTestId("subagent-final-message");
    expect(body.className).toContain("rounded-[20px]");
    expect(body.className).toContain("bg-composer");
    expect(body.className).toContain("px-4");
    expect(body.className).toContain("py-2.5");
    expect(body.querySelector("h2")?.textContent).toBe("Findings");
    expect(body.querySelector("strong")?.textContent).toBe("AGENTS.md");
    expect(body.textContent).toContain("has 414 lines (28,057 bytes).");
  });

  it("renders bottom-left Copy + relative timestamp below the bubble-free subagent row", async () => {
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

    const actions = screen.getByTestId("message-actions");
    expect(screen.queryByTestId("subagent-card-bubble")).toBeNull();
    expect(actions.parentElement?.querySelector('[data-testid="subagent-card-bubble"]')).toBeNull();
    const actionTokens = actions.className.split(/\s+/);
    expect(actionTokens).toContain("self-start");
    expect(actionTokens).toContain("pl-3");

    const timestamp = screen.getByTestId("message-timestamp");
    expect(timestamp.textContent).toBe(relativeTimeFromInstant(sentAt));
    expect(timestamp.getAttribute("title")).toBe(absoluteTimeFromInstant(sentAt));
    const openTranscript = screen.getByRole("button", { name: "Open explore transcript" });
    expect(actions.contains(openTranscript)).toBe(true);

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
    expect(
      screen.getByRole("button", { name: "Open coder transcript" }),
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
      screen.getByRole("button", { name: "Open coder transcript" }),
    ).toBeTruthy();

    // Still collapsible manually via the header toggle.
    fireEvent.click(screen.getAllByRole("button")[0]);
    expect(
      screen.queryByRole("button", { name: "Open coder transcript" }),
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

    expect(screen.getByText("subagent")).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Open subagent transcript" }),
    ).toBeTruthy();
  });

  it("renders live tool steps from the subagent's session transcript via WorkStepBody", () => {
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
            startedAt: Date.now() - 3000,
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

    // Header shows tool + live duration; expanded Working-style flyout shows the ToolCallCard step.
    expect(screen.getByText("read")).toBeTruthy();
    expect(screen.getByText("3s")).toBeTruthy();
    const steps = screen.getByTestId("delegating-recent-steps");
    expect(steps.textContent).toContain("UserDao.java");
  });

  it("renders thinking steps from the subagent's session transcript via WorkStepBody", () => {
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

    const steps = screen.getByTestId("delegating-recent-steps");
    expect(steps.textContent).toContain("Thinking");
  });
});

/**
 * D3 — the two row derivations must agree.
 */
describe("SubagentDelegatingCard (D3: one row derivation, no drift)", () => {
  const METRICS = { inputTokens: 500, outputTokens: 400, cost: 0.02, durationMs: 5000 };

  const headerLine = () => {
    const header = screen.getByTestId("tool-call-toggle");
    return Array.from(header.querySelectorAll("span.text-foreground-subtlest"))
      .map((s) => s.textContent?.trim() ?? "")
      .filter((t) => t !== "" && t !== "·")
      .join("·");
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
    expect(headerLine()).toBe("coder·gemini-3.8-flash·0.1%·$0.02·5s");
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
    // IDENTICAL to the envelope-driven row above — one derivation, one answer.
    expect(headerLine()).toBe("coder·gemini-3.8-flash·0.1%·$0.02·5s");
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
    expect(screen.getByText("reviewr")).toBeTruthy();
    // Click-to-open survives.
    expect(
      screen.getByRole("button", { name: "Open reviewr transcript" }),
    ).toBeTruthy();
    // The child is still running, not failed — a miss never fails a dispatch.
    expect(screen.getByText("Delegating").className).toContain("animated-gradient-text");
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

  const headerLine = () => {
    const header = screen.getByTestId("tool-call-toggle");
    return Array.from(header.querySelectorAll("span.text-foreground-subtlest"))
      .map((s) => s.textContent?.trim() ?? "")
      .filter((t) => t !== "" && t !== "·")
      .join("·");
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
  };

  beforeEach(() => {
    for (const id of Object.keys(useSubagents.getState().entries)) {
      useSubagents.getState().dismiss(id);
    }
    useInteractive.setState({ cost: {} });
  });

  it("renders $0.00 for a real-zero child's metrics", () => {
    closedChild("cost-zero", { ...METRICS, cost: 0 });
    expect(headerLine()).toBe("coder·gemini-3.8-flash·0.1%·$0.00·5s");
  });

  it("renders no cost segment for a never-priced child", () => {
    closedChild("cost-null", { ...METRICS, cost: null });
    const line = headerLine();
    expect(line).not.toContain("$");
    expect(line).toBe("coder·gemini-3.8-flash·0.1%·5s");
  });

  it("the live entry null does not fall through to the closed metrics", () => {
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
    useInteractive.getState().applyCost(childId, { costUsd: null });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "run tests" }}
        sessionId="main1"
      />,
    );

    const line = headerLine();
    expect(line).not.toContain("$0.02");
    expect(line).not.toContain("$");
  });
});

/**
 * The default `open` state is the contract every `expandCard()` call above
 * depends on.
 */
describe("SubagentDelegatingCard (the collapsed-by-default contract)", () => {
  it("ships COLLAPSED: the body mounts only after the header is clicked", () => {
    useSubagents.getState().addSession(
      entry({ sessionId: "sub1", agentName: "reviewer", task: "review the diff" }),
    );
    const { container } = render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "review the diff" }}
        sessionId="main1"
      />,
    );

    expect(container.querySelector('[data-delegating-flyout=""]')).toBeNull();
    expect(screen.queryByRole("button", { name: "Open reviewer transcript" })).toBeNull();
    expect(screen.queryByText("No subagents yet.")).toBeNull();

    expandCard();

    expect(container.querySelector('[data-delegating-flyout=""]')).not.toBeNull();
    expect(screen.getByRole("button", { name: "Open reviewer transcript" })).toBeTruthy();
  });
});
