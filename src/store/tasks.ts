import { create } from "zustand";
import {
  createTask as createTaskCommand,
  editTask as editTaskCommand,
  getBoard as getBoardCommand,
  linkSession as linkSessionCommand,
  reorderTasks as reorderTasksCommand,
  setTaskTags as setTaskTagsCommand,
  // T3's ten (issue #179 §8.1 + issue #180 D1) plus the FIVE the workflow graph and
  // the canvas add (`setStageAuto`, `setStagePromptPrefix`, `setStagePosition`,
  // `getAutoGuards`, `setAutoGuards`) —
  // fifteen, ALIASED every one: this store's
  // own actions carry the SAME names these wrappers have, so a bare import is not
  // a collision error but INFINITE RECURSION — the action calling itself instead
  // of the command. See the module header.
  createStage as createStageCommand,
  deleteStage as deleteStageCommand,
  getArtifact as getArtifactCommand,
  getAutoGuards as getAutoGuardsCommand,
  getBoardStrict as getBoardStrictCommand,
  renameStage as renameStageCommand,
  reorderStages as reorderStagesCommand,
  setAutoGuards as setAutoGuardsCommand,
  setBoardStrict as setBoardStrictCommand,
  setStageAuto as setStageAutoCommand,
  setStageNext as setStageNextCommand,
  setStagePosition as setStagePositionCommand,
  setStagePromptPrefix as setStagePromptPrefixCommand,
  setStageSkill as setStageSkillCommand,
  writeArtifact as writeArtifactCommand,
  listRemoteTaskSessions as listRemoteTaskSessionsCommand,
  type Artifact,
  type ArtifactMeta,
  type AutoGuards,
  type StageDto,
  type StageWithTasks,
  type TaskCardView,
  type TaskRow,
  type RemoteTaskSession,
} from "../lib/tauri";
import { describeIpcError } from "../lib/ipcError";
import { mergeRemoteSessionRows } from "../lib/remoteTaskSessions";
// THE READY FEED. A store→store edge, and the direction this repo already walks:
// `sessions.ts` has called into `useInteractive`'s actions (`applyTodoUpdate`,
// `applyTodoClear`, `seedCostFromRow`, `clearReady`) for the whole life of the ready
// mark. `layerBoundary.test.ts` governs `lib/` importing `store/`, which this is
// not. The call goes through the ACTION — `tasks.ts` never writes the other store's
// map — which is what `boardReadyMarks.test.ts` pins against this file's source.
import { readyTicket, useInteractive } from "./interactive";
// THE MOVE VERB, extracted because this file is ratcheted at 710 code lines and the
// verb's SECOND arm (the slice-free one an advice-driven chain needs, D19) would not
// fit beside it. One-WAY edge: `taskMove.ts` imports the barrel and `ipcError` only,
// never this file, so there is no cycle and no initialisation order to get wrong.
import { moveTaskVerb, type BoardSlice, type MoveTaskMode } from "./taskMove";

/**
 * The per-Space **Task board** store (spec §2/§3, ADR 0090).
 *
 * ONE SPACE-KEYED MAP, not a Session-keyed field list. A board belongs to a
 * **Space** (`stages.space_path` / `tasks.space_path`), so `boardsBySpace` is
 * keyed by the Space path and sibling Spaces can never collide — the same reason
 * `sessions.ts` keys its per-Session maps by session id rather than holding a
 * "current" one. There is deliberately NO `SESSION_KEYED_FIELDS`-shaped list
 * here: that mechanism exists in `sessions.ts` to enumerate fields that follow
 * the *active Session*; a Space-keyed map needs no such enumeration because the
 * key IS the identity.
 *
 * THE `as …Command` ALIASES ARE LOAD-BEARING, not decoration. This store's own
 * actions are named `moveTask`, `createTask`, `linkSession` and `editTask` — the
 * same names the IPC wrappers carry. Importing them bare would collide with the
 * key being defined, and worse, calling the bare name inside `moveTask:` would be
 * INFINITE RECURSION rather than a command call. Every call site below therefore
 * names the alias. (`sessions.ts` follows the identical convention for the same
 * reason.)
 *
 * `getTask` is deliberately ABSENT: the board never reads one card on its own
 * (`get_board` carries every card the columns draw). `editTask` is NOT absent any
 * more — it is the ONE action that rewrites a card's text (title / body / spec
 * path), driven by the inline editors in `TaskDetailDialog`. It forwards its three
 * fields to the wrapper UNTOUCHED (`undefined` keeps, `null` clears, a string
 * writes) and paints only the four fields the row's text owns (`title`, `body`,
 * `specPath`, `updatedAt`); see the action.
 *
 * THE STAGE WRITES AND THE ARTIFACT PAIR (issue #179 §8.1 + issue #180 D1) joined
 * the same file on the same rules, and one rule needed a decision: spec §8.1 asks
 * every Stage write to re-derive the WHOLE `boardsBySpace[spacePath]` slice (a
 * Stage write changes the column SET, so a partial patch risks a column list that
 * disagrees with the cards under it) and to paint → await → revert into `error`.
 * `moveTask`'s other habit — refuse when no board is loaded — is NOT carried over,
 * and the reason is that `moveTask` refuses because it cannot compute its own
 * endpoints, while a Stage write can: the command is the truth either way, so an
 * unloaded slice costs you the PAINT and not the WRITE. A guard that returned early
 * would make the editor's rename silently do nothing during the one frame the board
 * has not fetched, which is a fetch problem wearing a permission mask. The
 * `void`-returning writes (`reorderStages`, `deleteStage`, `setBoardStrict`,
 * `setAutoGuards`) capture
 * their failure into `error` exactly as `moveTask` does; the ELEVEN that ANSWER
 * something (`createStage`, `renameStage`, `setStageSkill`, `setStageNext`,
 * `setStageAuto`, `setStagePromptPrefix`, `setStagePosition`, `getAutoGuards`,
 * both artifact actions, and `editTask`) rethrow as well, because on a refusal
 * there is no value to hand back and the caller is holding text this store will
 * never display. (The figure this sentence carried was stale by one: it read
 * "eight" beside a list of nine. Re-count it from the list if you touch this
 * paragraph — a count of a list two lines long is the least excusable rot in the
 * file.)
 *
 * ONE module `let` still lives here (`loadEpoch`), and no Stage write added a
 * second: the Stage actions do not race each other the way a Space-tab switch
 * races two `get_board` calls — each captures its own `previous` and awaits its own
 * command, so there is no "which write is still current" question to answer. If one
 * is ever added, `reset()` must clear it: `src/test/resetStores.ts` cannot reach a
 * module `let`, which is why every store test in this repo runs BOTH resets.
 *
 * THE BARREL ONLY (ADR 0074). Every IPC name arrives through `../lib/tauri` — a
 * direct `lib/tauri/commands/tasks` import bypasses the `vi.mock("../lib/tauri")`
 * seam every test here stands on, and `tauriBoundary.test.ts` /
 * `tauriBarrel.test.ts` redden on it.
 *
 * WHY THE BOARD LOADS ON MOUNT AND NOT AT BOOT. `App.tsx`'s boot
 * `Promise.all([listSpaces, listSessions, sessionRecency])` is untouched: this
 * store is loaded by `TasksBoard`'s own `useEffect`. `get_board` is not a free
 * read — it WRITES, seeding the five default stages for a Space that has none
 * (ADR 0090's lazy seeding) — so fetching it for every Space at boot would create
 * columns in Spaces whose board was never opened, and cost every launch three
 * round trips for a surface most launches never visit.
 */

/** The board plus the two things a board render needs that are NOT board rows.
 *
 *  EXTENDS [`BoardSlice`] — the slice the move verb in `taskMove.ts` is allowed to
 *  write — rather than re-declaring those fields. The type relationship is what
 *  keeps the extracted verb honest: it can paint `boardsBySpace`, clear a `boostNotes`
 *  or `boostErrors` entry and set `error`, and it cannot reach anything else on the
 *  store, because the `set`/`get` it is handed are typed to the slice and not to this
 *  interface. */
interface BoardState extends BoardSlice {
  loading: boolean;
  /** Remote task-session links, kept out of the frozen `TaskCardView` payload. */
  remoteSessionsBySpace: Record<string, RemoteTaskSession[]>;
  /** Rows returned by dispatch but not yet present in the local database. */
  remoteSessionOverridesBySpace: Record<string, RemoteTaskSession[]>;

