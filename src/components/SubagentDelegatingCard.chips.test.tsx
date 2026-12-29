import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import SubagentDelegatingCard from "./SubagentDelegatingCard";
import { useSubagents } from "../store/subagents";
import { useSessions } from "../store/sessions";
import { useInteractive } from "../store/interactive";
import { resetStores } from "../test/resetStores";

const NOW = Date.parse("2026-12-29T12:00:00Z");

function headerChips(): string[] {
  return Array.from(
    screen.getByTestId("tool-call-toggle").querySelectorAll("span.text-foreground-subtlest"),
  )
    .map((span) => span.textContent?.trim() ?? "")
    .filter((text) => text !== "" && text !== "·");
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  resetStores();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("SubagentDelegatingCard requested chips", () => {
  it("orders the collapsed chips as name, model:reasoning, context, cost, total time, todo, tool, tool time", () => {
    useSubagents.getState().addSession({
      sessionId: "sub1",
      parentSessionId: "main1",
      agentName: "researcher",
      task: "investigate",
      status: "running",
      model: "wizards/mistral-5-nano:high",
      thinkingLevel: "high",
    });
    useSubagents.setState((state) => ({
      entries: {
        ...state.entries,
        sub1: { ...state.entries.sub1, startedAt: NOW - 232_000 },
      },
    }));
    useInteractive.setState((state) => ({
      cost: {
        ...state.cost,
        sub1: { costUsd: 0.0007, cost: 0.0007, contextPercent: 9 },
      },
    }));
    useInteractive.getState().applyTodoUpdate("sub1", {
      source: "native",
      todos: [
        { content: "done", status: "completed" },
        { content: "next", status: "pending" },
      ],
    });
    useSessions.setState({
      messages: {
        sub1: [
          {
            kind: "tool-call",
            id: "tool1",
            title: "bash",
            status: "pending",
            rawInput: { command: "pnpm test" },
            startedAt: NOW - 5_000,
            at: NOW - 5_000,
          },
        ],
      },
    });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "investigate" }}
        sessionId="main1"
      />,
    );

    expect(headerChips()).toEqual([
      "researcher",
      "mistral-5-nano:high",
      "9%",
      "$0.0007",
      "3m52s",
      "Todo: 1/2",
      "bash",
      "5s",
    ]);
  });

  it("shows current tool, tool time, and live contextUsage even when the subagent has no todo board", () => {
    useSubagents.getState().addSession({
      sessionId: "sub1",
      parentSessionId: "main1",
      agentName: "researcher",
      task: "investigate",
      status: "running",
      model: "anthropic/claude-3-7-sonnet",
      thinkingLevel: "medium",
    });
    useSubagents.setState((state) => ({
      entries: {
        ...state.entries,
        sub1: { ...state.entries.sub1, startedAt: NOW - 60_000 },
      },
    }));
    useSessions.setState({
      contextUsage: {
        sub1: { used: 18_000, window: 200_000 },
      },
      messages: {
        sub1: [
          {
            kind: "tool-call",
            id: "tool1",
            title: "grep",
            status: "pending",
            rawInput: { pattern: "foo" },
            startedAt: NOW - 8_000,
            at: NOW - 8_000,
          },
        ],
      },
    });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "investigate" }}
        sessionId="main1"
      />,
    );

    expect(headerChips()).toEqual([
      "researcher",
      "claude-3-7-sonnet:medium",
      "9%",
      "1m",
      "grep",
      "8s",
    ]);
  });

  it("shows thinking and its elapsed time in the current tool slot while streaming an agent-thought", () => {
    useSubagents.getState().addSession({
      sessionId: "sub1",
      parentSessionId: "main1",
      agentName: "researcher",
      task: "investigate",
      status: "running",
      model: "anthropic/claude-3-7-sonnet",
      thinkingLevel: "high",
    });
    useSubagents.setState((state) => ({
      entries: {
        ...state.entries,
        sub1: { ...state.entries.sub1, startedAt: NOW - 45_000 },
      },
    }));
    useSessions.setState({
      messages: {
        sub1: [
          {
            kind: "tool-call",
            id: "tool1",
            title: "read",
            status: "completed",
            rawInput: { path: "src/foo.ts" },
            startedAt: NOW - 20_000,
            endedAt: NOW - 15_000,
            at: NOW - 20_000,
          },
          {
            kind: "agent-thought",
            messageId: "thought-1",
            text: "Weighing two possible fixes...",
            at: NOW - 6_000,
          },
        ],
      },
    });

    render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "investigate" }}
        sessionId="main1"
      />,
    );

    expect(headerChips()).toEqual([
      "researcher",
      "claude-3-7-sonnet:high",
      "45s",
      "thinking",
      "6s",
    ]);
  });

  it("uses the Working-style left-bordered flyout with no bubble or duplicate metadata block", () => {
    useSubagents.getState().addSession({
      sessionId: "sub1",
      parentSessionId: "main1",
      agentName: "researcher",
      task: "investigate",
      status: "running",
      model: "anthropic/claude-3-7-sonnet",
      thinkingLevel: "high",
    });
    const { container } = render(
      <SubagentDelegatingCard
        title="subagent"
        status="pending"
        rawInput={{ task: "investigate" }}
        sessionId="main1"
      />,
    );
    fireEvent.click(screen.getByTestId("tool-call-toggle"));

    expect(screen.queryByTestId("subagent-card-bubble")).toBeNull();
    const flyout = container.querySelector('[data-delegating-flyout=""]');
    expect(flyout).not.toBeNull();
    expect(flyout?.className).toContain("ml-2");
    expect(flyout?.className).toContain("border-l");
    expect(flyout?.className).toContain("pl-3.5");
    expect(container.querySelector("div.font-mono.text-ui-xs")).toBeNull();
    expect(screen.getByRole("button", { name: "Open researcher transcript" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Collapse Delegating" }));
    expect(container.querySelector('[data-delegating-flyout=""]')).toBeNull();
  });
});
