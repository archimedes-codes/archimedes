import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

import App from "./App";
import {
  listSessions,
  listSpaces,
  listenRemoteTargetDisconnected,
  remoteConnect,
  remoteDisconnect,
  remoteGetActiveTarget,
  remoteListTargets,
  sessionRecency,
  taskNumbers,
  type RemoteTargetSummary,
} from "./lib/tauri";
import { useAppBoot } from "./store/appBoot";
import { useRemoteTarget } from "./store/remoteTarget";
import { resetModuleFlags, resetStores } from "./test/resetStores";
import { setAttentionFocusRequest } from "./lib/attentionFocusSignal";
import { setNewSpaceDialogOpen } from "./lib/newSpaceDialogState";

vi.mock("./lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("./lib/tauri");
  const { makeSettings } = await import("./test/fixtures/settings");
  const ok = <T,>(value: T) => vi.fn().mockResolvedValue(value);
  return {
    ...actual,
    listSessions: ok([]),
    listSpaces: ok([]),
    sessionRecency: ok([]),
    taskNumbers: ok([]),
    listSkills: ok([]),
    listAgentDefinitionsForSpace: ok([]),
    listAgentDefinitionReports: ok([]),
    listSpaceListing: ok({ entries: [], truncated: false }),
    listCompletionEntries: ok({ entries: [], truncated: false }),
    listModels: ok([]),
    listTools: ok([]),
    getSettings: ok(makeSettings()),
    saveSettings: ok(undefined),
    getBoard: ok([]),
    getBoardStrict: ok(false),
    getAutoGuards: ok({ maxSteps: null, ceilingUsd: null }),
    listenSessionUpdate: ok(() => {}),
    listenSessionClosed: ok(() => {}),
    listenSessionStalled: ok(() => {}),
    listenSessionTitled: ok(() => {}),
    listenSessionExecutionDirectory: ok(() => {}),
    listenSessionContextDirectory: ok(() => {}),
    listenSessionSaved: ok(() => {}),
    getSessionExecutionDirectory: ok(null),
    getSessionContextDirectory: ok(null),
    getSessionGitSummary: ok(null),
    changeSessionExecutionDirectory: ok({
      sessionId: "s1",
      cwd: "/tmp/accepted",
      outsideSpace: false,
    }),
    listenPermissionRequest: ok(() => {}),
    listenInteractiveRequest: ok(() => {}),
    listenInteractiveRequestClose: ok(() => {}),
    listenInteractiveEvent: ok(() => {}),
    listenSubagentSessionStarted: ok(() => {}),
    listenSubagentClosed: ok(() => {}),
    listenRemoteTargetDisconnected: ok(() => {}),
    listenAttentionAlertClicked: ok(() => {}),
    listenAttentionAlertSound: ok(() => {}),
    raiseAttentionWindow: ok(undefined),
    listenWindowState: ok(() => {}),
    attentionArm: ok(undefined),
    attentionDisarm: ok(undefined),
    externalOpen: ok(undefined),
    remoteListTargets: ok({ targets: [] }),
    remoteGetActiveTarget: ok({ isRemote: false, target: null }),
    remoteConnect: ok(undefined),
    remoteDisconnect: ok(undefined),
    getWindowState: ok({
      isTiled: false,
      isMaximized: false,
      isFullscreen: false,
      native: false,
    }),
  };
});

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    minimize: vi.fn(),
    toggleMaximize: vi.fn(),
    close: vi.fn(),
    isMaximized: vi.fn().mockResolvedValue(false),
    isFullscreen: vi.fn().mockResolvedValue(false),
    onResized: vi.fn().mockResolvedValue(() => {}),
    onMoved: vi.fn().mockResolvedValue(() => {}),
    outerPosition: vi.fn().mockResolvedValue({ x: 0, y: 0 }),
    outerSize: vi.fn().mockResolvedValue({ width: 800, height: 600 }),
  }),
  currentMonitor: vi.fn().mockResolvedValue(null),
}));

const target: RemoteTargetSummary = {
  deviceId: "dev-1",
  name: "Workstation",
  lanAddrs: ["192.168.1.20:43210"],
  // `will` is the disappearance declaration, not a liveness signal.
  will: "offline",
  // A lease far in the future: the target is live.
  expiresAt: "2999-12-23T20:00:00Z",
  tlsSpkiPinSha256: "sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
  isSelf: false,
};

