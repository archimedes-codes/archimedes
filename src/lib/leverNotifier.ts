import { attentionCandidates, type AttentionSnapshot, type AttentionTrigger } from "./attention";
// TYPE-ONLY import on purpose: the barrel re-exports `leverNotifyKind`'s union from
// `./tauri/commands/lever`, and a TYPE-only edge is the one kind of import the
// barrel guard does not mind (it scans for a RESOLVED path inside `src/lib/tauri/`,
// never for a specifier that resolves to the barrel itself). The runtime wrapper
// `leverNotify` is imported by the HOOK, not here, so this module stays pure.
import type { LeverNotifyKind } from "./tauri";

/**
 * The lever notification decision (card #115, plan D6) — a PURE function over two
 * facts the renderer already holds, and the only place the two notification
 * signals are decided.
 *
 * ---------------------------------------------------------------------------
 * WHY THIS IS A FUNCTION AND NOT A MODULE-LEVEL TRIGGER
 * ---------------------------------------------------------------------------
 *
 * A module-level function cannot see an `AttentionSnapshot`: the snapshot is built
 * inside `useAttentionAlert.ts`, which also holds the dedupe memory in a
 * hook-private ref, and `attentionStep` returns `{ effect, memory }` with `effect`
 * in `{arm, disarm, none}` — it does NOT expose the candidate list it decided on.
 * So "reuse the ladder's dedupe" is not available as a pure call, and the notifier
 * is CALLED FROM INSIDE that hook's existing `useEffect` (which already runs once
 * per snapshot change and already owns the memory) rather than standing beside it.
 * Two rules follow from that, and both are load-bearing:
 *
 * - **No second `spent` set.** The dedupe memory stays the hook's. This module
 *   receives the memory it must consult and returns the memory it owes; it holds
 *   no state of its own, so a reload's wipe and the ladder's R4 pruning stay ONE
 *   behaviour rather than two that can disagree.
 * - **No store field.** `App.test.tsx` never calls `resetStores()` and hand-writes
 *   its `useSessions.setState({…})` key lists per test, so a new field would have
 *   to be grepped for in that file. The hook supplies every input from state it
 *   already selects.
 *
 * ---------------------------------------------------------------------------
 * THE TWO SIGNALS, AND WHERE EACH FACT COMES FROM
 * ---------------------------------------------------------------------------
 *
 * **question** reads `AttentionSnapshot.waitingIds` — every pending gate id per
 * session, INCLUDING a subagent's composite `childGateKey` under its parent. That
 * is the whole reason the trigger is here and not in Rust: `pending_modal_ids`
 * (`agent/session/mod.rs`) is a private set on a private struct whose only reader
 * is teardown, and its own comment says "A SUBAGENT's gates are NOT closed here" —
 * a Rust-side question trigger would silently miss the child's question, which is
 * the case this feature exists for.
 *
 * **finished** piggybacks `attention.ts`'s `settled` candidate rather than adding a
 * twenty-first `turnCompleted` call site. `turnCompleted` has TWENTY production
 * call sites across ten files; hooking them individually is twenty places to keep
 * in sync, and the predicate in `attentionCandidates` is one.
 *
 * ---------------------------------------------------------------------------
 * ⚠ THE FALSE-FINISH GUARD, AND WHY THE CANDIDATE LIST ALONE IS NOT EVIDENCE
 * ---------------------------------------------------------------------------
 *
 * Every one of those twenty pairs is a success call plus a `catch` fallback, and
 * **the fallbacks pass exactly `"end_turn"`** — `useChatPromptDispatch.ts:790` is
 * `catch (err) { turnCompleted(targetSessionId, "end_turn"); … }`, and
 * `ChatStream.tsx:850` is `if (dispatched) …turnCompleted(targetSessionId,
 * "end_turn")`. That is the very value `attention.ts`'s whitelist tests for:
 *
 *     next.stalled[id] !== true && next.stopReasons[id] === "end_turn"
 *
 * So a REJECTED SEND writes the whitelist's own value and DOES produce a `settled`
 * candidate. Hooking `attention.ts` does not make the false notification
 * structurally impossible — an earlier draft of this plan claimed it did, and that
 * claim was refuted.
 *
 * The guard is therefore POSITIVE EVIDENCE, and it is the transcript: **a `settled`
 * candidate notifies lever only if that session's transcript received an assistant
 * message during the turn.** A rejected send produces `inTurn: false` +
 * `stopReasons: "end_turn"` and NO new assistant row, so it is excluded by
 * evidence rather than by string matching. `assistantReplyAt` is the last
 * assistant row's instant, supplied by the hook from `useSessions.messages` (the
 * array is append-mostly, so the tail read IS the derivation), and it is read on
 * BOTH snapshots — the pair `attentionCandidates` itself was handed — so the two
 * decisions are about the same two snapshots and not about a nearby pair.
 *
 * ⚠ It is NOT a stop-reason blacklist. `attention.ts` chose the whitelist
 * deliberately — "a reason nobody has considered is a reason that does not alert" —
 * and a blacklist of stop reasons would invert that: every reason nobody has
 * thought of would start notifying. The guard reads the TRANSCRIPT and never reads
 * a stop reason at all; the whitelist stays where it is and keeps doing its job.
 *
 * The direction of the guard's failure is the safe one. A turn whose last row is a
 * `tool-call` rather than prose (a turn that ended on a tool boundary) is NOT
 * announced — a missed signal, which is what this feature prefers to a phone
 * saying a session finished when the send was refused.
 *
 * ---------------------------------------------------------------------------
 * WHAT IS DELIBERATELY NOT HERE
 * ---------------------------------------------------------------------------
 *
 * - **No anti-nag policy.** The one-alert-at-a-time ladder is ADR 0040's and lives
 *   in `attention.ts`; the `spent` set is "renderer memory and nothing more"
 *   (`CONTEXT.md:301-303`); Rust's `focus()` gate fires only at expiry. This module
 *   consults that memory and adds nothing to it.
 * - **No gating on the attention setting.** `attentionAlertsEnabled` gates the
 *   countdown, not a signal to the user's other devices, and the lever path gets
 *   its own switch when the settings task lands it. Gating on the wrong flag would
 *   silently mute one channel because of another's.
 * - **No prose.** Subject and body are lever's to compose from `kind`; nothing this
 *   module sends is text.
 */

