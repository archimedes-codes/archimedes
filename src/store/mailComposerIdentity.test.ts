/**
 * COMPOSER IDENTITY — a store action may only write the composer it STARTED for.
 *
 * THE BUG CLASS (PR #245, four separate review threads, one root cause). A store
 * action starts an `await` while composer A is open; when it resumes it writes to
 * whatever composer is open NOW. `composerSeed` already existed in the store for
 * exactly this purpose — bumped by `openComposer` and `applyDraftReadyEvent`,
 * deliberately NOT by `saveDraft` — but it was consulted inconsistently, so four
 * actions each had their own window:
 *
 *  - `saveDraft` wrote A's ENTIRE captured payload (including `accountId`) onto B.
 *    `handleSend` spreads `useMail.getState().composerDraft` and queues the id the
 *    save returned, so the app can send a different message than the one displayed.
 *  - `discardDraft` awaited a three-round-trip delete and then cleared the composer
 *    unconditionally, destroying B's unsaved text.
 *  - `editDraft` awaited `mailGetDraft` and then installed A over whatever the user
 *    had started typing in the meantime.
 *  - `queueSend` closed the composer it resumed into, not the one it queued.
 *
 * The invariant these tests hold, in one sentence: capture the composer's identity
 * BEFORE the await, and drop the write if it moved. Four ad-hoc guards would drift
 * again, so the tests are written against the shared helper's behaviour
 * (`composerTokenOf` / `composerIsCurrent` / `setIfComposerUnchanged` in
 * `store/mailComposerIdentity.ts`).
 *
 * ONE AXIS IS NOT ENOUGH FOR A READ-THEN-INSTALL. `editDraft` fetches a draft and
 * then installs it, and two of those in flight at once have not installed anything
 * yet, so they hold the SAME composer token and the token cannot rank them. Guarded
 * on the composer alone, the older read lands, bumps `composerSeed`, and the draft the
 * user asked for LAST is dropped — thread `PRRT_kwDOUl7Qls6_fDPF`. The `editDraft`
 * cases below therefore pin BOTH axes: the newest request wins (`composerRequestId`),
 * and a request that is no longer for the open composer still loses (the token). Each
 * direction is only green while both guards are in place.
 *
 * WHY A SEPARATE FILE. `store/mail.test.ts` sits ~35 code lines under the 1,000-line
 * test gate (ADR 0112) and composer identity is its own subject, the same reason
 * `mailDraftRepair.test.ts` and `mailPaging.ts` were split out.
 *
 * Each guard case INTERLEAVES for real: the awaited promise is deferred, a
 * DIFFERENT composer is installed while it is pending, the promise is then
 * resolved, and the assertion is about the OTHER draft being untouched. A guard
 * test that never opens a second composer proves nothing.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  DraftInput,
  MailAccount,
  MailIdentity,
  OutboxEntry,
  SavedDraft,
} from "@/lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual =
    await vi.importActual<typeof import("@/lib/tauri")>("@/lib/tauri");
  return {
    ...actual,
    mailGetDraft: vi.fn(),
    mailSaveDraft: vi.fn(),
    mailDeleteDraft: vi.fn(),
    mailQueueSend: vi.fn(),
    mailListAccounts: vi.fn(),
    mailGetSettings: vi.fn(),
    mailListOutbox: vi.fn(),
  };
});

import {
  mailDeleteDraft,
  mailGetDraft,
  mailQueueSend,
  mailSaveDraft,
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

const OUTBOX_1: OutboxEntry = {
  id: "outbox_1",
  accountId: "acc_1",
  draftEmailId: "M_A",
  identityId: "id_1",
  subject: "Draft A",
  toSummary: "carol@example.com",
  sendAtMs: 2000,
  status: "queued",
  attempts: 0,
  lastError: null,
  createdAtMs: 1000,
};

/**
 * A promise whose resolution the test controls, so the "mid-flight" window is
 * real rather than an `await` that happened to lose a race.
 *
 * The mutable-handle shape (and not `let resolve: ((v: T) => void) | null`) is
 * what `store/mail.test.ts` documents: an assignment inside the executor
 * contributes nothing to control-flow narrowing, so `tsc` reports the call site
 * as "not callable".
 */