  /** Read one Space's board. Resolves either way — a rejection lands in `error`. */
  load: (spacePath: string) => Promise<void>;
  /**
   * Read one Space's board AGAIN, SILENTLY — the repaint a model-written card needs.
   *
   * ## The gap
   *
   * `docs/features/task-board-known-gaps.md` §2 item 3: a card the model creates
   * with `create_task`, or an artifact it writes, reached no surface until the board
   * remounted. `load` had exactly two call sites — `TasksBoard`'s and
   * `WorkflowsCanvas`'s mount / Space-change effects — and nothing subscribes to a
   * task tool's result, so the write landed in the database and the board kept
   * showing the world from before it. The data was reachable; the repaint was not.
   *
   * ## The three things that make this not-`load`
   *
   *  1. **`loading` is never written.** A background refresh runs while rows are on
   *     screen. Both consumers of the flag today gate on
   *     `columns === undefined && loading` and so would not blank, but a refresh that
   *     RELIES on that is a refresh that turns into a visible flash the day anyone
   *     adds a skeleton or a dimming overlay gated on the flag alone. The promise is
   *     that the flag is untouched, and it is pinned by sampling it mid-flight.
   *  2. **`error` is not cleared on the way in** — a background re-read does not get
   *     to wipe a message the user is still reading.
   *  3. **A failure is silent.** Logged and nothing else: the rows already painted
   *     are still the best answer the client has, and a board that says "failed to
   *     load" because an opportunistic read the user never asked for tripped is a
   *     worse board than one that says nothing.
   *
   * What it SHARES with `load`, deliberately: the same command, the same `loadEpoch`
   * (so a refresh dispatched for a Space the user has left, or superseded by a newer
   * read, is dropped), the same in-flight position merge (so a debounced refresh
   * cannot undo a `set_stage_position` still in the air), and the same
   * never-rejects contract. One body, two volumes — see `readBoard`.
   */
  refresh: (spacePath: string) => Promise<void>;
  /** The cross-column drop, forwarded to the ONE owner of the move verb
   *  (`taskMove.moveTaskVerb` — the write lives there because this file is ratcheted
   *  at 710 code lines and the verb's SECOND arm, the slice-free one an advice-driven
   *  chain needs, would not fit beside it).
   *
   *  `mode` selects the contract on a MISSING board slice and nothing else: the
   *  default refuses (a drag whose endpoints cannot be seen is a stale gesture), and
   *  `NO_BOARD` writes anyway with no paint and no revert, which is the arm a chain
   *  that has no board mounted has to use. See that file's header for the whole
   *  argument, and for why the return value is the fact a swallow must not lose. */
  moveTask: (
    spacePath: string,
    taskId: string,
    toStageSlug: string,
    mode?: MoveTaskMode,
  ) => Promise<string | null>;
  /** A new card. `stageSlug` omitted lands it in the Space's FIRST stage. */
  createTask: (
    spacePath: string,
    title: string,
    body?: string | null,
    stageSlug?: string | null,
  ) => Promise<TaskRow>;
  /** Rewrite a card's TEXT (title / body / spec path) — the ONE action that does.
   *  Each `patch` key has THREE states, forwarded UNTOUCHED to the wrapper: key
   *  absent / `undefined` = KEEP the stored value, `null` = CLEAR it (`body` and
   *  `specPath` only — `title` is NOT NULL, hence `title?: string`), a string =
   *  WRITE it (`""` is a write, not a clear). Never coerce `undefined` to `null`:
   *  that turns every keep into a clear.
   *
   *  `spacePath` only locates the board slice; it is not sent to the command.
   *  Resolves the STORED `TaskRow` (trimmed title, fresh `updatedAt`) and, when the
   *  card is on the loaded board, paints `title`/`body`/`specPath`/`updatedAt` onto
   *  it in place — `sessions`, `costUsd`, `artifactKeys`, `stageSlug` and
   *  `sortOrder` are not touched. On a refusal (`empty_title`, unknown id…) it
   *  writes `error` AND REJECTS with the original error, so the editor can keep its
   *  draft and show the sentence locally (the `writeArtifact` pattern). */
  editTask: (
    spacePath: string,
    taskId: string,
    patch: { title?: string; body?: string | null; specPath?: string | null },
  ) => Promise<TaskRow>;
  /** Replace a card's TAG SET wholesale — a separate action because the command is
   *  separate (`set_task_tags`, not a fourth `editTask` argument): a tag set is
   *  replaceable as a unit where a title is not, so `""` is "this is the set now,
   *  and it is empty" and there is no KEEP / CLEAR / WRITE three-state to forward.
   *
   *  `tags` is forwarded to the wrapper UNTOUCHED — no trim, no split. Storage owns
   *  the encoding: `Db::set_task_tags` splits, trims and refuses any survivor outside
   *  the tag grammar, and it is the ONE owner so that this action and the `tag_task`
   *  host verb (two doors to one cell) cannot write different spellings of the same
   *  intent.
   *
   *  `spacePath` only locates the board slice; it is not sent to the command.
   *  Resolves the STORED `TaskRow` (the row storage re-read after the write) and
   *  paints `tags` onto the card in place — the field `withCardText` names, so a tag
   *  written here is on the card WITHOUT a `get_board` refetch. On a refusal (a
   *  malformed tag, an unknown id) it writes `error` AND REJECTS with the original
   *  error, so the editor keeps its draft and shows the sentence locally. */
  setTaskTags: (
    spacePath: string,
    taskId: string,
    tags: string,
  ) => Promise<TaskRow>;
  /** Record that a Session belongs to a card. Writes no board state. */
  linkSession: (
    taskId: string,
    sessionId: string,
    stageSlug?: string | null,
  ) => Promise<void>;
  /** The within-column drop: rewrites one column's order and persists it with ONE
   *  `reorderTasks` call.
   *
   *  `ids` is that column's WHOLE visible slice in its NEW order — the same
   *  whole-slice contract `reorderSpaces`/`reorderSessions` set, and the reason the
   *  gesture hands over a list rather than a moved id. It returns `void` rather than a
   *  promise because the optimistic slice is painted synchronously and the caller
   *  (a drag handler) has nothing to await: a rejection reverts the slice and lands in
   *  `error`, which is the only channel the UI can still show it through. */
  reorderWithinStage: (
    spacePath: string,
    stageSlug: string,
    ids: string[],
  ) => void;
  /** Put one Space's boost sentences away — the ONE dismiss button behind both the
   *  `boostNote` warning line and the `boostError` failure line. Clears both per-Space
   *  maps, because a person dismissing the sentence in front of them means both. */
  dismissBoostNote: (spacePath: string) => void;

  // -------------------------------------------------------------------------
  // The STAGE writes (issue #179 §8.1). Seven verbs, and each one re-derives the
  // WHOLE `boardsBySpace[spacePath]` slice rather than patching one entry: a Stage
  // write changes the COLUMN SET (add / delete / reorder), so a partial patch can
  // leave a column list that disagrees with the cards under it. All of them follow
  // `moveTask`'s paint → await → revert-into-`error` shape, and none of them
  // refetches — `get_board` seeds stage rows on read, so a refetch would be a
  // WIDER mutation than the one being undone.
  // -------------------------------------------------------------------------

