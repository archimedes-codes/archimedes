import { describe, expect, it } from "vitest";
import {
  estimateTokensFromMessages,
  extractTargetInfo,
  FAILURE_LABELS,
  getActivityDisplay,
  currentToolTitle,
  unmatchedAgentTooltip,
  type ActivityRow,
} from "./subagentActivity";
import type { Message, ToolCallUiStatus } from "../lib/sessionTypes";
import { makeMessage } from "../test/fixtures";

/**
 * The four pure derivations that lived inline in `SubagentDelegatingCard.tsx`.
 * They had NEVER been unit-tested — the only guard was the component render
 * test, which reaches them through the DOM and therefore only ever exercised
 * the arms a rendered row happens to hit. These tests pin the functions
 * directly, at the same time the code MOVES (Task A2) — every expectation below
 * was read off the moved source, and `SubagentDelegatingCard.test.tsx` stays the
 * behaviour-preservation guard for the render path.
 */

const user = (text: string, at = 0) => makeMessage("user", { text, at });
const agentText = (text: string, at = 0) =>
  makeMessage("agent-text", { text, at });
const agentThought = (text: string, at = 0) =>
  makeMessage("agent-thought", { text, at });
const toolCall = (
  title: string,
  status: ToolCallUiStatus,
  rawInput?: unknown,
  at = 0,
) => makeMessage("tool-call", { id: `t-${title}`, title, status, rawInput, at });
const diff = (patch: string, at = 0) => makeMessage("diff", { path: "a.ts", patch, at });

describe("extractTargetInfo (the subagent tool call's task / session targets)", () => {
  it("reads a TASK LIST from rawInput.tasks, keeping the string and object forms", () => {
    const info = extractTargetInfo(
      {
        tasks: [
          "review the diff",
          { task: "write the tests", agent: "tester", model: "claude:high", thinking: "high" },
          { note: "no task field — skipped" },
          "",
        ],
      },
      undefined,
    );
    expect(info.targetTasks).toEqual(["review the diff", "write the tests"]);
    expect(info.inputItems).toEqual([
      { task: "review the diff" },
      { task: "write the tests", agent: "tester", model: "claude:high", thinking: "high" },
    ]);
    expect(info.targetSessionIds).toEqual([]);
    expect(info.progressList).toEqual([]);
    expect(info.resultsList).toEqual([]);
    expect(info.details).toBeUndefined();
  });

  it("reads a SINGLE task from rawInput.task, carrying agent / model / thinking", () => {
    const info = extractTargetInfo(
      { task: "review the diff", agent: "reviewer", model: "claude:high", thinking: "low" },
      undefined,
    );
    expect(info.targetTasks).toEqual(["review the diff"]);
    expect(info.inputItems).toEqual([
      { task: "review the diff", agent: "reviewer", model: "claude:high", thinking: "low" },
    ]);
  });

  it("ignores a non-string task / agent / model / thinking instead of coercing them", () => {
    const info = extractTargetInfo({ task: 42 }, undefined);
    expect(info.targetTasks).toEqual([]);
    expect(info.inputItems).toEqual([]);
  });

  it("tolerates UNPARSEABLE input (a string, null, undefined) with empty collections", () => {
    for (const rawInput of ["not json", null, undefined, 7, []]) {
      const info = extractTargetInfo(rawInput, undefined);
      expect(info.targetTasks).toEqual([]);
      expect(info.targetSessionIds).toEqual([]);
      expect(info.inputItems).toEqual([]);
      expect(info.progressList).toEqual([]);
      expect(info.resultsList).toEqual([]);
      expect(info.details).toBeUndefined();
    }
  });

  it("harvests tasks + child session ids from the rawOutput details envelope", () => {
    const info = extractTargetInfo(
      { task: "review the diff" },
      {
        details: {
          progress: [{ task: "review the diff", status: "running" }, { task: "check the build" }],
          results: [
            { task: "review the diff", childSessionId: "sub1" },
            { childSessionId: "sub2" },
            { task: "", childSessionId: "" },
          ],
        },
      },
    );
    // Set-deduped: the single-task input and the progress row name the SAME task.
    expect(info.targetTasks).toEqual(["review the diff", "check the build"]);
    expect(info.targetSessionIds).toEqual(["sub1", "sub2"]);
    expect(info.progressList).toHaveLength(2);
    expect(info.resultsList).toHaveLength(3);
    expect(info.details).toBeTruthy();
  });

  it("falls back to empty lists when details.progress / results are not arrays", () => {
    const info = extractTargetInfo({}, { details: { progress: "nope", results: 5 } });
    expect(info.progressList).toEqual([]);
    expect(info.resultsList).toEqual([]);
  });
});

