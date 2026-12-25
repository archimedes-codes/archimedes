import { expandMentions } from "../lib/skills";
import {
  buildLaunchMessage,
  type TaskLaunchDestination,
} from "../lib/taskPrompt";
import {
  compactSession,
  getTask,
  listAgentDefinitionsForSpace,
  listSkills,
  sendPrompt,
  startTaskSession,
  updateTaskSessionStage,
  type AcpSessionUpdate,
  type SessionHandoffMode,
  type SessionInfo,
} from "../lib/tauri";
import { describeIpcError } from "../lib/ipcError";
import type {
  AgentDefinitionDto,
  SkillInfo,
  StopReason,
  TaskRow,
  WorkflowGraphDto,
  RemoteTaskSession,
  RemoteTargetSummary,
} from "../lib/tauri";
import {
  beginDeferredSettle,
  clearDeferredSettleState,
  endDeferredSettle,
} from "../lib/deferredSettleState";
import { useSessions } from "./sessions";
import { useTasks } from "./tasks";
import { useRemoteTasks } from "./remoteTasks";
// The move arm a launch with no board slice needs (D19). The MODE is passed to the
// store action, which forwards it to `taskMove.moveTaskVerb` — the one owner of the verb.
import { BOARD_REQUIRED, NO_BOARD } from "./taskMove";
// The ONE reader of Rust's advance advice, and the claim path's whole first half.
import { destinationOf, readAdvanceAdvice } from "./advanceAdvice";
// The auto-advance chain's settle edge, and the money figure it needs from before the
// turn. TYPE-ONLY cycle by construction: `workflowChain` takes its next launch as an
// ARGUMENT of the settle rather than importing `launchTaskSession`, so the runtime edge
// here is one-way and there is no initialisation order to get wrong.
import { advanceWorkflowChainOnSettle, sessionCostFigure } from "./workflowChain";
import { useWorkflowGraph } from "./workflowGraph";
import { handoffInstructionsFor, runFollowUpPullNext } from "./workflowV2Runtime";

/**
 * The ONE orchestration behind "open this **Task** as a **Session**", shared by the
 * Task detail modal's launch buttons and the New Task modal's two buttons.
 *
 * ## What moved here, and why it is not in a component
 *
 * `NewTaskDialog` owned this sequence privately and correctly (create → start →
 * select → send, in that order, for the reasons its header records). Task
 * interaction adds a SECOND family of launch surfaces, and a second copy of a
 * write-ordering rule is exactly the drift this repo documents: the order inside the
 * sequence IS the feature, so the sequence needs one owner. The components keep the
 * part that differs — which DESTINATION column a click means, whether it launches at
 * all, and what to paint.
 *
 * ## The destination Stage replaced the mode (issue #179, ADR 0098)
 *
 * Every function here used to thread a `TaskLaunchMode` literal, and a `switch` in
 * `lib/taskPrompt` translated that literal into a skill name and a preferred column.
 * That made the TypeScript a second authority beside the `stages` rows, and
 * `resolveStage` was already printing "This Space has no `research` column" as the
 * sound of the two disagreeing. A Stage row now answers all three questions — its
 * `slug` is where the card goes, its `label` is the instruction sentence, its
 * `on_enter_skill` is the Skill — and this module resolves the row from the SAME
 * `boardsBySpace` slice the board renders, so a Space that renames a column changes
 * the button, the gate, the prompt and the move together.
 *
 * ## The order, and the three rules that make it load-bearing
 *
 *  1. **Move before start.** `task_sessions.stage_slug` records the stage the card
 *     was in when linked, and that stage is what a later drag into a `compact`
 *     column compacts FROM (`pick_compact_target` in `commands/tasks.rs`). A
 *     Research launch that started first would anchor the link at `backlog` for a
 *     Session that only ever worked in `research`.
 *  2. **Create before start** (the draft path). `task_sessions.task_id` carries NO
 *     foreign key (ADR 0090), so `write_task_session_link` gates the link on a
 *     `get_task` existence check and REFUSES an explicit stage for a Task that does
 *     not exist. Start first and the link is refused: a live orphan Session and a
 *     card with no Session.
 *  3. **Expand, then append the `<task>` block** — never the reverse, and never
 *     expand over the block. `lib/taskPrompt`'s `buildLaunchMessage` owns that
 *     ordering so a call site cannot get it wrong; see its header for the injection
 *     argument.
 *
 * ## The turn settles even on failure
 *
 * `turnCompleted` is the ONLY frontend path that clears `inTurn`. A launch that
 * rethrows without settling leaves the composer locked and the working indicator
 * spinning for the life of the Session — so the `catch` settles FIRST and then
 * rethrows, which is the asymmetry `NewTaskDialog` documented for its own send.
 *
 * ## Why the skill must exist in the catalog
 *
 * `expandMentions` leaves an UNMATCHED token byte-identical. Launching `discuss`
 * against a Space whose catalog has no `discuss` skill would therefore ship the
 * literal `$discuss` to the model — a confident, well-formed nothing that reads
 * like a skill call. So an absent skill REFUSES the launch rather than degrading,
 * which is the same reason `NewTaskDialog`'s dropdown only ever offered names the
 * catalog had.
 *
 * ## Why the column is CHECKED and not assumed
 *
 * A destination slug arrives from a button the board painted, so under #179 it names
 * a row that exists — but the slice can still be STALE (a column deleted in another
 * window) or NEVER LOADED, and `move_task` / `create_task` REFUSE an unknown slug
 * rather than filing an invisible card (ADR 0090). So the board is consulted first,
 * and:
 *  - a launch SKIPS the move and reports the skip in its return value (a click whose
 *    job was to open a Session must not fail because a column went away);
 *  - a draft CREATE falls back to the board's FIRST column, which is what the modal
 *    did before this change — losing the user's text to a renamed column is worse
 *    than filing it somewhere visible.
 *
 * ## The `#` catalog is EMPTY here, on purpose
 *
 * The literal `[image #3]` marker IS a `#` mention token, and the workspace's send
 * path masks it out before expanding precisely because a card named `3` would
 * otherwise get a block appended to a prompt nobody asked for. That mask lives
 * inside `useChatPromptDispatch.sendText`, which this module does not route through;
 * so, exactly as `NewTaskDialog` concluded, the precondition is removed instead of
 * the rule being copied: a launch message carries no image marker, and `tasks: []`
 * means no card can match either. (The heading used to say `mcpServers`, which was
 * the `#` glyph's FIRST owner; the Task Mention inherited the argument, because the
 * hazard is the marker, not the catalog behind it.)
 */

/** The catalogs a launch expands against — TWO, and deliberately not three. The
 *  caller already holds both (the board surface fetches them for its Mention
 *  picker), so this module takes them as an argument rather than owning a third
 *  catalog cache — `lib/` fetches, `store/` orchestrates, and neither here.
 *
 *  The `#` Task Mention catalog is NOT one of them: a launch expands the
 *  column's `$skill` token against `skills` and NOTHING else (see the header), so
 *  a card catalog here would be a field nothing reads — and a field nothing reads
 *  is a field that goes stale silently. */
export interface TaskLaunchCatalogs {
  skills: SkillInfo[];
  agents: AgentDefinitionDto[];
}

/** Compose the exact local launch prompt and send it to the selected Target. */
async function dispatchRemoteLaunch(
  spacePath: string,
  task: TaskRow,
  destination: TaskLaunchDestination,
  catalogs: TaskLaunchCatalogs,
  target: RemoteTargetSummary,
): Promise<TaskLaunchOutcome> {
  const inline = shouldInlineSkill(destination, catalogs);
  const prompt = buildLaunchMessage(
    task,
    destination,
    (head) =>
      inline
        ? expandMentions(head, { ...catalogs, tasks: [] })
        : head,
    artifactKeysFor(spacePath, task.id),
  );
  const remoteSession = await useRemoteTasks
    .getState()
    .dispatch(spacePath, task.id, target, destination.slug, prompt);
  return { sessionId: null, note: null, remoteSession };
}

/** What a launch did.
 *
 *  `sessionId` is the Session that was started, or `null` when nothing was started
 *  — the Backlog button files a card and opens nothing, and the re-entrancy guard
 *  answers `null` rather than throwing at a second click. It is returned so a caller
 *  can tell "opened" from "refused"; the sidebar row and the visible transcript are
 *  already handled by `addSession`, which selects.
 *
 *  A `null` therefore means "THIS call started nothing", which is not always "nothing
 *  was started": when the guard trips on the OTHER chain door's reservation the answer is
 *  that door's outcome instead — see [`pendingClaims`] and the trip arm of
 *  [`launchTaskSession`], because a caller that reads `null` as a refusal will close a run
 *  another launch is standing on.
 *
 *  `startedNothing` is the third answer, and it is the one that is NOT a refusal: the
 *  destination said arriving here starts nothing (the Archive, ADR 0124 — and the same
 *  field `SAVE_ONLY` carries), the move happened, and no Session was launched. It is
 *  OPTIONAL, and that is measured rather than timid: every construction site already
 *  returns a full literal, so making it required reddens nothing today — but the ~14
 *  existing `{ sessionId, note }` literals in `taskLaunch*.test.ts` and
 *  `workflowChain.test.ts` keep compiling only while it stays optional.
 *  **Present-and-`true` is the only interesting value; absence means an ordinary
 *  launch-or-refusal.** `workflowChain.finishLink` reads it FIRST for exactly that
 *  reason: a `startedNothing` outcome has `sessionId: null` by construction, so a
 *  caller that tests `sessionId` first records a benign ordering as `launch_refused`.
 *
 *  `note` is a WARNING and never a failure — the Session started, the card exists.
 *  It is the "your Research column is gone" case, which is this repo's documented
 *  silent-green shape made visible: a configured effect that did not fire. */
export interface TaskLaunchOutcome {
  sessionId: string | null;
  note: string | null;
  /** The destination declared `launches: false`, so the move ran and no Session did. */
  startedNothing?: boolean;
  /** The link returned by a remote dispatch. It is not a local Session row. */
  remoteSession?: RemoteTaskSession;
}

/** A create's outcome: the card the server wrote, plus what the launch did. */
export interface TaskCreateOutcome extends TaskLaunchOutcome {
  task: TaskRow;
}

/** Nothing was started. */
const NOTHING: TaskLaunchOutcome = { sessionId: null, note: null };

/** The create that must NOT launch a Session — the New Task modal's save-only button.
 *
 *  It is a real destination rather than a `null` or a separate `launch: boolean`
 *  argument on purpose: the button still files the card in a column, so it still has
 *  a slug and a label, and the ONLY thing that differs from a launch is that nothing
 *  is started afterwards. `launches: false` says that directly.
 *
 *  `slug: "backlog"` is the seeded column it belongs to and it is NOT inert: the
 *  create still writes that column explicitly, which is what keeps a card out of
 *  "whatever happens to be first" on a Space whose board was reordered (pinned in
 *  `NewTaskDialog.test.tsx` as "files it in the backlog column, not the board's first
 *  column"). `onEnterSkill: null` is what makes `missingSkill` never refuse it.
 *
 *  `promptPrefix: null` for the same reason and a different mechanism: this constant
 *  is a literal, not a row, so there is no `stages.prompt_prefix` cell to read and no
 *  column-specific framing to carry. A save-only create starts no Session at all, so
 *  the field could not reach a message even if it held text — `null` says so rather
 *  than inventing prose for a button whose whole job is to start nothing.
 *
 *  NOTE the deliberate divergence from the plan this task was written against, which
 *  specified `slug: ""` with the save-only arm keyed on that empty string. An empty
 *  slug falls through to the board's FIRST column, which silently changes that pinned
 *  behaviour on any Space whose first column is not `backlog` — and `NewTaskDialog
 *  .test.tsx` is outside this task's owned file set, so the pin is not mine to
 *  rewrite. `launches` is the same decision spelled without a magic string. */