  /** Add a column. `skill` is the ADR 0098 launch Skill; omit it for a column that
   *  launches nothing.
   *
   *  The ONE Stage write that paints NOTHING until the command resolves, and the
   *  reason is the slug: Rust derives it from the label and REFUSES a collision
   *  rather than suffixing (spec §5), so a client-side guess would be a second
   *  owner of the slug rule — and a column whose slug the database never agreed
   *  to is a column no card can point at. A refusal lands in `error` AND rethrows,
   *  because the editor must keep the label the user typed. */
  createStage: (
    spacePath: string,
    label: string,
    skill?: string | null,
  ) => Promise<StageDto>;
  /** Rename a column's LABEL. The slug does not move (spec §5 — `tasks.stage_slug`
   *  points at it by string with no foreign key). */
  renameStage: (
    spacePath: string,
    slug: string,
    label: string,
  ) => Promise<StageDto>;
  /** Set or clear the Skill a Session started from this column loads (ADR 0098).
   *  `null` CLEARS it. A second field beside `onEnter`, never a merged one. */
  setStageSkill: (
    spacePath: string,
    slug: string,
    skill?: string | null,
  ) => Promise<StageDto>;
  /** Set one column's outgoing transitions (ADR 0099) in button-render order.
   *  `[]` means "configured, and nothing may follow this column" and is NOT the
   *  same answer as the `null` that means "unconfigured, therefore unconstrained".
   *
   *  `outcomes` labels those edges POSITIONALLY — `outcomes[i]` is the name of the
   *  edge `slugs[i]`, and a `null` element means that one edge carries no label —
   *  and it must be the SAME LENGTH as `slugs` or the write refuses naming both
   *  counts, because a shifted label is a card that advances on the wrong claim.
   *
   *  OPTIONAL, and its absence is NOT "leave the labels alone": it paints and writes
   *  one `null` per edge, i.e. "this write labels nothing". That is the only default
   *  that is both arity-legal and honest — `[]` beside a non-empty `slugs` is the
   *  mismatch the storage layer refuses, and "unchanged" is a half-set the caller
   *  never asked for. A caller that means to label an edge says so. */
  setStageNext: (
    spacePath: string,
    slug: string,
    slugs: string[],
    outcomes?: (string | null)[],
  ) => Promise<StageDto>;
  /** Turn one column's **auto-advance** flag on or off (the workflow graph): a card
   *  launched here advances itself when its Session settles.
   *
   *  The SAME paint shape as `setStageSkill` — one field on the row, whole-slice
   *  re-derivation, revert-into-`error`, rethrow (this answers the stored `StageDto`
   *  and on a refusal there is not one to hand back). Nothing else on the row moves:
   *  `auto` is a THIRD question beside `onEnter`'s and `onEnterSkill`'s, and a paint
   *  that touched more than it wrote would be a second owner of the other two. */
  setStageAuto: (
    spacePath: string,
    slug: string,
    auto: boolean,
  ) => Promise<StageDto>;
  /** Set or clear one column's **extra prompt**, prepended before its Skill launch.
   *  `null` CLEARS it and is the only spelling of cleared — `""` is a stored VALUE a
   *  person typed, so an action that normalized `null` to `""` would make a prefix
   *  un-clearable, which is the `setStageNext` defect this signature exists to avoid. */
  setStagePromptPrefix: (
    spacePath: string,
    slug: string,
    prefix: string | null,
  ) => Promise<StageDto>;
  /** Set or clear one column's **position on the Workflows canvas** — the
   *  hand-arranged layout a node drag produces.
   *
   *  BOTH coordinates or NEITHER, and that is the command's rule rather than a
   *  convenience of this one: a node is a BOX, so half a coordinate is a lie about
   *  where a box is. `null, null` is the clear (the node goes back to dagre) and
   *  `0, 0` is a node a person pinned to the origin — the action passes both through
   *  and collapses neither.
   *
   *  The SAME paint shape as `setStageAuto` immediately above, and it has to be: a
   *  drag paints the node at the pointer, awaits, then re-paints from the stored row
   *  or reverts. The revert is the whole point for this action more than any other —
   *  a node left painted where the database refused to put it is a node the user
   *  believes they moved, and the next board fetch would teleport it.
   *
   *  The paint writes BOTH fields from ONE patch object, never two successive
   *  `withStage` calls: two paints would put a half-positioned slice on screen for
   *  one frame, which is the state the command refuses to store. */
  setStagePosition: (
    spacePath: string,
    slug: string,
    x: number | null,
    y: number | null,
  ) => Promise<StageDto>;
  /** Rewrite the board's column order in one pass.
   *
   *  `slugs` is the board's WHOLE visible slice in its new order — the
   *  `reorder_spaces` contract (index becomes `sort_order`, dense from 0, an
   *  unknown slug a silent no-op), NOT `reorderTasks`' refuse-unknown one. The
   *  caller passes every column it shows; this action sends that list verbatim. */
  reorderStages: (spacePath: string, slugs: string[]) => Promise<void>;
  /** Delete a column, optionally relocating its cards first.
   *
   *  `relocateTo` is the destination the editor's picker chose. The relocation is
   *  ONE bulk UPDATE inside the command's own transaction and this action NEVER
   *  calls `moveTask` per card: `move_task` runs the destination's `on_enter`, so
   *  N calls would attempt N compactions as a side effect of bookkeeping (spec
   *  §4.1). A column another column points at, a column that still holds cards
   *  without a destination, and a Space's LAST column all refuse — and the paint
   *  goes back exactly as it came. */
  deleteStage: (
    spacePath: string,
    slug: string,
    relocateTo?: string | null,
  ) => Promise<void>;
  /** The Strict-workflow opt-in (ADR 0099): does this Space's graph BIND its drags?
   *
   *  A passthrough write with NO board paint — the flag lives on the `spaces` row
   *  and changes no column, so painting anything here would be a second owner of
   *  one fact. It is also the ONE Stage action that does not need a loaded board:
   *  there is no slice for it to re-derive, so refusing it while the board had not
   *  fetched would make the editor's Switch dead for a reason that has nothing to
   *  do with the flag. */
  setBoardStrict: (spacePath: string, strict: boolean) => Promise<void>;
  /** Read the Strict flag back — the seed for the editor's Switch.
   *
   *  This is the SAME value `moveTask` enforces (both key the `spaces` row through
   *  the identical normalization), which is why the Switch is seeded from here and
   *  not from a local default or a cached `SpaceRow`: a Switch showing Strict ON
   *  over a board whose drags are all accepted is the failure that split prevents.
   *  Rejects loudly rather than answering `false`, so the editor can tell "off"
   *  from "unread". */
  getBoardStrict: (spacePath: string) => Promise<boolean>;

  // -------------------------------------------------------------------------
  // The AUTO-CHAIN GUARD pair (the workflow graph's bound). Per-SPACE, so neither
  // belongs to the board slice and neither paints anything: like the Strict pair
  // immediately above, the two fields live on the `spaces` row and change no
  // column, so painting would make this store a second owner of one fact. They are
  // here because `getBoardStrict`/`setBoardStrict` are here, for the identical
  // reason — the Stage editor drives all four and one store owns the board's writes.
  // -------------------------------------------------------------------------

  /** Set or clear one Space's auto-chain guards (the step bound and the USD
   *  ceiling a chain of auto-advancing columns runs under).
   *
   *  ONE call for the PAIR, because the write is one statement on the Rust side and
   *  has no "keep what is there" arm: whatever this hands over is exactly what
   *  lands, so a caller that changed one field still has to name the other. That is
   *  why the editor reads the pair before it writes either.
   *
   *  `null` clears a guard to "not configured", which falls back to a SHIPPED
   *  DEFAULT and is NOT unlimited; `0` is a bound a person chose ("no
   *  auto-chaining"). This action passes both through verbatim and never
   *  normalizes one into the other. Captures its failure into `error` and does NOT
   *  rethrow — the `setBoardStrict` shape: nothing to hand back. */
  setAutoGuards: (
    spacePath: string,
    maxSteps: number | null,
    ceilingUsd: number | null,
  ) => Promise<void>;
  /** Read the guards back — the seed for the editor's two numeric fields.
   *
   *  Reports the STORED pair, `null` included: the runtime applies the fallback,
   *  this never substitutes it, which is what lets the editor tell "unset" from
   *  "set to the same number". Rejects loudly rather than answering an all-`null`
   *  pair, so the editor can tell "not configured" from "unread" — the
   *  `getBoardStrict` rule, and the same one a field showing a number the Space
   *  never chose would break. */
  getAutoGuards: (spacePath: string) => Promise<AutoGuards>;

  // -------------------------------------------------------------------------
  // The ARTIFACT pair (issue #180 D1). Both are passthroughs, and the reason is
  // the wire shape: the board carries `TaskCardView.artifactKeys` ALONE, so a
  // document never enters this store at all. The optimistic pattern applies to
  // board-render state, and neither of these is any.
  // -------------------------------------------------------------------------

  /** Write (UPSERT) one Task's artifact. Resolves the `{ key, updatedAt, bytes }`
   *  meta and never the markdown; a refusal lands in `error` AND rethrows so the
   *  editor keeps the draft the user was writing. */
  writeArtifact: (
    taskId: string,
    key: string,
    markdown: string,
  ) => Promise<ArtifactMeta>;
  /** Read one Task artifact. `null` is an ANSWER (no such artifact, or no such
   *  Task — the `getTask` shape) and is not turned into an error sentence. */
  getArtifact: (taskId: string, key: string) => Promise<Artifact | null>;

  /** Replace this store's state wholesale — the store-owned half of isolation. */
  reset: () => void;
}

/** Whose `load` owns the store right now. Module scope, deliberately: it is
 *  bookkeeping about IN-FLIGHT work, not state a component renders, and
 *  `src/test/resetStores.ts` documents that it cannot reach a module `let` — so
 *  `reset()` below clears it, which is why BOTH resets are load-bearing in every
 *  new store test. */
let loadEpoch = 0;

/** Which **(Space, slug)** pairs have a `set_stage_position` write in flight.
 *
 *  MODULE SCOPE for the same reason `loadEpoch` is: it is bookkeeping about in-flight work,
 *  not state a component renders, and `src/test/resetStores.ts` cannot reach a module `let`
 *  — so `reset()` clears it and both resets are load-bearing in the tests that pin it.
 *
 *  KEYED ON THE PAIR and not on the Space, because the thing being protected is one column's
 *  two coordinates and not the whole board. A Space-wide flag would have `load` discard or
 *  freeze rows it is entitled to refresh, which is the "a view that refuses to re-read shows
 *  whatever the last view left behind" failure `WorkflowsCanvas.tsx` argues about.
 *
 *  ## The hole this closes (F3)
 *
 *  `loadEpoch` answers "which FETCH is current" and says nothing about load-against-a-WRITE.
 *  Both `TasksBoard` and `WorkflowsCanvas` call `load` on mount and the canvas renders
 *  immediately when the slice is already populated, so: board → Workflows → drag before that
 *  mount read lands → the read answers with the PRE-DRAG rows and replaces the slice. The
 *  write succeeded; the paint shows a node that was never moved. That defeats
 *  `workflowGraphLayout.ts`'s claim that its stored-first ordering "IS the anti-snap-back
 *  rule" — the ordering is right and it is simply reading a row a late fetch overwrote.
 *
 *  ## Why a MERGE and not a suppressed or deferred `set`
 *
 *  Suppressing the response would throw away the cards, labels, skills and auto flags the
 *  same read carries — a wider loss than the one being prevented, and one the canvas header
 *  explicitly argues against. Re-issuing `load` once the write settles costs an extra
 *  `get_board` PER DRAG, and `get_board` is not a pure read (ADR 0090's lazy stage seeding),
 *  on top of the two per view-hop this file already pays deliberately. A merge costs neither:
 *  the fresh rows land and only the TWO FIELDS the in-flight write owns are kept, for exactly
 *  the columns it owns. See `useTasks.load does not undo a position write that is in flight`.
 *
 *  A per-Slug COUNT and not a per-Space counter or a plain set of slugs. A Space-wide flag
 *  would have `load` discard or freeze rows it is entitled to refresh, which is the "a view
 *  that refuses to re-read shows whatever the last view left behind" failure
 *  `WorkflowsCanvas.tsx` argues about; a set of slugs would release early when two writes
 *  land on the SAME slug (the first reply to settle would unprotect the one still in flight),
 *  and **Tidy up** makes exactly that shape of overlap likely. */
