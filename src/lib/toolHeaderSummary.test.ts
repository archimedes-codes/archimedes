import { describe, expect, it } from "vitest";
import { WrenchIcon } from "lucide-react";
import { summarizeToolCall, toolIcon, toolVerb } from "./toolOutput";
import { summarizeToolCallHeader } from "./toolHeaderSummary";

describe("task, board, artifact, agent, and codemode verbs & icons", () => {
  it.each([
    ["create_task", "Creating Task", "Created Task"],
    ["edit_task", "Updating Task", "Updated Task"],
    ["get_task", "Reading Task", "Read Task"],
    ["move_task", "Moving Task", "Moved Task"],
    ["tag_task", "Tagging Task", "Tagged Task"],
    ["mark_session_done", "Marking Session Done", "Marked Session Done"],
    ["mark_done", "Marking Done", "Marked Done"],
    ["list_board", "Listing Board", "Listed Board"],
    ["get_artifact", "Reading Artifact", "Read Artifact"],
    ["write_artifact", "Writing Artifact", "Wrote Artifact"],
    ["remember", "Remembering", "Remembered"],
    ["change_session_directory", "Changing Directory", "Changed Directory"],
    ["create_session_worktree", "Creating Worktree", "Created Worktree"],
    ["list_session_worktrees", "Listing Worktrees", "Listed Worktrees"],
    ["get_session_history", "Reading History", "Read History"],
    ["save_session", "Saving Session", "Saved Session"],
    ["list_skills", "Listing Skills", "Listed Skills"],
    ["read_skill", "Loading Skill", "Loaded Skill"],
    ["manage_todo_list", "Updating Todos", "Updated Todos"],
    ["manage_task", "Updating Tasks", "Updated Tasks"],
    ["send_message", "Sending Message", "Sent Message"],
    ["manage_subagents", "Managing Subagents", "Managed Subagents"],
    ["mcp", "Calling MCP", "Called MCP"],
    ["list_agents", "Listing Agents", "Listed Agents"],
    ["codemode", "Coding", "Coded"],
  ])("maps %s to %s / %s with a dedicated icon", (tool, running, completed) => {
    expect(toolVerb(tool, "pending")).toBe(running);
    expect(toolVerb(tool, "completed")).toBe(completed);
    expect(toolVerb(tool, "failed")).toBe(completed);
    expect(toolIcon(tool)).not.toBe(WrenchIcon);
  });

  it("never dumps raw JSON in summarizeToolCall for housed tools", () => {
    expect(
      summarizeToolCall("list_board", { space_path: "/home/dev/repo" }),
    ).toBeUndefined();
    expect(summarizeToolCall("list_agents", {})).toBeUndefined();
    expect(
      summarizeToolCall("codemode", { code: "const x = await read('a.ts');" }),
    ).toBeUndefined();
    expect(
      summarizeToolCall("get_task", { task_id: "tsk_1a2b" }),
    ).toBeUndefined();
    expect(
      summarizeToolCall("create_task", {
        space_path: "/repo",
        title: "Fix printer_type dereference",
        body: "## The bug\n\nLots of markdown...",
      }),
    ).toBe("Fix printer_type dereference");
    expect(
      summarizeToolCall("move_task", {
        space_path: "/repo",
        task_id: "tsk_1a2b",
        to_stage: "in-progress",
      }),
    ).toBe("→ in-progress");
    expect(
      summarizeToolCall("write_artifact", {
        task_id: "tsk_1a2b",
        key: "spec",
        markdown: "# Huge spec",
      }),
    ).toBe("spec");
  });
});