export const SAVE_ONLY: TaskLaunchDestination = {
  slug: "backlog",
  label: "Backlog",
  onEnterSkill: null,
  promptPrefix: null,
  launches: false,
};

/** Launches currently in flight, keyed by the thing being launched.
 *
 *  A module `Set` and not `useState`, for the reason `useAsyncAction`'s header
 *  records: a `guard` flag reads RENDERED state, so two clicks delivered inside one
 *  batch both get through. A double click on Research would otherwise start TWO
 *  Sessions and link both — the card would then read "2 sessions" for one intent.
 *
 *  Module scope means it survives a component unmount, which is what makes the
 *  guard hold when a modal closes mid-flight; `resetTaskLaunchInFlight()` below is
 *  the test seam, because `src/test/resetStores.ts` cannot reach a module `let`. */
const inFlight = new Set<string>();

/** A card whose launch a CLAIM owns: the reservation `consumeAdvanceAdvice` took, plus
 *  what that claim ends up doing.
 *
 *  The `settle` half is held by nobody but the claim, and it is resolved exactly once, in
 *  `carryOutClaim`'s `finally` — the same statement that releases the key. */
interface PendingClaim {
  /** What the claim did. `NOTHING` on every arm that launched nothing (a card read that
   *  failed, a card that is gone, a catalog read that fails, a launch that throws), and the
   *  real outcome on the arm that launched. A promise, never a turn — see the trip arm of
   *  [`launchTaskSession`] for why that distinction is the whole safety argument. */
  readonly outcome: Promise<TaskLaunchOutcome>;
  readonly settle: (outcome: TaskLaunchOutcome) => void;
}

/** The claims currently holding a card's key, keyed by the card.
 *
 *  WHY A MAP BESIDES THE `Set`. `inFlight` answers "is this card being launched?"; it cannot
 *  answer "and what did the launch that is holding it end up doing?", and that second
 *  question is the one the OTHER chain door has to ask before it decides whether a guard trip
 *  is news or a refusal. The two doors — `consumeAdvanceAdvice` (the model's own `mark_done`,
 *  rAF-deferred by `App.tsx`'s batcher) and the settle edge (`advanceWorkflowChainOnSettle`,
 *  deferred by NOTHING) — launch the same card for the same link, and since the claim began
 *  taking its reservation synchronously the claim can be the HOLDER across three IPC round
 *  trips while the settle trips the guard inside that window. Answering that trip with
 *  `NOTHING` said "nothing was started", which `finishLink` recorded as `launch_refused` and
 *  answered by CLOSING THE LIVE RUN: `workflow_runs`' no-open-run branch re-INSERTs the next
 *  link at `steps = 1` with `cost_usd` NULL, so `max_steps` and the cost ceiling restart per
 *  link — the spend bound failing open — beside a false "could not start a Session in X" in
 *  the transcript. With the holder registered, the two doors are one operation: the trip
 *  awaits the outcome and continues on the Session the other door started.
 *
 *  A module `Map` for the reason [`inFlight`] is one: it has to survive a component unmount,
 *  and `src/test/resetStores.ts` cannot reach module scope — hence
 *  [`resetTaskLaunchInFlight`]. */
const pendingClaims = new Map<string, PendingClaim>();

interface DeferredSettleClaim {
  taskId: string;
  spacePath: string;
  turnSeq: number;
  costBeforeTurnUsd: number | null;
}

/** Monotonic turn counter per Session, incremented on every `inTurn` false/undef -> true
 *  edge. Lets `sendLaunchMessage` tag the exact turn it owns so `consumeAdvanceAdvice`
 *  never double-dispatches a deferred claim that `sendLaunchMessage` already settles,
 *  even when the rAF batch arrives after `sendPrompt` resolves. */
const sessionTurnSeq = new Map<string, number>();
const launchOwnedTurn = new Map<string, number>();
const turnStartCostUsd = new Map<string, number | null>();
/** Deferred claims (`keep`, `compact`, or action-only `Pull next`) waiting for a
 *  non-launch turn (composer `send`, prompt queue flush, rewind, subagent follow-up)
 *  to settle. */
const deferredClaims = new Map<string, DeferredSettleClaim>();

function evictSessionTracking(sessionId: string): void {
  sessionTurnSeq.delete(sessionId);
  launchOwnedTurn.delete(sessionId);
  turnStartCostUsd.delete(sessionId);
  deferredClaims.delete(sessionId);
}

useSessions.subscribe((state, prev) => {
  if (state.inTurn === prev.inTurn) return;
  for (const sessionId of Object.keys(prev.inTurn)) {
    if (!(sessionId in state.inTurn)) {
      evictSessionTracking(sessionId);
    }
  }
  for (const sessionId of Object.keys(state.inTurn)) {
    const now = state.inTurn[sessionId];
    const was = prev.inTurn[sessionId];
    if (now === true && was !== true) {
      sessionTurnSeq.set(sessionId, (sessionTurnSeq.get(sessionId) ?? 0) + 1);
      deferredClaims.delete(sessionId);
      turnStartCostUsd.set(sessionId, sessionCostFigure(sessionId));
    } else if (now === false && was === true) {
      // `turnCompleted` writes `inTurn: false` and `stopReasons` in one `set()`, whereas
      // `resetStores` sets `inTurn: {}` (`now === undefined`), so checking `now === false`
      // fires only on genuine turn settles.
      const pending = deferredClaims.get(sessionId);
      if (!pending) continue;
      deferredClaims.delete(sessionId);
      if (launchOwnedTurn.get(sessionId) === pending.turnSeq && pending.turnSeq > 0) continue;
      const reason: StopReason = state.stopReasons[sessionId] ?? "end_turn";
      void carryOutDeferredSettle(sessionId, reason, pending);
    }
  }
});

/** A claim's registry entry: a promise plus the resolver only the claim holds. */
function newPendingClaim(): PendingClaim {
  let settle!: (outcome: TaskLaunchOutcome) => void;
  const outcome = new Promise<TaskLaunchOutcome>((resolve) => {
    settle = resolve;
  });
  return { outcome, settle };
}

/** Is a CLAIM holding this card's key right now? Test-only, for the same reason
 *  [`resetTaskLaunchInFlight`] exists: a module `Map` is not store state, and the property
 *  that matters — the entry exists BEFORE the claim's first `await` returns, and is gone on
 *  every arm after — cannot be observed from the outcome of a launch. */
export function hasPendingClaim(taskId: string): boolean {
  return pendingClaims.has(taskId);
}

/** Test-only: whether any per-session deferred-settle tracking map holds an entry
 *  for `sessionId` (used to verify eviction when a session is closed or deleted). */
export function hasTrackedSessionState(sessionId: string): boolean {
  return (
    sessionTurnSeq.has(sessionId) ||
    launchOwnedTurn.has(sessionId) ||
    turnStartCostUsd.has(sessionId) ||
    deferredClaims.has(sessionId)
  );
}

/** Test-only: clear the in-flight guard and the pending-claim registry (a module `Set` and
 *  `Map` are not store state). */
export function resetTaskLaunchInFlight(): void {
  inFlight.clear();
  pendingClaims.clear();
  sessionTurnSeq.clear();
  launchOwnedTurn.clear();
  turnStartCostUsd.clear();
  deferredClaims.clear();
  clearDeferredSettleState();
}

/** The destination column this Space actually has, and what to write.
 *
 *  Returns the slug to write, or `null` for "do not write a column". A card whose
 *  stored stage is already the destination is `null` too: `moveTask`'s own guard
 *  drops a same-column move silently, so firing it would be an IPC that provably
 *  does nothing.
 *
 *  Since ADR 0098 there is no "do not move it" arm for a chosen destination: the
 *  wanted slug is ALWAYS the destination, because the destination is a real row the
 *  caller painted a button for (the old `stageOfMode("discuss") === null` case — a
 *  mode with no column — cannot arise when the column is where the button came FROM).
 *
 *  `absent` reports the case the caller must surface: a destination was asked for and
 *  this Space's slice does not have it. `undefined` means "nothing to say".
 *
 *  It stays reachable rather than being deleted as "unreachable under #179", for two
 *  reasons this repo cares about. (1) An absent slice means NEVER LOADED, not "no
 *  columns", and neither proves the destination exists — guessing is a refused write
 *  and an error line under a click that succeeded. (2) The slice can go stale between
 *  painting the button and clicking it (a column deleted in another window), which is
 *  the same shape the detail modal's header argues about. The draft-create flow needs
 *  it too: a new card falls back to the board's FIRST column so a draft is never lost
 *  for want of a column.
 *
 *  `trusted` WAS D19's arm and it is now unconditional, so the parameter is gone. Every
 *  caller of `launchTaskSession` holds a `TaskLaunchDestination` — the `string` overload
 *  that could arrive holding nothing has been deleted — so an absent slice always means
 *  "the caller read this row out of the database and no board is mounted", which is the
 *  slice-free WRITE and not a note.
 *
 *  The SECOND refusal — a loaded slice that does not contain the slug, i.e. STALE — is
 *  deliberately NOT bypassed and is unchanged. It is the case `TaskDetailDialog` renders
 *  as a NOTE ("T3 stayed in `doing`") and not an error; collapsing the two would send
 *  that move to the server, where `Db::move_task` refuses it with `missing_stage` and the
 *  dialog shows a failure where it showed a note. A loaded slice is a slice this window
 *  can positively see is out of date, and no claim about a row can outrank that.
 *  `taskLaunch.test.ts` pins the note. */
