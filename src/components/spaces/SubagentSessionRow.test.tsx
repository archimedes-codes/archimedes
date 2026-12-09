import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import type { SubagentEntry } from "../../store/subagents";
import { useSessions } from "../../store/sessions";
import { resetStores } from "../../test/resetStores";
import { SubagentSessionRow } from "./SubagentSessionRow";

describe("SubagentSessionRow hover tooltip", () => {
  beforeEach(() => {
    resetStores();
  });

  const baseEntry: SubagentEntry = {
    sessionId: "sub-1",
    parentSessionId: "main-1",
    agentName: "reviewer",
    task: "Long multi-paragraph prompt body that should never appear in a native hover tooltip.",
    status: "running",
    startedAt: 1_000,
  };

  it("shows the session title on hover when the subagent has a title, never the raw task body", () => {
    useSessions.setState({
      sessions: [
        {
          sessionId: "sub-1",
          cwd: "/w/alpha",
          capabilities: {},
          archived: false,
          title: "Reviewing auth middleware",
        },
      ],
    });

    render(
      <SubagentSessionRow entry={baseEntry} active={false} onSelect={vi.fn()} />,
    );

    const row = screen.getByTestId("subagent-sidebar-row");
    const button = row.querySelector("button")!;
    expect(button.getAttribute("title")).toBe("Reviewing auth middleware");
    expect(button.getAttribute("title")).not.toContain("Long multi-paragraph");
  });

  it("falls back to agentName when the subagent has no title, never the raw task body", () => {
    render(
      <SubagentSessionRow entry={baseEntry} active={false} onSelect={vi.fn()} />,
    );

    const row = screen.getByTestId("subagent-sidebar-row");
    const button = row.querySelector("button")!;
    expect(button.getAttribute("title")).toBe("reviewer");
  });
});
