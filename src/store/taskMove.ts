import type { StoreApi } from "zustand";
import {
  listSessions,
  moveTask as moveTaskCommand,
  type StageWithTasks,
} from "../lib/tauri";
import { describeIpcError } from "../lib/ipcError";
import { useInteractive } from "./interactive";
import { useSessions } from "./sessions";

/**
 * The **cross-column move** — the one verb that changes which column a card lives in.
 *
 * ## Why this lives beside the store and not inside it
 *
 * `src/store/tasks.ts` is baselined at 710 code lines in
 * `scripts/file-size-baseline.txt` and the ratchet refuses a baselined file gaining
 * even one. The move verb is 58 code lines of it, and the mark-done node signal needs
 * a SECOND arm on that verb — a move whose endpoints an auto-advance chain declared
 * rather than a board slice confirmed (D19). Two arms of one write, plus the wiring,
 * do not fit in the headroom, so the verb moved here rather than the ledger moving.
 * That is the shape `AGENTS.md` prescribes anyway: *the default move is to extract*, and
 * ADR 0113's mirror rule gives the new file its test sibling — `taskMove.test.ts`, which
 * is where the slice-free arm's REFUSAL is pinned directly. Until that sibling existed
 * this paragraph cited a file that did not, and the consequence was measurable rather
 * than cosmetic: mutating the arm's `catch` to `return toStageSlug` — the one-line change
 * that turns a refused move into a reported success — left 167 tests green.
 *
 * ## The two arms, and why the second one exists
 *
 *  - `BOARD_REQUIRED` (the default, and every existing caller) refuses when no slice
 *    is loaded: a drag whose endpoints the store cannot see is a stale gesture, and
 *    `null` — "this action cannot say where the card is" — is the only true answer.
 *  - `NO_BOARD` is the arm an advice-driven launch passes. It exists because the
 *    whole feature runs where no board is mounted: `App`'s view ternary makes the
 *    board and `ChatStream` mutually exclusive, so the Session that claims is settled
 *    in a window that has never read a board. Refusing there is what left
 *    `workflow_runs` holding zero rows against 456 Sessions — the decision moved to
 *    Rust (which reads the database), and the ACT stayed slice-bound.
 *
 *  The slice-free arm **skips the optimistic paint and skips the revert**, and both
 *  skips are forced rather than chosen: the paint maps `columns` (there are none) and
 *  the revert re-reads `boardsBySpace[spacePath]` (still none), so a paint would store
 *  a key holding `undefined` and a revert would answer `null` — which
 *  `taskLaunch.launchTaskSession` turns into a throw and the chain into
 *  `launch_refused` **on a move that actually succeeded**. So this arm answers
 *  `toStageSlug` on success and `null` on rejection, and nothing else.
 *
 *  Skipping is also the cheaper half of the contract: an unloaded slice costs the
 *  PAINT and not the WRITE. `tasks.ts` already reasons exactly this way about the
 *  Stage writes ("the command is the truth either way"), and the same argument binds
 *  harder here because the caller is not a person watching for a repaint.
 */

/** The slice a move paints into, spelled without the store's actions.
 *
 *  `tasks.ts`'s `BoardState` EXTENDS this, so the two cannot drift: the verb writes
 *  exactly these four fields and no others, and the type is what says so. */
export interface BoardSlice {
  /** Space path → that Space's columns, each carrying its own cards (NESTED:
   *  `{ stage, tasks }` — the wire shape `get_board` returns). Absent = never
   *  loaded, which is NOT the same answer as "loaded and empty". */
  boardsBySpace: Record<string, StageWithTasks[]>;
  /** Space path → the last `moveTask` warning that has not been dismissed.
   *
   *  KEYED BY SPACE and stored SEPARATELY from the board because it is not a row
   *  and not a failure: `MoveTaskOutcome.boostNote` says the card moved into a
   *  `compact` column whose boost did not fire (spec §5's caveat 2 — a stored
   *  Session makes the compaction a silent no-op). Holding it here is what lets
   *  the board say so instead of rendering a successful-looking drag that quietly
   *  did half its job. */
  boostNotes: Record<string, string>;
  /** Space path → the last `moveTask` boost FAILURE that has not been dismissed.
   *
   *  THE ARM THAT COULD NOT BE REQUESTED. `boostNotes` above says the boost had
   *  nothing to do (a `compact` column with no live Session); this says the boost
   *  could not be asked at all — the launch was refused, the Session to reach was
   *  gone. Both ride a move that SUCCEEDED, and they are stored apart for exactly
   *  one reason: the component puts each in its own ink and role, so a failure must
   *  not arrive wearing the advice band. See `IpcErrorLine` for the failure role
   *  this one renders through. Keyed by Space and not held on a row for the same
   *  reason as `boostNotes`: it is not a row and not a failed move. */
  boostErrors: Record<string, string>;
  error: string | null;
}

