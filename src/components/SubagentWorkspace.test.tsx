import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { cancelSession, sendPrompt } from "../lib/tauri";
import {
  dispatchSubagentFollowUp,
  flushSubagentQueuedPrompts,
  formatSubagentFollowUp,
} from "../store/subagentFollowUp";
import SpacesList from "./SpacesList";
import SubagentDetailHost from "./SubagentDetailHost";
import { useSessions } from "../store/sessions";
import {
  evictableClosedIds,
  MAX_CLOSED_ENTRIES,
  useSubagents,
} from "../store/subagents";
import { useSubagentSelection } from "../store/subagentSelection";
import { useQueuedPrompts } from "../store/queuedPrompts";
import { useInteractive } from "../store/interactive";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    cancelSession: vi.fn().mockResolvedValue(undefined),
    sendPrompt: vi.fn().mockResolvedValue("end_turn"),
    respondInteractiveRequest: vi.fn().mockResolvedValue(undefined),
    respondPermission: vi.fn().mockResolvedValue(undefined),
  };
});

beforeEach(() => {
  vi.mocked(cancelSession).mockClear();
  vi.mocked(sendPrompt).mockClear();
  useSubagentSelection.setState({ selectedSessionId: null });
  for (const id of Object.keys(useSubagents.getState().entries)) {
    useSubagents.getState().dismiss(id);
  }
  for (const id of Object.keys(useQueuedPrompts.getState().bySession)) {
    useQueuedPrompts.getState().clearSession(id);
  }
  useInteractive.setState({
    requests: {},
    agentState: {},
    todos: {},
    cost: {},
  });
  useSessions.setState({
    spaces: [
      { path: "/repo", createdAt: 1, lastOpenedAt: 1, trusted: true },
    ],
    activeSpacePath: "/repo",
    sessions: [
      {
        sessionId: "main1",
        cwd: "/repo",
        capabilities: {},
        title: "Build Feature",
        archived: false,
      },
    ],
    historySessions: [],
    archivedSessions: [],
    activeSessionId: "main1",
    messages: {},
    inTurn: {},
    compacting: {},
    sessionRecency: { main1: Date.now() },
    sessionOrder: { main1: 0 },
    taskNumbers: {},
  });
});

describe("SpacesList nested subagent rows", () => {
  it("nests active subagents underneath their parent session, hides finished ones, and selects on click", () => {
    useSubagents.getState().addSession({
      sessionId: "sub-rev",
      parentSessionId: "main1",
      agentName: "reviewer",
      task: "Review the PR",
      status: "running",
    });
    useSubagents.getState().addSession({
      sessionId: "sub-res",
      parentSessionId: "main1",
      agentName: "researcher",
      task: "Check docs",
      status: "completed",
    });

    const onReturnToWorkspace = vi.fn();
    render(<SpacesList onReturnToWorkspace={onReturnToWorkspace} />);

    const childrenBox = screen.getByTestId("subagent-children-main1");
    expect(childrenBox.textContent).toContain("reviewer");
    expect(childrenBox.textContent).not.toContain("researcher");
    expect(childrenBox.className).not.toContain("border-l");

    fireEvent.click(screen.getByRole("button", { name: "reviewer" }));
    expect(useSubagentSelection.getState().selectedSessionId).toBe("sub-rev");
    expect(onReturnToWorkspace).toHaveBeenCalled();

    // Clicking the parent session returns to the parent's main chat.
    fireEvent.click(screen.getByText("Build Feature"));
    expect(useSubagentSelection.getState().selectedSessionId).toBeNull();
  });

  it("stops a running subagent from its sidebar hover Stop button", () => {
    useSubagents.getState().addSession({
      sessionId: "sub-rev",
      parentSessionId: "main1",
      agentName: "reviewer",
      task: "Review the PR",
      status: "running",
    });

    render(<SpacesList />);
    fireEvent.click(screen.getByRole("button", { name: "Stop reviewer" }));
    expect(cancelSession).toHaveBeenCalledWith("sub-rev");
  });
});

