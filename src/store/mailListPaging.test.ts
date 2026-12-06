/**
 * THE THREAD LIST'S PAGING INVARIANT — a page may only append to the list it was
 * fetched FOR, and a refresh may only REPLACE the range the user has loaded.
 *
 * TWO BUGS, ONE SUBJECT (PR #245 wave 9, threads `PRRT_kwDOUl7Qls6_WX7P` and
 * `PRRT_kwDOUl7Qls6_WX7V`). Both come from the same thing: `threads` is now a list
 * the user grew past page 0, and every one of the store's list writers still
 * reasons about it as though it were a single page.
 *
 *  1. `loadMoreThreads` captured `smartFilter` for its fetch but its post-await
 *     guard checked only `activeAccountId` and `activeMailboxId`. Start Load-more
 *     under "All", switch the filter to "People", let People's page 0 land first:
 *     the "All" page then APPENDED its rows onto the People list. Worse, it wrote
 *     back the offset it had CAPTURED, so People's offset 50 became 100 and pages
 *     50-99 were unreachable for the rest of the session. `loading` does not prevent
 *     this — `loadMoreThreads` passed its entry check before the switch. And a
 *     background refresh can reset the list under an older page with all three
 *     coordinates still matching, which no coordinate check can catch.
 *  2. `applySyncEvent` and `mutateSelected` fetched page 0 and installed it as the
 *     whole list, so every sync — and every star, seen-flag and archive — threw away
 *     the extra pages the user loaded, and could make the conversation they have open
 *     vanish from the list while it stays open in the reading pane.
 *
 * The invariant these tests hold, in one sentence: a page carries the identity of the
 * list request it belongs to (account, mailbox, filter, AND the version of the list it
 * was issued against), and a refresh re-fetches the loaded range rather than page 0.
 * Wave 8b established this shape for the composer (`composerTokenOf` /
 * `composerIsCurrent`); this is the same rule for the thread LIST, in the same dialect.
 *
 * WHY A SEPARATE FILE. `store/mail.test.ts` sits under the 1,000-line test gate
 * (ADR 0112) with 37 code lines of headroom left, and list paging is its own subject —
 * the same reason `mailDraftRepair.test.ts`, `mailComposerIdentity.test.ts` and
 * `lib/mailPaging.ts` were split out.
 *
 * Every case INTERLEAVES for real: the awaited page is deferred, the view moves
 * underneath it, the page is then resolved, and the assertion is about the list it
 * tried to write. A guard test that never holds a request open proves nothing.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  MailAccount,
  MailIdentity,
  MailThreadSummary,
  Mailbox,
} from "@/lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual =
    await vi.importActual<typeof import("@/lib/tauri")>("@/lib/tauri");
  return {
    ...actual,
    mailListAccounts: vi.fn(),
    mailListIdentities: vi.fn(),
    mailGetSettings: vi.fn(),
    mailListOutbox: vi.fn(),
    mailListMailboxes: vi.fn(),
    mailListThreads: vi.fn(),
    mailGetThread: vi.fn(),
    mailMutateMessages: vi.fn(),
  };
});

import {
  mailListAccounts,
  mailListIdentities,
  mailListMailboxes,
  mailListThreads,
  mailMutateMessages,
} from "@/lib/tauri";
import { resetStores } from "../test/resetStores";
import { useMail } from "./mail";
import {
  listIsCurrent,
  listTokenOf,
  loadedRangeLimit,
  type ListTokenSource,
} from "@/lib/mailPaging";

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

function makeThread(id: string, subject: string): MailThreadSummary {
  return {
    id,
    accountId: "acc_1",
    subject,
    snippet: `${subject} snippet`,
    participants: [{ name: "Carol", email: "carol@example.com" }],
    lastReceivedAt: 1_700_000_000_000,
    messageCount: 1,
    unreadCount: 0,
    isFlagged: false,
    hasAttachments: false,
    smartCategory: "people",
    mailboxIds: ["mb_inbox"],
    spaceLinks: [],
  };
}

/** A page of `count` threads, ids prefixed so a list can be read by provenance. */
function makePage(
  prefix: string,
  count: number,
  startAt = 0,
): MailThreadSummary[] {
  return Array.from({ length: count }, (_, i) =>
    makeThread(`${prefix}_${startAt + i}`, `Thread ${startAt + i}`),
  );
}

