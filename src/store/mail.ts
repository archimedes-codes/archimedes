import { create } from "zustand";
import { describeIpcError } from "@/lib/ipcError";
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
  type DraftInput,
  type MailAccount,
  type MailAccountStatusPayload,
  type MailDraftReadyPayload,
  type MailIdentity,
  type MailMutation,
  type MailOutboxUpdatedPayload,
  type MailSettings,
  type MailSyncUpdatedPayload,
  type MailThreadDetail,
  type MailThreadSummary,
  type Mailbox,
  type OutboxEntry,
  type SavedDraft,
  type SmartCategory,
} from "@/lib/tauri";

export type MailSmartFilter = SmartCategory | "all" | "linked";

export interface QueueSendParams {
  draftEmailId: string;
  identityId: string;
  subject: string;
  toSummary: string;
}

export interface MailState {
  accounts: MailAccount[];
  identities: MailIdentity[];
  activeAccountId: string | null;
  mailboxes: Mailbox[];
  activeMailboxId: string | null;
  smartFilter: MailSmartFilter;
  threads: MailThreadSummary[];
  activeThreadId: string | null;
  activeThread: MailThreadDetail | null;
  searchQuery: string;
  searchResults: MailThreadSummary[] | null;
  outbox: OutboxEntry[];
  settings: MailSettings | null;
  loading: boolean;
  error: string | null;
  composerDraft: DraftInput | null;
  draftAgentNotice: boolean;
  loadedOnce: boolean;

  loadInitial: () => Promise<void>;
  selectAccount: (accountId: string) => Promise<void>;
  selectMailbox: (mailboxId: string | null) => Promise<void>;
  setSmartFilter: (filter: MailSmartFilter) => Promise<void>;
  selectThread: (threadId: string | null) => Promise<void>;
  runSearch: (query: string, remote?: boolean) => Promise<void>;
  mutateSelected: (emailIds: string[], mutation: MailMutation) => Promise<void>;
  openComposer: (draft?: Partial<DraftInput>) => void;
  closeComposer: () => void;
  saveDraft: (draft: DraftInput) => Promise<SavedDraft | null>;
  queueSend: (params: QueueSendParams) => Promise<OutboxEntry | null>;
  cancelSend: (outboxId: string) => Promise<boolean>;
  connectFastmailOAuth: () => Promise<MailAccount | null>;
  connectApiToken: (
    token: string,
    sessionUrl?: string | null,
  ) => Promise<MailAccount | null>;
  disconnectAccount: (accountId: string) => Promise<void>;
  syncNow: (accountId?: string) => Promise<void>;
  saveSettings: (settings: MailSettings) => Promise<void>;
  applySyncEvent: (payload: MailSyncUpdatedPayload) => Promise<void>;
  applyAccountStatusEvent: (payload: MailAccountStatusPayload) => void;
  applyOutboxEvent: (payload: MailOutboxUpdatedPayload) => void;
  applyDraftReadyEvent: (payload: MailDraftReadyPayload) => void;
}

function defaultMailboxId(mailboxes: Mailbox[]): string | null {
  const inbox = mailboxes.find(
    (mb) => mb.role?.toLowerCase() === "inbox",
  );
  return inbox?.id ?? mailboxes[0]?.id ?? null;
}

function smartFilterQuery(filter: MailSmartFilter): {
  smartCategory: SmartCategory | null;
  linkedOnly: boolean;
} {
  if (filter === "all") {
    return { smartCategory: null, linkedOnly: false };
  }
  if (filter === "linked") {
    return { smartCategory: null, linkedOnly: true };
  }
  return { smartCategory: filter, linkedOnly: false };
}

function upsertById<T extends { id: string }>(list: T[], item: T): T[] {
  const idx = list.findIndex((existing) => existing.id === item.id);
  if (idx === -1) return [...list, item];
  const next = list.slice();
  next[idx] = item;
  return next;
}

async function fetchAccountView(
  accountId: string,
  preferredMailboxId: string | null,
  filter: MailSmartFilter,
): Promise<{
  identities: MailIdentity[];
  mailboxes: Mailbox[];
  activeMailboxId: string | null;
  threads: MailThreadSummary[];
}> {
  const [identities, mailboxes] = await Promise.all([
    mailListIdentities(accountId),
    mailListMailboxes(accountId),
  ]);
  const activeMailboxId =
    preferredMailboxId && mailboxes.some((mb) => mb.id === preferredMailboxId)
      ? preferredMailboxId
      : defaultMailboxId(mailboxes);
  const { smartCategory, linkedOnly } = smartFilterQuery(filter);
  const threads = await mailListThreads({
    accountId,
    mailboxId: activeMailboxId,
    smartCategory,
    linkedOnly,
  });
  return { identities, mailboxes, activeMailboxId, threads };
}