const positionWritesInFlight = new Map<string, Map<string, number>>();

/** Run `body` with `(spacePath, slug)` marked as having a position write outstanding. */
const withPositionWriteInFlight = async <T>(
  spacePath: string,
  slug: string,
  body: () => Promise<T>,
): Promise<T> => {
  const slugs =
    positionWritesInFlight.get(spacePath) ?? new Map<string, number>();
  positionWritesInFlight.set(spacePath, slugs);
  slugs.set(slug, (slugs.get(slug) ?? 0) + 1);
  try {
    return await body();
  } finally {
    const left = (slugs.get(slug) ?? 1) - 1;
    if (left > 0) slugs.set(slug, left);
    else {
      slugs.delete(slug);
      if (slugs.size === 0) positionWritesInFlight.delete(spacePath);
    }
  }
};

/** The slugs of this Space with a position write outstanding, or `null` for none. */
const inFlightPositionsOf = (spacePath: string): ReadonlySet<string> | null => {
  const slugs = positionWritesInFlight.get(spacePath);
  return slugs === undefined || slugs.size === 0 ? null : new Set(slugs.keys());
};

/** Keep the in-flight position pair(s) of `fresh` from the slice `load` is about to replace.
 *  Everything else in `fresh` — every other field, every other column — is the newer answer
 *  and is taken verbatim. A column with a write in flight that the fresh read does NOT hold
 *  (deleted in another window) is left as the read reports it: inventing a row back would be
 *  the store disagreeing with the database about the column set, which is not its call. */
const keepInFlightPositions = (
  columns: StageWithTasks[],
  fresh: StageWithTasks[],
  slugs: ReadonlySet<string>,
): StageWithTasks[] => {
  const bySlug = new Map(columns.map((c) => [c.stage.slug, c]));
  return fresh.map((row) => {
    if (!slugs.has(row.stage.slug)) return row;
    const held = bySlug.get(row.stage.slug);
    if (held === undefined) return row;
    return {
      ...row,
      stage: {
        ...row.stage,
        positionX: held.stage.positionX ?? null,
        positionY: held.stage.positionY ?? null,
      },
    };
  });
};

/** Publish one Space's re-derived column set, leaving every OTHER Space's slice
 *  standing. The spread of the whole `boardsBySpace` record (and not a mutation of
 *  the nested key) is what makes the update visible to a zustand selector, which
 *  compares the slice by identity — the same reason `moveTask` spells it this way.
 *
 * It exists because all SIX paints in this file would otherwise be the same four
 * lines six times, and one of the six (the delete) already has enough going on. */
const paint = (
  set: (fn: (state: BoardState) => Partial<BoardState>) => void,
  spacePath: string,
  next: StageWithTasks[],
): void =>
  set((state) => ({
    boardsBySpace: { ...state.boardsBySpace, [spacePath]: next },
  }));

/** Feed the **ready** slot from a board read — the ONE place a mark is ever set.
 *
 * `TaskCardView.ready` is `sessions.ready` OR'd over the card's links, computed in
 * Rust: the `mark_done` host verb sets the column, `send_prompt_with_images` clears
 * it at turn start, and this read is what carries it to the bell. That is why a
 * card whose Session was never opened can wear one — the todo-word design could
 * only mark a Session whose history something had already read.
 *
 * THE CALL IS AN ACTION ON THE OTHER STORE, not a write into its map — the same
 * discipline `sessions.ts` keeps with `applyTodoUpdate` / `clearReady` — and it is
 * scoped to `spacePath` so the replace cannot touch another Space's marks.
 *
 * IT RIDES `readBoard` AND NOT `paint`, and that is a scheduling fact: `paint` is
 * what the OPTIMISTIC writes call (a move, a rename, a stage edit), and none of
 * those changes a Session's readiness. A mark therefore moves only with a READ —
 * `load` or `refresh` — which is exactly the set of moments the column can have
 * changed since the last one.
 *
 * `ticket` is the caller's, sampled BEFORE the `await` — see `readyTicket`. It cannot
 * be sampled here: by the time this runs the read has already landed, so a ticket
 * taken in this function would always be current and the guard would be vacuous.
 *
 * The slot takes `readySessions` and NOT `sessions.map(…)`: the read's claimants are
 * what let an optimistic clear withdraw ONE claim instead of the card's whole mark. */
const feedReadyMarks = (
  spacePath: string,
  ticket: number,
  columns: StageWithTasks[],
): void =>
  useInteractive.getState().applyReadyMarks(
    spacePath,
    ticket,
    columns.flatMap((column) =>
      column.tasks.map((card) => ({
        taskId: card.task.id,
        ready: card.ready,
        readySessions: card.readySessions,
      })),
    ),
  );

/** Replace ONE column's `stage` fields, leaving the cards and every other column
 *  alone. A column the slug does not name is returned UNCHANGED (same object), so
 *  a test can tell a patched slice from a rebuilt one, and a slug that no longer
 *  exists — a board reloaded mid-edit — costs nothing rather than inventing a
 *  column the Space does not have.
 *
 *  THE SLUG CANNOT MOVE, and that is enforced HERE rather than trusted to the wire:
 *  every call site below passes either a field patch or the `StageDto` the command
 *  answered, and a row whose `slug` differs from the column being patched would
 *  re-key the column — orphaning every card under it, because `tasks.stage_slug`
 *  points at the old string with no foreign key (spec §5). `slug` is pinned back
 *  from the column that was found, so the frozen-slug rule holds even against a
 *  response that disagrees. */
const withStage = (
  columns: StageWithTasks[],
  slug: string,
  patch: Partial<StageDto>,
): StageWithTasks[] =>
  columns.map((c) =>
    c.stage.slug === slug
      ? { ...c, stage: { ...c.stage, ...patch, slug: c.stage.slug } }
      : c,
  );

/** Merge a stored row's TEXT fields onto the ONE card it names, leaving the
 *  wrapper's other fields (`sessions`, `costUsd`, `artifactKeys`), the row's
 *  `stageSlug`/`sortOrder`, every other card and every other column alone. `editTask`
 *  takes `title`, `body`, `specPath` and `updatedAt` from `row`; `setTaskTags` takes
 *  `tags` and `updatedAt` and NOTHING else — stage and order belong to
 *  `moveTask`/`reorderWithinStage`, and a wholesale `task: row` could revert an
 *  in-flight optimistic move. A slice that does not hold the card (a board reloaded
 *  mid-edit) is returned UNCHANGED (same array), so the caller can tell "nothing to
 *  paint" by identity.
 *
 *  THE PAINT LIST IS THE WHOLE CONTRACT, and it is a silent one: a field the command
 *  writes but this list does not name compiles clean and simply never repaints, so the
 *  card shows the OLD value until the next `get_board`. That is why `tags` is here
 *  rather than left for a later read to cover — a tag written from the Task detail
 *  dialog has to be on the card without a refetch. Adding a writable card field means
 *  adding it HERE. */
const withCardText = (
  columns: StageWithTasks[],
  taskId: string,
  /** Every field to paint, from whichever stored row the command answered. A field
   *  the object does not name is left as the card has it — which is how one walk
   *  serves both writers without either borrowing the other's field list. */
  paint: Partial<Pick<TaskRow, "title" | "body" | "specPath" | "tags" | "updatedAt">>,
): StageWithTasks[] => {
  const at = columns.findIndex((c) =>
    c.tasks.some((t) => t.task.id === taskId),
  );
  if (at === -1) return columns;
  return columns.map((c, i) =>
    i === at
      ? {
          ...c,
          tasks: c.tasks.map((t) =>
            t.task.id === taskId
              ? { ...t, task: { ...t.task, ...paint } }
              : t,
          ),
        }
      : c,
  );
};

/** Rebuild the slice in the caller's slug order — the optimistic half of
 *  `reorderStages`. Two deliberate leniencies, both inherited from
 *  `reorderWithinStage`: a slug the slice does not hold is SKIPPED (it cannot be
 *  rendered, so inserting it would put `undefined` in the column strip), and a
 *  column the list never named stays at the END (Rust leaves its `sort_order`
 *  alone, so painting it away would blank a live column on a stale list). */
const orderBySlugs = (
  columns: StageWithTasks[],
  slugs: readonly string[],
): StageWithTasks[] => {
  const bySlug = new Map(columns.map((c) => [c.stage.slug, c]));
  const ordered = slugs
    .map((slug) => bySlug.get(slug))
    .filter((c): c is StageWithTasks => c !== undefined);
  const seen = new Set(ordered.map((c) => c.stage.slug));
  return [...ordered, ...columns.filter((c) => !seen.has(c.stage.slug))];
};

