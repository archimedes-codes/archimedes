// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";

import { listenSessionSaved } from "../lib/tauri";
import { useNavigationMemory } from "../store/navigationMemory";
import { useScratchpad } from "../store/scratchpad";
import { useSessions } from "../store/sessions";
import { resetStores } from "../test/resetStores";
import { useSessionSavedListener } from "./useSessionSavedListener";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    listenSessionSaved: vi.fn(),
    listSessions: vi.fn().mockResolvedValue([]),
    loadHistory: vi.fn().mockResolvedValue({ rows: [], hasMore: false, todos: null }),
  };
});

function session(sessionId: string, cwd: string) {
  return {
    sessionId,
    cwd,
    capabilities: {},
    archived: false,
  };
}

beforeEach(() => {
  resetStores();
  useNavigationMemory.setState(useNavigationMemory.getInitialState(), true);
  vi.clearAllMocks();
  vi.mocked(listenSessionSaved).mockResolvedValue(() => {});
});

describe("useSessionSavedListener", () => {
  it("keeps a background save from selecting another Space's session", async () => {
    let onSaved!: (payload: { sessionId: string; spacePath: string }) => void;
    vi.mocked(listenSessionSaved).mockImplementation((callback) => {
      onSaved = callback;
      return Promise.resolve(() => {});
    });
    const setView = vi.fn();
    act(() => {
      useSessions.setState({
        activeSpacePath: "/space-b",
        activeSessionId: "session-b",
        spaces: [
          { path: "/space-a", createdAt: 1, lastOpenedAt: 1, trusted: true },
          { path: "/space-b", createdAt: 1, lastOpenedAt: 1, trusted: true },
        ],
      });
      useScratchpad.setState({
        sessionsBySpace: { "/space-a": session("scratch-a", "/space-a") },
      });
    });
    renderHook(() => useSessionSavedListener("workspace", setView));
    await waitFor(() => expect(listenSessionSaved).toHaveBeenCalled());

    await act(async () => {
      onSaved({ sessionId: "scratch-a", spacePath: "/space-a" });
      await Promise.resolve();
    });
    await waitFor(() =>
      expect(useScratchpad.getState().sessionsBySpace["/space-a"]).toBeUndefined(),
    );

    expect(useSessions.getState().activeSpacePath).toBe("/space-b");
    expect(useSessions.getState().activeSessionId).toBe("session-b");
    expect(useNavigationMemory.getState().bySpace["/space-a"].sessionId).toBe("scratch-a");
    expect(setView).not.toHaveBeenCalled();
  });

  it("returns to the workspace only for a foreground save", async () => {
    let onSaved!: (payload: { sessionId: string; spacePath: string }) => void;
    vi.mocked(listenSessionSaved).mockImplementation((callback) => {
      onSaved = callback;
      return Promise.resolve(() => {});
    });
    const setView = vi.fn();
    act(() => {
      useSessions.setState({
        activeSpacePath: "/space-a",
        activeSessionId: null,
      });
      useScratchpad.setState({
        sessionsBySpace: { "/space-a": session("scratch-a", "/space-a") },
      });
    });
    renderHook(() => useSessionSavedListener("scratchpad", setView));
    await waitFor(() => expect(listenSessionSaved).toHaveBeenCalled());

    await act(async () => {
      onSaved({ sessionId: "scratch-a", spacePath: "/space-a" });
      await Promise.resolve();
    });
    await waitFor(() => expect(setView).toHaveBeenCalledWith("workspace"));
    expect(useSessions.getState().activeSessionId).toBe("scratch-a");
    expect(useNavigationMemory.getState().bySpace["/space-a"].sessionId).toBe("scratch-a");
  });
});
