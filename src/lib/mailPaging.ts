import {
  mailListIdentities,
  mailListMailboxes,
  mailListThreads,
  type Mailbox,
  type MailIdentity,
  type MailThreadSummary,
  type SmartCategory,
} from "./tauri";

/**
 * The thread-list paging subject: what a page costs, how one is fetched, and
 * what a fetched page implies about whether another exists.
 *
 * Extracted from `store/mail.ts` so the store holds state and transitions and
 * this holds the wire-shaped paging arithmetic. `MailSmartFilter` and
 * `smartFilterQuery` came with it deliberately: `fetchThreadPage` is the only
 * reader of the filter → query mapping, and a `src/lib` module may not reach up
 * into `src/store` (pinned by `lib/layerBoundary.test.ts`), so the filter type
 * lives at the layer that consumes it and `store/mail.ts` re-exports the name to
 * keep its public surface unchanged.
 */
export type MailSmartFilter = SmartCategory | "all" | "linked";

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

/**
 * The thread page size. `mailListThreads` defaults to `limit: 50, offset: 0` and
 * no caller used to pass either, so browsing stopped at 50 no matter how large
 * the mailbox. The page size stays at the wire default so a page costs the same
 * as the single fetch it replaced.
 */
const THREAD_PAGE_SIZE = 50;

export function fetchThreadPage(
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
export function threadPageState(
  page: MailThreadSummary[],
  offset: number,
): { threadOffset: number; threadsHasMore: boolean } {
  return {
    threadOffset: offset + page.length,
    threadsHasMore: page.length === THREAD_PAGE_SIZE,
  };
}

/**
 * The mailbox the thread list shows when the caller has no preference: the
 * `inbox`-role mailbox, else whatever the account happens to have first.
 */
function defaultMailboxId(mailboxes: Mailbox[]): string | null {
  const inbox = mailboxes.find(
    (mb) => mb.role?.toLowerCase() === "inbox",
  );
  return inbox?.id ?? mailboxes[0]?.id ?? null;
}

/**
 * Load one account's opening view: identities, mailboxes, the resolved active
 * mailbox, and page 0 of its threads with the paging bookkeeping that implies.
 *
 * Lives with the paging helpers because it is their only page-0 caller — it
 * composes `fetchThreadPage` and `threadPageState` rather than duplicating them.
 */
export async function fetchAccountView(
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
