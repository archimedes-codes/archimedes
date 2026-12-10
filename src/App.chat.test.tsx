import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import App from "./App";
import { useAppMode } from "./store/appMode";
import { useChat } from "./store/chat";
import { useInteractive } from "./store/interactive";
import { useSessions } from "./store/sessions";
import { useSettings } from "./store/settings";
import { makeSettings } from "./test/fixtures/settings";
import { resetStores, resetModuleFlags } from "./test/resetStores";
import { setAttentionFocusRequest } from "./lib/attentionFocusSignal";

/**
 * `App`'s **third Client Mode** — the `mode === "chat"` arms of the chrome bar, the
 * sidebar and the content column.
 *
 * ## WHY THIS FILE EXISTS RATHER THAN MORE CASES IN `App.test.tsx`
 *
 * `App.test.tsx` is BASELINED at its exact code-line count in
 * `scripts/file-size-baseline-test.txt` and the size ratchet refuses a baselined file
 * growing by even one code line. The cases below cannot be expressed inside that
 * budget, so they live beside the file they extend — the route
 * `App.workflows.test.tsx` and `App.mail.test.tsx` took, for the same stated reason.
 * The claim these pin is `App`'s ROUTING and not the Chat surface's rendering (which
 * `components/chat/ChatWorkspace.test.tsx` owns), so they belong at the `App` tree.
 *
 * ## THE DEFECT THESE CASES EXIST FOR — the silent else, on the MODE axis
 *
 * `App` has three ternaries keyed on `mode` (the chrome bar, the sidebar body, the
 * content column) and in all three **Spaces is the implicit `else`**. A third mode
 * added to `AppMode` without an arm is `tsc`-clean, leaves every pre-existing test
 * green, and paints `<SpaceTabs />` and `<SpacesList />` where Chat should be —
 * exactly the defect class `lib/appView.ts` warns about for the VIEW axis, on the
 * other axis. So every case below asserts BOTH halves, the rule the view-arm pins
 * already follow: Chat's own surface IS on screen and the Spaces surfaces are NOT.
 * Asserting only "Spaces is missing" would also be true of a click that never
 * changed the mode, which is how a routing pin goes vacuous while reading green.
 *
 * ## THE BOOT MOCK IS THE TRAP IN THIS FILE'S SHAPE
 *
 * Copied wholesale from `App.mail.test.tsx`, and that is load-bearing rather than
 * lazy: the factory spreads `importActual`, so a boot fetch NOT listed below
 * resolves to the real wrapper, which calls `invoke`, which rejects in jsdom; the
 * boot `Promise.all` then rejects, its `.catch` swallows the reason, and EVERY case
 * in this file goes red looking unrelated. The three `chat*` wrappers are the only
 * additions — `ChatWorkspace`'s mount effect calls `chat_list_sessions`, and an
 * un-mocked one rejects and paints its sentence over the surface under test.
 */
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
    listenPermissionRequest: ok(() => {}),
    listenInteractiveRequest: ok(() => {}),
    listenInteractiveRequestClose: ok(() => {}),
    listenInteractiveEvent: ok(() => {}),
    listenSubagentSessionStarted: ok(() => {}),
    listenSubagentClosed: ok(() => {}),
    listenAttentionAlertClicked: ok(() => {}),
    // ADR 0133's cue listener, mounted at the `App` root: it needs a mock in the SAME commit that mounts it (AGENTS.md's rule — an un-mocked `listen*` runs a real `listen()` in jsdom, and `vitest run` exits non-zero on the unhandled rejection while every test still reports as passed). This file arrived on `feature/chat` copied from `App.mail.test.tsx` before PR #250 landed, so the cue listener is the one boot mock it could not have carried.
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
    // THE THREE CHAT WRAPPERS (ADR 0135). `chatListSessions` is the one the mount
    // effect calls; the other two are here so a case that starts or resumes a chat
    // does not reach a real `invoke`. A Chat session record is the marker row plus
    // its nullable title.
    chatListSessions: ok([]),
    chatEnsureScratchpadSession: ok({
      sessionId: "chat-scratch-1",
      cwd: "/app-data/chat-workspace",
      capabilities: {},
      archived: false,
      title: null,
      costUsd: null,
    }),
    chatPromoteScratchpadSession: ok(undefined),
    scratchpadClearSession: ok(undefined),
    chatStartSession: ok({
      sessionId: "chat-1",
      cwd: "/app-data/chat-workspace",
      capabilities: {},
      archived: false,
    }),
    chatResumeSession: ok({
      sessionId: "chat-1",
      cwd: "/app-data/chat-workspace",
      capabilities: {},
      archived: false,
    }),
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

