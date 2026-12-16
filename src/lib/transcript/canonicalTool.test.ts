import { describe, expect, it } from "vitest";
import { canonicalizeToolCall } from "./canonicalTool";

/**
 * The measured agy wire shapes (persisted corpus in `archimedes.db`):
 *  - `run_command`: `args.CommandLine` (house: `command`)
 *  - `read_file`: `args.Path` + inclusive 1-based `StartLine`/`EndLine`
 *    (house: `path` + `offset` + COUNT `limit`)
 *  - `edit_file`: `args.Path` + `Target` ⊆ oldText / `Replacement` ⊆ newText
 *    (house: `path` + `edits[]` of `oldText`/`newText`)
 *  - `write_file`: `args.Path` + `args.Content` (house: `path` + `content`)
 *  - `search_web`: args already `{ query }` (house `web_search` shape)
 *  - `ask_question` / `update_steps`: args already house-shaped
 *  - `invoke_subagent` / `manage_task` / `send_message` / `manage_subagents`:
 *    title becomes the raw name (housed in `toolOutput.ts`)
 *
 * The gate is the presence of `name`: native frames never carry it, so they
 * are byte-identical no-ops. An unmapped `name` is also a no-op.
 */
describe("canonicalizeToolCall", () => {
  it("maps run_command → bash with the house `command` key", () => {
    const out = canonicalizeToolCall({
      name: "run_command",
      args: {
        CommandLine: "ls -la && git status",
        WaitMsBeforeAsync: 5000,
        toolSummary: "Check repo layout",
      },
      title: "ls -la && git status",
    });
    expect(out).toEqual({ title: "bash", rawInput: { command: "ls -la && git status" } });
  });

  it("maps read_file → read, converting StartLine/EndLine to offset + COUNT limit", () => {
    // agy's lines are 1-based INCLUSIVE; the house `limit` is a COUNT, so
    // lines 1..100 → offset 1, limit 100 (not 99, not 101).
    const out = canonicalizeToolCall({
      name: "read_file",
      args: { Path: "/home/x/SKILL.md", StartLine: 1, EndLine: 100 },
      title: "File /home/x/SKILL.md",
    });
    expect(out).toEqual({
      title: "read",
      rawInput: { path: "/home/x/SKILL.md", offset: 1, limit: 100 },
    });
  });

  it("maps a read_file with no line range to just the path", () => {
    const out = canonicalizeToolCall({
      name: "read_file",
      args: { Path: "CONTEXT.md" },
      title: "File CONTEXT.md",
    });
    expect(out).toEqual({ title: "read", rawInput: { path: "CONTEXT.md" } });
  });

  it("maps edit_file → edit with one edits[] entry from Target/Replacement", () => {
    const out = canonicalizeToolCall({
      name: "edit_file",
      args: { Path: "src/a.ts", Target: "old line", Replacement: "new line" },
      title: "File src/a.ts",
    });
    expect(out).toEqual({
      title: "edit",
      rawInput: {
        path: "src/a.ts",
        edits: [{ oldText: "old line", newText: "new line" }],
      },
    });
  });

  it("maps write_file → write with the house `content` key", () => {
    const out = canonicalizeToolCall({
      name: "write_file",
      args: { Path: "src/new.ts", Content: "export const x = 1;", Overwrite: true },
      title: "File src/new.ts",
    });
    expect(out).toEqual({
      title: "write",
      rawInput: { path: "src/new.ts", content: "export const x = 1;" },
    });
  });

  it("maps search_web → web_search (args already the house `{ query }` shape)", () => {
    const out = canonicalizeToolCall({
      name: "search_web",
      args: { query: "rust tokio tutorial" },
      title: "rust tokio tutorial",
    });
    expect(out).toEqual({
      title: "web_search",
      rawInput: { query: "rust tokio tutorial" },
    });
  });

  it("maps ask_question → ask, passing the house-shaped args through", () => {
    const args = {
      questions: [
        { question: "How?", options: ["a", "b"], is_multi_select: false },
      ],
    };
    const out = canonicalizeToolCall({ name: "ask_question", args, title: "Run ask_question" });
    expect(out).toEqual({ title: "ask", rawInput: args });
  });

  it("maps update_steps → manage_todo_list (the house todo-board verb)", () => {
    const args = {
      steps: [
        { title: "step one", status: "in_progress" },
        { title: "step two", status: "pending" },
      ],
    };
    const out = canonicalizeToolCall({ name: "update_steps", args, title: "Run update_steps" });
    expect(out).toEqual({ title: "manage_todo_list", rawInput: args });
  });

  it("re-titles invoke_subagent / manage_task / send_message / manage_subagents onto their raw names", () => {
    // These four are housed by their RAW NAME in `toolOutput.ts` (verb, icon,
    // summary). The display title (`Run <tool>`) is what gets replaced.
    expect(canonicalizeToolCall({ name: "invoke_subagent", args: { Prompt: "do x" }, title: "Run invoke_subagent" }))
      .toEqual({ title: "invoke_subagent", rawInput: { Prompt: "do x" } });
    expect(canonicalizeToolCall({ name: "manage_task", args: { Action: "list" }, title: "Run manage_task" }))
      .toEqual({ title: "manage_task", rawInput: { Action: "list" } });
    expect(canonicalizeToolCall({ name: "send_message", args: { Message: "hi", Recipient: "u1" }, title: "Run send_message" }))
      .toEqual({ title: "send_message", rawInput: { Message: "hi", Recipient: "u1" } });
    expect(canonicalizeToolCall({ name: "manage_subagents", args: { Action: "list" }, title: "Run manage_subagents" }))
      .toEqual({ title: "manage_subagents", rawInput: { Action: "list" } });
  });

  it("falls back to rawInput when args is absent (measured identical on every named frame)", () => {
    const out = canonicalizeToolCall({
      name: "run_command",
      rawInput: { CommandLine: "echo hi" },
      title: "echo hi",
    });
    expect(out).toEqual({ title: "bash", rawInput: { command: "echo hi" } });
  });

  it("returns undefined for a frame with no name (native frames are no-ops)", () => {
    expect(
      canonicalizeToolCall({ title: "bash", rawInput: { command: "ls" } }),
    ).toBeUndefined();
    expect(canonicalizeToolCall({})).toBeUndefined();
  });

  it("returns undefined for an UNMAPPED name (a future harness tool is left untouched)", () => {
    expect(
      canonicalizeToolCall({ name: "some_future_tool", args: { x: 1 }, title: "Run it" }),
    ).toBeUndefined();
  });

  it("returns undefined when a mapped name carries no usable args (the frame is kept as-is)", () => {
    // `run_command` with no `CommandLine`, `read_file` with no `Path`: the map
    // cannot build a house-shaped input, so it declines and the caller keeps
    // the original frame (display title and all) rather than minting a row with
    // an empty summary.
    expect(canonicalizeToolCall({ name: "run_command", args: {}, title: "Run it" })).toBeUndefined();
    expect(canonicalizeToolCall({ name: "read_file", args: {}, title: "File" })).toBeUndefined();
  });

  it("handles an edit_file with only Target (no Replacement) as an all-delete edit", () => {
    const out = canonicalizeToolCall({
      name: "edit_file",
      args: { Path: "src/a.ts", Target: "line to remove" },
      title: "File src/a.ts",
    });
    expect(out).toEqual({
      title: "edit",
      rawInput: { path: "src/a.ts", edits: [{ oldText: "line to remove", newText: "" }] },
    });
  });
});