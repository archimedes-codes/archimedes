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
  mailDeleteDraft,
  mailSaveDraft,
  mailSaveSettings,
  mailSearch,
  mailSyncNow,
  type DraftInput,
  type MailAccount,
  type MailAccountStatusPayload,
  type MailDraftReadyPayload,
  type MailIdentity,
  type MailMessage,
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
  /**
   * Which account owns the draft. Optional and defaulted, because the composer
   * already knows the account it is drafting on — but the outbox is NOT scoped that
   * way: `mailListOutbox(null)` returns rows for every account, so a failed row can
   * belong to an account the user has switched away from. Retrying such a row
   * through the ACTIVE account would look the draft up in the wrong Fastmail
   * account, so the retry names the row's own.
   */
  accountId?: string;
  /**
   * Leave an open composer alone. `queueSend` closes the composer because for the
   * composer's own Send the message it was writing is now queued — but the outbox's
   * Retry button is a second caller with a different situation: the user may have an
   * UNRELATED draft open, and autosave is debounced by 1.2s, so closing the composer
   * would discard unsaved work.
   */
  keepComposerOpen?: boolean;
}

export interface MailState {
  accounts: MailAccount[];
  identities: MailIdentity[];
  activeAccountId: string | null;
  mailboxes: Mailbox[];
  activeMailboxId: string | null;
  smartFilter: MailSmartFilter;
  threads: MailThreadSummary[];
  /**
   * How many threads of the current page-0 view have been fetched so far.
   * `mailListThreads` defaults to `limit: 50, offset: 0` and no caller used to
   * pass either, so an 800-thread mailbox was unreachable except by guessing
   * search terms. `threadOffset` is the offset the NEXT page will ask for.
   */
  threadOffset: number;
  /** Whether the last fetched page looked full, i.e. a newer page may exist. */
  threadsHasMore: boolean;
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
  /**
   * A per-open token for the composer, bumped ONLY where a genuinely different
   * draft is installed (`openComposer`, `applyDraftReadyEvent`) and never by
   * `saveDraft`.
   *
   * `MailComposer` derives its re-seed key from store state. Deriving it from
   * `composerDraft.draftId` was the bug: the first autosave of a NEW draft mints
   * a real JMAP id, the key flips `new:` → `M_123`, and the re-sync effect
   * overwrites whatever the user is typing with the store copy. `composerSeed`
   * changes exactly when a different draft arrives, so an id mint cannot re-seed
   * the fields while a real draft switch (a reply, an agent draft-ready, wave 6's
   * `editDraft`) still can.
   */
  composerSeed: number;
  loadedOnce: boolean;

