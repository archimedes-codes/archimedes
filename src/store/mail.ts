import { create } from "zustand";
import { describeIpcError } from "@/lib/ipcError";
import {
  mailCancelSend,
  mailConnectApiToken,
  mailConnectFastmailOauth,
  mailDisconnectAccount,
  mailGetDraft,
  mailGetSettings,
  mailGetThread,
  mailListAccounts,
  mailListMailboxes,
  mailListOutbox,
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
  type MailMutation,
  type MailOutboxUpdatedPayload,
  type MailSettings,
  type MailSyncUpdatedPayload,
  type MailThreadDetail,
  type MailThreadSummary,
  type Mailbox,
  type OutboxEntry,
  type SavedDraft,
} from "@/lib/tauri";
import {
  draftSeedFromMessage,
  draftSeedFromOutboxEntry,
  draftFromDraftReadyEvent,
} from "@/lib/mailDraftSeeds";
import {
  composerIsCurrent,
  composerTokenOf,
  setIfComposerUnchanged,
} from "./mailComposerIdentity";
import {
  fetchAccountView,
  fetchThreadPage,
  threadPageState,
  type MailSmartFilter,
} from "@/lib/mailPaging";

// The two draft-seed mappers live in `lib/mailDraftSeeds` and the paging helpers
// in `lib/mailPaging`; both are re-exported here so `store/mail`'s public surface
// is unchanged — the reading pane, the thread list, the outbox toast and the
// store's own tests keep importing these names from this module.
export { draftSeedFromMessage, draftSeedFromOutboxEntry };

// The paging subject's filter type is defined in `lib/mailPaging` (the layer that
// consumes it) and re-exported here so `store/mail`'s public surface is unchanged:
// `MailSidebar` still imports `type MailSmartFilter` from this module.
export type { MailSmartFilter };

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
   *
   * IT IS ALSO THE COMPOSER IDENTITY, and since wave 8b that is its primary job.
   * Every store action with a composer write after an `await` captures it first
   * and drops the write if it moved — see `mailComposerIdentity`, which owns the
   * rule, and `saveDraft` / `discardDraft` / `editDraft` / `queueSend`, which are
   * the four sites. The token is `{ seed, open }` and not the draft itself, for
   * the reason stated there: a draft's own `draftId` changes during its lifetime,
   * so a token that embedded it would misjudge an overlapping autosave.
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
  editDraft: (
    seed: Partial<DraftInput> & { draftId: string },
  ) => Promise<void>;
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