/** One board READ, in two volumes. `load` and `refresh` are the same command, the
 *  same epoch and the same merge; what differs is how loudly they speak, and that
 *  difference is the whole reason two actions exist.
 *
 *  `loud` means "nothing is on screen yet, so say so":
 *   - `loading: true` for the duration (the two consumers gate on
 *     `columns === undefined && loading`, so the spinner replaces an absent board
 *     and nothing else), and
 *   - `error: null` up front — a fresh read earns a fresh verdict.
 *
 *  `loud === false` means "rows are already painted", and then:
 *   - `loading` is NEVER written, before, during or after. That is not a
 *     micro-optimisation: both consumers happen to be safe against the flag today
 *     (`TasksBoard.tsx` and `WorkflowsCanvas.tsx` each test `columns === undefined`
 *     FIRST), and a refresh that depends on that is a refresh a future skeleton
 *     turns into a board that blanks itself on every turn. The promise is the flag
 *     is untouched, and `tasksRefresh.test.ts` samples it mid-flight to hold it.
 *   - a FAILURE is logged and otherwise silent. Good rows stay on screen; the error
 *     line the user was already reading stays as it was. A background read the user
 *     never asked for does not get to relabel a healthy board as a failed one.
 *
 *  WHY ONE FUNCTION AND NOT A BOOLEAN ON `load`: an optional flag on `load` makes
 *  every future reader of `load` ask "and which way does the caller want it?", and
 *  the answer is never "I choose at the call site" — the mount effect wants loud and
 *  the auto-refresh wants quiet, permanently. Two named actions say which one a call
 *  site means, and they share this body so the parts that MUST agree (the epoch, the
 *  position merge, the command, the never-rethrowing contract) cannot drift.
 *
 *  Never rejects, in either volume — the mount `useEffect` and a debounce timer
 *  equally must not produce an unhandled rejection. */
const readBoard = async (
  // zustand's own setter, which takes EITHER an object or a callback (this body uses
  // both: the loud arm's `{ loading: true, error: null }` and the callback that has
  // to read the current slice for the position merge). Typed the way `paint` above
  // types it — the store's `set` widens to this.
  set: (
    patch: Partial<BoardState> | ((state: BoardState) => Partial<BoardState>),
  ) => void,
  spacePath: string,
  volume: "load" | "refresh",
): Promise<void> => {
  // The epoch is the whole answer to "which fetch is still current". Switching
  // Space tabs fast fires two `get_board` calls and the SLOWER one can resolve
  // last; without this guard it would repaint the new tab's columns with the old
  // tab's board. Same shape as the `reorderEpoch` counters in `sessions.ts`.
  //
  // SHARED between both volumes ON PURPOSE, but it is NOT what makes a background
  // refresh safe against a Space switch. The increment below runs at ENTRY, before
  // the `await`, so the epoch drops a read only when a LATER-STARTING read supersedes
  // it — and a refresh dispatched for the Space the user just left, arriving AFTER the
  // mount read of the Space they landed on, holds the NEWER ticket, passes the
  // `epoch !== loadEpoch` check below, and PAINTS the old Space's slice. The net on
  // that refresh is the `spacePath` cancel effect in `hooks/useTaskBoardAutoRefresh.ts`,
  // which that hook declares load-bearing; the argument lives there and is not
  // restated here.
  loadEpoch += 1;
  const epoch = loadEpoch;
  // The READY FENCE ticket, sampled here and not inside `feedReadyMarks`: it has to
  // record when the read STARTED, and after the `await` below it always records
  // "now". A read dispatched before a `beginTurn` must not relight a bell that
  // `beginTurn` withdrew — `loadEpoch` above cannot see that, because it rejects a
  // read superseded by ANOTHER read and a turn is not a read. `readyFence` in
  // `interactive.ts` owns the argument.
  const ticket = readyTicket();
  if (volume === "load") set({ loading: true, error: null });
  try {
    const [columns, remoteSessions] = await Promise.all([
      getBoardCommand(spacePath),
      listRemoteTaskSessionsCommand(spacePath).catch(
        () => null as RemoteTaskSession[] | null,
      ),
    ]);
    if (epoch !== loadEpoch) return; // a newer read owns the store
    // The columns this read PUBLISHES, captured out of the `set` below so the ready
    // feed can read the same value the board painted. A `let` and not a re-derivation
    // after the `set`: re-deriving would mean a second read of
    // `state.boardsBySpace[spacePath]` at a later moment, and the position merge is
    // exactly the kind of thing that would then disagree with what is on screen.
    let published: StageWithTasks[] = columns;
    set((state) => {
      // F3: a position write for THIS Space that is still in flight owns its column's two
      // coordinates, and this read must not paint over them. See `positionWritesInFlight`
      // for why the fix is a merge and not a suppressed `set`.
      //
      // This merge is the reason the two volumes share a body rather than each
      // spelling the `set`. A DEBOUNCED background refresh lands a beat after a
      // canvas drag, which is precisely the window the counter is open for.
      const inFlight = inFlightPositionsOf(spacePath);
      const held = state.boardsBySpace[spacePath];
      const next =
        inFlight === null || held === undefined
          ? columns
          : keepInFlightPositions(held, columns, inFlight);
      published = next;
      const currentRemoteSessions = state.remoteSessionsBySpace[spacePath] ?? [];
      const currentOverrides = state.remoteSessionOverridesBySpace[spacePath] ?? [];
      const remainingOverrides =
        remoteSessions === null
          ? currentOverrides
          : currentOverrides.filter((override) => {
              const fetched = remoteSessions.find(
                (row) =>
                  row.taskId === override.taskId &&
                  row.deviceId === override.deviceId &&
                  row.sessionId === override.sessionId,
              );
              // The database wins at the same timestamp and whenever it is newer.
              // Absence is not a tombstone signal from this list API: a dispatch row
              // may simply not have reached the database yet. A failed read takes the
              // null arm above and preserves the same overrides.
              return fetched === undefined || fetched.updatedAt < override.updatedAt;
            });
      const merged = mergeRemoteSessionRows(
        remoteSessions ?? currentRemoteSessions,
        remainingOverrides,
      );
      return {
        boardsBySpace: { ...state.boardsBySpace, [spacePath]: next },
        remoteSessionsBySpace: {
          ...state.remoteSessionsBySpace,
          [spacePath]: merged,
        },
        remoteSessionOverridesBySpace: {
          ...state.remoteSessionOverridesBySpace,
          [spacePath]: remainingOverrides,
        },
        // The quiet volume writes NOTHING else, so `loading` is absent from the
        // patch — zustand shallow-merges, and an absent key keeps its current value
        // AND its identity.
        ...(volume === "load" ? { loading: false } : {}),
      };
    });
    // THE READY FEED, after the paint and OUTSIDE the `set`: the marks belong to a
    // different store, so they cannot ride this one's patch, and the value it reads
    // is the columns this read actually published, position merge included. A read
    // whose epoch was lost returned above, so a superseded read never feeds the slot
    // with a board that is no longer on screen.
    feedReadyMarks(spacePath, ticket, published);
  } catch (err) {
    if (volume === "refresh") {
      // Logged, and NOTHING else. See the header: the rows on screen are still the
      // best answer the client has, and the error line belongs to whatever write
      // actually failed.
      console.error(`Failed to refresh the task board for ${spacePath}:`, err);
      return;
    }
    // Captured, never rethrown (the `sessions.ts` command-failure pattern): the
    // board renders this sentence, and an action that throws out of a mount
    // `useEffect` produces an unhandled rejection instead of an error line.
    const message = describeIpcError(err);
    if (epoch === loadEpoch) set({ loading: false });
    set({ error: message });
    console.error(`Failed to load the task board for ${spacePath}:`, err);
  }
};

