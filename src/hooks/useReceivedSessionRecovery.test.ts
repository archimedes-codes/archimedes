import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook } from "@testing-library/react";
import {
  listSessions,
  listSpaces,
  listenSessionReceived,
  loadHistory,
  sessionRecency,
  type HistoryPage,
} from "../lib/tauri";
import type { SessionInfo } from "../lib/tauri";
import { useReceivedSessionRecovery } from "./useReceivedSessionRecovery";
import { useSessions } from "../store/sessions";
import { useRemoteTarget } from "../store/remoteTarget";
import { useAppMode } from "../store/appMode";
import { useAppBoot } from "../store/appBoot";
import { resetStores } from "../test/resetStores";
import {
  advanceTargetGeneration,
  resetTargetGenerationForTests,
} from "../store/targetGeneration";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    listSessions: vi.fn().mockResolvedValue([]),
    listSpaces: vi.fn().mockResolvedValue([]),
    sessionRecency: vi.fn().mockResolvedValue([]),
    loadHistory: vi.fn().mockResolvedValue({ rows: [], hasMore: false, todos: null }),
    listenSessionReceived: vi.fn(),
  };
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const session = (
  sessionId: string,
  overrides: Partial<SessionInfo> & { isLive?: boolean } = {},
): SessionInfo & { isLive?: boolean } => ({
  sessionId,
  cwd: "/tmp/project",
  capabilities: {},
  archived: false,
  ...overrides,
});

let receiveCallback: ((payload: { sessionId: string }) => void) | undefined;

