import type { AcpSessionUpdate } from "../lib/tauri";
import { sessionFieldOf } from "../lib/sessionLookup";
import { useSessions } from "./sessions";
import { useTaskAssistant } from "./taskAssistant";

/**
 * The **board-write signal** — "a board verb just RAN in this Space, so a board
 * showing that Space is now stale" — plus the recogniser that decides which
 * `session/update` frames mean that.
 *
 * ## Why a module and not a store field
 *
 * The raiser lives OUTSIDE React and outside every store. It is reached from the
 * batched `session-update` seam (`lib/batchSessionUpdates`' callback, wired in
 * `App.tsx`), which runs per frame, on a callback that is deliberately not a store
 * action and must not become one: a store field means a `setState`, and a `setState`
 * per frame is the render storm the batcher exists to prevent. It is also the shape
 * `attentionFocusSignal.ts` already ships for the same problem — a raiser that runs
 * in an event callback, a consumer mounted in a different subtree that may not even
 * exist yet, and a value both can see without either owning the other. A `useState`
 * in either half is invisible to the other; a module `let` is visible to both.
 *
 * It sits under `store/` and not `lib/` for one mechanical reason: it reads store
 * state (`useSessions`, and `useTaskAssistant` for the sidecar fallback) to resolve the
 * Space a write happened in, and `lib/layerBoundary.test.ts` forbids a runtime edge
 * from `lib/` up into `store/`.
 *
 * ## Why the tick is PER-SPACE, and why it is a PRIMITIVE
 *
 * `useTaskBoardAutoRefresh`'s consumers each render ONE Space's board, and
 * `useSyncExternalStore` compares snapshots with `Object.is`. A per-Space `number`
 * therefore does two jobs at once: a Space nobody is looking at cannot repaint the
 * Space somebody is (one board write, one subscriber woken), and the snapshot is a
 * primitive, so no selector can hand back a fresh object and re-render forever — the
 * rule `lib/sessionLookup.ts` and `useActiveSpaceCwd.ts` both record. A `Map` or an
 * object snapshot would be that bug; a `number` per Space cannot be.
 *
 * ## Why it only ticks WHILE SUBSCRIBED
 *
 * `raiseBoardWrite` returns immediately when there are no listeners: "nobody is
 * listening" means both no work and no memory, so the tick map cannot accumulate one
 * entry per board write for a board nobody opened. This is the same cost argument
 * `useTaskBoardAutoRefresh` makes for living on the board surface instead of on
 * `App` — an app with no board mounted does zero board work. The consumer subscribes
 * on mount and the board's own mount re-reads anyway, so a raise nobody heard costs
 * nothing that was owed.
 *
 * ## THE FRAME PAIR (read this before simplifying the recogniser)
 *
 * The tool's NAME and the write's OUTCOME arrive on DIFFERENT frames. Measured in
 * the pinned crate (`fulcrum-harness` `normalize.rs`, the `tool_execution_*` arms):
 *
 * | RPC event                | `sessionUpdate`       | `title` | settling `status` | `rawOutput` |
 * |--------------------------|-----------------------|---------|-------------------|-------------|
 * | `tool_execution_start`   | `tool_call` (or `tool_call_update` if the id was already announced) | YES | `in_progress` | — |
 * | `tool_execution_update`  | `tool_call_update`    | —       | **key absent**    | live partial |
 * | `tool_execution_end`     | `tool_call_update`    | —       | `completed`/`failed` | final |
 *
 * So a guard that fires on the NAME (a title-only guard) reads the board before
 * `create_task` has committed — the exact stale-board symptom this branch exists to
 * remove, surviving silently because the read succeeds. And a guard that waits for the
 * OUTCOME alone never sees a name, because the terminal frame carries no `title` at
 * all. That is also why a single-frame guard that demands a name AND an outcome on one
 * frame **never fires on the native harness**: no frame the normaliser emits has both,
 * so such a guard is green in a fixture-driven test and dead against a real Session —
 * the "looks configured, does nothing" failure. Hence the two-state machine: park on
 * the name, raise on that id's terminal frame.
 *
 * ## The park key is `(sessionId, toolCallId)`, never a bare `toolCallId`
 *
 * The pair, not the id, is what `parked` is keyed on (`parkKey` below). The reason is
 * recorded in `src/lib/attention.ts`: *"Some OpenAI-compatible gateways index tool-call
 * ids per response (`call_0`, `call_1`), so an id CAN recur across turns … Nothing here
 * may assume a gate id is globally unique."* Every other consumer of the id scopes it —
 * `src/lib/transcript/reducer.ts` keys tool calls inside a per-Session array and
 * `src/lib/chatSessionDerivations.ts` correlates by `(source, toolCallId)` — so this
 * module scopes it the same way, over the two parameters the recogniser is already
 * handed. Keyed on the id alone, Session A parking `call_0` in `/w/alpha` would be
 * overwritten by Session B parking the same `call_0` in `/w/beta`: A's terminal frame
 * would then raise **`/w/beta`**'s tick (a read for the wrong Space) and B's would find
 * nothing parked (a missed read for the right one). Both halves of that are pinned by
 * `the SAME toolCallId in TWO Sessions raises each Space for its OWN write` in
 * `boardWriteSignal.test.ts`.
 *
 * ## Why the recogniser keys on the tool NAME and never on the result payload
 *
 * The obvious refinement — "check `details` to see whether the write actually
 * changed a row" — is not available, and the reason is a type identity. The board
 * read answers `TaskCardView` (`src/lib/tauri/types.ts`), which wraps a `TaskRow` and
 * adds `sessions`, `costUsd`, `artifactKeys`, `ready` and `readySessions`; a host write
 * verb answers the bare storage `TaskRow`, which has NO such fields, and
 * `agent/host_tools/tests/shape.rs`'s
 * `a_write_answer_reports_the_row_without_artifact_keys` pins exactly that absence
 * (`row.get("artifactKeys").is_none()`) as the write answer's shape. So the payload a
 * `create_task` returns is a different shape from the thing the board renders, it
 * differs again per verb, and a reader that keyed on it would be a fourth reader of
 * five different tool-result shapes — with `write_artifact` answering
 * `artifactMeta`, not a row at all. The tool name is the only fact that is (a)
 * present on the frame, (b) stable across verbs, and (c) already the authority for
 * "this changes what `get_board` returns". Over-triggering is cheap here — one
 * idempotent `get_board` — under-reading is the bug.
 *
 * ## Why `status` IS used here, the right opposite of `advanceAdvice.ts`
 *
 * `advanceAdvice.ts` refuses to branch on `status` and says why: for a LAUNCH, a
 * false "not final" would silently stop the chain, so the cost of guessing wrong
 * falls on the feature. This module's cost function is inverted. Here `status` is the
 * ONLY thing that separates the settle from a live partial (the partial arm writes no
 * `status` key — the row of the table above), and the failure mode of a wrong guess
 * is one extra or one missing idempotent `get_board`, never a lost write: an
 * un-raised frame still repaints at the turn's settle edge. Same field, opposite
 * decision, because the two features pay for a mistake in different currencies.
 *
 * ## Why a cancelled turn RAISES, and why that is correct
 *
 * The harness's `close_announced_tool_calls` sweep emits a terminal frame for every
 * announced call, so a parked call that never dispatched arrives as `failed`. A
 * cancelled `create_task` therefore costs one `get_board` that finds nothing new.
 * There is deliberately NO `isError` clause: distinguishing refused from completed
 * would mean reading the result payload (out of scope, see the section above), and
 * what it would suppress is a read that is merely cheap.
 *
 * ## NO `rawOutput`, NO `details`, NO persistence
 *
 * The recogniser touches neither field, at any point — see the payload section. And
 * nothing here is stored: no `STORAGE_KEY`, no `localStorage`, no seeding at import.
 * A board repaint restored on launch would name a write that already happened.
 *
 * ## WHO RAISES IT AND WHO READS IT, TODAY (both halves are in production)
 *
 *  - **The raiser** is `src/App.tsx`: the post-`apply` observer it hands
 *    `createBatchedSessionUpdate` — the same callback that already carries the
 *    `mark_done` claim seam — calls `noteBoardWriteFrame` once per batched item, so a
 *    board verb's terminal frame raises on a live frame, mid-turn.
 *  - **The consumer** is `src/hooks/useTaskBoardAutoRefresh.ts`, which reads the tick
 *    as `useSyncExternalStore(subscribeBoardWrite, () => boardWriteTick(spacePath), …)`
 *    and turns it into the silent `refresh` (its own header names the settle as the
 *    second trigger of the same debounce).
 *
 * The "one module-scope `let`, two halves that cannot see each other through React"
 * argument at the top of this header is therefore not hypothetical: both halves ship,
 * in different files, and neither owns the other.
 *
 * ⚠ **THE STATE IS MODULE-SCOPED**: `ticks`, `parked` and `listeners` outlive every
 * component and every test case, and `resetStores()` cannot reach them (its own
 * header states that a module `let` is not store state). Every test file that can
 * raise MUST call `resetBoardWriteSignal()` in a FILE-LEVEL `beforeEach`.
 * `attentionFocusSignal.ts` is the precedent for the HALF of that rule that is
 * genuinely shared — a module-scoped value outside React's reach that a test has to
 * put back by hand — and it is deliberately NOT cited for the rest: that module has no
 * `resetX()` export and clears no listener set, and `src/test/resetStores.ts`'s own
 * header states plainly that `resetModuleFlags()` does NOT cover the `listeners` sets
 * these modules hold. Clearing `listeners` here is this module's own addition, and the
 * reason it needs one is the instrument in `src/App.boardWrite.test.tsx`: a test that
 * subscribes a counting listener and leaves it installed notifies every later case in
 * the file. THE FILES THAT **DO** RAISE TODAY are the production raiser `src/App.tsx`
 * (through the recogniser below) and three test files — `src/store/boardWriteSignal.test.ts`
 * (the unit tests, which raise directly), `src/components/TasksBoardAutoRefresh.test.tsx`
 * (which calls `raiseBoardWrite` itself rather than pushing a frame, so the tick → read
 * leg can be tested without a seam), and `src/App.boardWrite.test.tsx` (which pushes
 * real frame pairs through `App.tsx`'s callback and holds a subscriber). All three call
 * `resetBoardWriteSignal()` in a file-level `beforeEach`. That list is complete for what
 * raises NOW and is NOT a promise about the future: ANY test file that renders `<App />`
 * registers the very batcher callback that calls `noteBoardWriteFrame` — as
 * `src/App.test.tsx`, `src/App.workflows.test.tsx`, `src/App.mail.test.tsx` and
 * `src/App.updateCheck.test.tsx` all do today, none of them resetting — so such a file
 * CAN raise without ever importing this module, and must call `resetBoardWriteSignal()`
 * in a file-level `beforeEach` before it pushes a board-verb frame. Vitest isolates per
 * file, so the exposure is intra-file; it is dormant in those four only because none of
 * them pushes a frame yet.
 */

