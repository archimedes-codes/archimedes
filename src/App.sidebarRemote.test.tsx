// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";

import App from "./App";
import {
  getSessionContextDirectory,
  listSessions,
  listSpaces,
  remoteGetActiveTarget,
  remoteListTargets,
  scratchpadEnsureSession,
  sessionRecency,
  startSession,
  taskNumbers,
  type RemoteTargetSummary,
} from "./lib/tauri";
import { useNavigationMemory } from "./store/navigationMemory";
import { useRemoteTarget } from "./store/remoteTarget";
import { useSessions } from "./store/sessions";
import { resetModuleFlags, resetStores } from "./test/resetStores";
import { setNewSpaceDialogOpen } from "./lib/newSpaceDialogState";

const target: RemoteTargetSummary = {
  deviceId: "dev-1",
  name: "Workstation",
  lanAddrs: [],
  will: "offline",
  expiresAt: "2999-12-23T20:00:00Z",
  tlsSpkiPinSha256: "sha256:test",
  isSelf: false,
};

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
    startSession: ok({
      sessionId: "remote-session",
      cwd: "/remote/space",
      capabilities: {},
      archived: false,
    }),
    scratchpadEnsureSession: ok(null),
    loadHistory: ok({ rows: [], hasMore: false, todos: null }),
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
    getSessionContextDirectory: ok(null),
    getSessionExecutionDirectory: ok(null),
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
    outerPosition: { x: 0, y: 0 },
    outerSize: { width: 800, height: 600 },
  }),
  currentMonitor: vi.fn().mockResolvedValue(null),
}));

vi.mock("./components/TasksBoard", () => ({
  default: () => <div data-testid="tasks-board" />,
}));

vi.mock("./components/workflows/WorkflowsCanvas", () => ({
  default: () => <div data-testid="workflows-canvas" />,
}));

vi.mock("./components/settings/SettingsPage", () => ({
  default: ({ onReturnToWorkspace }: { onReturnToWorkspace: () => void }) => (
    <button type="button" onClick={onReturnToWorkspace}>
      Return from settings
    </button>
  ),
}));

vi.mock("./components/chat/ScratchpadWorkspace", async () => {
  const [{ useEffect }, { useScratchpad }, { useSessions }] = await Promise.all([
    import("react"),
    import("./store/scratchpad"),
    import("./store/sessions"),
  ]);
  return {
    default: () => {
      const spacePath = useSessions((state) => state.activeSpacePath);
      const ensureSession = useScratchpad((state) => state.ensureSession);
      useEffect(() => {
        if (spacePath) void ensureSession(spacePath);
      }, [ensureSession, spacePath]);
      return <div data-testid="scratchpad-workspace" />;
    },
  };
});

vi.mock("./components/ChatStream", () => ({
  default: () => <div data-testid="chat-stream" />,
}));

vi.mock("./components/SidePane", () => ({
  default: () => <div data-testid="side-pane" />,
}));

vi.mock("./components/SubagentDetailHost", () => ({ default: () => null }));
vi.mock("./components/SubagentModals", () => ({ SubagentModals: () => null }));
vi.mock("./components/chat/ChatSidebar", () => ({ default: () => null }));
vi.mock("./components/chat/ChatWorkspace", () => ({ default: () => null }));
vi.mock("./components/NewSpaceDialog", () => ({ default: () => null }));
vi.mock("./components/EnterWorktreeDialog", () => ({ default: () => null }));
vi.mock("./components/WorktreeSidePaneAction", () => ({ default: () => null }));
vi.mock("./components/SpaceTabs", () => ({
  default: () => <div data-testid="space-tabs" />,
}));
vi.mock("./hooks/useAttentionAlert", () => ({ useAttentionAlert: () => {} }));
vi.mock("./hooks/useAttentionAlertSound", () => ({
  useAttentionAlertSound: () => {},
}));
vi.mock("./hooks/useAttentionAlertClick", () => ({
  useAttentionAlertClick: () => {},
}));
vi.mock("./hooks/useSessionTitleRecovery", () => ({
  useSessionTitleRecovery: () => {},
}));

