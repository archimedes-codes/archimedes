import { useEffect, useMemo, useRef } from "react";
import { playAlertCue } from "../lib/alertSound";
import type { AppView } from "../lib/appView";
import {
  resolveViewedSessionId,
  shouldPlayBackgroundSound,
} from "../lib/backgroundSessionSound";
import {
  attentionActivityStep,
  attentionAlertText,
  attentionStep,
  type AttentionEffect,
  type AttentionLabelContext,
  type AttentionMemory,
  type AttentionSnapshot,
  type AttentionTrigger,
} from "../lib/attention";
import {
  leverNotifyDecisions,
  type LeverNotifierInput,
  type SessionTranscriptEvidence,
} from "../lib/leverNotifier";
import { attentionArm, attentionDisarm, leverNotify } from "../lib/tauri";
import type { Message } from "../lib/sessionTypes";
import { childGateKey, childGatesOf } from "./useChildGates";
import { useAppMode } from "../store/appMode";
import { useChat } from "../store/chat";
import { isInteractivePause, useInteractive } from "../store/interactive";
import { useOnboarding } from "../store/onboarding";
import { usePermissions } from "../store/permissions";
import { useScratchpad } from "../store/scratchpad";
import { useSessions } from "../store/sessions";
import { useSettings } from "../store/settings";
import { useSubagents } from "../store/subagents";
import { useRemoteTarget } from "../store/remoteTarget";

/**
 * The attention-alert shell (ADR 0038/0039) — the ONLY impure half of the
 * feature. Every rule (which pause is the candidate, what evidence an armed
 * countdown needs, when the renderer forgets a countdown, what the alert says)
 * lives in `lib/attention.ts`; this file only reads the stores, builds the
 * `AttentionSnapshot`, runs the step, and issues the two commands.
 *
 * The protocol is ONE-WAY — Rust never reports back — so the memory of "an
 * alert was asked for" lives here, in a ref: `armedExpiresAt` is how the
 * renderer retires its own countdown (rule R2) and `spent` is the one-shot that
 * makes an alert fire once per pause, with R4 forgetting it when the pause ends
 * so the NEXT pause alerts. A ref, never a module singleton: a second webview
 * must not inherit the first's memory.
 *
 * Two invariants the whole design rests on, both living in the pure rule and
 * both easy to break from here, so they are restated at the call site:
 *
 * 1. **Never re-arm on an unrelated store write.** A `settled` trigger is a
 *    one-snapshot pulse, so most passes over a live countdown have no candidate
 *    at all — and re-arming anyway would push Rust's deadline out on every
 *    token stream, so the alert would never arrive (and each write would pay an
 *    IPC for it). The pass that has nothing to say sends NOTHING.
 * 2. **Idle input costs zero IPC.** The activity handler asks the pure step
 *    first, and `attentionActivityStep` yields `none` when nothing is armed —
 *    so typing in a quiet window crosses no IPC at all (ADR 0039's whole reason
 *    for existing).
 *
 * A third invariant is a fact about the platform rather than the rule, and the
 * hook is the only place it can be honoured: **a reload runs no cleanup**, so
 * the FIRST thing any renderer does is disarm the countdown a previous one may
 * have left ringing. The unmount cleanup below covers real unmounts only.
 */

/** One failure path for every command: a notification that cannot be booked
 * must never break the chat, and must never reject unhandled either. */
const logFailure = (e: unknown) => console.error("attention alert failed:", e);

/** The delay used when the settings document has no value for it (a
 * pre-feature `settings.json` read through a stale frontend). Mirrors the
 * backend's `default_attention_delay_secs`. */
const DEFAULT_DELAY_SECS = 15;

/** The alert sound used when the settings document has no value for it (a
 * pre-feature `settings.json` read through a stale frontend). Mirrors the
 * backend's `default_attention_sound`. */
const DEFAULT_ALERT_SOUND = "alert";

/**
 * Issue ONE pass's command. The pass path is the ONLY one that can arm (the
 * activity path can only ever disarm or do nothing), and it arms at most once:
 * `attentionStep` returns a single effect, and `arm` subsumes `disarm` because
 * Rust holds one pending countdown that arming already replaces.
 */
