import { describeIpcError } from "@/lib/ipcError";
import {
  mailGetThread,
  mailListMailboxes,
  mailMutateMessages,
  type MailMutation,
  type MailSettings,
  type MailThreadDetail,
  type MailThreadSummary,
  type Mailbox,
} from "../lib/tauri";
import {
  fetchThreadPage,
  listIsCurrent,
  listTokenOf,
  loadedRangeLimit,
  threadPageState,
  type MailSmartFilter,
} from "../lib/mailPaging";

export interface MailActionNotice {
  id: number;
  message: string;
}

export interface MailOptimisticSnapshot {
  threads: MailThreadSummary[];
  searchResults: MailThreadSummary[] | null;
  mailboxes: Mailbox[];
  activeThreadId: string | null;
  activeThread: MailThreadDetail | null;
}

export interface MailOptimisticPatch {
  threads: MailThreadSummary[];
  searchResults: MailThreadSummary[] | null;
  mailboxes: Mailbox[];
  activeThreadId: string | null;
  activeThread: MailThreadDetail | null;
  noticeMessage: string;
  removedActive: boolean;
}

let nextNoticeId = 1;

export function createActionNotice(message: string): MailActionNotice {
  return { id: nextNoticeId++, message };
}

export function describeMutationAction(mutation: MailMutation): string {
  switch (mutation.kind) {
    case "archive":
      return "Archived conversation";
    case "trash":
      return "Moved to Trash";
    case "moveToMailbox":
      return "Moved conversation";
    case "markSeen":
      return mutation.seen ? "Marked as read" : "Marked as unread";
    case "setFlagged":
      return mutation.flagged ? "Starred" : "Removed star";
  }
}

export function defaultMailSettings(): MailSettings {
  return {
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
  };
}

export function normalizeDomain(raw: string): string | null {
  const trimmed = raw.trim().toLowerCase().replace(/^@+/, "");
  if (!trimmed || !trimmed.includes(".") || /\s/.test(trimmed)) return null;
  return trimmed;
}

export function senderDomainOf(email?: string | null): string | null {
  if (!email) return null;
  const at = email.lastIndexOf("@");
  if (at < 0) return null;
  return normalizeDomain(email.slice(at + 1));
}

function removesFromCurrentView(
  mutation: MailMutation,
  activeMailboxId: string | null,
  mailboxes: Mailbox[],
): boolean {
  const activeRole =
    activeMailboxId !== null
      ? mailboxes
          .find((mb) => mb.id === activeMailboxId)
          ?.role?.toLowerCase() ?? null
      : null;
  switch (mutation.kind) {
    case "archive":
      return activeRole !== "archive";
    case "trash":
      return activeRole !== "trash";
    case "moveToMailbox":
      return activeMailboxId !== null && mutation.mailboxId !== activeMailboxId;
    case "markSeen":
    case "setFlagged":
      return false;
  }
}

function updateSummary(
  summary: MailThreadSummary,
  mutation: MailMutation,
): MailThreadSummary {
  switch (mutation.kind) {
    case "markSeen":
      return {
        ...summary,
        unreadCount: mutation.seen ? 0 : Math.max(1, summary.messageCount),
      };
    case "setFlagged":
      return { ...summary, isFlagged: mutation.flagged };
    default:
      return summary;
  }
}

function adjustMailboxUnread(
  mailboxes: Mailbox[],
  mailboxIds: string[],
  unreadDelta: number,
  threadDelta: number,
): Mailbox[] {
  if (unreadDelta === 0 && threadDelta === 0) return mailboxes;
  const target = new Set(mailboxIds);
  return mailboxes.map((mb) => {
    if (!target.has(mb.id)) return mb;
    return {
      ...mb,
      unreadThreads: Math.max(0, mb.unreadThreads + unreadDelta),
      unreadEmails: Math.max(0, mb.unreadEmails + unreadDelta),
      totalThreads: Math.max(0, mb.totalThreads + threadDelta),
    };
  });
}

