import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import WorktreeSidePaneAction from "./WorktreeSidePaneAction";
import { useSessions } from "../store/sessions";
import { useSubagents } from "../store/subagents";
import { useRemoteTarget } from "../store/remoteTarget";
import { resetStores } from "../test/resetStores";

beforeEach(() => {
  resetStores();
  useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
  useSessions.setState({
    activeSessionId: "s1",
    activeSpacePath: "/tmp/space",
    spaces: [{ path: "/tmp/space", createdAt: 1, lastOpenedAt: 1, trusted: true }],
    sessions: [
      {
        sessionId: "s1",
        cwd: "/tmp/space",
        capabilities: {},
        archived: false,
      },
    ],
    historySessions: [],
    archivedSessions: [],
    inTurn: {},
    compacting: {},
  });
});

describe("WorktreeSidePaneAction", () => {
  it("opens only the active ordinary local Spaces session", () => {
    const onOpen = vi.fn();
    render(<WorktreeSidePaneAction enabled onOpen={onOpen} />);
    fireEvent.click(screen.getByRole("button", { name: "Enter worktree" }));
    expect(onOpen).toHaveBeenCalledWith("s1");
  });

  it("renders nothing for a subagent or an unregistered identity directory", () => {
    act(() => {
      useSubagents.setState((state) => ({
        ...state,
        entries: {
          ...state.entries,
          s1: {
            sessionId: "s1",
            parentSessionId: "parent",
            agentName: "scout",
            task: "test",
            status: "running",
            startedAt: 1,
          },
        },
      }));
    });
    const { rerender } = render(
      <WorktreeSidePaneAction enabled onOpen={vi.fn()} />,
    );
    expect(screen.queryByRole("button", { name: "Enter worktree" })).toBeNull();
    act(() => {
      useSubagents.setState((state) => ({ ...state, entries: {} }));
      useSessions.setState((state) => ({
        ...state,
        sessions: [{ ...state.sessions[0]!, cwd: "/tmp/not-a-space" }],
      }));
    });
    rerender(<WorktreeSidePaneAction enabled onOpen={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Enter worktree" })).toBeNull();
  });

  it("renders nothing on Remote, outside the workspace, or while busy", () => {
    const onOpen = vi.fn();
    const { rerender } = render(
      <WorktreeSidePaneAction enabled={false} onOpen={onOpen} />,
    );
    expect(screen.queryByRole("button", { name: "Enter worktree" })).toBeNull();
    rerender(<WorktreeSidePaneAction enabled onOpen={onOpen} />);
    act(() => {
      useSessions.setState((state) => ({
        ...state,
        inTurn: { ...state.inTurn, s1: true },
      }));
    });
    const busy = screen.getByRole("button", { name: "Enter worktree" }) as HTMLButtonElement;
    expect(busy.disabled).toBe(true);
    act(() => {
      useSessions.setState((state) => ({ ...state, inTurn: {} }));
      useRemoteTarget.setState((state) => ({
        ...state,
        activeTarget: { kind: "remote", deviceId: "target-1", name: "Target" },
      }));
    });
    rerender(<WorktreeSidePaneAction enabled onOpen={onOpen} />);
    expect(screen.queryByRole("button", { name: "Enter worktree" })).toBeNull();
    expect(onOpen).not.toHaveBeenCalled();
  });
});