describe("estimateTokensFromMessages (the char/4 transcript estimate)", () => {
  it("is 0 for an empty transcript", () => {
    expect(estimateTokensFromMessages([])).toBe(0);
  });

  it("counts user / agent-text / agent-thought text and rounds the total by 4", () => {
    // 4 + 12 + 4 = 20 chars → 5
    expect(estimateTokensFromMessages([user("abcd"), agentText("hello world!"), agentThought("deep")])).toBe(5);
  });

  it("counts a tool call's rawInput and rawOutput (string or JSON-stringified object)", () => {
    // rawInput object {"a":1} → 7 chars; rawOutput string "12345" → 5 chars → 12/4 = 3
    expect(
      estimateTokensFromMessages([
        {
          kind: "tool-call",
          id: "t1",
          title: "bash",
          status: "completed",
          rawInput: { a: 1 },
          rawOutput: "12345",
          at: 0,
        },
      ]),
    ).toBe(3);
    // The string form measures the same 12 chars.
    expect(
      estimateTokensFromMessages([
        {
          kind: "tool-call",
          id: "t1",
          title: "bash",
          status: "completed",
          rawInput: '{"a":1}',
          rawOutput: "12345",
          at: 0,
        },
      ]),
    ).toBe(3);
  });

  it("counts a diff's patch and ignores a tool call with no payload", () => {
    expect(estimateTokensFromMessages([diff("12345678")])).toBe(2);
    expect(
      estimateTokensFromMessages([
        { kind: "tool-call", id: "t1", title: "bash", status: "pending", at: 0 },
      ]),
    ).toBe(0);
  });
});

describe("FAILURE_LABELS (the ADR 0055 short reason line)", () => {
  it("has exactly the four Rust enum values, with the blessed strings", () => {
    expect(FAILURE_LABELS).toEqual({
      unresponsive: "Unresponsive — no output for a long period",
      crashed: "Crashed",
      cancelled: "Cancelled",
      other: "Failed",
    });
  });
});

