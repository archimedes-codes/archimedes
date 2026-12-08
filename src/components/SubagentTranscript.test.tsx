import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { SubagentTranscript } from "./SubagentTranscript";
import { useSubagents } from "../store/subagents";
import { useInteractive } from "../store/interactive";
import { usePermissions } from "../store/permissions";
import { useSessions } from "../store/sessions";

// Mock the Tauri IPC layer; everything else (stores) is the real code.
vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    respondInteractiveRequest: vi.fn().mockResolvedValue(undefined),
    respondPermission: vi.fn().mockResolvedValue(undefined),
  };
});

const entry = {
  sessionId: "sub1",
  parentSessionId: "main1",
  agentName: "reviewer",
  task: "review the diff",
  status: "running" as const,
};

beforeEach(() => {
  for (const id of Object.keys(useSubagents.getState().entries)) {
    useSubagents.getState().dismiss(id);
  }
  useInteractive.getState().dismissSession("sub1");
  useInteractive.getState().dismissSession("sub2");
  useInteractive.getState().dismissSession("main1");
  usePermissions.getState().dismissSessionPrompts("sub1");
  usePermissions.getState().dismissSessionPrompts("sub2");
  usePermissions.getState().dismissSessionPrompts("main1");
  useSessions.setState({ messages: {} });
});

