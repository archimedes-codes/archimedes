import type { Message } from "./sessionTypes";

export type ToolCallMessage = Extract<Message, { kind: "tool-call" }>;

export type RenderUnit =
  | { kind: "single"; message: Message }
  | { kind: "changes-group"; messages: ToolCallMessage[] }
  | { kind: "tool-group"; messages: ToolCallMessage[] };

const CHANGE_TOOLS = new Set(["write", "edit"]);
const UNGROUPED_TOOLS = new Set(["subagent", "codemode", "ask"]);

type GroupKind = "changes-group" | "tool-group";

function groupKindOf(m: Message): GroupKind | null {
  if (m.kind !== "tool-call") return null;
  if (CHANGE_TOOLS.has(m.title)) return "changes-group";
  if (UNGROUPED_TOOLS.has(m.title)) return null;
  return "tool-group";
}

/**
 * Fold maximal runs of ≥2 CONSECUTIVE tool calls into collapsible group units:
 * - `write`/`edit` runs → `changes-group` (`ChangesGroupCard`)
 * - all other non-special tool calls (`bash`, `read`, `grep`, …) → `tool-group`
 *   (`WorkingGroupCard`)
 *
 * Special tools (`subagent`, `codemode`, `ask`), single tool calls, and any
 * non-tool messages (`agent-text`, `agent-thought`, `user`, `diff`) pass
 * through as `single` units and break adjacent runs. Pure — re-derived per
 * render, so live streaming and reloads are consistent.
 */
export function groupConsecutiveFileWrites(messages: Message[]): RenderUnit[] {
  const units: RenderUnit[] = [];
  let runKind: GroupKind | null = null;
  let run: ToolCallMessage[] = [];
  const flush = () => {
    if (runKind && run.length >= 2) {
      units.push({ kind: runKind, messages: run });
    } else {
      for (const m of run) units.push({ kind: "single", message: m });
    }
    runKind = null;
    run = [];
  };
  for (const m of messages) {
    const kind = groupKindOf(m);
    if (kind !== null && m.kind === "tool-call") {
      if (runKind !== kind) {
        flush();
        runKind = kind;
      }
      run.push(m);
    } else {
      flush();
      units.push({ kind: "single", message: m });
    }
  }
  flush();
  return units;
}