describe("getActivityDisplay (line 3 of a subagent row)", () => {
  it("renders the label for every SubagentFailureReason, and NEVER the error prose", () => {
    const prose = "subagent worker exited unexpectedly (code 137)";
    for (const [reason, label] of Object.entries(FAILURE_LABELS)) {
      const info = getActivityDisplay(
        {
          status: "failed",
          reason: reason as keyof typeof FAILURE_LABELS,
          error: prose,
        },
        undefined,
        0,
      );
      expect(info).toEqual({ glyph: "✗", text: label, colorClass: "text-destructive" });
    }
  });

  it("lets `reason` WIN over `error` when both exist (code over prose)", () => {
    const info = getActivityDisplay(
      { status: "failed", reason: "crashed", error: "unresponsive" },
      undefined,
      0,
    );
    expect(info?.text).toBe("Crashed");
  });

  it("falls back to `error` when there is no reason (a pre-`reason` payload)", () => {
    const info = getActivityDisplay(
      { status: "failed", error: "unresponsive" },
      undefined,
      0,
    );
    expect(info).toEqual({
      glyph: "✗",
      text: "unresponsive",
      colorClass: "text-destructive",
    });
  });

  it("falls through to Failed when a failed row carries neither reason nor error", () => {
    const info = getActivityDisplay({ status: "failed" }, undefined, 0);
    expect(info).toEqual({ glyph: "✗", text: "Failed", colorClass: "text-destructive" });
  });

  it("displays the final message for a completed row (result.finalOutput → last agent-text → finalMessage → Done fallback)", () => {
    expect(
      getActivityDisplay(
        { status: "completed", result: { exitCode: 0, finalOutput: "All 414 lines verified." } },
        undefined,
        0,
      ),
    ).toEqual({
      text: "All 414 lines verified.",
      colorClass: "text-foreground-subtle",
      isFinalMessage: true,
    });
    expect(
      getActivityDisplay(
        { status: "completed" },
        [agentText("Initial scan"), agentText("AGENTS.md has 414 lines.")],
        0,
      ),
    ).toEqual({
      text: "AGENTS.md has 414 lines.",
      colorClass: "text-foreground-subtle",
      isFinalMessage: true,
    });
    expect(
      getActivityDisplay(
        { status: "completed", finalMessage: "Only one AGENTS.md exists." },
        undefined,
        0,
      ),
    ).toEqual({
      text: "Only one AGENTS.md exists.",
      colorClass: "text-foreground-subtle",
      isFinalMessage: true,
    });
    expect(
      getActivityDisplay({ status: "completed" }, undefined, 0),
    ).toEqual({ glyph: "✓", text: "Done", colorClass: "text-success" });
  });

  it("shows the IN-FLIGHT tool call from the live transcript, with its elapsed duration", () => {
    const info = getActivityDisplay(
      { status: "running" },
      [toolCall("bash", "pending", { command: "ls -la" }, 1000)],
      6000,
    );
    expect(info).toEqual({
      glyph: "▸",
      text: "bash: ls -la",
      duration: " · 5s",
      colorClass: "text-foreground-subtle",
    });
  });

  it("wins the in-flight tool over a LATER announced-but-unexecuted tool", () => {
    // THE PROTOCOL, which is what makes the FIRST open row the right one. A
    // batch's announces ALL arrive during streaming (`turn.rs` emits
    // `toolcall_end` for every `ProviderEvent::ToolCall`), and only afterwards
    // does `run_tool_batch` execute them ONE AT A TIME. So while `bash` runs the
    // transcript reads `bash` open + `edit` open, and `bash` — the EARLIEST open
    // row — is the one actually executing. Picking the newest here would name
    // the tool that has not started yet.
    const info = getActivityDisplay(
      { status: "running" },
      [
        toolCall("bash", "pending", { command: "ls" }, 1000),
        toolCall("edit", "pending", { path: "src/a.ts" }, 1000),
      ],
      6000,
    );
    expect(info?.text).toBe("bash: ls");
  });

  it("does NOT let an ORPHANED open tool row pin the line once the child moved on", () => {
    // The bug this replaces the old "wins the in-flight tool over a LATER
    // message" pin with. A row is announced when the model finishes NAMING the
    // call, and leaves `pending` only when a `tool_call_update` settles it.
    // Nothing settles it when an attempt is abandoned without the close loop
    // (`settle_error` / `settle_cancelled` emit only `turn_end` +
    // `agent_settled`), when the attempt is retracted, or when the settle frame
    // is dropped by the pump's `Lagged` arm — so the row stays `pending`
    // FOREVER while the child keeps working.
    //
    // That row is the FIRST open row, so a plain `find()` reports it on every
    // render — and reports its age, which grows without bound. The card
    // re-renders once a second, so the user watches the text freeze on
    // `bash: cargo test` at a climbing ` · 1m28s` while the tool count and the
    // cost keep moving: the symptom this fix exists to end.
    //
    // THE DISCRIMINATOR is position, and the protocol makes it sound: nothing
    // can be produced while a tool executes — the rows AFTER a genuinely
    // running tool are only ever its own batch-mates, announced and waiting. So
    // any LATER settled row (or text/thought/diff) is evidence that this open
    // row was abandoned rather than started.
    const orphanThenRealWork = [
      toolCall("bash", "pending", { command: "cargo test" }, 1000),
      toolCall("read", "completed", { path: "src/router.rs" }, 2000),
      agentText("the router forwards the frame verbatim", 3000),
    ];
    const info = getActivityDisplay({ status: "running" }, orphanThenRealWork, 90_000);
    expect(info).toEqual({
      glyph: "▸",
      text: "the router forwards the frame verbatim",
      colorClass: "text-foreground-subtlest",
    });
    // The frozen duration goes with the frozen text — nothing renders `1m29s`.
    expect(info?.duration).toBeUndefined();
  });

  it("treats a later FAILED row as evidence too (a settled failure is not an open row)", () => {
    const info = getActivityDisplay(
      { status: "running" },
      [
        toolCall("bash", "pending", { command: "cargo test" }, 1000),
        toolCall("read", "failed", { path: "missing.ts" }, 2000),
      ],
      90_000,
    );
    expect(info).toEqual({
      glyph: "✗",
      text: "read: missing.ts",
      colorClass: "text-destructive",
    });
  });

  it("still reports the open row when the ONLY later rows are announced-and-waiting", () => {
    // The complement of the orphan case, and the reason this is not simply
    // "ignore open rows": a batch mid-execution has nothing but open rows after
    // the executing one, so the open row must keep winning there.
    const info = getActivityDisplay(
      { status: "running" },
      [
        toolCall("bash", "pending", { command: "cargo test" }, 1000),
        toolCall("edit", "pending", { path: "src/a.ts" }, 1000),
        toolCall("read", "pending", { path: "src/b.ts" }, 1000),
      ],
      6000,
    );
    expect(info).toEqual({
      glyph: "▸",
      text: "bash: cargo test",
      duration: " · 5s",
      colorClass: "text-foreground-subtle",
    });
  });

  it("reports the NEWEST open row once the earlier one settles (execution moved on)", () => {
    // `bash` ran and closed; `edit` is the batch's remaining call and is the one
    // executing now. The first-open rule lands on it for free — pinned so a
    // "skip only the first row" shortcut cannot pass the case above and fail
    // this one.
    const info = getActivityDisplay(
      { status: "running" },
      [
        toolCall("bash", "completed", { command: "cargo test" }, 1000),
        toolCall("edit", "pending", { path: "src/a.ts" }, 2000),
      ],
      7000,
    );
    expect(info).toEqual({
      glyph: "▸",
      text: "edit: src/a.ts",
      duration: " · 5s",
      colorClass: "text-foreground-subtle",
    });
  });

  it("has NO duration segment when the in-flight tool carries no stamp", () => {
    const info = getActivityDisplay(
      { status: "running" },
      [toolCall("bash", "pending", { command: "ls" }, 0)],
      6000,
    );
    expect(info?.duration).toBe("");
  });

  it("shows the LAST transcript message when nothing is in flight", () => {
    expect(
      getActivityDisplay({ status: "running" }, [agentText("first"), toolCall("read", "completed", { path: "src/a.ts" })], 0),
    ).toEqual({
      glyph: "✓",
      text: "read: src/a.ts",
      colorClass: "text-foreground-subtle",
    });
    expect(
      getActivityDisplay({ status: "running" }, [toolCall("read", "failed", { path: "src/a.ts" })], 0),
    ).toEqual({
      glyph: "✗",
      text: "read: src/a.ts",
      colorClass: "text-destructive",
    });
    expect(
      getActivityDisplay({ status: "running" }, [agentThought("one\n  \ntwo")], 0),
    ).toEqual({
      glyph: "▸",
      text: "[thinking] two",
      colorClass: "text-foreground-subtlest",
    });
    expect(getActivityDisplay({ status: "running" }, [agentText("one\ntwo")], 0)).toEqual({
      glyph: "▸",
      text: "two",
      colorClass: "text-foreground-subtlest",
    });
  });

  it("ignores a transcript whose last message has only blank lines and falls through", () => {
    const info = getActivityDisplay({ status: "running" }, [agentThought("  \n \n")], 0);
    expect(info).toEqual({
      glyph: "▸",
      text: "Starting...",
      colorClass: "text-foreground-subtlest",
    });
  });

  it("reads the CURRENT tool from the details progress envelope, with args + elapsed", () => {
    const info = getActivityDisplay(
      { status: "running", progress: { currentTool: "bash", currentToolArgs: "ls -la", currentToolStartedAt: 1000 } },
      undefined,
      6000,
    );
    expect(info).toEqual({
      glyph: "▸",
      text: "bash: ls -la",
      duration: " · 5s",
      colorClass: "text-foreground-subtle",
    });
  });

  it("reads the LAST progress tool call, string or object form", () => {
    expect(
      getActivityDisplay({ status: "running", progress: { toolCalls: ["read src/a.ts"] } }, undefined, 0),
    ).toEqual({ glyph: "✓", text: "read src/a.ts", colorClass: "text-foreground-subtle" });
    expect(
      getActivityDisplay(
        { status: "running", progress: { toolCalls: [{ name: "bash", argsPreview: "ls" }, { name: "edit", error: true }] } },
        undefined,
        0,
      ),
    ).toEqual({ glyph: "✗", text: "edit", colorClass: "text-destructive" });
    // A tool call with no name still says "tool".
    expect(
      getActivityDisplay({ status: "running", progress: { toolCalls: [{}] } }, undefined, 0),
    ).toEqual({ glyph: "✓", text: "tool", colorClass: "text-foreground-subtle" });
  });

  it("reads the last progress output line (recentOutput, then output)", () => {
    expect(
      getActivityDisplay({ status: "running", progress: { recentOutput: ["a", "b"] } }, undefined, 0),
    ).toEqual({ glyph: "▸", text: "b", colorClass: "text-foreground-subtlest" });
    expect(
      getActivityDisplay({ status: "running", progress: { output: "one\n  \ntwo" } }, undefined, 0),
    ).toEqual({ glyph: "▸", text: "two", colorClass: "text-foreground-subtlest" });
  });

  it("reads a result: its error, its last finalOutput line, or its exit code", () => {
    expect(
      getActivityDisplay({ status: "running", result: { exitCode: 1, error: "boom" } }, undefined, 0),
    ).toEqual({ glyph: "✗", text: "boom", colorClass: "text-destructive" });
    expect(
      getActivityDisplay(
        { status: "running", result: { exitCode: 0, finalOutput: "one\ntwo" } },
        undefined,
        0,
      ),
    ).toEqual({ text: "two", colorClass: "text-foreground-subtle" });
    expect(
      getActivityDisplay({ status: "running", result: { exitCode: 0 } }, undefined, 0),
    ).toEqual({ glyph: "✓", text: "Done", colorClass: "text-success" });
    expect(
      getActivityDisplay({ status: "running", result: { exitCode: 2 } }, undefined, 0),
    ).toEqual({ glyph: "✗", text: "Failed", colorClass: "text-destructive" });
  });

  it("says Starting... for a running row with nothing to show", () => {
    const info = getActivityDisplay({ status: "running" }, undefined, 0);
    expect(info).toEqual({
      glyph: "▸",
      text: "Starting...",
      colorClass: "text-foreground-subtlest",
    });
  });

  it("returns undefined for a status the derivations do not know", () => {
    // The `undefined` arm is only reachable with a status outside the three the
    // type allows — a backend that ships a new state. Pinned so the fall-through
    // stays a silent no-render rather than becoming a wrong "Done".
    const row: ActivityRow = { status: "queued" as unknown as ActivityRow["status"] };
    expect(getActivityDisplay(row, undefined, 0)).toBeUndefined();
  });
});

