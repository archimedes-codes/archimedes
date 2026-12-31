import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook } from "@testing-library/react";
import {
  listSessions,
  listSpaces,
  listenSessionReceived,
  sessionRecency,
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