async function emitReceived(sessionId: string): Promise<void> {
  await act(async () => {
    receiveCallback?.({ sessionId });
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
}

beforeEach(() => {
  resetStores();
  resetTargetGenerationForTests();
  useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
  receiveCallback = undefined;
  vi.mocked(listSessions).mockReset().mockResolvedValue([]);
  vi.mocked(listSpaces).mockReset().mockResolvedValue([]);
  vi.mocked(sessionRecency).mockReset().mockResolvedValue([]);
  vi.mocked(loadHistory).mockReset().mockResolvedValue({
    rows: [],
    hasMore: false,
    todos: null,
  });
  vi.mocked(listenSessionReceived).mockReset().mockImplementation((callback) => {
    receiveCallback = callback;
    return Promise.resolve(() => {});
  });
  useSessions.setState({
    spaces: [{ path: "/tmp/project", createdAt: 0, lastOpenedAt: 0, trusted: true }],
  });
});

afterEach(() => {
  resetStores();
});

describe("useReceivedSessionRecovery", () => {
  it("refreshes through boot and opens the session received from another device", async () => {
    vi.mocked(listSessions).mockResolvedValue([session("received-1")]);
    vi.mocked(listSpaces).mockResolvedValue([
      { path: "/tmp/project", createdAt: 0, lastOpenedAt: 0, trusted: true },
    ]);
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    await emitReceived("received-1");

    expect(listSessions).toHaveBeenCalledWith(true);
    expect(useSessions.getState().historySessions.map((row) => row.sessionId)).toEqual([
      "received-1",
    ]);
    expect(useSessions.getState().activeSessionId).toBe("received-1");
    expect(useSessions.getState().activeSpacePath).toBe("/tmp/project");
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(1);
  });

  it("reloads a transferred transcript even when the session was already cached", async () => {
    const cached = session("received-cached");
    useSessions.setState({
      sessions: [cached],
      messages: {
        "received-cached": [{ kind: "user", text: "old message", at: 1 }],
      },
      history: {
        "received-cached": {
          oldestRowId: 1,
          hasMore: false,
          loadingMore: false,
          generation: 1,
          epoch: 0,
        },
      },
    });
    vi.mocked(listSessions).mockResolvedValue([{ ...cached, isLive: true }]);
    vi.mocked(loadHistory).mockResolvedValue({
      rows: [
        {
          id: 2,
          sessionId: "received-cached",
          kind: "user",
          messageKey: null,
          payloadJson: JSON.stringify({ text: "new message" }),
          createdAt: 2,
        },
      ],
      hasMore: false,
      todos: null,
    });
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    await emitReceived("received-cached");
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(loadHistory).toHaveBeenCalledWith("received-cached", { limit: 400 });
    expect(useSessions.getState().messages["received-cached"]).toEqual([
      expect.objectContaining({ text: "new message" }),
    ]);
  });

  it("loads a transferred transcript once when no transcript is cached", async () => {
    vi.mocked(listSessions).mockResolvedValue([session("received-uncached")]);
    vi.mocked(listSpaces).mockResolvedValue([
      { path: "/tmp/project", createdAt: 0, lastOpenedAt: 0, trusted: true },
    ]);
    vi.mocked(loadHistory).mockResolvedValue({
      rows: [
        {
          id: 2,
          sessionId: "received-uncached",
          kind: "user",
          messageKey: null,
          payloadJson: JSON.stringify({ text: "persisted message" }),
          createdAt: 2,
        },
      ],
      hasMore: false,
      todos: null,
    });
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    await emitReceived("received-uncached");
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(loadHistory).toHaveBeenCalledTimes(1);
    expect(useSessions.getState().messages["received-uncached"]).toEqual([
      expect.objectContaining({ text: "persisted message" }),
    ]);
  });

  it("coalesces simultaneous notifications for the same session", async () => {
    vi.mocked(listSessions).mockResolvedValue([session("received-twice")]);
    vi.mocked(listSpaces).mockResolvedValue([
      { path: "/tmp/project", createdAt: 0, lastOpenedAt: 0, trusted: true },
    ]);
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    await act(async () => {
      receiveCallback?.({ sessionId: "received-twice" });
      receiveCallback?.({ sessionId: "received-twice" });
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(listSessions).toHaveBeenCalledTimes(1);
    expect(loadHistory).toHaveBeenCalledTimes(1);
  });

  it("keeps a live message that arrives while the transferred transcript reloads", async () => {
    const cached = session("received-live-tail");
    useSessions.setState({
      sessions: [cached],
      messages: {
        "received-live-tail": [{ kind: "user", text: "old message", at: 1 }],
      },
      history: {
        "received-live-tail": {
          oldestRowId: 1,
          hasMore: false,
          loadingMore: false,
          generation: 1,
          epoch: 0,
        },
      },
    });
    vi.mocked(listSessions).mockResolvedValue([{ ...cached, isLive: true }]);
    const history = deferred<HistoryPage>();
    vi.mocked(loadHistory).mockReturnValue(history.promise);
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    receiveCallback?.({ sessionId: "received-live-tail" });
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    useSessions.getState().addUserMessage("received-live-tail", "live message");

    await act(async () => {
      history.resolve({
        rows: [
          {
            id: 2,
            sessionId: "received-live-tail",
            kind: "user",
            messageKey: null,
            payloadJson: JSON.stringify({ text: "new message" }),
            createdAt: 2,
          },
        ],
        hasMore: false,
        todos: null,
      });
      await history.promise;
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(useSessions.getState().messages["received-live-tail"]).toEqual([
      expect.objectContaining({ text: "new message" }),
      expect.objectContaining({ text: "live message" }),
    ]);
  });

  it("does not apply a transferred history page after a target switch", async () => {
    const cached = session("received-switch-history");
    useSessions.setState({
      sessions: [cached],
      messages: {
        "received-switch-history": [{ kind: "user", text: "old message", at: 1 }],
      },
      history: {
        "received-switch-history": {
          oldestRowId: 1,
          hasMore: false,
          loadingMore: false,
          generation: 1,
          epoch: 0,
        },
      },
    });
    vi.mocked(listSessions).mockResolvedValue([{ ...cached, isLive: true }]);
    const history = deferred<HistoryPage>();
    vi.mocked(loadHistory).mockReturnValue(history.promise);
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    receiveCallback?.({ sessionId: "received-switch-history" });
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    await act(async () => {
      useRemoteTarget.setState({
        activeTarget: { kind: "remote", deviceId: "target", name: "Target" },
      });
      advanceTargetGeneration();
      useSessions.setState({ activeSessionId: null });
      history.resolve({
        rows: [
          {
            id: 2,
            sessionId: "received-switch-history",
            kind: "user",
            messageKey: null,
            payloadJson: JSON.stringify({ text: "new message" }),
            createdAt: 2,
          },
        ],
        hasMore: false,
        todos: null,
      });
      await history.promise;
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(useSessions.getState().activeSessionId).toBeNull();
    expect(useSessions.getState().messages["received-switch-history"]).toEqual([
      expect.objectContaining({ text: "old message" }),
    ]);
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(0);
  });

  it("keeps recovery as the sole owner of history when an in-flight boot auto-opens", async () => {
    const boot = deferred<SessionInfo[]>();
    const history = deferred<HistoryPage>();
    vi.mocked(listSessions).mockReturnValue(boot.promise);
    vi.mocked(listSpaces).mockResolvedValue([
      { path: "/tmp/project", createdAt: 0, lastOpenedAt: 0, trusted: true },
    ]);
    vi.mocked(loadHistory).mockReturnValue(history.promise);
    const initialBoot = useAppBoot.getState().retryBoot();
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    receiveCallback?.({ sessionId: "received-join" });
    await act(async () => {
      boot.resolve([session("received-join")]);
      await boot.promise;
      await initialBoot;
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(useSessions.getState().activeSessionId).toBe("received-join");
    expect(loadHistory).toHaveBeenCalledTimes(1);
    await act(async () => {
      history.resolve({ rows: [], hasMore: false, todos: null });
      await history.promise;
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(1);
  });

  it("does not request mode changes or navigation after a same-target session switch", async () => {
    const cached = session("received-navigation-switch");
    const other = session("other-session", { cwd: "/tmp/other" });
    useSessions.setState({
      sessions: [cached],
      historySessions: [other],
      spaces: [
        { path: "/tmp/project", createdAt: 0, lastOpenedAt: 0, trusted: true },
        { path: "/tmp/other", createdAt: 0, lastOpenedAt: 0, trusted: true },
      ],
      messages: {
        "received-navigation-switch": [
          { kind: "user", text: "old message", at: 1 },
        ],
      },
      history: {
        "received-navigation-switch": {
          oldestRowId: 1,
          hasMore: false,
          loadingMore: false,
          generation: 1,
          epoch: 0,
        },
      },
    });
    vi.mocked(listSessions).mockResolvedValue([{ ...cached, isLive: true }, other]);
    const history = deferred<HistoryPage>();
    vi.mocked(loadHistory).mockReturnValue(history.promise);
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    receiveCallback?.({ sessionId: "received-navigation-switch" });
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    await act(async () => {
      useSessions.getState().openSession("other-session");
      history.resolve({ rows: [], hasMore: false, todos: null });
      await history.promise;
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(useSessions.getState().activeSessionId).toBe("other-session");
    expect(loadHistory).toHaveBeenCalledTimes(2);
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(0);
  });

  it("preserves sticky live+archived membership during the refresh", async () => {
    const row = session("archived-live", { archived: true, isLive: true });
    useSessions.setState({ sessions: [row], archivedSessions: [row] });
    vi.mocked(listSessions).mockResolvedValue([row]);
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    await emitReceived("archived-live");

    expect(useSessions.getState().sessions.map((item) => item.sessionId)).toContain("archived-live");
    expect(useSessions.getState().archivedSessions.map((item) => item.sessionId)).toContain("archived-live");
  });

  it("opens the received session in Spaces even when Chat mode is active", async () => {
    useAppMode.getState().applyLaunchMode("chat");
    vi.mocked(listSessions).mockResolvedValue([session("received-chat")]);
    vi.mocked(listSpaces).mockResolvedValue([
      { path: "/tmp/project", createdAt: 0, lastOpenedAt: 0, trusted: true },
    ]);
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    await emitReceived("received-chat");

    expect(useSessions.getState().activeSessionId).toBe("received-chat");
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(useAppMode.getState().modeChosen).toBe(false);
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(1);
  });

  it("recovers after a newer auto-opening boot supersedes the transfer refresh", async () => {
    const first = deferred<SessionInfo[]>();
    vi.mocked(listSessions)
      .mockReturnValueOnce(first.promise)
      .mockResolvedValue([session("received-superseded")]);
    vi.mocked(listSpaces).mockResolvedValue([
      { path: "/tmp/project", createdAt: 0, lastOpenedAt: 0, trusted: true },
    ]);
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    let newerBoot: Promise<boolean | null> | undefined;
    await act(async () => {
      newerBoot = useAppBoot.getState().retryBoot();
      await Promise.resolve();
      receiveCallback?.({ sessionId: "received-superseded" });
      await Promise.resolve();
      newerBoot = useAppBoot.getState().retryBoot(true);
      await Promise.resolve();
    });

    await act(async () => {
      first.resolve([session("received-superseded")]);
      await first.promise;
      await Promise.resolve();
      await Promise.resolve();
    });
    await act(async () => {
      await newerBoot;
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(listSessions).toHaveBeenCalledTimes(2);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(useSessions.getState().activeSessionId).toBe("received-superseded");
    expect(loadHistory).toHaveBeenCalledWith("received-superseded", { limit: 400 });
    expect(loadHistory).toHaveBeenCalledTimes(1);
  });

  it("reloads once when boot auto-opened before the transfer notification", async () => {
    const row = session("received-before-reload");
    vi.mocked(listSessions).mockResolvedValue([row]);
    vi.mocked(listSpaces).mockResolvedValue([
      { path: "/tmp/project", createdAt: 0, lastOpenedAt: 0, trusted: true },
    ]);
    const history = deferred<HistoryPage>();
    vi.mocked(loadHistory).mockImplementation(() => history.promise);
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    await act(async () => {
      await useAppBoot.getState().retryBoot();
      await Promise.resolve();
    });
    expect(useSessions.getState().activeSessionId).toBe("received-before-reload");
    expect(loadHistory).toHaveBeenCalledTimes(1);

    receiveCallback?.({ sessionId: "received-before-reload" });
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(loadHistory).toHaveBeenCalledTimes(2);
    expect(loadHistory).toHaveBeenLastCalledWith("received-before-reload", {
      limit: 400,
    });
  });

  it("keeps one history load through three overlapping boot runs", async () => {
    const reads = [
      deferred<SessionInfo[]>(),
      deferred<SessionInfo[]>(),
      deferred<SessionInfo[]>(),
    ];
    let readIndex = 0;
    vi.mocked(listSessions).mockImplementation(() => {
      const read = reads[Math.min(readIndex, reads.length - 1)];
      readIndex += 1;
      return read.promise;
    });
    vi.mocked(listSpaces).mockResolvedValue([
      { path: "/tmp/project", createdAt: 0, lastOpenedAt: 0, trusted: true },
    ]);
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    const firstBoot = useAppBoot.getState().retryBoot();
    receiveCallback?.({ sessionId: "received-three" });
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    const secondBoot = useAppBoot.getState().retryBoot(true);
    const thirdBoot = useAppBoot.getState().retryBoot(true);
    const row = session("received-three");

    await act(async () => {
      for (const read of reads) read.resolve([row]);
      await Promise.all([firstBoot, secondBoot, thirdBoot]);
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(listSessions).toHaveBeenCalledTimes(3);
    expect(loadHistory).toHaveBeenCalledTimes(1);
    expect(loadHistory).toHaveBeenCalledWith("received-three", { limit: 400 });
    expect(useSessions.getState().activeSessionId).toBe("received-three");
  });

  it("does not supersede an in-flight boot when a transfer arrives", async () => {
    let releaseBoot: (() => void) | undefined;
    const bootPending = new Promise<void>((resolve) => {
      releaseBoot = resolve;
    });
    vi.mocked(listSessions)
      .mockReturnValueOnce(bootPending.then(() => [session("received-boot")]))
      .mockResolvedValue([session("received-boot")]);
    const initialBoot = useAppBoot.getState().retryBoot();
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    await emitReceived("received-boot");
    releaseBoot?.();
    await act(async () => {
      await initialBoot;
    });

    expect(useSessions.getState().activeSessionId).toBe("received-boot");
    expect(listSessions).toHaveBeenCalledTimes(1);
  });

  it("refreshes again when an in-flight boot predates the transfer", async () => {
    let releaseBoot: (() => void) | undefined;
    const bootPending = new Promise<void>((resolve) => {
      releaseBoot = resolve;
    });
    vi.mocked(listSessions)
      .mockReturnValueOnce(bootPending.then(() => []))
      .mockResolvedValue([session("received-late")]);
    const initialBoot = useAppBoot.getState().retryBoot();
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    await emitReceived("received-late");
    await act(async () => {
      releaseBoot?.();
      await initialBoot;
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(useSessions.getState().activeSessionId).toBe("received-late");
    expect(listSessions).toHaveBeenCalledTimes(2);
  });

  it("does not open a local transfer while another remote target is active", async () => {
    useRemoteTarget.setState({ activeTarget: { kind: "remote", deviceId: "target", name: "Target" } });
    vi.mocked(listSessions).mockResolvedValue([session("remote-received")]);
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    await emitReceived("remote-received");

    expect(listSessions).not.toHaveBeenCalled();
    expect(useSessions.getState().activeSessionId).toBeNull();
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(0);
  });

  it("does not open a stale local transfer after a target switch during refresh", async () => {
    let releaseBoot: (() => void) | undefined;
    const bootPending = new Promise<void>((resolve) => {
      releaseBoot = resolve;
    });
    vi.mocked(listSessions).mockReturnValue(
      bootPending.then(() => [session("received-stale")]),
    );
    renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});
    receiveCallback?.({ sessionId: "received-stale" });

    await act(async () => {
      useRemoteTarget.setState({
        activeTarget: { kind: "remote", deviceId: "target", name: "Target" },
      });
      advanceTargetGeneration();
      releaseBoot?.();
      await bootPending;
    });

    expect(useSessions.getState().activeSessionId).toBeNull();
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(0);
  });

  it("unlistens when the recovery hook unmounts", async () => {
    const unlisten = vi.fn();
    vi.mocked(listenSessionReceived).mockResolvedValue(unlisten);
    const { unmount } = renderHook(() => useReceivedSessionRecovery());
    await act(async () => {});

    unmount();

    expect(unlisten).toHaveBeenCalledOnce();
  });
});
