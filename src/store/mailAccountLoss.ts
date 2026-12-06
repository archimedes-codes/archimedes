/**
 * ACCOUNT LOSS — the one rule for "this account is gone, so the view is nobody's".
 *
 * THE BUG THIS ENDS (PR #245 wave 9, thread `PRRT_kwDOUl7Qls6_YlC9`). TWO paths
 * decided what a disconnect means, and each assumed the other had done the loading:
 *
 *  - `disconnectAccount` awaited `mailDisconnectAccount` and then decided, from the
 *    state it read AFTER the await, whether the account it removed had been active.
 *  - `applyAccountStatusEvent` decided the same thing from the `disconnected` event,
 *    which arrives through the listener `MailEventBridge` mounts for the LIFE OF THE
 *    APP (wave 5) and is therefore live while Settings is on screen.
 *
 * `disconnect_account` in `mail/service.rs` emits that event as its LAST step and
 * resolves the command right after, on an emit path that revokes tokens, deletes
 * rows and removes blob directories — so the event can be handled BEFORE the command's
 * promise settles. When it is, the handler has already moved `activeAccountId` to the
 * remaining account and emptied `identities`, `disconnectAccount` then reads
 * `wasActive === false`, skips its own switch, and NOTHING loads the new account's
 * identities. `openComposer` defaults `identityId` to `identities[0]?.id` and
 * `queueSend` needs an identity, so the From list is empty and Send silently does
 * nothing — on the account the user did NOT disconnect, with no error shown.
 *
 * THE FIX IS NOT "capture `wasActive` before the await". That makes the common
 * ordering correct while leaving two owners of one decision, which is only right for
 * as long as one of them wins the race — and the reviewer's own second option is the
 * durable one: ONE path owns switching to and loading the remaining account, so there
 * is no ordering to win. Both entry points route through `planAccountLoss`, and it is
 * idempotent by construction: whoever arrives second finds the account already gone
 * from `accounts` and no longer active, and does nothing. That also covers the shape
 * the hoisted-flag fix cannot — an account vanishing with no `disconnectAccount` call
 * in flight at all, where the permanent listener is the only thing that knows.
 *
 * WHY THE DECISION LIVES HERE AND THE LOAD DOES NOT. `selectAccount` is the only
 * loader of an account's view, and a pure module cannot call it (it would have to own
 * the store). So this file answers "which account is next, and is there one" and hands
 * over the exact patch that makes the store look like an account was never picked; the
 * store's `settleAccountLoss` applies it and then performs the one load. Splitting it
 * that way is also what lets the ordering question be tested without a store, which is
 * how `mailComposerIdentity` earns the same shape.
 */

import type {
  MailIdentity,
  MailThreadDetail,
  MailThreadSummary,
  Mailbox,
  OutboxEntry,
} from "@/lib/tauri";

/** What "no account is selected" looks like: every view field emptied, so no row of a
 *  disconnected account survives in a pane the user is still looking at. `outbox`
 *  belongs here too — a queued send for an account that no longer exists cannot be
 *  sent, cancelled or retried, and the old event-handler half of this rule left it
 *  behind. */
export interface AccountViewCleared {
  identities: MailIdentity[];
  mailboxes: Mailbox[];
  activeMailboxId: string | null;
  threads: MailThreadSummary[];
  threadOffset: number;
  threadsHasMore: boolean;
  activeThreadId: string | null;
  activeThread: MailThreadDetail | null;
  outbox: OutboxEntry[];
}

export const ACCOUNT_VIEW_CLEARED: AccountViewCleared = {
  identities: [],
  mailboxes: [],
  activeMailboxId: null,
  threads: [],
  threadOffset: 0,
  threadsHasMore: false,
  activeThreadId: null,
  activeThread: null,
  outbox: [],
};

/** The slice of state the decision reads, kept structural so this module owns no store
 *  type (and cannot become a store). */
export interface AccountLossSource<A extends { id: string }> {
  accounts: A[];
  activeAccountId: string | null;
}

/** The single answer to "the account is gone": who is left, whether the view has to be
 *  emptied, which account takes over (possibly none), and whether there is anything
 *  left to do at all. */
export interface AccountLossPlan<A extends { id: string }> {
  remaining: A[];
  wasActive: boolean;
  nextAccountId: string | null;
  /** True when this caller arrived after the other one: the row is already gone AND the
   *  active account is no longer the lost one, so applying the plan again would clear a
   *  view that belongs to a different account. */
  alreadySettled: boolean;
}

export function planAccountLoss<A extends { id: string }>(
  state: AccountLossSource<A>,
  lostAccountId: string,
): AccountLossPlan<A> {
  const remaining = state.accounts.filter((acc) => acc.id !== lostAccountId);
  const wasActive = state.activeAccountId === lostAccountId;
  return {
    remaining,
    wasActive,
    // Only an ACTIVE account's departure hands the view to someone else. Dropping a
    // background account must not switch the user to it, and must not empty a list
    // they are reading.
    nextAccountId: wasActive ? (remaining[0]?.id ?? null) : null,
    alreadySettled: remaining.length === state.accounts.length && !wasActive,
  };
}