const idsOf = (list: MailThreadSummary[]) => list.map((t) => t.id);

/**
 * A thread-list provider that answers with a FULL page of whatever `limit` it was
 * asked for, under a `prefix` — except for a REFRESH, which is the only caller that
 * asks for more than one page, and which can be told to come back with fewer rows
 * than it asked for so a test can load 100 threads and then have the mailbox shrink
 * under it.
 */
function listProvider(prefix: string, refreshRows = Number.POSITIVE_INFINITY) {
  return (params: { limit?: number; offset?: number }) => {
    const limit = params.limit ?? 50;
    const offset = params.offset ?? 0;
    const rows = limit > 50 ? Math.min(refreshRows, limit) : limit;
    return Promise.resolve(
      makePage(offset === 0 ? prefix : "more", rows, offset),
    );
  };
}

/**
 * A promise whose resolution the test controls, so the mid-flight window is real
 * rather than an `await` that happened to lose a race. The mutable-handle shape
 * (and not `let resolve: … | null`) is what `store/mail.test.ts` documents: an
 * assignment inside the executor contributes nothing to control-flow narrowing, so
 * `tsc` reports the call site as "not callable".
 */
function deferred<T>() {
  const handle = { resolve: (_value: T): void => {} };
  const promise = new Promise<T>((resolve) => {
    handle.resolve = resolve;
  });
  return { promise, handle };
}

async function loadInitialLoaded() {
  await useMail.getState().loadInitial();
  expect(useMail.getState().activeAccountId).toBe("acc_1");
}

describe("thread list request identity (PR #245 wave 9)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();

    vi.mocked(mailListAccounts).mockResolvedValue([ACCOUNT_1]);
    vi.mocked(mailListMailboxes).mockResolvedValue([ARCHIVE, INBOX]);
    vi.mocked(mailListIdentities).mockResolvedValue([IDENTITY_1]);
    vi.mocked(mailListThreads).mockImplementation(listProvider("all"));
    vi.mocked(mailMutateMessages).mockResolvedValue(undefined);
  });

  it("loadMoreThreads discards a page whose smart filter changed mid-flight", async () => {
    await loadInitialLoaded();
    expect(useMail.getState().threadsHasMore).toBe(true);

    // The reviewer's reproduction: Load-more under "All" is still in flight when
    // the user switches to "People", and People's page 0 comes back FIRST.
    const allPage = deferred<MailThreadSummary[]>();
    vi.mocked(mailListThreads).mockImplementation((params) =>
      (params.offset ?? 0) > 0
        ? allPage.promise
        : Promise.resolve(makePage("people", 50)),
    );

    const inFlight = useMail.getState().loadMoreThreads();
    await useMail.getState().setSmartFilter("people");
    expect(idsOf(useMail.getState().threads)).toEqual(
      idsOf(makePage("people", 50)),
    );

    allPage.handle.resolve(makePage("all", 50, 50));
    await inFlight;

    const state = useMail.getState();
    // The "All" rows never touch the People list.
    expect(state.threads).toHaveLength(50);
    expect(idsOf(state.threads)).toEqual(idsOf(makePage("people", 50)));
  });

  it("a page that outlives a filter switch cannot overwrite the new list's offset", async () => {
    // The damaging half of the same bug. The stale page wrote back the offset it
    // CAPTURED (100), so the People list — whose offset was 50 — resumed from 100
    // and pages 50-99 were skipped for the rest of the session.
    await loadInitialLoaded();
    await useMail.getState().loadMoreThreads();
    expect(useMail.getState().threadOffset).toBe(100);

    const allPage = deferred<MailThreadSummary[]>();
    vi.mocked(mailListThreads).mockImplementation((params) =>
      (params.offset ?? 0) > 0
        ? allPage.promise
        : Promise.resolve(makePage("people", 50)),
    );

    const inFlight = useMail.getState().loadMoreThreads();
    await useMail.getState().setSmartFilter("people");
    allPage.handle.resolve(makePage("all", 50, 100));
    await inFlight;

    expect(useMail.getState().threadOffset).toBe(50);

    // And the next Load-more asks for the page that FOLLOWS the People list, not
    // for the page the discarded "All" request had asked for.
    vi.mocked(mailListThreads).mockClear();
    await useMail.getState().loadMoreThreads();
    expect(mailListThreads).toHaveBeenLastCalledWith(
      expect.objectContaining({ offset: 50 }),
    );
  });

  it("a background refresh that replaces the list retires an older in-flight page", async () => {
    // Account, mailbox AND filter all still match here, so no coordinate check can
    // catch this one: the only thing that can is a version counter bumped by every
    // fetch that REPLACES the list.
    await loadInitialLoaded();

    const pendingPage = deferred<MailThreadSummary[]>();
    vi.mocked(mailListThreads).mockImplementation((params) =>
      (params.offset ?? 0) > 0
        ? pendingPage.promise
        : Promise.resolve(makePage("synced", 50)),
    );
    const mailboxesPending = deferred<Mailbox[]>();
    vi.mocked(mailListMailboxes).mockImplementation(() => mailboxesPending.promise);

    const inFlightPage = useMail.getState().loadMoreThreads();
    const inFlightSync = useMail.getState().applySyncEvent({
      accountId: "acc_1",
      syncedAt: 1_700_000_010_000,
    });
    mailboxesPending.handle.resolve([ARCHIVE, INBOX]);
    await inFlightSync;
    expect(idsOf(useMail.getState().threads)).toEqual(
      idsOf(makePage("synced", 50)),
    );

    pendingPage.handle.resolve(makePage("stale", 50, 50));
    await inFlightPage;

    const state = useMail.getState();
    expect(state.threads).toHaveLength(50);
    expect(idsOf(state.threads)).toEqual(idsOf(makePage("synced", 50)));
    expect(state.threadOffset).toBe(50);
  });
});