export function applyOptimisticMutation(
  state: MailOptimisticSnapshot & { activeMailboxId: string | null },
  targetThreadId: string | null,
  mutation: MailMutation,
): MailOptimisticPatch {
  const noticeMessage = describeMutationAction(mutation);
  if (!targetThreadId) {
    return {
      threads: state.threads,
      searchResults: state.searchResults,
      mailboxes: state.mailboxes,
      activeThreadId: state.activeThreadId,
      activeThread: state.activeThread,
      noticeMessage,
      removedActive: false,
    };
  }

  const targetSummary =
    state.threads.find((t) => t.id === targetThreadId) ??
    state.searchResults?.find((t) => t.id === targetThreadId) ??
    (state.activeThread?.summary.id === targetThreadId
      ? state.activeThread.summary
      : undefined);

  const removes = removesFromCurrentView(
    mutation,
    state.activeMailboxId,
    state.mailboxes,
  );

  if (removes) {
    const visibleList = state.searchResults ?? state.threads;
    const oldIdx = visibleList.findIndex((t) => t.id === targetThreadId);
    const nextThreads = state.threads.filter((t) => t.id !== targetThreadId);
    const nextSearch = state.searchResults
      ? state.searchResults.filter((t) => t.id !== targetThreadId)
      : null;
    const nextVisible = nextSearch ?? nextThreads;

    const wasActive = state.activeThreadId === targetThreadId;
    let nextActiveId = state.activeThreadId;
    let nextActiveThread = state.activeThread;
    if (wasActive) {
      const replacement =
        oldIdx >= 0
          ? (nextVisible[oldIdx] ?? nextVisible[oldIdx - 1] ?? null)
          : (nextVisible[0] ?? null);
      nextActiveId = replacement?.id ?? null;
      nextActiveThread = null;
    }

    const wasUnread = (targetSummary?.unreadCount ?? 0) > 0;
    const nextMailboxes = targetSummary
      ? adjustMailboxUnread(
          state.mailboxes,
          targetSummary.mailboxIds,
          wasUnread ? -1 : 0,
          -1,
        )
      : state.mailboxes;

    return {
      threads: nextThreads,
      searchResults: nextSearch,
      mailboxes: nextMailboxes,
      activeThreadId: nextActiveId,
      activeThread: nextActiveThread,
      noticeMessage,
      removedActive: wasActive,
    };
  }

  const nextThreads = state.threads.map((t) =>
    t.id === targetThreadId ? updateSummary(t, mutation) : t,
  );
  const nextSearch = state.searchResults
    ? state.searchResults.map((t) =>
        t.id === targetThreadId ? updateSummary(t, mutation) : t,
      )
    : null;

  let nextActiveThread = state.activeThread;
  if (state.activeThread && state.activeThread.summary.id === targetThreadId) {
    nextActiveThread = {
      summary: updateSummary(state.activeThread.summary, mutation),
      messages: state.activeThread.messages.map((m) => {
        if (mutation.kind === "markSeen") return { ...m, isSeen: mutation.seen };
        if (mutation.kind === "setFlagged") {
          return { ...m, isFlagged: mutation.flagged };
        }
        return m;
      }),
    };
  }

  let nextMailboxes = state.mailboxes;
  if (mutation.kind === "markSeen" && targetSummary) {
    const wasUnread = targetSummary.unreadCount > 0;
    const unreadDelta =
      mutation.seen && wasUnread ? -1 : !mutation.seen && !wasUnread ? 1 : 0;
    nextMailboxes = adjustMailboxUnread(
      state.mailboxes,
      targetSummary.mailboxIds,
      unreadDelta,
      0,
    );
  }

  return {
    threads: nextThreads,
    searchResults: nextSearch,
    mailboxes: nextMailboxes,
    activeThreadId: state.activeThreadId,
    activeThread: nextActiveThread,
    noticeMessage,
    removedActive: false,
  };
}

export interface OptimisticMutationStoreState extends MailOptimisticSnapshot {
  activeAccountId: string | null;
  activeMailboxId: string | null;
  smartFilter: MailSmartFilter;
  listVersion: number;
  threadOffset: number;
  threadsHasMore: boolean;
  loading: boolean;
  error: string | null;
  actionNotice: MailActionNotice | null;
}

/**
 * Shared optimistic mutation executor for `mutateSelected` and `mutateThread`:
 * applies the optimistic patch synchronously, resolves email ids if needed,
 * sends the provider mutation, reconciles the loaded range, and rolls back on error.
 */
export async function executeOptimisticMutation(
  get: () => OptimisticMutationStoreState,
  set: (patch: Partial<OptimisticMutationStoreState>) => void,
  params: {
    targetThreadId: string | null;
    mutation: MailMutation;
    resolveEmailIds: (accountId: string) => Promise<string[]>;
  },
): Promise<void> {
  const state = get();
  const { activeAccountId } = state;
  if (!activeAccountId) return;

  const snapshot: MailOptimisticSnapshot = {
    threads: state.threads,
    searchResults: state.searchResults,
    mailboxes: state.mailboxes,
    activeThreadId: state.activeThreadId,
    activeThread: state.activeThread,
  };
  const patch = applyOptimisticMutation(
    { ...snapshot, activeMailboxId: state.activeMailboxId },
    params.targetThreadId,
    params.mutation,
  );
  const expectedActiveThreadId = patch.activeThreadId;
  const notice = createActionNotice(patch.noticeMessage);

  set({
    error: null,
    loading: false,
    listVersion: state.listVersion + 1,
    threads: patch.threads,
    searchResults: patch.searchResults,
    mailboxes: patch.mailboxes,
    activeThreadId: patch.activeThreadId,
    activeThread: patch.activeThread,
    actionNotice: notice,
  });

  const token = listTokenOf(get());
  const limit = loadedRangeLimit(get().threadOffset);
  try {
    const emailIds = await params.resolveEmailIds(activeAccountId);
    if (emailIds.length === 0) {
      if (listIsCurrent(token, get())) set({ ...snapshot });
      return;
    }
    await mailMutateMessages(activeAccountId, emailIds, params.mutation);
    const [mailboxes, threads, refreshedThread] = await Promise.all([
      mailListMailboxes(activeAccountId),
      fetchThreadPage(
        activeAccountId,
        token.mailboxId,
        token.smartFilter,
        0,
        limit,
      ),
      expectedActiveThreadId
        ? mailGetThread(activeAccountId, expectedActiveThreadId)
        : Promise.resolve(null),
    ]);
    if (
      !listIsCurrent(token, get()) ||
      get().activeThreadId !== expectedActiveThreadId
    ) {
      return;
    }
    set({
      mailboxes,
      threads,
      ...threadPageState(threads, 0, limit),
      ...(expectedActiveThreadId ? { activeThread: refreshedThread } : {}),
    });
  } catch (err) {
    if (listIsCurrent(token, get())) {
      set({
        ...snapshot,
        actionNotice:
          get().actionNotice?.id === notice.id ? null : get().actionNotice,
        error: describeIpcError(err),
      });
    } else {
      set({ error: describeIpcError(err) });
    }
  }
}
