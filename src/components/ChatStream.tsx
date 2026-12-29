import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
// The dispatch-path imports (`sendPrompt`, `compactSession`, `type StopReason`,
// `describeIpcError`, `parseComposerCommand`, `expandMentions`,
// `agentSupportsImages`, `draftIsMarkerOnly`, `readAttachmentAsBase64`,
// `releaseAttachment`, `type ImageRef`, `useQueuedPrompts`) moved with their ONLY
// consumers into `hooks/useChatPromptDispatch` / `hooks/usePromptQueueFlusher`
// (issue #135 §2). `cancelSession` stays: the Esc effect below is its consumer.
import { cancelSession, getBoard } from "../lib/tauri";
import { describeIpcError } from "../lib/ipcError";
import type { UserMessage } from "../lib/transcriptRewind";
import { rewindTranscriptToUserMessage } from "../store/transcriptRewind";
import {
  dirPartOfOutsideQuery,
  isOutsideSpaceQuery,
} from "../lib/skills";
import {
  hasSendableAttachments,
  isImageAttachment,
} from "../lib/fileAttachments";
import { groupConsecutiveFileWrites } from "../lib/toolGroups";
import { useSessions } from "../store/sessions";
import { useTasks } from "../store/tasks";
import { useQueuedPrompts } from "../store/queuedPrompts";
import { usePermissions, type PermissionPromptData } from "../store/permissions";
import type { Message } from "../lib/sessionTypes";
import { useInteractive } from "../store/interactive";
import { useSettings } from "../store/settings";
import { useHasPendingRequest } from "../hooks/useHasPendingRequest";
import { useSessionIdleEdge } from "../hooks/useSessionIdleEdge";
import { useChatSessionDerivations } from "../hooks/useChatSessionDerivations";
import { useChatAttachments } from "../hooks/useChatAttachments";
import { useChatPromptDispatch } from "../hooks/useChatPromptDispatch";
import { usePromptQueueFlusher } from "../hooks/usePromptQueueFlusher";
import { useActiveSpaceCwd } from "../hooks/useActiveSpaceCwd";
import { useChildGates } from "../hooks/useChildGates";
import { useSpinQuip } from "../hooks/useSpinQuip";
import { useSpinnerStyle } from "../hooks/useSpinnerStyle";
import {
  useMentionCatalogs,
  useCompletionDir,
  flattenBoard,
} from "../hooks/useMentionCatalogs";
import { useMentionPicker, type MentionPickerState } from "../hooks/useMentionPicker";
import { useAutoGrowComposer } from "../hooks/useAutoGrowComposer";
import { useScopedDraft } from "../store/drafts";
import { sentPromptsOf } from "../hooks/usePromptHistory";
import { useWindowDropBackstop } from "../hooks/useWindowDropBackstop";
import {
  getAttentionFocusRequest,
  subscribeAttentionFocus,
} from "../lib/attentionFocusSignal";
import SessionStalledBanner from "./SessionStalledBanner";
import MessageList from "./chat/MessageList";
import ComposerRow from "./chat/ComposerRow";
import { WorkingIndicator } from "./chat/WorkingIndicator";
import AsciiPlasma from "./chat/AsciiPlasma";
import ComposerModals from "./chat/ComposerModals";
import QueueRows from "./chat/QueueRows";
import { IpcErrorLine } from "./IpcErrorLine";

// `SendTextImages` (the reconciled attachment payload `sendText` takes) moved to
// `hooks/useChatPromptDispatch` with `sendText` itself (issue #135 §2) — `grep -rn
// "SendTextImages" src/` showed `ChatStream.tsx` as its only importer, so the move
// breaks nothing, and `usePromptQueueFlusher` now types its `sendText` argument
// with it from there.

const EMPTY_MESSAGES: Message[] = [];
const EMPTY_PROMPTS: PermissionPromptData[] = [];

