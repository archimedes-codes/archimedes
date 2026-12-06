/**
 * ACCOUNT SWITCHING — ONE path owns "the account is gone, so load the one left".
 *
 * THE BUG (PR #245 wave 9, thread `PRRT_kwDOUl7Qls6_YlC9`, filed against
 * `MailEventBridge.tsx` where the permanent listener now lives).
 *
 * `disconnectAccount` computed `wasActive` AFTER `await mailDisconnectAccount(...)`,
 * and the account-status listener became permanent in wave 5 (it moved to
 * `MailEventBridge.tsx`, mounted for the app's lifetime, so it is live while Settings
 * is on screen). `disconnect_account` in `mail/service.rs` emits
 * `mail:account-status {disconnected: true}` as its LAST step and then resolves the
 * command — so the event is delivered into a handler that can run before the command's
 * promise settles, on an emit path that revokes tokens, deletes rows and removes blob
 * directories. When that happens `applyAccountStatusEvent` has ALREADY moved
 * `activeAccountId` to the remaining account and cleared `identities: []`;
 * `disconnectAccount` then reads its own post-await state, sees `wasActive === false`,
 * skips `selectAccount`, and nothing ever loads the new account's identities.
 *
 * THE CONSEQUENCE IS NOT COSMETIC: `openComposer` defaults `identityId` to
 * `identities[0]?.id`, so with `identities` empty the From list is empty and
 * `queueSend` — which needs an identity — silently does nothing. The user cannot send
 * mail, with no error shown, on the account they did NOT disconnect.
 *
 * THE FIX THESE TESTS HOLD is the reviewer's second option, the stronger one: not
 * "capture `wasActive` earlier" (which still leaves two owners of the same decision,
 * correct only while one of them wins) but ONE path that owns switching to and loading
 * the remaining account, so there is no ordering to win. Both entry points — the
 * command returning, and the event arriving — route through it, and either one alone
 * leaves the store with a loaded, sendable account. Hence the second case here, which
 * fires ONLY the event: a fix that merely hoists `wasActive` above the await passes the
 * first case and still fails that one.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MailAccount, MailIdentity, Mailbox } from "@/lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual =
    await vi.importActual<typeof import("@/lib/tauri")>("@/lib/tauri");
  return {
    ...actual,
    mailListAccounts: vi.fn(),
    mailListIdentities: vi.fn(),
    mailDisconnectAccount: vi.fn(),
    mailGetSettings: vi.fn(),
    mailListOutbox: vi.fn(),
    mailListMailboxes: vi.fn(),
    mailListThreads: vi.fn(),
  };
});

import {
  mailDisconnectAccount,
  mailListIdentities,
  mailListMailboxes,
  mailListOutbox,
  mailListThreads,
} from "@/lib/tauri";
import { resetStores } from "../test/resetStores";
import { useMail } from "./mail";

function makeAccount(id: string, email: string): MailAccount {
  return {
    id,
    provider: "fastmailJmap",
    authKind: "oauth",
    email,
    displayName: id,
    jmapAccountId: `u_${id}`,
    status: "idle",
    lastError: null,
    lastSyncedAt: 1_700_000_000_000,
    credentialBackend: "keyring",
  };
}

const ACCOUNT_1 = makeAccount("acc_1", "alice@fastmail.com");
const ACCOUNT_2 = makeAccount("acc_2", "bob@fastmail.com");

function makeIdentity(accountId: string): MailIdentity {
  return {
    id: `id_${accountId}`,
    accountId,
    name: accountId,
    email: `${accountId}@fastmail.com`,
    replyTo: [],
    textSignature: "",
    htmlSignature: "",
    mayDelete: false,
  };
}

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

/**
 * A promise whose resolution the test controls — here so the DISCONNECT COMMAND can be
 * held open while the `disconnected` EVENT is delivered, which is the ordering the bug
 * needs. The mutable-handle shape (and not `let resolve: … | null`) is what
 * `store/mail.test.ts` documents: an assignment inside the executor contributes nothing
 * to control-flow narrowing, so `tsc` reports the call site as "not callable".
 */
function deferred<T>() {
  const handle = { resolve: (_value: T): void => {} };
  const promise = new Promise<T>((resolve) => {
    handle.resolve = resolve;
  });
  return { promise, handle };
}

/**
 * Drain the fire-and-forget chain `applyAccountStatusEvent` starts. The handler's
 * signature is `=> void` (the bridge depends on it), so a test cannot await it; the
 * store-side `set` lands synchronously and only the `selectAccount` load after it is
 * async, so one macrotask drains every pending link of the chain.
 */