/** Whether a move is allowed to proceed with no board slice loaded.
 *
 *  A mode and not a boolean, because the name is the documentation at the call site
 *  and a bare `true` in `moveTask(SPACE, id, slug, true)` says nothing about which of
 *  the two contracts the caller means.
 *
 *  The arm keys on the MODE and not on `columns === undefined` on purpose: a person's
 *  drag that races a board unload must still refuse (painting nothing and writing
 *  something is the worst of both), and only a caller that declared "there is no
 *  board here, and I do not need one" gets the slice-free contract. When a slice
 *  happens to BE loaded, this mode takes the full verb — the paint is free and a
 *  person watching the board should see the card move. */
export type MoveTaskMode = "board-required" | "no-board";

/** Every existing caller's mode, spelled as the default so no call site changes. */
export const BOARD_REQUIRED: MoveTaskMode = "board-required";
/** The advice-driven launch's mode: a missing slice is not a refusal. */
export const NO_BOARD: MoveTaskMode = "no-board";

/** The dispatch counter behind [`refreshArchivedRows`], and the read-ordering ticket
 *  it hands out. Module `let` for the same reason `sessions.ts`'s `taskNumbersEpoch`
 *  is one: it is bookkeeping about WHICH DISPATCH is newest, not state any component
 *  renders, and `src/test/resetStores.ts` cannot reach module scope.
 *
 *  NO NAMED RESET, and the two in-repo precedents disagree, so this one picks. A
 *  ticket counter needs none: every dispatch takes the next number, so a later test's
 *  read always holds the newest ticket whatever an earlier test left the counter at,
 *  and a stale reply can only ever come from a dispatch inside the SAME test. That is
 *  the reading `sessions.ts`'s `taskNumbersEpoch` takes — listed in `resetStores.ts`'s
 *  own header as unreachable, and it carries no reset. `tasks.ts` reads it the other
 *  way: `loadEpoch` DOES get one, via `useTasks.reset()`, because a `load` still in
 *  flight there can land AFTER a reset and repopulate a slice the next case believes is
 *  clean. Neither hazard reaches this counter: a dropped reply writes nothing, and the
 *  reply that survives is always the newest dispatch, so there is no stale write left to
 *  arrive late — which is why this file adds no reset and why a test of the ordering
 *  needs none either. */
let archivedRefreshEpoch = 0;