function resolveStage(
  spacePath: string,
  task: TaskRow,
  destination: TaskLaunchDestination,
): { slug: string | null; absent?: true; sliceFree?: true } {
  const wanted = destination.slug;
  const columns = useTasks.getState().boardsBySpace[spacePath];
  // Absent board slice is "NEVER LOADED", not "no columns", and it does not prove the
  // destination column exists. But every caller of this function holds a row read out of
  // the DATABASE (`TaskLaunchDestination`, and the `string` overload that could arrive
  // holding nothing is deleted), so the honest answer is the slice-free WRITE: the row is
  // the evidence, and a board slice is by construction not mounted in the window an
  // unattended chain settles in.
  if (columns === undefined) {
    // F5: A card ALREADY in the destination needs no move, and the same-slug guard used to
    // sit BELOW this early return, so the slice-free arm asked for a move it could not
    // need. That is not merely a wasted round trip: `Db::move_task` never lists a column's
    // own slug in its own `next_slugs`, so under `board_strict = 1` the write is REFUSED,
    // a refusal out of the slice-free arm answers `null`, and `launchTaskSession` turns a
    // `null` into a throw and the chain into `launch_refused` — on a card sitting exactly
    // where the chain wanted it.
    //
    // `{ slug: null }` with NEITHER `absent` NOR `sliceFree` is the shape that makes a
    // no-op a no-op rather than a refusal: `slug === null` skips the move, so there is no
    // `landed !== slug` comparison to throw on, and the absence of `absent` means no
    // `missingColumnNote` — a column the card is already in is not a column this Space
    // lacks. The Session then starts on the `TaskRow` as held, which is the stage the card
    // is really in — exactly what the `<task stage>` block has to carry.
    //
    // And the loaded arm's identical guard below is deliberately NOT lifted up here: a
    // LOADED slice that lacks the column is the STALE case, and that one must keep its
    // note even when the stored slug matches — `TaskDetailDialog` renders the note, and
    // `workflowChain.finishLink` records it as `launch_refused`, both of which are the
    // honest reading of a slice this window can positively see is out of date. Only the
    // arm with NO slice to contradict changes.
    if (task.stageSlug === wanted) return { slug: null };
    // `sliceFree` is the mode the MOVE needs, not just this function's answer: with no
    // slice, `useTasks.moveTask`'s default arm refuses ("No board loaded for this
    // Space.") and a refusal here is a throw and a `launch_refused` on a write that
    // would have succeeded. So the caller is told which arm it is in rather than
    // re-deriving it from the store a second time.
    return { slug: wanted, sliceFree: true };
  }
  // A loaded slice without the slug is STALE, and stale is never trusted (above). THE
  // ORDER OF THIS CHECK AND THE ONE BELOW IS NOW PINNED, not prose: `keeps the note for a
  // loaded slice that lacks the column, even when the stored slug already matches` in
  // `taskLaunch.test.ts` seeds a LOADED slice with no `research`, a card whose stored slug
  // IS `research`, and a supplied destination, and requires the note. Swapping the two
  // checks keeps that case red — the same-slug guard would answer the no-`absent` shape
  // above and the note would vanish for a slice the window can see is out of date.
  if (!columns.some((c) => c.stage.slug === wanted)) {
    return { slug: null, absent: true };
  }
  if (task.stageSlug === wanted) return { slug: null };
  return { slug: wanted };
}

/** The sentence for a destination whose column this Space does not have.
 *
 *  Names the slug in backticks and lowercase on purpose: it is the slug the caller
 *  asked for, and the detail modal's test resolves the word in it. The sentence is
 *  byte-identical to the pre-#179 one and is pinned in THREE files — do not reword
 *  it as a side effect of touching this module. */
function missingColumnNote(task: TaskRow, wanted: string): string {
  return (
    `This Space has no \`${wanted}\` column, so T${task.number} stayed in ` +
    `\`${task.stageSlug}\`.`
  );
}

/** Refuse a launch whose skill the catalog does not have.
 *
 *  Returns `null` when the destination needs no skill or the catalog has it. The
 *  thrown error names the skill, because the operator's next action is "install that
 *  skill" and a message that does not say which one is not actionable.
 *
 *  The NAME now comes from the Stage row (`onEnterSkill`) rather than from a
 *  `switch`, which is what makes the refusal honest for a Space that configured its
 *  own Skill: the sentence names the skill the row actually asks for. A Stage with no
 *  Skill answers `null` first and never refuses. */
function missingSkill(
  destination: TaskLaunchDestination,
  catalogs: TaskLaunchCatalogs,
): Error | null {
  const skill = destination.onEnterSkill;
  if (skill === null) return null;
  const known = catalogs.skills.some((s) => s.name === skill);
  // A skill marked `disable-model-invocation` is still launchable: ADR 0036 drops
  // it from the Agent-offered tool list, but a `$name` Mention reaches it whenever
  // the mention grammar can carry the name, which is exactly this path.
  return known ? null : new Error(`This Space has no \`${skill}\` skill to load.`);
}

/** Decide whether a launch must INLINE the skill body or may send the bare token.
 *
 *  Default: send the token and let the model load it. The system prompt's
 *  `<available_skills>` section already instructs the model to load a skill BY
 *  NAME with `read_skill`, and the launch's own instruction line ("Let's work on
 *  Research.") names the Stage whose Skill is being asked for, which is a phrase the
 *  merged `research` Skill's description advertises, so the load is organic rather
 *  than a token the model has to decode.
 *
 *  Inlining `discuss` put 18 KB (and 12 KB for `research`) into every launch
 *  message. Worse, `expandMentions` APPENDS its block at the END of the text while
 *  `buildLaunchMessage` concatenates the `<task>` block AFTER the expansion, so the
 *  wire shape was `<skill>…</skill>` then `<task>…</task>`. `MessageBubble` renders
 *  through `splitMentionBlocks`, whose NO-LOSS rule refuses to parse when anything
 *  trails the last block, so it bailed and printed the whole skill as literal text
 *  in the user's own bubble — measured on a real launch: 0 blocks collapsed, 18,076
 *  of 18,076 characters raw.
 *
 *  Two cases still need the body inlined, and both are about the token route being
 *  UNAVAILABLE rather than merely unwelcome:
 *   - `disableModelInvocation` — `read_skill` REFUSES such a skill ("the Agent may
 *     not load it"), so a token would open a Session with no methodology and no
 *     error. Client-side inlining is the only route that reaches it, which is what
 *     `missingSkill`'s comment means by "a `$name` Mention reaches it … exactly this
 *     path". NOTE the consequence: in that case the raw-dump rendering still
 *     happens, because the block is still appended before the `<task>` block. That
 *     is the pre-existing shape, and it is a display wart on a path that must stay;
 *     the renderer's NO-LOSS rule is load-bearing for pasted-block cases
 *     (`skills.test.ts`) and was left alone deliberately.
 *
 *  There is deliberately no "name outside the `$` grammar" arm. The Skill name is
 *  whatever `stages.on_enter_skill` holds, and `missingSkill` already REFUSED any
 *  launch whose catalog has no exact-named row — so an unmatchable name can never
 *  reach here. An arm for it would be unreachable code pretending to be a guard.
 *
 *  The same argument is STRONGER than it was when the name came from the mode table:
 *  a user-typed Skill name is more likely to sit outside the grammar, and it still
 *  cannot get here, because the catalog row is the precondition for reaching this
 *  line at all. No new inlining logic arrives with a Stage-owned Skill (spec §6.2) —
 *  the bare-token route generalises for free.
 */
function shouldInlineSkill(
  destination: TaskLaunchDestination,
  catalogs: TaskLaunchCatalogs,
): boolean {
  const name = destination.onEnterSkill;
  if (name === null) return false;
  const skill = catalogs.skills.find((s) => s.name === name);
  // `undefined` cannot reach here either (the same guard), but inlining is the
  // safe answer for a catalog we cannot read, so it is not a panic.
  return skill?.disableModelInvocation ?? true;
}

/**
 * Open an EXISTING card as a Session: optionally move it, start a linked Session,
 * select it, and send the first message.
 *
 * Resolves what the launch did and REJECTS when the Session could not be started or
 * the prompt could not be sent — the caller renders that through `describeIpcError`.
 * A rejection after the Session exists leaves the Session live and listed: that is
 * the honest outcome, and the user can retry from the sidebar row.
 *
 * ## The destination is a ROW, and the row is the trust claim
 *
 * `destination` names the DESTINATION column, and it replaced a mode for the reason
 * ADR 0098 gives: the destination Stage IS the mode. Its row supplies the label the
 * instruction sentence names, the Skill the message loads, and the extra prompt the
 * message opens with — so the button a person clicked and the prompt that goes out
 * cannot disagree about what that column means.
 *
 *  - A **[`TaskLaunchDestination`]** (the auto-advance chain, both of its entry points,
 *    and both hand-clicked doors) is the caller declaring *I hold the row; there is no
 *    board here*. When the slice is absent the move still happens, through `taskMove`'s
 *    slice-free arm, because the row came out of the database and the slice is by
 *    construction unmounted in the window that settles. That is D19, and it is the
 *    reason `workflow_runs` held zero rows while 456 Sessions ran. A board surface that
 *    holds a row it read from the slice makes the same claim truthfully: the slice-free
 *    arm it unlocks is unreachable when a slice IS loaded, and the STALE case (a loaded
 *    slice lacking the column) is still refused and still noted.
 *
 * THE PARAMETER USED TO BE `string | TaskLaunchDestination`, and the `string` arm is
 * GONE. A bare slug meant "read the row off the board slice", which is right for a
 * click and was right for every click once — but under that signature it also derived
 * `supplied === null` (the old body spelled it `typeof toStageSlug === "string" ? null :
 * toStageSlug`), and `supplied` is the ONLY thing the `launches === false` arm reads,
 * because `launches` is what the CALLER declared and not a column field this module may
 * rebuild. So a bare slug aimed at the Archive started a Session INSIDE the Archive: no
 * type error, no test failure, no note. Measured at this HEAD before the change — `{ sessionId: "s",
 * startedNothing: undefined }` for `launchTaskSession(SPACE, task, "archive", …)` against
 * a board that holds an `archive` column.
 *
 * `supplied` is a REQUIRED `TaskLaunchDestination` now, so it is never `null` and never a
 * slug: the arm below reads `supplied.launches` with NO optional chain — a `?.` there
 * would read as a nullable the type forbids, which is the confusion this narrowing was
 * meant to end. The shape is pinned at compile time by `taskLaunch.test.ts`'s
 * `refuses a bare stage slug at the type level (the deleted overload)`.
 *
 * No production caller passed a bare slug any more (both board surfaces and both chain
 * doors hand over the whole destination), which is exactly why the arm was a hole rather
 * than a feature: a shape nobody uses, that a NEW caller can still reach by accident,
 * with the worst available consequence. Deleting it turns that silent runtime hole into
 * a compile error, which is the only kind of guard `tsc` can give here.
 *
 * It was ONE parameter with two shapes rather than a destination plus a
 * `trusted: boolean`, on the argument that two arguments can disagree — and that
 * argument survives the narrowing: a row either is held or it is not, and the type now
 * says it is.
 *
 * When a slice IS loaded, the slice's row wins even for a supplied destination — the
 * existing behaviour, byte for byte, and the right ordering: a mounted board is a
 * fresher read of `on_enter_skill` than an advice computed before the turn ran, and a
 * person watching that board should see the column they just edited take effect.
 */