describe("the list predicate itself (PR #245 wave 9)", () => {
  // The store cases above cannot isolate the FILTER coordinate on their own, because
  // `setSmartFilter` also bumps `listVersion` — so the version alone catches that
  // reordering today. The filter is pinned here anyway, deliberately: the version is
  // only as good as every list-replacing fetcher remembering to raise it, and a
  // predicate that also carries the filter stays correct when someone adds the next
  // page-0 fetcher and forgets. That is the reviewer's "check the filter AND a list
  // request version", and a coordinate nobody tests is a coordinate someone deletes.
  const BASE: ListTokenSource = {
    activeAccountId: "acc_1",
    activeMailboxId: "mb_inbox",
    smartFilter: "all",
    listVersion: 3,
    threadOffset: 50,
  };

  it("every coordinate the token carries is checked", () => {
    const token = listTokenOf(BASE);
    expect(listIsCurrent(token, BASE)).toBe(true);
    expect(listIsCurrent(token, { ...BASE, smartFilter: "people" })).toBe(false);
    expect(listIsCurrent(token, { ...BASE, listVersion: 4 })).toBe(false);
    expect(listIsCurrent(token, { ...BASE, activeMailboxId: "mb_archive" })).toBe(
      false,
    );
    expect(listIsCurrent(token, { ...BASE, activeAccountId: null })).toBe(false);
  });

  it("a refresh asks for at least a full page, and for everything loaded above that", () => {
    // `threadsHasMore` is a page-fullness comparison, so a 1-row list must not
    // refresh with `limit: 1`; and a 250-row loaded range must refresh all 250.
    expect(loadedRangeLimit(0)).toBe(50);
    expect(loadedRangeLimit(1)).toBe(50);
    expect(loadedRangeLimit(50)).toBe(50);
    expect(loadedRangeLimit(150)).toBe(150);
  });
});

