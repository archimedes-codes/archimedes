import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  DraftInput,
  MailAccount,
  MailIdentity,
  MailSettings,
  MailThreadDetail,
  MailThreadSummary,
  Mailbox,
  OutboxEntry,
  SavedDraft,
} from "@/lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual = await vi.importActual<typeof import("@/lib/tauri")>("@/lib/tauri");
  return {
    ...actual,
    mailListAccounts: vi.fn(),
    mailListIdentities: vi.fn(),
    mailConnectFastmailOauth: vi.fn(),
    mailConnectApiToken: vi.fn(),
    mailDisconnectAccount: vi.fn(),
    mailSyncNow: vi.fn(),
    mailGetSettings: vi.fn(),
    mailSaveSettings: vi.fn(),
    mailListMailboxes: vi.fn(),
    mailListThreads: vi.fn(),
    mailGetThread: vi.fn(),
    mailSearch: vi.fn(),
    mailMutateMessages: vi.fn(),
    mailSaveDraft: vi.fn(),
    mailQueueSend: vi.fn(),
    mailCancelSend: vi.fn(),
    mailListOutbox: vi.fn(),
    mailDownloadAttachment: vi.fn(),
  };
});

import {
  mailCancelSend,
  mailConnectApiToken,
  mailConnectFastmailOauth,
  mailDisconnectAccount,
  mailGetSettings,
  mailGetThread,
  mailListAccounts,
  mailListIdentities,
  mailListMailboxes,
  mailListOutbox,
  mailListThreads,
  mailMutateMessages,
  mailQueueSend,
  mailSaveDraft,
  mailSaveSettings,
  mailSearch,
  mailSyncNow,
} from "@/lib/tauri";
import { resetStores } from "../test/resetStores";
import { useMail } from "./mail";

const ACCOUNT_1: MailAccount = {
  id: "acc_1",
  provider: "fastmailJmap",
  authKind: "oauth",
  email: "alice@fastmail.com",
  displayName: "Alice",
  jmapAccountId: "u1",
  status: "idle",
  lastError: null,
  lastSyncedAt: 1_700_000_000_000,
  credentialBackend: "keyring",
};

const ACCOUNT_2: MailAccount = {
  id: "acc_2",
  provider: "fastmailJmap",
  authKind: "apiToken",
  email: "bob@fastmail.com",
  displayName: "Bob",
  jmapAccountId: "u2",
  status: "idle",
  lastError: null,
  lastSyncedAt: null,
  credentialBackend: "file",
};

const IDENTITY_1: MailIdentity = {
  id: "id_1",
  accountId: "acc_1",
  name: "Alice",
  email: "alice@fastmail.com",
  replyTo: [],
  textSignature: "",
  htmlSignature: "",
  mayDelete: false,
};

const INBOX: Mailbox = {
  id: "mb_inbox",
  accountId: "acc_1",
  name: "Inbox",
  parentId: null,
  role: "inbox",
  sortOrder: 0,
  totalEmails: 10,
  unreadEmails: 2,
  totalThreads: 5,
  unreadThreads: 2,
};

const ARCHIVE: Mailbox = {
  id: "mb_archive",
  accountId: "acc_1",
  name: "Archive",
  parentId: null,
  role: "archive",
  sortOrder: 1,
  totalEmails: 20,
  unreadEmails: 0,
  totalThreads: 12,
  unreadThreads: 0,
};

const THREAD_1: MailThreadSummary = {
  id: "t1",
  accountId: "acc_1",
  subject: "Quarterly roadmap",
  snippet: "Let us review Q4 milestones",
  participants: [{ name: "Carol", email: "carol@example.com" }],
  lastReceivedAt: 1_700_000_000_000,
  messageCount: 1,
  unreadCount: 1,
  isFlagged: false,
  hasAttachments: false,
  smartCategory: "people",
  mailboxIds: ["mb_inbox"],
  spaceLinks: [],
};