export async function launchTaskSession(
  spacePath: string,
  task: TaskRow,
  supplied: TaskLaunchDestination,
  catalogs: TaskLaunchCatalogs,
  options?: {
    select?: boolean;
    sessionMode?: SessionHandoffMode;
    reuseSessionId?: string | null;
    followUpActionId?: string | null;
    originSessionId?: string | null;
    costDeltaUsd?: number | null;
    target?: RemoteTargetSummary | null;
  },
): Promise<TaskLaunchOutcome> {
  // The parameter IS the trust claim (see the header): holding the row is the whole
  // declaration, so `trusted` and `sliceFree` are no longer derived from an argument's
  // SHAPE — there is only one shape, and it is the trusted one.
  const wantedSlug = supplied.slug;
  const stage = useTasks.getState().boardsBySpace[spacePath]?.find(
    (c) => c.stage.slug === wantedSlug,
  )?.stage;
  // Two readings, in this order, and each is the honest one for its case:
  //  - the SLICE's row: what the board on screen renders, and what a click meant;
  //  - else the SUPPLIED row: the `StageDto` Rust read from the database, which is the
  //    whole reason this launch can happen with nothing mounted.
  //
  // There used to be a THIRD — a Skill-less destination labelled with the slug, for a
  // caller that held neither. It is gone because the caller always holds a row now, and
  // a fallback nothing can reach is not a guard, it is a second answer waiting to be
  // wrong. The label/skill/prefix it invented-by-absence were the same reading
  // `resolveStage`'s `absent` arm already refuses to launch on.
  //
  // This is the read that makes the Stage editor's "extra prompt" field mean
  // something: it is the same `boardsBySpace` slice the board renders, so the text a
  // person typed into a column's row reaches the Session that column starts, with no
  // second owner and no fetch. What it deliberately does NOT do here is decide
  // anything about auto-advance — the advice decided it, and this module's job ends at
  // "the prefix reaches the message".
  const destination: TaskLaunchDestination = stage
    ? {
        slug: wantedSlug,
        label: stage.label,
        onEnterSkill: stage.onEnterSkill,
        promptPrefix: stage.promptPrefix,
      }
    : supplied;
  const refusal = missingSkill(destination, catalogs);
  if (refusal !== null) throw refusal;
  // Guarded on the CARD id and not per-destination: launching two buttons against one
  // card at once is the same double-Session outcome the guard exists for.
  //
  // ── THE GUARD TRIP IS NOT ALWAYS A REFUSAL, and telling the two apart is what this arm
  // does. THE INVARIANT: a guard trip caused by the OTHER CHAIN DOOR is not a refusal, and
  // must never close the run.
  //
  // Two doors launch the same card for the same link — the model's own `mark_done` claim,
  // and the settle edge — and the claim holds this key across three IPC reads. When the
  // settle trips on that key, `NOTHING` used to be the answer, and `NOTHING` asserts
  // "nothing was started". `finishLink` reads `{ sessionId: null }` as `launch_refused` and
  // CLOSES the run, which hands the next link a fresh `steps = 1` and a NULL `cost_usd` —
  // `max_steps` and the cost ceiling restarting per link, the spend bound failing open —
  // plus a transcript line saying a Session could not be started in a column where one had
  // just started. So the arm now asks who holds the key: a registered claim answers with
  // its own outcome, and the chain continues on the Session the claim started.
  //
  // THE AWAIT IS SAFE, and the safety is specific. It waits on the claim's OUTCOME, which
  // `carryOutClaim` settles in its `finally` — after its reads and its launch, never after
  // its TURN (`startAndSendLinked` dispatches the first message with a `void` of its own and
  // releases the launch there). That is the same boundary `finishLink` itself respects: the
  // `ask`-gate deadlock both headers record is a TURN that never settles under a view with
  // no renderer for its gate, and three IPC reads plus a dispatch cannot produce one.
  //
  // A trip with NO claim behind it keeps the old answer, because there the old answer is
  // true: nothing else is launching this card and nothing was started. That is a genuine
  // refusal — a double click, or a claim that already finished — and `finishLink` still
  // refuses it and still closes, so the run does not leak into the next chain.
  if (inFlight.has(task.id)) {
    const holder = pendingClaims.get(task.id);
    if (holder === undefined) return NOTHING;
    // The other door owns this card. Hand back what it does — including its `null`, because
    // a claim whose reads failed genuinely launched nothing and that IS a refusal this side
    // must still record.
    return await holder.outcome;
  }
  inFlight.add(task.id);
  // ONE-SHOT, and the one-shot is the point. The guard is released at the dispatch (the
  // callback below) and this `finally` is the safety net for every arm that returns before
  // it. Without the flag, the net would delete the key a SECOND launch had legitimately
  // taken in the meantime — which is exactly what happens on a chain: the parent releases
  // at the dispatch, the chain's launch of the same card takes the key, and the parent's
  // `finally` then fires once the badge refetch lands and clears a guard it no longer owns.
  // Deleting a key you do not hold is how a guard becomes a hole.
  let guardHeld = true;
  const releaseGuard = (): void => {
    if (!guardHeld) return;
    guardHeld = false;
    inFlight.delete(task.id);
  };
  try {
    const { slug, absent, sliceFree } = resolveStage(
      spacePath,
      task,
      destination,
    );
    let note: string | null = null;
    /** Did the predecessor's move get SKIPPED? See the `absent` arm: a skip still lets
     *  the Session start (a pinned contract on three surfaces) but it does not authorize
     *  the chain's next link. */
    let moveSkipped = false;
    if (slug !== null) {
      // THE MOVE IS CHECKED, not assumed. `useTasks.moveTask` never rejects — a refusal
      // reverts the optimistic paint, lands the sentence in `error` and RESOLVES, because
      // that is what a drop handler needs. It now also ANSWERS with the column the card is
      // in, and that is the half this call site needs: a backend refusal (`StrictMoveRefused`
      // under `board_strict`, or a destination that vanished from the slice) used to fall
      // straight through to a Session whose `<task stage="…">` block named the column the
      // card had just been told it could not enter — and the `error` line that would have
      // surfaced it renders only if a board or a canvas happens to be mounted, which an
      // unattended auto-advance chain is precisely not. Throwing is the honest arm:
      // `workflowChain.finishLink` maps a throw to `launch_refused`, so the chain closes
      // with a sentence instead of launching a lie. For a human click the cost is an error
      // line on a click that would otherwise have started a Session on a stale stage.
      //
      // `sliceFree` selects the OTHER arm of the same verb (D19): no slice exists, so the
      // write goes ahead with no optimistic paint and no revert, and the answer is
      // `toStageSlug` or `null`. The check below still applies unchanged — a `null` out of
      // that arm is a REFUSED write, and launching on it would be the same lie.
      const landed = await useTasks
        .getState()
        .moveTask(spacePath, task.id, slug, sliceFree ? NO_BOARD : BOARD_REQUIRED);
      if (landed !== slug) {
        throw new Error(
          `This Space would not move the card into \`${slug}\` — it is in ` +
            `\`${landed ?? "(a column this window cannot read)"}\`.`,
        );
      }
    } else if (absent) {
      note = missingColumnNote(task, destination.slug);
      // THE CARD DID NOT MOVE, so the chain's next link is not authorized — and that is
      // a narrower claim than "this launch failed".
      //
      // A SKIP is not a REFUSAL. The move above THROWS when `moveTask` reports the card
      // landed somewhere else, because a refusal means the write was turned down; an
      // ABSENT column means there was nowhere to write and the card is simply still
      // where it was. Two pinned tests assert exactly that contract — the note survives,
      // the Session still starts, and `TaskDetailDialog` renders the note in
      // `text-foreground` as a success-with-a-caveat — so a throw here would have broken
      // three surfaces to fix one.
      //
      // What IS fixed is the follow-up. This used to FALL THROUGH to
      // `runFollowUpPullNext` at all three sites below, so a skipped move still pulled a
      // card into a Stage this window cannot name, off a predecessor that never moved.
      // `moveSkipped` is the flag that says so, and all three sites read it.
      moveSkipped = true;
    }
    // ── THE DESTINATION SAID ARRIVING HERE STARTS NOTHING (ADR 0124).
    //
    // The move above has definitely happened by now — and that is the arm's whole
    // position: it sits AFTER the `landed !== slug` throw, because a refused move is a
    // failure whatever the destination intended, and softening it here would report an
    // archive that never happened (`launchTaskSession`'s throw is what makes
    // `workflowChain.finishLink` record `launch_refused`). It sits BEFORE
    // `startAndSendLinked`, because a Session running against a card the person just
    // filed in the Archive is the one thing the feature exists to prevent.
    //
    // It reads `supplied` and NOT the resolved `destination`, and that is the whole
    // subtlety. When a board slice is mounted, `launchTaskSession` rebuilds the
    // destination from the slice's row — correct for the three fields that go into the
    // MESSAGE (label, Skill, extra prompt: a mounted board is a fresher read, the
    // documented precedence) and wrong for this one, because `launches` is not a column
    // field a person edits. It is what the CALLER declared, so it survives the rebuild
    // by being read off the declaration. `SAVE_ONLY` reaches this arm through the same
    // line as the Archive does: one mechanism, three users — `SAVE_ONLY`, the Auto-chain
    // (whose `launches` comes from Rust's `startsNothing`), and the destination
    // `lib/workflowGraph` builds for a hand-clicked pill or step button that resolves to
    // the Archive. All three hand it in as the destination parameter; that is what every
    // launch surface passes, and it is the reason the bare-slug overload is gone rather
    // than merely unused.
    //
    // `note` travels with the answer. A `launches: false` destination whose column the
    // loaded slice lacks says both true things — nothing started, and the column this
    // Space does not have — rather than dropping the warning the caller already earned.
    if (supplied.launches === false) {
      if (options?.followUpActionId && !moveSkipped) {
        void runFollowUpPullNext({
          spacePath,
          actionId: options.followUpActionId,
          originSessionId: options.originSessionId ?? options.reuseSessionId ?? "",
          // The card whose turn is stepping, so the loop's ceiling is judged against the
          // WHOLE task-run's spend and not one Session's turn.
          originTaskId: task.id,
          costDeltaUsd: options.costDeltaUsd ?? null,
          launchPulledTask: (sp, pulledTask, dest, cats) =>
            launchTaskSession(sp, pulledTask, dest, cats, {
              select: false,
              // THE PULL-NEXT CONTRACT IS A FRESH SESSION, and this is where it was
              // being INFERRED instead of stated. All three callbacks passed only
              // `select: false`, so `options.sessionMode` was `undefined` and the
              // graph-edge inference below ran on the PULLED card's Stage: a `keep` or
              // `compact` edge there resumed that card's OLD Session, which is a
              // different card's context arriving in a loop that just selected it.
              sessionMode: "new",
            }),
        });
      }
      return { sessionId: null, note, startedNothing: true };
    }
    const movedTask = slug !== null ? { ...task, stageSlug: slug } : task;
    if (options?.target) {
      const launched = await dispatchRemoteLaunch(
        spacePath,
        movedTask,
        destination,
        catalogs,
        options.target,
      );
      return launched;
    }
    let effectiveMode: SessionHandoffMode = options?.sessionMode ?? "new";
    if (options?.sessionMode === undefined) {
      // THE GRAPH IS READ, NOT MERELY PEEKED AT. `graphBySpace` is populated by
      // `useWorkflowGraph.load`, and the Tasks board NEVER loads it — it loads the board.
      // So after a restart, opening Tasks directly and clicking a hand-off left
      // `graph` `undefined`, `matchedEdge` never resolved, and a stored `keep` or
      // `compact` connection SILENTLY started a fresh session: the rule existed in the
      // database and this read could not see it. `load` is the same verb the canvas and
      // the chain call, it is idempotent, and it resolves to `null` rather than throwing
      // on a Space this window cannot read — so a failed read costs the hand-off mode
      // (the shipped `"new"`) and nothing else.
      let graph: WorkflowGraphDto | undefined =
        useWorkflowGraph.getState().graphBySpace[spacePath];
      if (graph === undefined) {
        graph = (await useWorkflowGraph.getState().load(spacePath)) ?? undefined;
      }
      const matchedEdge = graph?.edges.find(
        (e) =>
          e.sourceKind === "stage" &&
          e.sourceId === task.stageSlug &&
          e.targetKind === "stage" &&
          e.targetId === destination.slug,
      );
      if (matchedEdge) effectiveMode = matchedEdge.sessionMode;
    }

    if (effectiveMode === "keep" || effectiveMode === "compact") {
      let targetSessionId = options?.reuseSessionId ?? null;
      if (!targetSessionId) {
        const boardCols = useTasks.getState().boardsBySpace[spacePath] ?? [];
        const card = boardCols
          .flatMap((c) => c.tasks)
          .find((t) => t.task.id === task.id);
        const links = card?.sessions ?? [];
        targetSessionId = links.length > 0 ? links[links.length - 1].sessionId : null;
      }
      if (targetSessionId) {
        const sessionsState = useSessions.getState();
        let liveInfo = sessionsState.sessions.find(
          (s) => s.sessionId === targetSessionId,
        );
        if (!liveInfo) {
          try {
            liveInfo = await sessionsState.resumeSession(targetSessionId);
          } catch {
            liveInfo = undefined;
          }
        }
        if (liveInfo) {
          await updateTaskSessionStage(task.id, targetSessionId, movedTask.stageSlug);
          void useSessions.getState().refreshTaskNumbers();
          if (effectiveMode === "compact") {
            try {
              await compactSession(
                targetSessionId,
                handoffInstructionsFor(task.stageSlug, destination.slug),
              );
            } catch {
              useSessions
                .getState()
                .addSystemLine(
                  targetSessionId,
                  "Could not compact this Session (continuing in the existing Session).",
                );
            }
          }
          if (options?.select ?? true) {
            useSessions.getState().setActiveSession(targetSessionId);
          }
          releaseGuard();
          // THE CARD'S ARTIFACT KEYS, which the fresh-Session path already passes
          // (`artifactKeysFor(spacePath, task.id)`) and the reuse path did not. The
          // parameter defaults to `[]`, so a reused Session launched a handoff with the
          // `<artifacts>` line suppressed — the same card arriving with less context
          // because of which door it came through, and session mode is not a fact about
          // the card.
          void sendLaunchMessage(
            liveInfo,
            movedTask,
            destination,
            catalogs,
            artifactKeysFor(spacePath, task.id),
          );
          if (options?.followUpActionId && !moveSkipped) {
            void runFollowUpPullNext({
              spacePath,
              actionId: options.followUpActionId,
              originSessionId: targetSessionId,
              originTaskId: task.id,
              costDeltaUsd: options.costDeltaUsd ?? null,
              launchPulledTask: (sp, pulledTask, dest, cats) =>
                launchTaskSession(sp, pulledTask, dest, cats, {
                  select: false,
                  sessionMode: "new",
                }),
            });
          }
          return { sessionId: targetSessionId, note };
        }
      }
    }

    const launched = await startAndSendLinked(
      spacePath,
      movedTask,
      destination,
      catalogs,
      () => releaseGuard(),
      options,
    );
    if (options?.followUpActionId && !moveSkipped) {
      void runFollowUpPullNext({
        spacePath,
        actionId: options.followUpActionId,
        originSessionId: options.originSessionId ?? launched.sessionId ?? "",
        originTaskId: task.id,
        costDeltaUsd: options.costDeltaUsd ?? null,
        launchPulledTask: (sp, pulledTask, dest, cats) =>
          launchTaskSession(sp, pulledTask, dest, cats, {
            select: false,
            sessionMode: "new",
          }),
      });
    }
    return { sessionId: launched.sessionId, note };
  } finally {
    // Idempotent, and it still has a job: every arm that returns before the dispatch
    // (a refused move, a rejected `startTaskSession`) leaves here without having run the
    // callback above, and a guard that survived a failure would make the card permanently
    // un-launchable.
    releaseGuard();
  }
}

