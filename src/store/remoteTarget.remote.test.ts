import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    remoteConnect: vi.fn(),
    remoteDisconnect: vi.fn(),
    remoteGetActiveTarget: vi.fn(),
    remoteListTargets: vi.fn(),
    listSessions: vi.fn(),
    listSpaces: vi.fn(),
    sessionRecency: vi.fn(),
    taskNumbers: vi.fn(),
    listModels: vi.fn(),
    loadHistory: vi.fn(),
  };
});

import {
  listSessions,
  listSpaces,
  sessionRecency,
  taskNumbers,
  listModels,
  loadHistory,
  remoteConnect,
  remoteGetActiveTarget,
  remoteListTargets,
  type RemoteTargetSummary,
} from "../lib/tauri";
import { useRemoteTarget } from "./remoteTarget";
import { useSessions } from "./sessions";
import { resetStores } from "../test/resetStores";

const target: RemoteTargetSummary = {
  deviceId: "device-b",
  name: "PC B",
  lanAddrs: ["192.168.1.2:1234"],
  will: "offline",
  expiresAt: "2999-01-01T00:00:00Z",
  isSelf: false,
};

describe("switchToRemoteAndSelectSession", () => {
  beforeEach(() => {
    resetStores();
    useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
    vi.clearAllMocks();
    vi.mocked(remoteListTargets).mockResolvedValue({ targets: [target] });
    vi.mocked(remoteGetActiveTarget).mockResolvedValue({
      isRemote: false,
      target: null,
    });
    vi.mocked(remoteConnect).mockResolvedValue(undefined);
    vi.mocked(listSessions).mockResolvedValue([]);
    vi.mocked(listSpaces).mockResolvedValue([]);
    vi.mocked(sessionRecency).mockResolvedValue([]);
    vi.mocked(taskNumbers).mockResolvedValue([]);
    vi.mocked(listModels).mockResolvedValue([]);
    vi.mocked(loadHistory).mockResolvedValue({ rows: [], hasMore: false, todos: null });
  });

  it("connects to the badge device and selects its live session", async () => {
    useRemoteTarget.setState({ targets: [target] });
    useSessions.setState({
      historySessions: [
        {
          sessionId: "arch_remote",
          cwd: "/w/alpha",
          capabilities: {},
          archived: false,
        },
      ],
    });

    await expect(
      useRemoteTarget
        .getState()
        .switchToRemoteAndSelectSession("device-b", "arch_remote"),
    ).resolves.toBe(true);

    expect(remoteConnect).toHaveBeenCalledWith("device-b", "192.168.1.2:1234");
    expect(useSessions.getState().activeSessionId).toBe("arch_remote");
  });

  it("surfaces a failed switch instead of selecting a session", async () => {
    useRemoteTarget.setState({ targets: [target] });
    vi.mocked(remoteConnect).mockRejectedValue(new Error("dial failed"));

    await expect(
      useRemoteTarget
        .getState()
        .switchToRemoteAndSelectSession("device-b", "arch_remote"),
    ).resolves.toBe(false);

    expect(useRemoteTarget.getState().error).toBe("dial failed");
    expect(useSessions.getState().activeSessionId).toBeNull();
    expect(listSessions).not.toHaveBeenCalled();
  });

  it("surfaces a rejected switchToRemote call", async () => {
    useRemoteTarget.setState({
      targets: [target],
      switchToRemote: vi.fn().mockRejectedValue(new Error("switch rejected")),
    });

    await expect(
      useRemoteTarget
        .getState()
        .switchToRemoteAndSelectSession("device-b", "arch_remote"),
    ).resolves.toBe(false);

    expect(useRemoteTarget.getState().error).toBe("switch rejected");
    expect(useSessions.getState().activeSessionId).toBeNull();
  });

  it("sets a visible error when the switch does not activate the requested target", async () => {
    useRemoteTarget.setState({
      targets: [target],
      switchToRemote: vi.fn().mockResolvedValue(undefined),
    });

    await expect(
      useRemoteTarget
        .getState()
        .switchToRemoteAndSelectSession("device-b", "arch_remote"),
    ).resolves.toBe(false);

    expect(useRemoteTarget.getState().error).toContain("device-b");
    expect(useSessions.getState().activeSessionId).toBeNull();
  });

  it("reads the target session list when the session is not cached", async () => {
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: target.deviceId, name: target.name },
      targets: [target],
    });
    vi.mocked(listSessions).mockResolvedValue([
      {
        sessionId: "arch_remote",
        cwd: "/w/alpha",
        capabilities: {},
        archived: false,
      },
    ]);

    await expect(
      useRemoteTarget
        .getState()
        .switchToRemoteAndSelectSession("device-b", "arch_remote"),
    ).resolves.toBe(true);

    expect(listSessions).toHaveBeenCalledWith(true);
    expect(useSessions.getState().activeSessionId).toBe("arch_remote");
  });
});