function deferred<T>() {
  const handle = { resolve: (_value: T): void => {} };
  const promise = new Promise<T>((resolve) => {
    handle.resolve = resolve;
  });
  return { promise, handle };
}

/** An agent-prepared draft on a DIFFERENT account than the one being drafted on. */
function agentDraftReady() {
  return {
    accountId: "acc_2",
    draftEmailId: "M_agent",
    threadId: "T_agent",
    subject: "Agent draft",
    to: [{ name: "Carol", email: "carol@example.com" }],
    cc: [],
    bcc: [],
    textBody: "Sounds good!",
    htmlBody: null,
    identityId: "id_2",
  };
}

/**
 * A complete server copy of a draft, for the `editDraft` cases (which are the only
 * ones where a FULL draft arrives back from the provider).
 */
function serverDraft(draftId: string, textBody: string): DraftInput {
  return {
    draftId,
    accountId: "acc_1",
    identityId: "id_1",
    inReplyTo: null,
    references: [],
    threadId: "T_A",
    to: [],
    cc: [],
    bcc: [],
    subject: `Draft ${draftId}`,
    textBody,
    htmlBody: null,
    attachmentBlobIds: [],
  };
}

describe("useMail composer identity", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    useMail.setState({
      accounts: [ACCOUNT_1],
      activeAccountId: "acc_1",
      identities: [IDENTITY_1],
    });
  });

  describe("saveDraft", () => {
    /**
     * REGRESSION (thread `PRRT_kwDOUl7Qls6_WX7L`, the worst of the four).
     *
     * `saveDraft` guarded only on `state.composerDraft` being truthy, so a save for
     * draft A that finished after the user opened draft B wrote A's whole captured
     * payload — `accountId`, `to`, `subject`, `textBody` and all — onto B, plus A's
     * minted `draftEmailId`. `handleSend` then spreads `composerDraft` and queues
     * `saved.draftEmailId`: the composer shows B and the app sends A.
     */
    it("does not write draft A's contents onto draft B when A's save lands late", async () => {
      const pending = deferred<SavedDraft>();
      vi.mocked(mailSaveDraft).mockReturnValue(pending.promise);

      useMail.getState().openComposer({
        subject: "Draft A",
        textBody: "A's body",
        to: [{ name: "Ann", email: "ann@example.com" }],
      });
      const draftA = useMail.getState().composerDraft as DraftInput;
      expect(draftA.accountId).toBe("acc_1");

      const saving = useMail.getState().saveDraft(draftA);

      // A genuinely different draft is installed while A's save is on the wire —
      // here the agent path, which bumps `composerSeed` for exactly this reason.
      useMail.getState().applyDraftReadyEvent(agentDraftReady());

      pending.handle.resolve({
        draftEmailId: "M_A",
        threadId: "T_A",
        cleanupWarning: null,
      });
      await saving;

      const composer = useMail.getState().composerDraft as DraftInput;
      // None of A survived: not its account (the one field that decides WHICH
      // Fastmail account the queued send is looked up in), not its recipients,
      // not its subject, and not the id A's save minted.
      expect(composer.accountId).toBe("acc_2");
      expect(composer.subject).toBe("Agent draft");
      expect(composer.textBody).toBe("Sounds good!");
      expect(composer.to).toEqual([
        { name: "Carol", email: "carol@example.com" },
      ]);
      expect(composer.draftId).toBe("M_agent");
      // The wire call still happened — the guard drops the STORE write, it does
      // not cancel a save the provider is already committing.
      expect(mailSaveDraft).toHaveBeenCalledTimes(1);
    });

    /**
     * The same action, interrupted by a plain `openComposer` instead of an agent
     * event, because the two bump the seed through different code paths.
     */
    it("does not mint an id onto a draft the user opened after the save started", async () => {
      const pending = deferred<SavedDraft>();
      vi.mocked(mailSaveDraft).mockReturnValue(pending.promise);

      useMail.getState().openComposer({ draftId: "M_A", subject: "Draft A" });
      const draftA = useMail.getState().composerDraft as DraftInput;

      const saving = useMail.getState().saveDraft(draftA);
      useMail.getState().openComposer({
        subject: "Draft B",
        textBody: "typed into B",
      });
      pending.handle.resolve({
        draftEmailId: "M_A_replaced",
        threadId: "T_A",
        cleanupWarning: null,
      });
      await saving;

      const composer = useMail.getState().composerDraft as DraftInput;
      expect(composer.subject).toBe("Draft B");
      expect(composer.textBody).toBe("typed into B");
      // B was never saved, so it must not come back holding A's replacement id —
      // that id is a DIFFERENT message, and Send would queue it.
      expect(composer.draftId).toBeNull();
    });

    it("still records the minted id when the SAME composer is still open", async () => {
      // The guard's control: dropping a stale write must not also drop the
      // legitimate one, or no draft ever adopts its server id.
      vi.mocked(mailSaveDraft).mockResolvedValue({
        draftEmailId: "M_saved",
        threadId: "T_saved",
        cleanupWarning: null,
      });
      useMail.getState().openComposer({ subject: "Draft A" });

      await useMail.getState().saveDraft(
        useMail.getState().composerDraft as DraftInput,
      );

      const composer = useMail.getState().composerDraft as DraftInput;
      expect(composer.draftId).toBe("M_saved");
      expect(composer.threadId).toBe("T_saved");
    });
  });

  describe("discardDraft", () => {
    /**
     * REGRESSION (thread `PRRT_kwDOUl7Qls6_W9pm`). `mailDeleteDraft` is three JMAP
     * round trips — a wide window — and `discardDraft` then cleared the composer
     * with no guard at all, so a Discard that finished after the user opened B
     * destroyed B's unsaved text.
     */
    it("leaves a draft opened mid-delete alone", async () => {
      const pending = deferred<void>();
      vi.mocked(mailDeleteDraft).mockReturnValue(pending.promise);

      useMail.getState().openComposer({
        draftId: "M_A",
        subject: "Draft A",
        textBody: "about to be deleted",
      });

      const discarding = useMail.getState().discardDraft();
      useMail.getState().openComposer({
        subject: "Draft B",
        textBody: "unsaved work",
      });
      pending.handle.resolve();

      // A is deleted and the caller is told so; B is simply not the composer any more.
      await expect(discarding).resolves.toBe(true);
      expect(mailDeleteDraft).toHaveBeenCalledWith("acc_1", "M_A");

      const composer = useMail.getState().composerDraft as DraftInput;
      expect(composer.subject).toBe("Draft B");
      expect(composer.textBody).toBe("unsaved work");
      expect(useMail.getState().draftAgentNotice).toBe(false);
    });

    it("still closes the composer it started for", async () => {
      vi.mocked(mailDeleteDraft).mockResolvedValue(undefined);
      useMail.getState().openComposer({
        draftId: "M_A",
        subject: "Draft A",
        textBody: "about to be deleted",
      });

      await expect(useMail.getState().discardDraft()).resolves.toBe(true);
      expect(useMail.getState().composerDraft).toBeNull();
    });
  });

  describe("editDraft", () => {
    /**
     * REGRESSION (thread `PRRT_kwDOUl7Qls6_dpZY`), and a regression introduced by
     * the read-back fix in `52fb5b73`: `editDraft` awaits `mailGetDraft` and then
     * calls `openComposer` with no guard, so Edit draft on A → Compose → type B,
     * means A's server copy replaces B when the read lands.
     */
    it("does not install a draft the user replaced while the read was in flight", async () => {
      const pending = deferred<DraftInput>();
      vi.mocked(mailGetDraft).mockReturnValue(pending.promise);

      const editing = useMail.getState().editDraft({
        draftId: "M_A",
        accountId: "acc_1",
        subject: "Draft A",
      });

      // The user clicks Compose and starts typing something else entirely.
      useMail.getState().openComposer({
        subject: "Draft B",
        textBody: "typed into B",
      });
      const seedAfterCompose = useMail.getState().composerSeed;

      pending.handle.resolve({
        draftId: "M_A",
        accountId: "acc_1",
        identityId: "id_1",
        inReplyTo: null,
        references: [],
        threadId: "T_A",
        to: [{ name: "Ann", email: "ann@example.com" }],
        cc: [],
        bcc: [],
        subject: "Draft A",
        textBody: "A's server copy",
        htmlBody: null,
        attachmentBlobIds: [],
      });
      await editing;

      const composer = useMail.getState().composerDraft as DraftInput;
      expect(composer.subject).toBe("Draft B");
      expect(composer.textBody).toBe("typed into B");
      expect(composer.draftId).toBeNull();
      // No install, so no re-seed either: a discarded read must not even look like
      // a draft switch, or the composer's effect re-seeds the boxes from nothing.
      expect(useMail.getState().composerSeed).toBe(seedAfterCompose);
    });

    it("still opens the draft it read when nothing else was opened", async () => {
      vi.mocked(mailGetDraft).mockResolvedValue({
        draftId: "M_A",
        accountId: "acc_1",
        identityId: "id_1",
        inReplyTo: null,
        references: [],
        threadId: "T_A",
        to: [],
        cc: [],
        bcc: [],
        subject: "Draft A",
        textBody: "A's server copy",
        htmlBody: null,
        attachmentBlobIds: [],
      });

      await useMail.getState().editDraft({
        draftId: "M_A",
        accountId: "acc_1",
        subject: "Draft A",
      });

      expect(useMail.getState().composerDraft?.draftId).toBe("M_A");
      expect(useMail.getState().composerDraft?.textBody).toBe("A's server copy");
    });

    /**
     * REGRESSION (thread `PRRT_kwDOUl7Qls6_fDPF`) — the guard above was TOO strict,
     * and the shape of the over-reach is the interesting part.
     *
     * Two Edit-draft clicks in a row (the buttons stay enabled during both reads, so
     * this is ordinary double-clicking through a Drafts mailbox) both capture the
     * SAME composer token: neither has installed anything yet, so nothing has bumped
     * `composerSeed`. A's read lands first, `openComposer` installs A and bumps the
     * seed, and B's read then fails the token check — so the draft the user asked for
     * LAST is discarded and the one they asked for FIRST stays on screen. Fixing
     * "an old write clobbers a new draft" had become "a new action is blocked by an
     * old draft", and the user has to notice the wrong message and open the right one
     * again.
     *
     * The fix is a second, independent axis: the latest Edit-draft REQUEST owns the
     * composer, tracked separately from which composer is OPEN. A is therefore
     * dropped rather than installed (it is not the newest intent, and installing it
     * would re-seed the boxes to a draft the user has already replaced), and B lands.
     */
    it("honours the LAST Edit-draft click when both reads are in flight", async () => {
      const first = deferred<DraftInput>();
      const second = deferred<DraftInput>();
      vi.mocked(mailGetDraft)
        .mockReturnValueOnce(first.promise)
        .mockReturnValueOnce(second.promise);

      const editingA = useMail.getState().editDraft({
        draftId: "M_A",
        accountId: "acc_1",
        subject: "Draft A",
      });
      const editingB = useMail.getState().editDraft({
        draftId: "M_B",
        accountId: "acc_1",
        subject: "Draft B",
      });

      // A finishes first. It is no longer the newest intent, so it does not get to
      // install itself — no flash of the wrong draft, no re-seed to undo.
      first.handle.resolve(serverDraft("M_A", "A's server copy"));
      await editingA;
      expect(useMail.getState().composerDraft).toBeNull();

      second.handle.resolve(serverDraft("M_B", "B's server copy"));
      await editingB;

      const composer = useMail.getState().composerDraft as DraftInput;
      expect(composer.draftId).toBe("M_B");
      expect(composer.textBody).toBe("B's server copy");
      // Both reads happened: the stale arm drops the STORE write, it does not cancel
      // a round trip the provider is already serving.
      expect(mailGetDraft).toHaveBeenCalledTimes(2);
      expect(mailGetDraft).toHaveBeenNthCalledWith(1, "acc_1", "M_A");
      expect(mailGetDraft).toHaveBeenNthCalledWith(2, "acc_1", "M_B");
    });

    /**
     * The same two requests in the opposite landing order, which is the arm that
     * keeps the fix from becoming "whoever lands last wins": A is the OLDER request,
     * so it may not install over the draft the user asked for after it.
     */
    it("does not let the older read install over the newer choice when it lands last", async () => {
      const first = deferred<DraftInput>();
      const second = deferred<DraftInput>();
      vi.mocked(mailGetDraft)
        .mockReturnValueOnce(first.promise)
        .mockReturnValueOnce(second.promise);

      const editingA = useMail.getState().editDraft({
        draftId: "M_A",
        accountId: "acc_1",
        subject: "Draft A",
      });
      const editingB = useMail.getState().editDraft({
        draftId: "M_B",
        accountId: "acc_1",
        subject: "Draft B",
      });

      second.handle.resolve(serverDraft("M_B", "B's server copy"));
      await editingB;
      expect(useMail.getState().composerDraft?.draftId).toBe("M_B");

      first.handle.resolve(serverDraft("M_A", "A's server copy"));
      await editingA;

      const composer = useMail.getState().composerDraft as DraftInput;
      expect(composer.draftId).toBe("M_B");
      expect(composer.textBody).toBe("B's server copy");
    });

    /**
     * THE HOLE THE FIX MUST NOT RE-OPEN. A newest-request rule on its own would let a
     * read that nobody is waiting for any more install over a composer the user
     * opened AFTER asking for it, which is wave 8b's defect arriving by a new route.
     * The two axes are therefore both required: the request must still be the latest
     * AND the composer must still be the one the request started for.
     */
    it("still drops the newest read when the user opened a composer after asking for it", async () => {
      const pending = deferred<DraftInput>();
      vi.mocked(mailGetDraft).mockReturnValue(pending.promise);

      const editing = useMail.getState().editDraft({
        draftId: "M_A",
        accountId: "acc_1",
        subject: "Draft A",
      });
      // The user stops waiting for the read and composes.
      useMail.getState().openComposer({
        subject: "Draft C",
        textBody: "typed into C",
      });
      const seedAfterCompose = useMail.getState().composerSeed;

      pending.handle.resolve(serverDraft("M_A", "A's server copy"));
      await editing;

      const composer = useMail.getState().composerDraft as DraftInput;
      expect(composer.subject).toBe("Draft C");
      expect(composer.textBody).toBe("typed into C");
      expect(composer.draftId).toBeNull();
      expect(useMail.getState().composerSeed).toBe(seedAfterCompose);
    });
  });

  describe("queueSend", () => {
    /**
     * The same invariant's fourth composer write, found while applying it rather
     * than reported: `queueSend` closes the composer on success (its Send is now
     * queued), but it closed whatever composer was open when the queue call
     * RESUMED. `keepComposerOpen` already says "this send did not come from the
     * composer"; the composer's own Send needs the same answer, decided by identity
     * rather than by a flag.
     */
    it("does not close a composer that is not the send it queued", async () => {
      const pending = deferred<OutboxEntry>();
      vi.mocked(mailQueueSend).mockReturnValue(pending.promise);

      useMail.getState().openComposer({ draftId: "M_A", subject: "Draft A" });

      const sending = useMail.getState().queueSend({
        draftEmailId: "M_A",
        identityId: "id_1",
        subject: "Draft A",
        toSummary: "carol@example.com",
      });
      useMail.getState().openComposer({
        subject: "Draft B",
        textBody: "unsaved work",
      });
      pending.handle.resolve(OUTBOX_1);
      await sending;

      expect(useMail.getState().composerDraft?.subject).toBe("Draft B");
      // Only the composer write is dropped — the queued row still has to land.
      expect(useMail.getState().outbox).toEqual([OUTBOX_1]);
    });

    it("still closes the composer whose send it queued", async () => {
      vi.mocked(mailQueueSend).mockResolvedValue(OUTBOX_1);
      useMail.getState().openComposer({ draftId: "M_A", subject: "Draft A" });

      await useMail.getState().queueSend({
        draftEmailId: "M_A",
        identityId: "id_1",
        subject: "Draft A",
        toSummary: "carol@example.com",
      });

      expect(useMail.getState().composerDraft).toBeNull();
    });
  });
});
