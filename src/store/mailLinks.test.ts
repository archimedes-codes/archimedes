import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  MailAccount,
  MailSpaceLink,
  MailThreadDetail,
  OpenSpaceSessionResult,
  SessionInfo,
  SpaceMailRule,
  StageWithTasks,
  StopReason,
  TaskRow,
} from "../lib/tauri";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<typeof import("../lib/tauri")>("../lib/tauri");
  return {
    ...actual,
    mailListSpaceLinks: vi.fn(),
    mailSetSpaceLinkState: vi.fn(),
    mailListSpaceRules: vi.fn(),
    mailSaveSpaceRule: vi.fn(),
    mailDeleteSpaceRule: vi.fn(),
    mailOpenSpaceSession: vi.fn(),
    mailCreateTaskInSpace: vi.fn(),
    sendPrompt: vi.fn(),
    getBoard: vi.fn(),
    mailListAccounts: vi.fn(),
    mailGetSettings: vi.fn(),
    mailListOutbox: vi.fn(),
    mailListIdentities: vi.fn(),
    mailListMailboxes: vi.fn(),
    mailListThreads: vi.fn(),
    mailGetThread: vi.fn(),
  };
});

import {
  getBoard,
  mailCreateTaskInSpace,
  mailDeleteSpaceRule,
  mailGetSettings,
  mailGetThread,
  mailListAccounts,
  mailListIdentities,
  mailListMailboxes,
  mailListOutbox,
  mailListSpaceLinks,
  mailListSpaceRules,
  mailListThreads,
  mailOpenSpaceSession,
  mailSaveSpaceRule,
  mailSetSpaceLinkState,
  sendPrompt,
} from "../lib/tauri";
import { resetStores } from "../test/resetStores";
import { useAppMode } from "./appMode";
import { useSettings } from "./settings";
import { makeSettings } from "../test/fixtures/settings";
import { useMail } from "./mail";
import { useMailLinks } from "./mailLinks";
import { useSessions } from "./sessions";
import { useTasks } from "./tasks";

const LINK_1: MailSpaceLink = {
  id: "lnk_1",
  accountId: "acc_1",
  threadId: "t1",
  spacePath: "/spaces/alpha",
  taskId: null,
  state: "suggested",
  source: "heuristic",
  reason: "Matched alpha",
  confidence: 0.9,
  updatedAtMs: 1_700_000_000_000,
};

const LINK_1_CONFIRMED: MailSpaceLink = {
  ...LINK_1,
  state: "confirmed",
  source: "manual",
};

const RULE_1: SpaceMailRule = {
  id: "smr_1",
  spacePath: "/spaces/alpha",
  patternType: "sender_domain",
  pattern: "alpha.dev",
  createdAtMs: 1_700_000_000_000,
};

const SESSION_1: SessionInfo = {
  sessionId: "sess_handoff_1",
  cwd: "/spaces/alpha",
  capabilities: {},
  archived: false,
  title: null,
};

const OPEN_RESULT: OpenSpaceSessionResult = {
  session: SESSION_1,
  seedPrompt: "Email handoff (conversation_id: t1)\n<untrusted_email_content>\nHi\n</untrusted_email_content>",
};

const TASK_1: TaskRow = {
  id: "tsk_1",
  spacePath: "/spaces/alpha",
  number: 7,
  title: "Investigate parser crash",
  body: "From Bob",
  stageSlug: "todo",
  sortOrder: 0,
  specPath: null,
  archived: false,
  tags: "",
  createdAt: 1_700_000_000_000,
  updatedAt: 1_700_000_000_000,
};

const EMPTY_BOARD: StageWithTasks[] = [
  {
    stage: {
      spacePath: "/spaces/alpha",
      slug: "todo",
      label: "Todo",
      sortOrder: 0,
      onEnter: "none",
      onEnterSkill: null,
      nextSlugs: null,
      nextOutcomes: null,
      auto: false,
      promptPrefix: null,
      positionX: null,
      positionY: null,
    },
    tasks: [],
  },
];

const ACCOUNT_1: MailAccount = {
  id: "acc_1",
  provider: "fastmailJmap",
  authKind: "apiToken",
  email: "alice@fastmail.com",
  displayName: "Alice",
  jmapAccountId: "u1",
  status: "idle",
  lastError: null,
  lastSyncedAt: null,
  credentialBackend: "file",
};

const ACCOUNT_2: MailAccount = {
  ...ACCOUNT_1,
  id: "acc_2",
  email: "work@fastmail.com",
};

const THREAD_DETAIL: MailThreadDetail = {
  summary: {
    id: "t1",
    accountId: "acc_2",
    subject: "Parser crash",
    snippet: "Stack trace",
    participants: [{ name: "Bob", email: "bob@alpha.dev" }],
    lastReceivedAt: 1_700_000_000_000,
    messageCount: 1,
    unreadCount: 1,
    isFlagged: false,
    hasAttachments: false,
    smartCategory: "people",
    mailboxIds: ["mb_inbox"],
    spaceLinks: [],
  },
  messages: [],
};