const THREAD_DETAIL_1: MailThreadDetail = {
  summary: THREAD_1,
  messages: [
    {
      id: "m1",
      accountId: "acc_1",
      threadId: "t1",
      mailboxIds: ["mb_inbox"],
      from: [{ name: "Carol", email: "carol@example.com" }],
      to: [{ name: "Alice", email: "alice@fastmail.com" }],
      cc: [],
      bcc: [],
      replyTo: [],
      subject: "Quarterly roadmap",
      receivedAt: 1_700_000_000_000,
      sentAt: 1_700_000_000_000,
      preview: "Let us review Q4 milestones",
      textBody: "Let us review Q4 milestones",
      htmlBodySanitized: "<p>Let us review Q4 milestones</p>",
      hasRemoteImages: false,
      isSeen: false,
      isFlagged: false,
      isDraft: false,
      smartCategory: "people",
      authResults: null,
      listUnsubscribe: null,
      attachments: [],
    },
  ],
};

const DEFAULT_SETTINGS: MailSettings = {
  undoSendSecs: 8,
  translationModel: null,
  syncDays: 90,
  maxBootstrapThreads: 500,
  blobCacheMb: 256,
};

const OUTBOX_1: OutboxEntry = {
  id: "outbox_1",
  accountId: "acc_1",
  draftEmailId: "draft_1",
  identityId: "id_1",
  subject: "Hello",
  toSummary: "carol@example.com",
  sendAtMs: 1_700_000_008_000,
  status: "queued",
  attempts: 0,
  lastError: null,
  createdAtMs: 1_700_000_000_000,
};