/** The board verbs whose execution changes what `get_board` returns. Reads are absent
 *  on purpose: `list_board` / `get_task` / `get_artifact` change nothing.
 *
 *  `tag_task` is one of the writes, and the definition is what admits it rather than
 *  any judgement about importance: a card's tag set is part of what `get_board`
 *  answers (`BoardRow` carries `tags`), so a `tag_task` that raised nothing left an
 *  open Task detail dialog rendering the OLD tags for the rest of the turn. */
export const BOARD_WRITE_TOOLS: readonly string[] = [
  "create_task",
  "edit_task",
  "move_task",
  "write_artifact",
  "tag_task",
  "mark_done",
];

/** The ceiling on parked-but-not-yet-settled calls. A terminal frame that never
 *  arrives (a batch dropped because `apply` threw, a frame still pending when the page
 *  went away — both documented in `lib/batchSessionUpdates.ts`) would otherwise leak
 *  one entry per tool call for the life of the app. 256 is far above any real
 *  in-flight window and far below anything that could matter as memory. */
const MAX_PARKED_CALLS = 256;

/** Raised ticks, per Space. A `number` and never `undefined` — see the header. */
const ticks = new Map<string, number>();

/** Announced board writes waiting for their terminal frame, keyed by
 *  `parkKey(sessionId, toolCallId)` → the Space the write was announced in, or `null`
 *  when neither lookup in `spaceOfWriter` named one. Resolved at PARK, so the value is a
 *  plain `string | null` (the header's three reasons).
 *
 *  A `let` rather than a `const` so the test-only reset below can swap in a fresh map
 *  instead of calling the map's `clear` — that keeps the "the bound is evict-oldest,
 *  never a bulk clear" rule greppable as a single literal. */