function runPass(
  effect: AttentionEffect,
  delaySecs: number,
  sound: string,
  ctx: AttentionLabelContext,
): void {
  if (effect.type === "none") return;
  if (effect.type === "disarm") {
    void attentionDisarm().catch(logFailure);
    return;
  }
  const { title, body, click_token } = attentionAlertText(effect.trigger, ctx);
  // The delay and the sound travel with the arm and are then FORGOTTEN here:
  // Rust owns the clock, so a later settings change must neither re-time a
  // running countdown nor re-voice it — the pick for a countdown already
  // running stays the one it was armed with.
  // The token travels too and is likewise forgotten — Rust carries it through
  // the notification and hands it back on a body click, which is the only way
  // the renderer learns which Session the click named (ADR 0039: no renderer
  // state survives the countdown).
  void attentionArm(delaySecs, title, body, click_token, sound).catch(logFailure);
}

/**
 * The last row of a session's transcript, reduced to the two fields the false-finish
 * guard reads (`lib/leverNotifier.ts`'s `SessionTranscriptEvidence`).
 *
 * THE TAIL IS THE DERIVATION, not an approximation of one: `messages[id]` is
 * append-mostly — the reducer appends an agent row, mutates one in place on a
 * streamed chunk, and only a Retraction drops rows — so the last element's `at`
 * rises monotonically for the life of the array, and "did this session gain an
 * assistant row during this turn" is exactly "did its last `at` rise, and is the
 * new tail an assistant row".
 *
 * `undefined` for a session with NO key in the map is "not loaded", never "empty"
 * (ADR 0073), and the guard reads it fail-closed: no transcript in this renderer
 * means no evidence, so no signal. An EMPTY array is a loaded transcript with no
 * rows, which is evidence of nothing rather than of absence — it yields
 * `undefined` fields and the guard refuses it for the same reason.
 */
function transcriptEvidenceOf(messages: Message[] | undefined): SessionTranscriptEvidence {
  const last = messages?.[messages.length - 1];
  return { lastKind: last?.kind, lastAt: last?.at };
}

/** Every candidate session's transcript evidence, keyed by session id — ONE pass
 *  over the same map the snapshot's `candidateOrder` was built from, so the two
 *  cannot name different sessions. */
function transcriptEvidenceFor(
  messages: Record<string, Message[]>,
  candidateOrder: readonly string[],
): Record<string, SessionTranscriptEvidence> {
  const out: Record<string, SessionTranscriptEvidence> = {};
  for (const id of candidateOrder) out[id] = transcriptEvidenceOf(messages[id]);
  return out;
}

/**
 * The attention alert's arm/disarm shell. Returns nothing: it owns no state
 * the UI renders, only the ref the countdown's memory lives in.
 */