/** The SECOND entry point into the chain: the **claim** path.
 *
 * ## What it is
 *
 * The model's own `mark_done` call answers with a launch instruction, and that answer
 * arrives in this window as a `tool_call_update` frame whose `rawOutput.details` carries
 * `advanceAdvice`. This function is what the app's session-update batcher hands those
 * frames to. It reads the advice, and if it says "advance", it launches — through
 * [`launchTaskSession`], the one owner of move-then-start-then-send, which is what makes
 * the chain's move the human's drag rather than a third meaning of "a move"
 * (ADR 0119 §6).
 *
 * ## Why this is a separate entry point and not part of the settle
 *
 * Because the claim is the moment the decision was made, and the settle edge is a
 * fallback for the case where nobody consumed it (D14's accepted cost). Both ask the
 * same Rust decider and both hand the same destination to the same executor, so they
 * cannot disagree about WHERE to go.
 *
 * WHAT RUST'S DEDUPE DOES NOT DO — and this header used to claim that it did. It does
 * not make the pair safe. `alreadyLaunched` is a DATABASE read, so it can only ever
 * stop the launch that runs after the other one has already STARTED and been recorded.
 * That covers the ordering this function was written for — claim first, settle second,
 * where the settle asks and is answered `already_advanced`, which is why a consumed
 * claim makes the settle a silent no-op. It does NOT cover the other ordering, which is
 * the one this tree produces: the advice is consumed from inside `App.tsx`'s
 * `requestAnimationFrame` callback (`batchSessionUpdates.ts` invokes `onAdvice` inside
 * the scheduled function), while the settle edge fires the instant `await
 * sendPrompt(...)` resolves and is deferred by NOTHING. A settle that wins that race has
 * launched AND RELEASED before the queued frame runs — `launchTaskSession` releases at
 * the dispatch — so the claim arrives at a free guard and at a `task_sessions` table
 * nobody has read since. Rust cannot refuse a launch that has not happened yet. The
 * safety in THAT direction is the reservation below: the claim takes the card's key
 * synchronously, on the same key `launchTaskSession` guards on, which makes the two
 * paths mutually exclusive in either order and costs no extra IPC to ask.
 *
 * ## THE SEAM, and why it is `App.tsx`'s batcher callback
 *
 * Two earlier drafts put this in `sessions.ts`, and both were wrong for the same class
 * of reason: the reducer has TWO store call sites, the singular `applySessionUpdate` and
 * the plural `applySessionUpdates`, and **the plural is the live path** — `App.tsx` builds
 * `createBatchedSessionUpdate((items) => useSessions.getState().applySessionUpdates(items),
 * requestAnimationFrame)` and feeds EVERY `session-update` into it. The singular action's
 * only production caller is `addSystemLine`. A seam in the singular action would never
 * see a live `tool_call_update`: the headline clause would have no channel while every
 * mocked test stayed green — the exact "looks configured, does nothing" failure this
 * feature exists to remove. `App.tsx`'s callback is outside every `set` updater, so the
 * StrictMode double-invoke objection that closed the in-updater option does not bind it,
 * and it is already fire-and-forget.
 *
 * ## `void`ed, never awaited — the same deadlock, one level deeper
 *
 * `sendPrompt` resolves on `agent_settled`; the merged `research` Skill ends its turn on
 * an `ask` gate; `AskQuestionCard` renders only under `ChatStream`; and `App`'s view
 * ternary renders the board INSTEAD of `ChatStream`. This function is called from inside
 * the turn that is still running, so awaiting a launch here would hold the turn on a gate
 * that has no renderer. Nothing upstream awaits, so **a rejection would be reported
 * nowhere** — and that is not a hypothetical, it is what this path used to do: the only
 * `try` in `carryOutClaim` wrapped the launch, while `getTask` and the two catalog reads
 * sat outside it, so an IPC failure on a read vanished. The reporting is therefore in
 * TWO layers, and both are load-bearing rather than decoration: the body's own `try`
 * covers every `await` it makes (a read that fails is recorded, not lost), and the
 * `.catch` on the dispatch below is the belt for the one failure the body cannot report
 * — a throw from the reporter itself.
 *
 * ## Why the catalogs are fetched here
 *
 * `launchTaskSession` expands `$skill` Mentions against `catalogs.skills`, and
 * `useSkillCatalog` is a HOOK whose promise cache is module-private — there is no
 * non-hook accessor, and this path runs with no component mounted at all. So the two
 * catalog calls are made directly. They are two IPC round trips on a path that already
 * costs two (`mark_done` itself, and the launch), on a frame that arrives at most once
 * per turn, for a launch that cannot be built without them. A wrong `skills` list is not
 * a degraded launch either: `missingSkill` REFUSES it, which is the correct outcome for a
 * catalog this path cannot read.
 *
 * Returns whether it dispatched. `false` covers every silent arm at once — not an advice
 * frame, an advice that does not advance, an advice already launched by its own claim, a
 * card that is gone, a card whose launch is ALREADY in flight (the reservation above, held
 * by the settle path or by a click) — and the caller does not care which, because all five
 * mean "nothing for you to do". A held reservation is the one arm that is not merely silent
 * but informative, and it is still not the caller's to report: the launch that holds the key
 * owns the outcome. THE MIRROR OF THAT SENTENCE IS THE LOAD-BEARING HALF — when THIS path is
 * the holder, the key it holds is read by the settle's launch, and what the settle gets must
 * be that outcome rather than a refusal, or the chain closes a run its own claim is standing
 * on. That is what [`pendingClaims`] carries; see the trip arm of [`launchTaskSession`].
 *
 * `sessionId` is the Session the FRAME arrived on, which the batch item already carries.
 * It is not derived from the advice: the advice names the card it decided for, and the
 * transcript a refusal belongs in is the one the person is watching — the claimant's.
 *
 * ## SYNCHRONOUS, and it is not a style choice
 *
 * This is called for EVERY item of EVERY frame — ~1000 times a second on a thinking
 * model. An `async` function allocates a promise per call no matter how early it
 * returns, so the guard is a plain function that bails on a string compare and only
 * reaches an `async` helper once a frame has actually carried an instruction. That
 * happens at most once per turn.
 */