export const useMail = create<MailState>((set, get) => ({
  accounts: [],
  identities: [],
  activeAccountId: null,
  mailboxes: [],
  activeMailboxId: null,
  smartFilter: "all",
  threads: [],
  activeThreadId: null,
  activeThread: null,
  searchQuery: "",
  searchResults: null,
  outbox: [],
  settings: null,
  loading: false,
  error: null,
  composerDraft: null,
  draftAgentNotice: false,
  loadedOnce: false,

  loadInitial: async () => {
    set({ loading: true, error: null });
    try {
      const [accounts, settings, outbox] = await Promise.all([
        mailListAccounts(),
        mailGetSettings(),
        mailListOutbox(null),
      ]);
      const current = get();
      const activeAccountId =
        current.activeAccountId &&
        accounts.some((acc) => acc.id === current.activeAccountId)
          ? current.activeAccountId
          : (accounts[0]?.id ?? null);

      if (!activeAccountId) {
        set({
          accounts,
          settings,
          outbox,
          activeAccountId: null,
          identities: [],
          mailboxes: [],
          activeMailboxId: null,
          threads: [],
          activeThreadId: null,
          activeThread: null,
          loading: false,
          loadedOnce: true,
        });
        return;
      }

      const view = await fetchAccountView(
        activeAccountId,
        current.activeMailboxId,
        current.smartFilter,
      );
      set({
        accounts,
        settings,
        outbox,
        activeAccountId,
        ...view,
        loading: false,
        loadedOnce: true,
      });
    } catch (err) {
      set({
        error: describeIpcError(err),
        loading: false,
        loadedOnce: true,
      });
    }
  },

  selectAccount: async (accountId) => {
    set({
      activeAccountId: accountId,
      activeMailboxId: null,
      activeThreadId: null,
      activeThread: null,
      searchQuery: "",
      searchResults: null,
      loading: true,
      error: null,
    });
    try {
      const [view, outbox] = await Promise.all([
        fetchAccountView(accountId, null, get().smartFilter),
        mailListOutbox(accountId),
      ]);
      if (get().activeAccountId !== accountId) return;
      set({
        ...view,
        outbox,
        loading: false,
      });
    } catch (err) {
      set({ error: describeIpcError(err), loading: false });
    }
  },

  selectMailbox: async (mailboxId) => {
    const { activeAccountId, smartFilter } = get();
    set({
      activeMailboxId: mailboxId,
      searchQuery: "",
      searchResults: null,
      activeThreadId: null,
      activeThread: null,
      loading: Boolean(activeAccountId),
      error: null,
    });
    if (!activeAccountId) return;
    try {
      const { smartCategory, linkedOnly } = smartFilterQuery(smartFilter);
      const threads = await mailListThreads({
        accountId: activeAccountId,
        mailboxId,
        smartCategory,
        linkedOnly,
      });
      if (
        get().activeAccountId !== activeAccountId ||
        get().activeMailboxId !== mailboxId
      ) {
        return;
      }
      set({ threads, loading: false });
    } catch (err) {
      set({ error: describeIpcError(err), loading: false });
    }
  },

  setSmartFilter: async (filter) => {
    const { activeAccountId, activeMailboxId } = get();
    set({
      smartFilter: filter,
      loading: Boolean(activeAccountId),
      error: null,
    });
    if (!activeAccountId) return;
    try {
      const { smartCategory, linkedOnly } = smartFilterQuery(filter);
      const threads = await mailListThreads({
        accountId: activeAccountId,
        mailboxId: activeMailboxId,
        smartCategory,
        linkedOnly,
      });
      if (get().smartFilter !== filter) return;
      set({ threads, loading: false });
    } catch (err) {
      set({ error: describeIpcError(err), loading: false });
    }
  },

  selectThread: async (threadId) => {
    if (!threadId) {
      set({ activeThreadId: null, activeThread: null });
      return;
    }
    const { activeAccountId } = get();
    set({ activeThreadId: threadId, error: null });
    if (!activeAccountId) return;
    try {
      const detail = await mailGetThread(activeAccountId, threadId);
      if (get().activeThreadId !== threadId) return;
      set({ activeThread: detail });
    } catch (err) {
      set({ error: describeIpcError(err) });
    }
  },

  runSearch: async (query, remote = false) => {
    const trimmed = query.trim();
    set({ searchQuery: query, error: null });
    if (!trimmed) {
      set({ searchResults: null });
      return;
    }
    const { activeAccountId, activeMailboxId } = get();
    if (!activeAccountId) return;
    set({ loading: true });
    try {
      const results = await mailSearch({
        accountId: activeAccountId,
        query: trimmed,
        mailboxId: activeMailboxId,
        remote,
      });
      if (get().searchQuery !== query) return;
      set({ searchResults: results, loading: false });
    } catch (err) {
      set({ error: describeIpcError(err), loading: false });
    }
  },

  mutateSelected: async (emailIds, mutation) => {
    const { activeAccountId, activeMailboxId, activeThreadId, smartFilter } =
      get();
    if (!activeAccountId || emailIds.length === 0) return;
    set({ error: null });
    try {
      await mailMutateMessages(activeAccountId, emailIds, mutation);
      const { smartCategory, linkedOnly } = smartFilterQuery(smartFilter);
      const [mailboxes, threads, activeThread] = await Promise.all([
        mailListMailboxes(activeAccountId),
        mailListThreads({
          accountId: activeAccountId,
          mailboxId: activeMailboxId,
          smartCategory,
          linkedOnly,
        }),
        activeThreadId
          ? mailGetThread(activeAccountId, activeThreadId)
          : Promise.resolve(null),
      ]);
      set({
        mailboxes,
        threads,
        ...(activeThreadId ? { activeThread } : {}),
      });
    } catch (err) {
      set({ error: describeIpcError(err) });
    }
  },

  openComposer: (draft) => {
    const { activeAccountId, identities } = get();
    const accountId = draft?.accountId ?? activeAccountId ?? "";
    const identityId =
      draft?.identityId !== undefined
        ? draft.identityId
        : (identities[0]?.id ?? null);
    set({
      composerDraft: {
        draftId: draft?.draftId ?? null,
        accountId,
        identityId,
        inReplyTo: draft?.inReplyTo ?? null,
        references: draft?.references ?? [],
        threadId: draft?.threadId ?? null,
        to: draft?.to ?? [],
        cc: draft?.cc ?? [],
        bcc: draft?.bcc ?? [],
        subject: draft?.subject ?? "",
        textBody: draft?.textBody ?? "",
        htmlBody: draft?.htmlBody ?? null,
        attachmentBlobIds: draft?.attachmentBlobIds ?? [],
      },
      draftAgentNotice: false,
    });
  },

  closeComposer: () => set({ composerDraft: null, draftAgentNotice: false }),

  saveDraft: async (draft) => {
    set({ error: null });
    try {
      const saved = await mailSaveDraft(draft);
      set((state) => ({
        composerDraft: state.composerDraft
          ? {
              ...state.composerDraft,
              draftId: saved.draftEmailId,
              threadId: saved.threadId,
            }
          : null,
      }));
      return saved;
    } catch (err) {
      set({ error: describeIpcError(err) });
      return null;
    }
  },

  queueSend: async (params) => {
    const accountId = get().composerDraft?.accountId || get().activeAccountId;
    if (!accountId) return null;
    set({ error: null });
    try {
      const entry = await mailQueueSend({ accountId, ...params });
      set((state) => ({
        outbox: upsertById(state.outbox, entry),
        composerDraft: null,
        draftAgentNotice: false,
      }));
      return entry;
    } catch (err) {
      set({ error: describeIpcError(err) });
      return null;
    }
  },

  cancelSend: async (outboxId) => {
    set({ error: null });
    try {
      const cancelled = await mailCancelSend(outboxId);
      if (cancelled) {
        set((state) => ({
          outbox: state.outbox.filter((entry) => entry.id !== outboxId),
        }));
      }
      return cancelled;
    } catch (err) {
      set({ error: describeIpcError(err) });
      return false;
    }
  },

  connectFastmailOAuth: async () => {
    set({ loading: true, error: null });
    try {
      const account = await mailConnectFastmailOauth();
      set((state) => ({
        accounts: upsertById(state.accounts, account),
        loading: false,
      }));
      await get().selectAccount(account.id);
      return account;
    } catch (err) {
      set({ error: describeIpcError(err), loading: false });
      return null;
    }
  },

  connectApiToken: async (token, sessionUrl = null) => {
    set({ loading: true, error: null });
    try {
      const account = await mailConnectApiToken(token, sessionUrl);
      set((state) => ({
        accounts: upsertById(state.accounts, account),
        loading: false,
      }));
      await get().selectAccount(account.id);
      return account;
    } catch (err) {
      set({ error: describeIpcError(err), loading: false });
      return null;
    }
  },

  disconnectAccount: async (accountId) => {
    set({ error: null });
    try {
      await mailDisconnectAccount(accountId);
      const remaining = get().accounts.filter((acc) => acc.id !== accountId);
      const wasActive = get().activeAccountId === accountId;
      set({ accounts: remaining });
      if (wasActive) {
        const nextId = remaining[0]?.id ?? null;
        if (nextId) {
          await get().selectAccount(nextId);
        } else {
          set({
            activeAccountId: null,
            identities: [],
            mailboxes: [],
            activeMailboxId: null,
            threads: [],
            activeThreadId: null,
            activeThread: null,
            outbox: [],
          });
        }
      }
    } catch (err) {
      set({ error: describeIpcError(err) });
    }
  },

  syncNow: async (accountId) => {
    const target = accountId ?? get().activeAccountId;
    if (!target) return;
    set({ error: null });
    try {
      await mailSyncNow(target);
      if (get().activeAccountId === target) {
        await get().applySyncEvent({ accountId: target, syncedAt: Date.now() });
      }
    } catch (err) {
      set({ error: describeIpcError(err) });
    }
  },

  saveSettings: async (settings) => {
    set({ error: null });
    try {
      await mailSaveSettings(settings);
      set({ settings });
    } catch (err) {
      set({ error: describeIpcError(err) });
    }
  },

  applySyncEvent: async (payload) => {
    const { activeAccountId, activeMailboxId, activeThreadId, smartFilter } =
      get();
    if (!activeAccountId || payload.accountId !== activeAccountId) return;
    try {
      const { smartCategory, linkedOnly } = smartFilterQuery(smartFilter);
      const [mailboxes, threads, activeThread] = await Promise.all([
        mailListMailboxes(activeAccountId),
        mailListThreads({
          accountId: activeAccountId,
          mailboxId: activeMailboxId,
          smartCategory,
          linkedOnly,
        }),
        activeThreadId
          ? mailGetThread(activeAccountId, activeThreadId)
          : Promise.resolve(null),
      ]);
      if (get().activeAccountId !== activeAccountId) return;
      set({
        mailboxes,
        threads,
        ...(activeThreadId ? { activeThread } : {}),
      });
    } catch {
      // Background refresh failures surface via account-status events.
    }
  },

  applyAccountStatusEvent: (payload) => {
    set((state) => {
      if (payload.disconnected) {
        const remaining = state.accounts.filter(
          (acc) => acc.id !== payload.accountId,
        );
        const wasActive = state.activeAccountId === payload.accountId;
        return {
          accounts: remaining,
          ...(wasActive
            ? {
                activeAccountId: remaining[0]?.id ?? null,
                identities: [],
                mailboxes: [],
                activeMailboxId: null,
                threads: [],
                activeThreadId: null,
                activeThread: null,
              }
            : {}),
        };
      }
      if (payload.account) {
        return { accounts: upsertById(state.accounts, payload.account) };
      }
      return {
        accounts: state.accounts.map((acc) =>
          acc.id === payload.accountId
            ? {
                ...acc,
                status: payload.status ?? acc.status,
                lastError:
                  payload.lastError !== undefined
                    ? payload.lastError
                    : acc.lastError,
                lastSyncedAt:
                  payload.lastSyncedAt !== undefined
                    ? payload.lastSyncedAt
                    : acc.lastSyncedAt,
              }
            : acc,
        ),
      };
    });
  },

  applyOutboxEvent: (payload) => {
    set((state) => {
      if (payload.status === "sent" || payload.status === "cancelled") {
        return {
          outbox: state.outbox.filter((item) => item.id !== payload.outboxId),
        };
      }
      return {
        outbox: upsertById(state.outbox, payload.entry),
      };
    });
  },

  applyDraftReadyEvent: (payload) => {
    set({
      composerDraft: {
        draftId: payload.draftEmailId,
        accountId: payload.accountId,
        identityId: payload.identityId,
        inReplyTo: null,
        references: [],
        threadId: payload.threadId,
        to: payload.to,
        cc: payload.cc,
        bcc: payload.bcc,
        subject: payload.subject,
        textBody: payload.textBody,
        htmlBody: payload.htmlBody,
        attachmentBlobIds: [],
      },
      draftAgentNotice: true,
    });
  },
}));