let parked = new Map<string, string | null>();

/** The PARK KEY: `(sessionId, toolCallId)` as one composite string.
 *
 *  A bare `toolCallId` is NOT a key. `lib/attention.ts` states it plainly: *"Some
 *  OpenAI-compatible gateways index tool-call ids per response (`call_0`, `call_1`), so
 *  an id CAN recur across turns … Nothing here may assume a gate id is globally
 *  unique."* Every other consumer scopes it — `lib/transcript/reducer.ts` keys tool
 *  calls inside a per-Session array and `lib/chatSessionDerivations.ts` correlates by
 *  `(source, toolCallId)` — so this map is scoped the same way, over the pair the
 *  recogniser already has as parameters. Keyed on the id alone, Session A's park in
 *  `/w/alpha` would be overwritten by Session B's park of the same id in `/w/beta`, and
 *  A's terminal frame would then raise `/w/beta`'s tick (a read for the wrong Space)
 *  while B's found nothing parked (a missed read for the right one).
 *
 *  `NUL` as the separator because no producer in this tree emits one in either a
 *  Session id or a tool-call id, so no pair can collide with a different pair by
 *  string concatenation. That is an assertion about the producers and not a proof
 *  about the alphabet: nothing here validates or parses either id, so a future
 *  producer that did emit a NUL would break the pairing. */