/** Re-read the Session row lists so the sidebar's **Archived** section holds the cards
 *  the Archive just swallowed (ADR 0124).
 *
 * ## Why this verb owns it
 *
 * The Rust cascade flags every Session linked to an archived card and closes the live
 * ones, but it cannot tell the frontend's row lists: `moveTaskVerb` is the ONE place
 * that sees `outcome.archived`, and `useSessions.mergeArchivedRows(await listSessions(true))`
 * is the merge that lands those rows in the Archived section. Both arms need it —
 * the chain archives cards through the slice-free arm too — so it is a helper rather
 * than two copies that can drift.
 *
 * ## The hazard, and what closes it HERE rather than in the doc
 *
 * `setHistorySessions` re-SPLITS by the archived flag and its own doc warns **"do NOT
 * re-run this mid-run"** (re-splitting drops sticky live+archived entries and silently
 * un-archives on the next close). That warning used to be the only thing standing
 * between this call and the bug, and it was not enough: `setHistorySessions` derives
 * `liveIds` from `state.sessions` and filters those ids out of BOTH lists, so a
 * resumed-archived Session — which `resumeSession` deliberately keeps in
 * `archivedSessions` while live — was erased by this very call. The consequence is not
 * cosmetic: `handleSessionClosed`'s sticky guard reads `isArchived` off that list, so
 * the next close filed the row under `historySessions`, and `unarchiveSession` no-ops
 * on an entry it cannot find.
 *
 * So the refresh calls `mergeArchivedRows` instead — the same split, APPEND-ONLY on
 * `archivedSessions`. It cannot remove an id the store already holds, so the mid-run
 * hazard is closed by what the action DOES rather than by a comment warning about it.
 * The database-authority argument still holds and still matters (the cascade's write
 * completed before this read starts, so the store is being told what the row already
 * says); the append-only rule is what makes that true for a row that is live AND
 * archived. Pinned by `taskMove.test.ts`'s
 * `the refresh KEEPS a sticky live+archived row in `archivedSessions``.
 *
 * ## What this refresh does NOT cover
 *
 * Three things, each of which is a reason to keep the store's own writers in place —
 * this helper is a repaint of the sidebar's two stored lists and nothing more:
 *
 *  1. **Un-archiving.** `mergeArchivedRows` is append-only, so a row the database
 *     stopped flagging (unarchived in another window, or by a surface this store has
 *     not been told about) stays in `archivedSessions` until the next boot. That is the
 *     price of append-only and it is the cheaper error — see the doc on
 *     `mergeArchivedRowLists`.
 *  2. **The live lists.** `sessions` and every per-id map (`contextUsage`,
 *     `configOptions`, `cost`) are untouched here; a refreshed `title` or context window
 *     reaches a live Session through `mergeRefreshedSessionRows`, not through this path.
 *  3. **Anything the cascade did not do.** `outcome.archived` is the ARRIVAL fact
 *     (`MoveTaskOutcome.archived`), so this also fires for a card with no linked
 *     Session at all. It is one extra read of rows that are already correct; the
 *     cascade's Session count is a Rust-side diagnostic and never reaches the store.
 *
 * ## Why a `.catch` and not an `await`
 *
 * A `list_sessions` that LOSES the race would repaint from a PRE-CASCADE snapshot — a
 * stale sidebar. Two archives in flight (two drags, or a drag and a chain) dispatch two
 * reads and the merge REPLACES `historySessions` from whichever snapshot it is handed
 * (only `archivedSessions` is append-only), so without ordering the reply that merely
 * ARRIVES LAST wins. Failure is therefore logged and swallowed, and nothing here
 * is awaited: the move already succeeded, the card is already archived, and an `await`
 * would turn a cosmetic repaint into a drop that hangs.
 *
 * ## The ticket, and why it is the whole answer
 *
 * The ticket is taken BEFORE the `await`, so it records DISPATCH order — the only order
 * that means anything, since arrival order is the thing that goes wrong. A reply whose
 * ticket is no longer the newest describes an older world and is dropped: the newer
 * read's snapshot is at least as fresh, and applying the older one would UN-archive a
 * row the database already flags, silently.
 *
 * THE IN-REPO PRECEDENT IS `sessions.ts`'s `refreshTaskNumbers` / `taskNumbersEpoch`,
 * which solves exactly this problem exactly this way; this is that pattern, not a second
 * invention beside it. Dropping a reply is safe in a way it would not be for a write:
 * nothing is lost, because the reply that supersedes it is already on its way to the
 * store, and the next board read repaints regardless.
 *
 * `true` is load-bearing: `list_sessions` WITHOUT it omits archived rows entirely and
 * the section this exists to fill would be repainted EMPTY. */
function refreshArchivedRows(): void {
  archivedRefreshEpoch += 1;
  const ticket = archivedRefreshEpoch;
  void listSessions(true)
    .then((rows) => {
      // A newer refresh has been dispatched since: its snapshot is at least as new as
      // this one, so THIS reply is the stale half and it never reaches the store.
      if (ticket !== archivedRefreshEpoch) return;
      useSessions.getState().mergeArchivedRows(rows);
    })
    .catch((err) => {
      console.error("Failed to refresh the sidebar's archived sessions:", err);
    });
}

/** The cross-column drop: writes `stage_slug` and runs the destination's `onEnter`.
 *  Optimistic, reverted on rejection.
 *
 *  Resolves with **the column the card is in when it settles** — the stage slug, or
 *  `null` for "there is no board here, so this action cannot say where anything is"
 *  (`BOARD_REQUIRED`), or "the write was refused and there was no board to read the
 *  card's real column out of" (`NO_BOARD`).
 *
 *  It NEVER rejects (a drop handler must not throw out of a drop), and the
 *  swallow-and-revert is exactly what a drag handler needs, so the paint a person sees
 *  is unchanged either way.
 *
 *  THE RETURN IS THE FACT THE SWALLOW USED TO LOSE, and a second surface now depends
 *  on it: `store/taskLaunch.launchTaskSession` compares this against the column it
 *  meant to move into, because a backend refusal (`StrictMoveRefused` under
 *  `board_strict`, or a card that is not in this Space) reverts the paint and lands in
 *  `error` — which renders only if a board or a canvas happens to be mounted, and an
 *  unattended auto-advance chain has neither. Without the return value a refused move
 *  read as a successful launch, and the Session that started carried a `<task stage>`
 *  naming a column the card is not in. THE REPO LESSON: a swallow that a second surface
 *  depends on must RETURN the fact it swallowed; an `error` field is not a channel when
 *  the surface that reads it may not exist. */
