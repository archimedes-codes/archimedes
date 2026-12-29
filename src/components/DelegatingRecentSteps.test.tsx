import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import SubagentDelegatingCard from "./SubagentDelegatingCard";
import { useSubagents } from "../store/subagents";
import { useSessions } from "../store/sessions";
import { resetStores } from "../test/resetStores";

beforeEach(() => {
  resetStores();
});

describe("Delegating recent steps", () => {
  it("renders all work steps inside a Working-style left-bordered scrollable region capped to ~5 rows", () => {
    useSubagents.getState().addSession({
      sessionId: "sub1",
      parentSessionId: "main1",
      agentName: "reviewer",
      task: "review the diff",
      status: "running",
    });
    useSessions.setState({
      messages: {
        sub1: Array.from({ length: 7 }, (_, index) => ({
          kind: "tool-call" as const,
          id: `tool-${index}`,
          title: "bash" as const,
          status: "completed" as const,
          rawInput: { command: `command-${index}` },
          at: index + 1,
        })),
      },
    });

    const { container } = render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "review the diff" }}
        sessionId="main1"
      />,
    );
    fireEvent.click(screen.getAllByTestId("tool-call-toggle")[0]);

    const flyout = container.querySelector('[data-delegating-flyout=""]');
    expect(flyout).not.toBeNull();
    expect(flyout?.className).toContain("border-l");
    expect(flyout?.className).toContain("pl-3.5");

    const recent = screen.getByTestId("delegating-recent-steps");
    expect(recent.className).toContain("max-h-44");
    expect(recent.className).toContain("overflow-y-auto");
    // All 7 steps stay mounted so the user can scroll back to earlier steps.
    expect(recent.querySelectorAll('[data-testid="tool-call-toggle"]')).toHaveLength(7);
    expect(recent.textContent).toContain("command-0");
    expect(recent.textContent).toContain("command-6");
  });

  it("omits the recent steps list once the subagent finishes", () => {
    useSubagents.getState().addSession({
      sessionId: "sub1",
      parentSessionId: "main1",
      agentName: "reviewer",
      task: "review the diff",
      status: "completed",
    });
    useSessions.setState({
      messages: {
        sub1: [
          {
            kind: "tool-call",
            id: "tool-1",
            title: "bash",
            status: "completed",
            rawInput: { command: "pnpm test" },
            at: 1,
          },
          {
            kind: "agent-text",
            messageId: "msg-1",
            text: "All checks passed.",
            at: 2,
          },
        ],
      },
    });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="completed"
        rawInput={{ task: "review the diff" }}
        sessionId="main1"
      />,
    );
    fireEvent.click(screen.getAllByTestId("tool-call-toggle")[0]);

    expect(screen.queryByTestId("delegating-recent-steps")).toBeNull();
    expect(screen.getByTestId("subagent-final-message").textContent).toContain(
      "All checks passed.",
    );
    expect(
      screen.getByRole("button", { name: "Open reviewer transcript" }),
    ).toBeTruthy();
  });
});