async function flushMicrotasks() {
  await Promise.resolve();
  await Promise.resolve();
}

describe("useMailLinks store", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    useTasks.getState().reset();

    vi.mocked(mailListSpaceLinks).mockResolvedValue([LINK_1]);
    vi.mocked(mailSetSpaceLinkState).mockResolvedValue(LINK_1_CONFIRMED);
    vi.mocked(mailListSpaceRules).mockResolvedValue([RULE_1]);
    vi.mocked(mailSaveSpaceRule).mockResolvedValue(RULE_1);
    vi.mocked(mailDeleteSpaceRule).mockResolvedValue(true);
    vi.mocked(mailOpenSpaceSession).mockResolvedValue(OPEN_RESULT);
    vi.mocked(mailCreateTaskInSpace).mockResolvedValue(TASK_1);
    vi.mocked(sendPrompt).mockResolvedValue("end_turn");
    vi.mocked(getBoard).mockResolvedValue(EMPTY_BOARD);
    vi.mocked(mailListAccounts).mockResolvedValue([ACCOUNT_1, ACCOUNT_2]);
    vi.mocked(mailGetSettings).mockResolvedValue({
      undoSendSecs: 8,
      translationModel: null,
      syncDays: 90,
      maxBootstrapThreads: 500,
      blobCacheMb: 256,
      autoSuggestSpaces: false,
      notifyNewMail: true,
      markReadOnView: true,
      remoteImageAllowedDomains: [],
      previewActions: ["archive", "star", "markRead"],
    });
    vi.mocked(mailListOutbox).mockResolvedValue([]);
    vi.mocked(mailListIdentities).mockResolvedValue([]);
    vi.mocked(mailListMailboxes).mockResolvedValue([]);
    vi.mocked(mailListThreads).mockResolvedValue([]);
    vi.mocked(mailGetThread).mockResolvedValue(THREAD_DETAIL);
  });

  it("loadLinksForThread and setLinkState fetch and refresh linksByThread", async () => {
    const links = await useMailLinks.getState().loadLinksForThread("acc_1", "t1");
    expect(links).toEqual([LINK_1]);
    expect(useMailLinks.getState().linksByThread["t1"]).toEqual([LINK_1]);

    vi.mocked(mailListSpaceLinks).mockResolvedValueOnce([LINK_1_CONFIRMED]);
    const updated = await useMailLinks
      .getState()
      .setLinkState("acc_1", "t1", "lnk_1", "confirmed", "/spaces/alpha");
    expect(mailSetSpaceLinkState).toHaveBeenCalledWith(
      "lnk_1",
      "confirmed",
      "/spaces/alpha",
    );
    expect(updated).toEqual(LINK_1_CONFIRMED);
    expect(useMailLinks.getState().linksByThread["t1"]).toEqual([
      LINK_1_CONFIRMED,
    ]);
  });

  it("loadRules, saveRule, and deleteRule manage rules list", async () => {
    await useMailLinks.getState().loadRules("/spaces/alpha");
    expect(mailListSpaceRules).toHaveBeenCalledWith("/spaces/alpha");
    expect(useMailLinks.getState().rules).toEqual([RULE_1]);

    const rule2: SpaceMailRule = {
      ...RULE_1,
      id: "smr_2",
      patternType: "subject_contains",
      pattern: "urgent",
    };
    vi.mocked(mailSaveSpaceRule).mockResolvedValueOnce(rule2);
    const saved = await useMailLinks
      .getState()
      .saveRule("/spaces/alpha", "subject_contains", "urgent");
    expect(saved).toEqual(rule2);
    expect(useMailLinks.getState().rules).toEqual([RULE_1, rule2]);

    const deleted = await useMailLinks.getState().deleteRule("smr_1");
    expect(deleted).toBe(true);
    expect(useMailLinks.getState().rules).toEqual([rule2]);
  });

  it("openSpaceSession registers session via addSession, switches to spaces + requestReturnToWorkspace, and dispatches unawaited sendPrompt", async () => {
    useAppMode.setState({ mode: "mail", returnToWorkspaceNonce: 2 });

    let resolveTurn!: (reason: StopReason) => void;
    vi.mocked(sendPrompt).mockImplementationOnce(
      () =>
        new Promise<StopReason>((resolve) => {
          resolveTurn = resolve;
        }),
    );

    const addSessionSpy = vi.spyOn(useSessions.getState(), "addSession");
    const addUserSpy = vi.spyOn(useSessions.getState(), "addUserMessage");
    const beginTurnSpy = vi.spyOn(useSessions.getState(), "beginTurn");
    const turnCompletedSpy = vi.spyOn(useSessions.getState(), "turnCompleted");

    const res = await useMailLinks
      .getState()
      .openSpaceSession("acc_1", "t1", "/spaces/alpha");

    // Resolved immediately while sendPrompt is still pending!
    expect(res).toEqual(OPEN_RESULT);
    expect(mailOpenSpaceSession).toHaveBeenCalledWith(
      "acc_1",
      "t1",
      "/spaces/alpha",
    );
    expect(addSessionSpy).toHaveBeenCalledWith(SESSION_1);
    expect(useSessions.getState().activeSessionId).toBe("sess_handoff_1");
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(3);
    expect(addUserSpy).toHaveBeenCalledWith(
      "sess_handoff_1",
      OPEN_RESULT.seedPrompt,
    );
    expect(beginTurnSpy).toHaveBeenCalledWith("sess_handoff_1");
    expect(sendPrompt).toHaveBeenCalledWith(
      "sess_handoff_1",
      OPEN_RESULT.seedPrompt,
    );
    expect(useSessions.getState().inTurn["sess_handoff_1"]).toBe(true);
    expect(turnCompletedSpy).not.toHaveBeenCalled();

    resolveTurn("end_turn");
    await flushMicrotasks();

    expect(turnCompletedSpy).toHaveBeenCalledWith("sess_handoff_1", "end_turn");
    expect(useSessions.getState().inTurn["sess_handoff_1"]).toBe(false);
  });

  it("openSpaceSession settles inTurn and records error when unawaited sendPrompt rejects", async () => {
    vi.mocked(sendPrompt).mockRejectedValueOnce(new Error("worker crashed"));

    await useMailLinks
      .getState()
      .openSpaceSession("acc_1", "t1", "/spaces/alpha");
    await flushMicrotasks();

    expect(useSessions.getState().inTurn["sess_handoff_1"]).toBe(false);
    expect(useMailLinks.getState().error).toContain("worker crashed");
  });

  it("createTaskInSpace refreshes useTasks when that Space board is already loaded and skips when unloaded", async () => {
    // Unloaded board: refresh is NOT called
    const t1 = await useMailLinks
      .getState()
      .createTaskInSpace(
        "acc_1",
        "t1",
        "/spaces/alpha",
        "Investigate parser crash",
        "From Bob",
      );
    expect(t1).toEqual(TASK_1);
    expect(mailCreateTaskInSpace).toHaveBeenCalledWith(
      "acc_1",
      "t1",
      "/spaces/alpha",
      "Investigate parser crash",
      "From Bob",
    );
    expect(getBoard).not.toHaveBeenCalled();

    // Loaded board: refresh IS called
    useTasks.setState({ boardsBySpace: { "/spaces/alpha": EMPTY_BOARD } });
    await useMailLinks
      .getState()
      .createTaskInSpace(
        "acc_1",
        "t1",
        "/spaces/alpha",
        "Investigate parser crash",
      );
    expect(getBoard).toHaveBeenCalledWith("/spaces/alpha");
  });

  it("openThreadFromDeepLink switches mode to mail, calls loadInitial when !loadedOnce, selects account and thread", async () => {
    useAppMode.setState({ mode: "spaces" });
    expect(useMail.getState().loadedOnce).toBe(false);

    await useMailLinks.getState().openThreadFromDeepLink("acc_2", "t1");

    expect(useAppMode.getState().mode).toBe("mail");
    expect(mailListAccounts).toHaveBeenCalledTimes(1);
    expect(useMail.getState().loadedOnce).toBe(true);
    expect(useMail.getState().activeAccountId).toBe("acc_2");
    expect(useMail.getState().activeThreadId).toBe("t1");
    expect(mailGetThread).toHaveBeenCalledWith("acc_2", "t1");

    // Second deep link when already loaded + on same account skips loadInitial & selectAccount
    vi.clearAllMocks();
    await useMailLinks.getState().openThreadFromDeepLink("acc_2", "t1");
    expect(mailListAccounts).not.toHaveBeenCalled();
    expect(mailGetThread).toHaveBeenCalledWith("acc_2", "t1");
  });

  it("openThreadFromDeepLink refuses the handoff while Mail Mode is switched off", async () => {
    // "Show Mail in the mode switcher" is the ONE gate on entering Mail Mode.
    // A linked-mail chip in a Task would otherwise look like it worked and show
    // nothing, so the handoff is refused before ANY of it happens: no mode
    // switch, no load, no thread selection.
    useSettings.getState().setSettings(makeSettings({ mailModeEnabled: false }));
    useAppMode.setState({ mode: "spaces" });

    await useMailLinks.getState().openThreadFromDeepLink("acc_2", "t1");

    expect(useAppMode.getState().mode).toBe("spaces");
    expect(mailListAccounts).not.toHaveBeenCalled();
    expect(mailGetThread).not.toHaveBeenCalled();
    expect(useMail.getState().activeThreadId).toBeNull();
  });

  it("openThreadFromDeepLink still works when Mail is explicitly enabled", async () => {
    // The guard branches on `=== false`, so an enabled setting behaves exactly as
    // before. (The `settings === null` loading case is covered by the test above,
    // which runs with no settings at all and still proceeds.)
    useSettings.getState().setSettings(makeSettings({ mailModeEnabled: true }));
    await useMailLinks.getState().openThreadFromDeepLink("acc_2", "t1");
    expect(useAppMode.getState().mode).toBe("mail");
    expect(mailGetThread).toHaveBeenCalledWith("acc_2", "t1");
  });
});