async function flush(): Promise<void> {
  for (let i = 0; i < 8; i += 1) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

function seedLocalSpace(): void {
  act(() => {
    useSessions.setState({
      spaces: [
        { path: "/remote/space", createdAt: 1, lastOpenedAt: 1, trusted: true },
      ],
      activeSpacePath: "/remote/space",
      activeSessionId: null,
    });
  });
}

function setRemote(active: boolean): void {
  vi.mocked(remoteGetActiveTarget).mockResolvedValue(
    active ? { isRemote: true, target } : { isRemote: false, target: null },
  );
  act(() => {
    useRemoteTarget.setState((state) => ({
      activeTarget: active
        ? { kind: "remote", deviceId: target.deviceId, name: target.name }
        : { kind: "local" },
      switchNonce: state.switchNonce + 1,
    }));
  });
}

function modeButton(name: string): HTMLElement {
  return within(screen.getByTestId("mode-switcher")).getByRole("button", {
    name,
  });
}

beforeEach(() => {
  resetStores();
  resetModuleFlags();
  setNewSpaceDialogOpen(false);
  useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
  vi.clearAllMocks();
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  vi.mocked(remoteGetActiveTarget).mockResolvedValue({
    isRemote: false,
    target: null,
  });
  vi.mocked(remoteListTargets).mockResolvedValue({ targets: [target] });
  vi.mocked(listSessions).mockResolvedValue([]);
  vi.mocked(listSpaces).mockResolvedValue([]);
  vi.mocked(sessionRecency).mockResolvedValue([]);
  vi.mocked(taskNumbers).mockResolvedValue([]);
  vi.mocked(startSession).mockResolvedValue({
    sessionId: "remote-session",
    cwd: "/remote/space",
    capabilities: {},
    archived: false,
  });
  vi.mocked(scratchpadEnsureSession).mockResolvedValue({
    sessionId: "scratchpad-session",
    cwd: "/remote/space",
    capabilities: {},
    archived: false,
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("App session context hydration", () => {
  it("does not call the local context-directory command for an active remote Session", async () => {
    setRemote(true);
    seedLocalSpace();
    act(() => {
      useSessions.setState({ activeSessionId: "remote-session" });
    });
    render(<App />);
    await flush();

    expect(getSessionContextDirectory).not.toHaveBeenCalled();
  });
});

describe("App remote New Session routing", () => {
  it("starts a target-backed session from the sidebar instead of opening the local Scratchpad", async () => {
    setRemote(true);
    seedLocalSpace();
    render(<App />);
    await flush();
    seedLocalSpace();

    fireEvent.click(screen.getByRole("button", { name: "New Session" }));
    await flush();

    expect(startSession).toHaveBeenCalledWith("/remote/space");
    expect(scratchpadEnsureSession).not.toHaveBeenCalled();
    expect(screen.queryByTestId("scratchpad-workspace")).toBeNull();
  });

  it.each([{ metaKey: true }, { ctrlKey: true }])(
    "starts a target-backed session from the app chord (%o)",
    async (modifier) => {
      setRemote(true);
      seedLocalSpace();
      render(<App />);
      await flush();
      seedLocalSpace();

      fireEvent.keyDown(document.body, { key: "n", ...modifier });
      await flush();

      expect(startSession).toHaveBeenCalledWith("/remote/space");
      expect(scratchpadEnsureSession).not.toHaveBeenCalled();
      expect(screen.queryByTestId("scratchpad-workspace")).toBeNull();
    },
  );

  it("preserves the local Scratchpad behavior", async () => {
    setRemote(false);
    seedLocalSpace();
    render(<App />);
    await flush();
    seedLocalSpace();

    fireEvent.click(screen.getByRole("button", { name: "New Session" }));
    await flush();

    expect(screen.getByTestId("scratchpad-workspace")).toBeTruthy();
    expect(scratchpadEnsureSession).toHaveBeenCalledWith("/remote/space");
    expect(startSession).not.toHaveBeenCalled();
  });

  it("clamps a local Scratchpad when the target becomes Remote", async () => {
    setRemote(false);
    seedLocalSpace();
    render(<App />);
    await flush();
    seedLocalSpace();

    fireEvent.click(screen.getByRole("button", { name: "New Session" }));
    expect(screen.getByTestId("scratchpad-workspace")).toBeTruthy();

    setRemote(true);
    await flush();

    expect(screen.queryByTestId("scratchpad-workspace")).toBeNull();
    expect(screen.getByTestId("chat-stream")).toBeTruthy();
  });

  it("does not open the local Scratchpad from navigation memory on Remote", async () => {
    setRemote(true);
    seedLocalSpace();
    render(<App />);
    await flush();
    seedLocalSpace();

    act(() => {
      useNavigationMemory.getState().requestOpenScratchpad("/remote/space");
    });
    await flush();

    expect(screen.queryByTestId("scratchpad-workspace")).toBeNull();
    expect(screen.getByTestId("chat-stream")).toBeTruthy();
    expect(scratchpadEnsureSession).not.toHaveBeenCalled();
  });

  it("clamps a remembered local Scratchpad when switching Spaces on Remote", async () => {
    setRemote(false);
    seedLocalSpace();
    render(<App />);
    await flush();
    seedLocalSpace();

    act(() => {
      useSessions.setState({
        spaces: [
          { path: "/remote/space", createdAt: 1, lastOpenedAt: 1, trusted: true },
          { path: "/other", createdAt: 1, lastOpenedAt: 1, trusted: true },
        ],
        activeSpacePath: "/remote/space",
        activeSessionId: null,
      });
      useNavigationMemory.getState().rememberSpaceView("/other", "scratchpad");
    });
    setRemote(true);
    act(() => {
      useSessions.getState().selectSpace("/other");
    });
    await flush();

    expect(screen.queryByTestId("scratchpad-workspace")).toBeNull();
    expect(screen.getByTestId("chat-stream")).toBeTruthy();
  });
});

describe("App Settings restoration on Remote", () => {
  const exits = [
    {
      name: "mode selection",
      exit: () => fireEvent.click(modeButton("Spaces")),
    },
    {
      name: "settings toggle",
      exit: () => fireEvent.click(modeButton("Settings")),
    },
    {
      name: "SettingsPage return",
      exit: () =>
        fireEvent.click(screen.getByRole("button", { name: "Return from settings" })),
    },
  ];

  async function openSettingsFromLocalView(view: "board" | "workflows"): Promise<void> {
    cleanup();
    resetStores();
    resetModuleFlags();
    setRemote(false);
    seedLocalSpace();
    render(<App />);
    await flush();
    seedLocalSpace();

    fireEvent.click(
      screen.getByRole("button", {
        name: view === "board" ? "Tasks" : "Workflows",
      }),
    );
    fireEvent.click(modeButton("Settings"));
    expect(useNavigationMemory.getState().viewBeforeSettings).toBe(view);
  }

  it.each([
    ...(["board", "workflows"] as const).flatMap((view) =>
      exits.map((exit) => ({ view, exit })),
    ),
  ])("clamps the local $view view on Remote through $exit.name", async ({ view, exit }) => {
    await openSettingsFromLocalView(view);
    setRemote(true);

    exit.exit();

    expect(
      screen.queryByTestId(view === "board" ? "tasks-board" : "workflows-canvas"),
    ).toBeNull();
    expect(screen.getByTestId("chat-stream")).toBeTruthy();
  });

  it.each([
    ...(["board", "workflows"] as const).flatMap((view) =>
      exits.map((exit) => ({ view, exit })),
    ),
  ])("preserves a valid local $view view through $exit.name", async ({ view, exit }) => {
    await openSettingsFromLocalView(view);

    exit.exit();

    expect(
      screen.getByTestId(view === "board" ? "tasks-board" : "workflows-canvas"),
    ).toBeTruthy();
  });
});