describe("useMail store", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();

    vi.mocked(mailListAccounts).mockResolvedValue([ACCOUNT_1]);
    vi.mocked(mailGetSettings).mockResolvedValue(DEFAULT_SETTINGS);
    vi.mocked(mailListOutbox).mockResolvedValue([]);
    vi.mocked(mailListIdentities).mockResolvedValue([IDENTITY_1]);
    vi.mocked(mailListMailboxes).mockResolvedValue([ARCHIVE, INBOX]);
    vi.mocked(mailListThreads).mockResolvedValue([THREAD_1]);
    vi.mocked(mailGetThread).mockResolvedValue(THREAD_DETAIL_1);
    vi.mocked(mailSearch).mockResolvedValue([THREAD_1]);
    vi.mocked(mailMutateMessages).mockResolvedValue(undefined);
    vi.mocked(mailSaveDraft).mockResolvedValue({
      draftEmailId: "draft_1",
      threadId: "t1",
    } satisfies SavedDraft);
    vi.mocked(mailQueueSend).mockResolvedValue(OUTBOX_1);
    vi.mocked(mailCancelSend).mockResolvedValue(true);
    vi.mocked(mailConnectFastmailOauth).mockResolvedValue(ACCOUNT_2);
    vi.mocked(mailConnectApiToken).mockResolvedValue(ACCOUNT_2);
    vi.mocked(mailDisconnectAccount).mockResolvedValue(undefined);
    vi.mocked(mailSyncNow).mockResolvedValue(undefined);
    vi.mocked(mailSaveSettings).mockResolvedValue(undefined);
  });

  it("loadInitial populates accounts, prefers inbox mailbox, loads threads, and marks loadedOnce", async () => {
    await useMail.getState().loadInitial();

    const state = useMail.getState();
    expect(state.loadedOnce).toBe(true);
    expect(state.loading).toBe(false);
    expect(state.error).toBeNull();
    expect(state.accounts).toEqual([ACCOUNT_1]);
    expect(state.activeAccountId).toBe("acc_1");
    expect(state.identities).toEqual([IDENTITY_1]);
    expect(state.activeMailboxId).toBe("mb_inbox");
    expect(state.threads).toEqual([THREAD_1]);
    expect(state.settings).toEqual(DEFAULT_SETTINGS);

    expect(mailListThreads).toHaveBeenCalledWith({
      accountId: "acc_1",
      mailboxId: "mb_inbox",
      smartCategory: null,
      linkedOnly: false,
    });
  });

  it("loadInitial handles zero accounts cleanly without calling mailbox/thread commands", async () => {
    vi.mocked(mailListAccounts).mockResolvedValueOnce([]);
    await useMail.getState().loadInitial();

    const state = useMail.getState();
    expect(state.loadedOnce).toBe(true);
    expect(state.accounts).toEqual([]);
    expect(state.activeAccountId).toBeNull();
    expect(state.mailboxes).toEqual([]);
    expect(state.threads).toEqual([]);
    expect(mailListMailboxes).not.toHaveBeenCalled();
    expect(mailListThreads).not.toHaveBeenCalled();
  });

  it("setSmartFilter maps people/linked/all to smartCategory and linkedOnly wire args", async () => {
    await useMail.getState().loadInitial();
    vi.mocked(mailListThreads).mockClear();

    await useMail.getState().setSmartFilter("people");
    expect(mailListThreads).toHaveBeenLastCalledWith({
      accountId: "acc_1",
      mailboxId: "mb_inbox",
      smartCategory: "people",
      linkedOnly: false,
    });

    await useMail.getState().setSmartFilter("linked");
    expect(mailListThreads).toHaveBeenLastCalledWith({
      accountId: "acc_1",
      mailboxId: "mb_inbox",
      smartCategory: null,
      linkedOnly: true,
    });

    await useMail.getState().setSmartFilter("all");
    expect(mailListThreads).toHaveBeenLastCalledWith({
      accountId: "acc_1",
      mailboxId: "mb_inbox",
      smartCategory: null,
      linkedOnly: false,
    });
  });

  it("selectMailbox and selectThread load thread detail and clear stale search", async () => {
    await useMail.getState().loadInitial();
    await useMail.getState().runSearch("roadmap", true);
    expect(useMail.getState().searchResults).toEqual([THREAD_1]);
    expect(mailSearch).toHaveBeenCalledWith({
      accountId: "acc_1",
      query: "roadmap",
      mailboxId: "mb_inbox",
      remote: true,
    });

    await useMail.getState().selectMailbox("mb_archive");
    expect(useMail.getState().activeMailboxId).toBe("mb_archive");
    expect(useMail.getState().searchQuery).toBe("");
    expect(useMail.getState().searchResults).toBeNull();

    await useMail.getState().selectThread("t1");
    expect(mailGetThread).toHaveBeenCalledWith("acc_1", "t1");
    expect(useMail.getState().activeThread).toEqual(THREAD_DETAIL_1);
  });

  it("mutateSelected forwards mutation and refreshes threads", async () => {
    await useMail.getState().loadInitial();
    await useMail.getState().selectThread("t1");
    vi.mocked(mailListThreads).mockClear();

    await useMail.getState().mutateSelected(["m1"], { kind: "archive" });
    expect(mailMutateMessages).toHaveBeenCalledWith("acc_1", ["m1"], {
      kind: "archive",
    });
    expect(mailListThreads).toHaveBeenCalledTimes(1);
    expect(mailGetThread).toHaveBeenCalledWith("acc_1", "t1");
  });

  it("composer lifecycle: openComposer -> saveDraft -> queueSend -> cancelSend", async () => {
    await useMail.getState().loadInitial();

    useMail.getState().openComposer({ subject: "Draft subject" });
    const draft = useMail.getState().composerDraft as DraftInput;
    expect(draft).not.toBeNull();
    expect(draft.accountId).toBe("acc_1");
    expect(draft.identityId).toBe("id_1");
    expect(draft.subject).toBe("Draft subject");

    const saved = await useMail.getState().saveDraft(draft);
    expect(saved).toEqual({ draftEmailId: "draft_1", threadId: "t1" });
    expect(useMail.getState().composerDraft?.draftId).toBe("draft_1");

    const queued = await useMail.getState().queueSend({
      draftEmailId: "draft_1",
      identityId: "id_1",
      subject: "Draft subject",
      toSummary: "carol@example.com",
    });
    expect(queued).toEqual(OUTBOX_1);
    expect(useMail.getState().composerDraft).toBeNull();
    expect(useMail.getState().outbox).toEqual([OUTBOX_1]);

    const cancelled = await useMail.getState().cancelSend("outbox_1");
    expect(cancelled).toBe(true);
    expect(useMail.getState().outbox).toEqual([]);
  });

  it("connectApiToken / connectFastmailOAuth / disconnectAccount / syncNow / saveSettings", async () => {
    await useMail.getState().loadInitial();

    const connected = await useMail.getState().connectApiToken("fmu1-secret", null);
    expect(connected).toEqual(ACCOUNT_2);
    expect(useMail.getState().accounts.map((a) => a.id)).toEqual(["acc_1", "acc_2"]);
    expect(useMail.getState().activeAccountId).toBe("acc_2");

    await useMail.getState().syncNow();
    expect(mailSyncNow).toHaveBeenCalledWith("acc_2");

    await useMail.getState().disconnectAccount("acc_2");
    expect(mailDisconnectAccount).toHaveBeenCalledWith("acc_2");
    expect(useMail.getState().accounts.map((a) => a.id)).toEqual(["acc_1"]);
    expect(useMail.getState().activeAccountId).toBe("acc_1");

    const updatedSettings: MailSettings = { ...DEFAULT_SETTINGS, undoSendSecs: 15 };
    await useMail.getState().saveSettings(updatedSettings);
    expect(mailSaveSettings).toHaveBeenCalledWith(updatedSettings);
    expect(useMail.getState().settings).toEqual(updatedSettings);

    const oauthAcc = await useMail.getState().connectFastmailOAuth();
    expect(oauthAcc).toEqual(ACCOUNT_2);
  });

  it("event handlers update accounts, outbox, draft composer, and silently refresh on sync", async () => {
    await useMail.getState().loadInitial();
    vi.mocked(mailListThreads).mockClear();

    useMail.getState().applyAccountStatusEvent({
      accountId: "acc_1",
      status: "syncing",
      lastError: null,
      lastSyncedAt: 1_700_000_000_000,
    });
    expect(useMail.getState().accounts[0]?.status).toBe("syncing");

    useMail.getState().applyOutboxEvent({
      accountId: "acc_1",
      outboxId: "outbox_1",
      status: "queued",
      entry: OUTBOX_1,
    });
    expect(useMail.getState().outbox).toEqual([OUTBOX_1]);

    useMail.getState().applyOutboxEvent({
      accountId: "acc_1",
      outboxId: "outbox_1",
      status: "sent",
      entry: { ...OUTBOX_1, status: "sent" },
    });
    expect(useMail.getState().outbox).toEqual([]);

    useMail.getState().applyDraftReadyEvent({
      accountId: "acc_1",
      draftEmailId: "draft_agent",
      threadId: "t1",
      subject: "Re: Roadmap",
      to: [{ name: "Carol", email: "carol@example.com" }],
      cc: [],
      bcc: [],
      textBody: "Sounds good!",
      htmlBody: null,
      identityId: "id_1",
    });
    expect(useMail.getState().draftAgentNotice).toBe(true);
    expect(useMail.getState().composerDraft?.draftId).toBe("draft_agent");

    await useMail.getState().applySyncEvent({
      accountId: "acc_1",
      syncedAt: 1_700_000_010_000,
      upsertedMessages: 1,
    });
    expect(mailListThreads).toHaveBeenCalledTimes(1);

    useMail.getState().applyAccountStatusEvent({
      accountId: "acc_1",
      disconnected: true,
    });
    expect(useMail.getState().accounts).toEqual([]);
    expect(useMail.getState().activeAccountId).toBeNull();
  });

  it("surfaces ADR 0063 structured IPC errors in error state", async () => {
    vi.mocked(mailConnectApiToken).mockRejectedValueOnce({
      kind: "invalid_input",
      message: "invalid input: API token must not be empty",
    });

    const result = await useMail.getState().connectApiToken("", null);
    expect(result).toBeNull();
    expect(useMail.getState().error).toBe(
      "invalid input: API token must not be empty",
    );
  });
});