export function consumeAdvanceAdvice(
  sessionId: string,
  update: AcpSessionUpdate,
): boolean {
  const advice = readAdvanceAdvice(update);
  if (advice?.deferred) {
    if (!advice.advance || advice.taskId == null || advice.spacePath == null) return false;
    const turnSeq = sessionTurnSeq.get(sessionId) ?? 0;
    // Turns started by `sendLaunchMessage` already run `advanceWorkflowChainOnSettle`
    // when their `sendPrompt` resolves — stand down so we never double-settle, even if
    // this rAF frame lands after `turnCompleted`.
    if (launchOwnedTurn.get(sessionId) === turnSeq && turnSeq > 0) return false;
    const pending: DeferredSettleClaim = {
      taskId: advice.taskId,
      spacePath: advice.spacePath,
      turnSeq,
      costBeforeTurnUsd: turnStartCostUsd.get(sessionId) ?? null,
    };
    const sessionsState = useSessions.getState();
    if (sessionsState.inTurn[sessionId] === true) {
      deferredClaims.set(sessionId, pending);
    } else {
      // Late-rAF race: `turnCompleted` fired before this `tool_call_update` frame landed.
      const reason: StopReason = sessionsState.stopReasons[sessionId] ?? "end_turn";
      void carryOutDeferredSettle(sessionId, reason, pending);
    }
    return true;
  }
  const destination = advice === null ? null : destinationOf(advice);
  const taskId = advice?.taskId;
  const spacePath = advice?.spacePath;
  const followUpActionId = advice?.followUpActionId ?? null;
  if (destination === null || taskId == null || spacePath == null) return false;
  // THE RESERVATION, taken HERE and not inside `carryOutClaim`, and taken SYNCHRONOUSLY —
  // no `await` may sit between the decision above and the `add` below (pinned by a source
  // scan in `taskLaunch.claim.test.ts`, because a doc-comment cannot hold a timing rule).
  // It is the SAME key `launchTaskSession` guards on, and it is what makes the claim and
  // the settle mutually exclusive: the settle path funnels through that executor too, so
  // whichever of the two gets here first holds the card's key across its own launch, and
  // the other does not launch. Deferred by one microtask this would be worthless, because
  // the asymmetry it defends against is between a rAF-deferred claim and an UNDEFERRED
  // settle — see the header. And it cannot be replaced by a check of
  // `advice.alreadyLaunched`: the claim's own advice carries `alreadyLaunched: false` by
  // construction (the dedupe matches a `task_sessions` row, and this launch has not written
  // one yet), so a gate there would be a gate that never closes.
  //
  // A trip is a RETURN of `false` and not an error: an in-flight launch of this card IS the
  // launch this advice wanted. WHAT HOLDING THE KEY COSTS, and it is the reason the registry
  // below exists at all: this reservation made the claim the HOLDER across three IPC reads,
  // and the party turned away inside that window is the settle — whose refusal is not a
  // transcript line but a CLOSED RUN. So being the holder obliges the claim to answer for
  // what it did.
  if (inFlight.has(taskId)) return false;
  inFlight.add(taskId);
  // THE REGISTRY, in this same synchronous block and on the same tick as the `add` above —
  // pinned positionally by a source scan in `taskLaunch.claim.test.ts`, because the entry is
  // only worth having if the other chain door can find it while the key is held. An entry
  // written a microtask later would be invisible to a settle that trips the guard inside the
  // window, and the window is exactly what this is for. The entry is what lets
  // `launchTaskSession`'s trip arm answer "here is what the holder did" instead of `NOTHING`,
  // which is what stops the settle from refusing a launch that succeeded and closing a live
  // run — see [`pendingClaims`].
  const claim = newPendingClaim();
  pendingClaims.set(taskId, claim);
  // OWNERSHIP TRANSFERS TO `carryOutClaim` HERE, and that function's `finally` is its
  // one-shot net for every arm it can exit through — a `getTask` rejection, a card that is
  // gone, a catalog read that fails, a launch that refuses, and a launch that fails with
  // its own reporter. A key dropped on any of those arms makes the card un-launchable by a
  // chain for the life of the app, which is a worse failure than the double launch this
  // closes, so the arms are pinned one by one in `taskLaunch.claim.test.ts`.
  //
  // THE BELT. `carryOutClaim` reports its OWN failures — every `await` it makes sits in
  // a `try` that records the failure in the claimant's transcript — so reaching this
  // `catch` means the reporter itself threw (a store action that rejects while it is
  // appending the line). It is `console.error` and nothing more, and that is deliberate:
  // reporting through the same mechanism that just failed would be a rejection raised
  // from inside the handler for it, which is an unhandled rejection wearing a `.catch`.
  // The belt's job is that the failure is LOUD somewhere rather than nowhere.
  void carryOutClaim(sessionId, spacePath, taskId, destination, claim, followUpActionId).catch((err: unknown) => {
    console.error(
      `The advance advice for ${taskId} failed, and the failure could not be recorded ` +
        `in the Session it was claimed in:`,
      err,
    );
  });
  return true;
}

/** The claim path's async half: read the card, read the catalogs, dispatch. Split from
 *  the guard above so the hot path allocates nothing.
 *
 *  EVERY `await` here is inside the `try`, and that is the fix rather than a style.
 *  `getTask` and the two catalog reads are raw `invoke` wrappers, and the version of
 *  this function that wrapped only the launch lost their rejections entirely: nothing
 *  upstream awaits this promise, so the launch was gone with no console line and no
 *  transcript line. A read this path cannot make is a launch it cannot make, and the
 *  claimant's Session is where that fact belongs — the board may not be mounted.
 *
 *  It also OWNS THE REGISTRY ENTRY the guard above registered: the `finally` below settles
 *  it with whatever this claim did and removes it on every arm — REMOVES IT, THAT IS, IF THE
 *  MAP STILL HOLDS THIS CLAIM under the card's key, which a later claim for the same card
 *  can have displaced. See the identity guard at the removal itself. */
async function carryOutClaim(
  sessionId: string,
  spacePath: string,
  taskId: string,
  destination: TaskLaunchDestination,
  claim: PendingClaim,
  followUpActionId: string | null = null,
): Promise<void> {
  // What the other chain door is waiting on. Every arm that did not launch leaves this at
  // `NOTHING` — an honest `null`, because nothing WAS started and a step that started
  // nothing is a refusal `finishLink` must still record — and the launch arm replaces it.
  let outcome: TaskLaunchOutcome = NOTHING;
  // THE ONE-SHOT NET for the reservation `consumeAdvanceAdvice` handed to this function,
  // and the one-shot is the point (the same shape `launchTaskSession` uses for its own
  // guard, for the same reason). Every arm that exits this function passes through the
  // `finally` below: a `getTask` rejection, a card the database does not have, a catalog
  // read that fails, a launch that refuses, and a launch that fails with its own reporter
  // thrown. A key leaked on any of them makes the card un-launchable by any chain for the
  // rest of the app's life — strictly worse than the double launch the reservation exists
  // to prevent — and the flag is what keeps the net from deleting a key this function no
  // longer owns once the launch has taken it (see the hand-off at the call below).
  let claimGuardHeld = true;
  const releaseClaimGuard = (): void => {
    if (!claimGuardHeld) return;
    claimGuardHeld = false;
    inFlight.delete(taskId);
  };
  try {
    // The card, read fresh. `launchTaskSession` needs the `TaskRow` (its `<task>` block,
    // its number, its stored stage), and the claim path has never held one. `null` is a
    // real answer — the card is gone — and launching on a fabricated row would put a
    // `<task number>` on the wire that names a card the database does not have.
    const task = await getTask(taskId);
    if (task === null) {
      console.error(
        `An advance advice named ${taskId}, which this window cannot read — nothing launched.`,
      );
      return;
    }
    const [skills, agents] = await Promise.all([
      listSkills(spacePath),
      listAgentDefinitionsForSpace(spacePath),
    ]);
    // DISPATCHED, NOT AWAITED, for the deadlock the header records. The outcome is
    // observed (a refusal is a fact a person needs, and this frame's transcript is the one
    // surface guaranteed to be on screen) and the TURN is never waited on.
    //
    // THE RESERVATION IS HANDED OVER HERE, one statement before the call, and the hand-off
    // is atomic in the only sense that matters: `releaseClaimGuard()` and the `launchTaskSession`
    // call sit in the same synchronous turn, and `launchTaskSession` takes the card's key
    // at the top of its own body (`inFlight.add(task.id)`), so no other launch can slip
    // between the release and the re-take. It has to be a hand-off rather than a hold
    // because the executor guards on the SAME key the claim reserved.
    //
    // SINCE THE REGISTRY LANDED, THIS RELEASE IS WHAT KEEPS THE PATH LIVE RATHER THAN MERELY
    // CORRECT. Walking into `launchTaskSession` while still holding the key would no longer
    // be a self-refusal — the trip arm would find THIS claim in `pendingClaims` and await
    // `claim.outcome`, which is settled in the `finally` below, which that await would be
    // standing in front of. A permanent deadlock, on the hot path, for every card that ever
    // claimed. Do not "simplify" the hand-off into a hold.
    //
    // Releasing first is also leak-proof in the arm where the executor never reaches its
    // `add` (a `missingSkill` refusal throws above it): a released key is free for the next
    // launch, never stranded, and the one-shot below makes this function's `finally` a no-op
    // for a key it no longer owns — the exact mistake `launchTaskSession`'s own one-shot
    // exists to prevent.
    releaseClaimGuard();
    try {
      // THE OUTCOME IS CAPTURED, and it is what the other chain door gets. Awaiting the
      // launch (not its turn — `startAndSendLinked` resolves at the dispatch) is what makes
      // the hand-back a fact rather than a guess.
      outcome = await launchTaskSession(
        spacePath,
        task,
        destination,
        { skills, agents },
        {
          select: false,
          followUpActionId,
          originSessionId: sessionId,
        },
      );
    } catch (err) {
      console.error(`The advance advice could not be carried out for ${taskId}:`, err);
      // THE REPORTER IS GUARDED, and the guard is what keeps the diagnosis truthful
      // rather than merely loud. This `addSystemLine` used to sit unguarded INSIDE the
      // outer `try`, so a transcript write that threw fell into the OUTER catch — which
      // prints "could not be read (the card, the skills or the agents)" and appends
      // "nothing launched; the card stayed where it was". Both halves are false on this
      // path: every read succeeded, and the card may have moved before the start failed.
      // Re-wording the outer sentence instead would have made it vaguer for the READ
      // case, which is where it is exactly right, so the guard goes here: the launch
      // failure keeps its own sentence, the read failure keeps its own, and a failed
      // report is reported by the same belt as any other unreportable failure.
      try {
        useSessions
          .getState()
          .addSystemLine(
            // The Session the CLAIM was made in — the turn this frame belongs to, and the
            // transcript the person is actually watching. Not the Session the advice
            // launched: a refusal to move is news about the turn that just asked.
            sessionId,
            `The card was not moved to \`${destination.label}\` — ` +
              `${describeIpcError(err)} (\`launch_refused\`).`,
          );
      } catch (reportErr) {
        // Same shape as the dispatch's `.catch` below, and for the same reason: a
        // rejection raised inside the handler for a rejection is an unhandled rejection
        // wearing a `.catch`, and it must not reach the outer arm and be re-diagnosed as
        // a failed read.
        console.error(
          `The advance advice for ${taskId} failed, and the failure could not be recorded ` +
            `in the Session it was claimed in:`,
          reportErr,
        );
      }
    }
  } catch (err) {
    // A READ failed, so there was no launch to refuse. Reached ONLY by the reads now
    // that the inner report is guarded: a launch failure whose transcript write threw is
    // reported by the inner `catch`'s own belt and never falls through to this sentence,
    // which would call a failed launch a failed read. Recorded the way this file
    // records everything it cannot rethrow — a line in the Session it failed in — and
    // the sentence says the operative half: nothing was launched, so the card is where
    // it was and the person can move it themselves.
    console.error(
      `The advance advice for ${taskId} could not be read (the card, the skills or the ` +
        `agents):`,
      err,
    );
    useSessions.getState().addSystemLine(
      sessionId,
      `The auto-advance chain could not launch \`${destination.label}\` — ` +
        `${describeIpcError(err)} (nothing launched; the card stayed where it was).`,
    );
  } finally {
    // THE NET, and the last statement of the last arm. Every exit above passes here, and
    // the one-shot makes it a no-op once the reservation has been handed to
    // `launchTaskSession` — so this line releases the key on the four arms that never reach
    // the hand-off (a `getTask` rejection, a card that is gone, a catalog read that fails,
    // and a throw from the reporter) and does nothing on the arms that did. A guard that
    // survived any of them would make the card un-launchable for the life of the app, and
    // the belt's own throw is no exception: a `finally` runs on the throwing path too, which
    // is why the release is here and not at the end of the `try`.
    releaseClaimGuard();
    // THE REGISTRY'S OWN NET, and it is a SEPARATE piece of state, so it needs its own
    // statement: `inFlight.delete` does not touch it, and a stale entry outlives a released
    // key. Settle first, then remove — a door already waiting on this claim must be woken
    // with the answer rather than left parked, and the removal is what stops a LATER trip
    // from reading a dead claim as "the other door owns this card" and answering its stale
    // outcome for a launch that has nothing to do with it.
    //
    // The removal is GUARDED BY IDENTITY, and the guard is the whole statement: this entry
    // has no hand-off of its OWN key, but it does have a hand-off of the WINDOW. The launch
    // this claim dispatches takes the `inFlight` key, releases it at its own dispatch, and
    // this claim then still awaits the badge refetch — so for the length of that refetch the
    // key is FREE and a second claim for the same card can pass the guard and REPLACE this
    // entry in the map. An unconditional delete would then drop the LATER claim's entry, and
    // a settle racing inside that later claim's window would find the key held with no
    // registry entry behind it and be answered `NOTHING` — the exact closed-run budget hole
    // this registry was written to close, arriving back through the map. So: delete only what
    // you still hold, which is the same discipline `releaseClaimGuard` above and the one-shot
    // in `launchTaskSession` already keep for the key. Deleting a key you do not hold is how
    // a guard becomes a hole.
    claim.settle(outcome);
    if (pendingClaims.get(taskId) === claim) pendingClaims.delete(taskId);
  }
}