/** One session's transcript evidence: the last row of its transcript, in memory.
 *
 *  `kind` is spelled as a string rather than `Message["kind"]` so this module keeps
 *  its two imports (`attention.ts`'s types and `tauri`'s wire vocabulary) and does
 *  not reach into the store's re-export barrel for a type. `"agent-text"` is the
 *  model's reply and `"agent-thought"` its thinking — both are assistant rows; a
 *  `tool-call` is the model ACTING rather than answering, which is why it does not
 *  count as evidence on its own (see the module header). */
export interface SessionTranscriptEvidence {
  /** The last row's `kind`, or `undefined` when this renderer holds no transcript
   *  for the session — which ADR 0073 says means "not loaded", never "empty". */
  lastKind: string | undefined;
  /** That row's `at`, unix ms. */
  lastAt: number | undefined;
}

/** What the two triggers need from the stores, plus the dedupe memory. */
export interface LeverNotifierInput {
  /** The snapshot this pass decided on — the SAME reference `attentionStep` was
   *  handed, so the two decisions cannot be about different snapshots. */
  snapshot: AttentionSnapshot;
  /** The snapshot the PREVIOUS pass decided on (`null` on a first pass, which is
   *  what `attentionStep` calls `prev === null`: no transition can be seen yet). */
  prev: AttentionSnapshot | null;
  /** The per-session transcript evidence on THIS snapshot, keyed by session id.
   *  Absent key = this renderer holds no transcript for it. */
  transcripts: Record<string, SessionTranscriptEvidence>;
  /** The SAME readings for `prev`, so the guard compares the pair
   *  `attentionCandidates` was handed rather than this turn's tail against a tail
   *  that has already moved. `undefined` when `prev` is `null`. */
  prevTranscripts: Record<string, SessionTranscriptEvidence> | undefined;
  /** The ladder's dedupe memory, as it stood BEFORE this pass. */
  spent: readonly AttentionTrigger[];
  /** The `session@transcript-position` pairs this notifier has already announced
   *  as finished. Beside `spent`, NOT inside it: `spent` is the LADDER's memory and
   *  its `AttentionTrigger` shape cannot carry a turn position (a `settled` trigger
   *  is `{kind, sessionId}` and nothing else — see `sameAttentionTrigger`). Adding
   *  one would widen the ladder's type to serve a notification, which is the one
   *  thing this module's rule forbids. The hook owns this ref exactly as it owns
   *  `leverSpentRef`. */
  settledTurns: readonly string[];
}

/** One signal this pass owes lever. */
export interface LeverNotifyRequest {
  kind: LeverNotifyKind;
  sessionId: string;
}

/** What a pass owes: the signals, and the dedupe memory to carry forward (the
 *  input's entries plus every trigger this pass announced — never a mutation of
 *  the array handed in, which is `AttentionMemory`'s own convention). */
export interface LeverNotifierDecisions {
  requests: LeverNotifyRequest[];
  spent: AttentionTrigger[];
  /** The memory the next pass is handed as `settledTurns` — the input's entries
   *  plus every turn this pass announced. A NEW array, never a mutation. */
  settledTurns: string[];
}