/**
 * The child's CURRENT TOOL NAME, by name only — the collapsed header's read of
 * the same position-scan `getActivityDisplay`'s in-flight arm runs.
 *
 * The header needs a NAME and cannot get one from `getActivityDisplay`'s
 * `ActivityInfo`: there is no tool-name field on it, and `text` already carries
 * `` `${title}: ${summary}` `` with the clock as a SEPARATE `duration`. So the
 * name is read straight off the transcript, through the SAME scan — which is
 * what these tests pin. The last case is the load-bearing one: the two surfaces
 * are asserted against one transcript, so they cannot drift.
 */
describe("currentToolTitle", () => {
  // The file's fixture shape, with the title's args kept out of the row: this
  // helper reports a NAME and nothing else.
  const toolCall = (
    over: Partial<Extract<Message, { kind: "tool-call" }>>,
  ): Message => ({
    kind: "tool-call",
    id: "t1",
    title: "bash",
    status: "pending",
    at: 1_000,
    ...over,
  });

  it("returns the name of the earliest open row after the newest settled row", () => {
    expect(currentToolTitle([toolCall({ title: "bash" })])).toBe("bash");
    // A batch mid-execution: `run_tool_batch` runs the calls ONE AT A TIME, so
    // the EARLIEST open row is the executing one and the two batch-mates
    // announced behind it have not started.
    expect(
      currentToolTitle([
        toolCall({ title: "bash" }),
        toolCall({ id: "t2", title: "edit", at: 1_000 }),
        toolCall({ id: "t3", title: "read", at: 1_000 }),
      ]),
    ).toBe("bash");
    // Once the executing row settles, the next open row is the one running now.
    expect(
      currentToolTitle([
        toolCall({ title: "bash", status: "completed", at: 1_000 }),
        toolCall({ id: "t2", title: "edit", at: 2_000 }),
      ]),
    ).toBe("edit");
  });

  it("returns undefined when every row is settled (the child is thinking, not working)", () => {
    expect(
      currentToolTitle([
        toolCall({ title: "bash", status: "completed", at: 1_000 }),
        agentText("the router forwards the frame verbatim", 2_000),
        toolCall({ id: "t2", title: "read", status: "failed", at: 3_000 }),
      ]),
    ).toBeUndefined();
  });

  it("returns undefined for an empty or undefined transcript", () => {
    expect(currentToolTitle([])).toBeUndefined();
    expect(currentToolTitle(undefined)).toBeUndefined();
  });

  it("is SILENT when a settled row follows the open one (the orphan stops speaking)", () => {
    // THE SAME ARRANGEMENT the `getActivityDisplay` orphan test above uses: the
    // row is announced, the settle never arrives, and the child keeps working
    // behind it. Nothing is produced WHILE a tool executes, so a settled row
    // after an open one is proof the open row was abandoned — the header must
    // then say NOTHING rather than pin a tool the child left minutes ago.
    const orphanThenRealWork = [
      toolCall({ title: "bash", rawInput: { command: "cargo test" }, at: 1_000 }),
      toolCall({ id: "t2", title: "read", status: "completed", rawInput: { path: "src/router.rs" }, at: 2_000 }),
      agentText("the router forwards the frame verbatim", 3_000),
    ];
    expect(currentToolTitle(orphanThenRealWork)).toBeUndefined();
    // A settled FAILURE is settled too — the position rule reads status, not
    // outcome.
    expect(
      currentToolTitle([
        toolCall({ title: "bash", rawInput: { command: "cargo test" }, at: 1_000 }),
        toolCall({ id: "t2", title: "read", status: "failed", rawInput: { path: "missing.ts" }, at: 2_000 }),
      ]),
    ).toBeUndefined();
  });

  it("agrees with getActivityDisplay's in-flight arm on the same transcript", () => {
    // ONE transcript, TWO surfaces. The name is the activity line's own
    // `title`, so what the collapsed header renders is what the expanded line
    // already said it was doing. `90_000` matches the orphan test's clock — 89s
    // after the row's stamp is exactly the orphan the position-scan refuses.
    const msgs = [
      toolCall({ title: "bash", rawInput: { command: "cargo test" }, at: 1_000 }),
      toolCall({ id: "t2", title: "edit", rawInput: { path: "src/a.ts" }, at: 1_000 }),
    ];
    expect(currentToolTitle(msgs)).toBe("bash");
    expect(getActivityDisplay({ status: "running" }, msgs, 90_000)?.text).toBe("bash: cargo test");

    // And on the ORPHAN: the line falls through to the child's real latest
    // action, so the header's silence and the line's answer are the same claim.
    const orphanThenRealWork = [
      toolCall({ title: "bash", rawInput: { command: "cargo test" }, at: 1_000 }),
      toolCall({ id: "t2", title: "read", status: "completed", rawInput: { path: "src/router.rs" }, at: 2_000 }),
      agentText("the router forwards the frame verbatim", 3_000),
    ];
    expect(currentToolTitle(orphanThenRealWork)).toBeUndefined();
    expect(getActivityDisplay({ status: "running" }, orphanThenRealWork, 90_000)?.text).toBe(
      "the router forwards the frame verbatim",
    );
  });
});

