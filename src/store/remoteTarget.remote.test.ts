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
import { resetTargetGenerationForTests } from "./targetGeneration";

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
    resetTargetGenerationForTests();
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

    expect(remoteConnect).toHaveBeenCalledWith("device-b");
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

  it("guards discovery that resolves after a disconnect or replacement target", async () => {
    const otherTarget: RemoteTargetSummary = {
      ...target,
      deviceId: "device-c",
      name: "PC C",
    };
    let resolveDiscovery!: (value: { targets: RemoteTargetSummary[] }) => void;
    vi.mocked(remoteListTargets).mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveDiscovery = resolve;
        }),
    );

    const pending = useRemoteTarget
      .getState()
      .switchToRemoteAndSelectSession("device-b", "arch_remote");

    const { nextTargetGeneration } = await import("./targetGeneration");
    nextTargetGeneration();
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: "device-c", name: "PC C" },
      targets: [otherTarget],
    });
    resolveDiscovery({ targets: [target] });

    await expect(pending).resolves.toBe(false);
    expect(useRemoteTarget.getState().targets).toEqual([otherTarget]);
    expect(useRemoteTarget.getState().activeTarget).toEqual({
      kind: "remote",
      deviceId: "device-c",
      name: "PC C",
    });
    expect(remoteConnect).not.toHaveBeenCalled();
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

  it("guards a late listSessions result against a disconnect during the fetch", async () => {
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: target.deviceId, name: target.name },
      targets: [target],
    });

    // A deferred promise: the fetch resolves only when WE release it.
    let resolveFetch: (rows: Awaited<ReturnType<typeof listSessions>>) => void =
      () => {};
    vi.mocked(listSessions).mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveFetch = resolve;
        }),
    );

    const pending = useRemoteTarget
      .getState()
      .switchToRemoteAndSelectSession("device-b", "arch_remote");

    // While the fetch is in flight, simulate a disconnect: bump the target
    // generation and flip the active target to Local. This is what
    // `switchToLocal` does at its start; we do it directly to avoid the
    // reset/boot orchestration in the test.
    const { nextTargetGeneration } = await import("./targetGeneration");
    nextTargetGeneration();
    useRemoteTarget.setState({ activeTarget: { kind: "local" } });

    // Now release the late fetch result.
    resolveFetch([
      {
        sessionId: "arch_remote",
        cwd: "/w/alpha",
        capabilities: {},
        archived: false,
      },
    ]);

    await expect(pending).resolves.toBe(false);
    // The late result must NOT have opened a session or written history.
    expect(useSessions.getState().activeSessionId).toBeNull();
  });

  it("guards a late listSessions result against a replacement target selection", async () => {
    const otherTarget: RemoteTargetSummary = {
      ...target,
      deviceId: "device-c",
      name: "PC C",
    };
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: target.deviceId, name: target.name },
      targets: [target, otherTarget],
    });

    // A deferred promise for the FIRST target's session list.
    let resolveFetch: (rows: Awaited<ReturnType<typeof listSessions>>) => void =
      () => {};
    vi.mocked(listSessions).mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveFetch = resolve;
        }),
    );

    const pending = useRemoteTarget
      .getState()
      .switchToRemoteAndSelectSession("device-b", "arch_remote");

    // While the fetch is in flight, switch to a DIFFERENT target: bump the
    // generation and change the active target device.
    const { nextTargetGeneration } = await import("./targetGeneration");
    nextTargetGeneration();
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: "device-c", name: "PC C" },
    });

    // Release the late fetch result from the OLD target.
    resolveFetch([
      {
        sessionId: "arch_remote",
        cwd: "/w/alpha",
        capabilities: {},
        archived: false,
      },
    ]);

    await expect(pending).resolves.toBe(false);
    // The late result must NOT have opened a session in the new target.
    expect(useSessions.getState().activeSessionId).toBeNull();
  });

  it("does not run Local post-boot taskNumbers or loadModels when switchToLocal is superseded", async () => {
    let resolveSpaces!: (value: Awaited<ReturnType<typeof listSpaces>>) => void;
    vi.mocked(listSpaces).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveSpaces = resolve;
        }),
    );
    useRemoteTarget.setState({
      activeTarget: {
        kind: "remote",
        deviceId: target.deviceId,
        name: target.name,
      },
      targets: [target],
    });

    const switching = useRemoteTarget.getState().switchToLocal();
    await new Promise((r) => setTimeout(r, 0));
    const { nextTargetGeneration } = await import("./targetGeneration");
    nextTargetGeneration();
    resolveSpaces([]);
    await switching;

    expect(taskNumbers).not.toHaveBeenCalled();
    expect(listModels).not.toHaveBeenCalled();
  });

  it("does not leak a fallback error onto a superseding target when switchToRemoteAndSelectSession is superseded mid-flight", async () => {
    let resolveConnect!: () => void;
    vi.mocked(remoteConnect).mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          resolveConnect = resolve;
        }),
    );
    useRemoteTarget.setState({ targets: [target] });

    const pending = useRemoteTarget
      .getState()
      .switchToRemoteAndSelectSession("device-b", "arch_remote");
    await new Promise((r) => setTimeout(r, 0));

    // Supersede the in-flight remote switch with a forced switch back to Local.
    await useRemoteTarget.getState().switchToLocal(true);
    expect(useRemoteTarget.getState().activeTarget).toEqual({ kind: "local" });
    expect(useRemoteTarget.getState().error).toBeNull();

    // Now let the superseded remoteConnect resolve.
    resolveConnect();
    await expect(pending).resolves.toBe(false);

    // The superseding target must remain clean with error === null.
    expect(useRemoteTarget.getState().activeTarget).toEqual({ kind: "local" });
    expect(useRemoteTarget.getState().error).toBeNull();
  });
});