/** Execute a deferred `keep` / `compact` / action-only handoff once a non-launch turn
 *  (composer `send`, prompt queue flush, rewind, or subagent follow-up) settles. */
async function carryOutDeferredSettle(
  sessionId: string,
  reason: StopReason,
  pending: DeferredSettleClaim,
): Promise<void> {
  // Reserve synchronously BEFORE the first `await` so `composerLocked` stays true
  // (blocking `usePromptQueueFlusher`, composer sends, and subagent follow-ups) while
  // task/catalog/advice reads are in flight.
  beginDeferredSettle(sessionId);
  try {
    const task = await getTask(pending.taskId);
    if (task === null) {
      console.error(
        `A deferred advance advice named ${pending.taskId}, which this window cannot read — nothing launched.`,
      );
      return;
    }
    const [skills, agents] = await Promise.all([
      listSkills(pending.spacePath),
      listAgentDefinitionsForSpace(pending.spacePath),
    ]);
    const catalogs: TaskLaunchCatalogs = { skills, agents };
    await advanceWorkflowChainOnSettle({
      spacePath: pending.spacePath,
      task,
      sessionId,
      reason,
      launchedSlug: task.stageSlug,
      costBeforeTurnUsd: pending.costBeforeTurnUsd,
      launch: (next, launchOpts) =>
        launchTaskSession(pending.spacePath, task, next, catalogs, {
          select: false,
          sessionMode: launchOpts?.sessionMode,
          reuseSessionId: launchOpts?.reuseSessionId,
          followUpActionId: launchOpts?.followUpActionId,
          originSessionId: sessionId,
          costDeltaUsd: launchOpts?.costDeltaUsd,
        }),
    });
  } catch (err) {
    console.error(`Deferred auto-advance chain failed for task ${pending.taskId}:`, err);
    useSessions
      .getState()
      .addSystemLine(
        sessionId,
        "The auto-advance chain could not be checked, so the card was left where it " +
          `is — ${describeIpcError(err)}`,
      );
  } finally {
    endDeferredSettle(sessionId);
  }
}

/** Start the linked Session and send its first message, WITHOUT touching the board.
 *
 *  The half the two surfaces share; the MOVE is the half only a launch-from-a-column
 *  needs. A draft create must NOT reach it: the card was just filed in its
 *  destination column by `create_task` itself, so a move here would be a second
 *  write for one fact — and its `on_enter` would fire for a card that was never
 *  anywhere else.
 *
 *  It also has to be separate for the in-flight guard to be correct: the create path
 *  holds a `draft:` key, and re-entering `launchTaskSession` would find the CARD key
 *  free (fine) but then re-resolve a column the create already wrote (wrong). */
async function startAndSendLinked(
  spacePath: string,
  task: TaskRow,
  destination: TaskLaunchDestination,
  catalogs: TaskLaunchCatalogs,
  // Called the instant the first message has been DISPATCHED — i.e. as soon as there is
  // nothing left for a re-entrant call to duplicate. The caller's re-entrancy guard is
  // released from here and not from the caller's `finally`, for the reason its call site
  // spells out: this helper still awaits a cosmetic badge refetch afterwards, and a turn
  // can settle inside it.
  onDispatched: () => void,
  options?: { select?: boolean },
): Promise<TaskLaunchOutcome> {
  // `stageSlug: null` and not `task.stageSlug`: the Rust command resolves a null to
  // the card's CURRENT stage, so "which stage was it in when linked" has ONE answer
  // — the value the server reads — instead of one here and another there.
  const info = await startTaskSession(spacePath, task.id, null);
  // `addSession` upserts the row into the sidebar and selects it for manual
  // launches; background auto-advances pass `{ select: false }` so they never
  // hijack the session the user is currently working in.
  useSessions.getState().addSession(info, options);
  // DISPATCHED, NOT AWAITED — see `sendLaunchMessage`'s header for why awaiting it
  // deadlocks. The Session exists and the prompt is committed, so this half's job is
  // done; the turn's outcome belongs to the transcript, not to the click.
  void sendLaunchMessage(info, task, destination, catalogs, artifactKeysFor(spacePath, task.id));
  // The re-entrancy guard's job ENDS HERE: the Session exists, it is selected, and the
  // prompt is on its way, so there is nothing a second click could duplicate. Everything
  // this helper still awaits is the cosmetic badge refetch below — and a turn can settle
  // inside it, which is why the guard may not. See the call site in `launchTaskSession`.
  onDispatched();
  // The **Task badge** map is boot-fetched, so the link `startTaskSession` just wrote is
  // not in it yet (spec D10). REFETCHED, not patched from here: which of a Session's
  // links is newest is `MAX(rowid)`'s answer in Rust, and an optimistic write would give
  // that rule a second owner in the renderer — the same reason `store/tasks.ts` refuses
  // to invent a link on `linkSession`. Awaited but failure-proofed: the badge is cosmetic
  // next to a Session that has genuinely started, so a failed refetch must not turn a
  // successful launch into a rejected promise. That failure-proofing lives INSIDE
  // `refreshTaskNumbers` now (it logs and resolves, never rejects), which is why there is
  // no `try` here — and it is the same action boot calls, so the two reads share one
  // staleness rule rather than racing to own the map.
  //
  // AFTER the dispatch above, not before it. `await`ing here first would make the
  // prompt's own dispatch wait on a cosmetic fetch: measured with a refetch held open,
  // `sendPrompt` had NOT been called while it was pending, i.e. the "not awaited"
  // above buys nothing when a slow `taskNumbers()` sits in front of it. Awaited still
  // holds (the caller's promise resolves with the badge map refreshed or explicitly
  // not), it just no longer gates the wire.
  await useSessions.getState().refreshTaskNumbers();
  return { sessionId: info.sessionId, note: null };
}

/** The card's artifact KEY NAMES, read from the board slice the store already holds.
 *
 *  D2's `<artifacts>` source (issue #180, spec §5). The keys are
 *  `TaskCardView.artifactKeys` — a field of the BOARD payload, not of `TaskRow`,
 *  because `get_task` / `create_task` / `edit_task` all answer a bare row and grew
 *  no artifact field (see `lib/tauri/types.ts`). So the launch path, which is handed
 *  a bare `TaskRow`, has to look the card up. It reads the SAME `boardsBySpace`
 *  slice `launchTaskSession` already reads for the destination Stage — one owner for
 *  "what the board says", no new fetch, and no new prop threaded through two
 *  components that would otherwise have to learn a fact only the prompt needs.
 *
 *  `[]` for a card the slice does not carry, and that is the right answer twice
 *  over: an unloaded slice is "never read" and must not become a guess, and a card
 *  `create_task` just returned has no artifacts by construction. `[]` renders NO
 *  `<artifacts>` element at all (spec §5), so an unresolved lookup says nothing
 *  rather than asserting an empty list.
 *
 *  By ID and not by position: a drag between columns repaints the slice between the
 *  click and this read, and the id survives the move that position does not. */
function artifactKeysFor(spacePath: string, taskId: string): string[] {
  const columns = useTasks.getState().boardsBySpace[spacePath];
  if (!columns) return [];
  for (const column of columns) {
    const card = column.tasks.find((c) => c.task.id === taskId);
    if (card) return card.artifactKeys;
  }
  return [];
}

/** Record the first message and dispatch it, WITHOUT holding the caller.
 *
 *  ## Why nothing above this awaits it
 *
 *  `sendPrompt` resolves when the turn SETTLES — `router.rs` resolves the session's
 *  `pending_turn` on `agent_settled`. Awaiting it here therefore held the click for
 *  the whole first turn, and for a Skill whose first turn ends on an `ask` gate that
 *  is not a latency problem, it is a DEADLOCK:
 *
 *    - the merged `research` Skill ends a turn on an `ask` gate (Path A's Phase 0
 *      asks before dispatching anything, Phase 4 is a REQUIRED hard stop, and Path B
 *      is an `ask` chain at B3/B4/B5), and `ask_flow`
 *      blocks on a oneshot with NO timeout (`harness/ask.rs`);
 *    - that gate renders through `AskQuestionCard`, which is mounted ONLY by
 *      `MessageList` under `ChatStream`;
 *    - and `App`'s view ternary renders the board INSTEAD of `ChatStream`.
 *
 *  So the turn waits on a gate that has no renderer, and the gate cannot appear
 *  until the turn ends to let the view switch. A Research click produced a Session,
 *  a sidebar row, and a board that never moved. Every `sendPrompt` mock in the suite
 *  resolves immediately, which is why the pins for "leaves the board view" passed
 *  while the feature did not.
 *
 *  The composer does not have this problem and this is the asymmetry to keep in
 *  mind: `useChatPromptDispatch.sendText` awaits `sendPrompt` too, but by then the
 *  transcript it needs is already on screen.
 *
 *  ## Where a failure goes instead
 *
 *  It cannot propagate: the dialog that used to render it through
 *  `describeIpcError` is closed by the time this settles, so a rejection would be
 *  reported NOWHERE — the user would see their own message sitting in a fresh
 *  transcript with no reply and no sentence saying why. So the failure appends a
 *  line to the Session it failed in, through `addSystemLine`, which is how the
 *  composer already reports a command it could not run. It renders as an agent-text
 *  bubble (that is what `addSystemLine` emits) — the same known imprecision the
 *  `/compact` notice has, chosen over a new message kind, a new store field, and a
 *  banner that would need mounting outside the view ternary to be visible at all.
 *
 *  `addUserMessage` → `beginTurn` → `sendPrompt` with the SAME string, then
 *  `turnCompleted` — which is what `sendText` does, and for the same reason (ADR
 *  0031's dedupe key is content-based, so a bubble and a wire text that diverge
 *  re-import the turn on the next resume).
 */
