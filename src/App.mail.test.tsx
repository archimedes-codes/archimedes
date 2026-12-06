import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import App from "./App";
import { useAppMode } from "./store/appMode";
import { useSessions } from "./store/sessions";
import { useSettings } from "./store/settings";
import { makeSettings } from "./test/fixtures/settings";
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
    // ADR 0133's cue listener, mounted at the `App` root: it needs a mock in the SAME commit that mounts it (AGENTS.md's rule — an un-mocked `listen*` runs a real `listen()` in jsdom, and `vitest run` exits non-zero on the unhandled rejection while every test still reports as passed).
    listenAttentionAlertSound: ok(() => {}),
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
  mailGetThread,
  mailListAccounts,
  mailListMailboxes,
  mailListThreads,
} from "./lib/tauri";

/** The four unlisten functions the boot-registered mail listeners hand back, so
 *  the round-trip case below can assert they are NEVER called. */
const mailUnlistens = {
  sync: vi.fn(),
  accountStatus: vi.fn(),
  outbox: vi.fn(),
  draftReady: vi.fn(),
};

beforeEach(() => {
  vi.clearAllMocks();
  resetStores();
  resetModuleFlags();
  setAttentionFocusRequest(null);
  // `vi.clearAllMocks()` clears CALLS, not implementations, so a
  // `mockResolvedValue` a case sets would otherwise leak into the next case in
  // this file. These four are the ones the round-trip case overrides; each is put
  // back to exactly what the mock factory gave it.
  vi.mocked(mailListAccounts).mockResolvedValue([]);
  vi.mocked(mailListMailboxes).mockResolvedValue([]);
  vi.mocked(mailListThreads).mockResolvedValue([]);
  vi.mocked(mailGetThread).mockResolvedValue(null);
  vi.mocked(listenMailSyncUpdated).mockResolvedValue(mailUnlistens.sync);
  vi.mocked(listenMailAccountStatus).mockResolvedValue(
    mailUnlistens.accountStatus,
  );
  vi.mocked(listenMailOutboxUpdated).mockResolvedValue(mailUnlistens.outbox);
  vi.mocked(listenMailDraftReady).mockResolvedValue(mailUnlistens.draftReady);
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

/** Boot with a SEEDED settings document.
 *
 *  `App` never fetches the document itself: `useSettingsDocument` (the only
 *  fetcher) is mounted by `SettingsPage` and `OnboardingFlow`, and the boot seed
 *  is `main.tsx`'s `loadAndApplySettings()`, which a `render(<App />)` test never
 *  runs. So writing the `getSettings` mock leaves the store `null` and `App`
 *  renders from its loading fallbacks. Anything that needs a REAL setting in
 *  force has to put it in the store. */
async function bootWithSettings(
  overrides: Parameters<typeof makeSettings>[0] = {},
): Promise<void> {
  useSettings.getState().setSettings(makeSettings(overrides));
  await renderBootedApp();
}

describe("App — Client Mode switching (Spaces | Mail | Settings)", () => {
  // Every case here switches INTO Mail, so each seeds `mailModeEnabled: true`.
  // They used to get the Mail segment for free from `App`'s loading fallback,
  // which read `?? true`; that fallback is now `?? false` (see the boot-window
  // cases at the foot of this file), so the dependency is spelled out instead of
  // inherited from a fallback.
  const bootWithMail = () => bootWithSettings({ mailModeEnabled: true });

  it("switches between Spaces and Mail via the pill dock at the top of the sidebar while keeping the Spaces state intact", async () => {
    await bootWithMail();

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

    // Starts in Spaces mode. The DATA fetch stays lazy — nothing mail-shaped
    // reads the backend until Mail is opened — but the four LISTENERS are now
    // registered on boot, because `MailEventBridge` is mounted OUTSIDE the
    // mode/view ternary. That is the fix: they used to belong to `MailWorkspace`,
    // which unmounts on a trip to Spaces or Settings, and the missed
    // `mail:draft-ready` push is never replayed.
    expect(screen.getByTestId("space-tabs")).toBeTruthy();
    expect(screen.getByText("Sessions")).toBeTruthy();
    expect(screen.queryByTestId("mail-sidebar")).toBeNull();
    expect(screen.queryByTestId("mail-workspace")).toBeNull();
    expect(mailListAccounts).not.toHaveBeenCalled();
    expect(listenMailSyncUpdated).toHaveBeenCalledTimes(1);
    expect(listenMailAccountStatus).toHaveBeenCalledTimes(1);
    expect(listenMailOutboxUpdated).toHaveBeenCalledTimes(1);
    expect(listenMailDraftReady).toHaveBeenCalledTimes(1);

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
    // The workspace mounting does NOT add a second set of listeners — the bridge
    // owns them, and a doubled registration would apply every event twice.
    expect(listenMailSyncUpdated).toHaveBeenCalledTimes(1);
    expect(listenMailAccountStatus).toHaveBeenCalledTimes(1);
    expect(listenMailOutboxUpdated).toHaveBeenCalledTimes(1);
    expect(listenMailDraftReady).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("space-tabs")).toBeNull();
    expect(screen.queryByText("Sessions")).toBeNull();
    // Chrome bar stays a single element and shows the Mail header strip.
    expect(screen.getAllByTestId("chrome-bar")).toHaveLength(1);

    // Switch back to Spaces mode — session state is preserved, and the mail
    // listeners SURVIVE the switch (this is the half that used to break).
    fireEvent.click(
      within(screen.getByTestId("mode-switcher")).getByRole("button", {
        name: "Spaces",
      }),
    );
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(screen.getByTestId("space-tabs")).toBeTruthy();
    expect(screen.getByText("Sessions")).toBeTruthy();
    expect(useSessions.getState().activeSessionId).toBe("s-1");
    expect(useSessions.getState().activeSpacePath).toBe("/tmp/alpha");
    expect(mailUnlistens.sync).not.toHaveBeenCalled();
    expect(mailUnlistens.accountStatus).not.toHaveBeenCalled();
    expect(mailUnlistens.outbox).not.toHaveBeenCalled();
    expect(mailUnlistens.draftReady).not.toHaveBeenCalled();
    expect(listenMailSyncUpdated).toHaveBeenCalledTimes(1);
  });

  it("delivers a mail:sync-updated that arrives while Mail is UNMOUNTED, and the thread list shows it after the round trip", async () => {
    // THE ROUND TRIP THE FINDING DESCRIBES. The four listeners used to be owned by
    // `MailWorkspace`, so this exact sequence — enter Mail, leave to Spaces, a sync
    // lands, come back — lost the event permanently: the teardown had unlistened,
    // and `loadedOnce` was already true so nothing re-read. The bridge now holds
    // the registration for the app's lifetime and the workspace re-reads on remount.
    vi.mocked(mailListAccounts).mockResolvedValue([
      {
        id: "acc_1",
        provider: "fastmailJmap",
        authKind: "oauth",
        email: "alice@fastmail.com",
        displayName: "Alice",
        jmapAccountId: "u1",
        status: "idle",
        lastError: null,
        lastSyncedAt: 1,
        credentialBackend: "keyring",
      },
    ]);
    vi.mocked(mailListMailboxes).mockResolvedValue([]);
    vi.mocked(mailGetThread).mockResolvedValue(null);
    vi.mocked(mailListThreads).mockResolvedValue([
      {
        id: "t1",
        accountId: "acc_1",
        subject: "Quarterly roadmap",
        snippet: "Let us review Q4 milestones",
        participants: [{ name: "Carol", email: "carol@example.com" }],
        lastReceivedAt: 1,
        messageCount: 1,
        unreadCount: 1,
        isFlagged: false,
        hasAttachments: false,
        smartCategory: "people",
        mailboxIds: [],
        spaceLinks: [],
      },
    ]);

    await bootWithMail();

    fireEvent.click(screen.getByRole("button", { name: "Mail" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByText("Quarterly roadmap")).toBeTruthy();

    // Leave Mail. The workspace unmounts; the bridge does not.
    fireEvent.click(
      within(screen.getByTestId("mode-switcher")).getByRole("button", {
        name: "Spaces",
      }),
    );
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.queryByTestId("mail-workspace")).toBeNull();

    // New mail lands while nothing mail-shaped is mounted. The callback the bridge
    // registered on boot is the one that has to take it.
    const syncCallback = vi.mocked(listenMailSyncUpdated).mock.calls[0]![0];
    vi.mocked(mailListThreads).mockResolvedValue([
      {
        id: "t2",
        accountId: "acc_1",
        subject: "Nightly index rebuild",
        snippet: "Rebuilt 4,112 rows",
        participants: [{ name: "CI Bot", email: "ci@example.com" }],
        lastReceivedAt: 2,
        messageCount: 1,
        unreadCount: 1,
        isFlagged: false,
        hasAttachments: false,
        smartCategory: "notifications",
        mailboxIds: [],
        spaceLinks: [],
      },
    ]);
    await act(async () => {
      syncCallback({ accountId: "acc_1", syncedAt: Date.now() });
      await Promise.resolve();
    });

    // Back to Mail: the thread that arrived while Mail was away is on screen.
    fireEvent.click(screen.getByRole("button", { name: "Mail" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByText("Nightly index rebuild")).toBeTruthy();
    expect(screen.queryByText("Quarterly roadmap")).toBeNull();
    // And still exactly one registration for each event.
    expect(listenMailSyncUpdated).toHaveBeenCalledTimes(1);
  });

  it("opens SettingsPage when Settings is clicked from Mail mode (view === 'settings' takes precedence over mode === 'mail') and returns to Mail when toggled off", async () => {
    await bootWithMail();

    // Enter Mail mode first.
    fireEvent.click(screen.getByRole("button", { name: "Mail" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByTestId("mail-workspace")).toBeTruthy();
    expect(screen.getByTestId("mail-sidebar")).toBeTruthy();

    // Open Settings from Mail mode: SettingsSidebar replaces MailSidebar inside
    // LeftSidebarShell (no double sidebar) and SettingsPage replaces MailWorkspace.
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(
      screen.getByRole("navigation", { name: "Settings sections" }),
    ).toBeTruthy();
    expect(screen.queryByTestId("mail-workspace")).toBeNull();
    expect(screen.queryByTestId("mail-sidebar")).toBeNull();
    expect(screen.getByRole("button", { name: "Settings" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: "Mail" }).getAttribute("aria-pressed")).toBe("false");

    // Toggle Settings off: returns to Mail mode and restores MailSidebar.
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(
      screen.queryByRole("navigation", { name: "Settings sections" }),
    ).toBeNull();
    expect(screen.getByTestId("mail-workspace")).toBeTruthy();
    expect(screen.getByTestId("mail-sidebar")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Mail" }).getAttribute("aria-pressed")).toBe("true");
  });

  it("opens Settings when pendingSettingsSection is set and returns to workspace when returnToWorkspaceNonce increments", async () => {
    await bootWithMail();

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
    await bootWithMail();

    fireEvent.click(screen.getByRole("button", { name: "Mail" }));
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(
      screen.getByRole("navigation", { name: "Settings sections" }),
    ).toBeTruthy();

    fireEvent.click(
      within(screen.getByTestId("mode-switcher")).getByRole("button", {
        name: "Spaces",
      }),
    );
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(
      screen.queryByRole("navigation", { name: "Settings sections" }),
    ).toBeNull();
    expect(screen.getByText("Sessions")).toBeTruthy();
  });
});

// ---------------------------------------------------------------------------
// THE LAUNCH MODE. `appMode` does not persist `mode`, so before the Primary mode
// setting every launch landed on Spaces; these are the only tests that observe
// `App` APPLYING the stored preference. (The decision itself is unit-tested in
// `store/appMode.test.ts`, and the segment ORDER in `ModeSwitcher.test.tsx`.)
//
// THIS FILE, not `App.test.tsx`: the subject is Client Mode switching, this file
// already mocks the boot surface correctly, and its `beforeEach` calls
// `resetStores()` — so the mode and the settings document are isolated per case
// without the hand-written key lists `App.test.tsx` relies on.
//
// THE SETTINGS STORE IS SEEDED, NOT THE IPC MOCK. `App` never fetches the
// document itself: `useSettingsDocument` (the only fetcher) is mounted by
// `SettingsPage` and `OnboardingFlow`, and the boot seed is `main.tsx`'s
// `loadAndApplySettings()`, which a `render(<App />)` test never runs. Writing
// `getSettings` here therefore leaves the store `null` and the launch effect
// correctly declines to act — measured, that is what the first version did.
// ---------------------------------------------------------------------------

describe("App — the primary mode applied at launch", () => {
  it("opens in Mail when Mail is the primary mode", async () => {
    await bootWithSettings({ primaryMode: "mail", mailModeEnabled: true });
    expect(useAppMode.getState().mode).toBe("mail");
    // And the rail agrees: Mail is both first and pressed.
    const buttons = screen
      .getByTestId("mode-switcher")
      .querySelectorAll("button");
    expect(buttons[0].getAttribute("aria-label")).toBe("Mail");
    expect(buttons[0].getAttribute("aria-pressed")).toBe("true");
  });

  it("stays in Spaces when Mail is disabled even though Mail is primary", async () => {
    // The reachable bad combination, end to end: the app must not open into a
    // mode whose button the rail does not render.
    await bootWithSettings({ primaryMode: "mail", mailModeEnabled: false });
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(screen.queryByRole("button", { name: "Mail" })).toBeNull();
  });

  it("lands on Spaces for the default document (the pre-existing behaviour)", async () => {
    await bootWithSettings({});
    expect(useAppMode.getState().mode).toBe("spaces");
  });

  it("does NOT undo an explicit Spaces click made while settings are still loading", async () => {
    // THE HOLE Greptile found. A Mail-primary person who clicks Spaces during the
    // settings round trip has made an explicit choice, but `mode` is ALREADY
    // `"spaces"` (the initial value), so a guard that reads "mode !== spaces means
    // they chose" cannot see that click at all — and the effect then switches them
    // to Mail, undoing the thing they just did. Hence `modeChosen`: the ACT of
    // choosing is tracked separately from the value it produced.
    //
    // Sequence reproduced exactly: render with NO settings document, click Spaces,
    // THEN let the Mail-primary document arrive.
    // AWAITED: an un-awaited `renderBootedApp()` leaves a post-await `act` update
    // in flight past the end of the case — the async-leak family `App.test.tsx`
    // names explicitly — and it leaked into the next case here.
    await renderBootedApp();

    fireEvent.click(
      within(screen.getByTestId("mode-switcher")).getByRole("button", {
        name: "Spaces",
      }),
    );
    expect(useAppMode.getState().mode).toBe("spaces");

    // The Mail-primary document lands AFTER the click, as a slow read would.
    await act(async () => {
      useSettings
        .getState()
        .setSettings(makeSettings({ primaryMode: "mail", mailModeEnabled: true }));
      await Promise.resolve();
    });

    expect(useAppMode.getState().mode).toBe("spaces");
  });

  it("still applies a Mail-primary launch when NO click happened (the guard is not too wide)", async () => {
    // The other side of the same guard: tracking "chosen" must not accidentally
    // disable the feature. No click → the stored preference still applies.
    await bootWithSettings({ primaryMode: "mail", mailModeEnabled: true });
    expect(useAppMode.getState().mode).toBe("mail");
  });
});

// ---------------------------------------------------------------------------
// THE BOOT WINDOW. `App` reads `settings?.mailModeEnabled ?? <fallback>` because
// `settings === null` while the document loads, and that fallback is a DECISION:
// it picks which state a person sees for the first frame. It used to be `true`,
// consistent while the backend default was `default_true`; the default is now
// `false`, so a `true` fallback offers a Mail segment to an install that has
// none. Measured, the consequence is real but NOT a dead end -- Spaces stays
// rendered and enabled, and the disable-resets-mode effect moves the person out
// as soon as settings land -- so what these cases pin is that a mode is never
// offered and then withdrawn under the user.
// ---------------------------------------------------------------------------

describe("App — the boot window before settings land", () => {
  it("does NOT offer the Mail segment while settings are still loading", async () => {
    // No settings document at all: the exact first frame after launch.
    await renderBootedApp();
    expect(screen.queryByRole("button", { name: "Mail" })).toBeNull();
  });

  it("cannot be walked into Mail mode during the boot window", async () => {
    // The hazard, not the cosmetics: a segment that exists for one frame and is
    // then removed is a mode the person was allowed INTO and then lost the control
    // for. They can still leave (Spaces is rendered and enabled, and the
    // disable-resets-mode effect fires when settings land), so this asserts the
    // mode never becomes `mail` rather than asserting an escape route exists.
    await renderBootedApp();
    const mail = screen.queryByRole("button", { name: "Mail" });
    if (mail !== null) fireEvent.click(mail);
    expect(useAppMode.getState().mode).not.toBe("mail");
  });
});
