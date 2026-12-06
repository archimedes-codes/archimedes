/**
 * COMPOSER IDENTITY — the one rule every post-await composer write goes through.
 *
 * THE BUG CLASS THIS EXISTS TO END (PR #245, four review threads, one root cause).
 * A store action starts an `await` while composer A is open; when it resumes it
 * writes to whatever composer is open NOW. Four actions had that window, each with
 * its own ad-hoc idea of what "still the same composer" meant, and three of them
 * had no idea at all:
 *
 *  - `saveDraft` guarded only on `composerDraft` being truthy, so a save for A that
 *    landed after the user opened B wrote A's ENTIRE captured payload onto B —
 *    `accountId` included — plus the id A's save minted. `MailComposer.handleSend`
 *    spreads `useMail.getState().composerDraft` and queues `saved.draftEmailId`, so
 *    the app can send a different message than the one displayed.
 *  - `discardDraft` awaited a three-round-trip delete and then cleared the composer
 *    unconditionally, destroying B's unsaved text.
 *  - `editDraft` awaited `mailGetDraft` and then installed A over whatever the user
 *    had started typing in B.
 *  - `queueSend` closed the composer it RESUMED into, not the one it queued.
 *
 * THE RULE, ONCE: capture the token before the await; drop the write if it moved.
 * Written here rather than four times in `store/mail.ts`, because four local guards
 * are what drifted in the first place.
 *
 * WHY THE TOKEN IS `{ seed, open }` AND NOT THE DRAFT IT CAPTURED.
 *
 * `composerSeed` is the store's existing per-open counter and it is bumped in
 * exactly the two places that install a genuinely different draft (`openComposer`,
 * which `editDraft` routes through, and `applyDraftReadyEvent`). Capturing more
 * identity than that is not safer, it is WRONG: a draft's `draftId` changes during
 * its own lifetime — the first save of a new draft mints a real JMAP id, and the
 * supersede destroys the id it replaced. A token that embedded `draftId` (or the
 * `composerDraft` object by reference) would treat an overlapping second autosave
 * of the SAME composer as a different composer, drop the write carrying the
 * freshly minted id, and leave the store holding the id the supersede just
 * destroyed — which Send would then queue. That is the same family of defect,
 * pointing the other way.
 *
 * `open` is in the token because `closeComposer` does NOT bump the seed (it installs
 * no draft, it removes one). Without it a save finishing after the user pressed the
 * X would re-open a composer they had just closed, from the payload it had captured
 * before the await. So the token is "which open is this, and is anything still
 * open" — no more, and that is the whole rule.
 */

/** The slice of mail state the token is read from (kept structural so this module
 *  owns no store type and cannot become a store itself). */
export interface ComposerSeedSource {
  composerSeed: number;
  composerDraft: unknown;
}

/** The identity of one composer opening, captured BEFORE an `await`. */
export interface ComposerToken {
  readonly seed: number;
  readonly open: boolean;
}

export function composerTokenOf(state: ComposerSeedSource): ComposerToken {
  return { seed: state.composerSeed, open: state.composerDraft !== null };
}

/** Whether the store still holds the composer `token` was taken for. */
export function composerIsCurrent(
  token: ComposerToken,
  state: ComposerSeedSource,
): boolean {
  return token.seed === state.composerSeed && token.open === (state.composerDraft !== null);
}

/**
 * `set`, but only for the composer this action started for.
 *
 * The preferred shape at a post-await site: the guard is not a line someone has to
 * remember, it is the only setter the site has. A site whose post-await step is not
 * a `set` (wave 6's `editDraft`, which calls `openComposer`) uses
 * `composerIsCurrent` directly instead.
 */
export function setIfComposerUnchanged<State extends ComposerSeedSource>(
  set: (patch: Partial<State>) => void,
  get: () => State,
  token: ComposerToken,
  patch: Partial<State>,
): void {
  if (!composerIsCurrent(token, get())) return;
  set(patch);
}

/**
 * THE SECOND AXIS — which REQUEST is the user's newest intent.
 *
 * `composerTokenOf` answers "is this still the same composer opening", and for the
 * three actions above that is the whole question: they act on the composer that was
 * open when they started, so a composer that moved means the action is moot. It is
 * NOT the whole question for a read-then-install (`editDraft`), because two of those
 * can be in flight at once and NEITHER has installed anything yet — so both capture
 * the SAME composer token, and the token cannot tell them apart. Guarded on the
 * composer axis alone, the first read to land installs itself and bumps
 * `composerSeed`, and the read the user asked for SECOND is then dropped as stale:
 * "an old write clobbers a new draft" (the defect wave 8b closed) becomes "an old
 * draft blocks a new choice" (thread `PRRT_kwDOUl7Qls6_fDPF`).
 *
 * So a read-then-install claims a REQUEST number before it awaits, and a request is
 * current only while no newer one has been claimed. This is the list side's
 * `listVersion` in the composer's dialect (see `lib/mailPaging`): coordinates say
 * WHICH view, a version says which GENERATION of it, and neither substitutes for the
 * other. Same here — hence `composerRequestIsCurrent` checking BOTH, and not one
 * predicate replacing the other. Dropping the composer axis would let a read nobody
 * is waiting for any more install over a composer the user opened after asking for
 * it, which is wave 8b's bug arriving by a new route.
 *
 * THE COUNTER IS SCOPED TO READ-THEN-INSTALL ON PURPOSE. It is not bumped by
 * `saveDraft`, `discardDraft`, `queueSend` or `openComposer`: two overlapping
 * autosaves of the SAME composer must both be allowed to land (see the note above on
 * a minted `draftId`), and an action that starts FROM the open composer is already
 * ordered by the composer axis.
 */
export interface ComposerRequestSource extends ComposerSeedSource {
  composerRequestId: number;
}

/** A read-then-install request: one composer opening, plus the request slot it holds. */
export interface ComposerRequestToken extends ComposerToken {
  readonly requestId: number;
}

/** Take both halves of the identity for a request that is about to `await`. Call
 *  this AFTER claiming the request slot, so the token names the newest intent. */
export function composerRequestTokenOf(
  state: ComposerRequestSource,
): ComposerRequestToken {
  return { ...composerTokenOf(state), requestId: state.composerRequestId };
}

/** Whether `token` is still the newest request AND still holds its composer. */
export function composerRequestIsCurrent(
  token: ComposerRequestToken,
  state: ComposerRequestSource,
): boolean {
  return token.requestId === state.composerRequestId && composerIsCurrent(token, state);
}
