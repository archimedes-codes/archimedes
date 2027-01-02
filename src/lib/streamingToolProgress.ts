import type { StreamingToolArgs } from "./sessionTypes";
import { editChangeStat } from "./toolOutput";

const SHELL_TOOLS = new Set(["bash", "powershell", "sudo_exec"]);
const LINE_COUNT_TOOLS = new Set(["write", "write_artifact", "codemode"]);
const INLINE_SUMMARY_TOOLS = new Set([
  "read",
  "grep",
  "find",
  "ls",
  "web_search",
  "specstream_search",
  "fetch_content",
  "get_search_content",
  "mcp",
  "ask",
  "subagent",
]);

const BYTE_FALLBACK_THRESHOLD = 200;

export function formatStreamingBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function countLines(s: string): number {
  return s === "" ? 0 : s.split("\n").length;
}

function formatLineCount(n: number): string {
  return `${n} line${n === 1 ? "" : "s"}`;
}

/**
 * Live change stat for `edit` calls: prefers `streamingArgs` counts while the
 * model is still streaming arguments, then falls back to `editChangeStat`
 * (`edits[]`) and finally native single-edit `old_text` / `new_text`.
 */
export function streamingEditStat(
  title: string,
  rawInput: unknown,
  streamingArgs?: StreamingToolArgs,
): { added: number; removed: number } | undefined {
  if (title !== "edit") return undefined;
  if (streamingArgs) {
    const added = streamingArgs.addedLines ?? 0;
    const removed = streamingArgs.removedLines ?? 0;
    if (added > 0 || removed > 0) return { added, removed };
  }
  const multi = editChangeStat(title, rawInput);
  if (multi) return multi;
  if (typeof rawInput !== "object" || rawInput === null) return undefined;
  const input = rawInput as Record<string, unknown>;
  const newText =
    typeof input.new_text === "string"
      ? input.new_text
      : typeof input.newText === "string"
        ? input.newText
        : undefined;
  const oldText =
    typeof input.old_text === "string"
      ? input.old_text
      : typeof input.oldText === "string"
        ? input.oldText
        : undefined;
  const added = newText !== undefined ? countLines(newText) : 0;
  const removed = oldText !== undefined ? countLines(oldText) : 0;
  if (added === 0 && removed === 0) return undefined;
  return { added, removed };
}

/**
 * Concise trailing progress label shown in the tool row header while tool
 * arguments are actively streaming from the model. Returns `undefined` once
 * streaming finishes (`streamingArgs === undefined`) or when another slot
 * already conveys the metric (`edit` uses `DiffCount`).
 */
export function streamingProgressLabel(
  title: string,
  rawInput: unknown,
  streamingArgs?: StreamingToolArgs,
): string | undefined {
  if (!streamingArgs) return undefined;
  if (title === "edit") return undefined;

  if (LINE_COUNT_TOOLS.has(title)) {
    if (streamingArgs.lines !== undefined && streamingArgs.lines > 0) {
      return formatLineCount(streamingArgs.lines);
    }
    return undefined;
  }

  if (SHELL_TOOLS.has(title)) {
    if (streamingArgs.lines !== undefined && streamingArgs.lines > 1) {
      return formatLineCount(streamingArgs.lines);
    }
    return undefined;
  }

  if (INLINE_SUMMARY_TOOLS.has(title)) {
    if (title === "subagent") {
      const input =
        typeof rawInput === "object" && rawInput !== null
          ? (rawInput as Record<string, unknown>)
          : undefined;
      const hasSummary =
        (typeof input?.task === "string" && input.task !== "") ||
        (Array.isArray(input?.tasks) && input.tasks.length > 0);
      if (!hasSummary && streamingArgs.bytes >= BYTE_FALLBACK_THRESHOLD) {
        return formatStreamingBytes(streamingArgs.bytes);
      }
    }
    return undefined;
  }

  if (streamingArgs.bytes >= BYTE_FALLBACK_THRESHOLD) {
    return formatStreamingBytes(streamingArgs.bytes);
  }
  return undefined;
}

/**
 * Live text preview for the expanded body of a tool card while its arguments
 * are still streaming (for tools whose body is not already rendered by
 * `DiffBlock` or `ScriptBlock`).
 */
export function streamingPreviewText(
  title: string,
  rawInput: unknown,
  streamingArgs?: StreamingToolArgs,
): { text: string } | undefined {
  if (!streamingArgs) return undefined;
  if (typeof rawInput !== "object" || rawInput === null) return undefined;
  const input = rawInput as Record<string, unknown>;
  if (title === "write_artifact" || title === "write") {
    if (typeof input.content === "string" && input.content !== "") {
      return { text: input.content };
    }
  }
  if (title === "edit") {
    const text =
      typeof input.new_text === "string" && input.new_text !== ""
        ? input.new_text
        : typeof input.old_text === "string" && input.old_text !== ""
          ? input.old_text
          : undefined;
    if (text !== undefined) return { text };
  }
  return undefined;
}
