// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";

import { getSessionContextDirectory, listenSessionContextDirectory } from "../lib/tauri";
import { useRemoteTarget } from "../store/remoteTarget";
import { useScratchpad } from "../store/scratchpad";
import { useSessions } from "../store/sessions";
import { resetStores } from "../test/resetStores";
import { advanceTargetGeneration, resetTargetGenerationForTests } from "../store/targetGeneration";
import { useSessionContextDirectories } from "./useSessionContextDirectories";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    getSessionContextDirectory: vi.fn(),
    listenSessionContextDirectory: vi.fn(),
    loadHistory: vi.fn().mockResolvedValue({ rows: [], hasMore: false, todos: null }),
    listSessions: vi.fn().mockResolvedValue([]),
  };
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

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
  resetTargetGenerationForTests();
  useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
  vi.clearAllMocks();
  vi.mocked(listenSessionContextDirectory).mockResolvedValue(() => {});
  vi.mocked(getSessionContextDirectory).mockResolvedValue(null);
});

describe("useSessionContextDirectories", () => {
  it("does not let a late pull replace a newer directory event", async () => {
    const read = deferred<string | null>();
    vi.mocked(getSessionContextDirectory).mockReturnValue(read.promise);
    let onContext!: (payload: { sessionId: string; cwd: string }) => void;
    vi.mocked(listenSessionContextDirectory).mockImplementation((callback) => {
      onContext = callback;
      return Promise.resolve(() => {});
    });
    act(() => {
      useSessions.setState({ activeSessionId: "s1", activeSpacePath: "/space-a" });
    });
    const { result } = renderHook(() => useSessionContextDirectories());
    await waitFor(() => expect(getSessionContextDirectory).toHaveBeenCalledWith("s1"));

    act(() => {
      onContext({ sessionId: "s1", cwd: "/new-context" });
    });
    await act(async () => {
      read.resolve("/old-context");
      await read.promise;
    });

    expect(result.current.s1).toBe("/new-context");
  });

  it("does not let a stale target-switch read publish into the new target", async () => {
    const read = deferred<string | null>();
    vi.mocked(getSessionContextDirectory).mockReturnValue(read.promise);
    act(() => {
      useSessions.setState({ activeSessionId: "s1", activeSpacePath: "/space-a" });
    });
    const { result } = renderHook(() => useSessionContextDirectories());
    await waitFor(() => expect(getSessionContextDirectory).toHaveBeenCalledWith("s1"));

    act(() => {
      advanceTargetGeneration();
      useRemoteTarget.setState({
        activeTarget: { kind: "remote", deviceId: "dev-1", name: "Remote" },
        switchNonce: useRemoteTarget.getState().switchNonce + 1,
      });
    });
    await act(async () => {
      read.resolve("/old-context");
      await read.promise;
    });

    expect(result.current.s1).toBeUndefined();
    expect(getSessionContextDirectory).toHaveBeenCalledTimes(1);
  });

  it("hydrates an attached Scratchpad session even when it is not the active session", async () => {
    vi.mocked(getSessionContextDirectory).mockImplementation((sessionId) =>
      Promise.resolve(sessionId === "scratch-1" ? "/scratch-context" : null),
    );
    act(() => {
      useSessions.setState({
        activeSessionId: "main-1",
        activeSpacePath: "/space-a",
      });
      useScratchpad.setState({
        sessionsBySpace: { "/space-a": session("scratch-1", "/space-a") },
      });
    });
    const { result } = renderHook(() => useSessionContextDirectories());

    await waitFor(() => expect(result.current["scratch-1"]).toBe("/scratch-context"));
    expect(getSessionContextDirectory).toHaveBeenCalledWith("scratch-1");
  });

  it("does not pull context directories for a remote target", async () => {
    act(() => {
      useRemoteTarget.setState({
        activeTarget: { kind: "remote", deviceId: "dev-1", name: "Remote" },
      });
      useSessions.setState({ activeSessionId: "remote-1" });
    });
    renderHook(() => useSessionContextDirectories());
    await act(async () => {
      await Promise.resolve();
    });
    expect(getSessionContextDirectory).not.toHaveBeenCalled();
  });
});
