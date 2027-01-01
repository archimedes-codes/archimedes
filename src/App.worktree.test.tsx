import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen } from "@testing-library/react";
import App from "./App";
import * as tauri from "./lib/tauri";
import { useSessions } from "./store/sessions";
import { useSidePane } from "./store/sidePane";
import { useSettings } from "./store/settings";
import { resetStores, resetModuleFlags } from "./test/resetStores";
import { setAttentionFocusRequest } from "./lib/attentionFocusSignal";
import { makeSettings } from "./test/fixtures/settings";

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
    listKnownProviders: ok([]),
    listTools: ok([]),
    getSettings: ok(makeSettings()),
    saveSettings: ok(undefined),
    loadHistory: ok({ rows: [], hasMore: false, todos: null }),
    getBoard: ok([]),
    getBoardStrict: ok(false),
    setBoardStrict: ok(false),
    getAutoGuards: ok({ maxSteps: null, ceilingUsd: null }),
    setAutoGuards: ok({ maxSteps: null, ceilingUsd: null }),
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
      cwd: "/tmp/worktrees/repo/session-one",
      outsideSpace: true,
    }),
    createSessionWorktree: ok({
      sessionId: "s1",
      cwd: "/tmp/worktrees/repo/session-one",
      branch: "feature/session-one",
      created: true,
      outsideSpace: true,
    }),
    listenPermissionRequest: ok(() => {}),
    listenInteractiveRequest: ok(() => {}),
    listenInteractiveRequestClose: ok(() => {}),
    listenInteractiveEvent: ok(() => {}),
    listenSubagentSessionStarted: ok(() => {}),
    listenSubagentClosed: ok(() => {}),
    listenAttentionAlertClicked: ok(() => {}),
    listenAttentionAlertSound: ok(() => {}),
    raiseAttentionWindow: ok(undefined),
    listenWindowState: ok(() => {}),
    attentionArm: ok(undefined),
    attentionDisarm: ok(undefined),
    externalOpen: ok(undefined),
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

beforeEach(() => {
  vi.clearAllMocks();
  resetStores();
  resetModuleFlags();
  setAttentionFocusRequest(null);
  useSettings.getState().setSettings(makeSettings());
  useSidePane.getState().setOpen(true);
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
        title: "Coding task",
      },
    ],
    historySessions: [],
    archivedSessions: [],
    messages: { s1: [] },
    inTurn: {},
    compacting: {},
  });
});

describe("App — the worktree side-pane action is hidden (backlog #144)", () => {
  it("renders no Enter worktree button in the ordinary Spaces side pane", async () => {
    render(<App />);
    await act(async () => {
      await Promise.resolve();
    });
    act(() => {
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
            title: "Coding task",
          },
        ],
        historySessions: [],
        archivedSessions: [],
        messages: { s1: [] },
        inTurn: {},
        compacting: {},
      });
      useSidePane.getState().setOpen(true);
    });

    // The old Enter worktree action is HIDDEN from the App. Its files, the
    // EnterWorktreeDialog wiring and the backend commands are retained for
    // backlog #144, but no button renders.
    expect(screen.queryByRole("button", { name: "Enter worktree" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Change execution directory" })).toBeNull();
    // No worktree dialog can be opened from the side pane either. The
    // EnterWorktreeDialog uses Radix UI Dialog (role="dialog") with the title
    // "Enter a Git worktree" — check for that specific dialog, not ANY dialog
    // (SubagentDetailHost always renders a hidden role="dialog" div).
    expect(screen.queryByText("Enter a Git worktree")).toBeNull();
    expect(tauri.createSessionWorktree).not.toHaveBeenCalled();
    expect(tauri.changeSessionExecutionDirectory).not.toHaveBeenCalled();
  });
});
