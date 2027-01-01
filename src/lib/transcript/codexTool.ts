import type { CanonicalToolCall, ToolCallWireFrame } from "./canonicalTool";

function record(value: unknown): Record<string, unknown> | undefined {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown> : undefined;
}

// codex-acp v1 classifies commands before reporting them. A read or search
// can still be named exec_command, with its only arguments in the title.
function codexTool(frame: ToolCallWireFrame): CanonicalToolCall | undefined {
  const { name, kind, rawInput } = frame;
  const title = typeof frame.title === "string" ? frame.title : "";
  const input = record(rawInput);
  if (kind === "read") {
    const read = /^Read file '(.+)'$/s.exec(title);
    if (read) return { title: "read", rawInput: { path: read[1] } };
    if (title.startsWith("View Image ") && typeof input?.path === "string")
      return { title: "read", rawInput };
    const list = /^List files(?: in '(.+)')?$/s.exec(title);
    if (list) return { title: "ls", rawInput: { path: list[1] ?? "." } };
  }
  if (kind === "search") {
    const search = /^Search for '(.+)'(?: in (.+))?$/s.exec(title);
    if (search) return { title: "grep", rawInput: { pattern: search[1], path: search[2] } };
  }
  if (input && (input.type === "webSearch" || (kind === "search" && "action" in input))) {
    const action = record(input.action);
    if (action?.type === "openPage" && typeof action.url === "string")
      return { title: "fetch_content", rawInput: { ...input, url: action.url } };
    const queries = Array.isArray(action?.queries)
      ? action.queries.filter(q => typeof q === "string" && q).join(", ")
      : undefined;
    const query = action?.query || action?.pattern || queries || input.query;
    if (typeof query === "string" && query)
      return { title: "web_search", rawInput: { ...input, query } };
  }
  if (kind === "edit" && title === "Editing files" && Array.isArray(frame.content)) {
    const diffs = frame.content.filter(item => item?.type === "diff");
    const first = diffs[0];
    if (first) {
      return {
        title: "edit",
        rawInput: {
          path: first.path,
          edits: diffs.map(d => ({
            path: d.path,
            oldText: d.oldText ?? "",
            newText: d.newText,
          })),
          paths: diffs.map(d => d.path),
        },
      };
    }
  }
  if (typeof input?.server === "string" && typeof input.tool === "string" &&
      title === `${input.server}: ${input.tool}`) return { title: "mcp", rawInput };
  if (input && Array.isArray(input.receiverThreadIds)) {
    if (title === "spawnAgent") return { title: "invoke_subagent", rawInput: { ...input, Prompt: input.prompt } };
    if (title === "sendInput") {
      return {
        title: "send_message",
        rawInput: {
          ...input,
          Message: input.prompt,
          Recipient: input.receiverThreadIds.join(", "),
        },
      };
    }
    if (["wait", "closeAgent", "resumeAgent"].includes(title))
      return { title: "manage_subagents", rawInput: { ...input, Action: title } };
  }
  if (input && typeof input.activityKind === "string" && typeof input.agentPath === "string")
    return { title: "manage_subagents", rawInput: { ...input, Action: title || input.activityKind } };
  if ((name === "exec_command" || name === "write_stdin" || (!name && kind === "execute")) &&
      typeof input?.command === "string") return { title: "bash", rawInput };
  return undefined;
}

export function mapCodexFrame(frame: ToolCallWireFrame): ToolCallWireFrame {
  const mapped = codexTool(frame);
  // A completion can carry only text content and exit_code. Retain the
  // metadata and expose the nested ACP blocks to normalizeToolOutput.
  const output = record(frame.rawOutput);
  const content = Array.isArray(frame.content)
    ? frame.content.flatMap(item => item?.type === "content" ? [item.content] : [])
    : [];
  if (content.length && (frame.rawOutput == null || (output && "exit_code" in output))) {
    return { ...frame, ...mapped, rawOutput: { ...output, content } };
  }
  const result = record(output?.result);
  if (mapped?.title === "mcp" && Array.isArray(result?.content))
    return { ...frame, ...mapped, rawOutput: { ...output, content: result.content } };
  return mapped ? { ...frame, ...mapped } : frame;
}