/** How many finished turns the notifier remembers, newest kept.
 *
 *  ⚠ **THE MEMORY IS BOUNDED, AND THE BOUND IS NOT ARBITRARY.** A renderer lives for
 *  the life of the app, and a `settledTurns` entry is appended for every finished
 *  turn in every session — so an unbounded list is a slow leak that grows with the
 *  user's day, in a ref that is never cleared (a page reload is the only reset, and
 *  ADR 0039 says a reload runs no React cleanup).
 *
 *  What is lost when the bound is hit is ONE class of duplicate: a turn older than
 *  the window whose `settled` pulse is re-delivered much later would notify again.
 *  A `settled` candidate is a PULSE that exists on the single snapshot where
 *  `inTurn` fell, so re-delivery days later is not a shape this code produces — the
 *  bound trades an unreachable duplicate for a bounded memory, which is the right
 *  side of that trade. 512 turns is far more than one sitting produces.
 */
const SETTLED_TURN_MEMORY = 512;

/** Drop the OLDEST entries past the bound. Insertion order is the array's own, so
 *  the tail is the newest — `Set` iterates in insertion order, which is what makes
 *  this deterministic rather than hash-order. */
function trimSettledTurns(all: string[]): string[] {
  return all.length <= SETTLED_TURN_MEMORY
    ? all
    : all.slice(all.length - SETTLED_TURN_MEMORY);
}

/** The two row kinds that are the ASSISTANT speaking (`Message["kind"]`). */
const ASSISTANT_KINDS: readonly string[] = ["agent-text", "agent-thought"];

/** Has this trigger already been announced, by identity?
 *
 *  The same three-part test `attention.ts` applies: `(kind, sessionId, gateId)`,
 *  with a `settled` trigger carrying no gate. Kept local because
 *  `sameAttentionTrigger` is not exported from `lib/attention.ts`, and this
 *  module's rule is to add nothing to the ladder rather than to widen it. */
function sameTrigger(a: AttentionTrigger, b: AttentionTrigger): boolean {
  if (a.kind !== b.kind || a.sessionId !== b.sessionId) return false;
  return a.kind === "waiting" ? b.kind === "waiting" && a.gateId === b.gateId : b.kind === "settled";
}

/**
 * Did the transcript gain an ASSISTANT row between the two snapshots?
 *
 * PURE over two readings of one store, and a function of its own because it IS the
 * guard — the one place a wrong answer becomes a phone saying a session finished
 * when the send was refused.
 *
 * `undefined` on either side means "this renderer holds no such row", and the rule
 * for that is fail-closed: a session whose transcript is not loaded has no
 * evidence, so it does not notify. `messages[id]` is `undefined` for "not loaded"
 * and not for "empty" (ADR 0073), and the difference matters in exactly one
 * direction — guessing "empty" would let a rejected send through, because a
 * rejected send is indistinguishable from a session with no transcript yet.
 */
export function gainedAssistantReply(
  prev: SessionTranscriptEvidence | undefined,
  next: SessionTranscriptEvidence | undefined,
): boolean {
  if (prev === undefined || next === undefined) return false;
  if (prev.lastAt === undefined || next.lastAt === undefined) return false;
  if (!ASSISTANT_KINDS.includes(next.lastKind ?? "")) return false;
  return next.lastAt > prev.lastAt;
}

/** The `settled` candidates on a snapshot pair — `attention.ts`'s OWN predicate,
 *  re-imported rather than reimplemented.
 *
 *  A function of its own because it is the one line of this module that must not
 *  drift: the finished trigger is required to piggyback the ladder's predicate, and
 *  a local re-implementation of "inTurn fell, not stalled, stop reason end_turn"
 *  would be a second source of truth for it — the exact thing the whitelist exists
 *  to avoid having two of. The `waiting` half is filtered out because trigger 1
 *  below already visits every gate, in the same order. */
function settledCandidates(
  prev: AttentionSnapshot,
  next: AttentionSnapshot,
): AttentionTrigger[] {
  return attentionCandidates(prev, next).filter((c) => c.kind === "settled");
}

/** Does a `settled` candidate have EVIDENCE — i.e. is it one the guard lets
 *  through?
 *
 *  The session's own gates are checked first, because a session holding an open
 *  question has not finished: `attention.ts` ranks `waiting` above `settled` for
 *  the same reason, and this module must not disagree with the ladder about the
 *  world. */
function settledHasEvidence(sessionId: string, input: LeverNotifierInput): boolean {
  if ((input.snapshot.waitingIds[sessionId] ?? []).length > 0) return false;
  return gainedAssistantReply(
    input.prevTranscripts?.[sessionId],
    input.transcripts[sessionId],
  );
}

