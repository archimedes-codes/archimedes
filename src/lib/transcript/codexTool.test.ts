import { describe, expect, it } from "vitest";
import { applySessionUpdate, applySessionUpdateBatch, rowToMessages } from "./reducer";
import type { ToolCallWireFrame } from "./canonicalTool";
import { normalizeToolOutput } from "../toolOutput";

describe("codex-acp v1 tool reports", () => {
  it.each<[Partial<ToolCallWireFrame>, string, unknown]>([
    [{ kind: "read", title: "Read file 'a.ts'", name: "exec_command" }, "read", { path: "a.ts" }],
    [{ kind: "read", title: "List files in 'src'" }, "ls", { path: "src" }],
    [{ kind: "search", title: "Search for 'todo' in src" }, "grep", { pattern: "todo", path: "src" }],
    [{ kind: "search", title: "Search", rawInput: { type: "webSearch", query: "ACP" } }, "web_search", { query: "ACP" }],
    [{ kind: "execute", title: "docs: get", rawInput: { server: "docs", tool: "get", arguments: {} } }, "mcp", { tool: "get" }],
    [{ title: "spawnAgent", rawInput: { prompt: "review", receiverThreadIds: [] } }, "invoke_subagent", { Prompt: "review" }],
    [{ kind: "edit", title: "Editing files", content: [{ type: "diff", path: "a", oldText: "x", newText: "y" }] }, "edit", { path: "a", edits: [{ oldText: "x", newText: "y" }] }],
  ])("maps %j live and from disk", (fields, title, rawInput) => {
    const frame = { ...fields, sessionUpdate: "tool_call" as const, toolCallId: "t" };
    const expected = { title, rawInput };
    expect(applySessionUpdate([], frame, 1)[0]).toMatchObject(expected);
    expect(rowToMessages({ id: 1, sessionId: "s", kind: "tool-call", messageKey: "t", payloadJson: JSON.stringify(frame), createdAt: 1 })[0]).toMatchObject(expected);
  });

  it("carries every changed path in a multi-file edit", () => {
    const frame = {
      sessionUpdate: "tool_call" as const,
      toolCallId: "edit",
      kind: "edit",
      title: "Editing files",
      content: [
        { type: "diff" as const, path: "a.ts", oldText: "a", newText: "b" },
        { type: "diff" as const, path: "b.ts", oldText: "b", newText: "c" },
      ],
    };
    const [message] = applySessionUpdate([], frame, 1);
    expect(message).toMatchObject({
      title: "edit",
      rawInput: {
        path: "a.ts",
        paths: ["a.ts", "b.ts"],
        edits: [
          { path: "a.ts", oldText: "a", newText: "b" },
          { path: "b.ts", oldText: "b", newText: "c" },
        ],
      },
    });
    expect(message.kind === "tool-call" && message.diff?.additional?.[0].path).toBe("b.ts");
  });

  it("retains the command and displays ACP text alongside exit metadata", () => {
    const start = { sessionUpdate: "tool_call" as const, toolCallId: "c", name: "exec_command", title: "pwd", rawInput: { command: "pwd", cwd: "/tmp" } };
    const end = { sessionUpdate: "tool_call_update", toolCallId: "c", status: "completed", rawOutput: { exit_code: 0 }, content: [{ type: "content", content: { type: "text", text: "/tmp" } }] } as const;
    const [msg] = applySessionUpdateBatch([], [start, { ...end, content: [...end.content] }], 1);
    expect(msg).toMatchObject({ title: "bash", rawInput: start.rawInput });
    expect(msg.kind === "tool-call" && normalizeToolOutput(msg.rawOutput)).toBe("/tmp");
  });
});

it("selects the Codex account pool for GPT models", async () => {
  const { pickUsageForModel } = await import("../usageLeft");
  expect(pickUsageForModel({ harnessId: "codex-acp", groups: [{
    name: "Codex", buckets: [{ id: "primary", name: "5h", window: "5h", remainingFraction: 0.65 }],
  }] }, "gpt-5")?.remainingPercent).toBe(65);
});

it("keeps native tools with query and action untouched", () => {
  const rawInput = { query: "docs", action: "search" };
  const [call] = applySessionUpdate([], {
    sessionUpdate: "tool_call", toolCallId: "m", title: "mcp", rawInput,
  }, 1);
  expect(call).toMatchObject({ title: "mcp", rawInput });
});

it("displays the query list from a replayed web search", () => {
  const [call] = applySessionUpdate([], {
    sessionUpdate: "tool_call", toolCallId: "s", kind: "search",
    title: "Web search: one, two",
    rawInput: { query: "", action: { type: "search", queries: ["one", "two"] } },
  }, 1);
  expect(call).toMatchObject({ title: "web_search", rawInput: { query: "one, two" } });
});
