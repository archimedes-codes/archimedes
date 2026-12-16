import type { Message } from "./sessionTypes";

export type ToolCallMessage = Extract<Message, { kind: "tool-call" }>;
export type ThoughtMessage = Extract<Message, { kind: "agent-thought" }>;
export type WorkStepMessage = ToolCallMessage | ThoughtMessage;

export type RenderUnit =
  | { kind: "single"; message: Message }
  | { kind: "changes-group"; messages: ToolCallMessage[] }
  | { kind: "tool-group"; messages: WorkStepMessage[] };

const CHANGE_TOOLS = new Set(["write", "edit"]);
/// The tools that stay a `single` unit and END a run.
///
/// Each earns its place, and the reason is structural rather than stylistic:
/// - `subagent` owns a transcript view (`SubagentTranscript` passes `flat`, the
///   ONE place in the app that opts out of collapsing), so folding it into the
///   main chat's group would hide the only place its tool calls are visible.
/// - `ask` blocks on a human and renders `AskQuestionCard`, so it has to stay
///   addressable in place.
///
/// `codemode` is NOT here. It was swept in with these two when grouping landed
/// (#256), but it has neither property: it is a plain tool call whose output is
/// the payload, and the transcript already gives it `isStreaming` while it runs
/// (`TranscriptUnitList`'s `isStreaming` arm names it explicitly). Grouping it is
/// what makes an MCP-heavy turn legible — a script that searches a server,
/// inspects a schema and calls several tools is ONE step, and the reason to reach
/// for codemode at all is that it collapses into a single `Working` row instead of
/// a run of identical rows.
const UNGROUPED_TOOLS = new Set(["subagent", "ask"]);

function isWorkMessage(m: Message): m is WorkStepMessage {
  if (m.kind === "agent-thought") return true;
  if (m.kind !== "tool-call") return false;
  return !UNGROUPED_TOOLS.has(m.title);
}

/**
 * Fold maximal runs of ≥2 CONSECUTIVE tool calls into collapsible group units:
 * - Pure `write`/`edit` runs (no other tool calls or thoughts) → `changes-group`
 *   (`ChangesGroupCard`).
 * - Any other run with ≥2 tool calls (including interleaved `agent-thought`,
 *   `write`, `edit`, `bash`, `read`, `grep`, …) → `tool-group` (`WorkingGroupCard`),
 *   summarizing step count, duration, and changed-file stats (`N files changed +A -R`)
 *   in one expandable block.
 *
 * Runs with fewer than 2 tool calls, the exempt tools (`subagent`, `ask` — see
 * `UNGROUPED_TOOLS` for why each earns its exemption and why `codemode` does
 * not), and non-work messages (`agent-text`, `user`, `diff`) pass through as
 * `single`.
 *
 * `flat` folds NOTHING: every work message leaves as its own `single` unit, in
 * source order, and neither collapsing branch runs. `SubagentTranscript` passes
 * it because that view is the ONLY place a subagent's tool calls are visible at
 * all — the router filters `is_subagent` rows out of `list_sessions` — so a
 * collapsed `Worked` / `Changes` row puts them one click away there and nowhere
 * else. The main chat's collapsing stays the default for every other surface.
 */
export function groupConsecutiveFileWrites(
  messages: Message[],
  flat?: boolean,
): RenderUnit[] {
  const units: RenderUnit[] = [];
  let run: WorkStepMessage[] = [];
  const flush = () => {
    if (run.length === 0) return;
    const tools = run.filter(
      (m): m is ToolCallMessage => m.kind === "tool-call",
    );
    if (tools.length >= 2 && !flat) {
      const allChanges =
        run.length === tools.length &&
        tools.every((m) => CHANGE_TOOLS.has(m.title));
      if (allChanges) {
        units.push({ kind: "changes-group", messages: tools });
      } else {
        units.push({ kind: "tool-group", messages: run });
      }
    } else {
      // `run`, NOT `tools`: `tools` drops every interleaved `agent-thought`,
      // and the whole point of the flat path is that the child's reasoning
      // reaches the view that exists to make it transparent.
      for (const m of run) units.push({ kind: "single", message: m });
    }
    run = [];
  };
  for (const m of messages) {
    if (isWorkMessage(m)) {
      run.push(m);
      continue;
    }
    // A standalone `diff` message (the ACP `ToolCallContent::Diff` channel
    // external harnesses like agy attach to their edit calls) is NOT a work
    // step, NOT a run-breaker, and NOT a row: it is the SAME change the
    // tool-call row already carries. Skipping it WITHOUT flushing is the whole
    // fix for two complaints at once — flushing split one
    // thought+tools+edits stretch into two groups and left the thought outside
    // the collapsible `Working` card ("thinking doesn't collapse"), and
    // emitting it as a `single` rendered an always-expanded `DiffBlock` per
    // file ("automatically expands every single file it edits"). The diff is
    // one click away in the tool-call card's own body, and the turn's file
    // list lives in the collapsible `FileSummaryCard`. A REAL break
    // (agent-text, user) still flushes and emits, exactly as before.
    if (m.kind === "diff") continue;
    flush();
    units.push({ kind: "single", message: m });
  }
  flush();
  return units;
}