  loadInitial: () => Promise<void>;
  selectAccount: (accountId: string) => Promise<void>;
  selectMailbox: (mailboxId: string | null) => Promise<void>;
  setSmartFilter: (filter: MailSmartFilter) => Promise<void>;
  loadMoreThreads: () => Promise<void>;
  selectThread: (threadId: string | null) => Promise<void>;
  runSearch: (query: string, remote?: boolean) => Promise<void>;
  mutateSelected: (emailIds: string[], mutation: MailMutation) => Promise<void>;
  openComposer: (draft?: Partial<DraftInput>) => void;
  /**
   * Continue a draft that already exists on the server, in place.
   *
   * THE BUG THIS CLOSES. `openComposer` accepts a `draftId` and `handleSend`
   * honours it, but no call site in the frontend ever passed one, so a draft found
   * in the Drafts mailbox — or the draft behind a failed send — could not be
   * resumed at all. Pressing Reply on it composed a NEW message, whose autosave
   * minted a SECOND draft and orphaned the first: a user who closed the composer
   * or restarted the app could never edit or send what they had saved.
   *
   * Passing the stored draft's own id is what makes this an EDIT rather than a
   * duplicate: `jmap/mutate.rs` destroys `draft.draft_id` once the replacement is
   * created, and it verifies the id really is a draft before destroying it.
   *
   * Routes THROUGH `openComposer` rather than setting `composerDraft` itself, so
   * `composerSeed` bumps. Wave 3 made that counter the only thing the composer's
   * re-sync effect treats as a draft switch, and this IS one: without the bump the
   * boxes would keep showing whatever draft was open before while the store held
   * this one.
   */
  editDraft: (seed: Partial<DraftInput> & { draftId: string }) => void;
  closeComposer: () => void;
  /**
   * Delete the server draft behind the open composer, then close it. Returns
   * `false` (and KEEPS the composer open) when the provider refused.
   *
   * The counterpart of `closeComposer`, which is the KEEP half: autosave means a
   * live composer usually has a real draft in Fastmail, and closing without
   * deleting leaves a full, sendable draft in a folder this app never shows.
   */
  discardDraft: () => Promise<boolean>;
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

/**
 * The composer seed for a stored draft — the `MailMessage` → `DraftInput` mapping.
 *
 * Lives beside the store rather than in a component because three surfaces need
 * it (the reading pane's Reply-on-a-draft, the thread list's `r` shortcut, and the
 * outbox's Edit-draft recovery) and the field mapping is the part that must not
 * drift: a wrong name here does not fail loudly, it silently seeds an empty
 * composer.
 *
 * Four mappings are worth reading twice, because `MailMessage` and `DraftInput`
 * are shaped differently on purpose (one is a fetched record, the other is a write
 * payload):
 *
 *  - `draftId` ← `id`. `MailMessage.id` IS the JMAP `Email` id of the draft, and
 *    it is the whole point of this function: passing it makes the next save
 *    supersede this draft instead of minting a second one.
 *  - `htmlBody` ← `htmlBodySanitized`. There is no raw HTML column — the sanitizer
 *    runs at ingest and only its output is stored — so an edited draft re-saves the
 *    sanitized body. That is the right direction for a round trip (it cannot
 *    re-introduce what was stripped), and it is why this is a mapping and not a
 *    copy.
 *  - `inReplyTo` ← `inReplyTo[0]`. The record stores the header as a list (RFC 5322
 *    allows several); the write payload takes one, matching the JMAP
 *    `inReplyTo: [r]` the provider sends.
 *  - `textBody` ← `textBody ?? ""`. `DraftInput.textBody` is a plain `string` and
 *    the provider writes it straight into `bodyValues.t`, so a message with no text
 *    part has to arrive as the empty string.
 */
export function draftSeedFromMessage(
  message: MailMessage,
): Partial<DraftInput> & { draftId: string } {
  return {
    draftId: message.id,
    accountId: message.accountId,
    threadId: message.threadId,
    inReplyTo: message.inReplyTo[0] ?? null,
    references: [...message.references],
    to: [...message.to],
    cc: [...message.cc],
    bcc: [...message.bcc],
    subject: message.subject,
    textBody: message.textBody ?? "",
    htmlBody: message.htmlBodySanitized,
    attachmentBlobIds: message.attachments.map((att) => att.blobId),
  };
}

/**
 * The composer seed for the draft behind an OUTBOX row — the recovery path for a
 * send that failed.
 *
 * An `OutboxEntry` is a queue row, not a message: it carries `subject`,
 * `toSummary`, `identityId` and `draftEmailId` and no body at all. That is enough
 * to recover the message, because the body was never lost — it is sitting in the
 * draft the entry names. `draftEmailId` is the id `save_draft` returned before the
 * send was queued, so `editDraft` re-opens exactly that draft and the user edits
 * and re-sends the real message.
 *
 * `toSummary` is the one lossy field. It is a display string (`MailComposer` builds
 * it by joining the addresses' emails with ", ", or writes the literal "recipients"
 * when there were none), so the split recovers the addresses but not the display
 * names. The "recipients" placeholder is filtered out rather than split: it is not
 * an address, and seeding the To field with it would hand the user an undeliverable
 * recipient on the retry they were just offered.
 */
export function draftSeedFromOutboxEntry(
  entry: OutboxEntry,
): Partial<DraftInput> & { draftId: string } {
  const to = entry.toSummary
    .split(",")
    .map((raw) => raw.trim())
    .filter((raw) => raw.length > 0 && raw !== "recipients")
    .map((email) => ({ name: null, email }));
  return {
    draftId: entry.draftEmailId,
    accountId: entry.accountId,
    identityId: entry.identityId,
    subject: entry.subject,
    to,
  };
}

/**
 * The thread page size. `mailListThreads` defaults to `limit: 50, offset: 0` and
 * no caller used to pass either, so browsing stopped at 50 no matter how large
 * the mailbox. The page size stays at the wire default so a page costs the same
 * as the single fetch it replaced.
 */
const THREAD_PAGE_SIZE = 50;

function fetchThreadPage(
  accountId: string,
  mailboxId: string | null,
  filter: MailSmartFilter,
  offset: number,
): Promise<MailThreadSummary[]> {
  const { smartCategory, linkedOnly } = smartFilterQuery(filter);
  return mailListThreads({
    accountId,
    mailboxId,
    smartCategory,
    linkedOnly,
    limit: THREAD_PAGE_SIZE,
    offset,
  });
}

/**
 * The paging bookkeeping a fetched page implies. A short page is the end of the
 * mailbox — the backend clamps `limit` and returns fewer rows than asked for
 * once it runs out — so `threadsHasMore` gates the "Load more" affordance
 * without a second round trip to ask.
 */
function threadPageState(
  page: MailThreadSummary[],
  offset: number,
): { threadOffset: number; threadsHasMore: boolean } {
  return {
    threadOffset: offset + page.length,
    threadsHasMore: page.length === THREAD_PAGE_SIZE,
  };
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
  threadOffset: number;
  threadsHasMore: boolean;
}> {
  const [identities, mailboxes] = await Promise.all([
    mailListIdentities(accountId),
    mailListMailboxes(accountId),
  ]);
  const activeMailboxId =
    preferredMailboxId && mailboxes.some((mb) => mb.id === preferredMailboxId)
      ? preferredMailboxId
      : defaultMailboxId(mailboxes);
  const threads = await fetchThreadPage(
    accountId,
    activeMailboxId,
    filter,
    0,
  );
  return {
    identities,
    mailboxes,
    activeMailboxId,
    threads,
    ...threadPageState(threads, 0),
  };
}

export const useMail = create<MailState>((set, get) => ({
  accounts: [],
  identities: [],
  activeAccountId: null,
  mailboxes: [],
  activeMailboxId: null,
  smartFilter: "all",
  threads: [],
  threadOffset: 0,
  threadsHasMore: false,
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
  composerSeed: 0,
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
          threadOffset: 0,
          threadsHasMore: false,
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
      const threads = await fetchThreadPage(
        activeAccountId,
        mailboxId,
        smartFilter,
        0,
      );
      if (
        get().activeAccountId !== activeAccountId ||
        get().activeMailboxId !== mailboxId
      ) {
        return;
      }
      set({ threads, ...threadPageState(threads, 0), loading: false });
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
      const threads = await fetchThreadPage(
        activeAccountId,
        activeMailboxId,
        filter,
        0,
      );
      if (get().smartFilter !== filter) return;
      set({ threads, ...threadPageState(threads, 0), loading: false });
    } catch (err) {
      set({ error: describeIpcError(err), loading: false });
    }
  },

  /**
   * Fetch the next 50-thread page and APPEND it to what is already shown.
   *
   * Carries the same staleness guards as the other mid-flight refreshers: a page
   * that comes back after the user moved to another account or mailbox belongs to
   * a view nobody is looking at, and appending it would interleave two mailboxes
   * into one list. A page is only ever appended, never a replacement — the
   * page-0 fetchers own replacing.
   */
  loadMoreThreads: async () => {
    const {
      activeAccountId,
      activeMailboxId,
      smartFilter,
      threadOffset,
      threadsHasMore,
      loading,
    } = get();
    if (!activeAccountId || !threadsHasMore || loading) return;
    set({ loading: true, error: null });
    try {
      const page = await fetchThreadPage(
        activeAccountId,
        activeMailboxId,
        smartFilter,
        threadOffset,
      );
      if (
        get().activeAccountId !== activeAccountId ||
        get().activeMailboxId !== activeMailboxId
      ) {
        return;
      }
      set((state) => ({
        threads: [...state.threads, ...page],
        ...threadPageState(page, threadOffset),
        loading: false,
      }));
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
      const [mailboxes, threads, activeThread] = await Promise.all([
        mailListMailboxes(activeAccountId),
        fetchThreadPage(
          activeAccountId,
          activeMailboxId,
          smartFilter,
          0,
        ),
        activeThreadId
          ? mailGetThread(activeAccountId, activeThreadId)
          : Promise.resolve(null),
      ]);
      // A mutation's refresh is three IPC round trips long, and until now it had
      // NO post-await guard at all — not even the account check applySyncEvent
      // had — so switching accounts (or threads/mailboxes) mid-mutation wrote the
      // OLD account's mailboxes/threads/thread into the view the user had just
      // moved to. Same staleness pattern as selectAccount / selectMailbox /
      // applySyncEvent: re-check all three coordinates before writing.
      if (
        get().activeAccountId !== activeAccountId ||
        get().activeMailboxId !== activeMailboxId ||
        get().activeThreadId !== activeThreadId
      ) {
        return;
      }
      set({
        mailboxes,
        threads,
        ...threadPageState(threads, 0),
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
      // A new composer is a new seed: this is what lets MailComposer re-seed its
      // local fields without keying off composerDraft.draftId (see composerSeed).
      composerSeed: get().composerSeed + 1,
    });
  },

  closeComposer: () => set({ composerDraft: null, draftAgentNotice: false }),

  // A one-line delegation, deliberately. Every field rule — the identity default,
  // the `draftAgentNotice: false`, and above all the `composerSeed` bump that makes
  // this read to the composer as a new draft instead of an edit of the open one — is
  // `openComposer`'s, and duplicating the `set` here would put a second copy of that
  // contract in the file to drift.
  editDraft: (seed) => {
    get().openComposer(seed);
  },

  // Discard = delete. `closeComposer` above is the KEEP half, and the X button in
  // the composer uses it; conflating the two is the bug this method exists to fix.
  //
  // Returns `false` rather than throwing, matching the `saveDraft`/`queueSend`
  // dialect in this file (catch, `set({ error })`, return the negative). The
  // difference is what a swallowed failure costs: on a refused delete the draft is
  // STILL in Fastmail, so the composer is deliberately left open — closing it here
  // would tell the user the message is gone while a full, sendable draft survives
  // in a folder they cannot reach from this app.
  discardDraft: async () => {
    const draft = get().composerDraft;
    if (!draft) return true;
    const draftId = draft.draftId;
    if (!draftId) {
      // Never autosaved, so there is nothing on the server to destroy.
      set({ composerDraft: null, draftAgentNotice: false });
      return true;
    }
    try {
      await mailDeleteDraft(draft.accountId, draftId);
      set({ composerDraft: null, draftAgentNotice: false });
      return true;
    } catch (err) {
      set({ error: describeIpcError(err) });
      return false;
    }
  },

  saveDraft: async (draft) => {
    set({ error: null });
    try {
      const saved = await mailSaveDraft(draft);
      set((state) => ({
        // Persist the FULL draft argument, not just the minted ids. Writing only
        // { draftId, threadId } left the store copy holding the pre-edit
        // to/subject/textBody from openComposer, so anything that re-seeded from
        // it (the composer's re-sync effect) replaced what the user had typed
        // with the values from before they typed. The store copy is now never
        // staler than what was just sent, which makes that re-sync a no-op.
        composerDraft: state.composerDraft
          ? { ...draft, draftId: saved.draftEmailId, threadId: saved.threadId }
          : null,
      }));
      return saved;
    } catch (err) {
      set({ error: describeIpcError(err) });
      return null;
    }
  },

  queueSend: async ({ keepComposerOpen = false, ...params }) => {
    // The row's own account wins when it names one (see `QueueSendParams.accountId`);
    // the composer/active account is the fallback the composer's own Send path uses,
    // unchanged. Spread order matters: `accountId` is applied AFTER `params` so a
    // caller that passed the key as `undefined` cannot overwrite the resolved value.
    // `keepComposerOpen` is destructured off above so it never reaches the wire.
    const accountId =
      params.accountId ||
      get().composerDraft?.accountId ||
      get().activeAccountId;
    if (!accountId) return null;
    set({ error: null });
    try {
      const entry = await mailQueueSend({ ...params, accountId });
      set((state) => ({
        outbox: upsertById(state.outbox, entry),
        ...(keepComposerOpen
          ? {}
          : { composerDraft: null, draftAgentNotice: false }),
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
            threadOffset: 0,
            threadsHasMore: false,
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
      const [mailboxes, threads, activeThread] = await Promise.all([
        mailListMailboxes(activeAccountId),
        fetchThreadPage(activeAccountId, activeMailboxId, smartFilter, 0),
        activeThreadId
          ? mailGetThread(activeAccountId, activeThreadId)
          : Promise.resolve(null),
      ]);
      // A background sync refreshes the view the user may have left while these
      // three calls were in flight. Re-checking only the account (as this did)
      // meant a sync that started while thread A was open wrote A's detail back
      // over selectThread("B"): the reading pane showed A while the list
      // highlighted B, and Archive/Star/Reply then acted on A's messageIds.
      // Account, mailbox AND thread must all still match before writing.
      if (
        get().activeAccountId !== activeAccountId ||
        get().activeMailboxId !== activeMailboxId ||
        get().activeThreadId !== activeThreadId
      ) {
        return;
      }
      set({
        mailboxes,
        threads,
        ...threadPageState(threads, 0),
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
                threadOffset: 0,
                threadsHasMore: false,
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
      // A draft the agent prepared IS a different draft, so it must re-seed the
      // composer's local fields — the counterpart of openComposer's bump.
      composerSeed: get().composerSeed + 1,
    });
  },
}));