const parkKey = (sessionId: string, toolCallId: string): string =>
  `${sessionId}\u0000${toolCallId}`;

/** The `useSyncExternalStore` listeners. Iterated as a COPY — the shape
 *  `attentionFocusSignal.ts` uses — so a listener that unsubscribes during the
 *  notification cannot skip its neighbour. */
const listeners = new Set<() => void>();

/** Resolve the Space a board write happened in, for the Session that wrote it.
 *
 *  TWO lookups, in this order, and the order is the contract:
 *
 *  1. **The three-list walk** (`sessionFieldOf` over live → history → archived) — every
 *     ordinary Session, and it wins because a live row is current truth.
 *  2. **The Task Assistant sidecar maps**, as a fallback. A sidecar Session is INVISIBLE
 *     to the walk by design: `SessionManager::list_sessions` retains OUT
 *     `db.task_assistant_session_ids()`, so a sidecar id is in none of the three lists.
 *     And the sidecar is the ONE writer this feature exists for — its allowlist
 *     (`TASK_ASSISTANT_TOOLS`) is `create_task` / `edit_task` / `move_task` /
 *     `write_artifact`, and `components/TasksBoard.tsx` mounts it beside the board it
 *     writes — so a walk-only resolver parks `null` and the human using the board's own
 *     assistant sees nothing repaint until the turn settles. `activeSessionBySpace` is
 *     read first (the id `sendPrompt` is driving), then every Space's `sessionsBySpace`
 *     record, whose `spacePath` is the field that names the owner directly. The second
 *     map is not decoration: `activeSessionBySpace` moves on a RESUME while a turn is
 *     still in flight, and then the record is all that is left.
 *
 *  A Mail Session deliberately gets NO third lookup. Its id is filtered out of the walk too,
 *  but unlike the sidecar there is nothing to resolve it FROM: `useMail` / `store/mailAi.ts`
 *  hold no per-Space map (`activeMailSessionId` is one id), and the Session's `cwd` is
 *  `mail_service.mail_workspace_dir()` — a directory no board can ever be keyed on, since the
 *  walk's `cwd` values are Space paths. The board a Mail Session writes is named only by a
 *  model-supplied `space_path` in a result payload this module refuses to read (see the payload
 *  section). It stays a documented residual in `docs/features/task-board-known-gaps.md` §2 item
 *  3, as does a Subagent's write.
 *
 *  Both maps are read through `getState()` at PARK, so the Space the write is credited to
 *  never moves between the two frames — the rule the park-time lookup exists for. */