describe("SubagentTranscript (the read-only session transcript, expanded inline in the directory row)", () => {
  it("renders the agent-text stream (visible by default — the expansion IS the detail view, no auto-collapse)", () => {
    useSubagents.getState().addSession(entry);
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text: "hello from the subagent" },
    });
    render(<SubagentTranscript sessionId="sub1" />);
    expect(screen.getByText("hello from the subagent")).toBeTruthy();
  });

  it("keeps the stream visible when the session finishes (no auto-collapse — the expansion is the detail view)", () => {
    useSubagents.getState().addSession(entry);
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text: "hello from the subagent" },
    });
    render(<SubagentTranscript sessionId="sub1" />);
    expect(screen.getByText("hello from the subagent")).toBeTruthy();
    act(() => {
      useSubagents.getState().markClosed("sub1", "completed", undefined, {
        inputTokens: 0,
        outputTokens: 0,
        cost: 0,
        durationMs: 100,
      });
    });
    // The entry is read FROM THE STORE — the `act` re-rendered the
    // transcript with the closed entry: the stream stays visible (the
    // stream is ALWAYS visible — the expansion IS the detail view) and the
    // metrics line appears.
    expect(screen.getByText("hello from the subagent")).toBeTruthy();
    // The metrics line now goes through the SHARED `formatDuration` (the rule
    // every other surface uses), so 100 ms renders `0.1s` — not the raw
    // `100 ms` this pin used to assert. Intentional user-visible change.
    expect(screen.getByText(/0\.1s/)).toBeTruthy();
  });

  it("renders a closed entry's metrics line from useSubagents (surviving useInteractive.dismissSession)", () => {
    useSubagents.getState().addSession(entry);
    useSubagents.getState().markClosed("sub1", "completed", undefined, {
      inputTokens: 0,
      outputTokens: 0,
      cost: 0,
      durationMs: 1234,
    });
    render(<SubagentTranscript sessionId="sub1" />);
    // The metrics line (the status word lives in the DIRECTORY row — the
    // transcript's header was dropped: the row IS the header).
    // `formatDuration(1234)` → `1s`: the shared formatter's `ms >= 1000` path
    // floors to whole seconds, so the raw `1234 ms` this pin used to assert is
    // gone. Intentional user-visible change (and a zero cost no longer prints
    // `$0.00` — `formatCost(0)` → `""`).
    expect(screen.getByText(/1s/)).toBeTruthy();
    // What this pins: the metrics line reads the `subagent-closed` SNAPSHOT in
    // `useSubagents`, so it is immune to the interactive store dropping the id.
    // (`dismissSession` is NOT what drops it today — no `session-closed` ever
    // names a child id, so it never runs for one; `SubagentEntry.metrics`' doc
    // in `src/store/subagents.ts` says why. The call below pins the store
    // contract regardless: whatever clears a session's slice of
    // `useInteractive`, the metrics line does not read that slice.)
    act(() => {
      useInteractive.getState().dismissSession("sub1");
    });
    expect(screen.getByText(/1s/)).toBeTruthy();
  });

  it("renders nothing for a never-priced child's cost (issue #107)", () => {
    // `SubagentMetrics.cost` is `number | null`: `null` = "no call reported a
    // cost". The transcript coalesces it to `0`, which `formatCost` renders as
    // `""`, and the `.filter(Boolean)` swallows the empty segment — so a
    // never-priced child prints NO `$` and, critically, NO dangling ` · `.
    // This is the "never-priced does not print `$0.00`" end of the rule, seen
    // from the transcript side (the card owns the `$0.00`-for-a-real-zero end).
    useSubagents.getState().addSession(entry);
    useSubagents.getState().markClosed("sub1", "completed", undefined, {
      inputTokens: 10,
      outputTokens: 2,
      cost: null,
      durationMs: 1234,
    });
    render(<SubagentTranscript sessionId="sub1" />);
    const line = screen.getByText(/1s/).textContent ?? "";
    expect(line).toContain("1s");
    expect(line).not.toContain("$");
    // No dangling separator: the absent cost left the join with three segments.
    expect(line).toBe("10 in · 2 out · 1s");
  });

  it("renders a failed entry's error", () => {
    useSubagents.getState().addSession({ ...entry, status: "failed" });
    useSubagents.getState().markClosed("sub1", "failed", "boom");
    render(<SubagentTranscript sessionId="sub1" />);
    // The error text (the status word lives in the DIRECTORY row).
    expect(screen.getByText("boom")).toBeTruthy();
  });

  it("renders NEITHER an ask card NOR a permission prompt for a child holding both (the transcript renders no gate at all)", () => {
    useSubagents.getState().addSession(entry);
    useInteractive.getState().addRequest("sub1", {
      requestId: "r1",
      method: "ask",
      source: "main",
      params: {
        questions: [
          {
            id: "q1",
            question: "Which color?",
            options: [{ label: "Red" }, { label: "Blue" }],
          },
        ],
      },
    });
    act(() => {
      usePermissions.getState().addPrompt("sub1", "p1", {
        toolCall: { title: "Bash (apt install ripgrep)" },
        options: [{ optionId: "allow", name: "Allow" }],
      });
    });
    render(<SubagentTranscript sessionId="sub1" />);
    // NEGATIVE PIN: `SubagentTranscript` renders NO gate of any kind — a
    // child's gate has exactly ONE site, and it is never this component (the
    // active parent's `ask`/permission go inline in the PARENT's transcript,
    // everything else to `SubagentModals`). A second site would put two
    // answerable copies of one gate on screen, and a gate rendered HERE and in
    // the overlay is a gate whose answer can arrive twice.
    expect(screen.queryByText("Which color?")).toBeNull();
    expect(screen.queryByRole("button", { name: "Red" })).toBeNull();
    expect(screen.queryByText("Bash (apt install ripgrep)")).toBeNull();
    expect(screen.queryByRole("button", { name: "Allow" })).toBeNull();
  });

  it("renders thinking (streaming — expanded)", () => {
    useSubagents.getState().addSession(entry);
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "agent_thought_chunk",
      content: { type: "text", text: "pondering" },
      messageId: "m1",
    });
    render(<SubagentTranscript sessionId="sub1" />);
    expect(screen.getByText("Thinking")).toBeTruthy();
    expect(screen.getByText("pondering")).toBeTruthy();
  });

  it("renders thinking (completed — auto-collapsed, the main-chat treatment)", () => {
    useSubagents.getState().addSession({ ...entry, status: "completed" });
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "agent_thought_chunk",
      content: { type: "text", text: "done" },
      messageId: "m1",
    });
    render(<SubagentTranscript sessionId="sub1" />);
    // Completed reasoning auto-collapses (the SAME treatment as the main
    // chat column): the trigger is visible, the content is not.
    expect(screen.getByText("Thought")).toBeTruthy();
    expect(screen.queryByText("done")).toBeNull();
  });

  it("a run of tool calls renders one row per step, not one collapsed group row", () => {
    // The subagent detail view is the ONLY place a child's tool calls are
    // visible at all — the router filters `is_subagent` rows out of
    // `list_sessions` — so a collapsed `Worked` row hides them there and
    // nowhere else. `SubagentTranscript` therefore passes `flat`, and the
    // row count IS the assertion: 4 rows (three tool steps + the agent
    // text) rather than the 2 a group produces.
    //
    // The three frames carry DISTINCT `toolCallId`s on purpose: the reducer
    // keys a tool-call message by `id`, so two frames sharing one would
    // collapse into a single message and this test would pass for the wrong
    // reason. Row identity comes from `data-testid="message-row"` (emitted by
    // `TranscriptUnitRow`'s wrapper), not from a role/name query — see
    // `ToolCallCardHeader`'s doc, which is why `data-testid="tool-call-toggle"`
    // exists there at all.
    useSubagents.getState().addSession(entry);
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "tool_call",
      toolCallId: "tc1",
      title: "bash",
      status: "completed",
    });
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "tool_call",
      toolCallId: "tc2",
      title: "read",
      status: "completed",
    });
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "tool_call",
      toolCallId: "tc3",
      title: "grep",
      status: "completed",
    });
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text: "three steps done" },
    });
    const { container } = render(<SubagentTranscript sessionId="sub1" />);
    // No group header in either of its two states.
    expect(screen.queryByText("Worked")).toBeNull();
    expect(screen.queryByText("Working")).toBeNull();
    // Every step's verb is on screen instead (`VERBS`' completed forms,
    // `src/lib/toolOutput.ts`).
    expect(screen.getByText("Ran")).toBeTruthy();
    expect(screen.getByText("Read")).toBeTruthy();
    expect(screen.getByText("Searched")).toBeTruthy();
    // Three tool rows + the agent-text row.
    expect(
      container.querySelectorAll('[data-testid="message-row"]'),
    ).toHaveLength(4);
  });

  it("a write/edit run is not a Changes group here either", () => {
    // The SECOND of the two collapsing branches: gating only the
    // `changes-group` push would let this run fall through to `tool-group` —
    // still one collapsed row, so the view would still be hiding a step.
    useSubagents.getState().addSession(entry);
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "tool_call",
      toolCallId: "tc1",
      title: "write",
      status: "completed",
    });
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "tool_call",
      toolCallId: "tc2",
      title: "edit",
      status: "completed",
    });
    render(<SubagentTranscript sessionId="sub1" />);
    // `Changes` is `ChangesGroupCard`'s header verb.
    expect(screen.queryByText("Changes")).toBeNull();
    expect(screen.getByText("Wrote")).toBeTruthy();
    expect(screen.getByText("Edited")).toBeTruthy();
  });

  it("an interleaved thought survives as its own row", () => {
    // The flat path emits from `run`, NOT from `tools` (the
    // `run.filter` binding): `tools` drops every interleaved thought, which
    // would delete the child's reasoning from the very view this card exists
    // to make transparent. This test is the component-side proof.
    //
    // Seeded with a COMPLETED entry, exactly as the last test above does —
    // load-bearing, not cosmetic. With the `entry` const's `status:
    // "running"`, `inTurn` is true and the thought is the TRAILING unit, so
    // `TranscriptUnitRow` computes `isStreaming = inTurn && isLast &&
    // message.kind === "agent-thought"` and `Reasoning` takes its STREAMING
    // path: the trigger reads "Thinking" (its `getThinkingMessage`
    // fallback), so asserting "Thought" would fail for a reason that has
    // nothing to do with grouping.
    useSubagents.getState().addSession({ ...entry, status: "completed" });
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "tool_call",
      toolCallId: "tc1",
      title: "bash",
      status: "completed",
    });
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "agent_thought_chunk",
      content: { type: "text", text: "now I read the file" },
      messageId: "th1",
    });
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "tool_call",
      toolCallId: "tc2",
      title: "read",
      status: "completed",
    });
    const { container } = render(<SubagentTranscript sessionId="sub1" />);
    // Completed reasoning auto-collapses: the trigger is present, the body
    // is collapsed BY DESIGN, so its text is deliberately NOT asserted
    // visible.
    expect(screen.getAllByText("Thought")).toHaveLength(1);
    expect(screen.queryByText("now I read the file")).toBeNull();
    // Both tool steps are visible around it.
    expect(screen.getByText("Ran")).toBeTruthy();
    expect(screen.getByText("Read")).toBeTruthy();
    // THREE rows is the actual proof the thought is its OWN ROW: inside a
    // ≥2-tool run the whole run — thought included — is one `tool-group`,
    // i.e. one row, and the thought's existence is invisible from the DOM.
    expect(
      container.querySelectorAll('[data-testid="message-row"]'),
    ).toHaveLength(3);
  });

  it("two same-messageId thought chunks split by a tool call stay two separate rows", () => {
    // WHY THIS TEST EXISTS, AND WHAT IT DOES *NOT* COVER. The reducer, not the
    // renderer, is the subject. Both thought chunks below carry
    // `messageId: "th1"` on purpose; the question is whether they arrive as
    // ONE message or TWO. They must arrive as two: `appendToMessage`
    // (`src/lib/transcript/reducer.ts`) scans back over the message tail and
    // stops at the first AGENT row it meets, so the intervening `tc2` tool row
    // ends the scan and the second chunk cannot merge into the first thought.
    // Before this branch that run was one `tool-group` unit and the pair was
    // invisible in the DOM either way, so the split only became observable
    // once the flat path started emitting one row per work message.
    //
    // WHAT THE ASSERTIONS PROVE, and why the counts are not pulled out of the
    // air: FOUR frames were sent (a `tc1` tool call, TWO thought chunks, a
    // `tc2` tool call), so if the reducer had welded the two chunks into ONE
    // message there would be THREE rows and the row-count assertion below
    // would fail. Reaching four therefore proves BOTH halves — the flat path
    // emits one row per work message, AND two same-`messageId` thoughts are
    // not merged into one message. Two frames sharing one `toolCallId` would
    // NOT have survived either way: the reducer keys a tool call by `id` (see
    // the `tc1`/`tc2` note above), so `tc1`/`tc2` stay distinct for the same
    // reason.
    //
    // WHAT IT DELIBERATELY DOES NOT PROVE — and why the title used to claim
    // otherwise. Two rows handed one React key would produce the SAME two rows
    // and the SAME two `Thought` triggers, because neither assertion can see a
    // key: a duplicate-key collision is a `console.error` from React, and this
    // repo has no fail-on-console policy (`grep -rn
    // 'throwOnConsoleError\|onConsoleLog\|onConsoleError' vite.config.ts
    // src/test/setup.tsx package.json` finds nothing), so the warning does not
    // redden the suite. Measured, not assumed: stubbing `unitKeys`' suffix
    // branch to `return baseKey` reddens `src/lib/transcript/unitKeys.test.ts`
    // and leaves this file green at 12/12. So a dedupe REGRESSION WOULD PASS
    // HERE. The pure suffixing function is covered directly by
    // `src/lib/transcript/unitKeys.test.ts`, which is where a change to it
    // belongs; this test is the reducer half and is titled to that.
    //
    // See the test above for why the entry is seeded COMPLETED: a RUNNING
    // entry makes the TRAILING thought streaming, and its trigger reads
    // "Thinking" instead of "Thought".
    useSubagents.getState().addSession({ ...entry, status: "completed" });
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "tool_call",
      toolCallId: "tc1",
      title: "bash",
      status: "completed",
    });
    // BOTH chunks carry `messageId: "th1"` ON PURPOSE — that is the collision
    // under test. They are separated by a tool call, and the reducer's
    // `appendToMessage` stops scanning at the first AGENT row it meets, so it
    // appends to the trailing one rather than merging it.
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "agent_thought_chunk",
      content: { type: "text", text: "first thought" },
      messageId: "th1",
    });
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "tool_call",
      toolCallId: "tc2",
      title: "read",
      status: "completed",
    });
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "agent_thought_chunk",
      content: { type: "text", text: "second thought" },
      messageId: "th1",
    });
    const { container } = render(<SubagentTranscript sessionId="sub1" />);
    // ONE `Thought` trigger PER MESSAGE: `Reasoning`'s trigger renders a
    // single `Thought` node (its `· a few seconds` span is a SIBLING), so a
    // merged pair of messages would leave ONE trigger here.
    expect(screen.getAllByText("Thought")).toHaveLength(2);
    // The FOUR rows the comment above derives.
    expect(
      container.querySelectorAll('[data-testid="message-row"]'),
    ).toHaveLength(4);
  });
});