describe("refresh keeps the loaded range (PR #245 wave 9)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();

    vi.mocked(mailListAccounts).mockResolvedValue([ACCOUNT_1]);
    vi.mocked(mailListMailboxes).mockResolvedValue([ARCHIVE, INBOX]);
    vi.mocked(mailListIdentities).mockResolvedValue([IDENTITY_1]);
    vi.mocked(mailMutateMessages).mockResolvedValue(undefined);
  });

  /** Load two pages (100 threads) against a provider that answers by `limit`. */
  async function loadTwoPages(refreshedPrefix: string, cap = Infinity) {
    vi.mocked(mailListThreads).mockImplementation(listProvider(refreshedPrefix, cap));
    await useMail.getState().loadInitial();
    await useMail.getState().loadMoreThreads();
    expect(useMail.getState().threads).toHaveLength(100);
    expect(useMail.getState().threadOffset).toBe(100);
  }

  it("applySyncEvent re-fetches the loaded range instead of page 0", async () => {
    await loadTwoPages("synced");
    vi.mocked(mailListThreads).mockClear();

    await useMail.getState().applySyncEvent({
      accountId: "acc_1",
      syncedAt: 1_700_000_010_000,
    });

    // ONE request, for the whole loaded range — not a page-0 fetch that then
    // replaces 100 rows with 50.
    expect(mailListThreads).toHaveBeenCalledTimes(1);
    expect(mailListThreads).toHaveBeenCalledWith(
      expect.objectContaining({ offset: 0, limit: 100 }),
    );
    expect(idsOf(useMail.getState().threads)).toEqual(
      idsOf(makePage("synced", 100)),
    );
    expect(useMail.getState().threadOffset).toBe(100);
    expect(useMail.getState().threadsHasMore).toBe(true);
  });

  it("mutateSelected keeps the pages the user loaded when it stars a thread", async () => {
    await loadTwoPages("starred");
    vi.mocked(mailListThreads).mockClear();

    await useMail.getState().mutateSelected(["m1"], {
      kind: "setFlagged",
      flagged: true,
    });

    expect(mailListThreads).toHaveBeenCalledTimes(1);
    expect(mailListThreads).toHaveBeenCalledWith(
      expect.objectContaining({ offset: 0, limit: 100 }),
    );
    expect(useMail.getState().threads).toHaveLength(100);
    expect(idsOf(useMail.getState().threads)).toEqual(
      idsOf(makePage("starred", 100)),
    );
    expect(useMail.getState().threadOffset).toBe(100);
  });

  it("a refresh that comes back short reports the smaller list honestly", async () => {
    // A mailbox that shrank (archive, trash, a filter that stopped matching) must
    // not leave the store claiming 100 loaded threads it no longer holds.
    await loadTwoPages("shrunk", 60);

    await useMail.getState().applySyncEvent({
      accountId: "acc_1",
      syncedAt: 1_700_000_010_000,
    });

    const state = useMail.getState();
    expect(state.threads).toHaveLength(60);
    expect(state.threadOffset).toBe(60);
    expect(state.threadsHasMore).toBe(false);
  });

  it("a refresh of a single short page still asks for a full page", async () => {
    // `threadsHasMore` is derived from a page being FULL, so a refresh must not
    // narrow the request to the one row the list holds: limit 1 would answer
    // "1 of 1 loaded" and leave Load-more off for a mailbox that has more.
    vi.mocked(mailListThreads).mockResolvedValue([makeThread("t_0", "Only thread")]);
    await loadInitialLoaded();
    expect(useMail.getState().threadOffset).toBe(1);
    vi.mocked(mailListThreads).mockClear();

    await useMail.getState().applySyncEvent({
      accountId: "acc_1",
      syncedAt: 1_700_000_010_000,
    });

    expect(mailListThreads).toHaveBeenCalledWith(
      expect.objectContaining({ offset: 0, limit: 50 }),
    );
    expect(useMail.getState().threadsHasMore).toBe(false);
  });

  it("a refresh that retires an in-flight page releases the loading flag", async () => {
    // `loading` gates the Load-more button AND `loadMoreThreads`'s own entry check,
    // so a page dropped by a bump that left the flag set would hide Load-more and
    // block every later load FOR THE REST OF THE SESSION — and no view switch would
    // ever clear it, because a background sync is not a view switch. The refresh
    // therefore takes the flag over at the bump.
    vi.mocked(mailListThreads).mockImplementation(listProvider("all"));
    await loadInitialLoaded();

    const pendingPage = deferred<MailThreadSummary[]>();
    vi.mocked(mailListThreads).mockImplementation((params) =>
      (params.offset ?? 0) > 0
        ? pendingPage.promise
        : Promise.resolve(makePage("synced", 50)),
    );

    const inFlightPage = useMail.getState().loadMoreThreads();
    expect(useMail.getState().loading).toBe(true);

    await useMail.getState().applySyncEvent({
      accountId: "acc_1",
      syncedAt: 1_700_000_010_000,
    });
    pendingPage.handle.resolve(makePage("stale", 50, 50));
    await inFlightPage;

    expect(useMail.getState().loading).toBe(false);
    // And Load-more works again rather than asking for nothing.
    vi.mocked(mailListThreads).mockClear();
    await useMail.getState().loadMoreThreads();
    expect(mailListThreads).toHaveBeenCalledTimes(1);
  });
});