export function useAttentionAlert(view: AppView = "workspace"): void {
  const isRemoteTarget = useRemoteTarget((s) => s.activeTarget.kind === "remote");
  // Selectors return the STORE's own values — never a `?? {}` fallback inside a
  // selector, which would mint a fresh object per call and re-render forever
  // (the standing hazard `useSessionStatus.ts` documents). Defaults, where
  // needed, live outside the selector.
  const sessions = useSessions((s) => s.sessions);
  const inTurn = useSessions((s) => s.inTurn);
  const stopReasons = useSessions((s) => s.stopReasons);
  const stalledMap = useSessions((s) => s.stalled);
  const activeSessionId = useSessions((s) => s.activeSessionId);
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  const historySessions = useSessions((s) => s.historySessions);
  const appMode = useAppMode((s) => s.mode);
  const onboardingOpen = useOnboarding((s) => s.open);
  const scratchpadSessionsBySpace = useScratchpad((s) => s.sessionsBySpace);
  const chatAttachedSessionIds = useChat((s) => s.attachedSessionIds);
  const activeChatSessionId = useChat((s) => s.activeSessionId);
  const chatScratchpadOpen = useChat((s) => s.scratchpadOpen);
  const chatScratchpadSession = useChat((s) => s.scratchpadSession);
  // The lever notifier's ONE new read, and it is the false-finish guard's evidence
  // (`lib/leverNotifier.ts`'s header gives the whole argument): a `settled` pulse
  // notifies lever only if the session's transcript gained an assistant row, which
  // is the fact that separates a turn that REPLIED from a send that was refused.
  // Deliberately NOT folded into `snapshot` — the ladder's rule reads eight fields
  // and a ninth it does not read would put this feature's evidence inside a rule
  // it does not belong to. No STORE FIELD is added anywhere (the reason
  // `leverNotifier.ts` is a pure function rather than a module-level trigger).
  const messages = useSessions((s) => s.messages);
  const prompts = usePermissions((s) => s.prompts);
  const requests = useInteractive((s) => s.requests);
  const subagentEntries = useSubagents((s) => s.entries);
  const settings = useSettings((s) => s.settings);

  // The snapshot is assembled OUTSIDE every selector (a selector that built it
  // would mint a new object on every store write). The candidate ORDER is the
  // hook's job; the pure rule only ever reads that order, left to right.
  const snapshot = useMemo<AttentionSnapshot>(() => {
    const candidateOrder: string[] = [];
    const push = (id: string | null) => {
      if (id !== null && !candidateOrder.includes(id)) candidateOrder.push(id);
    };
    // Active session first, then live MAIN sessions in store order, then the
    // PARENT of every live `SubagentEntry` (`push` dedupes): the pause the user
    // is looking at outranks one they have scrolled away from. A child's gate is
    // answered in its parent's transcript, so it rides at the PARENT's rank —
    // child ids never enter this list. Registering the parent explicitly is not
    // redundant with "live main sessions": `historySessions` never enters
    // `candidateOrder`, and `attentionCandidates` visits ONLY the ids listed
    // there, so a parent registered by nothing would make every child of a
    // Session the user navigated away from — this feature's motivating case —
    // permanently unannounceable.
    push(activeSessionId);
    for (const s of sessions) push(s.sessionId);
    for (const s of Object.values(scratchpadSessionsBySpace)) push(s.sessionId);
    for (const id of chatAttachedSessionIds) push(id);
    if (chatScratchpadSession) push(chatScratchpadSession.sessionId);
    for (const entry of Object.values(subagentEntries)) push(entry.parentSessionId);

    const waitingIds: Record<string, string[]> = {};
    const gate = (id: string, gateId: string) => {
      (waitingIds[id] ??= []).push(gateId);
    };
    // `gateId` is OPAQUE to the pure rule (equality and membership only, see
    // `sameAttentionTrigger` / `pauseOver`), which is what lets a child's gate be
    // keyed to its parent with no change to `lib/attention.ts`.
    //
    // A CHILD's gate therefore carries the COMPOSITE id `childSessionId:requestId`
    // (`childGateKey`, the same string the React list keys use), never the bare
    // `requestId`. That is load-bearing: trigger identity is
    // `(kind, sessionId, gateId)` (`sameAttentionTrigger`, over
    // `AttentionTrigger`), and once the sessionId half is the shared PARENT, two
    // children answering to the same recurring gateway tool-call id (`call_0` —
    // `AttentionTrigger`'s own doc comment says ids recur per response) would
    // collapse into ONE trigger, and after the
    // first was announced `spent` would mute the survivor forever.
    //
    // A parent's OWN gate keeps its bare `requestId`, and the two shapes cannot
    // collide — but say the reason the right way round, because it is the ONLY
    // thing standing between this composite and someone "simplifying" it away.
    // It is NOT that a session id contains a `:` (it does not: `mint_session_id`
    // is `arch_<uuid v4>` in `src-tauri/src/agent/types.rs`, pinned by the
    // `mint_session_id_format` test in `src-tauri/src/agent/session/mod.rs`),
    // and it is NOT that a bare id has no `:` (it can: the sudo flow derives
    // `{toolCallId}:confirm` / `{toolCallId}:password` and emits THOSE as the
    // `requestId`, in the sudo prompt flow in
    // `src-tauri/src/agent/interactive/mod.rs`). The reason is the PREFIX: for a
    // parent's own gate id to be read as
    // a child's, that id would have to begin with a WHOLE minted child session id
    // (`arch_` + a UUID v4) followed by `:` — and a parent's ids are a provider-
    // minted tool-call id, optionally with a `:confirm` / `:password` suffix,
    // which never carries an `arch_<uuid>` prefix. That is the invariant to
    // preserve; do not restate it as "session ids contain colons".
    //
    // ORDER within one parent's array, i.e. the order its pauses are announced
    // in (ADR 0040's within-Session arrival rule). Filling this in a single pass
    // over `Object.entries(requests)` would use KEY-INSERTION order, so a child's
    // gate would land BEFORE the parent's own whenever the child's key was
    // inserted first — a silent inversion of that rule. Hence two passes:
    //
    // 1. every NON-child session's gates — `requests` to completion, THEN
    //    `prompts`, so a parent's own `ask` *and* its own Permission prompt both
    //    outrank any of its children's gates;
    // 2. the child gates after that, in `childGatesOf` order, grouped by parent.
    //    Deliberately re-using the ONE `childGatesOf` derivation rather than
    //    hand-rolling a second ordering over `Object.entries`: it keeps ONE
    //    definition of child arrival order, and it survives `dismissSession`
    //    DELETING a session's key (`store/interactive.ts`), which a
    //    key-order sort would read as "arrived last" and flip a sibling's rank
    //    on.
    //
    // Across two children of one parent the rank is therefore
    // `(childStartedAt, request arrival)` — e.g. child A asks t1, child B asks t2,
    // A asks t3 gives `A:t1, B:t2, A:t3`. The stores hold no cross-child arrival
    // stamp, so that IS the defined rule, not an approximation of the true
    // wall-clock interleave.
    //
    // The `method` filter is `isInteractivePause` — the ONE predicate the whole
    // cue family shares (`childGatesOf`, `sessionStatusOf`, and
    // `useHasPendingRequest` read the same function) — kept even though the union
    // has only its three members: a future method that is not a pause on the user
    // must not start announcing itself. No `?? {}` on the maps: they are the
    // stores' own, always present.
    const isChild = (id: string) => subagentEntries[id] !== undefined;
    for (const [id, list] of Object.entries(requests)) {
      if (isChild(id)) continue;
      for (const r of list) {
        if (isInteractivePause(r.method)) gate(id, r.requestId);
      }
    }
    for (const [id, list] of Object.entries(prompts)) {
      if (isChild(id)) continue;
      for (const p of list) gate(id, p.requestId);
    }
    for (const g of childGatesOf(subagentEntries, requests, prompts, null)) {
      gate(g.parentSessionId, childGateKey(g));
    }

    // The stalled map's values ARE optional (`handleSessionClosed` clears the
    // flag by setting `undefined` rather than deleting the key), hence `!!`.
    const stalled: Record<string, boolean> = {};
    for (const [id, info] of Object.entries(stalledMap)) {
      stalled[id] = !!info;
    }

    // Three accepted consequences of speaking of a child's gate as its parent's,
    // all falling out of R3's evidence arms in `attentionStep` now reading the
    // PARENT's flags for a child trigger (the `next.stalled[id]` and
    // `!next.candidateOrder.includes(id)` clauses):
    //
    // - A STALLED parent disarms (and R5 immediately re-arms) a still-open child
    //   countdown — and NOT once. `attentionStep` is stateless per pass and R3's
    //   stall clause has no latch, so while `stalled[parent]` stays true (Rust
    //   clears it only on a resume or a close) EVERY pass whose deps changed
    //   re-arms the same trigger with a fresh `armedExpiresAt = now + delay`, and
    //   Rust restarts its clock on every `arm`. The consequence is therefore
    //   STARVATION, not one lost second: the alert that would tell the user about
    //   a child parked on an `ask` while its parent's Worker crashed
    //   (`handle_crash` marks the parent stalled and runs the pending-modal cleanup
    //   for the crashed session alone — `handle_crash` → `cleanup_pending_modals` in
    //   `src-tauri/src/agent/session/router.rs`;
    //   a child's gates are NOT closed by its parent's crash) can be pushed back
    //   indefinitely by unrelated churn in other Sessions, and fires only after
    //   `delaySecs` of total dependency quiet. Accepted, and pinned by
    //   `re-times the SAME child countdown on EVERY pass …`; the mechanism
    //   predates this branch (it is R3's kind-agnostic stall clause, whose cost
    //   `attentionStep` documents for a Session's OWN gate) — what the
    //   re-key did is extend its blast radius to every child gate.
    // - Because the gate is keyed to the PARENT, a child's OWN `stalled` flag no
    //   longer reaches its gate's evidence at all (R3 reads the parent's) — and the
    //   Rust crash cleanup the reader would reach for as the backstop does NOT fire
    //   for a Subagent session. `cleanup_pending_modals` opens
    //   `live.get(session_id) else { return }` and the ONLY insert into `live` is on
    //   the main-session start/resume path (`establish_worker_session` in
    //   `src-tauri/src/agent/session/mod.rs`), so a child has no `live` entry; and
    //   `route_event` tracks a child's relayed modal ids under the DELIVERY id — the
    //   PARENT (the pump's `delivery_id` in `src-tauri/src/agent/worker/manager.rs`) —
    //   so a close frame that IS emitted carries `sessionId = parent` and lands in
    //   `App.tsx`'s `interactive-request-close` listener as
    //   `removeRequest(parent, <the child's request id>)`, which changes nothing on
    //   the child's slice. That mis-keying is a known upstream defect with a
    //   follow-up outstanding (ADR 0040's amendment records it). So a CRASHED
    //   CHILD's open `ask` / Permission prompt is NOT auto-closed today: the card
    //   stays on screen. The DELEGATION still resolves — on the Worker's own exit
    //   for a crash — but for a child parked on an unanswered gate NOTHING
    //   resolves it on a clock since ADR 0055: the child holds its
    //   `tool_call_id` open, so it is an **Active Subagent** and
    //   `DEFAULT_SUBAGENT_DEAD_BOUND` (`src-tauri/src/agent/worker/manager.rs`)
    //   never runs while a tool call is outstanding. No close frame reaches the
    //   gate either way (the teardown's child-keyed
    //   `interactive-request-close` is the exception that does). The only Rust close frame that DOES reach a
    //   child's slice is `SudoPromptCleanup`'s
    //   (`src-tauri/src/agent/interactive/sudo_exec.rs`) — and only for a DROPPED
    //   sudo flow (a cancel), and only for `confirm` / `password`. What the JS side
    //   guarantees is therefore narrower than it looks, and it is the whole
    //   guarantee: the countdown is disarmed ONLY when the gate leaves
    //   `waitingIds[parent]` (R3's MEMBERSHIP arm — `App.tsx`'s
    //   `interactive-request-close` listener calling `removeRequest`, or an answer).
    //   Pinned by
    //   `only the gate leaving waitingIds disarms it — the CHILD's own stall disarms
    //   nothing`, which MANUFACTURES that removal: it pins the Client's reaction to
    //   the gate going away, not a promise that Rust emits the frame.
    // - A child whose `SubagentEntry` disappears stops being announced — and that
    //   is UNCHANGED behaviour, only a moved mechanism: the snapshot then no
    //   longer recognises the id as a child, so the gate keys back to
    //   `waitingIds[childId]`, and `childId` is absent from `candidateOrder` both
    //   before this change (it was pushed from `subagentEntries`, which just lost
    //   the key) and after (only parents of LIVE entries are pushed). So
    //   `attentionCandidates` never visits it and R3's membership arm disarms
    //   either way. Note the asymmetry with `childGatesOf`, which DROPS
    //   the same gate: a card needs a parent transcript to sit in, whereas the
    //   alert can still name an owner it cannot resolve.
    //
    // And one inherited hole, pre-existing in shape: `deleteSession`
    // (`store/sessions.ts`) drops the parent from every session list but
    // clears neither its children's entries nor their gates, so a parent pushed
    // into `candidateOrder` above can still arm `"A session needs your answer"`
    // for a deleted Session. The child-keyed shape armed `"A session"` too;
    // accepted.
    const settledWatch: string[] = [];
    const pushSettled = (id: string) => {
      if (!settledWatch.includes(id)) settledWatch.push(id);
    };
    for (const s of sessions) pushSettled(s.sessionId);
    for (const s of Object.values(scratchpadSessionsBySpace)) {
      pushSettled(s.sessionId);
    }
    for (const id of chatAttachedSessionIds) pushSettled(id);
    if (chatScratchpadSession) pushSettled(chatScratchpadSession.sessionId);

    return {
      candidateOrder,
      // Live main / scratchpad / chat sessions ONLY (a subagent finishing is
      // not the user's pause — its parent is still in turn). ALSO the liveness
      // test for a settled trigger: a PAUSED session leaves this list, and its
      // "finished" alert goes with it.
      settledWatch,
      inTurn,
      stopReasons,
      // A key appears only when it has at least one gate (never an empty array).
      waitingIds,
      stalled,
    };
  }, [
    sessions,
    scratchpadSessionsBySpace,
    chatAttachedSessionIds,
    chatScratchpadSession,
    inTurn,
    stopReasons,
    stalledMap,
    activeSessionId,
    subagentEntries,
    prompts,
    requests,
  ]);

  // `=== true` is the fail-safe FORM: an absent or `undefined` field means OFF,
  // the same direction as the `#`-mention gate's `?? false` in `ChatStream`. It
  // also makes `settings === null` (still loading) mean disabled with NO
  // buffering: live Sessions do not survive a restart, so a settled pulse can
  // only follow a user send — far later than boot — hence no reachable pulse is
  // lost while the document is in flight.
  const enabled = !isRemoteTarget && settings?.attentionAlertsEnabled === true;
  const delaySecs = settings?.attentionAlertDelaySecs ?? DEFAULT_DELAY_SECS;
  const sound = settings?.attentionAlertSound ?? DEFAULT_ALERT_SOUND;

  const prevRef = useRef<AttentionSnapshot | null>(null);
  const memoryRef = useRef<AttentionMemory>({
    armed: null,
    armedExpiresAt: null,
    spent: [],
  });
  // The lever notifier's memory. ONE ref pair, and it is the LADDER'S memory being
  // consulted rather than a second one: `leverNotifierDecisions` returns the
  // `spent` set it owes after announcing, and this ref becomes that — so the two
  // features cannot drift into disagreeing about which pause was already announced
  // (the plan's rule: do not add a second `spent` set alongside the ladder's).
  const leverSpentRef = useRef<AttentionTrigger[]>([]);
  // The notifier's OWN memory beside the ladder's: which `session@transcript` turns
  // have already been announced as finished. It cannot live inside `spent` — the
  // ladder's `AttentionTrigger` shape carries no turn position — and the two are
  // deliberately separate memories answering different questions ("has this PAUSE
  // been announced" vs "has this TURN been announced").
  const leverSettledTurnsRef = useRef<string[]>([]);
  // The transcript evidence that belongs to `prevRef.current`, so the guard's pair
  // is the pair `attentionCandidates` was handed. Written beside the snapshot in
  // the pass effect below, which is the only place both exist at once.
  const prevEvidenceRef = useRef<Record<string, SessionTranscriptEvidence> | undefined>(undefined);

  // Boot: cancel whatever the previous renderer left counting. A page reload
  // runs NO React cleanup (ADR 0039 says so outright) — so the disarm in the
  // listener effect's cleanup below CANNOT cover one. Reload with a countdown
  // armed and the Supervisor keeps counting, fires up to `delaySecs` later with
  // text describing a Session the new renderer knows nothing about, and cannot
  // be stopped from here: this ref starts `armed: null`, so
  // `attentionActivityStep` yields `none` and the user's own typing sends
  // nothing. Their deliberate input is powerless against it; only this call can
  // reach the orphan.
  //
  // DECLARATION ORDER IS THE ORDERING MECHANISM. React runs a component's
  // effects in declaration order on mount, so sitting ABOVE the pass effect is
  // what guarantees boot is disarm-then-arm. Declared below it, this would
  // cancel the countdown the pass effect had just booked for a gate that was
  // already open — and the memory would still claim it is armed, which R5
  // respects by never re-arming it, so the alert would be silently dead. Moving
  // this effect is therefore not a style change: BOTH mount tests fail the moment
  // it is declared below the pass effect (transcript `arm, disarm`, and the last
  // thing Rust hears under StrictMode is a disarm).
  //
  // Unconditional, and free: `attention_disarm` is a `take()` on Rust's single
  // slot, so booting with nothing counting costs one no-op IPC. And `armed` is
  // `null` here by construction (a fresh ref), so this can never cancel this
  // renderer's own countdown — the only thing it can hit is an orphan's.
  useEffect(() => {
    if (isRemoteTarget) {
      memoryRef.current = { armed: null, armedExpiresAt: null, spent: [] };
      prevRef.current = null;
      prevEvidenceRef.current = undefined;
      leverSpentRef.current = [];
      leverSettledTurnsRef.current = [];
    }
    void attentionDisarm().catch(logFailure);
  }, [isRemoteTarget]);

  useEffect(() => {
    if (isRemoteTarget) return;
    const { effect, memory } = attentionStep(
      memoryRef.current,
      prevRef.current,
      snapshot,
      {
        enabled,
        // Monotonic, never `Date.now()`: a wall-clock step (suspend/resume, NTP
        // correction) would retire the memory while Rust's monotonic countdown
        // is still live, and an armed countdown could then no longer be
        // disarmed by activity. `performance.now()` exists in both the webview
        // and jsdom, so the tests need no shim.
        now: performance.now(),
        delaySecs,
      },
    );
    // ⚠ `prevRef` is NOT written here any more — it is written once, beside
    // `prevEvidenceRef`, DOWN IN THE LEVER BLOCK below. The ladder reads it through
    // `attentionStep` above (so it is still the previous pass's snapshot at this
    // point), and the two refs must move together or the false-finish guard would
    // compare this pass's tail against this pass's own tail. Moving the write back
    // up here would leave `prevTranscripts` one pass behind `prev` and silently
    // widen the guard.
    memoryRef.current = memory;

    // The label names the state the decision was made on, so it is read from
    // THIS render's selectors — the same ones the snapshot was built from. A
    // selected value can never be stale here: any write to it re-renders this
    // component, so the render whose deps changed (and whose effect therefore
    // runs) holds the current one — and a write that changes NO dep issues no
    // command at all, so a never-re-run closure can never speak.
    //
    // `SubagentEntry.parentSessionId` is the ONLY parent source (`useSubagents`
    // is its sole holder), so a gate whose parent is absent from
    // `sessions`/`historySessions` labels `"A session"` — accepted, no second
    // parent map.
    //
    // THIS MAP IS NOW A NO-OP FOR A CHILD'S GATE, AND MUST STAY. The snapshot
    // re-keys a child's gate to its PARENT, so `trigger.sessionId` already holds
    // the parent id: the `ctx.parents[trigger.sessionId]` lookup in
    // `attentionAlertText` MISSES and falls through to the id itself — which is
    // already the parent, so the
    // body still names it. Do NOT "clean up" this map: the interface still
    // requires the field, `lib/attention.test.ts` still exercises the child-id
    // path directly, and the fall-through is what keeps the alert naming the
    // parent (pinned by `arms for a subagent's gate …, naming the PARENT`).
    const parents: Record<string, string> = {};
    for (const [id, entry] of Object.entries(subagentEntries)) {
      parents[id] = entry.parentSessionId;
    }
    runPass(effect, delaySecs, sound, {
      sessions: [...sessions, ...historySessions],
      parents,
    });

    // THE LEVER SIGNALS (card #115, plan D6), decided HERE and sent below.
    //
    // The decision is the pure function in `lib/leverNotifier.ts`; this is the
    // impure half — the snapshot pair, the transcript evidence, the dedupe memory
    // and the send. It sits INSIDE the pass effect rather than beside it for the
    // reason that module's header gives: the snapshot and the dedupe memory both
    // live here, and `attentionStep` does not expose the candidate list it decided
    // on, so a free-standing trigger would have to re-derive all three.
    //
    // NOT gated on `enabled`. That flag gates the COUNTDOWN (ADR 0038's
    // one-alert-at-a-time on this desktop), not a signal to the user's other
    // devices, and the lever path gets its own switch when the settings task lands
    // it. Gating on the wrong flag would silently mute one channel because of
    // another's.
    const evidence = transcriptEvidenceFor(messages, snapshot.candidateOrder);
    const decisions = leverNotifyDecisions({
      snapshot,
      prev: prevRef.current,
      prevTranscripts: prevEvidenceRef.current,
      transcripts: evidence,
      spent: leverSpentRef.current,
      settledTurns: leverSettledTurnsRef.current,
    } satisfies LeverNotifierInput);
    // The memory is written BEFORE the send: a signal that is in flight is a signal
    // already announced, and awaiting first would let a second store write in
    // between decide it twice.
    leverSpentRef.current = decisions.spent;
    leverSettledTurnsRef.current = decisions.settledTurns;
    // The evidence pair for the NEXT pass: `prevRef` and this are written together
    // so the guard always compares the pair the ladder compared.
    prevRef.current = snapshot;
    prevEvidenceRef.current = evidence;
    for (const { kind, sessionId } of decisions.requests) {
      // A rejection is logged and swallowed, exactly as an attention alert that
      // cannot be booked is (`logFailure` above): a signal nobody asked for must
      // never break the chat. It is NOT retried — lever's delivery is
      // at-least-once and a client cannot dedupe, so a retry here would be a second
      // mail for one signal.
      void leverNotify(kind, sessionId).catch((e: unknown) =>
        console.error(`lever notify (${kind}) failed:`, e),
      );
    }

    // Immediate in-app sound cue for any inactive Space / tab / Session while
    // the window is focused (when unfocused, the delayed OS notification path
    // above handles the sound so we do not double-play).
    const viewedSessionId = resolveViewedSessionId({
      appMode,
      view,
      onboardingOpen,
      activeSessionId,
      activeSpacePath,
      scratchpadSessionsBySpace,
      chatScratchpadOpen,
      chatScratchpadSessionId: chatScratchpadSession?.sessionId ?? null,
      activeChatSessionId,
    });
    if (
      shouldPlayBackgroundSound({
        enabled,
        windowFocused: typeof document !== "undefined" && document.hasFocus(),
        viewedSessionId,
        events: decisions.requests,
      })
    ) {
      playAlertCue(sound);
    }

    // The dep array is EXACTLY the four values the rule reads (the enabled flag,
    // the delay and the sound, on top of the snapshot). The label's
    // sources are deliberately absent: an effect always runs with the closure of
    // the render whose deps changed, and any write to `sessions` / `historySessions`
    // / `entries` re-renders this component anyway (all three are selected), so
    // the label is never stale — while adding them would run an extra pass for a
    // value no rule reads (e.g. a re-titled stored session).
    //
    // `messages` is NOT added either, and that is the same argument applied to the
    // lever evidence: every write to it re-renders this component (it is selected),
    // so the closure the effect runs with is never stale, and adding it would run
    // an extra pass for a value the LADDER's rule does not read. The guard reads it
    // only on a pass the ladder already owed.
  }, [snapshot, enabled, delaySecs, sound, isRemoteTarget]);

  useEffect(() => {
    const onActivity = (event: Event) => {
      // `event.target` is `window` for a window-dispatched event and `Window`
      // has no `closest` — an optional chain on the target alone would throw.
      const el = event.target instanceof Element ? event.target : null;
      // The window's own controls are NOT attention: "run finishes → click
      // Minimize → walk away" is this feature's main use case (ADR 0038).
      if (el?.closest("[data-window-control]")) return;
      const { effect, memory } = attentionActivityStep(memoryRef.current);
      memoryRef.current = memory;
      // `attentionActivityStep` can only ever yield `disarm` or `none` — it can
      // never arm — so this handler needs no settings values and holds no ref to
      // them, and an idle window sends nothing.
      if (effect.type === "disarm") void attentionDisarm().catch(logFailure);
    };
    const capture = { capture: true } as const;
    // CAPTURE is load-bearing: `ChatStream` owns a window `keydown` handler and
    // Radix dialogs stop propagation, so a bubbling listener would miss activity
    // inside a modal — exactly where a Permission prompt sits.
    window.addEventListener("keydown", onActivity, capture);
    window.addEventListener("pointerdown", onActivity, capture);
    window.addEventListener("wheel", onActivity, {
      capture: true,
      passive: true,
    });
    return () => {
      window.removeEventListener("keydown", onActivity, capture);
      window.removeEventListener("pointerdown", onActivity, capture);
      window.removeEventListener("wheel", onActivity, capture);
      // A REAL UNMOUNT (the component going away inside a live page) is what
      // this covers, and nothing more: a webview reload runs no cleanup at all,
      // which is exactly why the mount effect above disarms unconditionally.
      //
      // StrictMode's double-invoked mount/unmount does not make this unsafe, and
      // the reason is a fact about boot rather than a guarantee of this code: a
      // real boot has NO live Sessions (they do not survive a restart), so there
      // is no pulse and no gate for this to disarm. The honest claim is that
      // narrow — it is NOT true that nothing can be armed here. With a gate
      // already open (Fast Refresh, or StrictMode over a Session holding a
      // question) the sequence is DISARM, ARM, DISARM, DISARM, ARM: this cleanup
      // does disarm a live countdown and the re-mount re-arms from the same
      // evidence, so the end state is ARMED — the intended one — and the
      // transient disarms cost redundant IPC, not a lost alert.
      if (memoryRef.current.armed !== null) {
        memoryRef.current = { ...memoryRef.current, armed: null, armedExpiresAt: null };
        void attentionDisarm().catch(logFailure);
      }
    };
  }, []);
}