describe("summarizeToolCallHeader", () => {
  it("shows task number and title from details.task for create_task / edit_task / get_task", () => {
    const output = {
      content: [{ type: "text", text: "created #68 [/repo] tsk_1 — Fix crash" }],
      details: { task: { id: "tsk_1", number: 68, title: "Fix crash" } },
    };
    expect(
      summarizeToolCallHeader("create_task", { title: "Fix crash", body: "..." }, output),
    ).toBe("T68 Fix crash");
    expect(
      summarizeToolCallHeader("edit_task", { task_id: "tsk_1" }, output),
    ).toBe("T68 Fix crash");
    expect(
      summarizeToolCallHeader("get_task", { task_id: "tsk_1" }, output),
    ).toBe("T68 Fix crash");
  });

  it("falls back to text content parsing for task number and title when details is absent", () => {
    const output = {
      content: [{ type: "text", text: "#12 [doing] tsk_9 — Polish markdown tables (artifacts: spec)\nbody: hi" }],
    };
    expect(
      summarizeToolCallHeader("get_task", { task_id: "tsk_9" }, output),
    ).toBe("T12 Polish markdown tables");
  });

  it("shows destination stage for move_task and mark_done", () => {
    expect(
      summarizeToolCallHeader(
        "move_task",
        { space_path: "/repo", task_id: "tsk_1", to_stage: "review" },
        { details: { moveOutcome: { toStage: "review", onEnter: null, note: null } } },
      ),
    ).toBe("→ review");
    expect(
      summarizeToolCallHeader(
        "mark_session_done",
        { outcome: "done" },
        { details: { advanceAdvice: { destination: { slug: "review", label: "Review" } } } },
      ),
    ).toBe("→ Review");
    expect(
      summarizeToolCallHeader(
        "mark_done",
        { outcome: "done" },
        { details: { advanceAdvice: { destination: { slug: "review", label: "Review" } } } },
      ),
    ).toBe("→ Review");
  });

  it("shows chosen options for answered ask calls and falls back to the question while pending", () => {
    const input = {
      questions: [
        { id: "q1", question: "Which strategy should we use?", options: ["Fast", "Thorough"] },
      ],
    };
    // Pending (no rawOutput yet) → shows the question.
    expect(summarizeToolCallHeader("ask", input, undefined)).toBe(
      "Which strategy should we use?",
    );

    // Completed with selected option → shows the chosen option instead of the question.
    const answered = {
      details: {
        results: [
          {
            id: "q1",
            question: "Which strategy should we use?",
            options: ["Fast", "Thorough"],
            multi: false,
            selected: ["Thorough"],
          },
        ],
        customInput: null,
        description: null,
      },
    };
    expect(summarizeToolCallHeader("ask", input, answered)).toBe("Thorough");

    // Multiple questions + custom Other input → joins cleanly.
    const multiAnswered = {
      details: {
        results: [
          { id: "q1", selected: ["Fast", "Cached"] },
          { id: "q2", selected: [], customInput: "Use SQLite WAL" },
        ],
      },
    };
    expect(summarizeToolCallHeader("ask", input, multiAnswered)).toBe(
      "Fast, Cached · Use SQLite WAL",
    );
  });

  describe("summarizeToolCallHeader — the subagent aggregate override", () => {
    it("returns the caller's aggregate for a subagent call", () => {
      expect(
        summarizeToolCallHeader(
          "subagent",
          { task: "You are implementing Task 1 of 6 of an approved plan…" },
          null,
          "researcher · 5m34s · Todo: 3/5 · bash",
        ),
      ).toBe("researcher · 5m34s · Todo: 3/5 · bash");
    });

    it("falls back to the task-prose cut when the card has no aggregate yet", () => {
      // No child resolved (a fresh frame, or a message with no rawInput) — the
      // header must read exactly what it reads today, not go blank.
      const task = "a".repeat(80);
      expect(summarizeToolCallHeader("subagent", { task }, null)).toBe(
        "a".repeat(60) + "…",
      );
    });

    it("falls back to nothing for a subagent frame with no task at all", () => {
      expect(summarizeToolCallHeader("subagent", {}, null)).toBeUndefined();
    });

    it("does NOT let an override reach any other tool", () => {
      // A stray override on a non-subagent title must be ignored, not rendered.
      expect(
        summarizeToolCallHeader("bash", { command: "ls -la" }, null, "WRONG"),
      ).toBe("ls -la");
    });

    it("keeps every three-argument call site compiling and behaving", () => {
      // The 4th param is OPTIONAL: these are the shapes WorkingGroupCard and
      // the pre-existing tests use.
      expect(
        summarizeToolCallHeader("move_task", {}, {
          details: { moveOutcome: { toStage: "done" } },
        }),
      ).toBe("→ done");
    });
  });
});