/**
 * (issue #47, review E3) The resolve-miss tooltip's ONE owner.
 *
 * The directory row (`SubagentDelegatingCard`) and the transcript sheet
 * (`SubagentDetailHost`) both carry this sentence on a `MutedCaption`, and for
 * one period the two carried it as two verbatim 160-char literals — the shape
 * that drifts the first time someone rewords one of them. This module owns it
 * for the same reason `FAILURE_LABELS` does: it is UI COPY derived from a store
 * field, shared by more than one surface, and nothing else in the tree would
 * notice a divergence.
 *
 * The literal below is the sentence a reader sees in the tooltip, written out in
 * full so the pin is legible; the equality assertion is what makes it a pin
 * rather than a second copy that can drift.
 */
describe("unmatchedAgentTooltip (the resolve-miss sentence, one owner)", () => {
  it("spells the sentence for a name that matched no Agent definition", () => {
    expect(unmatchedAgentTooltip("reviewr")).toBe(
      'No Agent definition named "reviewr" — this child loaded no persona, ' +
        "no tool allowlist and no model override, and ran the parent's config instead.",
    );
  });

  it("interpolates the name VERBATIM (no case fold, no trim, no quoting tricks)", () => {
    // The name is the model's own claim about a definition, and the marker's
    // whole job is to quote it back so the typo is visible: `"Reviewr"` must
    // render with its capital, and a name carrying a quote must not be
    // silently mangled (the tooltip is a plain string attribute).
    expect(unmatchedAgentTooltip("Reviewr")).toContain('"Reviewr"');
    expect(unmatchedAgentTooltip('we"ird')).toContain('"we"ird"');
    expect(unmatchedAgentTooltip(" spaced ")).toContain('" spaced "');
  });

  it("names what the child actually lost, and never reads as a failure", () => {
    // The three losses the sentence owes the user (persona / tool allowlist /
    // model override) plus the reassurance that the child RAN with the parent's
    // config — ADR 0020 says an unmatched name is a config-less dispatch, not
    // an error, so the copy may not use a failure word. MUTATION-CHECKED: drop
    // any of the three, or say "failed", and this reddens.
    const text = unmatchedAgentTooltip("reviewr");
    for (const clause of ["no persona", "no tool allowlist", "no model override"]) {
      expect(text).toContain(clause);
    }
    expect(text).toContain("ran the parent's config instead");
    expect(text.toLowerCase()).not.toContain("fail");
    expect(text.toLowerCase()).not.toContain("error");
  });
});