function upsertById<T extends { id: string }>(list: T[], item: T): T[] {
  const idx = list.findIndex((existing) => existing.id === item.id);
  if (idx === -1) return [...list, item];
  const next = list.slice();
  next[idx] = item;
  return next;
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

  // Opens a draft that already exists on the server — and loads it IN FULL first.
  //
  // THE BUG THIS CLOSES (round 2, highest damage). The outbox's "Edit draft" handed
  // this an `OutboxEntry`-derived seed, and that row is a queue record with no body:
  // the composer opened EMPTY, one keystroke autosaved the empty body against the real
  // `draftId`, and the supersede path destroyed the draft it replaced. The user's
  // message was destroyed on the recovery path offered after a failed send.
  //
  // So nothing is installed until the complete draft is in hand, and a draft that
  // cannot be read is NOT opened — an empty composer holding a real `draftId` is the
  // destructive state, so closing is the safe one. Field rules (identity default,
  // `draftAgentNotice`, the `composerSeed` bump) stay `openComposer`'s; this only
  // resolves what to hand it.
  editDraft: async (seed) => {
    const accountId = seed.accountId ?? get().activeAccountId ?? "";
    // The composer identity this read is for, taken before the await below.
    const token = composerTokenOf(get());
    // Can the CALLER vouch for the body? The reading pane seeds from a full
    // `MailMessage` out of the local cache, so it can; the outbox seeds from an
    // `OutboxEntry`, which has no body field at all, so it cannot.
    const seedIsComplete = seed.textBody !== undefined;
    let resolved: Partial<DraftInput>;
    try {
      const loaded = await mailGetDraft(accountId, seed.draftId);
      if (!loaded || loaded.draftId !== seed.draftId) {
        // A response that is not THIS draft is treated as a failure, not merged:
        // opening the wrong draft under the id of the one being repaired means the
        // first save overwrites a different message.
        throw new Error(
          `the draft \`${seed.draftId}\` could not be read back intact`,
        );
      }
      resolved = loaded;
    } catch (err) {
      if (!seedIsComplete) {
        // THE DESTRUCTIVE STATE IS AN EMPTY COMPOSER HOLDING A REAL `draftId`: the
        // first autosave writes an empty body and the supersede destroys the real
        // message. A draft that cannot be read and cannot be vouched for locally is
        // therefore NOT opened — surfaced instead.
        set({ error: describeIpcError(err) });
        return;
      }
      // The reading pane's local copy is complete, so it still opens (an offline
      // browse of a cached draft must keep working) with the failure surfaced. This
      // cannot reproduce the bug: the destructive sequence needs a working provider
      // for the autosave to land, and with one the read above would have succeeded.
      set({ error: describeIpcError(err) });
      resolved = seed;
    }
    // The outbox row's identity is the better answer when the stored draft names
    // only a From address — losing it would resend from the default address.
    // `undefined` is preserved rather than collapsed to `null` on purpose:
    // `openComposer` only applies the default identity when the key is absent, and
    // writing `null` here would pin a repaired draft to no identity at all.
    const identityId = seed.identityId ?? resolved.identityId;
    // FIX 3 (thread `PRRT_kwDOUl7Qls6_dpZY`) — a regression this file's own
    // read-back fix introduced in `52fb5b73`. Loading the draft before installing
    // it is correct (an empty composer holding a real `draftId` destroys the
    // message on the first autosave), but the install was unguarded, so
    // "Edit draft" on A → Compose → type B ended with A's server copy replacing
    // what the user had just typed. `mailGetDraft` is a provider round trip, so the
    // window is ordinary network latency.
    //
    // This site does not use `setIfComposerUnchanged` because its post-await step is
    // not a `set` — it routes through `openComposer`, which owns the identity
    // defaults, `draftAgentNotice` and the `composerSeed` bump. The token is read
    // from the same helper, which is the point: one rule, two shapes of use.
    if (!composerIsCurrent(token, get())) return;
    get().openComposer(
      identityId === undefined
        ? { ...resolved }
        : { ...resolved, identityId },
    );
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
    // FIX 2 (thread `PRRT_kwDOUl7Qls6_W9pm`). Captured BEFORE the await, and the
    // window here is the widest of the four: `mailDeleteDraft` is three JMAP round
    // trips (fetch the draft, verify it is one, destroy it). The clear below used to
    // be unconditional, so a Discard that finished after the user opened draft B
    // closed B and destroyed its unsaved text — the composer had just been told,
    // correctly, that a message was deleted, and it took an unrelated one with it.
    //
    // The DELETE is not guarded and cannot be: `draftId`/`accountId` were read from
    // the composer this action started for, so the right message is destroyed
    // whatever the user has opened since. Only the close is conditional, and the
    // return value stays `true` — A really is gone. Callers get the truth about the
    // draft they asked about, not about whichever one is on screen now.
    const token = composerTokenOf(get());
    try {
      await mailDeleteDraft(draft.accountId, draftId);
      setIfComposerUnchanged(set, get, token, {
        composerDraft: null,
        draftAgentNotice: false,
      });
      return true;
    } catch (err) {
      set({ error: describeIpcError(err) });
      return false;
    }
  },

  saveDraft: async (draft) => {
    // THE COMPOSER IDENTITY GUARD. `draft` is a payload captured at call time, so
    // everything written below belongs to the composer that was open THEN.
    set({ error: null });
    const token = composerTokenOf(get());
    try {
      const saved = await mailSaveDraft(draft);
      if (saved.cleanupWarning) {
        // A PARTIAL success: this draft exists and is adoptable (the store takes the
        // new id below), but the superseded one may still be in Drafts as a sendable
        // duplicate. Reported, never silently dropped.
        set({ error: saved.cleanupWarning });
      }
      // FIX 1 (thread `PRRT_kwDOUl7Qls6_WX7L`). The guard used to be
      // `state.composerDraft ? … : null` — truthiness, which says "a composer is
      // open", not "the composer this save is FOR is still open". A save of draft A
      // that resolved after the user opened draft B therefore wrote A's ENTIRE
      // captured payload onto B — `to`, `subject`, `textBody` and, worst of all,
      // `accountId` — together with the `draftEmailId` A's save had just minted.
      // `MailComposer.handleSend` spreads `useMail.getState().composerDraft` and
      // queues `saved.draftEmailId`, so the app sends the message that was NOT on
      // screen. That is the most damaging consequence in this set of findings: a
      // silent wrong-message send, not a cosmetic glitch.
      //
      // The write is dropped rather than merged. There is nothing to merge toward:
      // the store now holds a draft whose every field came from somewhere else, and
      // `saved` describes a different message. `saved` itself is still returned,
      // because the save DID happen and the caller has to know its id.
      setIfComposerUnchanged(set, get, token, {
        composerDraft: {
          // Persist the FULL draft argument, not just the minted ids. Writing only
          // { draftId, threadId } left the store copy holding the pre-edit
          // to/subject/textBody from openComposer, so anything that re-seeded from
          // it (the composer's re-sync effect) replaced what the user had typed
          // with the values from before they typed. The store copy is now never
          // staler than what was just sent, which makes that re-sync a no-op.
          ...draft,
          draftId: saved.draftEmailId,
          threadId: saved.threadId,
        },
      });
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
    // The fourth composer write under this invariant, found by applying the rule
    // uniformly rather than waiting for a fifth report. `keepComposerOpen` already
    // exists because the outbox's Retry must not close an unrelated composer, but
    // the composer's OWN Send closes it unconditionally — and it closed whatever
    // composer was open when `mailQueueSend` RESUMED, not the one whose Send this
    // is. The composer's Send is also the one path where a second composer can
    // appear mid-flight: `applyDraftReadyEvent` arrives on an IPC event.
    const token = composerTokenOf(get());
    try {
      const entry = await mailQueueSend({ ...params, accountId });
      // The ROW lands unconditionally — the send is queued and the outbox must show
      // it — and only the composer close is guarded, so this site spells the rule
      // out with `composerIsCurrent` rather than wrapping the whole patch in
      // `setIfComposerUnchanged`. A caller that dropped the row would hide a queued
      // send the user can no longer cancel.
      set((state) => ({ outbox: upsertById(state.outbox, entry) }));
      if (keepComposerOpen || !composerIsCurrent(token, get())) return entry;
      set({ composerDraft: null, draftAgentNotice: false });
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
      composerDraft: draftFromDraftReadyEvent(payload),
      draftAgentNotice: true,
      // A draft the agent prepared IS a different draft, so it must re-seed the
      // composer's local fields — the counterpart of openComposer's bump.
      composerSeed: get().composerSeed + 1,
    });
  },
}));