export const useTasks = create<BoardState>((set, get) => ({
  boardsBySpace: {},
  remoteSessionsBySpace: {},
  remoteSessionOverridesBySpace: {},
  boostNotes: {},
  boostErrors: {},
  loading: false,
  error: null,

  load: async (spacePath) => {
    // The epoch is the whole answer to "which fetch is still current". Switching
    // Space tabs fast fires two `get_board` calls and the SLOWER one can resolve
    // last; without this guard it would repaint the new tab's columns with the old
    // tab's board. Same shape as the `reorderEpoch` counters in `sessions.ts`.
    //
    // `load` is the LOUD half of `readBoard`: nothing is on screen yet, so
    // `loading: true` → the spinner is the right answer and a fresh read earns a
    // cleared error line. `refresh` is the quiet half and shares everything else.
    await readBoard(set, spacePath, "load");
  },

  refresh: async (spacePath) => {
    // THE SILENT HALF. Same read, same epoch, same in-flight position merge — and no
    // `loading` write at any point, because rows are ALREADY on screen and a flag
    // that a third file might render a spinner from is a board that flashes. The
    // three differences from `load` (no `loading`, no error clear on the way in, no
    // error write on failure) are each pinned in `tasksRefresh.test.ts`, and the
    // reasoning is at the action's declaration.
    await readBoard(set, spacePath, "refresh");
  },

  moveTask: (spacePath, taskId, toStageSlug, mode) =>
    moveTaskVerb(set, get, spacePath, taskId, toStageSlug, mode),

  createTask: async (spacePath, title, body, stageSlug) => {
    const row = await createTaskCommand(spacePath, title, body, stageSlug);
    // Land the card in the board the human is looking at, so a created Task is
    // visible without a reload. A Space whose board is NOT loaded (the modal is a
    // later task) is left alone — there is no column set here to append into.
    const columns = get().boardsBySpace[spacePath];
    if (columns) {
      const at = columns.findIndex((c) => c.stage.slug === row.stageSlug);
      // The command answers a plain `TaskRow` (`create_task` was never widened —
      // see `TaskCardView`), so the board's element is BUILT here rather than
      // spliced in raw. An empty `sessions` and a `null` cost are the truth for a
      // card that exists a moment: it has no links and no Session has reported a
      // cost. Written out rather than left undefined, because `costUsd: undefined`
      // is not this type (`number | null`) and ADR 0082's "never reported" is
      // `null`, not absence.
      //
      // `artifactKeys: []` is the same kind of truth (issue #180): a card that just
      // came into the world has no artifacts. It is a REQUIRED field, so this
      // literal must carry it — and an empty list is the honest value, not a
      // placeholder: nothing has been written against a card that is one tick old.
      //
      // `ready: false` is that same honesty one level down: `ready` is a fact the
      // BOARD computes (an OR over the linked Sessions' `sessions.ready` column),
      // and this card has no links at all — an empty OR is `false`. It is also the
      // value the board itself gives a link-free card, so the optimistic element
      // and the next server read agree. `readySessions: []` is the SAME fact stated
      // as a list, and it is required to keep the invariant
      // `ready === readySessions.length > 0` true of an optimistic card too — a `[]`
      // here is also what stops a `beginTurn` from finding a claim to withdraw.
      const card: TaskCardView = {
        task: row,
        sessions: [],
        costUsd: null,
        artifactKeys: [],
        ready: false,
        readySessions: [],
      };
      const next =
        at === -1
          ? columns
          : columns.map((c, i) =>
              i === at ? { ...c, tasks: [...c.tasks, card] } : c,
            );
      set((state) => ({
        boardsBySpace: { ...state.boardsBySpace, [spacePath]: next },
      }));
    }
    return row;
  },

  editTask: async (spacePath, taskId, patch) => {
    // The three fields go to the wrapper EXACTLY as the caller wrote them: a key
    // the patch does not carry reads as `undefined` (= KEEP), `null` stays `null`
    // (= CLEAR). No `??`, no default, no spread of defaults — any of those turns a
    // title rename into a blanked body and spec path. `spacePath` stays off the wire.
    let row: TaskRow;
    try {
      row = await editTaskCommand(
        taskId,
        patch.title,
        patch.body,
        patch.specPath,
      );
    } catch (err) {
      set({ error: describeIpcError(err) });
      console.error(`Failed to edit task ${taskId}:`, err);
      throw err;
    }
    // Read the slice NOW, after the await: a load / refresh / moveTask may have
    // replaced it while the command was in flight, and a copy captured before the
    // call would write that older board back. An unloaded Space or a card that is
    // no longer on the board is left alone (the `createTask` precedent) — the write
    // already happened, only the paint is skipped.
    const columns = get().boardsBySpace[spacePath];
    if (columns) {
      const next = withCardText(columns, taskId, {
        title: row.title,
        body: row.body,
        specPath: row.specPath,
        updatedAt: row.updatedAt,
      });
      if (next !== columns) paint(set, spacePath, next);
    }
    return row;
  },

  setTaskTags: async (spacePath, taskId, tags) => {
    // `tags` goes to the wrapper UNTOUCHED — no trim, no split, no normalise, not
    // even a `.trim()` on the whole string. ONE normalisation rule and ONE owner,
    // and the owner is storage: `Db::set_task_tags` splits, trims, drops empties and
    // then refuses any survivor outside the tag grammar. This action's twin is the
    // `tag_task` host verb, which forwards the raw string the same way, and the two
    // are DOORS to ONE cell — a trim here would write `"a, b"` where the other door
    // writes `"a,b"` for the same intent. `""` is a real write: "this is the set
    // now, and it is empty".
    let row: TaskRow;
    try {
      row = await setTaskTagsCommand(taskId, tags);
    } catch (err) {
      // The `editTask` pattern: `error` for the surfaces that already read it, and
      // the REJECTION for the caller that has to keep its draft open and say why.
      set({ error: describeIpcError(err) });
      console.error(`Failed to set tags for task ${taskId}:`, err);
      throw err;
    }
    // The slice read AFTER the await, for the reason `editTask` gives: a load or a
    // move may have replaced the board while the command was in flight. A card the
    // slice does not hold is left alone — the write happened, only the paint is
    // skipped. THE PAINT NAMES TWO FIELDS and not the row: `tags`, the one this
    // action owns, and the `updated_at` the write stamped (a stale "Updated" beside a
    // changed tag set is the same lie as a stale tag). The re-read row's `title` /
    // `body` / `specPath` are deliberately NOT taken — a row this action re-read while
    // some other write was landing must not paint over it.
    const columns = get().boardsBySpace[spacePath];
    if (columns) {
      const next = withCardText(columns, taskId, {
        tags: row.tags ?? "",
        updatedAt: row.updatedAt,
      });
      if (next !== columns) paint(set, spacePath, next);
    }
    return row;
  },

  linkSession: async (taskId, sessionId, stageSlug) => {
    // No board write, and that is a scheduling decision rather than a shape one: a
    // link is a row in `task_sessions`, not a change to a card's stage or order, and
    // the board CAN now render it (issue #174 — `TaskCardView.sessions`) but only
    // from what the last `get_board` returned. So the chip on a card reflects the
    // LAST BOARD LOAD, and a link written after that load appears on the next
    // `load`. Optimistically inventing the link here would duplicate state the
    // command already owns for a surface no component drives yet: zero call sites
    // call `linkSession` today (links are written by the harness's
    // `start_task_session`), so an optimistic write would be a path with no caller.
    await linkSessionCommand(taskId, sessionId, stageSlug);
  },

  reorderWithinStage: (spacePath, stageSlug, ids) => {
    if (ids.length === 0) return;
    const columns = get().boardsBySpace[spacePath];
    const column = columns?.find((c) => c.stage.slug === stageSlug);
    if (!columns || !column) return;
    // The order the drag replaced — the exact value the revert restores, captured
    // BEFORE the optimistic publish destroys it.
    const previous = columns;
    const byId = new Map(column.tasks.map((t) => [t.task.id, t]));
    // Rebuild the column from the dragged slice. An id the column does not hold is
    // SKIPPED (it cannot be rendered, so inserting it would put `undefined` in the
    // strip) and a card the slice never named keeps its place at the END (the same
    // new-row rule `reorderSpaces` follows, so a card created mid-drag survives the
    // write instead of vanishing with it).
    const ordered = ids
      .map((id) => byId.get(id))
      .filter((t): t is TaskCardView => t !== undefined);
    const seen = new Set(ordered.map((t) => t.task.id));
    const nextColumn = {
      ...column,
      tasks: [...ordered, ...column.tasks.filter((t) => !seen.has(t.task.id))],
    };
    const next = columns.map((c) =>
      c.stage.slug === stageSlug ? nextColumn : c,
    );
    set((state) => ({
      boardsBySpace: { ...state.boardsBySpace, [spacePath]: next },
    }));
    // ONE call for the whole slice — the third instance of the repo's
    // `reorder_spaces`/`reorder_sessions` idiom. Per-card `editTask` is not a
    // fallback but a bug: it stamps `updated_at` unconditionally (so a reorder
    // moves the last-edited clock on cards nobody edited) and N calls can
    // half-succeed, leaving a column renumbered against a card that never moved.
    // `sort_order` is PER-SPACE, not per-stage, hence `ids` is one column's slice
    // and nothing else — the verb does not renumber across stages.
    void reorderTasksCommand(spacePath, stageSlug, ids).catch((err) => {
      // Restore, do NOT refetch: `reorder_tasks` is one transaction that writes
      // NOTHING on refusal, so the pre-drag slice IS the committed state.
      console.error(`Failed to reorder ${stageSlug}:`, err);
      set((state) => ({
        boardsBySpace: { ...state.boardsBySpace, [spacePath]: previous },
        error: describeIpcError(err),
      }));
    });
  },

  dismissBoostNote: (spacePath) =>
    set((state) => {
      // BOTH maps, and both checked: one dismiss button puts away both bands, and an
      // early return that read only `boostNotes` would leave a failure line on screen
      // for a Space whose warning was dismissed. A Space holding neither is a no-op.
      if (!(spacePath in state.boostNotes) && !(spacePath in state.boostErrors)) {
        return state;
      }
      const boostNotes = { ...state.boostNotes };
      const boostErrors = { ...state.boostErrors };
      delete boostNotes[spacePath];
      delete boostErrors[spacePath];
      return { boostNotes, boostErrors };
    }),

  // -------------------------------------------------------------------------
  // The STAGE writes (issue #179 §8.1). Every one of them re-derives the WHOLE
  // slice through `paint`, and every one of them restores the captured `previous`
  // on rejection rather than refetching — see the interface block above for the
  // two rules, and `moveTask` for the pattern they came from.
  // -------------------------------------------------------------------------

  createStage: async (spacePath, label, skill) => {
    // NO optimistic paint, and the slug is the whole reason (see the interface
    // block): Rust derives it from the label and refuses a collision instead of
    // suffixing, so there is nothing honest to paint before the answer arrives.
    // The error is written AND the rejection rethrown — the editor holds the label
    // the user typed and has to decide whether to keep it on screen.
    try {
      const row = await createStageCommand(spacePath, label, skill);
      const columns = get().boardsBySpace[spacePath];
      if (columns) {
        // Place the new column where its stored `sort_order` puts it rather than
        // always last: `get_board` returns columns in `sort_order`, so a paint that
        // ignored the number would show the column in one place and reload it into
        // another. T1 assigns the next `sort_order` for a fresh column, which lands
        // it last anyway — the placement rule is what makes that true rather than
        // assumed.
        const at = columns.findIndex((c) => c.stage.sortOrder > row.sortOrder);
        const next = [...columns];
        next.splice(at === -1 ? next.length : at, 0, { stage: row, tasks: [] });
        paint(set, spacePath, next);
      }
      return row;
    } catch (err) {
      set({ error: describeIpcError(err) });
      console.error(`Failed to create stage ${label} in ${spacePath}:`, err);
      throw err;
    }
  },

  renameStage: async (spacePath, slug, label) => {
    const previous = get().boardsBySpace[spacePath];
    // The guess is the label ALONE — every other field of the row (skill, edges,
    // `onEnter`) is whatever the last load said, because this verb writes nothing
    // else. An unloaded Space still gets the WRITE: there is no slice to paint, so
    // refusing would silently drop a rename the command would have applied.
    if (previous) paint(set, spacePath, withStage(previous, slug, { label }));
    try {
      const row = await renameStageCommand(spacePath, slug, label);
      if (previous) {
        // Merge the STORED row back over the guess, so a trimmed or normalised
        // label shows what the database kept rather than what was typed.
        paint(
          set,
          spacePath,
          withStage(get().boardsBySpace[spacePath]!, slug, row),
        );
      }
      return row;
    } catch (err) {
      if (previous) paint(set, spacePath, previous);
      set({ error: describeIpcError(err) });
      console.error(`Failed to rename stage ${slug}:`, err);
      // Rethrown, and the reason is the return type: this action answers the
      // stored `StageDto`, and on a refusal there ISN'T one — handing back the
      // guessed row would be the confident lie `reorderTasks`' doc warns about in
      // the other direction. The three `void` Stage writes (`reorderStages`,
      // `deleteStage`, `setBoardStrict`) do NOT rethrow, matching `moveTask`: they
      // have nothing to hand back and the reverted slice is the whole report.
      throw err;
    }
  },

  setStageSkill: async (spacePath, slug, skill) => {
    const previous = get().boardsBySpace[spacePath];
    // `onEnter` is NOT touched here and that is ADR 0098's point: the Skill is a
    // SECOND column beside it, so a column can compact AND load a Skill. Merging
    // the two would print the Skill where the board advertises `compact`.
    if (previous)
      paint(
        set,
        spacePath,
        withStage(previous, slug, { onEnterSkill: skill ?? null }),
      );
    try {
      const row = await setStageSkillCommand(spacePath, slug, skill ?? null);
      if (previous)
        paint(
          set,
          spacePath,
          withStage(get().boardsBySpace[spacePath]!, slug, row),
        );
      return row;
    } catch (err) {
      if (previous) paint(set, spacePath, previous);
      set({ error: describeIpcError(err) });
      console.error(`Failed to set the skill of stage ${slug}:`, err);
      throw err; // see `renameStage`'s note for why this arm rethrows
    }
  },

  setStageNext: async (spacePath, slug, slugs, outcomes = slugs.map(() => null)) => {
    const previous = get().boardsBySpace[spacePath];
    // The list goes in verbatim — order is the render order AND the card's primary
    // next step (spec §7.1), so sorting or deduplicating it here is a different
    // workflow painted as the one the user asked for. `[]` stays `[]`: configured,
    // leading nowhere, which is NOT the `null` that means unconstrained.
    //
    // BOTH columns paint together and BOTH go to the command, from ONE object. They
    // are positional, so a paint that moved `nextSlugs` while leaving the stored
    // `nextOutcomes` on screen would show a graph whose labels point at edges that
    // are no longer there — the exact wrong-claim advance the length check at storage
    // refuses, reproduced client-side for the length of a round trip.
    const patch = { nextSlugs: slugs, nextOutcomes: outcomes };
    if (previous) paint(set, spacePath, withStage(previous, slug, patch));
    try {
      const row = await setStageNextCommand(spacePath, slug, slugs, outcomes);
      const painted = withStage(get().boardsBySpace[spacePath]!, slug, row);
      if (previous) paint(set, spacePath, painted);
      return row;
    } catch (err) {
      // An unknown slug or a self-loop REFUSES rather than dropping the entry
      // (spec §4) — a silently-shrunk workflow is the failure that rule exists to
      // prevent, and the revert is what stops the editor showing the shrunk one.
      if (previous) paint(set, spacePath, previous);
      set({ error: describeIpcError(err) });
      console.error(`Failed to set the destinations of stage ${slug}:`, err);
      throw err;
    }
  },

  setStageAuto: async (spacePath, slug, auto) => {
    const previous = get().boardsBySpace[spacePath];
    // The flag alone. `auto` rides on the `StageDto` the row already holds, so the
    // paint has a stored value to start from and no separate read to wait for —
    // unlike the Strict Switch, which is seeded from `getBoardStrict` because the
    // flag is NOT on any row the board read returns.
    if (previous) paint(set, spacePath, withStage(previous, slug, { auto }));
    try {
      const row = await setStageAutoCommand(spacePath, slug, auto);
      if (previous)
        paint(
          set,
          spacePath,
          withStage(get().boardsBySpace[spacePath]!, slug, row),
        );
      return row;
    } catch (err) {
      // The card a person is looking at does NOT move on this failure — the runtime
      // that advances it reads the stored flag, and the stored flag did not change.
      // Leaving the row painted ON over a Space that refused would be the
      // Switch-showing-Strict-over-a-lenient-board failure one control over.
      if (previous) paint(set, spacePath, previous);
      set({ error: describeIpcError(err) });
      console.error(`Failed to set the auto flag of stage ${slug}:`, err);
      throw err; // see `renameStage`'s note for why this arm rethrows
    }
  },

  setStagePromptPrefix: async (spacePath, slug, prefix) => {
    const previous = get().boardsBySpace[spacePath];
    // `prefix` verbatim, INCLUDING `""`: an empty string is a stored VALUE and the
    // paint has to show the value the database will hold, not the `null` the row
    // held before. Normalizing `""` to `null` here would paint a clear the write did
    // not perform — and normalizing `null` to `""` would make the field un-clearable.
    if (previous)
      paint(
        set,
        spacePath,
        withStage(previous, slug, { promptPrefix: prefix }),
      );
    try {
      const row = await setStagePromptPrefixCommand(spacePath, slug, prefix);
      if (previous)
        paint(
          set,
          spacePath,
          withStage(get().boardsBySpace[spacePath]!, slug, row),
        );
      return row;
    } catch (err) {
      if (previous) paint(set, spacePath, previous);
      set({ error: describeIpcError(err) });
      console.error(`Failed to set the prompt prefix of stage ${slug}:`, err);
      throw err;
    }
  },

  setStagePosition: async (spacePath, slug, x, y) =>
    // F3: the whole action is bracketed by the in-flight marker — BEFORE the optimistic paint
    // and until the reply lands — so a `load` that resolves anywhere in that window merges
    // this column's pair instead of painting the pre-drag row over it. Bracketing only the
    // command call would leave the gap between the paint and the call open, which is the
    // window a mount-time `get_board` actually lands in. See `positionWritesInFlight`.
    withPositionWriteInFlight(spacePath, slug, async () => {
      const previous = get().boardsBySpace[spacePath];
      // A HALF pair is not painted, because there is nothing honest to paint: a node
      // at a known X and an unknown Y is the state the command refuses to STORE, and
      // putting it on screen for one frame would show the user a node at a place the
      // database will never hold. The command still runs and still refuses, so the
      // refusal lands in `error` and rethrows like every other Stage write — the
      // store does not invent a second verdict, it just declines to paint a lie.
      const paired = (x === null) === (y === null);
      // ONE patch, BOTH fields, so no frame ever holds half a position. `null` is
      // written as `null` and `0` as `0`: the two are distinct stored states and
      // normalizing either would silently move or silently free a node.
      if (previous && paired)
        paint(
          set,
          spacePath,
          withStage(previous, slug, { positionX: x, positionY: y }),
        );
      try {
        const row = await setStagePositionCommand(spacePath, slug, x, y);
        if (previous)
          paint(
            set,
            spacePath,
            withStage(get().boardsBySpace[spacePath]!, slug, row),
          );
        return row;
      } catch (err) {
        // THE COLUMN THIS WRITE OWNS goes back, and NOTHING ELSE does.
        //
        // This arm used to read `paint(set, spacePath, previous)` — the whole slice captured at
        // action entry — and its comment claimed *"The node goes back exactly where it was."*
        // That sentence was false, and false in the worst direction: with two drags in flight,
        // the second one's paint is inside the first one's `previous`, so a rejected drag A
        // repaints a SUCCEEDED drag B back to its pre-drag position while the database holds
        // B's new pair. The picture then contradicts the store, and the next `get_board`
        // contradicts the picture. `Tidy up` is the sharpest trigger, because it fires N
        // writes per click and one mid-list failure re-paints every later success as still
        // hand-arranged (known-gaps §10d).
        //
        // So the revert is `withStage(…, slug, the row this column had)`. Reverting only the
        // owned column is not a weaker guarantee either: this action's paint touched exactly
        // one column's two coordinates, so exactly those two fields are what it can undo.
        //
        // The revert matters MORE here than on any sibling action: the paint follows a
        // POINTER, so a node left at the drop point over a Space that refused the write is a
        // node the user believes they moved until the next fetch teleports it back.
        if (previous && paired) {
          const owned = previous.find((c) => c.stage.slug === slug);
          // A slug the captured slice cannot name was never painted by this action, so there
          // is nothing to undo — the ghost case, where the whole-slice version used to
          // "revert" by re-publishing an array nobody had changed.
          if (owned !== undefined) {
            // BOTH COORDINATES, spelled out, and `undefined` normalised to `null`. Handing
            // `withStage` the captured `StageDto` wholesale would NOT work: `withStage`
            // spreads the patch, and a row read from a database that predates the two columns
            // — or from a test factory that omits them — has the keys ABSENT rather than
            // `null`, so the spread leaves the painted numbers in place and the revert silently
            // does nothing. Measured: the canvas's `puts the box back and says why…` case
            // failed with `expected { x: 160, y: 110 } to be null` for exactly that reason.
            // `null` is the wire's only "never arranged", and `storedPositionOf` reads it and
            // `undefined` identically, so this is the same fact spelled in the form the undo
            // can carry.
            paint(
              set,
              spacePath,
              withStage(get().boardsBySpace[spacePath] ?? previous, slug, {
                positionX: owned.stage.positionX ?? null,
                positionY: owned.stage.positionY ?? null,
              }),
            );
          }
        }
        set({ error: describeIpcError(err) });
        console.error(`Failed to set the position of stage ${slug}:`, err);
        throw err; // see `renameStage`'s note for why this arm rethrows
      }
    }),

  reorderStages: async (spacePath, slugs) => {
    const previous = get().boardsBySpace[spacePath];
    if (previous) paint(set, spacePath, orderBySlugs(previous, slugs));
    try {
      // `slugs` verbatim, never `previous.map(c => c.stage.slug)`: this is the
      // `reorder_spaces` contract (renumber everything the caller shows, an unknown
      // slug a silent no-op), and the caller owns the order it asked for.
      await reorderStagesCommand(spacePath, slugs);
    } catch (err) {
      if (previous) paint(set, spacePath, previous);
      set({ error: describeIpcError(err) });
      console.error(`Failed to reorder the stages of ${spacePath}:`, err);
    }
  },

  deleteStage: async (spacePath, slug, relocateTo) => {
    const previous = get().boardsBySpace[spacePath];
    if (previous) {
      // THE FIVE-COMPACTIONS RULE, and this paint is why it is a paint. The cards
      // in the deleted column move to the destination HERE, in the client's own
      // copy of the slice — they do NOT go through `moveTask`. `move_task` reads
      // the destination's `on_enter` and fires its boost, so relocating five cards
      // with five calls would attempt FIVE COMPACTIONS as a side effect of deleting
      // a column (spec §4.1, which asks for the same asymmetry on the Rust side:
      // ONE bulk `UPDATE … SET stage_slug` inside the delete's transaction). The
      // pin is `NEVER calls moveTask for the cards the deleted column held` in this
      // file's tests.
      const doomed = previous.find((c) => c.stage.slug === slug);
      const rest = previous.filter((c) => c.stage.slug !== slug);
      const next =
        doomed === undefined || relocateTo === undefined || relocateTo === null
          ? rest
          : rest.map((c) =>
              c.stage.slug === relocateTo
                ? {
                    ...c,
                    tasks: [
                      ...c.tasks,
                      // `stageSlug` travels with the card, exactly as `moveTask`'s
                      // optimistic slice does it: a card still naming the column it
                      // left makes the NEXT drag read a stage the card is not in.
                      ...doomed.tasks.map((card) => ({
                        ...card,
                        task: { ...card.task, stageSlug: relocateTo },
                      })),
                    ],
                  }
                : c,
            );
      paint(set, spacePath, next);
    }
    try {
      await deleteStageCommand(spacePath, slug, relocateTo);
    } catch (err) {
      if (previous) paint(set, spacePath, previous);
      set({ error: describeIpcError(err) });
      console.error(`Failed to delete stage ${slug}:`, err);
    }
  },

  setBoardStrict: async (spacePath, strict) => {
    // No slice read, no paint, no guard on a loaded board — see the interface
    // block. The flag lives on the `spaces` row and binds DRAGS (`move_task` checks
    // it), so the board shows the consequence of it on the next refused drop rather
    // than on this call.
    try {
      await setBoardStrictCommand(spacePath, strict);
    } catch (err) {
      set({ error: describeIpcError(err) });
      console.error(`Failed to set the strict workflow of ${spacePath}:`, err);
    }
  },

  getBoardStrict: async (spacePath) => {
    try {
      return await getBoardStrictCommand(spacePath);
    } catch (err) {
      // Captured for the error line AND rethrown: `false` is a FACT about the
      // Space and a swallowed failure would hand the editor that fact as its
      // default, which is the Switch-showing-Strict-over-a-lenient-board failure
      // this read exists to prevent.
      set({ error: describeIpcError(err) });
      console.error(`Failed to read the strict workflow of ${spacePath}:`, err);
      throw err;
    }
  },

  setAutoGuards: async (spacePath, maxSteps, ceilingUsd) => {
    // No slice read, no paint, no guard on a loaded board — the guards live on the
    // `spaces` row and change no column, exactly as `setBoardStrict` above, and for
    // the same stated reason. Both values pass through VERBATIM: `null` is a clear
    // and `0` is a bound, and a `?? 0` or a `|| null` anywhere in this action would
    // turn one into the other on the one field whose whole meaning is the
    // difference (ADR 0082's `NULL` ≠ `0.0`).
    try {
      await setAutoGuardsCommand(spacePath, maxSteps, ceilingUsd);
    } catch (err) {
      set({ error: describeIpcError(err) });
      console.error(
        `Failed to set the auto-chain guards of ${spacePath}:`,
        err,
      );
    }
  },

  getAutoGuards: async (spacePath) => {
    try {
      // The stored pair, `null`s included — no fallback is substituted here. The
      // editor renders the fallback as a CAPTION ("unset falls back to
      // DEFAULT_AUTO_MAX_STEPS"), which is the only way a person can tell a bound
      // they chose from one they inherited.
      return await getAutoGuardsCommand(spacePath);
    } catch (err) {
      // Captured AND rethrown, the `getBoardStrict` rule: an all-`null` pair is a
      // FACT about the Space ("nothing configured, so the shipped bound governs")
      // and a swallowed failure would hand the editor that fact as its default,
      // printing a field that claims "unset" over a Space with a real ceiling.
      set({ error: describeIpcError(err) });
      console.error(
        `Failed to read the auto-chain guards of ${spacePath}:`,
        err,
      );
      throw err;
    }
  },

  // -------------------------------------------------------------------------
  // The ARTIFACT pair (issue #180 D1). Both are passthroughs — the board carries
  // `artifactKeys` alone, so no artifact state lives in this store and there is
  // nothing to paint, revert or re-derive. The `error` cell is written for the
  // line the surface renders, and the rejection is RETHROWN because both callers
  // are `await`ed by a component that has to keep its draft (write) or tell "empty"
  // from "failed" (read).
  // -------------------------------------------------------------------------

  writeArtifact: async (taskId, key, markdown) => {
    try {
      return await writeArtifactCommand(taskId, key, markdown);
    } catch (err) {
      set({ error: describeIpcError(err) });
      console.error(`Failed to write artifact ${key} on ${taskId}:`, err);
      throw err;
    }
  },

  getArtifact: async (taskId, key) => {
    try {
      // `null` passes straight through — the `getTask` shape, where "not there" is
      // an answer and not a failure. Turning it into an `error` sentence would make
      // "this card has no spec" unreadable as distinct from a broken read.
      return await getArtifactCommand(taskId, key);
    } catch (err) {
      set({ error: describeIpcError(err) });
      console.error(`Failed to read artifact ${key} on ${taskId}:`, err);
      throw err;
    }
  },

  reset: () => {
    // The module counter moves too, so a `load` still in flight when a test resets
    // cannot land afterwards and repopulate a store the NEXT case believes is
    // clean. `setState(…, true)` is the no-merge rule `resetStores.ts` states: a
    // partial reset would leave the rest of the dirty slice standing.
    positionWritesInFlight.clear();
    loadEpoch += 1;
    set(useTasks.getInitialState(), true);
  },
}));