async function flush(): Promise<void> {
  for (let i = 0; i < 8; i += 1) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

beforeEach(() => {
  resetStores();
  resetModuleFlags();
  setNewSpaceDialogOpen(false);
  setAttentionFocusRequest(null);
  useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  vi.mocked(remoteGetActiveTarget).mockResolvedValue({
    isRemote: true,
    target,
  });
  vi.mocked(remoteListTargets).mockResolvedValue({ targets: [target] });
  vi.mocked(remoteConnect).mockResolvedValue(undefined);
  vi.mocked(remoteDisconnect).mockResolvedValue(undefined);
  vi.mocked(listSessions).mockResolvedValue([]);
  vi.mocked(listSpaces).mockResolvedValue([]);
  vi.mocked(sessionRecency).mockResolvedValue([]);
  vi.mocked(taskNumbers).mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("App remote target boot and disconnect races", () => {
  it("does not boot when hydration reports an inconsistent remote payload", async () => {
    vi.mocked(remoteGetActiveTarget).mockResolvedValue({ isRemote: true, target: null });
    const boot = vi.spyOn(useAppBoot.getState(), "retryBoot");

    render(<App />);
    await flush();

    expect(boot).not.toHaveBeenCalled();
    expect(useRemoteTarget.getState().activeTarget).toEqual({ kind: "local" });
    expect(useRemoteTarget.getState().error).toContain("isRemote=true");
    boot.mockRestore();
  });

  it("does not run a stale boot after a superseded hydration", async () => {
    let finishHydration!: (generation: number | null) => void;
    const hydrating = new Promise<number | null>((resolve) => {
      finishHydration = resolve;
    });
    const hydrate = vi
      .spyOn(useRemoteTarget.getState(), "hydrate")
      .mockReturnValue(hydrating);
    const boot = vi.spyOn(useAppBoot.getState(), "retryBoot");
    vi.mocked(remoteConnect).mockRejectedValueOnce("switch failed");

    render(<App />);
    await act(async () => {
      await useRemoteTarget.getState().switchToRemote(target);
    });
    finishHydration(null);
    await flush();

    expect(boot).not.toHaveBeenCalled();
    expect(useRemoteTarget.getState().error).toBe("switch failed");
    hydrate.mockRestore();
    boot.mockRestore();
  });

  it("clears a disconnect notice when a new switch starts", async () => {
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: target.deviceId, name: target.name },
    });
    render(<App />);
    await flush();
    const calls = vi.mocked(listenRemoteTargetDisconnected).mock.calls;
    const onDisconnected = calls[calls.length - 1]?.[0];
    expect(onDisconnected).toBeDefined();

    await act(async () => {
      onDisconnected?.({ deviceId: target.deviceId, reason: "stream ended" });
      await Promise.resolve();
    });
    await waitFor(() => expect(screen.getByTestId("remote-target-disconnected")).toBeTruthy());

    let finishConnect!: () => void;
    vi.mocked(remoteConnect).mockImplementationOnce(
      () => new Promise<void>((resolve) => { finishConnect = resolve; }),
    );
    await act(async () => {
      void useRemoteTarget.getState().switchToRemote(target);
      await Promise.resolve();
    });
    expect(screen.queryByTestId("remote-target-disconnected")).toBeNull();
    finishConnect();
    await flush();
  });

  it("clears a disconnect notice when a deliberate switch completes", async () => {
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: target.deviceId, name: target.name },
    });
    render(<App />);
    await flush();
    const calls = vi.mocked(listenRemoteTargetDisconnected).mock.calls;
    const onDisconnected = calls[calls.length - 1]?.[0];
    await act(async () => {
      onDisconnected?.({ deviceId: target.deviceId, reason: "stream ended" });
      await Promise.resolve();
    });
    await waitFor(() => expect(screen.getByTestId("remote-target-disconnected")).toBeTruthy());

    await act(async () => {
      await useRemoteTarget.getState().switchToRemote(target);
    });
    expect(screen.queryByTestId("remote-target-disconnected")).toBeNull();
  });

  it("clears a disconnect notice when the boot retry nonce changes", async () => {
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: target.deviceId, name: target.name },
    });
    vi.mocked(listSpaces).mockResolvedValue([]);
    render(<App />);
    await flush();
    const calls = vi.mocked(listenRemoteTargetDisconnected).mock.calls;
    const onDisconnected = calls[calls.length - 1]?.[0];
    await act(async () => {
      onDisconnected?.({ deviceId: target.deviceId, reason: "stream ended" });
      await Promise.resolve();
    });
    await waitFor(() => expect(screen.getByTestId("remote-target-disconnected")).toBeTruthy());
    useAppBoot.setState({ error: "boot failed" });
    await waitFor(() => expect(screen.getByTestId("boot-retry")).toBeTruthy());

    fireEvent.click(screen.getByTestId("boot-retry"));
    await flush();
    expect(screen.queryByTestId("remote-target-disconnected")).toBeNull();
  });
});
