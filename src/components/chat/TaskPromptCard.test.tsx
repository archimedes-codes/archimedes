import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import MessageBubble from "../MessageBubble";
import { buildLaunchMessage, splitTaskBlock, taskBlock } from "../../lib/taskPrompt";
import type { TaskRow } from "../../lib/tauri";

const SAMPLE_TASK: TaskRow = {
  id: "tsk_80bc2d3e",
  spacePath: "/repo",
  number: 42,
  title: "Verify device tokens so protected routes stop answering 503",
  body: "## What\n\nImplement the token verifier and wire it.\n\n- Check expiry\n- Return 401",
  specPath: null,
  stageSlug: "approved",
  sortOrder: 0,
  createdAt: 1,
  updatedAt: 2,
  archived: false,
  tags: "",
};

describe("splitTaskBlock & TaskPromptCard", () => {
  it("parses a launch message's trailing <task> block with artifacts and escaped attrs", () => {
    const task: TaskRow = {
      ...SAMPLE_TASK,
      title: 'Fix "quoted" <edge> & case',
      body: "Body with </task> inside",
    };
    const raw = buildLaunchMessage(
      task,
      { slug: "approved", label: "Research", onEnterSkill: "research", promptPrefix: null },
      (t) => t,
      ["research", "spec"],
    );

    const parsed = splitTaskBlock(raw);
    expect(parsed.text).toBe("Let's work on Research.\n\n$research");
    expect(parsed.task).toEqual({
      id: "tsk_80bc2d3e",
      stage: "approved",
      title: 'Fix "quoted" <edge> & case',
      artifacts: ["research", "spec"],
      body: "Body with </task> inside",
    });
  });

  it("leaves non-launch messages with stray <task tags verbatim", () => {
    const raw = "Look at <task id=\"a\"> and <task id=\"b\">";
    expect(splitTaskBlock(raw)).toEqual({ text: raw, task: null });
  });

  it("renders a launch message as a clean user bubble plus a formatted collapsible TaskPromptCard", () => {
    const raw = buildLaunchMessage(
      SAMPLE_TASK,
      { slug: "approved", label: "Research", onEnterSkill: "research", promptPrefix: null },
      (t) => t,
      ["spec"],
    );

    render(
      <MessageBubble
        message={{ kind: "user", text: raw, at: 100 }}
      />,
    );

    // Raw XML tags are stripped from the user bubble.
    const band = screen.getByTestId("user-band");
    expect(band.textContent).toBe("Let's work on Research.\n\n$research");
    expect(band.textContent).not.toContain("<task");

    // TaskPromptCard uses the shared bg-composer surface, starts collapsed,
    // and shows title, stage badge, and artifact chips.
    const card = screen.getByTestId("task-prompt-card");
    expect(card.className.split(/\s+/)).toContain("bg-composer");
    expect(screen.getByTestId("task-prompt-title").textContent).toBe(
      "Verify device tokens so protected routes stop answering 503",
    );
    expect(screen.getByTestId("task-prompt-stage").textContent).toBe("approved");
    expect(screen.getByTestId("task-prompt-artifact").textContent).toBe("spec");
    expect(screen.queryByTestId("task-prompt-body")).toBeNull();

    // Expands and re-collapses on header click.
    const toggle = screen.getByRole("button", { expanded: false });
    fireEvent.click(toggle);
    const body = screen.getByTestId("task-prompt-body");
    expect(body.querySelector("h2")?.textContent).toBe("What");
    expect(body.querySelectorAll("li").length).toBe(2);
    fireEvent.click(toggle);
    expect(screen.queryByTestId("task-prompt-body")).toBeNull();
  });

  it("renders a body-less task block cleanly without a toggle chevron", () => {
    const raw = `Let's work on Backlog.\n\n${taskBlock({ ...SAMPLE_TASK, body: null })}`;
    render(<MessageBubble message={{ kind: "user", text: raw, at: 100 }} />);
    expect(screen.getByTestId("task-prompt-title").textContent).toBe(SAMPLE_TASK.title);
    expect(screen.queryByTestId("task-prompt-body")).toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
  });
});