async function sendLaunchMessage(
  info: SessionInfo,
  task: TaskRow,
  destination: TaskLaunchDestination,
  catalogs: TaskLaunchCatalogs,
  artifactKeys: readonly string[] = [],
): Promise<void> {
  const inline = shouldInlineSkill(destination, catalogs);
  const text = buildLaunchMessage(task, destination, (head) =>
    inline
      ? expandMentions(head, {
          skills: catalogs.skills,
          agents: catalogs.agents,
          // The `#` catalog is EMPTY on the launch path — see the header's
          // "The `#` catalog is EMPTY here" section: a launch message carries no
          // image marker and no card can match one.
          tasks: [],
        })
      : head,
    artifactKeys,
  );
  const sessions = useSessions.getState();
  sessions.addUserMessage(info.sessionId, text);
  sessions.beginTurn(info.sessionId);
  launchOwnedTurn.set(info.sessionId, sessionTurnSeq.get(info.sessionId) ?? 0);
  // The money figure as it stands BEFORE this turn runs. Read here and not at settle,
  // because `workflowRunStep` ADDS what it is handed and the session figure is a running
  // TOTAL: the delta needs both ends of the turn, and this is the only place standing at
  // the front of one. `null` is a real answer ("no figure yet") and is kept as `null` —
  // see `lib/sessionCost.ts` and ADR 0082.
  const costBeforeTurn = sessionCostFigure(info.sessionId);
  try {
    const reason = await sendPrompt(info.sessionId, text);
    useSessions.getState().turnCompleted(info.sessionId, reason);
    // ── THE AUTO-ADVANCE CHAIN'S SETTLE EDGE.
    //
    // This is the exact moment the feature needs: the turn has settled, the reason is in
    // hand, and the arguments already name the Space, the card and the COLUMN that was
    // launched (`destination.slug`) — so the runtime never has to guess which column's
    // `auto` flag it is answering for, and never has to read the card's stage back out of
    // a board slice that is only populated while the board is mounted.
    //
    // `void`, and the reason is the same DEADLOCK that made the call above a `void` — see
    // the header. Awaiting the chain would hold this settle on the chain's own next turn,
    // which is the `ask`-gate deadlock one level deeper. `advanceWorkflowChainOnSettle`
    // dispatches that next launch the same way and for the same reason; the whole point of
    // its header is that neither half waits.
    //
    // It cannot reject into anything: nothing upstream awaits this, so a rejection would
    // be reported NOWHERE — the silent-green shape the `catch` below exists to prevent,
    // arriving through the chain instead of the send. The runtime reports the stops IT
    // can name (see its header) and deliberately does NOT catch a failed step verb: it
    // cannot know whether the step landed, so it will not invent a `stop_reason` for a
    // write it did not read. This belt is therefore the ONE owner of that case, and it
    // reports it the way this file reports everything else it cannot rethrow — a line in
    // the Session it failed in — and moves nothing, because a verdict this side could not
    // read is a verdict it must not guess.
    void advanceWorkflowChainOnSettle({
      spacePath: task.spacePath,
      task,
      sessionId: info.sessionId,
      reason,
      launchedSlug: destination.slug,
      costBeforeTurnUsd: costBeforeTurn,
      // The FULL verb, so the chain's move is the human's drag: `launchTaskSession`
      // moves through `useTasks.moveTask` (optimistic paint, whole-slice re-derivation,
      // revert-into-`error`) before it starts anything.
      //
      // And the WHOLE destination, not `next.slug` — which is the other half of D19. The
      // old wiring dropped `label`, `onEnterSkill` and `promptPrefix` on the floor and
      // forced `launchTaskSession` to re-read them from a slice that is not mounted in
      // this window, so it resolved a Skill-less destination, skipped the move and set a
      // note nobody renders. Passing the row the advice carried is what lets the Skill
      // actually reach the message with no board anywhere.
      launch: (next, launchOpts) =>
        launchTaskSession(task.spacePath, task, next, catalogs, {
          select: false,
          sessionMode: launchOpts?.sessionMode,
          reuseSessionId: launchOpts?.reuseSessionId,
          followUpActionId: launchOpts?.followUpActionId,
          originSessionId: info.sessionId,
          costDeltaUsd: launchOpts?.costDeltaUsd,
        }),
    }).catch((err: unknown) => {
      console.error(`Auto-advance chain failed for task ${task.id}:`, err);
      useSessions
        .getState()
        .addSystemLine(
          info.sessionId,
          "The auto-advance chain could not be checked, so the card was left where it " +
            `is — ${describeIpcError(err)}`,
        );
    });
  } catch (err) {
    // Settle FIRST: `turnCompleted` is the only thing that clears `inTurn`, and a
    // turn that never settles locks this composer for the life of the Session. The
    // message stays recorded — it was recorded at COMMIT, not at settle, so a failed
    // send must not resurrect it into the composer.
    useSessions.getState().turnCompleted(info.sessionId, "end_turn");
    // Reported INSTEAD of rethrown (see the header): nothing upstream can show it.
    useSessions
      .getState()
      .addSystemLine(
        info.sessionId,
        `That message was never sent — ${describeIpcError(err)}`,
      );
  }
}

/** Normalise the two form fields into the two COLUMNS.
 *
 *  There used to be a SPLIT here instead: one textarea, "line 0 is the title, the
 *  rest is the body". That invented a heading out of whatever the first line of a
 *  paste happened to be, and it made the body unaddressable — you could not write a
 *  short title with a multi-line body without typing a newline you did not mean. The
 *  form now has two fields, so this decides nothing about where a title ends. It only
 *  trims, and maps an all-whitespace body to `null`, because `tasks.body` is nullable
 *  and a body of three spaces renders as an empty paragraph in the detail dialog —
 *  which reads as a broken card rather than a body-less one.
 *
 *  A blank title is refused here rather than sent. `clean_title` runs server-side and
 *  would reject it anyway with `kind: "empty_title"`, but the caller has a dialog
 *  open and the sentence is identical either way.
 *
 *  What this must NOT do is fall back to the body when the title is empty. Guessing a
 *  heading out of prose is the exact behaviour the two fields exist to remove, and a
 *  card filed under a sentence lifted from its own body is a lie the board repeats
 *  forever. The title field is the only source of the title.
 */
function fieldsToColumns(
  title: string,
  body: string | null,
): { title: string; body: string | null } {
  const trimmedTitle = title.trim();
  const trimmedBody = body?.trim();
  return { title: trimmedTitle, body: trimmedBody ? trimmedBody : null };
}

/**
 * The New Task modal's one action: turn a draft into a card, then (for a destination
 * that launches) open it as a Session.
 *
 * NO LLM RUNS FOR A SAVE-ONLY DESTINATION, and that is the point of the change — a
 * card is created from text alone, in one write, and nothing is started. Which
 * button means that is the modal's decision, carried by
 * [`SAVE_ONLY`]'s `launches: false`; everything else a button means is a column.
 */
export async function createTaskFromDraft(
  spacePath: string,
  titleField: string,
  bodyField: string | null,
  destination: TaskLaunchDestination,
  catalogs: TaskLaunchCatalogs,
  options?: {
    target?: RemoteTargetSummary | null;
    onCreated?: (task: TaskRow) => void;
  },
): Promise<TaskCreateOutcome> {
  const { title, body } = fieldsToColumns(titleField, bodyField);
  if (title === "") {
    // Refused HERE rather than paid for with an IPC round trip: the server's
    // `empty_title` rejection says the same thing, but the caller has a dialog open
    // and the sentence is identical either way.
    throw new Error("Give the Task a title — the Title field names the card.");
  }
  const guardKey = `draft:${spacePath}:${title}`;
  if (inFlight.has(guardKey)) {
    throw new Error("That Task is already being created.");
  }
  inFlight.add(guardKey);
  try {
    const refusal = missingSkill(destination, catalogs);
    if (refusal !== null) throw refusal;

    const wanted = destination.slug;
    const columns = useTasks.getState().boardsBySpace[spacePath];
    const hasWanted = columns?.some((c) => c.stage.slug === wanted) ?? false;
    // The create writes the column DIRECTLY: a create-then-move would be two writes
    // for one fact, and the move's `on_enter` would fire for a card that was never
    // anywhere else. A missing wanted column falls back to the board's FIRST column
    // (what the modal did before), because an invisible card is worse than a card in
    // an unexpected column — and `create_task` would REFUSE the unknown slug anyway.
    const stageSlug = hasWanted ? wanted : (columns?.[0]?.stage.slug ?? null);

    const task = await useTasks.getState().createTask(spacePath, title, body, stageSlug);
    if (destination.launches === false) return { task, ...NOTHING };
    options?.onCreated?.(task);
    if (options?.target) {
      const launched = await dispatchRemoteLaunch(
        spacePath,
        task,
        destination,
        catalogs,
        options.target,
      );
      return { task, ...launched };
    }
    // The note is computed from the row the SERVER returned (its `number` and stored
    // stage are what the sentence names), and the launch skips the move — the create
    // already filed the card in its destination column.
    const note = !hasWanted ? missingColumnNote(task, wanted) : null;
    const launched = await startAndSendLinked(
      spacePath,
      task,
      destination,
      catalogs,
      // NO EARLY RELEASE here, and that is a difference and not an oversight: this path's
      // guard is keyed on the DRAFT TITLE and its job is to stop a second click filing a
      // SECOND card. The create is the guarded half and it is not finished until the
      // promise returns, so releasing at the dispatch would let a double click create two
      // cards. The card's own key is not held at all on this path, so the auto-advance
      // chain's launch of the card this create just wrote cannot be refused by it.
      () => {},
    );
    return { task, sessionId: launched.sessionId, note };
  } finally {
    inFlight.delete(guardKey);
  }
}

/**
 * Launch a card that ALREADY EXISTS — the retry half of a create that got as far as
 * writing the row and no further.
 *
 * WHY IT IS EXPORTED AND NOT RE-SPELLABLE. `createTaskFromDraft` creates and then
 * launches, so a caller whose launch failed is holding a card and a dialog at the same
 * time, and re-running the create produces a SECOND card for one submit. `NewTaskDialog`
 * holds the outcome precisely so its next click can retry only the launch, and the only
 * thing that can do that is the store's own `startAndSendLinked` — which is not
 * reachable from outside this module.
 *
 * `taskId` rather than a `TaskRow`: the caller holds an id it got back, and re-reading the
 * row here means the launch cannot act on a snapshot the board has since moved on from.
 * A card the slice no longer holds is launched from what the caller has, which is the same
 * degradation `createTaskFromDraft` already takes on its slice-free arm.
 */
export async function launchExistingTask(
  spacePath: string,
  taskId: string,
  destination: TaskLaunchDestination,
  catalogs: TaskLaunchCatalogs,
  options?: { target?: RemoteTargetSummary | null },
): Promise<TaskCreateOutcome> {
  const columns = useTasks.getState().boardsBySpace[spacePath];
  const task =
    columns
      ?.flatMap((c) => c.tasks)
      .find((t) => t.task.id === taskId)?.task ?? null;
  if (task === null) {
    throw new Error("That card is no longer in this Space.");
  }
  const refusal = missingSkill(destination, catalogs);
  if (refusal !== null) throw refusal;
  if (options?.target) {
    const launched = await dispatchRemoteLaunch(
      spacePath,
      task,
      destination,
      catalogs,
      options.target,
    );
    return { task, ...launched };
  }
  const launched = await startAndSendLinked(
    spacePath,
    task,
    destination,
    catalogs,
    () => {},
  );
  return { task, sessionId: launched.sessionId, note: null };
}