function spaceOfWriter(sessionId: string): string | null {
  const fromWalk = sessionFieldOf(useSessions.getState(), sessionId, "cwd");
  if (fromWalk) return fromWalk;

  const assistant = useTaskAssistant.getState();
  for (const [spacePath, activeId] of Object.entries(assistant.activeSessionBySpace)) {
    if (activeId === sessionId) return spacePath;
  }
  for (const [spacePath, rows] of Object.entries(assistant.sessionsBySpace)) {
    if (rows.some((row) => row.sessionId === sessionId)) return spacePath;
  }
  return null;
}

/** Raise "Space <spacePath> changed" — called from OUTSIDE React, on a live frame. */
export function raiseBoardWrite(spacePath: string): void {
  // Nobody is listening: no work AND no memory (see the header's cost argument).
  if (listeners.size === 0) return;
  ticks.set(spacePath, (ticks.get(spacePath) ?? 0) + 1);
  for (const fn of [...listeners]) fn();
}

/** The current tick for a Space (0 if never raised while anyone was listening). */
export function boardWriteTick(spacePath: string | null): number {
  if (spacePath === null) return 0;
  return ticks.get(spacePath) ?? 0;
}

/** Subscribe to any raise, on any Space. Returns the unsubscribe. Stable identity —
 *  it is handed straight to `useSyncExternalStore`, so it must never be re-created. */
