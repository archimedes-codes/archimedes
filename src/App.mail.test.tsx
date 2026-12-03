import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import App from "./App";
import { useAppMode } from "./store/appMode";
import { useSessions } from "./store/sessions";
import { resetStores, resetModuleFlags } from "./test/resetStores";
import { setAttentionFocusRequest } from "./lib/attentionFocusSignal";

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
    listMcpServersEffective: ok([]),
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
    listenPermissionRequest: ok(() => {}),
    listenInteractiveRequest: ok(() => {}),
    listenInteractiveRequestClose: ok(() => {}),
    listenInteractiveEvent: ok(() => {}),
    listenSubagentSessionStarted: ok(() => {}),
    listenSubagentClosed: ok(() => {}),
    listenAttentionAlertClicked: ok(() => {}),
    raiseAttentionWindow: ok(undefined),
    listenWindowState: ok(() => {}),
    attentionArm: ok(undefined),
    attentionDisarm: ok(undefined),
    externalOpen: ok(undefined),
    mailListAccounts: ok([]),
    mailListIdentities: ok([]),
    mailGetSettings: ok({
      undoSendSecs: 8,
      translationModel: null,
      syncDays: 90,
      maxBootstrapThreads: 500,
      blobCacheMb: 256,
    }),
    mailListMailboxes: ok([]),
    mailListThreads: ok([]),
    mailGetThread: ok(null),
    mailSearch: ok([]),
    mailMutateMessages: ok(undefined),
    mailSaveDraft: ok({ draftEmailId: "d1", threadId: "t1" }),
    mailQueueSend: ok(null),
    mailCancelSend: ok(true),
    mailListOutbox: ok([]),
    mailSyncNow: ok(undefined),
    mailDownloadAttachment: ok({ filePath: "/tmp/a", bytes: [] }),
    listenMailSyncUpdated: ok(() => {}),
    listenMailAccountStatus: ok(() => {}),
    listenMailOutboxUpdated: ok(() => {}),
    listenMailDraftReady: ok(() => {}),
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

import {
  listenMailAccountStatus,
  listenMailDraftReady,
  listenMailOutboxUpdated,
  listenMailSyncUpdated,
  mailListAccounts,
} from "./lib/tauri";

beforeEach(() => {
  vi.clearAllMocks();
  resetStores();
  resetModuleFlags();
  setAttentionFocusRequest(null);
});

afterEach(() => {
  cleanup();
});

async function renderBootedApp() {
  render(<App />);
  await act(async () => {
    await Promise.resolve();
  });
}

describe("App — Client Mode switching (Spaces | Mail | Settings)", () => {
  it("switches between Spaces and Mail via the bottom-left pill dock while keeping the Spaces state intact", async () => {
    await renderBootedApp();

    act(() => {
      useSessions.setState({
        spaces: [{ path: "/tmp/alpha", createdAt: 1, lastOpenedAt: 1, trusted: false }],
        sessions: [
          {
            sessionId: "s-1",
            cwd: "/tmp/alpha",
            capabilities: {},
            archived: false,
            title: "Coding task",
          },
        ],
        activeSpacePath: "/tmp/alpha",
        activeSessionId: "s-1",
      });
    });

    // Starts in Spaces mode — Mail IPC/listeners must NOT run on boot.
    expect(screen.getByTestId("space-tabs")).toBeTruthy();
    expect(screen.getByText("Sessions")).toBeTruthy();
    expect(screen.queryByTestId("mail-sidebar")).toBeNull();
    expect(screen.queryByTestId("mail-workspace")).toBeNull();
    expect(mailListAccounts).not.toHaveBeenCalled();
    expect(listenMailSyncUpdated).not.toHaveBeenCalled();

    // Switch to Mail mode — real MailSidebar & MailWorkspace mount lazily.
    fireEvent.click(screen.getByRole("button", { name: "Mail" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(useAppMode.getState().mode).toBe("mail");
    expect(screen.getByTestId("mail-sidebar")).toBeTruthy();
    expect(screen.getByTestId("mail-workspace")).toBeTruthy();
    expect(screen.getByTestId("mail-chrome-header")).toBeTruthy();
    expect(mailListAccounts).toHaveBeenCalledTimes(1);
    expect(listenMailSyncUpdated).toHaveBeenCalledTimes(1);
    expect(listenMailAccountStatus).toHaveBeenCalledTimes(1);
    expect(listenMailOutboxUpdated).toHaveBeenCalledTimes(1);
    expect(listenMailDraftReady).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("space-tabs")).toBeNull();
    expect(screen.queryByText("Sessions")).toBeNull();
    // Chrome bar stays a single element and shows the Mail header strip.
    expect(screen.getAllByTestId("chrome-bar")).toHaveLength(1);

    // Switch back to Spaces mode — session state is preserved.
    fireEvent.click(screen.getByRole("button", { name: "Spaces" }));
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(screen.getByTestId("space-tabs")).toBeTruthy();
    expect(screen.getByText("Sessions")).toBeTruthy();
    expect(useSessions.getState().activeSessionId).toBe("s-1");
    expect(useSessions.getState().activeSpacePath).toBe("/tmp/alpha");
  });

  it("opens SettingsPage when Settings is clicked from Mail mode (view === 'settings' takes precedence over mode === 'mail') and returns to Mail when toggled off", async () => {
    await renderBootedApp();

    // Enter Mail mode first.
    fireEvent.click(screen.getByRole("button", { name: "Mail" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByTestId("mail-workspace")).toBeTruthy();
    expect(screen.getByTestId("mail-sidebar")).toBeTruthy();

    // Open Settings from Mail mode: SettingsPage MUST render (not mail workspace),
    // while Mail sidebar stays preserved in the permanent left sidebar.
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(
      screen.getByRole("navigation", { name: "Settings sections" }),
    ).toBeTruthy();
    expect(screen.queryByTestId("mail-workspace")).toBeNull();
    expect(screen.getByTestId("mail-sidebar")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Settings" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: "Mail" }).getAttribute("aria-pressed")).toBe("false");

    // Toggle Settings off: returns to Mail mode.
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(
      screen.queryByRole("navigation", { name: "Settings sections" }),
    ).toBeNull();
    expect(screen.getByTestId("mail-workspace")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Mail" }).getAttribute("aria-pressed")).toBe("true");
  });

  it("opens Settings when pendingSettingsSection is set and returns to workspace when returnToWorkspaceNonce increments", async () => {
    await renderBootedApp();

    act(() => {
      useAppMode.getState().requestSettingsSection("email");
    });
    expect(
      screen.getByRole("navigation", { name: "Settings sections" }),
    ).toBeTruthy();

    act(() => {
      useAppMode.getState().requestReturnToWorkspace();
    });
    expect(
      screen.queryByRole("navigation", { name: "Settings sections" }),
    ).toBeNull();
  });

  it("clicking Spaces from Settings opened in Mail mode switches back to Spaces workspace", async () => {
    await renderBootedApp();

    fireEvent.click(screen.getByRole("button", { name: "Mail" }));
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(
      screen.getByRole("navigation", { name: "Settings sections" }),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Spaces" }));
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(
      screen.queryByRole("navigation", { name: "Settings sections" }),
    ).toBeNull();
    expect(screen.getByText("Sessions")).toBeTruthy();
  });
});