export async function moveTaskVerb(
  set: StoreApi<BoardSlice>["setState"],
  get: () => BoardSlice,
  spacePath: string,
  taskId: string,
  toStageSlug: string,
  mode: MoveTaskMode = BOARD_REQUIRED,
): Promise<string | null> {
  const columns = get().boardsBySpace[spacePath];
  if (columns === undefined) {
    if (mode === NO_BOARD) return moveWithoutBoard(spacePath, taskId, toStageSlug);
    // `null` is "this action cannot say where the card is", and it is the only answer
    // that is true here — there is no slice to read the position out of.
    set({ error: "No board loaded for this Space." });
    return null;
  }
  // A board element is a `TaskCardView` (issue #174): the card's own fields live
  // under `.task`, so every read of a card here reaches through it. The WRAPPER is
  // carried along untouched by the spread below, which is what keeps the optimistic
  // slice's `sessions`/`costUsd` standing instead of quietly dropping them — and
  // that sentence is now PINNED, not prose: `carries the card's sessions and cost
  // across the drop (the chip survives a drag)` in `tasks.test.ts` moves a card
  // with TWO links and a non-null cost. Every other `moveTask` case moves a card
  // built with `sessions: []`/`costUsd: null`, which a mutation dropping both would
  // have satisfied.
  const from = columns.find((c) => c.tasks.some((t) => t.task.id === taskId));
  const to = columns.find((c) => c.stage.slug === toStageSlug);
  // A drag whose endpoints are not both in the loaded board is a STALE gesture
  // (the board reloaded mid-drag). Refusing beats inventing a column.
  //
  // The refused arms still ANSWER, and with the card's real column rather than the one
  // that was asked for: a caller that meant to move it must be able to see that it did
  // not. `null` only when the source column cannot be found at all — no slice position
  // is knowable then, and an invented one is worse.
  if (!from || !to || from.stage.slug === toStageSlug) {
    return from ? from.stage.slug : null;
  }

  // THE OPTIMISTIC SLICE, and the value the revert restores. The card moves to
  // the END of the destination column: within-column position is the OTHER verb
  // (`reorderTasks`), so a cross-column drop appends and leaves ordering alone.
  const moved = from.tasks.find((t) => t.task.id === taskId)!;
  const previous = columns;
  const next: StageWithTasks[] = columns.map((c) => {
    if (c.stage.slug === from.stage.slug) {
      return { ...c, tasks: c.tasks.filter((t) => t.task.id !== taskId) };
    }
    if (c.stage.slug === toStageSlug) {
      // `stageSlug` travels with the card. Leaving it pointing at the column it
      // left would make the NEXT drag read a stage the card is no longer in.
      return {
        ...c,
        tasks: [
          ...c.tasks,
          { ...moved, task: { ...moved.task, stageSlug: toStageSlug } },
        ],
      };
    }
    return c;
  });
  set((state) => ({
    boardsBySpace: { ...state.boardsBySpace, [spacePath]: next },
    // A fresh move clears the previous warning AND the previous failure: each described
    // a DIFFERENT drop, and leaving either up would attribute an old sentence to a new
    // drag. `error: null` rides the same rule — a fresh move supersedes the previous
    // failure the way it supersedes the previous note — but it does NOT on its own
    // guarantee one alert per surface, because `reorderWithinStage` and the other
    // `set({ error })` sites write `error` without touching the boost maps, so the
    // render is gated at the component as well.
    boostNotes: (() => {
      if (!(spacePath in state.boostNotes)) return state.boostNotes;
      const rest = { ...state.boostNotes };
      delete rest[spacePath];
      return rest;
    })(),
    boostErrors: (() => {
      if (!(spacePath in state.boostErrors)) return state.boostErrors;
      const rest = { ...state.boostErrors };
      delete rest[spacePath];
      return rest;
    })(),
    error: null,
  }));

  try {
    const outcome = await moveTaskCommand(spacePath, taskId, toStageSlug);
    // `boostNote` is a WARNING, not a failure — the card moved. Rendering it is
    // spec §5's caveat 2 made visible: a `compact` column with no live Session
    // compacts NOTHING, and a drag that looked perfect while quietly skipping
    // its side effect is this repo's documented silent-green shape.
    if (outcome.boostNote) {
      set((state) => ({
        boostNotes: { ...state.boostNotes, [spacePath]: outcome.boostNote! },
      }));
    }
    // `boostError` is the boost's FAILURE and the move's SUCCESS at once: the card
    // moved, the side effect the column promised could not be requested. Held in its
    // OWN map so the component gives it the failure ink and role rather than the
    // advice band's — the two fields answer different questions and must not arrive in
    // one sentence. Captured, never thrown: a failed boost must not revert a paint the
    // database agrees with, and must not answer `null` (the chain reads that as
    // `launch_refused` on a move that happened).
    if (outcome.boostError) {
      set((state) => ({
        boostErrors: { ...state.boostErrors, [spacePath]: outcome.boostError! },
      }));
    }
    // The cascade's other half: the DB flagged the card's Sessions and closed the live
    // ones, and only this read tells the sidebar. See `refreshArchivedRows` for why it
    // is safe here and why it is not awaited.
    if (outcome.archived) refreshArchivedRows();
    // Moving a card to a new stage invalidates any `mark_done` bell earned on
    // the stage it just left (matching `Db::get_board`'s stage-scoped fold).
    useInteractive.getState().clearCardReady(spacePath, taskId);
    return toStageSlug;
  } catch (err) {
    // Restore the slice this action replaced — do NOT refetch. `get_board` seeds
    // stage rows on read, so a refetch is a WIDER mutation than the one being
    // undone, and the rejected command wrote nothing (one transaction).
    set((state) => ({
      boardsBySpace: { ...state.boardsBySpace, [spacePath]: previous },
      error: describeIpcError(err),
    }));
    console.error(`Failed to move task ${taskId} to ${toStageSlug}:`, err);
    // THE SWALLOWED REFUSAL, RETURNED. The paint is back to `previous`, so the honest
    // answer is the column the card is in AFTER the revert — read from the restored
    // slice rather than asserted from `from.stage.slug`, so the answer and the state a
    // caller can observe cannot diverge.
    const reverted = get().boardsBySpace[spacePath];
    const landedIn = reverted?.find((c) => c.tasks.some((t) => t.task.id === taskId));
    return landedIn?.stage.slug ?? null;
  }
}

