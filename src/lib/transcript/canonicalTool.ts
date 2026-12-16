import type { AcpSessionUpdate } from "../tauri";

/**
 * THE EXTERNAL-HARNESS TOOL VOCABULARY MAP.
 *
 * An ACP harness (agy / Antigravity today) does not speak the house tool
 * vocabulary. Its announce frames carry THREE things the native engine never
 * sends:
 *
 *  - `name` — the harness's OWN tool name (`run_command`, `read_file`,
 *    `edit_file`, `write_file`, `search_web`, `ask_question`, `update_steps`,
 *    `invoke_subagent`, `manage_task`, `send_message`, `manage_subagents`).
 *    Measured across every persisted agy frame: the `name` is present on 100%
 *    of them and absent on 100% of NATIVE frames, so its presence alone is a
 *    safe gate — a native row can never be mis-mapped.
 *  - `args` — the harness's raw arguments, in ITS casing (`Path`,
 *    `CommandLine`, `StartLine`/`EndLine`, `Content`, `Target`/`Replacement`).
 *    Measured identical to `rawInput` on every named frame; read as a fallback
 *    only.
 *  - a DISPLAY `title` (`File <path>`, `Run <tool>`, or the raw command), which
 *    matches none of the house tables.
 *
 * The house transcript keys everything off the tool's TITLE (`toolVerb`,
 * `toolIcon`, `summarizeToolCall`, `SHELL_TOOLS`, `CHANGE_TOOLS`,
 * `UNGROUPED_TOOLS`, `ToolCallCard`'s file/stat readers) and off the house
 * rawInput shape (`path` / `command` / `content` / `edits[]`). Without this map
 * an agy session renders as a column of wrench icons with raw display titles,
 * its edits carry no change stat, and its file chips are empty.
 *
 * `canonicalizeToolCall` rewrites a frame into that vocabulary. It is PURE and
 * TOTAL: an unmapped frame (no `name`, or a `name` this map does not know)
 * returns `undefined` and the caller keeps the frame EXACTLY as it was — which
 * is what makes it safe on native sessions, on the house-titled frames an
 * external harness can also emit, and on future harnesses whose tools predate
 * this map.
 *
 * The arg remappings are measured, not guessed (all from the persisted agy
 * corpus in `archimedes.db`):
 *  - `run_command`: `CommandLine` → `command` (the house `bash` shape).
 *  - `read_file`: `Path` → `path`; the inclusive 1-based `StartLine`/`EndLine`
 *    → the house 1-based `offset` + COUNT `limit` (`EndLine - StartLine + 1`),
 *    which is what `summarizeToolCall`'s read arm and `readLineRange` print.
 *  - `edit_file`: `Path` → `path`; the measured pair `Target` ⊆ oldText /
 *    `Replacement` ⊆ newText → one `edits[]` entry of `oldText`/`newText`
 *    (verified on four real frames: `Target` is always a substring of the
 *    frame's own diff `oldText`, `Replacement` of its `newText`). That is the
 *    exact shape `editChangeStat` and `resolveToolDiff` already read, so an
 *    agy edit gets a change stat and a synthesized patch like a native one.
 *  - `write_file`: `Path` → `path`, `Content` → `content` (the house `write`
 *    shape `resolveToolDiff` synthesizes an all-additions patch from).
 *  - `search_web`: its args are ALREADY the house `web_search` shape
 *    (`{ query }`, lowercase — measured), so only the title is rewritten.
 *  - `ask_question` / `update_steps`: args already carry the house shapes
 *    (`questions[]` / a steps list); only the titles are rewritten — to `ask`
 *    and to the house todo-board verb `manage_todo_list` (same semantics: a
 *    checklist of steps; `manage_todo_list`'s summary arm gained a `steps[]`
 *    read for it).
 *  - `invoke_subagent` / `manage_task` / `send_message` / `manage_subagents`:
 *    the title becomes the RAW NAME (replacing the `Run <tool>` display title)
 *    and `toolOutput.ts` houses those names with their own verb, icon and
 *    summary arm. `invoke_subagent` deliberately does NOT become `subagent`:
 *    the house `subagent` title dispatches to `SubagentDelegatingCard`, which
 *    tracks children through the subagents store — an external harness's
 *    delegate is not one, and that card would render its "No subagents yet."
 *    empty state over a delegate that DID run.
 */

/**
 * The structural minimum this map reads. Both `AcpSessionUpdate` tool-call
 * variants satisfy it once they carry `name`/`args`, and the hydrate path can
 * hand over a bare object read off a persisted payload without constructing a
 * full update.
 */