import { chatListSessions, mailGetThread, mailListAccounts, mailListMailboxes, mailListThreads } from "./lib/tauri";

beforeEach(() => {
  vi.clearAllMocks();
  resetStores();
  resetModuleFlags();
  setAttentionFocusRequest(null);
  // `vi.clearAllMocks()` clears CALLS, not implementations, so a
  // `mockResolvedValue` a case sets would otherwise leak into the next case in
  // this file. Each is put back to exactly what the mock factory gave it — the
  // idiom `App.mail.test.tsx` carries, extended with the Chat rail's read.
  vi.mocked(mailListAccounts).mockResolvedValue([]);
  vi.mocked(mailListMailboxes).mockResolvedValue([]);
  vi.mocked(mailListThreads).mockResolvedValue([]);
  vi.mocked(mailGetThread).mockResolvedValue(null);
  vi.mocked(chatListSessions).mockResolvedValue([]);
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

/** Seed the two facts the Spaces-preserving case reads back: an active **Space**
 *  and an active **Session** in it. `App`'s boot mocks answer `[]`, so nothing
 *  else would select one. */
function seedSpacesState(): void {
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
}

/** Click a mode segment and let the mode's lazy surface mount (and its mount
 *  fetch land) before the assertions read the DOM. */
async function clickMode(name: "Chat" | "Spaces" | "Mail"): Promise<void> {
  fireEvent.click(
    within(screen.getByTestId("mode-switcher")).getByRole("button", { name }),
  );
  await act(async () => {
    await Promise.resolve();
  });
}

describe("App — the Chat Client Mode (the third mode arm)", () => {
  // Every case here needs the Chat segment to EXIST, and `chatEnabled` is `true`
  // in both the fixture and `App`'s loading fallback. They still spell the
  // document out (except the two cases that are about the fallback and the
  // disabled segment) so the dependency is stated rather than inherited.
  const bootWithChat = () => bootWithSettings({ chatEnabled: true });

  it("renders a Chat segment, labelled Chat, and clicking it puts the app in Chat mode", async () => {
    await bootWithChat();

    const segment = screen.getByRole("button", { name: "Chat" });
    expect(segment.getAttribute("aria-pressed")).toBe("false");
    expect(useAppMode.getState().mode).toBe("spaces");

    await clickMode("Chat");

    expect(useAppMode.getState().mode).toBe("chat");
    expect(
      screen.getByRole("button", { name: "Chat" }).getAttribute("aria-pressed"),
    ).toBe("true");
  });

  it("mounts the Chat workspace and NOT the Spaces surfaces (the arm, not the silent else)", async () => {
    // THE PIN THE THIRD MODE EXISTS FOR. With no `mode === "chat"` arm, Spaces is
    // the implicit `else` in all three ternaries, so this is the case that would
    // paint `SpaceTabs` + `SpacesList` with a green build. BOTH halves are
    // asserted: Chat IS on screen and the Spaces surfaces are NOT.
    await bootWithChat();
    seedSpacesState();
    // The composer island is the third proof: it is `ChatStream`'s, and a Chat
    // session has no Space, so the coding surface must not be mounted here at all.
    expect(screen.getByTestId("composer-island")).toBeTruthy();

    await clickMode("Chat");

    expect(screen.getByTestId("chat-workspace")).toBeTruthy();
    const chatSidebar = screen.getByTestId("chat-sidebar");
    expect(chatSidebar).toBeTruthy();
    expect(screen.getByTestId("chat-composer")).toBeTruthy();
    // `ChatSidebar` belongs in `LeftSidebarShell` (under `ModeSwitcher`), just
    // like `MailSidebar` and `SpacesList` — NOT as a second sidebar inside
    // `chat-workspace`.
    const leftAside = screen.getByTestId("mode-switcher").closest("aside");
    expect(leftAside?.contains(chatSidebar)).toBe(true);
    expect(screen.getByTestId("chat-workspace").contains(chatSidebar)).toBe(false);
    expect(screen.queryByTestId("space-tabs")).toBeNull();
    expect(screen.queryByTestId("composer-island")).toBeNull();
    expect(screen.queryByText("Sessions")).toBeNull();
    // The rail's read is the mount effect's, so it fires exactly once and only
    // once the arm is mounted.
    expect(chatListSessions).toHaveBeenCalledTimes(1);
  });

  it("populates the left-pane ChatSidebar when ChatWorkspace's mount read resolves", async () => {
    vi.mocked(chatListSessions).mockResolvedValueOnce([
      { sessionId: "chat-1", createdAt: 1000, title: "Morning notes", archived: false },
    ]);
    await bootWithChat();

    await clickMode("Chat");

    const chatSidebar = screen.getByTestId("chat-sidebar");
    expect(chatSidebar.textContent).toContain("Morning notes");
  });

  it("renders a Chat chrome header with no action buttons, and keeps exactly one chrome bar", async () => {
    // Chat has no search, no compose and no sync — the Mail arm's three buttons
    // belong to surfaces that do not exist here, so the arm renders a label and
    // nothing else. The single-`chrome-bar` half pins that the new arm is a branch
    // of the existing bar and not a second bar.
    await bootWithChat();

    await clickMode("Chat");

    expect(screen.getAllByTestId("chrome-bar")).toHaveLength(1);
    const header = screen.getByTestId("chat-chrome-header");
    expect(header).toBeTruthy();
    expect(header.textContent).toBe("Chat");
    expect(header.querySelectorAll("button")).toHaveLength(0);
  });

  it("preserves the active Session and Space across Spaces → Chat → Spaces", async () => {
    // The same round trip `App.mail.test.tsx` pins for Mail: switching Client
    // Modes must not touch the coding surface's store state. `ChatWorkspace`
    // unmounts (its `useChat` slice survives) and the Spaces surfaces re-mount
    // over the SAME stores they read before.
    await bootWithChat();
    seedSpacesState();
    expect(screen.getByTestId("space-tabs")).toBeTruthy();

    await clickMode("Chat");
    expect(useAppMode.getState().mode).toBe("chat");
    expect(screen.queryByTestId("space-tabs")).toBeNull();

    await clickMode("Spaces");
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(screen.getByTestId("space-tabs")).toBeTruthy();
    expect(screen.getByTestId("composer-island")).toBeTruthy();
    expect(useSessions.getState().activeSessionId).toBe("s-1");
    expect(useSessions.getState().activeSpacePath).toBe("/tmp/alpha");
  });

  it("opens in Chat when Chat is the primary mode, with Chat as the first pressed segment", async () => {
    await bootWithSettings({ primaryMode: "chat", chatEnabled: true });
    expect(useAppMode.getState().mode).toBe("chat");
    expect(screen.getByTestId("chat-workspace")).toBeTruthy();
    // And the rail agrees: Chat is both first and pressed.
    const buttons = screen
      .getByTestId("mode-switcher")
      .querySelectorAll("button");
    expect(buttons[0].getAttribute("aria-label")).toBe("Chat");
    expect(buttons[0].getAttribute("aria-pressed")).toBe("true");
  });

  it("renders no Chat segment and stays in Spaces when Chat is disabled, even as the primary mode", async () => {
    // The reachable bad combination, end to end: the app must not open into a mode
    // whose segment the rail does not render.
    await bootWithSettings({ primaryMode: "chat", chatEnabled: false });
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(screen.queryByRole("button", { name: "Chat" })).toBeNull();
    expect(screen.queryByTestId("chat-workspace")).toBeNull();
    expect(screen.getByTestId("space-tabs")).toBeTruthy();
  });

  it("keeps Chat on screen with the Tasks door pressed (mode outranks view)", async () => {
    // THE ORDER, and it is a decision. The content ternary tests `mode` BEFORE it
    // tests `view`, so sitting in Chat with the board door pressed renders Chat,
    // exactly as it already renders Mail.
    //
    // HOW THE PRESSED DOOR IS OBSERVED, since it cannot be read while Chat is up: the
    // `Tasks` door belongs to `SpacesList`, and the sidebar arm renders `ChatSidebar`
    // in Chat mode, so the door is OFF screen here. So the proof runs the other way — press
    // the door in Spaces, walk into Chat, and the board must be GONE and Chat must be
    // PAINTED; then walk back to Spaces and the door is STILL pressed and the board is
    // back. That pair says the view axis genuinely read `"board"` the whole time (the
    // mode switch never reset it) while the mode arm still beat it.
    await bootWithChat();
    seedSpacesState();

    fireEvent.click(screen.getByRole("button", { name: "Tasks" }));
    expect(screen.getByTestId("tasks-board")).toBeTruthy();

    await clickMode("Chat");

    expect(screen.getByTestId("chat-workspace")).toBeTruthy();
    expect(screen.queryByTestId("tasks-board")).toBeNull();
    expect(screen.queryByTestId("composer-island")).toBeNull();

    // Back to Spaces: the view was preserved through the hop, so the mode arm — not a
    // view reset — is what hid the board above.
    await clickMode("Spaces");
    expect(
      screen.getByRole("button", { name: "Tasks" }).getAttribute("aria-pressed"),
    ).toBe("true");
    expect(screen.getByTestId("tasks-board")).toBeTruthy();
  });

  it("leaves Settings and shows Chat when Chat is clicked with Settings open", async () => {
    // THE DEFECT. The content ternary tests `view === "settings"` BEFORE it tests
    // `mode`, so the SettingsPage arm SHADOWS the `mode === "chat"` arm (and the
    // `mode === "mail"` arm) while Settings is open. `onSelectChat` used to be the only
    // mode callback that did not reset the view, so clicking Chat moved `mode` to
    // `"chat"` and the ternary still painted SettingsPage — the click read as nothing.
    // Both halves, per this file's rule: Chat IS on screen and the Settings surface is
    // NOT. (The `mode`-outranks-`view` claim the case above pins is about `board`/
    // `workflows`, which the mode arms DO beat; Settings is the one view the mode arms
    // lose to, which is exactly why leaving it has to be the callback's job.)
    await bootWithChat();

    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(
      screen.getByRole("navigation", { name: "Settings sections" }),
    ).toBeTruthy();

    await clickMode("Chat");

    expect(useAppMode.getState().mode).toBe("chat");
    expect(screen.getByTestId("chat-workspace")).toBeTruthy();
    expect(
      screen.queryByRole("navigation", { name: "Settings sections" }),
    ).toBeNull();
    expect(screen.queryByTestId("settings-content")).toBeNull();
  });

  it("leaves Settings and shows Spaces when Spaces is clicked with Settings open (the sibling Chat must match)", async () => {
    // THE ASYMMETRY, PINNED FROM THE OTHER SIDE. This direction already worked, and it
    // is the shape `onSelectChat` was brought in line with. Without this case, a future
    // edit that moved the reset out of `onSelectSpaces`/`onSelectMail` would re-create
    // the same dead click on the other two segments while every Chat case stayed green.
    await bootWithChat();

    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(
      screen.getByRole("navigation", { name: "Settings sections" }),
    ).toBeTruthy();

    await clickMode("Spaces");

    expect(useAppMode.getState().mode).toBe("spaces");
    expect(screen.getByTestId("space-tabs")).toBeTruthy();
    expect(
      screen.queryByRole("navigation", { name: "Settings sections" }),
    ).toBeNull();
  });

  it("mounts SettingsSidebar inside LeftSidebarShell (replacing ChatSidebar) when Settings opens from Chat mode", async () => {
    await bootWithChat();
    await clickMode("Chat");
    expect(screen.getByTestId("chat-sidebar")).toBeTruthy();

    // Opening Settings swaps LeftSidebarShell's body to SettingsSidebar — no
    // duplicate sidebar beside ChatSidebar.
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    expect(screen.getByTestId("mode-switcher").closest("aside")?.contains(nav)).toBe(true);
    expect(screen.getByTestId("settings-content").contains(nav)).toBe(false);
    expect(screen.queryByTestId("chat-sidebar")).toBeNull();

    // Clicking the Chat section inside SettingsSidebar renders ChatSection.
    fireEvent.click(within(nav).getByRole("button", { name: "Chat" }));
    expect(screen.getByTestId("chat-model-defaults-card")).toBeTruthy();
    expect(screen.getByTestId("chat-capabilities-card")).toBeTruthy();
    expect(screen.getByTestId("chat-permissions-card")).toBeTruthy();

    // Toggling Settings off restores ChatSidebar and ChatWorkspace.
    fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByTestId("chat-sidebar")).toBeTruthy();
    expect(screen.getByTestId("chat-workspace")).toBeTruthy();
  });

  it("shows traffic-light dots in ModeSwitcher for working (green), action (orange), and finished (blue)", async () => {
    await bootWithChat();
    seedSpacesState();
    useChat.setState({
      attachedSessionIds: ["chat-1"],
      sessions: [{ sessionId: "chat-1", createdAt: 1000, title: "Active chat", archived: false }],
    });

    expect(screen.queryByTestId("spaces-mode-dot")).toBeNull();
    expect(screen.queryByTestId("chat-mode-dot")).toBeNull();

    // Spaces is the mode we are in: its own work never lights its own dot.
    act(() => {
      useSessions.setState({ inTurn: { "s-1": true } });
    });
    expect(screen.queryByTestId("spaces-mode-dot")).toBeNull();
    expect(screen.queryByTestId("chat-mode-dot")).toBeNull();

    // Chat session inTurn lights the (other-mode) Chat green dot.
    act(() => {
      useSessions.setState({ inTurn: { "s-1": true, "chat-1": true } });
    });
    expect(screen.queryByTestId("spaces-mode-dot")).toBeNull();
    expect(screen.getByTestId("chat-mode-dot").getAttribute("data-indicator")).toBe("working");

    // A pending question on Chat upgrades Chat to orange (action needed).
    act(() => {
      useInteractive.setState({
        requests: {
          "chat-1": [
            {
              requestId: "req-1",
              method: "ask",
              source: "native",
              params: { question: "Which option?" },
            },
          ],
        },
      });
    });
    expect(screen.getByTestId("chat-mode-dot").getAttribute("data-indicator")).toBe("action");

    // Answer Chat's question and let it finish while the user is in Spaces -> blue notification.
    // The finish is a REAL one: `end_turn` rides the same store write
    // `turnCompleted` makes (the dot rule is issue #193's whitelist).
    act(() => {
      useInteractive.setState({ requests: {} });
      useSessions.setState({ inTurn: {}, stopReasons: { "chat-1": "end_turn" } });
    });
    // Spaces was already visible when s-1 finished, so Spaces clears; Chat was away so Chat turns blue.
    expect(screen.queryByTestId("spaces-mode-dot")).toBeNull();
    expect(screen.getByTestId("chat-mode-dot").getAttribute("data-indicator")).toBe("notification");

    // Switching to Chat clears its finished notification, and Spaces (now the
    // other mode) reports its own work.
    act(() => {
      useSessions.setState({ inTurn: { "s-1": true } });
    });
    fireEvent.click(screen.getByRole("button", { name: "Chat" }));
    expect(screen.queryByTestId("chat-mode-dot")).toBeNull();
    expect(screen.getByTestId("spaces-mode-dot").getAttribute("data-indicator")).toBe("working");
  });
});