/** The slice-free arm (D19): one write, no paint, no revert, and no claim about
 *  where the card is beyond the one the caller asked for.
 *
 *  `boostNote` is DISCARDED here and that is a real cost, stated: a chain that moves a
 *  card into a `compact` column whose boost did not fire gets no amber note, because
 *  the note's only surface is a board that by definition is not mounted. The card
 *  still moved and the Session still starts, which is the half the chain is for.
 *  `boostError` is DISCARDED for the same reason and costs the same: the failure map's
 *  only surface is that same unmounted board, so writing it would hold a sentence no
 *  render can reach while the chain's own transcript already carries the refusal.
 *
 *  `error` is NOT written on rejection either, for the same reason — and it is the
 *  honest half: the caller reads the `null` and records the refusal in the transcript
 *  of the Session that caused it, which is the one surface guaranteed to be on screen.
 *  Writing the store's `error` would put the sentence where nobody is looking and
 *  imply a second, unowned report of the same failure.
 *
 *  NO SAME-SLUG SKIP, and that is where the skip belongs rather than here. A card already
 *  in `toStageSlug` needs no write, but this arm holds only the slug it was asked to move
 *  TO — it cannot know where the card is without reading a slice that by definition is not
 *  loaded, and adding a `get_task` to ask would put a second read on the chain's hot path.
 *  `taskLaunch.resolveStage` holds the `TaskRow`, so it catches the case for BOTH arms
 *  before the verb is reached (`taskLaunch.test.ts` pins that). The loaded arm's own guard
 *  above stays as the verb's second line of defence for a direct caller — `tasks.test.ts`
 *  pins that half, and `taskMove.test.ts` pins this arm's answers. */
async function moveWithoutBoard(
  spacePath: string,
  taskId: string,
  toStageSlug: string,
): Promise<string | null> {
  try {
    const outcome = await moveTaskCommand(spacePath, taskId, toStageSlug);
    // The cascade's other half, on the arm a chain into the Archive runs on. A
    // refresh bolted to the loaded arm alone would leave every CHAINED archive with a
    // stale sidebar — the half of the feature a person is most likely to notice — so
    // both arms call the one helper. See `refreshArchivedRows` for the safety argument.
    if (outcome.archived) refreshArchivedRows();
    // Moving a card to a new stage invalidates any `mark_done` bell earned on
    // the stage it just left (matching `Db::get_board`'s stage-scoped fold).
    useInteractive.getState().clearCardReady(spacePath, taskId);
    return toStageSlug;
  } catch (err) {
    console.error(`Failed to move task ${taskId} to ${toStageSlug}:`, err);
    return null;
  }
}