const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

describe("account loss has one owner (PR #245 wave 9)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();

    // Both accounts exist and `acc_1` is the active one — the state Settings'
    // Disconnect button is pressed from.
    vi.mocked(mailListIdentities).mockImplementation((accountId) =>
      Promise.resolve([makeIdentity(accountId)]),
    );
    vi.mocked(mailListMailboxes).mockResolvedValue([INBOX]);
    vi.mocked(mailListOutbox).mockResolvedValue([]);
    vi.mocked(mailListThreads).mockResolvedValue([]);
    vi.mocked(mailDisconnectAccount).mockResolvedValue(undefined);
    useMail.setState({
      accounts: [ACCOUNT_1, ACCOUNT_2],
      activeAccountId: "acc_1",
      identities: [makeIdentity("acc_1")],
      mailboxes: [INBOX],
      activeMailboxId: "mb_inbox",
    });
  });

  it("loads the remaining account's identities when the event beats the command", async () => {
    // The command is STILL in flight — `disconnect_account` emits the event before it
    // returns Ok(()), and the bridge's listener is permanent, so the handler runs on a
    // path that does not wait for the IPC promise to settle.
    const command = deferred<void>();
    vi.mocked(mailDisconnectAccount).mockImplementation(() => command.promise);

    const inFlight = useMail.getState().disconnectAccount("acc_1");
    useMail.getState().applyAccountStatusEvent({
      accountId: "acc_1",
      disconnected: true,
    });
    command.handle.resolve();
    await inFlight;
    // The load of the surviving account belongs to the OWNER that won — here the
    // event's fire-and-forget chain, not `disconnectAccount` — so it lands one
    // macrotask later. That is the shape of the fix: the command returning is not
    // what loads the account, so the command's promise never had to.
    await flush();

    const state = useMail.getState();
    expect(state.accounts.map((a) => a.id)).toEqual(["acc_2"]);
    expect(state.activeAccountId).toBe("acc_2");
    // THE ASSERTION THAT BITES: identities belong to the account that survived, so the
    // From list has an entry and Send has an identity to queue. Pre-fix this is `[]`,
    // because both owners of the switch assumed the other one had loaded it.
    expect(state.identities).toEqual([makeIdentity("acc_2")]);
    expect(mailListIdentities).toHaveBeenCalledWith("acc_2");
  });

  it("loads the remaining account's identities on the event alone, with no command", async () => {
    // The single-owner fix, tested rather than asserted in a comment: an account can
    // vanish with no `disconnectAccount` call in flight at all (a token revoked
    // elsewhere, a background worker giving up), and the permanent listener is then the
    // ONLY thing that knows. Hoisting `wasActive` above the await fixes the first case
    // and leaves this one broken, because in this case there is no await to hoist over.
    const switched = useMail
      .getState()
      .applyAccountStatusEvent({ accountId: "acc_1", disconnected: true });
    expect(switched).toBeUndefined();
    await flush();

    const state = useMail.getState();
    expect(state.accounts.map((a) => a.id)).toEqual(["acc_2"]);
    expect(state.activeAccountId).toBe("acc_2");
    expect(state.identities).toEqual([makeIdentity("acc_2")]);
    expect(mailListIdentities).toHaveBeenCalledWith("acc_2");
  });

  it("still clears the view when the disconnected account was the last one", async () => {
    // The other half of the owner's decision: with nothing remaining there is no
    // account to load, and the view must go empty rather than keep showing rows from an
    // account that no longer exists.
    useMail.setState({ accounts: [ACCOUNT_1] });

    await useMail.getState().disconnectAccount("acc_1");

    const state = useMail.getState();
    expect(state.accounts).toEqual([]);
    expect(state.activeAccountId).toBeNull();
    expect(state.identities).toEqual([]);
    expect(state.mailboxes).toEqual([]);
    expect(state.activeMailboxId).toBeNull();
    expect(state.threads).toEqual([]);
    expect(mailListIdentities).not.toHaveBeenCalledWith("acc_1");
  });

  it("leaves a non-active account's view alone when it is the one disconnected", async () => {
    // And the half that must NOT change: `acc_2` was never active, so disconnecting it
    // must not switch accounts or reload anything.
    await useMail.getState().disconnectAccount("acc_2");

    const state = useMail.getState();
    expect(state.accounts.map((a) => a.id)).toEqual(["acc_1"]);
    expect(state.activeAccountId).toBe("acc_1");
    expect(state.identities).toEqual([makeIdentity("acc_1")]);
    expect(mailListIdentities).not.toHaveBeenCalled();
  });
});