describe("SubagentDetailHost main-view workspace and queue", () => {
  it("renders the delegated task bubble, queues messages while running, and stops on Stop click", () => {
    useSubagents.getState().addSession({
      sessionId: "sub-rev",
      parentSessionId: "main1",
      agentName: "reviewer",
      task: "Audit the diff carefully",
      status: "running",
    });
    useSubagentSelection.getState().select("sub-rev");

    render(<SubagentDetailHost />);

    // Delegated task shown as top user prompt bubble.
    expect(screen.getByText("Audit the diff carefully")).toBeTruthy();

    // Type a message and press Enter while running -> enqueued under sub-rev.
    const textarea = screen.getByPlaceholderText(
      "Queue a follow-up for reviewer…",
    );
    fireEvent.change(textarea, { target: { value: "Also check error paths" } });
    fireEvent.keyDown(textarea, { key: "Enter" });

    const queued = useQueuedPrompts.getState().bySession["sub-rev"];
    expect(queued).toHaveLength(1);
    expect(queued[0].text).toBe("Also check error paths");
    expect(screen.getByTestId("queue-rows").textContent).toContain(
      "Also check error paths",
    );

    // Clicking Stop cancels the subagent worker.
    fireEvent.click(screen.getByRole("button", { name: "Stop reviewer" }));
    expect(cancelSession).toHaveBeenCalledWith("sub-rev");
  });

  it("flushes queued subagent prompts to a busy parent's queue with @agent prefix", async () => {
    useSessions.setState({ inTurn: { main1: true } });
    useQueuedPrompts.getState().enqueue("sub-rev", {
      id: "q1",
      text: "Check edge cases",
      attachments: [],
      state: "queued",
    });

    await flushSubagentQueuedPrompts("sub-rev", "main1", "reviewer");

    expect(useQueuedPrompts.getState().bySession["sub-rev"]).toBeUndefined();
    const parentQueue = useQueuedPrompts.getState().bySession["main1"];
    expect(parentQueue).toHaveLength(1);
    expect(parentQueue[0].text).toBe("@reviewer Check edge cases");
    expect(sendPrompt).not.toHaveBeenCalled();
  });

  it("dispatches follow-ups directly to an idle parent session when subagent is completed", async () => {
    expect(formatSubagentFollowUp("reviewer", "@reviewer check tests")).toBe(
      "@reviewer check tests",
    );
    expect(formatSubagentFollowUp("reviewer", "check tests")).toBe(
      "@reviewer check tests",
    );

    const outcome = await dispatchSubagentFollowUp(
      "main1",
      "reviewer",
      "Look at line 42",
    );
    expect(outcome).toBe("sent");
    expect(sendPrompt).toHaveBeenCalledWith("main1", "@reviewer Look at line 42");
  });

  it("only evicts transcripts past MAX_CLOSED_ENTRIES", () => {
    const entries: Record<string, ReturnType<typeof useSubagents.getState>["entries"][string]> = {};
    for (let i = 0; i < MAX_CLOSED_ENTRIES; i++) {
      entries[`old-${i}`] = {
        sessionId: `old-${i}`,
        parentSessionId: "main1",
        agentName: "reviewer",
        task: "t",
        status: "completed",
        startedAt: i,
      };
    }
    entries["closing"] = {
      sessionId: "closing",
      parentSessionId: "main1",
      agentName: "reviewer",
      task: "t",
      status: "running",
      startedAt: 999,
    };
    expect(evictableClosedIds(entries, "closing")).toEqual(["old-0"]);
  });

  it("sends a follow-up from the composer once completed and switches view back to the parent agent", async () => {
    useSubagents.getState().addSession({
      sessionId: "sub-rev",
      parentSessionId: "main1",
      agentName: "reviewer",
      task: "Audit diff",
      status: "completed",
    });
    useSubagentSelection.getState().select("sub-rev");

    render(<SubagentDetailHost />);

    const textarea = screen.getByPlaceholderText(
      "Ask reviewer for follow-up changes…",
    );
    fireEvent.change(textarea, { target: { value: "Double check types" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send follow-up" }));
      await Promise.resolve();
    });

    expect(sendPrompt).toHaveBeenCalledWith(
      "main1",
      "@reviewer Double check types",
    );
    // View switched immediately back to the parent session.
    expect(useSubagentSelection.getState().selectedSessionId).toBeNull();
    expect(useSessions.getState().activeSessionId).toBe("main1");
  });
});