export interface ExternalToolFrame {
  name?: string;
  /** The frame's display title. Carried for fidelity with the wire (and for
   *  a caller that wants to keep it); the map never reads it. */
  title?: string;
  args?: unknown;
  rawInput?: unknown;
}

export interface CanonicalToolCall {
  /** The house title the transcript's tables key on. */
  title: string;
  /** The house-shaped input the transcript's readers consume. */
  rawInput: unknown;
}

function str(v: unknown): string | undefined {
  return typeof v === "string" && v !== "" ? v : undefined;
}

function num(v: unknown): number | undefined {
  return typeof v === "number" && Number.isFinite(v) ? v : undefined;
}

function asRecord(v: unknown): Record<string, unknown> | undefined {
  return typeof v === "object" && v !== null && !Array.isArray(v)
    ? (v as Record<string, unknown>)
    : undefined;
}

/**
 * Map an external-harness tool frame onto the house vocabulary, or `undefined`
 * when there is nothing to map (no `name`, or an unmapped one) — the caller
 * then keeps the frame untouched. `args` falls back to `rawInput` because the
 * two are measured identical on every named frame; the fallback only matters
 * for a frame that carries one without the other.
 */
export function canonicalizeToolCall(
  frame: ExternalToolFrame,
): CanonicalToolCall | undefined {
  const name = typeof frame.name === "string" ? frame.name : undefined;
  if (name === undefined) return undefined;
  const args = asRecord(frame.args) ?? asRecord(frame.rawInput) ?? {};
  switch (name) {
    case "run_command": {
      const command = str(args.CommandLine);
      return command === undefined ? undefined : { title: "bash", rawInput: { command } };
    }
    case "read_file": {
      const path = str(args.Path);
      if (path === undefined) return undefined;
      const start = num(args.StartLine);
      const end = num(args.EndLine);
      if (start !== undefined && end !== undefined && end >= start) {
        return { title: "read", rawInput: { path, offset: start, limit: end - start + 1 } };
      }
      return { title: "read", rawInput: { path } };
    }
    case "edit_file": {
      const path = str(args.Path);
      if (path === undefined) return undefined;
      const target = str(args.Target);
      const replacement = str(args.Replacement);
      if (target === undefined && replacement === undefined) {
        return { title: "edit", rawInput: { path } };
      }
      return {
        title: "edit",
        rawInput: {
          path,
          edits: [{ oldText: target ?? "", newText: replacement ?? "" }],
        },
      };
    }
    case "write_file": {
      const path = str(args.Path);
      if (path === undefined) return undefined;
      const content = typeof args.Content === "string" ? args.Content : undefined;
      return {
        title: "write",
        rawInput: content === undefined ? { path } : { path, content },
      };
    }
    case "search_web": {
      // Measured: agy's search_web args are already `{ query }` (lowercase),
      // the house `web_search` shape — only the title is rewritten.
      const query = str(args.query) ?? str(args.Query);
      return query === undefined ? undefined : { title: "web_search", rawInput: { query } };
    }
    case "ask_question":
      // Measured: args already carry the house `ask` shape (`questions[]` with
      // `question`/`options`), so the raw input rides through untouched.
      return { title: "ask", rawInput: frame.rawInput ?? args };
    case "update_steps":
      // The house todo-board verb — same semantics (a checklist of steps); its
      // summary arm reads `steps[]` for exactly this frame.
      return { title: "manage_todo_list", rawInput: frame.rawInput ?? args };
    case "invoke_subagent":
    case "manage_task":
    case "send_message":
    case "manage_subagents":
      // Housed by their RAW NAME (verb/icon/summary live in `toolOutput.ts`);
      // the display title (`Run <tool>`) is what gets replaced, so the tables
      // key on a stable handle instead of a per-harness string.
      return { title: name, rawInput: frame.rawInput ?? args };
    default:
      // An unknown external tool: leave the frame EXACTLY as it arrived. The
      // display title is at least human-readable, and inventing a handle for a
      // tool this map has never seen would be a guess.
      return undefined;
  }
}

/**
 * The tool-call variants of the wire union, narrowed to the frames this map
 * can be handed. The reducer passes the update straight through; the hydrate
 * path builds the same shape from a persisted payload.
 */
export type ToolCallWireFrame = Extract<
  AcpSessionUpdate,
  { sessionUpdate: "tool_call" | "tool_call_update" }
>;