import type { Message } from "./sessionTypes";

export type ToolCallMessage = Extract<Message, { kind: "tool-call" }>;
export type ThoughtMessage = Extract<Message, { kind: "agent-thought" }>;
export type WorkStepMessage = ToolCallMessage | ThoughtMessage;

export type RenderUnit =
  | { kind: "single"; message: Message }
  | { kind: "changes-group"; messages: ToolCallMessage[] }
  | { kind: "tool-group"; messages: WorkStepMessage[] };

const CHANGE_TOOLS = new Set(["write", "edit"]);
const UNGROUPED_TOOLS = new Set(["subagent", "codemode", "ask"]);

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
 * Runs with fewer than 2 tool calls, special tools (`subagent`, `codemode`, `ask`),
 * and non-work messages (`agent-text`, `user`, `diff`) pass through as `single`.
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
    } else {
      flush();
      units.push({ kind: "single", message: m });
    }
  }
  flush();
  return units;
}