/**
 * The signals this pass owes lever.
 *
 * PURE: no IPC, no store, no clock. The hook owns the sending (it owns the one
 * failure path — a signal nobody asked for must never break the chat) and hands
 * this module the memory it must consult and the evidence it must read.
 */
export function leverNotifyDecisions(input: LeverNotifierInput): LeverNotifierDecisions {
  const { snapshot, prev, spent } = input;
  const settledTurnsSeen = new Set(input.settledTurns ?? []);
  const requests: LeverNotifyRequest[] = [];
  // The announced set GROWS by the triggers this pass announces, and each entry
  // mutes only its own pause. A NEW array, never a mutation of the one handed in.
  let announced: AttentionTrigger[] = [...spent];
  const alreadyOwed = (trigger: AttentionTrigger) => announced.some((s) => sameTrigger(s, trigger));

  // 1. QUESTION — every gate open on THIS snapshot and not open on the previous
  //    one. The transition is the trigger, so a gate that stays open across a
  //    hundred store writes announces ONCE; that is the "not per frame" half of the
  //    contract, and `spent` is the second half (a gate the ladder already alerted
  //    on does not announce again either).
  //
  //    Order is `candidateOrder` then each session's `waitingIds` array order —
  //    the SAME order `attentionCandidates` visits, so this module and the ladder
  //    cannot disagree about which gate arrived first.
  for (const id of snapshot.candidateOrder) {
    const open = snapshot.waitingIds[id] ?? [];
    if (open.length === 0) continue;
    const wasOpen = new Set(prev?.waitingIds[id] ?? []);
    for (const gateId of open) {
      if (wasOpen.has(gateId)) continue;
      const trigger: AttentionTrigger = { kind: "waiting", sessionId: id, gateId };
      if (alreadyOwed(trigger)) continue;
      requests.push({ kind: "question", sessionId: id });
      announced = [...announced, trigger];
    }
  }

  // 2. FINISHED — `attention.ts`'s `settled` candidate, plus the guard above. The
  //    candidate list is re-derived rather than read out of `attentionStep`'s
  //    effect: that effect is ONE command for the ladder (an `arm` that subsumes a
  //    `disarm`), it does not expose the list it decided on, and refactoring it to
  //    do so is out of this task's scope.
  //
  //    A `settled` candidate is only a PULSE — it exists on the single snapshot
  //    where `inTurn` fell — so the transition guard is already inside it, and what
  //    is left to decide here is EVIDENCE, not identity.
  if (prev !== null) {
    for (const trigger of settledCandidates(prev, snapshot)) {
      // ⚠ **NO `alreadyOwed` HERE, AND ITS ABSENCE IS THE FIX.** `alreadyOwed`
      // compares a `settled` trigger by (kind, sessionId) — the ladder's identity —
      // so it suppressed the SECOND turn of a session before any turn-level check
      // could run. The dedupe below is by TRANSCRIPT POSITION, which is the thing
      // that actually distinguishes two turns. `alreadyOwed` stays on the QUESTION
      // branch, where a gate's `gateId` IS its identity and the rule is right.
      if (!settledHasEvidence(trigger.sessionId, input)) continue;
      // ⚠ **A NOTIFICATION IS PER FINISHED TURN, AND THE LADDER'S DEDUPE IS NOT
      // PER TURN.** `sameTrigger` collapses a `settled` trigger to
      // (kind, sessionId), which is right for the ladder — its `spent` set answers
      // "has this session's PAUSE been announced", and a pause is a state — and
      // wrong here, because a person who runs two turns in one session and walks
      // away is owed two notifications. The turn's identity is the assistant row
      // the evidence guard just read: `lastAt` is monotonic per session, so a newer
      // row is a different turn.
      //
      // When either side has no position this pass cannot tell two turns apart, and
      // the rule falls back to the old session identity — fail-safe toward silence
      // rather than toward a duplicate, which is the direction `attention.ts` chose
      // for the same reason.
      const turnAt = input.transcripts[trigger.sessionId]?.lastAt;
      const turnKey =
        turnAt === undefined ? null : `${trigger.sessionId}@${turnAt}`;
      if (turnKey !== null) {
        if (settledTurnsSeen.has(turnKey)) continue;
      } else if (
        announced.some((t) => t.kind === "settled" && t.sessionId === trigger.sessionId)
      ) {
        continue;
      }
      requests.push({ kind: "finished", sessionId: trigger.sessionId });
      if (turnKey !== null) settledTurnsSeen.add(turnKey);
      announced = [...announced, trigger];
    }
  }

  return { requests, spent: announced, settledTurns: trimSettledTurns([...settledTurnsSeen]) };
}