export function subscribeBoardWrite(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** Clear the tick map, the pending-call map AND the listeners. TESTS ONLY — every
 *  test file that can raise MUST call this in a file-level `beforeEach`, the rule
 *  `attentionFocusSignal.ts` states for its own module-scope value. */
export function resetBoardWriteSignal(): void {
  ticks.clear();
  parked = new Map<string, string | null>();
  listeners.clear();
}

/** Offer one live frame from one Session. Raises if it completes a board write.
 *  Cheap, silent, synchronous. It THROWS NOTHING OF ITS OWN, and it deliberately has
 *  no `try` around the fan-out, so a listener that throws propagates out of this
 *  function and out of the batcher observer that calls it — the rule
 *  `lib/batchSessionUpdates.ts` states for the observer. Pinned by the throwing-listener
 *  case in `boardWriteSignal.test.ts`.
 *
 *  THE HOT PATH: this runs for every item of every batched frame, on the order of a
 *  thousand times a second on a high thinking level. It is therefore a plain function
 *  and not `async` (an `async` function allocates a promise per call no matter how
 *  early it returns — the rule `store/taskLaunch.ts` states about `consumeAdvanceAdvice`).
 *  What a frame costs depends on which arm it reaches, and there are three: a frame
 *  that is not `tool_*` bails on ONE string compare and touches nothing; a `tool_*`
 *  frame whose `title` names a board verb takes the PARK arm and does a `Map.set`; and
 *  a `tool_*` frame carrying a settling `status` takes the RAISE arm's guard, which
 *  costs one `parkKey` concatenation and one `Map.has` WHETHER OR NOT the title is a
 *  board verb — the `title` gate sits in the PARK arm, which returns, so it does not
 *  shelter the raise arm from that cost. A board verb is therefore not what puts a
 *  frame on the map, and there is no title fast path in front of the raise. */
export function noteBoardWriteFrame(sessionId: string, update: AcpSessionUpdate): void {
  // The tag gate is REQUIRED for the code to typecheck, not a filter for speed.
  // `AcpSessionUpdate` is a discriminated union of eight members and `title`,
  // `status` and `toolCallId` exist on exactly two of them, so reading any of the
  // three below this line is `TS2339` without the narrowing — the same opening
  // `store/advanceAdvice.ts`'s frame pin uses. No cast: a cast would silence the
  // error that proves the gate is there.
  if (update.sessionUpdate !== "tool_call" && update.sessionUpdate !== "tool_call_update") {
    return;
  }
  // `title`, `status` and `toolCallId` are all readable from here down.

  // PARK. A frame that announces a board verb. The Space is resolved NOW, not at
  // raise time, for three reasons: it makes the map value a plain `string | null` so
  // the "no memory without a listener" argument in the header is true by
  // construction; a Session whose row MOVES between the two frames (a close filing it
  // into `historySessions`, which `sessionFieldOf` still walks) would otherwise raise
  // a Space that is no longer the one the write was announced in; and it makes the
  // no-row case total — a `null` park is recorded and its terminal frame is a silent
  // no-op instead of an unanswerable question.
  //
  // Re-announcement of the SAME id simply re-parks (a `Map` set overwrites). There is
  // deliberately no "delete on re-announcement" rule: the announcement IS the park,
  // so such a rule would delete the entry it just wrote and lose the write on every
  // retry path that replays `acc.tool_calls`.
  if (typeof update.title === "string" && BOARD_WRITE_TOOLS.includes(update.title)) {
    const spacePath = spaceOfWriter(sessionId);
    parked.set(parkKey(sessionId, update.toolCallId), spacePath ?? null);
    // BOUND THE MAP BY EVICTING THE OLDEST, AT PARK. `Map` iterates in insertion
    // order, so the first key IS the oldest. The bound lives here and not in the
    // terminal arm because a map that fills from announcements alone cannot be
    // bounded from the raise side. It EVICTS rather than clearing: when the cap fires
    // there can be live writes parked behind it, and `clear()` would drop every one of
    // them instead of the single oldest — losing one parked id costs one latency slip
    // to the settle edge, losing 256 is a silent blackout.
    if (parked.size > MAX_PARKED_CALLS) {
      // `parked.keys().next().value` is `string | undefined` even under plain
      // `strict`, so a `parked.delete(map.keys().next().value)` one-liner does NOT
      // compile. Iterate and break — cast-free and one line longer.
      for (const oldest of parked.keys()) {
        parked.delete(oldest);
        break;
      }
    }
    return;
  }

  // RAISE. Only a settling `status` means the write has happened, and only a pair this
  // module parked means the write was a board verb. The DELETE comes FIRST as defensive
  // ordering for the throwing-listener path: `raiseBoardWrite` fans out to listeners
  // synchronously, so if one throws, having already deleted leaves the entry gone (the
  // next frame for this pair raises nothing) where deleting after would leave it parked
  // and re-raisable. Pinned by
  // `boardWriteSignal.test.ts`'s "a listener that THROWS takes the raise down with it"
  // case, which goes red when these two statements are swapped. It does NOT protect
  // against a replayed or duplicated terminal frame — the fan-out is synchronous, so the
  // delete has run before any second frame can arrive either way. A `null` Space (the
  // Session had no row at park time) raises nothing.
  if (
    (update.status === "completed" || update.status === "failed") &&
    parked.has(parkKey(sessionId, update.toolCallId))
  ) {
    const spacePath = parked.get(parkKey(sessionId, update.toolCallId));
    parked.delete(parkKey(sessionId, update.toolCallId));
    if (typeof spacePath === "string") raiseBoardWrite(spacePath);
  }

  // Everything else is IGNORED by falling through: a `status: "in_progress"` frame
  // (still pre-write), a live partial with no `status`, an unknown `toolCallId`, a
  // frame with no `title`.
}