export default function ChatStream() {
  const activeSessionId = useSessions((s) => s.activeSessionId);
  // Selectors must return stable references (no fresh `[]` fallbacks inside
  // the selector) or Zustand re-renders forever.
  const messages =
    useSessions((s) =>
      s.activeSessionId ? s.messages[s.activeSessionId] : undefined,
    ) ?? EMPTY_MESSAGES;
  const inTurn = useSessions((s) => (s.activeSessionId ? !!s.inTurn[s.activeSessionId] : false));
  const stopReason = useSessions((s) => (s.activeSessionId ? s.stopReasons[s.activeSessionId] : undefined));
  const prompts =
    usePermissions((s) =>
      activeSessionId ? s.prompts[activeSessionId] : undefined,
    ) ?? EMPTY_PROMPTS;
  // The session-state and capability derivations (issue #135 §3) — the ask /
  // confirm / password split, the anchored-vs-stacked partition, live /
  // history-only / resumable, the composer's send gate, the image capability,
  // the current turn's diffs, the composer-lock chain (`workingOrInTurn` /
  // `composerLocked`) and the history-pagination slice (`loadOlder` / `hasMore`
  // / `loadingMore` / `generation`). The pure logic lives in
  // `lib/chatSessionDerivations.ts`; this is a HOOK (it reads the stores), so it
  // sits in this UNCONDITIONAL block — a hook below the `!activeSessionId` early
  // return is a conditional hook call and white-screens the app with
  // "Rendered more hooks than during the previous render". `workingOrInTurn` is
  // therefore IN SCOPE for `useSpinQuip` below (the call order the extraction
  // depends on) and `composerLocked` for the two argument sites that take it.
  const {
    askRequests,
    confirmRequests,
    passwordRequests,
    stackedAskRequests,
    isLive,
    canResume,
    composerEnabled,
    turnDiffs,
    imageCapable,
    workingOrInTurn,
    composerLocked,
    loadOlder,
    hasMore,
    loadingMore,
    generation,
    isLoadingHistory,
  } = useChatSessionDerivations();
  // The five store actions the dispatch path used to pull here (`addUserMessage`,
  // `addSystemLine`, `beginTurn`, `turnCompleted`, `resumeSession`) moved with
  // `sendText` / `send` / `flushHead` / `resume` into `useChatPromptDispatch` and
  // `usePromptQueueFlusher` (issue #135 §2) — each hook pulls its own selectors,
  // and `noUnusedLocals` is what proves no consumer was left behind here.

  // The interactive agent state for the active session (both JSX props read
  // it). The `workingOrInTurn` derivation that used to sit under this selector
  // moved to `useChatSessionDerivations` / `lib/chatSessionDerivations.ts`
  // (issue #135 §3 final) — comment and all, including the rule that a STALE
  // `idle`/`working` from the previous turn must not unlock the composer or
  // hide the working indicator, because the store does not reset `agentState`
  // on `turnCompleted` and `inTurn` is the ground truth for an in-flight turn.
  const agentState = useInteractive((s) =>
    activeSessionId ? s.agentState[activeSessionId] : undefined,
  );
  // The active session's in-flight compaction reason (ADR 0045) — the
  // `compaction_update` frame the harness emits around a compaction. The
  // COMPOSER LOCK it feeds moved to the derivation hook (issue #135 §3 final);
  // `compacting` stays selected here because the Esc effect below needs it and
  // `ComposerRow` renders the indicator. An idle compaction (the `/compact`
  // command) emits no `turn_start` / `agent_settled`, so `inTurn` stays false and
  // `agentState` stays idle. (A compaction also leaves a card in the transcript —
  // ADR 0077 — but that is durable history, not a live busy flag: it settles and
  // never unlocks anything.) Indexed on `s.activeSessionId` INSIDE the selector
  // (the outer `activeSessionId` is `string | null`, which TS2538 rejects as an
  // index).
  const compacting = useSessions((s) =>
    s.activeSessionId ? s.compacting[s.activeSessionId] : undefined,
  );
  // The working-indicator spinner style (the settings' `spinnerStyle` — a
  // `braille-loader` variant name or `"random"`): resolved below through
  // `useSpinnerStyle(configuredSpinnerStyle, quip)` so `"random"` rotates in
  // lockstep with the thinking quip.
  const configuredSpinnerStyle = useSettings(
    (s) => s.settings?.spinnerStyle ?? null,
  );
  // The empty-session film's setting (`emptyStateAnimation`): `"off"` /
  // `"static"` / `"animated"`, with `null` meaning the app default
  // (`"animated"`) — `EmptyStateFilm` resolves that, so the raw value is what
  // travels. Read HERE rather than inside `MessageList` for the same reason
  // `spinnerStyle` is: the transcript component subscribes to no store, so the
  // film (and the scene chunk behind it) is only ever constructed by a caller
  // that actually asked for it. `?? null` — not `?? "off"`: an unloaded settings
  // document must not be reported as an explicit "the user turned it off".
  const emptyStateAnimation = useSettings(
    (s) => s.settings?.emptyStateAnimation ?? null,
  );
  // The Attention-alert click's "focus this transcript" request, read from the
  // shared module with the same two-arg `useSyncExternalStore` shape `App` uses
  // for the Open Space dialog flag. READ HERE and threaded down as a prop
  // because `MessageList` is props-only and subscribes to nothing — it cannot
  // see the signal for itself.
  //
  // In the UNCONDITIONAL block, before the `!activeSessionId` early return
  // below: every hook in this component is there (a hook after the return makes
  // the hook count depend on whether a Session is open, which React rejects),
  // and `getAttentionFocusRequest` returns the SAME `null` reference while
  // nothing is pending, so an idle app never re-renders from it.
  const attentionFocusRequest = useSyncExternalStore(
    subscribeAttentionFocus,
    getAttentionFocusRequest,
  );
  /**
   * (ADR 0031's follow-up) The `#` MCP mention's SETTING is gone for good: the
   * glyph's second owner (Task 4) is the Space's cards, which are not a gated
   * catalog — every card in the active Space is nameable, so there is nothing for
   * a toggle to switch off.
   */
  // The composer lock (`composerLocked`) moved to `useChatSessionDerivations` /
  // `lib/chatSessionDerivations.composerLockDerivations` (issue #135 §3 final) —
  // the whole chain and its load-bearing comment (the one-turn-at-a-time
  // harness, the REJECTED-not-queued prompt, the always-editable TEXTAREA, the
  // `blocked`-without-a-turn term and the compaction term) travel with it. The
  // destructured name above feeds `useSpinQuip`, the `useChatPromptDispatch`
  // argument, `useSessionIdleEdge`'s `busy` and the two `ComposerRow` props.
  // Called UNCONDITIONALLY at the top of the component body (the hook
  // contains `useState`/`useEffect` — invoking it inside the `working`
  // branch would be a conditional hook call and crash React when the
  // state flips).
  const quip = useSpinQuip(workingOrInTurn);
  const spinnerStyle = useSpinnerStyle(configuredSpinnerStyle, quip);
  // Memoize the grouped transcript units and start-reached callback in the
  // unconditional hook block so typing in the composer or rotating quips never
  // forces `MessageList` / `Virtuoso` to re-derive keys and reconcile rows.
  const units = useMemo(() => groupConsecutiveFileWrites(messages), [messages]);
  const handleStartReached = useCallback(() => {
    if (activeSessionId) void loadOlder(activeSessionId);
  }, [activeSessionId, loadOlder]);
  // The session's config options, its context usage and the derived percentage /
  // ramp used to be computed HERE and threaded down as props, because the
  // composer's bottom row hosted the model / thinking selectors and the context
  // bar. That row is gone: the three lines live at the bottom of the side pane
  // (`SessionConfigBlock.tsx`), which runs the SHARED derivations
  // (`lib/sessionConfig.ts`) inside its own selectors. `isLive` comes from
  // `useChatSessionDerivations` (above) — the composer still needs it for the
  // auto-resume path.

  // Whether the user owes an answer — the ACTIVE session's own prompts/pauses,
  // or ANY child's gate anywhere in the app — and here it drives the "Send a
  // prompt to start" hint's suppression (see `hasPendingRequest` below). It used
  // to be the SAME hook the chrome bar's pane toggles read for their
  // `bg-warning` dots; those dots died with the collapsible panes (ADR 0094) and
  // their host with ADR 0095, so this hook's remaining consumers are here and in
  // `NewTaskDialog`. The cue in the transcript therefore cannot drift from the
  // data it reads (one derivation, no second renderer to disagree with it).
  // The subagent half is app-wide ON PURPOSE: every NON-active parent's gates
  // are on screen in the `SubagentModals` overlay, so the cue means "you owe
  // something, somewhere" and never lies. Which Session owes it is the inline
  // card's and the parent row's status' business, not this dot's, and an
  // unrendered gate would strand the child INDEFINITELY anyway (ADR 0055: a
  // child parked on a gate is an Active Subagent and no clock bounds it)
  // — so counting wide is both honest and safe. Called UNCONDITIONALLY,
  // BEFORE the `!activeSessionId` early return below: it reads stores via
  // `useSyncExternalStore` (zustand), so
  // calling it only on the full-frame path would change the hook count when the
  // active session appears/disappears and crash React ("Rendered more hooks than
  // during the previous render" → white page). Pinned by the ChatStream test that
  // goes no-session → active-session WITH a pending child gate.
  const hasPendingRequest = useHasPendingRequest();
  // The gates this Session's CHILDREN are holding on the user (the inline half
  // of the render-site partition): they render INLINE at the bottom of THIS
  // transcript, because the parent — the session on screen — is who the child
  // is waiting for. `SubagentModals`
  // renders the complementary half (a child whose parent is NOT active, plus
  // every child's `confirm`/`password` `Dialog`s), so exactly one site draws
  // any one gate. Called UNCONDITIONALLY, BEFORE the `!activeSessionId` early
  // return, for the same reason as the hook above: it reads three stores via
  // `useSyncExternalStore`, so a hook count that depends on the active session
  // crashing React when one appears. `null` → `[]` (no session, no transcript).
  const childGates = useChildGates(activeSessionId);

  const [draft, setDraft] = useScopedDraft(
    activeSessionId ? `session:${activeSessionId}` : null,
  );
  const promptHistory = useMemo(() => sentPromptsOf(messages), [messages]);
  const [error, setError] = useState<string | null>(null);
  const [rewinding, setRewinding] = useState(false);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  // The `<task>` block a rewind held back from the composer on Edit (Greptile
  // #255 P1: edit drops task details). The composer shows only the prose, so the
  // block lives here and `send()` re-attaches it when the edited prompt is
  // submitted. Keyed by session so a switch can never attach one session's block
  // to another session's prompt; cleared by the session-switch effect below.
  const pendingTaskBlockRef = useRef<{ sessionId: string; rawBlock: string } | null>(null);

  // The attachment lifecycle (state, refs, handlers and the held-for-send map)
  // moved to `hooks/useChatAttachments` (issue #135 §1). The hook call sits in
  // this UNCONDITIONAL block, before the `!activeSessionId` early return below —
  // the state and effects it replaced all lived here, so a hook called only on
  // the full-frame path would change the hook count when the active session
  // appears/disappears and crash React (the same bug the `useHasPendingRequest`
  // comment above warns about).
  // Task 5's double-send guard (a hook — must live here, not in `send`):
  // `beginTurn` runs AFTER an `await` (the base64 read), so the composer is
  // not locked until then and a second Enter/click during the read would
  // otherwise double-send. Keyed by session ID (a `Set`) so an in-flight
  // turn in session A never blocks sending in session B (concurrent sessions).
  const sendingSessionsRef = useRef<Set<string>>(new Set());
  // Re-sync every render (the same pattern as `attachmentsRef` above): `send()`
  // is async and reads the attachment via a FileReader `await` BEFORE
  // `beginTurn`, so the composer is unlocked during the read. If the session
  // switches during the read, the closure's `activeSessionId` is stale — this
  // ref is the LIVE value `send()` checks after the read and aborts on a
  // mismatch (no send, no draft wipe, no turn).
  const activeSessionIdRef = useRef(activeSessionId);
  activeSessionIdRef.current = activeSessionId;
  // The LIVE draft, re-synced every render (the same pattern as `attachmentsRef`
  // above): `send()` captures `draft` at click time and the composer is not
  // locked until `beginTurn`, so the user can edit the draft during the
  // `resume()`/FileReader awaits. The ref is the live value `send()` checks
  // after the read and aborts on a mismatch (no stale send, no draft wipe).
  const draftRef = useRef(draft);
  draftRef.current = draft;
  /**
   * The LIVE transcript, mirrored every render — the same pattern as `draftRef`
   * and `activeSessionIdRef` above.
   *
   * It exists for exactly TWO readers: the `rewindTranscriptToUserMessage` call in
   * `handleEditUserMessage` and the one in `handleResendUserMessage`. Those two
   * handlers are props of the memo'd `MessageBubble` (six props, of which these
   * two are the only unstable ones), so a `messages` entry in either dep array
   * re-mints the handler on every streamed chunk — and the reducer REPLACES the
   * session's message array on every text/thought chunk (`lib/transcript/
   * reducer.ts:265-271` returns `[...messages.slice(0, -1), merged]`), which made
   * the bubble's memo miss on every bubble in the transcript, per streamed word.
   * `messages` is used as an ARGUMENT at those two sites and never as an identity
   * read, which is what makes reading it through a ref safe.
   *
   * ASSIGNED DURING RENDER (as every ref above is) so the mirror is current by the
   * time a click's handler runs — see the concurrent-render paragraph in
   * `usePromptQueueFlusher.ts`: a discarded render can leave ITS closure in the ref
   * and the next render re-assigns it, which is harmless here because the rewind
   * re-reads the live value when it runs. A second consumer would make that
   * staleness a cross-cutting concern, so the ref is deliberately NOT exported and
   * NOT read anywhere else.
   */
  const messagesRef = useRef(messages);
  messagesRef.current = messages;
  /**
   * The four flags the two rewind handlers read as GUARDS at entry
   * (`composerLocked` / `rewinding` in both, `isLive` / `canResume` in the resend),
   * mirrored every render as ONE props bag — the `latestStartReachedPropsRef` shape
   * in `MessageList.tsx`.
   *
   * A ref is the right shape for a guard because a guard must reflect the value
   * AT CLICK TIME, not at the time the closure was minted: a click that lands after
   * the composer locked has to see the lock, and a `useCallback` that closes over
   * these four re-mints on every flip of any of them (and `rewinding` flips around
   * every rewind), which is the identity churn this task removes.
   *
   * ASSIGNED DURING RENDER for the same reason as `messagesRef` above, and the same
   * hazard applies: a discarded concurrent render can leave its own bag in the ref
   * until the next render re-assigns it.
   */
  const rewindGuardsRef = useRef({ composerLocked, rewinding, isLive, canResume });
  rewindGuardsRef.current = { composerLocked, rewinding, isLive, canResume };
  // The attachment lifecycle (issue #135 §1): the staged-attachment state, the
  // live `attachmentsRef` mirror, the held-for-send map, the five handlers
  // `ComposerRow` takes, and the unmount cleanup (staged + held object URLs —
  // moved into the hook). Called HERE, in the unconditional block above the
  // `!activeSessionId` early return: the state, refs and effect it replaced all
  // ran on the no-session path too, and a hook below that return is a
  // conditional hook call — "Rendered more hooks than during the previous
  // render", white screen. The draft, its live ref, the error line, the composer
  // ref and the two capability gates are ARGUMENTS: the hook owns none of them
  // (`useMentionPicker`'s "the hook never owns the draft" is the precedent).
  // `stageFiles` is conspicuously ABSENT from this destructure: its only callers
  // were the three staging handlers, and all three moved with it, so the hook is
  // its own only caller now — `noUnusedLocals` is what proves no site was missed.
  const {
    attachments,
    attachmentsRef,
    handlePaste,
    handleDrop,
    handleAttachClick,
    removeAttachment,
    moveOutForSend,
    restoreHeldForSend,
    releaseHeldForSend,
    clearAll,
    clearStaged,
    readMarkerSpans,
    restorePersistedImages,
  } = useChatAttachments({
    setDraft,
    setError,
    draftRef,
    activeSessionIdRef,
    composerRef,
    imageCapable,
    composerEnabled,
  });
  // `hasImages`: a staged attachment AND the capability — the last line of
  // the fail-closed defense. Staged attachments are already cleared on
  // session switch (Task 4), but a same-session capability regression must
  // not ship images to an agent that can't take them. With it, an
  // image-ONLY send while `!imageCapable` is blocked (an empty prompt +
  // unsent images is meaningless), while a text-only send simply doesn't
  // attach images.
  // Moved UP into the unconditional block (issue #135 §2) because it is now a
  // `useChatPromptDispatch` argument, and hook arguments must be in scope in the
  // block above the `!activeSessionId` early return. A pure-derivation placement
  // move: the no-session frame renders no `ComposerRow`, so nothing observable
  // changed. It is a `const` HERE — the `let` and its mid-`send` RE-DERIVATION
  // (the FRESH agent's capabilities, not the saved ones, decide whether images
  // ship) moved inside the hook, which re-derives its own local copy.
  const hasImages = attachments.some(isImageAttachment) && imageCapable;
  const hasSendable = hasSendableAttachments(attachments, imageCapable);
  // Esc stops inference: while a turn is in flight, Escape sends
  // `session/cancel` (the agent resolves the open prompt with
  // `stopReason: "cancelled"`, which completes `sendPrompt` and unlocks the
  // composer). The textarea is DISABLED during a turn (the composer is
  // locked), so the listener is global — and active only while `inTurn`,
  // so Esc never hijacks a keypress outside a turn. A compaction joins the
  // gate (Esc cancels a runaway `/compact`), which is why `compacting` is in
  // the DEPS too: without it the listener is never attached at idle and Esc
  // does nothing while compacting.
  //
  // KNOWN COSMETIC CONSEQUENCE (deliberate, not fixed here): `ComposerRow`
  // closes the `?`/`@`/`#` picker on Esc WITHOUT stopping propagation, so now
  // that the window listener can be attached while compacting, one Esc both
  // dismisses an open picker AND cancels the compaction. That is the
  // pre-existing shape during a turn — the fix belongs to the composer's key
  // handling, not to this gate.
  useEffect(() => {
    if ((!inTurn && compacting === undefined) || !activeSessionId) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        void cancelSession(activeSessionId);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [inTurn, activeSessionId, compacting]);
  // Session-change guard: `ChatStream` is one long-lived component (no
  // `key`), so `attachments` would otherwise survive a switch to another
  // session — images staged in session A (image-capable) could be sent to
  // session B even if B's agent doesn't advertise `promptCapabilities.image`
  // (breaking the fail-closed guarantee). Clear + release on switch.
  const prevSessionIdRef = useRef(activeSessionId);
  useEffect(() => {
    if (prevSessionIdRef.current === activeSessionId) return;
    // Capture the session being LEFT BEFORE the overwrite below: at the
    // release point the ref would otherwise hold the session being ENTERED,
    // so the held-for-send lookup would miss — and the failure path's `delete`
    // drops that entry without releasing it, making the leak permanent.
    const left = prevSessionIdRef.current;
    prevSessionIdRef.current = activeSessionId;
    clearAll();
    // An Edit-held `<task>` block belongs to the session it was rewound in. It is
    // dropped on a switch so it can never be attached to another session's prompt.
    pendingTaskBlockRef.current = null;
    // A turn still in flight in the session we just left: its held
    // attachments can never be restored there (this effect already cleared the
    // composer) and can never be restored here, so release them now. `left`
    // can be `null` (no session → session), and nothing is ever held under a
    // `null` key, so the guard is both the type narrowing and the truth.
    if (left !== null) {
      releaseHeldForSend(left);
    }
  }, [activeSessionId]);
  // Window-level drop backstop + the composer's auto-grow. Both moved out to
  // their own hooks (Phase D / Task D4) — they are the two effects in this
  // component with ZERO coupling to its state: the backstop reads nothing at
  // all, and auto-grow reads only `composerRef` and `draft`, which stay owned
  // here. Both are hooks, so both stay in this unconditional top block, ABOVE
  // the `!activeSessionId` early return (see the hook-count note below).
  useWindowDropBackstop();
  useAutoGrowComposer(composerRef, draft);

  // --- The prefix picker (`$` skills / `@` agents / `#` Task cards — the three
  // Mentions — plus `?` File completion, ADR 0033, and `/` Composer commands) +
  // the send-path expansion (which the `?` prefix never enters). ---
  // ALL of the hooks below live in the UNCONDITIONAL top block (before the
  // `!activeSessionId` early return further down) — placing any of them after
  // the early return would change the hook count across the session/no-session
  // transition and crash React (the same bug the `useHasPendingRequest`
  // comment above warns about). `useMentionPicker` is ONE such call and holds
  // every hook of the picker's (the rows memo, the insert-skill effect), so the
  // rule applies to its INSIDES too — nothing inside it may be conditioned on a
  // session. Plain (non-hook) functions like the attachment handlers are
  // placement-flexible and live with the other handlers below.
  // The Space path is the active session's `cwd` (CONTEXT.md: a Session's
  // `cwd` IS the Space's folder) — the derivation now lives in
  // `useActiveSpaceCwd` (live first, then stored, BOTH stored lists), shared
  // with `App`'s `SpaceCwdProvider` so the composer's Space and the Space a
  // relative External-open resolves against cannot disagree. Called ABOVE the
  // `!activeSessionId` early return with every other hook (see the hook-count
  // note below). `useMentionCatalogs` caches per Space, so the composer and
  // the left pane share ONE skills fetch (same key — the skills row reuses
  // `useSkillCatalog` verbatim).
  const spacePath = useActiveSpaceCwd();
  // The `$`/`#`/`@`/`?`-trigger picker state (the active token (incl. its
  // prefix) + the highlighted row). The three Mention prefixes expand into a
  // block on send; `?` is File completion and expands nothing (ADR 0033).
  // Declared HERE rather than inside `useMentionPicker` below, and the reason is
  // a CYCLE with only one honest way out: `dirPrefix` — the completion catalog's
  // CACHE KEY — is a pure function of `picker`, the completion payload is a
  // function of `dirPrefix`, and the rows memo is a function of the payload. If
  // the `useState` lived in the hook, the caller would need a value the hook
  // returns in order to build an argument the hook takes. The alternatives are
  // worse: reading the payload through a ref inside the memo would hide it from
  // the dep graph (and `completion` in those deps is mutation-checked — dropping
  // it reddens the two descent-goes-live tests), and moving `dirPrefix` into the
  // hook is the pin `ChatStreamDirectoryCompletion.test.tsx` forbids at component level. So the
  // cell is declared here, passed in, and handed back out — the same shape as
  // `draft`/`setDraft`, and still exactly ONE state cell.
  const [picker, setPicker] = useState<MentionPickerState | null>(null);

  // The four catalogs. `tasks` is the `#` Task Mention catalog (Task 4) — the
  // active Space's cards, read out of the BOARD store — and it is the ONE of the
  // four that is not fetched on mount: `get_board` WRITES (it seeds a Stage-less
  // Space's five default columns), so it runs only when a `#` token is OPEN in
  // THIS Space, which is the user asking for its cards by name. Declared AFTER
  // the picker cell above for exactly that reason — the flag is a function of it.
  const { skills, agents, files, tasks } = useMentionCatalogs(
    spacePath,
    picker?.prefix === "#",
  );
  // --- Out-of-Space Directory completion (ADR 0035) -----------------------
  // A `?` token whose remainder begins `/`, `~/` or a Windows drive root is NOT
  // a Space query: the picker switches from the cached Space **Listing** to
  // **Directory completion** for the ONE directory the token names. The mode is
  // derived from the token's remainder (`picker.query` IS that remainder — the
  // grammar already decided it, and `activeMentionToken` deliberately returns no
  // mode field), so there is exactly ONE source of truth for "which token is
  // under the caret".
  const activeRemainder = picker?.prefix === "?" ? picker.query : "";
  const outside = isOutsideSpaceQuery(activeRemainder);
  // The remainder up to and INCLUDING its last `/` — the DIRECTORY part
  // (`~/.config/ht` → `~/.config/`, `~/notes` → `~/`, `/etc/pas` → `/etc/`,
  // `C:/Users/you/pro` → `C:/Users/you/`). Every outside remainder has ≥1 `/`
  // (the root alternation in `FILE_ABSOLUTE_TOKEN_RE` requires one), so
  // `lastIndexOf` never misses. This value is the catalog's CACHE KEY, which is
  // why it is the directory and NOT the whole remainder: typing inside one
  // directory then changes only the SEGMENT, so the key is stable and exactly
  // ONE directory read happens per directory — the property the one-directory
  // peek is budgeted on. Pinned in `ChatStreamDirectoryCompletion.test.tsx` at THIS derivation (a
  // hook-level caching test cannot prove it: with `dirPrefix` as an argument the
  // hook only shows "same input, same output"), and mutation-checked — passing
  // `token.remainder` here reddens that test. `null` when not outside, which
  // maps to the hook's `__global__` key and the command's `None` arm (no
  // filesystem access at all).
  //
  // THE LAST `/` OF THE WHOLE REMAINDER — SPACES INCLUDED. A directory row
  // inserts its absolute path VERBATIM, so clicking `Application Support` leaves
  // a token naming `/home/u/Library/Application Support/`; cutting at the first
  // SPACE would make its `dirPrefix` `/home/u/Library/`, which reads the wrong
  // directory, renders rows that match nothing, and makes a spaced directory
  // UNDESCENDABLE — the exact case ADR 0035 admits spaces for. `dirPartOfOutsideQuery`
  // states the trade in full, including the cost accepted here: a draft whose
  // trailing PROSE contains a `/` (`?~/notes/ see src/x`) issues one real read
  // for a directory that cannot exist. It returns empty, renders nothing, and —
  // since the Enter-hold landed (ADR 0033's amendment) — it marks the listing pending, holding Enter for
  // that one round trip and then sends as before. That is the cheaper loss; it
  // is still a loss, and no frontend rule can tell the two apart (they are the
  // same string shape — a space, then text containing a `/`), so only a
  // filesystem probe could.
  const dirPrefix = outside ? dirPartOfOutsideQuery(activeRemainder) : null;
  // `.dir` DESTRUCTURES with a name: it is the payload (the module-level empty
  // constant while empty) and it is the rows memo's dep inside
  // `useMentionPicker`, so it keeps the identity that memo is graded on.
  // `.pending` is the in-flight DESCENT signal — see `useCompletionDir` for the
  // contract and `ComposerRow` for the one key it holds. It stays HERE (with the
  // fetch) rather than being threaded back out of the picker hook: it belongs to
  // this call, and the picker hook never sees it.
  const { dir: completion, pending: completionPending } =
    useCompletionDir(dirPrefix);
  // --- The picker's derivation half, in `useMentionPicker` -----------------
  // The rows memo (four prefixes, three filters, the `?` render cap and its
  // notes), the stale-token guard, the derived `activeIndex`, the
  // `archimedes:insert-skill` listener and `selectMention` — moved VERBATIM
  // (Phase D / Task D4). What the arguments are, is exactly what the moved code
  // read: the four catalogs + the completion payload + the `#` gate, and the
  // three composer cells it may write (`draft` via the caller's setter, the
  // picker cell, the textarea through the ref). `draft` and the picker cell are
  // passed IN rather than owned here for the reasons recorded at their
  // declarations above. The `?` row filter's `segment` (the non-directory tail
  // of the remainder) is re-derived inside the hook — three lines, a pure
  // function of `picker` — because it is a ROW concern, while `dirPrefix` above
  // is a CACHE-KEY concern and stays here where its pin can see it.
  const { filtered, note: pickerNote, activeIndex, selectMention } =
    useMentionPicker({
      draft,
      setDraft,
      draftRef,
      composerRef,
      picker,
      setPicker,
      skills,
      agents,
      tasks,
      files,
      completion,
    });

  // The live / history-only / resumable derivations and the composer's send gate
  // moved to `useChatSessionDerivations` (issue #135 §3) — `isLive`, `canResume`
  // and `composerEnabled` are destructured from it in the unconditional block
  // above. `isHistoryOnly` had no consumer left in this component.

  // The history-pagination slice (`history` / `loadOlder` / `hasMore` /
  // `loadingMore` / `generation`) moved to `useChatSessionDerivations` /
  // `lib/chatSessionDerivations.historyPaginationDerivations` (issue #135 §3
  // final) — the four destructured names above are its output and the store
  // action the `onStartReached` arrow below closes over. The `?? false` / `?? 0`
  // no-session fallbacks moved with it (outside every selector, per the
  // stable-reference rule).

  // ── The **Flush** trigger (part 1 of two — part 2 is the ref assignment
  // inside `usePromptQueueFlusher`) ───────────────────────────────────────────
  // BEFORE the `!activeSessionId` early return: a hook after it is a
  // conditional hook call. `composerLocked` is in scope above, and the Flush's
  // real body now lives in `hooks/usePromptQueueFlusher`, reached through this ref.
  const flushRef = useRef<() => void>(() => {});
  // ── The **Prompt dispatch** (issue #135 §2) ────────────────────────────────
  // `sendText` / `send` / `resume` and the `/compact` interception, moved
  // VERBATIM into `hooks/useChatPromptDispatch`. Called HERE, in the
  // unconditional block above the `!activeSessionId` early return, for the same
  // reason as every other hook in it — a hook below that return is a conditional
  // hook call ("Rendered more hooks than during the previous render", white
  // screen). `sendingSessionsRef` is the ONE double-send **Set** this component
  // declares (its comment is above the declaration) and hands to BOTH hooks: a
  // second `Set` would defeat the guard, because a manual send in flight would
  // not be visible to the **Flush**'s check-and-add. The attachment boundary
  // functions are THREADED from the `useChatAttachments` destructure above — this
  // component re-owns none of the attachment state, and neither does the hook.
  // Source ORDER matters: dispatch first (it produces `sendText`), then the
  // flusher (it consumes `sendText` and takes over `flushRef`), then the edge
  // (it consumes the ref) — the same "declared after `sendText` so it closes over
  // it" order the moved code depended on.
  const { sendText, send } = useChatPromptDispatch({
    setDraft,
    setError,
    draftRef,
    activeSessionIdRef,
    sendingSessionsRef,
    composerLocked,
    isLive,
    canResume,
    hasImages,
    attachments,
    attachmentsRef,
    skills,
    agents,
    tasks,
    // THE ON-DEMAND TASK CATALOG for a send whose text names a card the picker's
    // catalog cannot resolve — a pasted `#t12`, or a queued prompt. Reads the board
    // ONCE, off the send path, and returns `null` on any failure so the send falls
    // back to the catalog it had (the existing degradation) rather than failing.
    // `flattenBoard` is imported rather than restated: the picker's rows and this
    // loader must apply the SAME wire→view cut or they can disagree about which
    // cards exist.
    // SYNCHRONOUS, and that is the whole point: `sendText` must not enter its
    // async arm when there is nothing to read, because `await` yields even
    // resolving to `null` — which would reopen the stale-draft window.
    catalogIsCold: () =>
      spacePath !== null &&
      useTasks.getState().boardsBySpace[spacePath] === undefined,
    ensureTaskCatalog: async () => {
      if (spacePath === null) return null;
      // NO READ when the board slice is already in the store. `tasks` is built from
      // that same slice, so a re-read cannot answer a question the catalog has
      // already answered — and it would put an `await` on the send path for a token
      // that simply names a card which does not exist. The caller only reaches here
      // when the catalog could not resolve a canonical `#t<digits>`, so "store warm"
      // means the honest answer is "there is no such card", not "read again".
      //
      // (This is what keeps the await rare rather than routine: opening a Space's
      // board fills `boardsBySpace`, so the common send never awaits.)
      if (useTasks.getState().boardsBySpace[spacePath] !== undefined) return null;
      try {
        return flattenBoard(await getBoard(spacePath));
      } catch (err) {
        console.error("ensureTaskCatalog failed:", err);
        return null;
      }
    },
    moveOutForSend,
    restoreHeldForSend,
    releaseHeldForSend,
    clearStaged,
    // Card #102: the ledger the queue fork carries into `QueuedPrompt.markerSpans`.
    readMarkerSpans,
    pendingTaskBlock: pendingTaskBlockRef.current,
    consumeTaskBlock: () => {
      pendingTaskBlockRef.current = null;
    },
  });
  usePromptQueueFlusher({
    flushRef,
    sendText,
    sendingSessionsRef,
    activeSessionIdRef,
    imageCapable,
    setError,
  });
  /**
   * The two dispatch functions the rewind handlers call — `restorePersistedImages`
   * (Edit) and `sendText` (Resend) — mirrored every render so neither has to sit in
   * either handler's dep array. Declared HERE, after both hooks that produce them:
   * a render-phase mirror can only read values that already exist.
   *
   * NEITHER HOOK IS MEMOISED, deliberately: `sendText` has no memo-compared
   * consumer (`handleResendUserMessage` is the one being fixed here, and
   * `usePromptQueueFlusher`'s `flushHead` is a plain `const` reached only through
   * `flushRef`), and `restorePersistedImages`'s other consumer
   * (`ChatComposer.tsx`) assigns it straight into `restoreImagesRef.current` — so
   * wrapping either in `useCallback` would be unobservable work in the hook. They
   * are read through the ref instead, which is correct because both are invoked
   * from an ASYNC handler: the same stale-closure reasoning
   * `usePromptQueueFlusher.ts` records for `flushRef`, and the one `send()` already
   * applies to `draftRef`.
   *
   * ASSIGNED DURING RENDER; see `messagesRef` above for the discarded-render note.
   */
  const dispatchFnsRef = useRef({ restorePersistedImages, sendText });
  dispatchFnsRef.current = { restorePersistedImages, sendText };
  // `key` is the identity `composerLocked` describes: `composerLocked` is
  // derived from the ACTIVE Session's `inTurn` / `agentState` / `compacting`, so
  // a tab switch can move it `true → false` in one render, and without the key
  // the hook would read that as a fall and **Flush** the ARRIVED-AT Session's
  // head — from `activeSessionIdRef.current`, already re-synced, with no user
  // gesture, and against the new Session's not-yet-resolved **Space** catalogs.
  // `""` for the no-session frame: stable, and idle-on-both-sides can never be a
  // fall either.
  useSessionIdleEdge({
    busy: composerLocked,
    key: activeSessionId ?? "",
    onIdle: () => flushRef.current(),
  });

  const handleEditUserMessage = useCallback(
    async (msg: UserMessage) => {
      const targetSessionId = activeSessionIdRef.current;
      // The guards read through the render-phase mirror, so this handler is a
      // STABLE reference (a memo'd `MessageBubble` prop) while still seeing the
      // lock as of the CLICK — see `rewindGuardsRef`'s comment.
      const { composerLocked: locked, rewinding: busy } = rewindGuardsRef.current;
      if (!targetSessionId || locked || busy) return;
      // THE DOUBLE-SEND CLAIM, taken BEFORE the rewind (Greptile #255 P1: sending
      // overlaps the rewind). Rust removes `row.live` while it restarts the worker,
      // so a normal send or a queue Flush that lands in that window would fail.
      // Both `send()` and `flushHead()` check this same Set, so claiming it here
      // blocks both without marking the session busy: `inTurn` and `composerLocked`
      // stay false, and the rewind is not treated as a cancellable turn.
      if (sendingSessionsRef.current.has(targetSessionId)) return;
      sendingSessionsRef.current.add(targetSessionId);
      // Disarm any block a PREVIOUS Edit left behind, before this rewind can fail. A
      // failed rewind never reaches the assignment below, so without this an earlier
      // Edit's `<task>` block would survive and attach to the next send.
      pendingTaskBlockRef.current = null;
      setRewinding(true);
      setError(null);
      try {
        // The rewind is the FIRST statement in the `try`, i.e. it runs in the same
        // synchronous tick as the guards above, so `messagesRef.current` is the
        // array the guards were read against. Do NOT move it below an `await`:
        // `findUserMessageIndex` (`lib/transcriptRewind.ts`) falls back to a
        // content match when `indexOf` misses, and a content match against a
        // NEWER array could pick a different user message with the same `at` and
        // `text` — a silent regression this ref would otherwise introduce.
        const res = await rewindTranscriptToUserMessage(
          targetSessionId,
          messagesRef.current,
          msg,
        );
        // The live-session guard (Greptile #255 P1: wrong chat). Checked AFTER the
        // await: a switch during the rewind must not write this chat's prose into
        // the one the user moved to.
        if (!res || activeSessionIdRef.current !== targetSessionId) return;
        setDraft(res.editableText);
        // The `<task>` block is not visible in the composer, so it is held here and
        // re-attached by `send()` when the user submits the edited prompt.
        pendingTaskBlockRef.current =
          res.taskBlockRaw !== null
            ? { sessionId: targetSessionId, rawBlock: res.taskBlockRaw }
            : null;
        // Restore the attached images with the draft. Without this the edited
        // turn is sent with no images and an image-only message is left with
        // nothing to send (Greptile #255 P1: edit drops attached images).
        if (
          (res.images && res.images.length > 0) ||
          (res.attachedFiles && res.attachedFiles.length > 0)
        ) {
          dispatchFnsRef.current.restorePersistedImages(
            res.images ?? [],
            res.attachedFiles,
          );
        }
        requestAnimationFrame(() => composerRef.current?.focus());
      } catch (e) {
        setError(describeIpcError(e));
      } finally {
        sendingSessionsRef.current.delete(targetSessionId);
        setRewinding(false);
      }
    },
    // EMPTY on purpose: every value this handler reads arrives through a ref that
    // is re-synced during render (`activeSessionIdRef`, `rewindGuardsRef`,
    // `messagesRef`, `dispatchFnsRef`, `sendingSessionsRef`). See `messagesRef`.
    [],
  );

  const handleResendUserMessage = useCallback(
    async (msg: UserMessage) => {
      const targetSessionId = activeSessionIdRef.current;
      // The guards through the render-phase mirror — a stable handler that still
      // sees the state as of the CLICK (see `rewindGuardsRef`'s comment).
      //
      // `live` and `resumable` are READ HERE, at entry, and USED after the rewind
      // below — so they are a SNAPSHOT taken at CLICK TIME, by design. They used to
      // be closure captures in a dep array, which refreshed them on any re-render
      // between the click and the post-`await` read; the ref freezes them instead.
      // A guard SHOULD mean the state the user acted on, so that is the intended
      // reading — but the conversion does change one transition: a session that is
      // stored at click time and becomes live mid-rewind still reads `!live` here,
      // so this handler would call `resumeSession` on a session that is ALREADY
      // live (a redundant resume, not a wrong one — the reverse, live-at-click and
      // stored-after, is unreachable this way). Leave the read where it is: moving
      // it past the `await` would re-introduce the dep churn `8df3bf81` removed.
      const { composerLocked: locked, rewinding: busy, isLive: live, canResume: resumable } =
        rewindGuardsRef.current;
      if (!targetSessionId || locked || busy) return;
      // The double-send claim, taken before the rewind (see `handleEditUserMessage`).
      if (sendingSessionsRef.current.has(targetSessionId)) return;
      sendingSessionsRef.current.add(targetSessionId);
      setRewinding(true);
      setError(null);
      // Set immediately before `sendText`, which is the only place a turn is opened.
      // The catch needs it for the same reason `usePromptQueueFlusher` does: a
      // rewind or resume failure happens BEFORE any turn exists, and settling then
      // would overwrite the previous turn's stop reason.
      let dispatched = false;
      try {
        // Same ordering rule as `handleEditUserMessage`: the rewind stays the FIRST
        // statement of the `try`, in the same tick as the guards, so the array it is
        // handed is the one they were read against. Do not move it below an `await`.
        const res = await rewindTranscriptToUserMessage(
          targetSessionId,
          messagesRef.current,
          msg,
        );
        // The live-session guard, after the await (see `handleEditUserMessage`).
        if (!res || activeSessionIdRef.current !== targetSessionId) return;
        if (!live) {
          if (!resumable) {
            setError("This session cannot be resumed.");
            return;
          }
          await useSessions.getState().resumeSession(targetSessionId);
          if (activeSessionIdRef.current !== targetSessionId) return;
        }
        const resendImages = res.images?.map((img, i) => ({
          id: `rewind-${i}-${img.name}`,
          name: img.name,
          mimeType: img.mimeType,
          sizeBytes: img.sizeBytes,
          data: img.data,
        }));
        // `resendText` keeps the `<task>` block verbatim; `sendText` re-expands the
        // mentions and leaves the block alone (Greptile #255 P1: resend drops task).
        dispatched = true;
        const stopReason = await dispatchFnsRef.current.sendText(
          targetSessionId,
          res.resendText,
          resendImages,
          () => {},
        );
        // `sendText` opens the turn but never settles it (its caller owns that), so
        // settle it here on success — the same as `send()` and the flusher. Without
        // it `inTurn` stays true and the composer and message actions stay locked
        // (Greptile #255 P1: resend leaves chat locked).
        if (stopReason !== null) {
          useSessions.getState().turnCompleted(targetSessionId, stopReason);
        }
      } catch (e) {
        // A rejection from `sendText` came after `beginTurn`, so settle the turn.
        // Earlier failures never opened one, so they must not overwrite the previous
        // stop reason.
        if (dispatched) useSessions.getState().turnCompleted(targetSessionId, "end_turn");
        setError(describeIpcError(e));
      } finally {
        sendingSessionsRef.current.delete(targetSessionId);
        setRewinding(false);
      }
    },
    // EMPTY on purpose, for the same reason as `handleEditUserMessage`: every
    // read goes through a render-phase ref, and `sendText` stays unmemoised in its
    // hook (see `dispatchFnsRef`).
    [],
  );

  const handleSendQueuedNow = useCallback(
    (promptId: string) => {
      const sid = activeSessionIdRef.current;
      if (!sid) return;
      const promoted = useQueuedPrompts.getState().promoteToHead(sid, promptId);
      if (!promoted) return;
      if (composerLocked) {
        // Interrupt the in-flight turn/compaction so `useSessionIdleEdge`
        // flushes our promoted head immediately on settle.
        void cancelSession(sid);
      } else {
        flushRef.current();
      }
    },
    [composerLocked],
  );

  if (!activeSessionId) {
    return (
      <main className="m-1 flex min-w-0 min-h-0 flex-1 items-center justify-center rounded-[20px] bg-chat">
        <p className="text-ui-base text-foreground-subtle">
          No active session — open a Space from the tabs above
        </p>
      </main>
    );
  }

  // The conversation selector + the session title + the space chip moved
  // out of the header: the Spaces are the TOP TABS (`SpaceTabs` — one
  // tab per space, the active one selected) and the session title lives
  // in the side pane (its top section).

  // The current turn's standalone `diff` messages (`turnDiffs`) moved to
  // `useChatSessionDerivations` / `lib/chatSessionDerivations.ts` (issue #135
  // §3), comment and all — including the rule that a `tool-call`'s own `diff`
  // ref is deliberately NOT summed with the standalone `diff` messages.

  // `hasPendingRequest` (computed ABOVE, next to the other unconditional cue
  // hooks) is what suppresses the hint below. It is the SAME hook the New Task
  // modal reads, and the one the chrome bar's pane toggles used to read for
  // their `bg-warning` dots — those dots meant "something needs you BEHIND the
  // hidden pane", and they are retired with the collapse (ADR 0094). Their last
  // possible host, the chrome bar's app-control cluster, is gone too: ADR 0095
  // moved the Settings door into the Session list and deleted the cluster with
  // it, so the bar now holds the tabs and the window controls and nothing else.
  // What survives is the reason the hook is
  // shared rather than copied: one derivation of "you owe an answer, somewhere",
  // so the cues can only ever agree; a hand-rolled copy of its terms in THIS
  // file (what this comment's previous version described) was how they could
  // not.
  // The "Send a prompt to start" hint is hidden when a pending request
  // (permission prompt or interactive `ask`/`confirm`/`password` — the cards
  // render in the stream regardless of the transcript's length) or a
  // working/blocked line is present — otherwise the card would be
  // swallowed by the hint.

  // The image-attachment handlers (`stageFiles`, `handlePaste`, `handleDrop`,
  // `handleAttachClick`, `removeAttachment`) moved to
  // `hooks/useChatAttachments` (issue #135 §1) with the state they close over —
  // they are returned from the hook call in the unconditional block above.

  // `selectMention` moved to `hooks/useMentionPicker.ts` (Task D4) — it is part
  // of the picker's derivation half (it writes the picker cell) and is returned
  // from the hook call above.

  return (
    <>
      <main className="relative m-1 flex min-w-0 min-h-0 flex-1 flex-col overflow-hidden rounded-[20px] bg-chat">
      {emptyStateAnimation !== "off" && (
        <AsciiPlasma
          setting={emptyStateAnimation}
          paused={messages.length > 0}
          offText=""
        />
      )}
      {activeSessionId && <SessionStalledBanner sessionId={activeSessionId} />}
      <MessageList
        units={units}
        messageCount={messages.length}
        activeSessionId={activeSessionId}
        inTurn={inTurn}
        askRequests={askRequests}
        prompts={prompts}
        stackedAskRequests={stackedAskRequests}
        childGates={childGates}
        hasPendingRequest={hasPendingRequest}
        workingOrInTurn={workingOrInTurn}
        agentState={agentState}
        compacting={compacting}
        turnDiffs={turnDiffs}
        stopReason={stopReason}
        hasMore={hasMore}
        loadingMore={loadingMore}
        isLoadingHistory={isLoadingHistory}
        generation={generation}
        emptyStateAnimation={emptyStateAnimation}
        focusRequest={attentionFocusRequest}
        onStartReached={handleStartReached}
        onResendUserMessage={handleResendUserMessage}
        onEditUserMessage={handleEditUserMessage}
        userActionsDisabled={composerLocked || rewinding}
      />

      <WorkingIndicator
        agentState={agentState}
        workingOrInTurn={workingOrInTurn}
        compacting={compacting}
        spinnerStyle={spinnerStyle}
        quip={quip}
        variant="floating"
      />

      {error && <IpcErrorLine error={error} className="mb-2 px-3" />}
      </main>
      {/* The **Prompt queue** stack: the THIRD island of the center column
          (transcript above, composer below). `QueueRows` is `null` while nothing
          is queued, so this costs nothing in the common case; when it renders it
          is a `shrink-0` SIBLING in normal flow, so `main`'s load-bearing
          `min-h-0` is untouched and a row can never float over a **Gate** card or
          the streaming answer. */}
      <QueueRows sessionId={activeSessionId} onSendNow={handleSendQueuedNow} />
      {/* The composer island (see the column comment): a SIBLING of the
          transcript, not its child. It stays LAST in DOM order, so tab order
          and the "composer is at the bottom" reading order are unchanged. */}
      <ComposerRow
        composerRef={composerRef}
        draft={draft}
        setDraft={setDraft}
        picker={picker}
        setPicker={setPicker}
        filtered={filtered}
        note={pickerNote}
        activeIndex={activeIndex}
        completionPending={completionPending}
        selectMention={selectMention}
        attachments={attachments}
        removeAttachment={removeAttachment}
        handlePaste={handlePaste}
        handleDrop={handleDrop}
        handleAttachClick={handleAttachClick}
        send={send}
        composerEnabled={composerEnabled && !rewinding}
        composerLocked={composerLocked}
        imageCapable={imageCapable}
        hasImages={hasSendable}
        promptHistory={promptHistory}
        historyScopeKey={activeSessionId}
        sessionId={activeSessionId}
      />
      {/* Interactive modals (rendered at the `ChatStream` root — `fixed`
          overlays, NOT inside the scroll region). */}
      <ComposerModals
        activeSessionId={activeSessionId}
        confirmRequests={confirmRequests}
        passwordRequests={passwordRequests}
      />
    </>
  );
}
