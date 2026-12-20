import { create } from "zustand";
import type { ImageRef } from "../lib/chatAttachments";
import {
  cancelSession as cancelSessionCommand,
  closeSession as closeSessionCommand,
  deleteSession as deleteSessionCommand,
  deleteSpace as deleteSpaceCommand,
  loadHistory,
  reorderSessions as reorderSessionsCommand,
  reorderSpaces as reorderSpacesCommand,
  resumeSession as resumeSessionCommand,
  setSessionArchived as setSessionArchivedCommand,
  setSpaceTrusted as setSpaceTrustedCommand,
  startSession as startSessionCommand,
  taskNumbers as taskNumbersCommand,
  type AcpSessionUpdate,
  type CloseReasonStr,
  type CompactionReason,
  type SessionConfigOption,
  type SessionInfo,
  type SessionRecency,
  type SpaceRow,
  type StopReason,
  type TaskBadge,
  type TaskNumberRow,
} from "../lib/tauri";
import { basenameOfPath } from "../lib/paths";
import { firstPromptLabelOf } from "../lib/sessionTitle";
import {
  mostRecentByRecency,
  sortByManualOrder,
  sortByRecency,
  type RecencyEvidence,
} from "../lib/sessionRecency";
import { describeIpcError } from "../lib/ipcError";
import {
  mergeArchivedRowLists,
  splitStoredRows,
} from "../lib/storedSessionRows";
import { openNewSpaceDialog } from "../lib/newSpaceDialogState";
import type { SessionUpdateBatchItem } from "../lib/batchSessionUpdates";
import type { Message } from "../lib/sessionTypes";
import { isStaleCompactionStart, mergeDedupeKey } from "../lib/transcript/identity";
import {
  applySessionUpdate,
  applySessionUpdateBatch,
  dispositionFromRows,
  finalizeSessionMessages,
  rowToMessages,
} from "../lib/transcript/reducer";
import { useSubagents } from "./subagents";
import { useInteractive, type ChecklistItem } from "./interactive";
import { useQueuedPrompts } from "./queuedPrompts";
import { collectLiveTranscriptIds } from "./transcriptPins";

export const INITIAL_HISTORY_PAGE = 400;
export const OLDER_HISTORY_PAGE = 300;

// The transcript types are DEFINED in `lib/sessionTypes.ts` (finding 13b) and
// re-exported here only so the component layer keeps one import site. `lib/`
// consumers import from `sessionTypes` directly — a `lib → store` type edge is
// exactly the cycle this task exists to remove, and it survives if the store is
// everyone's only route to these types.
//
// The former re-export barrel of `lib/transcript/reducer`'s values
// (`applySessionUpdate` / `finalizeSessionMessages` / `rowToMessages`) and of
// `lib/tauri`'s `AcpSessionUpdate` / `SessionConfigOption` is GONE: import
// those from their own modules. (The store's own test file was the one
// remaining importer and now imports them at source.)
export type { DiffRef, Message, ToolCallUiStatus } from "../lib/sessionTypes";

/**
 * Free a Subagent session's transcript from the store — delete it outright
 * instead of keeping a finalized copy. THIS IS THE CHILD'S ONLY CLEANUP PATH:
 * `subagent-closed` is the one frame that ever names the end of a child session
 * (see `SubagentClosedPayload`), and `App`'s `listenSubagentClosed` handler calls
 * this there, BEFORE `markClosed` — the order matters because `markClosed` can
 * evict the very `SubagentEntry` this function's guard reads. `App`'s
 * `listenSessionClosed` handler calls it too, but only as a guard that cannot
 * fire: no `session-closed` ever names a child id.
 *
 * Deleting is safe because nothing can ask for that transcript back: a child's
 * rows DO persist (`TranscriptPersister::apply` writes them with the
 * `is_subagent` flag), but `list_sessions` filters those rows out, so no surface
 * can re-open a closed child — while leaving the in-memory copy would keep every
 * child's transcript for the life of the window. MAIN sessions are untouched by
 * THIS function (the guard below returns for any id with no `SubagentEntry`); a
 * MAIN transcript is finalized by `handleSessionClosed` so the transcript on
 * screen survives the close — and it is RELEASED LATER, by
 * `releaseUnseenTranscripts`, when the user navigates away (ADR 0073's
 * amendment, issue #155). Two owners on purpose: `subagent-closed` is the only
 * frame that names the end of a child, and a NAVIGATION is the only moment that
 * knows which main sessions the user has left.
 */
export function discardSessionMessages(sessionId: string): void {
  // ASSUMES the minted session ids (`mint_session_id` — `arch_<uuid v4>`,
  // ADR 0022) are globally unique across main + child sessions: the
  // subagent-entry guard below would delete a MAIN transcript if a child id ever
  // collided with a main id (a collision would already merge the two sessions'
  // `session-update` streams into one `messages[id]` before the delete matters;
  // the Rust side keeps the two apart by construction — main sessions live in
  // `SessionManager`'s `live` map, children in `WorkerManager`'s `drives`).
  if (!useSubagents.getState().entries[sessionId]) return; // main: keep
  useSessions.setState((state) => {
    if (!(sessionId in state.messages)) return state;
    const { [sessionId]: _gone, ...rest } = state.messages;
    return { messages: rest };
  });
}

export type SessionClearOpts = {
  /** The 12 session-keyed maps to clear (an independent opt-in per map). */
  maps: readonly SessionKeyedField[];
  /** Also clear the `sessions`/`historySessions`/`archivedSessions` row lists of this id. */
  rows?: boolean;
  /** Also null out `activeSessionId` when it points at this id. */
  activeSessionId?: boolean;
};
type SessionKeyedField = (typeof SESSION_KEYED_FIELDS)[number];

/**
 * Retire a session id from the store's session-keyed state — the write-set
 * contract every retirement path routes through. Per-field opt-in ONLY:
 * a map is cleared iff its name is in `opts.maps`; a map NOT in the list is
 * left untouched byte-for-byte. `rows`/`activeSessionId` clear the row lists
 * and the active-session pointer (explicitly NOT in `SESSION_KEYED_FIELDS`).
 * Isolating the write set here is what makes "which fields may a lifecycle
 * action clear" a testable, enumerated contract instead of two ad-hoc sets.
 * Deleting a key (rest-object spread) keeps `Object.keys(map)` clean; the
 * store's optional-valued maps also tolerate `{ [sessionId]: undefined }`
 * clears — both shapes count as "cleared" for the contract tests.
 *
 * This function is PURE: it returns a `set`-callback (state => patch), it
 * never calls `set` itself. Call sites compose it with retained writes by
 * spreading its result inside their own callback:
 *   set((state) => ({ ...clearSessionState(sessionId, opts)(state), …retained… }))
 */
export function clearSessionState(
  sessionId: string,
  opts: SessionClearOpts,
): (state: SessionsState) => Partial<SessionsState> {
  return (state) => {
    const patch: Partial<SessionsState> = {};
    for (const field of opts.maps) {
      const map = state[field];
      const { [sessionId]: _gone, ...rest } = map as Record<string, unknown>;
      (patch as Record<string, unknown>)[field] = rest;
    }
    if (opts.rows) {
      patch.sessions = state.sessions.filter((s) => s.sessionId !== sessionId);
      patch.historySessions = state.historySessions.filter(
        (s) => s.sessionId !== sessionId,
      );
      patch.archivedSessions = state.archivedSessions.filter(
        (s) => s.sessionId !== sessionId,
      );
    }
    if (opts.activeSessionId && state.activeSessionId === sessionId) {
      patch.activeSessionId = null;
    }
    return patch;
  };
}

/**
 * Release the transcripts of every session the user has LEFT — ADR 0073's
 * amendment, and the largest leak measured for issue #155. A MAIN session's
 * transcript was previously released by NOTHING: `discardSessionMessages` above
 * returns for any id with no `SubagentEntry`, and `handleSessionClosed` clears
 * only the live-transcript flags, so every session opened in a window kept its
 * full History window for the life of the window.
 *
 * WHAT IS KEPT, and why each arm is load-bearing:
 *  - `keepSessionId` — the session being landed on. It is being LOOKED at, and
 *    `handleSessionClosed` deliberately leaves a closed session DISPLAYED (a
 *    pause, not a discard), so the id `activeSessionId` names is not by itself
 *    evidence of anything; the CALLER names it.
 *  - every LIVE session (`state.sessions`) — ADR 0073 rejected a sliding window
 *    partly because "a streaming tail cannot be evicted". Scoping eviction to
 *    non-live sessions is what answers that objection: a live session's tail is
 *    exactly what this refuses to touch, and `resumeSession` reloads
 *    unconditionally, so a session that comes back gets its transcript from the
 *    database rather than from a window that was quietly thrown away.
 *  - every id with `inTurn` set — the belt for a close that has not landed yet.
 *    A non-live id holding `inTurn` is a race and not a state, and the cost of
 *    being wrong in that direction is a transcript dropped out from under a
 *    streaming session.
 *  - every id a `SubagentEntry` names, AS CHILD OR AS PARENT — a child is never
 *    in `sessions`, so liveness alone would not protect it, and three readers
 *    reach across the session boundary by ID: `SubagentTranscript` reads the
 *    child's own transcript AND the PARENT's (its progress fallback finds the
 *    parent's `subagent` tool call), and `AskQuestionCard`'s anchoring scan runs
 *    against the id its card is MOUNTED with, which for a child's gate is the
 *    CHILD's id. A dismissed entry releases the pin — `useSubagents` evicts its
 *    own oldest closed entries, so this cannot become a permanent hold.
 *
 * TWO FIELDS GO TOGETHER, and that is not tidiness. `history[id]` carries the
 * scroll-back cursor (`oldestRowId` / `hasMore` / `generation` / `epoch`); leave
 * it behind and a later `loadOlderHistory` prepends older rows into an EMPTY
 * array — a transcript whose head and tail are two disjoint pieces of the
 * conversation with everything between them missing. Deleting both means the
 * first guard of `loadOlderHistory` (`!sessionHistory`) simply refuses, and
 * `openSession` re-arms a fresh TAIL window on the way back in.
 *
 * RECENCY IS SALVAGED BEFORE THE WINDOW GOES. `lib/sessionRecency`'s rule is
 * that the transcript is the FRESHER of two evidences and the boot
 * `sessionRecency` map the fallback, and the sidebar's row time and the Landing
 * Session both read through it. A Session STARTED this boot has no boot entry at
 * all, so dropping its transcript without more notice would make its row lose
 * its timestamp the moment the user navigated away from it — a visible
 * regression traded for an invisible leak. So the last message's `at` is folded
 * into the map (newer-wins, never older) on the way out. The map stays a
 * snapshot of "every non-subagent session as of now"; it just learns about the
 * sessions this window has watched.
 *
 * THE LABEL IS SALVAGED TOO, and this is the `titleFor` decision ADR 0073's
 * amendment records. `titleFor`'s second arm — the first user message truncated
 * to 80 chars — was already documented as seeing only the window; eviction makes
 * it see NOTHING, and eight label sites label rows for Sessions they are not
 * showing (7 `titleFor` call sites across 4 components, plus `SidePane`'s inline
 * chain — ADR 0073's amendment enumerates all eight), so an unhandled version of
 * this degrades every untitled Session in
 * the sidebar, the tab strip's close-confirm, Settings → Detached, the Task
 * detail dialog and the side pane to a folder name at once. A thirteenth
 * session-keyed map is forbidden by the `SESSION_KEYED_FIELDS` pin, so the label
 * goes where `costUsd` and `contextUsage` already go: onto the `SessionInfo` row
 * of every list holding the id, and `lib/sessionLookup`'s walk — which those
 * surfaces already use for `title` — finds it there with no new subscription.
 * A generated title always wins (the write is skipped when the row already
 * carries one), and the naming pass's `session-titled` push and
 * `mergeRefreshedSessionRows` overwrite it exactly as they overwrite a real one,
 * so a carried label never outlives the title it stands in for.
 *
 * Returns the state UNCHANGED (identity) when there is nothing to release, so a
 * navigation that evicts nothing costs no re-render.
 */
export function releaseUnseenTranscripts(
  keepSessionId: string | null | undefined,
): void {
  // Read OUTSIDE the updater, the way `discardSessionMessages` reads
  // `useSubagents`: a cross-store read inside a `set` callback would make the
  // updater depend on when it happens to run. Live narrowed-tenant ids (Chat,
  // Scratchpad, Task Assistant) are collected here too so navigation across
  // Spaces never evicts a live tenant's streaming/post-resume messages.
  const entries = useSubagents.getState().entries;
  const pinnedIds = collectLiveTranscriptIds();
  useSessions.setState((state) => {
    const keep = new Set<string>(pinnedIds);
    if (keepSessionId) keep.add(keepSessionId);
    for (const session of state.sessions) keep.add(session.sessionId);
    for (const [sessionId, inTurn] of Object.entries(state.inTurn)) if (inTurn) keep.add(sessionId);
    for (const entry of Object.values(entries)) {
      keep.add(entry.sessionId);
      keep.add(entry.parentSessionId);
    }

    const messages = { ...state.messages };
    const history = { ...state.history };
    const recency = { ...state.sessionRecency };
    // The label each released id loses with its transcript, keyed for the row
    // rewrite below. Only ids that actually LOSE an arm get an entry.
    const carriedLabels = new Map<string, string>();
    let released = false;
    for (const sessionId of new Set([...Object.keys(messages), ...Object.keys(history)])) {
      if (keep.has(sessionId)) continue;
      // Salvage the recency stamp the transcript was carrying, BEFORE the
      // transcript goes (`recencyOf` reads the LAST message's `at`).
      const transcript = messages[sessionId];
      const last = transcript?.[transcript.length - 1];
      if (last !== undefined) {
        const known = recency[sessionId];
        if (known === undefined || last.at > known) recency[sessionId] = last.at;
      }
      // Salvage the label the same way (`titleFor`'s second arm — see the note
      // on this function). Read from the transcript, not from a row: the row is
      // what this writes, and the row's own `title` is the FIRST arm.
      const label = firstPromptLabelOf(transcript);
      if (label !== null) carriedLabels.set(sessionId, label);
      delete messages[sessionId];
      delete history[sessionId];
      released = true;
    }
    if (!released) return state;
    // Carry the labels onto the rows. A list that holds none of the released ids
    // keeps its SAME array (the `titleSession` precedent — a fresh array would
    // re-render every sidebar row on every navigation), and a row that already
    // carries a GENERATED title is left byte-for-byte alone: the naming pass's
    // title is arm one and this is only ever arm two.
    const carry = (rows: SessionInfo[]): SessionInfo[] =>
      rows.some((s) => {
        const label = carriedLabels.get(s.sessionId);
        return label !== undefined && (s.title ?? "") === "";
      })
        ? rows.map((s) => {
            const label = carriedLabels.get(s.sessionId);
            return label === undefined || (s.title ?? "") !== ""
              ? s
              : { ...s, title: label };
          })
        : rows;
    return {
      messages,
      history,
      sessionRecency: recency,
      // The TWO stored lists only. A released id is by construction not in
      // `state.sessions` — every live id is in `keep` — so a third `carry` there
      // would be a walk that cannot match, and would read as an unfinished arm.
      historySessions: carry(state.historySessions),
      archivedSessions: carry(state.archivedSessions),
    };
  });
}

/**
 * **Ordering note.** Both read queries the store boots from — `Db::list_spaces`
 * and `Db::list_sessions` — return the user's MANUAL ORDER, so the store's input
 * order IS the display order and the store still NEVER re-sorts. That rule is
 * unchanged by ADR 0075 and it is now true for a better reason: the order is
 * something the user arranged, not something the server inferred.
 *
 * What ADR 0075 took away is the other half. Position carries NO evidence: it is
 * not a proxy for recency, and since the columns became user-owned nothing moves
 * a row again — not a new message, not a close, not a boot. So:
 *  - RECENCY is a FIELD the store holds (`sessionRecency`, fed by the boot
 *    `sessionRecency()` command) and a RULE `lib/sessionRecency` owns — ask it
 *    with `recencyOf` / `mostRecentByRecency`, never by looking at a list head;
 *  - so is POSITION (`sessionOrder`, from the SAME payload), merged into
 *    `SpaceView.sessionIds` by `mergeSessionOrder`. A Space's sidebar rows are
 *    ONE sequence spanning live and stored — there is no live block to keep at
 *    the front, and a Session RESUMED this boot keeps the slot its row holds.
 *    Re-introducing a live-first group here would move a row the user positioned.
 *    The map is a BOOT SNAPSHOT only until a drag writes it: `reorderSessions`
 *    is the mid-run writer, and it writes THE MAP — reordering the derived array
 *    instead would be undone by the next `mergeSessionOrder`, and the dragged row
 *    would snap back.
 *    The numbers are comparable WITHIN one Space only, because
 *    `mergeSessionOrder` is called with one Space's ids and nowhere else (so a
 *    slice renumbered `0..n-1` cannot disturb another Space's rows — and the Rust
 *    command renumbers the same way, which is why the map agrees with the
 *    database rather than approximating it).
 *
 * Therefore `spaces[0]` is the LEFTMOST tab, not the tab that was opened last,
 * and the head of a Space's stored subsequence is the first row of a manual
 * arrangement, not the Session the user used last.
 */

/**
 * All live session IDs belonging to a space, most recently STARTED first (that
 * one at index 0 — a fact about when the Worker began, NOT recency: ADR 0075).
 *
 * `sessions` is in insertion order (appended by `addSession` / `resumeSession`),
 * so reversing the filtered slice yields most-recently-STARTED first.
 */
export function liveSessionsInSpace(
  sessions: SessionInfo[],
  spacePath: string,
): string[] {
  return sessions
    .filter((s) => s.cwd === spacePath)
    .reverse()
    .map((s) => s.sessionId);
}

/**
 * The ID of the most recent live session a space "points at" (for the space row's
 * live dot and boot auto-select), or `null`.
 *
 * **Multi-live (the one-live cap is lifted):** a space may hold
 * MORE than one live session (a second `start_session` / `resume_session`
 * no longer supersedes the first). Returns the most-recently-started live session
 * in the space (the head of `liveSessionsInSpace`), keeping the space row's live dot
 * coherent with the active chat. With a single live session (the common case) it is
 * just that session.
 */
export function mostRecentLiveInSpace(
  sessions: SessionInfo[],
  path: string,
): string | null {
  return liveSessionsInSpace(sessions, path)[0] ?? null;
}

/**
 * Which Session boot LANDS on: the FIRST Space in manual order that owns any
 * Session, and within it a LIVE one, else the most RECENT stored one, else the
 * most recent ARCHIVED one.
 *
 * Spaces are in the user's MANUAL ORDER, so the FIRST Space that owns any
 * session is the leftmost tab with something to show — that is the meaning
 * boot wants, and it is unchanged. What changed is the WITHIN-Space choice:
 * the most RECENT stored Session by `recencyOf`, not the head of the
 * subsequence (ADR 0075).
 *
 * The ARCHIVED arm is a THIRD arm and a LAST resort, never a max over stored ∪
 * archived: it fires only when the Space owns no live and no stored Session. It
 * exists because an archived-only Space is not an empty Space — before it, an
 * install whose every Session was archived booted with NO active Session at
 * all (issue #185), which took the Task board's Space derivation down with it.
 */
export function autoSelectActive(
  spaces: SpaceRow[],
  sessions: SessionInfo[],
  historySessions: SessionInfo[],
  archivedSessions: SessionInfo[],
  evidence: RecencyEvidence,
): string | null {
  for (const space of spaces) {
    // A space may hold MORE than one live session (the one-live cap is
    // lifted): `mostRecentLiveInSpace` picks the
    // most-recently-started one (coherent with `activeSessionId`).
    const live = mostRecentLiveInSpace(sessions, space.path);
    if (live) return live;
    const stored = historySessions
      .filter((s) => s.cwd === space.path)
      .map((s) => s.sessionId);
    const recent = mostRecentByRecency(stored, evidence);
    if (recent !== null) return recent;
    // The last resort, AFTER the stored arm (the ordering is the rule — see the
    // doc comment): a Space whose only Sessions are archived still has one to
    // land on.
    const archived = archivedSessions
      .filter((s) => s.cwd === space.path)
      .map((s) => s.sessionId);
    const lastResort = mostRecentByRecency(archived, evidence);
    if (lastResort !== null) return lastResort;
  }
  return null;
}

/**
 * One per-space group for the UI (used by both this store and the Task 6
 * components). Built with the same input-order rule as `autoSelectActive`.
 *
 * A Space may hold more than one live session; `liveSessionId` points to the
 * most recently STARTED one (or `null`) — the tab's live dot.
 * `sessionIds` is what the rows RENDER — one sequence, not a live block.
 *
 * Note: a session without a space is NOT a case here by design — a space is
 * born at the same time as a session (the `record_session → upsert_space`
 * hook), and it references a space row on boot after backfill. So there is
 * no "unknown sessions" group to render.
 */
export interface SpaceView {
  path: string;
  /** Display label (base name; `""` if the base name is empty — the UI falls back to `path`). */
  title: string;
  /**
   * THE one order this Space's sidebar rows render (ADR 0075): ONE sequence
   * spanning live and stored, no group headers, no re-sorting by anything the
   * user did not do. Built from this Space's live and stored rows plus the boot
   * order map by ONE function (`mergeSessionOrder`) so the rows and the tab
   * strip cannot disagree, and so a row keeps its slot whether its
   * Worker is live, stored, or has just been resumed.
   * Position here means position, nothing more — recency is `lib/sessionRecency`.
   */
  sessionIds: string[];
  /** The most recent live session in this space, or `null` (the tab's live dot). */
  liveSessionId: string | null;
  /**
   * Archived sessions of this space (NOT rendered in the Space group —
   * used only for `view` membership, so a space whose only sessions are
   * archived still resolves its `view`). Its own order comes from
   * `archivedInSpace`, not from this field or from `sessionIds`.
   */
  archivedSessionIds: string[];
  /** Whether the space is trusted (permission prompts for gated tools are auto-approved). */
  trusted: boolean;
  /** Close reason of the space's Landing Session (a live one preferred, else the most RECENT stored Session by `recencyOf`, else the most recent archived one as a last resort), if any. */
  lastReason: CloseReasonStr | undefined;
}

/**
 * THE one sequence a **Space**'s sidebar rows render: live and stored rows
 * interleaved by their stored order numbers, ONE sequence with no group
 * boundary (ADR 0075; the spec's Section 2 — the live-before-stored split has
 * no headers, so keeping it was an invisible rule that made a dragged row jump
 * when its Session closed or resumed, i.e. "stop them moving around" half-fixed).
 *
 * A row the order map does not know — a Session started after the boot fetch —
 * goes at the BOTTOM, which is the spec's "new rows join at the bottom" rule
 * restated for a client that has not written the row's number yet.
 *
 * With an EMPTY map every id is unknown, every id ties, and the answer is live
 * rows then stored rows in input order: the pre-T03 sequence. That is not
 * a fallback path, it is stability under no information, and it is what keeps
 * every pre-existing fixture's expected order honest.
 */
export function mergeSessionOrder(
  liveSessionIds: readonly string[],
  storedSessionIds: readonly string[],
  orderMap: Record<string, number>,
): string[] {
  // ONE union, ONE sort. A live id is never in `storedSessionIds` (both
  // `addSession` and `resumeSession` filter it out of the stored arm when they
  // add it to the live one), so the concatenation cannot double-count a row.
  return sortByManualOrder([...liveSessionIds, ...storedSessionIds], orderMap);
}

export function spaceViewFor(
  space: SpaceRow,
  sessions: SessionInfo[],
  historySessions: SessionInfo[],
  closeReasons: Record<string, CloseReasonStr>,
  archivedSessions: SessionInfo[],
  evidence: RecencyEvidence,
  orderMap: Record<string, number>,
): SpaceView {
  const liveSessionIds = liveSessionsInSpace(sessions, space.path);
  const liveSessionId = liveSessionIds[0] ?? null;
  // Store input order = the server's MANUAL ORDER. NOT re-sorted, and NOT
  // evidence of anything (ADR 0075; the ordering note above says why). The
  // order MAP is what lets a live row rejoin this sequence by position.
  const storedSessionIds = historySessions
    .filter((s) => s.cwd === space.path)
    .map((s) => s.sessionId);
  // Archived sessions are view-membership only (never rendered in the
  // Space group — see `SpaceView.archivedSessionIds`).
  const archivedSessionIds = archivedSessions
    .filter((s) => s.cwd === space.path)
    .map((s) => s.sessionId);
  // The session the user would LAND on for this Space: a live one first (a
  // Space holding a Worker mid-turn shows that turn), else the most RECENT
  // stored Session by `recencyOf` — NOT the head of the stored subsequence,
  // which since ADR 0075 is merely the first row of a manual arrangement —
  // else the most recent archived one as a last resort (the close-reason banner
  // must not silently vanish for an archived-only Space). Note this ordering
  // PREFERENCE is orthogonal to `sessionIds`: which row a tab opens and where
  // the row RENDERs are different questions with different rules.
  const landingId =
    liveSessionId ??
    mostRecentByRecency(storedSessionIds, evidence) ??
    mostRecentByRecency(archivedSessionIds, evidence);
  return {
    path: space.path,
    title: basenameOfPath(space.path),
    sessionIds: mergeSessionOrder(liveSessionIds, storedSessionIds, orderMap),
    liveSessionId,
    archivedSessionIds,
    trusted: space.trusted,
    lastReason: landingId === undefined ? undefined : closeReasons[landingId],
  };
}

/**
 * The **Archived** section's rows for one **Space**, in EXPLICIT recency order.
 *
 * This is the list ADR 0075 calls the trap: it used to render `archived.filter(…)`
 * in input order and INHERIT recency for free from `list_sessions`. That query
 * now returns the manual order, so the same filter would present a manual
 * arrangement under a recency heading — and pass every pre-existing test while
 * doing it. So the sort is said out loud, here, by the one function the section
 * calls.
 *
 * The two filters are the section's existing ones and are load-bearing: the
 * sticky live ids are excluded (a resumed archived Session renders in its Space
 * group — CONTEXT.md "Archived session"), and rows of another Space are
 * excluded (a row whose Space has no tab is **Detached** and belongs to
 * Settings, not here). `spacePath === null` matches nothing, so the section's
 * "No archived sessions." empty state with no Space selected is preserved.
 *
 * Returns ROWS, not ids, mirroring `detachedSessions`: the section renders
 * `title`/`cwd` straight off them.
 */
export function archivedInSpace(
  spacePath: string | null,
  archivedSessions: SessionInfo[],
  liveSessions: SessionInfo[],
  evidence: RecencyEvidence,
): SessionInfo[] {
  const liveIds = new Set(liveSessions.map((s) => s.sessionId));
  const visible = archivedSessions.filter(
    (s) => s.cwd === spacePath && !liveIds.has(s.sessionId),
  );
  const byId = new Map(visible.map((s) => [s.sessionId, s]));
  // The `!` is safe by construction — every id came out of `visible` — and the
  // store already uses this idiom (`bySession.get(sessionId)!` in
  // `applySessionUpdates`). `Map.get` cannot be narrowed any cheaper here.
  return sortByRecency(
    visible.map((s) => s.sessionId),
    evidence,
  ).map((id) => byId.get(id)!);
}

/**
 * Every **Detached session** — a stored Session whose `cwd` matches no open
 * **Space** row, so the sidebar (which files every row under a Space) cannot
 * show it at all (CONTEXT.md; ADR 0016 amendment, 2026-10-21).
 *
 * This is a VIEW PROPERTY OF THE SIDEBAR, not of the Session: it changes when
 * a Space tab is opened or closed, sets no flag, and touches no row —
 * re-opening the folder makes the row an ordinary Space row again. Closing a
 * tab *forgets* the Space and deletes nothing (ADR 0043 — `closeSpace` →
 * `removeSpace` touches no `sessions` row), so these rows are normal, not
 * corrupt. Archived and unarchived rows both qualify: an unarchived Session of
 * a closed Space has always been equally invisible.
 *
 * The match is the same raw byte-for-byte string equality every other
 * Space↔session join in this file uses (`liveSessionsInSpace`,
 * `spaceViewFor`'s `stored` / `archivedSessionIds` filters). Do NOT
 * normalise or canonicalise the path here — a normalised key would silently
 * disagree with those sites. It is also pure string equality with no
 * filesystem access: a row whose folder was deleted from disk is simply
 * another non-match.
 *
 * Live ids are excluded (`liveSessions` is the LIVE list, the store's `sessions`
 * slice — not `historySessions`). Required, not defensive: `CloseSpaceDialog`'s
 * Close-anyway path calls `closeSpace` with no `stopSessionIds` (ADR 0043), so
 * a live session with no Space row is reachable.
 *
 * Order is the store's input order — `historySessions` first (stored rows in
 * the user's MANUAL ORDER, which is what `list_sessions` now returns), then
 * `archivedSessions` in theirs. That is deliberate, not an oversight: Settings →
 * Detached sessions is a MANAGEMENT list, not a recency list, so inheriting the
 * manual order is the right answer and needs no sort. (It used to inherit
 * recency by accident, because the query used to sort that way — see the
 * ordering note above and ADR 0075.)
 */
export function detachedSessions(
  spaces: { path: string }[],
  historySessions: SessionInfo[],
  archivedSessions: SessionInfo[],
  liveSessions: SessionInfo[],
): SessionInfo[] {
  const spacePaths = new Set(spaces.map((space) => space.path));
  const liveIds = new Set(liveSessions.map((s) => s.sessionId));
  return [...historySessions, ...archivedSessions].filter(
    (s) => !spacePaths.has(s.cwd) && !liveIds.has(s.sessionId),
  );
}

/**
 * THE session-keyed fields of `SessionsState`, in interface order — the ONE
 * hand-written list of the store's session-keyed maps, current count **12**.
 * Adding a session-keyed `Record<string, …>` field to `SessionsState` without
 * adding it here fails the type-level completeness pin in
 * `src/store/sessions.test.ts` (`pnpm build`, not merely a runtime test).
 * Measured by (scoped to the interface STATEMENT, not a line range — the range
 * the plan measured by drifts the moment this file gains lines above it):
 *   awk '/^export interface SessionsState \{/,/^\}/' src/store/sessions.ts \
 *     | grep -cE '^[[:space:]]*[a-zA-Z]+: Record<'
 * (`grep -nE "[a-z]+: Record<string"` naively misses the multi-line `history`
 * declaration and catches non-state function parameters / module-scope maps.)
 */
export const SESSION_KEYED_FIELDS = [
  "closeReasons",
  "sessionRecency",
  "sessionOrder",
  // (spec D3/D12) The Task badge map, in INTERFACE order (right after
  // `sessionOrder`, where the field is declared — the list is pinned to that
  // order, so an append at the END fails `pnpm build`).
  "taskNumbers",
  "messages",
  "configOptions",
  "contextUsage",
  "compacting",
  "history",
  "inTurn",
  "stopReasons",
  "stalled",
] as const;

export interface SessionsState {
  /** Live (in-memory) sessions for this app run. */
  sessions: SessionInfo[];
  /** Stored sessions from the database that are not currently live (archived flag OFF). */
  historySessions: SessionInfo[];
  /**
   * Stored sessions with the archived flag ON (ADR 0016). STICKY: a
   * resumed archived session stays here while it is live (the Archived
   * view filters out live ids), and a closing archived session does NOT
   * land in `historySessions`. The flag changes only via
   * `archiveSession` / `unarchiveSession` (which call the backend).
   */
  archivedSessions: SessionInfo[];
  /**
   * Archive a Session (`set_session_archived(id, true)` + the id lands in
   * `archivedSessions`). Works on a STORED row and on a LIVE one: a live id is
   * additionally closed AFTER the flag and the move, so the row ends up in the
   * Archived section alone (see the action for why that order is load-bearing).
   */
  archiveSession: (sessionId: string) => Promise<void>;
  /** Unarchive a session (`archivedSessions` → `historySessions` + `set_session_archived`). */
  unarchiveSession: (sessionId: string) => Promise<void>;
  /**
   * Stop ONE Session (the sidebar row's Stop button). TWO effects, decided here
   * at CLICK time from `inTurn` — never from a render-time status, because paint
   * and click are not the same tick:
   *  - a turn in flight → `cancelSession`: the Worker is kept, so the Session is
   *    immediately re-promptable. A Session parked on a gate is HERE too (a gate
   *    is held INSIDE a tool execution, so `inTurn` is set), and reaping a Worker
   *    mid-tool is a harsher act than the button appears to be;
   *  - live and idle → `closeSession`: the Worker is reaped and `session-closed`
   *    drops the row to stored (the transcript survives — a close is a pause).
   * The race is harmless in both directions, which is what makes ONE button
   * honest: a turn that ended in between makes the cancel a documented no-op
   * (`cancel_session`'s abort does nothing when no turn is in flight) and a
   * second click closes; a turn that started in between is cancelled regardless,
   * because `close_session` sets `cancel_requested` before the Worker detach. No
   * branch of Stop can leave a turn running.
   *
   * A THIRD state exists beyond those two arms and takes the harsher one: a
   * hand-triggered `/compact` runs on the loop's CONTROL channel while the loop is
   * IDLE (see `compact_session`'s doc — it is always an idle action) and
   * deliberately never calls `beginTurn`, so `inTurn` is false and Stop CLOSES the
   * Session. The Esc chord additionally gates on `compacting` (see `ChatStream`)
   * and only ever cancels, so Stop is harsher there. That asymmetry is ACCEPTED,
   * not an oversight: a close ends the Worker and `handleSessionClosed` already
   * clears `compacting`, so nothing pins the composer. (A threshold/overflow
   * compaction runs INSIDE a turn, so it takes the cancel arm.) Adding a
   * `compacting` branch here is a decision to make, not a tidy-up to do.
   *
   * A FOURTH state reaches this action and stops nothing: a STALLED Session (its
   * Worker crashed) is still a live row. `handle_crash`
   * (`src-tauri/src/agent/session/router.rs`) marks it stalled and emits
   * `session-stalled`, but removes no `live` entry and emits no `session-closed` —
   * only the expected-exit teardown does that, and a crash's `Exited` is terminal,
   * so it never runs; `markStalled` touches only `stalled` / `compacting`, so the
   * id stays in `sessions`. Whichever arm Stop takes there is no Worker behind it:
   * `cancel_session` writes an `Abort` nobody is left to read (the result is
   * discarded), and `close_session` passes the `live` guard, reaps nothing
   * and answers `Ok(())` — so Stop RESOLVES HAVING STOPPED NOTHING and the row does
   * not move. The banner's Resume is the way out of a stalled Session. Repairing
   * that row's liveness bookkeeping is its own decision, not a tidy-up to fold in
   * here.
   *
   * A no-op for a non-live id. Rejections propagate — the row logs them.
   */
  stopSession: (sessionId: string) => Promise<void>;
  /**
   * Record a generated title on the session's row (the `session-titled`
   * push): `title` is set on whichever of the three lists holds the id, so
   * the sidebar rows and the side pane re-label without a refetch.
   */
  titleSession: (sessionId: string, title: string) => void;
  activeSessionId: string | null;
  /**
   * The selected Space's path — the top tabs' state (a Space is a tab,
   * like a browser tab): the sidebar's Sessions list shows this space's
   * sessions, and `⌘N` / `New Session` start in it. `null` when no space
   * is selected (no spaces yet, or the last one was removed).
   */
  activeSpacePath: string | null;
  /** Space bookkeeping rows (from `list_spaces` on boot; upserted by `addSpace`). */
  spaces: SpaceRow[];
  /**
   * Close reason recorded on `session-closed`, per session id (for the
   * paused banner copy). Merge-only: a reason outlives its event, so
   * keys are never deleted.
   */
  closeReasons: Record<string, CloseReasonStr>;
  /**
   * Last activity per session id, in Unix ms, from the boot `session_recency`
   * command (ADR 0075: position is not evidence, so anything that wants recency
   * has to hold it as a FIELD). Same shape as `closeReasons`, and the same
   * boot-fetched side-channel — but NOT merge-only: `setSessionRecency`
   * replaces the whole map, because the command answers "every non-subagent
   * session as of now" and a stale id must not outlive its row.
   * Read ONLY through `lib/sessionRecency`'s `recencyOf` — never indexed by a
   * call site, or the one rule has two owners.
   */
  sessionRecency: Record<string, number>;
  /**
   * Position per session id in the user's MANUAL ORDER, from the SAME boot
   * payload as `sessionRecency` (bigger number = lower row; a row started after
   * boot simply has no entry and sorts at the bottom).
   *
   * This is what makes ONE sequence span live and stored: a live row's position
   * is knowable, so a Session RESUMED this boot keeps the slot the database
   * holds for it instead of jumping to the front of a "live block". It is a
   * position and nothing else — never evidence (ADR 0075) — and it is read ONLY
   * by `mergeSessionOrder` via `sortByManualOrder`.
   */
  sessionOrder: Record<string, number>;
  /**
   * The **Task badge** per Session id — the per-Space `tasks.number` of the most
   * recently LINKED Task that still resolves, with the **Stage** the link was made
   * in (spec D3/D12). Boot-fetched from the app-wide `taskNumbers()` command, and
   * like `sessionRecency` it is a SNAPSHOT: `setTaskNumbers` replaces the WHOLE
   * map, because the read answers "every Session with a live link as of now" and a
   * stale badge must not outlive the link it described.
   *
   * A Session with no badge has NO KEY — never a `null` value. The Rust read
   * INNER JOINs `tasks`, so there is no row to send, and an absent key and a real
   * number must never be collapsible (ADR 0082's rule for cost, same shape).
   *
   * Read ONLY through `lib/taskNumber`'s `taskBadgeOf` — never indexed by a call
   * site, or the one rule has two owners. Being a session-keyed `Record`, it is in
   * `SESSION_KEYED_FIELDS`, which is what makes `deleteSession` drop the entry
   * while a Session CLOSE keeps it: a stored Session still has its Task.
   */
  taskNumbers: Record<string, TaskBadge>;
  /** Replace the whole badge map from `taskNumbers()`'s rows (boot, its OWN fetch — spec D9, not a `Promise.all` arm). */
  setTaskNumbers: (rows: TaskNumberRow[]) => void;
  /**
   * Read the badge map and publish it — the ONE owner of that fetch, so both call
   * sites (boot's own read, and a Task launch's refetch) share one staleness rule
   * instead of each inventing one.
   *
   * A reply is applied only if no LATER refresh has been dispatched since it
   * started (`taskNumbersEpoch`), which is what stops an older snapshot from
   * erasing badges a newer one already published. Never rejects: the badge is
   * cosmetic next to a Session that has genuinely started, so a failed read logs
   * and resolves.
   */
  refreshTaskNumbers: () => Promise<void>;
  /** Replace BOTH maps from `sessionRecency()`'s rows (boot, alongside `setHistorySessions`). ONE call, ONE IPC round-trip's payload: the two maps must never be observable out of step. */
  setSessionRecency: (rows: SessionRecency[]) => void;
  /**
   * Transcript per session id — a **window**, and now a **released** one. Kept
   * after close so the transcript on screen survives the pause, and released by
   * `releaseUnseenTranscripts` when a navigation leaves the session behind
   * (ADR 0073's amendment, issue #155): only the active, live, gate-pinned and
   * Subagent-named sessions hold a transcript at any moment. `undefined` here
   * therefore means "not loaded", NOT "empty" — read the length, and read
   * `history[id]` alongside it, before concluding a session has no transcript.
   */
  messages: Record<string, Message[]>;
  /** Config options per session id. */
  configOptions: Record<string, SessionConfigOption[]>;
  /**
   * The session's context usage per session id (the composer's
   * context-percentage display — from `context_usage_update` frames the
   * harness emits: the current context size vs the model's window).
   * `undefined` until the first frame (a fresh session, or a stored
   * session that isn't live).
   */
  contextUsage: Record<string, { used: number; window: number } | undefined>;
  /**
   * The session's in-flight compaction per session id — the value is the
   * `compaction_update` frame's `reason` (`CompactionReason` — ADR 0045's
   * vocabulary) while one runs, `undefined` when none does (set on
   * `active: true`, cleared on `active: false`, on
   * `handleSessionClosed` and on `markStalled`). The composer's working
   * indicator reads it (an idle compaction has no turn, so neither
   * `inTurn` nor `agentState` says "working"), and the composer locks on it
   * — hence the clears: a lingering entry would pin the composer locked on
   * a session that can no longer compact (its Worker is closed, or crashed,
   * and will never emit the closing frame). A stalled session also IGNORES an
   * `active` frame that was still in the rAF batch when it crashed — see
   * `isStaleCompactionStart`, or the lock would come straight back.
   */
  compacting: Record<string, CompactionReason | undefined>;
  /**
   * The history pagination window state per session id (ADR 0073) — released
   * WITH its transcript, never on its own (ADR 0073's amendment, issue #155).
   * An absent entry means "no window", and `loadOlderHistory` refuses on it,
   * which is the load-bearing half: a cursor whose rows have been released would
   * prepend older rows into an empty array.
   */
  history: Record<
    string,
    {
      oldestRowId: number | null;
      hasMore: boolean;
      loadingMore: boolean;
      generation: number;
      epoch: number;
    }
  >;
  /** Load older history rows for a session (prepends to transcript). */
  loadOlderHistory: (sessionId: string) => Promise<void>;
  /** Whether a prompt turn is in flight for a session. */
  inTurn: Record<string, boolean>;
  /** Last stop reason reported for a session's turn. */
  stopReasons: Record<string, StopReason>;
  /**
   * The stalled state per session id (a Worker crash — the
   * `session-stalled` event, ADR 0025 Task 6): `null`/absent when the
   * session is healthy. Set by `markStalled`; cleared by a successful
   * `resumeSession` (the Supervisor re-spawned the Worker) and by
   * `handleSessionClosed` (a closed session cannot be stalled — the
   * banner would otherwise linger on the paused transcript).
   */
  stalled: Record<string, { at: number; crashLog: string | null } | undefined>;
  /** Mark a session stalled (the `session-stalled` event — the `StalledPayload` shape: `sessionId` + `at` + `crashLog`). */
  markStalled: (sessionId: string, at: number, crashLog: string | null) => void;
  /** Clear the stalled flag for one session — the counterpart of `markStalled`.
   *
   *  `resumeSession` below clears it as part of its own multi-field `set`, so
   *  this exists for the callers that resume through a DIFFERENT command and
   *  still need the flag to stop claiming a dead Worker. The narrowed tenants are
   *  those callers: a narrowed-tenant resume re-spawns the Worker through its own
   *  tenant command, so nothing else ever clears the flag, and a stale `stalled`
   *  entry then mis-drives any liveness test built on it. `store/chat.ts` uses it
   *  exactly that way — its attached-chat registry treats `stalled` as "this
   *  Worker is gone, resume it again", and that rule is only sound if the resume
   *  that fixed the stall also clears it.
   *
   *  Deliberately does NOT touch `compacting`: `markStalled` clears it because a
   *  crashed Worker never emits the closing `compaction_update`, and a resume
   *  starts a fresh Worker whose compaction state is not yet known — clearing it
   *  twice would be a second, unrelated claim. */
  clearStalled: (sessionId: string) => void;

  addSession: (info: SessionInfo, options?: { select?: boolean }) => void;
  /**
   * Point the view at a session — and NOTHING else. A bare
   * `set({ activeSessionId })`: no Space is resolved, no transcript is loaded,
   * and deliberately no transcript is released. It is not a navigation (ADR
   * 0073's amendment names `openSession` and `selectSpace` as the release
   * owners precisely because both of those know where the user is going), and
   * component tests call it directly, several times, into files that only
   * sometimes mock `loadHistory` — hanging eviction here would fire real
   * history fetches from tests that never asked for one.
   */
  setActiveSession: (sessionId: string | null) => void;
  /**
   * Select a Space (the tab click): it becomes `activeSpacePath` and its
   * **Landing Session** opens — a LIVE session first (the most-recently
   * started one, the one-live-cap-lifted rule), then the most RECENT stored
   * one (`recencyOf`, which is NOT necessarily the first row of the Space's
   * manual order), then the most RECENT ARCHIVED one, then NOTHING (an empty
   * space lands on the chat's empty state). The archived arm is a LAST resort
   * — it fires only when the Space owns no live and no stored Session, and it
   * is never a max over stored ∪ archived (ADR 0075's amendment; ADR 0016's
   * sticky membership, which landing on an archived row does not disturb). It
   * exists because an archived-only Space is not an empty Space (issue #185).
   * A no-op for an unknown path.
   *
   * A NAVIGATION, and the SECOND owner of transcript release: a tab click frees
   * the `messages` + `history` of every session it leaves behind that is not
   * live, not in a turn and not named by a `SubagentEntry` — including the
   * arm where the Space has NO session of its own, where `openSession` is never
   * reached and the chat's empty state is exactly the surface with no transcript
   * on screen (ADR 0073's amendment, issue #155).
   */
  selectSpace: (path: string) => void;
  /**
   * Boot: replace the spaces list (from `list_spaces`, in the user's MANUAL
   * ORDER). If nothing is active yet, select via `autoSelectActive` (the
   * LEFTMOST Space that owns a session, its most RECENT session, live
   * preferred) and load it: `autoSelectActive` lands on a stored session (live
   * ones never survive a restart), so the `openSession` call loads its
   * transcript and boot lands on CONTENT, not an empty chat (no-op for live /
   * already-loaded sessions; the fetch is self-guarding against a mid-flight
   * switch).
   */
  setSpaces: (rows: SpaceRow[]) => void;
  /**
   * Single-space upsert after a successful `start_session` (from the dialog):
   * existing row → refresh `lastOpenedAt`; missing row → append with
   * `createdAt = lastOpenedAt = Date.now()` (approximate; the next boot's
   * `list_spaces` corrects reality on the server side).
   */
  addSpace: (path: string) => void;
  /**
   * "Forget this space": `delete_space` command + local removal. Does NOT
   * touch `sessions`/`historySessions` (conversations stay stored — design
   * decision) and does NOT touch `activeSessionId` — this knows which Space is
   * gone, not what the user should be looking at next.
   *
   * RETURNS the Space the view has to fall back to when the removed one WAS
   * the selected one: the LEFTMOST remaining tab (the first row of the manual
   * order — since ADR 0075 that is what a neighbour tab means), or `null` when
   * none remains. Removing a Space that was NOT selected
   * also answers `null` (there is nothing to fall back to), so a caller that
   * must tell "no Space left" from "a background Space went" has to remember
   * whether the removed Space was the selected one — which is exactly what
   * `closeSpace` does.
   */
  removeSpace: (path: string) => Promise<string | null>;
  /**
   * Close a Space TAB (the tab bar's ×, or a middle-click): stop the Sessions
   * the caller named, then `removeSpace`. The caller decides WHICH Sessions to
   * name — the tab bar asks the user first when the Space still has a live one
   * (`CloseSpaceDialog`), so the store carries no opinion about that; it only
   * guarantees the three consequences of a close:
   *
   * 1. Stopping is BEST-EFFORT. A `close_session` failure (the Worker already
   * gone → `UnknownSession`) is logged, not propagated: a tab that cannot be
   * closed because something is already dead is a worse bug than a session
   * that outlives its tab, which is what the "Close anyway" button is for.
   * 2. Conversations survive — `removeSpace` touches no `sessions` row (the
   * standing decision recorded on it), so re-opening the folder returns the
   * Space WITH its history.
   * 3. Closing the SELECTED tab lands the user on the neighbour it fell back
   * to (the LEFTMOST remaining tab), through `selectSpace` — so the chat shows
   * that Space's **Landing Session** (a live one first, else the most RECENT
   * stored one by `recencyOf`) rather than a transcript whose tab is gone. The
   * fallback path itself is `removeSpace`'s decision; this reads the result
   * instead of restating the rule. When there is NO fallback
   * (the last tab), this clears `activeSessionId` so the chat shows its empty
   * state — see the note in the implementation.
   */
  closeSpace: (path: string, stopSessionIds?: string[]) => Promise<void>;
  /**
   * Start a new Session in the SELECTED Space (`activeSpacePath`) — the one
   * flow the **Session list**'s `Sessions` header `+` and the
   * `⌘N` chord both share.
   *
   * It lives in the store rather than in a hook closure because its callers
   * do not share a component: a root-level chord listener has to reach it
   * with nothing mounted. (The pane it used to sit behind is permanent and
   * renders in every view now, so that is no longer the only reason — the
   * chord listener still needs the action with no component mounted at all.)
   *
   * With NO Space to start in — nothing selected, or a selected path that is
   * no longer a Space row (a legacy cwd) — it opens the Open Space dialog
   * instead of starting anything, which is what the sidebar's button did with
   * an `undefined` view. On success it records the Session (`addSession`,
   * which SELECTS it) and the Space (`addSpace`, which selects that too).
   */
  startSessionInActiveSpace: () => Promise<void>;
  /**
   * Why the last `startSessionInActiveSpace` failed, as the command's message
   * (`null` when the last run succeeded or none has run) — what the sidebar's
   * `New Session` `+` button shows as its `title`, so a dead control says why.
   * Cleared ONLY by the reset at the top of the next run: a stale message on
   * a control that has since worked would blame the wrong thing.
   */
  newSessionError: string | null;
  /**
   * Flip a space's `trusted` flag: optimistic local update first (the spaces
   * store has NO live refresh — the flag must flip immediately, not wait for
   * a round-trip), then the `set_space_trusted` command; on rejection the
   * flag rolls back to the previous value.
   */
  setSpaceTrusted: (path: string, trusted: boolean) => void;
  /**
   * Rewrite the manual order of ONE Space's visible Session rows (the sidebar
   * drag's write path, ADR 0075). Optimistic — the ORDER MAP `sessionOrder` is
   * updated synchronously, then `reorder_sessions` fires with the WHOLE slice in
   * its new order — and on rejection the last COMMITTED map is restored (see
   * `committedReorder`: the store's CURRENT map may be an earlier drag's
   * uncommitted one) and the failure logged. NEVER rejects: the call site
   * `void`s it and a rejection would be an
   * unhandled rejection in the webview (see `useAgentOverridesWrites` for why that
   * matters and where the epoch rule comes from).
   *
   * THE MAP, NOT THE ARRAY, AND THAT IS THE WHOLE POINT: `mergeSessionOrder`
   * re-sorts the live∪stored union from `sessionOrder` on every derivation, so a
   * write that only reordered `historySessions` would be undone by the next
   * `spaceViewFor` — the row would snap back. `sessionOrder` is a boot snapshot
   * until this action writes it.
   *
   * `ids` is the whole visible slice (`SpaceView.sessionIds`), live rows included
   * (a live Session HAS a `sessions` row — `record_session` writes it at start —
   * so renumbering it is meaningful) and archived rows EXCLUDED (the Archived
   * section is recency-ordered and must not be renumbered invisibly). The store
   * does not re-derive that slice: what is visible is the render layer's answer,
   * and a second owner of it is a second thing that can disagree.
   */
  reorderSessions: (ids: string[]) => Promise<void>;
  /**
   * Rewrite the manual order of the Space tab strip (the tab drag's write path,
   * ADR 0075). Same shape as `reorderSessions` — optimistic, ONE
   * `reorder_spaces` call with the WHOLE strip, rollback on rejection, never
   * rejects — with one deliberate asymmetry: **Spaces carry position in the
   * ARRAY**, because `spaces.map(…)` IS the tab strip and `SpaceRow` carries no
   * order field (the column never crosses the wire), while Sessions carry it in
   * `sessionOrder`. So there is no map to write here and no snap-back hazard;
   * what this action owns instead is the array's integrity — a row the slice does
   * not name is KEPT, at the bottom (the approved new-row rule, so a tab opened
   * mid-drag survives the write instead of vanishing with it), and a path the
   * store has no row for is skipped, because it cannot be rendered.
   */
  reorderSpaces: (paths: string[]) => Promise<void>;
  /** Populate the history list from `list_sessions` (boot). */
  setHistorySessions: (rows: SessionInfo[]) => void;
  /** Merge a mid-run `list_sessions` snapshot into the two stored lists, APPEND-ONLY
   *  on `archivedSessions` (ADR 0124's sidebar refresh).
   *
   *  The mid-run twin of {@link setHistorySessions}, and the only one a running app
   *  may call: that one REPLACES both lists by re-splitting, which drops a sticky
   *  live+archived entry and silently un-archives it on the next close. This one adds
   *  the rows the snapshot flags and removes nothing from `archivedSessions`, so the
   *  store's membership is a floor: `handleSessionClosed`'s sticky guard,
   *  `unarchiveSession` and `archivedInSpace` all keep reading the truth. */
  mergeArchivedRows: (rows: SessionInfo[]) => void;
  /**
   * Merge refreshed stored-session rows into the per-id maps (#85) — the
   * post-refresh path, so a corrected context window reaches a STORED session
   * without a restart — and, since #143, carry a refreshed `title` onto EVERY
   * list that holds the id, live included.
   *
   * Why not `setHistorySessions`: that function re-SPLITS the lists by the
   * archived flag, and its own comment forbids running it mid-run ("do NOT
   * re-run this mid-run — re-splitting would drop sticky live+archived entries
   * and silently un-archive on the next close"). So this touches the two
   * per-id maps and the `title` field and NOTHING about membership: a row only
   * contributes values for a session the store already knows, and an unknown id
   * is ignored.
   *
   * TWO PASSES, TWO RULES — do not unify them.
   *
   * 1. `contextUsage` / `configOptions` keep the LIVE SKIP. The store's map
   *    WINS over the row for a live session (`contextUsageOf` /
   *    `sessionConfigOptionsOf` read the map first), so this skips any id
   *    already present in `sessions`: a live frame is fresher than the
   *    `list_sessions` read the refresh ran alongside, and clobbering it with a
   *    snapshot would move the bar BACKWARDS.
   *
   * 2. `title` deliberately does NOT inherit that skip (#143). The skip's
   *    rationale is about the per-id MAPS, and `title` has no map — and a live
   *    Session's title USED to reach the UI only through the `session-titled`
   *    push, which rides a droppable frame. So the title pass writes into every
   *    list holding the id (live, history, archived) exactly as `titleSession`
   *    does, so a resumed-archived (sticky) pair cannot disagree. That makes
   *    this the pull's recovery route; the push stays the instant one.
   *
   * LOAD-BEARING: a fetched row may only ever overwrite a title with ANOTHER
   * NON-EMPTY title — never `null` / `undefined` / `""` — in the live AND the
   * stored lists. `SessionInfo.title` is `string | null | undefined`
   * (`lib/tauri/types.ts`) and `list_sessions` legitimately answers `NULL` for
   * a row this store already labels, so a null-tolerant merge would turn a
   * STALE label into a LOST one. Lists that hold no titled id keep their SAME
   * array reference (the `titleSession` precedent — a fresh array would
   * re-render every sidebar row on every window focus).
   */
  mergeRefreshedSessionRows: (rows: SessionInfo[]) => void;
  /**
   * Open a session (live or stored). For a stored session whose transcript
   * is not loaded yet, fetch its history first.
   *
   * A NAVIGATION, and one of the two owners of transcript release: it frees the
   * `messages` + `history` of every session it leaves behind that is not live,
   * not in a turn, not named by a `SubagentEntry`, and not the id being opened
   * (ADR 0073's amendment, issue #155 — see `releaseUnseenTranscripts`). That is
   * why the reload guard below is a LOADED test and not an absence test: an
   * evicted id's `messages` entry can be re-created as `[]` by a late
   * `session-closed` or an `addUserMessage`, and an absence guard short-circuits
   * on a truthy `[]` forever — a blank transcript, permanently.
   */
  openSession: (sessionId: string) => void;
  /** Delete a stored session (command + local cleanup). */
  deleteSession: (sessionId: string) => Promise<void>;
  /**
   * Resume a stored session via `session/load`. On success the session
   * becomes live; the in-memory transcript is cleared so the agent's replay
   * is the source of truth (the database keeps the persistent record).
   */
  resumeSession: (sessionId: string) => Promise<SessionInfo>;
  addUserMessage: (sessionId: string, text: string, images?: ImageRef[]) => void;
  /**
   * Append ONE Client-authored line to the transcript, shaped exactly like an
   * agent-text message (so it renders in the stream with no new renderer).
   * Used by the `/compact` **Composer command** when there is nothing to
   * compact (ADR 0044): a command produces no user row and no model call, so
   * without this the no-op would be SILENT — the user would type something and
   * the app would do nothing at all.
   *
   * It DELEGATES to `applySessionUpdate` with an `agent_message_chunk` rather
   * than touching `messages` itself, and it MUST pass a UNIQUE `messageId` per
   * call: `case "agent_message_chunk"` APPENDS to the trailing agent-text when
   * that message carries the SAME id, with NO separator, so reusing the
   * harness's `"system"` key would weld two local lines (or a local line onto
   * a real harness system message) into one run-on bubble. Hence
   * `clientSystemMessageId()` below.
   */
  addSystemLine: (sessionId: string, text: string) => void;
  beginTurn: (sessionId: string) => void;
  applyConfigOptions: (sessionId: string, options: SessionConfigOption[]) => void;
  applySessionUpdate: (sessionId: string, update: AcpSessionUpdate) => void;
  applySessionUpdates: (updates: SessionUpdateBatchItem[]) => void;
  /**
   * A `session-closed` push: the Worker is gone, so the live row moves to the
   * history list (a PAUSE, not a discard — see the reducer's own notes).
   *
   * `closedCostUsd` carries the figure this app run accumulated
   * (`useInteractive.cost[id].costUsd`), which the CALLER must read BEFORE it
   * dismisses that map: `store/sessionLifecycle.ts`'s `onSessionClosed` calls
   * `dismissSession`, which DELETES the cost entry, and only then lands here, so
   * by the time this reducer runs the run's money exists nowhere else. Without
   * the argument the filed row keeps no figure (a session started this run) or
   * the stale resume-time one, and `costUsdOf`'s row fallback — the ONLY place a
   * stored session's money lives — reads nothing, so the cost line under the
   * title goes blank until a reload. Same retention precedent as the
   * `configOptions` / `contextUsage` the reducer deliberately keeps.
   *
   * OPTIONAL, and it stays optional on purpose: a caller with no figure to hand
   * (a close that did not come through `onSessionClosed`) files the row exactly
   * as before — no `costUsd` key is introduced for a session whose figure is
   * unknown. NOT because absence arrives as absence: `SessionInfo.cost_usd` is
   * an `Option<f64>` with `#[serde(default)]` and NO `skip_serializing_if`, so a
   * `None` crosses IPC as `"costUsd": null` — PRESENT and null (pinned by the
   * serde-boundary test in `src-tauri/src/agent/session/mod.rs`). The guard is
   * about the SHAPE THIS SIDE produces: an unconditional carry would introduce a
   * `costUsd` key holding `undefined`, which is neither what the wire sends
   * (`null`) nor what the store's own rows ever hold, and `costUsdOf`'s row
   * fallback reads the key either way — `undefined` and `null` both mean "no
   * figure" there.
   *
   * A `number`, not `number | null`: `useInteractive.cost[id].costUsd` is
   * nullable, and `null` there is the live "frames arrived, none carried a
   * figure" REPORT rather than a figure to file, so a caller must resolve that
   * (the way `onSessionClosed` does) instead of handing the ambiguity over.
   */
  handleSessionClosed: (
    sessionId: string,
    reason: CloseReasonStr,
    closedCostUsd?: number,
  ) => void;
  turnCompleted: (sessionId: string, stopReason: StopReason) => void;
}

// Per-path queue of in-flight `set_space_trusted` commands: a toggle is
// chained after the previous one for the same path, so the DB commits in
// click order (two overlapping invokes could otherwise land in either
// order and the DB could end on the OPPOSITE value from the optimistic
// UI). The stored promise never rejects (its errors are handled below),
// so a failed toggle cannot break the chain for later ones.
const inFlightToggles = new Map<string, Promise<void>>();
// The last value known to be committed per path: a failed command rolls
// the flag back to THIS (not the value at click time — which may itself
// be an optimistic value from a still-pending toggle, and rolling two
// failures back to their per-click `previous` could settle on the wrong
// side). Seeded from the DB rows in `setSpaces` / `addSpace` (and
// pruned in `removeSpace`), so every known path has a committed
// baseline; the UI-value fallback below is a last resort only.
const committedTrusted = new Map<string, boolean>();

// The reorder write path (ADR 0075). ONE chain per list: two drags in the same
// list must land in the order they happened, exactly as `inFlightToggles` does
// for the trust flag. App-global per LIST (not per Space): the command rewrites
// a whole slice, so two overlapping writes to the same table cannot be ordered
// by anything but a chain. A stored promise never rejects (each link catches), so
// a failed drag cannot poison the next one.
const reorderChain: { sessions: Promise<void>; spaces: Promise<void> } = {
  sessions: Promise.resolve(),
  spaces: Promise.resolve(),
};
// How many optimistic reorder publishes each list has made. A failing link
// compares its own epoch and DISCARDS its rollback if a newer drag has published
// since — a rollback IS a publish, and a stale one deletes a newer move
// (`useAgentOverridesWrites`' rule, copied). What is NOT copied from that hook is
// its read-modify-write of a document: there is no file to re-read here, and the
// epoch does not affect the success path at all.
const reorderEpoch = { sessions: 0, spaces: 0 };

// The last order each list is KNOWN to hold in the DATABASE — the rollback target
// for a failed drag, and the reason a drag no longer captures
// `get().sessionOrder` / `get().spaces` as its undo snapshot. The store's CURRENT
// value is not the committed one: both actions publish optimistically, and the epoch
// guard above deliberately DISCARDS an older drag's rollback — so with two drags
// whose commands BOTH fail, a snapshot taken from the store restores the FIRST
// drag's optimistic, never-committed order and the list settles on an arrangement
// the database never held (it re-arranges at the next boot into something the user
// never asked for and was never told had failed). The same argument as
// `committedTrusted` above, one level up: a rollback target is what the database
// says, never what the UI shows.
//
// WRITERS, and only these, because only they are DB-backed truth: `setSessionRecency`
// (the boot map, filled from each row's `sort_order`) and `setSpaces` (the boot
// array); a drag whose command SUCCEEDED, whose slice is APPLIED to the baseline
// rather than copied out of the store; and the non-drag `spaces` writers
// (`addSpace` / `removeSpace` / `setSpaceTrusted`) through `recordSpacesWrite`. An
// optimistic publish NEVER writes it. That is the whole point.
//
// MODULE-SCOPE, so `resetStores()` cannot reach it (its own docs say so, and
// `src/test/fixtures.test.ts` pins that). Neither `reorderChain` nor `reorderEpoch`
// has a reset and none is added here; instead the snapshot is made HARMLESS when it
// leaks: it is only trusted when the store's value cannot be an outstanding publish,
// so ANY other writer — a boot fill, `resetStores()`, a test's `setState` — re-seeds
// it from the store. Every test's boot path (`setSessionRecency` / `setSpaces`) also
// reseeds it directly.
const committedReorder: {
  sessions: Record<string, number>;
  spaces: SpaceRow[];
} = { sessions: {}, spaces: [] };
// What the LAST optimistic publish of each list installed, while its command may
// still be in flight (`null` = nothing outstanding). The store holding THIS object is
// the only way to tell "the user is looking at a drag the database has not agreed to"
// from "the store is showing committed truth" — the publish destroys the evidence,
// which is exactly why the baseline is recorded at publish time. Any OTHER value the
// store holds is committed truth by elimination, and the resolvers below re-seed from
// it rather than trusting a module value that no reset can reach.
const uncommittedReorder: { sessions: unknown; spaces: unknown } = {
  sessions: null,
  spaces: null,
};

/** The Sessions list's COMMITTED order as of the store value handed in. Called at a
 *  publish (to record what the optimistic write is about to overwrite), and again at
 *  a rollback (so a DB-backed write that landed mid-drag is part of what comes back
 *  instead of being erased by it). */
function committedSessionsOrder(
  current: Record<string, number>,
): Record<string, number> {
  if (current !== uncommittedReorder.sessions) {
    committedReorder.sessions = current;
  }
  return committedReorder.sessions;
}

/** The Spaces half of the same rule, on the ARRAY (a Space carries its position in
 *  the array, so the array IS the order there). */
function committedSpacesArray(current: SpaceRow[]): SpaceRow[] {
  if (current !== uncommittedReorder.spaces) {
    committedReorder.spaces = current;
  }
  return committedReorder.spaces;
}

/** Re-point the "uncommitted order" marker at the array a NON-drag writer
 *  (`addSpace` / `removeSpace` / a trust toggle) just built FROM the store, and
 *  change NOTHING ELSE. Those writes replace the array with a fresh object, so the
 *  object the marker named is gone — without this the resolver would read the store
 *  as committed truth and LAUNDER a drag the database has not agreed to into the
 *  baseline, which that drag's own rollback would then RESTORE. The baseline is left
 *  alone because a value carried over from the store may BE that uncommitted order.
 *  Handed the array as the store held it BEFORE the write. */
function carrySpacesOrder(before: SpaceRow[], after: SpaceRow[]): void {
  if (uncommittedReorder.spaces === before) {
    uncommittedReorder.spaces = after;
  }
}

/** A NON-drag write whose OWN change is committed in the database (`addSpace` and
 *  `removeSpace`, both after their command; `setSpaceTrusted` on success, and on its
 *  rollback, which restores the committed flag). The baseline takes that change and
 *  NOT the store's order: it keeps its own committed sequence and applies `edit` to
 *  its OWN rows — a flag flipped, a row's `lastOpenedAt`, nothing else moved — and
 *  loses the rows this write dropped. The baseline never adopts a row object out of
 *  the store, because with a drag in flight (or a toggle still optimistic) that object
 *  may carry a value the database has not agreed to, and a rollback would then RESTORE
 *  it. `edit` is the one exception because the caller knows its own write landed.
 *  A row the baseline has never seen is NEW, and a new Space enters at the BOTTOM of
 *  the strip — the same rule the optimistic publish uses, and what `upsert_space`'s
 *  `MAX(sort_order) + 1` means. Handed the array as the store held it BEFORE the write. */
function recordSpacesWrite(
  before: SpaceRow[],
  after: SpaceRow[],
  edit: (row: SpaceRow) => SpaceRow,
): void {
  carrySpacesOrder(before, after);
  // MEMBERSHIP is safe to read off the store and ORDER is not: a drag reorders rows,
  // it never adds or drops one, so which paths exist is committed truth even while one
  // is in flight — which is what lets a removal reach the baseline without an
  // uncommitted sequence ever doing so.
  const present = new Set(after.map((s) => s.path));
  const committedPaths = new Set(committedReorder.spaces.map((s) => s.path));
  committedReorder.spaces = [
    ...committedReorder.spaces
      .filter((s) => present.has(s.path))
      .map(edit),
    ...after.filter((s) => !committedPaths.has(s.path)).map(edit),
  ];
}

/** The Sessions write itself, as a function of the order it is applied to: the slice
 *  index becomes the new number and ids OUTSIDE the slice keep their entries (the
 *  command updates only the ids it is given, so a wholesale map would sink every other
 *  Space's rows to the bottom). ONE implementation for the optimistic publish and for
 *  the success that confirms it — the two must agree exactly, which is the invariant
 *  the field docs already claim about `Db::reorder_sessions`. */
function appliedSessionOrder(
  current: Record<string, number>,
  ids: readonly string[],
): Record<string, number> {
  return {
    ...current,
    ...Object.fromEntries(ids.map((id, index) => [id, index])),
  };
}

/** The Spaces write itself, the same rule for the same reason: a path the store has no
 *  row for is skipped (it cannot be rendered, so inserting it would put `undefined` in
 *  the strip) and a row the slice does not name goes to the BOTTOM (the approved
 *  new-row rule, and the reason a tab opened mid-drag survives the write rather than
 *  vanishing with it). */
function appliedSpaceOrder(
  current: SpaceRow[],
  paths: readonly string[],
): SpaceRow[] {
  const byPath = new Map(current.map((s) => [s.path, s]));
  const moved = paths.flatMap((p) => {
    const found = byPath.get(p);
    return found ? [found] : [];
  });
  const named = new Set(paths);
  return [...moved, ...current.filter((s) => !named.has(s.path))];
}

// One new-session command at a time. APP-GLOBAL, not per-Space: there is one
// selected Space and one new-session flow, and the thing it suppresses is two
// entry points (the button and the `⌘N` chord, or a double-click) firing in the
// same tick — a key per Space would let both through.
let newSessionInFlight = false;

// The `messageId` for a Client-authored transcript line (see `addSystemLine`).
// A MODULE-LOCAL counter, not a timestamp: two lines appended in the same
// millisecond must still differ, or `agent_message_chunk`'s same-id append
// welds them into one bubble. It is not persisted either — a reloaded
// transcript comes from the harness's own rows, and a Client line is by
// definition not one of them.
let clientMessageSeq = 0;
function clientSystemMessageId(): string {
  return `client:${++clientMessageSeq}`;
}

// The **Task badge** map's publish epoch — the same shape `store/tasks.ts`'s
// `loadEpoch` uses, for the same reason. `taskNumbers()` is a SNAPSHOT read and
// `setTaskNumbers` replaces the WHOLE map, so with two reads in flight (boot's,
// and a Task launch's refetch — two independent call sites that never see each
// other) whichever reply arrives LAST would own the map. Arrival order is
// precisely what the bug is made of, so it cannot also be the tie-breaker: the
// ticket is taken at DISPATCH, and a reply is applied only while it is still the
// newest thing dispatched. An older read that lands late is dropped, and the
// newer badges it knows nothing about survive.
//
// A module `let`, not store state — so `resetStores()` cannot reach it, exactly
// as the four above. That is safe here rather than merely tolerated: every
// refresh takes a NEW, higher ticket, so a refresh left in flight by one test is
// discarded the moment the next one starts.
let taskNumbersEpoch = 0;

export const useSessions = create<SessionsState>((set, get) => ({
  sessions: [],
  historySessions: [],
  archivedSessions: [],
  activeSessionId: null,
  activeSpacePath: null,
  spaces: [],
  closeReasons: {},
  sessionRecency: {},
  sessionOrder: {},
  taskNumbers: {},
  messages: {},
  history: {},
  configOptions: {},
  contextUsage: {},
  compacting: {},
  inTurn: {},
  stopReasons: {},
  stalled: {},
  newSessionError: null,

  markStalled: (sessionId, at, crashLog) =>
    set((state) => ({
      stalled: { ...state.stalled, [sessionId]: { at, crashLog } },
      // A crashed Worker never emits the closing `compaction_update`, so
      // the indicator would spin forever and the composer would stay locked
      // on a session that can no longer compact.
      compacting: { ...state.compacting, [sessionId]: undefined },
    })),

  clearStalled: (sessionId) =>
    set((state) => ({ stalled: { ...state.stalled, [sessionId]: undefined } })),

  addSession: (info, options) =>
    set((state) => ({
      sessions: [
        ...state.sessions.filter((s) => s.sessionId !== info.sessionId),
        info,
      ],
      historySessions: state.historySessions.filter(
        (s) => s.sessionId !== info.sessionId,
      ),
      // A fresh session id never collides with an archived one (defensive
      // no-op — keeps the "live ids are out of Archived" invariant cheaply
      // at the write site).
      archivedSessions: state.archivedSessions.filter(
        (s) => s.sessionId !== info.sessionId,
      ),
      // Interactive start flows switch the view to the new session by default;
      // background auto-advances pass `{ select: false }` so they never yank
      // the user out of their current session or Space.
      activeSessionId: options?.select === false ? state.activeSessionId : info.sessionId,
      messages: { ...state.messages, [info.sessionId]: [] },
      configOptions: info.configOptions
        ? { ...state.configOptions, [info.sessionId]: info.configOptions }
        : state.configOptions,
    })),

  applyConfigOptions: (sessionId, options) =>
    set((state) => ({
      configOptions: { ...state.configOptions, [sessionId]: options },
    })),

  setActiveSession: (sessionId) => set({ activeSessionId: sessionId }),

  setSpaces: (rows) => {
    const state = get();
    const selectedId =
      state.activeSessionId === null
        ? autoSelectActive(
            rows,
            state.sessions,
            state.historySessions,
            state.archivedSessions,
            { recency: state.sessionRecency, messages: state.messages },
          )
        : state.activeSessionId;
    // The selected session's space (matched by `cwd` — the session's `cwd`
    // IS the Space's folder); when nothing is selected, the LEFTMOST tab (the
    // FIRST row — `list_spaces` returns the user's MANUAL ORDER).
    const owner =
      selectedId === null
        ? null
        : rows.find((s) => {
            const live = state.sessions.find(
              (x) => x.sessionId === selectedId,
            );
            const stored =
              state.historySessions.find(
                (x) => x.sessionId === selectedId,
              ) ?? state.archivedSessions.find((x) => x.sessionId === selectedId);
            return (live?.cwd ?? stored?.cwd) === s.path;
          }) ?? null;
    set({
      spaces: rows,
      activeSessionId: selectedId,
      activeSpacePath: owner ? owner.path : rows[0]?.path ?? null,
    });
    // `list_spaces` IS the database's manual order (`ORDER BY sort_order`), so this
    // array is the committed tab strip — the baseline a later drag rolls back to, and
    // the reason a leaked module value cannot survive a boot.
    committedReorder.spaces = rows;
    // Seed the committed-trusted baseline from the DB rows: every path
    // now has a known-committed value, so a rollback target is never
    // inferred from a possibly-optimistic UI value.
    for (const s of rows) committedTrusted.set(s.path, s.trusted);
    // `autoSelectActive` lands on a stored session (live ones never survive
    // a restart): load its transcript so boot lands on content, not an
    // empty chat. (No-op for live / already-loaded sessions.)
    if (selectedId) get().openSession(selectedId);
  },

  addSpace: (path) => {
    // A fresh space is committed as `trusted: false` in the DB: seed the
    // baseline so the first toggle's rollback targets the DB value, not
    // a possibly-optimistic UI value. (A re-added space keeps its
    // existing baseline — `setSpaces` re-seeds it from the DB.)
    if (!committedTrusted.has(path)) committedTrusted.set(path, false);
    const before = get().spaces;
    const now = Date.now();
    let written = before;
    set((state) => {
      const existing = state.spaces.find((s) => s.path === path);
      const spaces = existing
        ? state.spaces.map((s) =>
            s.path === path ? { ...s, lastOpenedAt: now } : s,
          )
        : [...state.spaces, { path, createdAt: now, lastOpenedAt: now, trusted: false }];
      written = spaces;
      // The start flow (the dialog / `⌘N`) lands on the new space: it
      // becomes the selected one (the tab bar highlights it).
      return { spaces, activeSpacePath: path };
    });
    // The row this writes IS a DB row (`record_session`'s `upsert_space` hook ran
    // before this), so the baseline takes it — at the BOTTOM, which is what
    // `upsert_space`'s `MAX(sort_order) + 1` means. See `recordSpacesWrite`.
    recordSpacesWrite(before, written, (row) =>
      row.path === path ? { ...row, lastOpenedAt: now } : row,
    );
  },

  selectSpace: (path) => {
    const state = get();
    if (!state.spaces.some((s) => s.path === path)) return;
    // Live first (the most-recently-started one — the one-live-cap-lifted
    // rule), then the most RECENT stored Session (ADR 0075 — NOT the first row
    // of the Space's manual order), then the most RECENT ARCHIVED Session
    // (ADR 0075's `## Amendment (2026-11-12)`: an archived-only Space is not an
    // empty Space), and only then nothing — which now means a Space with no
    // row in ANY of the three lists, not merely no live/stored one (→ the
    // chat's empty state). Both maps go in because this action reads state
    // imperatively: there is no subscription here, so none of the re-render
    // cost that keeps `messages` out of the sidebar's call site applies.
    const live = mostRecentLiveInSpace(state.sessions, path);
    const evidence: RecencyEvidence = {
      recency: state.sessionRecency,
      messages: state.messages,
    };
    const stored = mostRecentByRecency(
      state.historySessions.filter((s) => s.cwd === path).map((s) => s.sessionId),
      evidence,
    );
    // The last resort, AFTER the stored arm (the ordering is the rule — see the
    // action's doc comment): a Space whose only Sessions are archived still has
    // one to land on (issue #185).
    const archived = mostRecentByRecency(
      state.archivedSessions.filter((s) => s.cwd === path).map((s) => s.sessionId),
      evidence,
    );
    const id = live ?? stored ?? archived;
    set({ activeSpacePath: path, activeSessionId: id });
    // A tab click is a NAVIGATION, so it owns the release too (ADR 0073's
    // amendment, issue #155). It runs HERE and not only inside `openSession`
    // because of the `id === null` arm: a Space with no Session of its own never
    // reaches `openSession`, and the chat's empty state is precisely the surface
    // with NO transcript on screen — leaving the sweep to `openSession` would
    // keep every transcript the user has left mounted while showing none of
    // them. It runs AFTER the recency reads above, which are what the sweep's
    // salvage must not disturb.
    releaseUnseenTranscripts(id);
    // Load the opened session's transcript (a no-op when already loaded —
    // `openSession` self-guards a mid-flight switch too).
    if (id) get().openSession(id);
  },

  removeSpace: async (path) => {
    await deleteSpaceCommand(path);
    // Prune the per-path state: a re-added space must not inherit a
    // stale rollback target (or a stale in-flight queue entry) from a
    // removed one.
    inFlightToggles.delete(path);
    committedTrusted.delete(path);
    // The fallback is decided from the SAME `set` updater that removes the row
    // (so the two can never disagree) and handed back to the caller, which is
    // the only thing that knows what the view should show next.
    let fallback: string | null = null;
    const before = get().spaces;
    let written = before;
    set((state) => {
      const remaining = state.spaces.filter((s) => s.path !== path);
      const wasSelected = state.activeSpacePath === path;
      fallback = wasSelected ? (remaining[0]?.path ?? null) : null;
      written = remaining;
      return {
        spaces: remaining,
        // The removed space was the selected one: fall back to the LEFTMOST
        // remaining tab — since ADR 0075 the first row is the user's left-most
        // tab, which is what a neighbour tab means — or `null`.
        ...(wasSelected ? { activeSpacePath: fallback } : {}),
      };
    });
    // The `deleteSpaceCommand` above has LANDED, so the row is gone from the
    // database too: the baseline loses it and nothing else moves (`sort_order` is
    // untouched by a delete). See `recordSpacesWrite`.
    recordSpacesWrite(before, written, (row) => row);
    return fallback;
  },

  closeSpace: async (path, stopSessionIds = []) => {
    const wasSelected = get().activeSpacePath === path;
    // All settled together: every named Session's Worker is detached (or fails
    // to be) BEFORE the Space row goes, so a rejection cannot be mistaken for
    // "the Space was never asked to close".
    const settled = await Promise.allSettled(
      stopSessionIds.map((id) => closeSessionCommand(id)),
    );
    for (const result of settled) {
      if (result.status === "rejected") {
        console.error(`failed to stop a session of ${path}:`, result.reason);
      }
    }
    const landing = await get().removeSpace(path);
    if (!wasSelected) return;
    // This close removed the Space the user was looking at, so the view has to
    // be moved by hand. A landing Space goes through `selectSpace`, which does
    // what a click on that tab would do — including loading the transcript it
    // lands on. With NO landing (the last tab) the honest surface is the chat's
    // empty state ("No active session — open a Space from the tabs above"), so
    // the session is dropped here: `removeSpace` deliberately leaves
    // `activeSessionId` alone, and leaving it pointed at a Session whose Space
    // row is gone would show a transcript the sidebar can no longer reach —
    // a transcript with no tab is not a view.
    if (landing) get().selectSpace(landing);
    else set({ activeSessionId: null });
  },

  startSessionInActiveSpace: async () => {
    const { activeSpacePath, spaces } = get();
    // No Space selected, or the selected path is a legacy cwd that is no
    // longer a Space row → route the request to the Open Space dialog.
    // Equivalent to the old `activeView === undefined` (`spaceViewFor`
    // returns `path` verbatim, so `views.find(…)` was undefined iff no row
    // carried the path). The `=== null` clause is for tsc NARROWING only — a
    // `SpaceView.path` can never be null — so do not "simplify" it away: the
    // build breaks.
    if (
      activeSpacePath === null ||
      !spaces.some((s) => s.path === activeSpacePath)
    ) {
      // BEFORE the in-flight guard: opening a dialog is not an in-flight
      // command, and a second press must still open it.
      openNewSpaceDialog();
      return;
    }
    if (newSessionInFlight) return;
    newSessionInFlight = true;
    set({ newSessionError: null });
    try {
      const info = await startSessionCommand(activeSpacePath);
      // `addSession` selects the new session (it sets `activeSessionId`);
      // `addSpace` refreshes `lastOpenedAt` and sets `activeSpacePath`.
      get().addSession(info);
      get().addSpace(info.cwd);
    } catch (err) {
      set({ newSessionError: describeIpcError(err) });
    } finally {
      newSessionInFlight = false;
    }
  },

  setSpaceTrusted: (path, trusted) => {
    // Optimistic: flip the flag now, roll back if the command fails (the
    // spaces store has no live refresh — the flag must not wait for a
    // round-trip). The rollback target is the last COMMITTED value, not
    // the UI value at click time (see `committedTrusted` above).
    const previous =
      committedTrusted.get(path) ??
      get().spaces.find((s) => s.path === path)?.trusted ??
      false;
    const beforeToggle = get().spaces;
    let toggled = beforeToggle;
    set((state) => {
      toggled = state.spaces.map((s) =>
        s.path === path ? { ...s, trusted } : s,
      );
      return { spaces: toggled };
    });
    // This flag is OPTIMISTIC — the command has not landed — so the baseline is NOT
    // told about it, exactly as an optimistic reorder publish is not: a rollback must
    // never restore a flag the database refused. The marker still has to follow the
    // new object, or a drag in flight would look committed to the resolver.
    carrySpacesOrder(beforeToggle, toggled);
    // Chain this command after the previous one for the path (the
    // per-path queue above) so the DB commits in click order. The stored
    // `done` promise never rejects (its errors are handled below), so a
    // failed toggle cannot break the chain for later ones.
    const run = () =>
      inFlightToggles
        .get(path)
        ?.then(() => setSpaceTrustedCommand(path, trusted))
        ?? setSpaceTrustedCommand(path, trusted);
    const done = run().then(
      () => {
        // Gate on the path still being present in the store: a success
        // that lands AFTER a `removeSpace` (its prune) must not
        // re-insert a baseline entry — a re-added space would then keep
        // the stale value over its fresh `trusted: false` DB row. (The
        // rejection handler below only maps `state.spaces` — a no-op for
        // a removed path — and never writes `committedTrusted`.)
        if (get().spaces.some((s) => s.path === path)) {
          committedTrusted.set(path, trusted);
          // The flag is DB truth now, so the baseline takes THE FLAG and nothing
          // else: the order it holds stays the order it had, because another drag may
          // have published on top of the store since and those numbers are not
          // committed just because this command landed. Without this a tab drag that
          // lands after the toggle would roll back to a row whose flag is stale.
          recordSpacesWrite(toggled, get().spaces, (row) =>
            row.path === path ? { ...row, trusted } : row,
          );
        }
      },
      (err) => {
        console.error(`Failed to set trusted for ${path}:`, err);
        const beforeRollback = get().spaces;
        let restored = beforeRollback;
        set((state) => {
          restored = state.spaces.map((s) =>
            s.path === path ? { ...s, trusted: previous } : s,
          );
          return { spaces: restored };
        });
        // The flag rolled back to the COMMITTED value, so the baseline's row must
        // carry it too — it may still be holding the flag this command just refused.
        // Same rule as the success arm: the edit only, never the store's order.
        recordSpacesWrite(beforeRollback, restored, (row) =>
          row.path === path ? { ...row, trusted: previous } : row,
        );
      },
    );
    inFlightToggles.set(path, done);
  },

  reorderSessions: (ids) => {
    // The store cannot see a visible slice (that is the render layer's answer), so
    // it guards only the one degenerate case it CAN see. The "nothing moved" case
    // is `useDragReorder`'s to refuse, where the list is visible.
    if (ids.length === 0) return Promise.resolve();
    // Record the COMMITTED map BEFORE the optimistic publish below overwrites it —
    // once the write has landed the store can no longer say which of its numbers the
    // database holds. See `committedReorder`.
    committedSessionsOrder(get().sessionOrder);
    reorderEpoch.sessions += 1;
    const epoch = reorderEpoch.sessions;
    // Optimistic, and the write is the MAP. Slice index = the new number, which is
    // exactly what `Db::reorder_sessions` will store, so the two agree without a
    // round trip. Ids outside the slice keep their entries — the command updates
    // only the ids it is given, and a wholesale map would sink every other
    // Space's rows to the bottom.
    let published: Record<string, number> = {};
    set((state) => {
      published = appliedSessionOrder(state.sessionOrder, ids);
      return { sessionOrder: published };
    });
    // THIS map is the outstanding, not-yet-agreed-to order — the one value the next
    // drag must not mistake for the database.
    uncommittedReorder.sessions = published;
    const link = () =>
      reorderChain.sessions
        .catch(() => {})
        .then(() => reorderSessionsCommand(ids))
        .then(() => {
          // The command committed exactly THIS slice, so the baseline advances by
          // exactly this slice. APPLIED, not copied out of the store: the store may
          // be holding a newer drag's uncommitted numbers for the ids this command
          // never named, and those are not truth whoever published them.
          committedReorder.sessions = appliedSessionOrder(
            committedReorder.sessions,
            ids,
          );
          if (uncommittedReorder.sessions === published) {
            uncommittedReorder.sessions = null;
          }
        })
        .catch((err) => {
          console.error("Failed to reorder sessions:", err);
          if (reorderEpoch.sessions !== epoch) return; // a newer drag owns the store
          // Restore, do NOT refetch: `setSessionRecency` replaces the recency map
          // too, so a refetch would be a WIDER mutation than the one being undone —
          // and the command is one transaction, so the committed order IS the state
          // to go back to. Resolved NOW, not captured at publish, so a DB-backed
          // write that landed while this command was in flight is part of what comes
          // back instead of being erased by it. Read BEFORE the marker moves, which
          // is what tells the resolver the store is not committed truth yet.
          const restore = committedSessionsOrder(get().sessionOrder);
          if (uncommittedReorder.sessions === published) {
            uncommittedReorder.sessions = null;
          }
          set({ sessionOrder: restore });
        });
    const done = link();
    reorderChain.sessions = done;
    return done;
  },

  reorderSpaces: (paths) => {
    if (paths.length === 0) return Promise.resolve();
    // Record the COMMITTED strip BEFORE the publish destroys the evidence — see
    // `committedReorder`, and the sessions half above for the whole argument.
    committedSpacesArray(get().spaces);
    reorderEpoch.spaces += 1;
    const epoch = reorderEpoch.spaces;
    // Optimistic, and the write is the ARRAY — for Spaces that IS the order (ADR
    // 0075; `views = spaces.map(spaceViewFor)` inherits it, so the tab strip and
    // the sidebar's group order cannot disagree). A path the store has no row for
    // is skipped (it cannot be rendered, so inserting it would put `undefined` in
    // the strip); a row the slice does not name goes to the BOTTOM (the approved
    // new-row rule, and the reason a tab opened mid-drag survives the write rather
    // than vanishing with it).
    let published: SpaceRow[] = [];
    set((state) => {
      published = appliedSpaceOrder(state.spaces, paths);
      return { spaces: published };
    });
    uncommittedReorder.spaces = published;
    const link = () =>
      reorderChain.spaces
        .catch(() => {})
        .then(() => reorderSpacesCommand(paths))
        .then(() => {
          // The sessions half's rule: the baseline advances by this slice, applied
          // to the committed strip rather than copied from a store that may be
          // showing a newer drag's uncommitted order.
          committedReorder.spaces = appliedSpaceOrder(
            committedReorder.spaces,
            paths,
          );
          if (uncommittedReorder.spaces === published) {
            uncommittedReorder.spaces = null;
          }
        })
        .catch((err) => {
          console.error("Failed to reorder spaces:", err);
          if (reorderEpoch.spaces !== epoch) return; // a newer drag owns the store
          // Restore, do NOT refetch: `setSpaces` is a BOOT action — it re-seeds
          // `committedTrusted` and, with nothing selected, runs `autoSelectActive`
          // and `openSession`, so a mid-error refetch could move the selected tab
          // and fire a transcript load. And the command is one transaction, so the
          // committed strip IS the state to go back to — resolved at commit, for the
          // sessions half's reason, and read before the marker moves.
          const restore = committedSpacesArray(get().spaces);
          if (uncommittedReorder.spaces === published) {
            uncommittedReorder.spaces = null;
          }
          set({ spaces: restore });
        });
    const done = link();
    reorderChain.spaces = done;
    return done;
  },
  mergeRefreshedSessionRows: (rows) =>
    set((state) => {
      // Live ids are SKIPPED: the store's map wins over the row, and a live
      // session's own frames are fresher than the read this merge came with
      // (#85).
      const liveIds = new Set(state.sessions.map((s) => s.sessionId));
      const known = new Set([
        ...state.historySessions.map((s) => s.sessionId),
        ...state.archivedSessions.map((s) => s.sessionId),
      ]);
      let contextUsage = state.contextUsage;
      let configOptions = state.configOptions;
      let changed = false;
      for (const row of rows) {
        if (liveIds.has(row.sessionId)) continue;
        // An id this store has never heard of gets no entry: the merge is a
        // REFRESH of known rows, not a list population (that is boot's job).
        if (!known.has(row.sessionId)) continue;
        if (row.contextUsage) {
          contextUsage = { ...contextUsage, [row.sessionId]: row.contextUsage };
          changed = true;
        }
        if (row.configOptions) {
          configOptions = {
            ...configOptions,
            [row.sessionId]: row.configOptions,
          };
          changed = true;
        }
      }

      // The TITLE pass (#143) — a SEPARATE rule from the map pass above, and it
      // deliberately does NOT inherit that pass's live-skip. A live Session's
      // title reaches the UI only through the `session-titled` push, which rides
      // a droppable frame; if it is missed, nothing else can ever deliver the
      // label short of a restart. So a refreshed row's non-empty title is
      // written into EVERY list that holds the id — live, history, archived —
      // mirroring `titleSession`'s renamed-same-array rule so a resumed-archived
      // (sticky) pair cannot disagree.
      //
      // Only a NON-EMPTY title ever writes: `list_sessions` answers `title:
      // NULL` for a row this store already labels, and overwriting with that
      // would trade a stale label for a lost one. An id in NO list is skipped
      // (populating lists is boot's job, not a merge's), and a list that holds
      // none of the titled ids keeps its SAME array.
      const titles = new Map<string, string>();
      for (const row of rows) {
        // `title` is `string | null | undefined` on the wire — accept only a
        // non-empty string, and let a later row for the same id win.
        if (typeof row.title === "string" && row.title !== "") {
          titles.set(row.sessionId, row.title);
        }
      }
      const retitled = (list: SessionInfo[]) => {
        if (!list.some((s) => titles.has(s.sessionId))) return list;
        return list.map((s) => {
          const title = titles.get(s.sessionId);
          return title === undefined ? s : { ...s, title };
        });
      };
      const sessions = retitled(state.sessions);
      const historySessions = retitled(state.historySessions);
      const archivedSessions = retitled(state.archivedSessions);
      const titleChanged =
        sessions !== state.sessions ||
        historySessions !== state.historySessions ||
        archivedSessions !== state.archivedSessions;

      if (!changed && !titleChanged) return state;
      return {
        ...(changed ? { contextUsage, configOptions } : {}),
        ...(titleChanged
          ? { sessions, historySessions, archivedSessions }
          : {}),
      };
    }),

  setHistorySessions: (rows) => set((state) => splitStoredRows(state.sessions, rows)),

  mergeArchivedRows: (rows) =>
    // The MID-RUN sibling of the setter above, and the ONLY one a running app may
    // call: the same snapshot, APPEND-ONLY on `archivedSessions`, so a sticky
    // live+archived entry survives. See `mergeArchivedRowLists` for why replacing the
    // list here silently un-archives on the next close.
    set((state) => mergeArchivedRowLists(state, state.sessions, rows)),

  setSessionRecency: (rows) => {
    // ONE payload, TWO readings: the recency a decision needs and the position
    // the one sequence needs. Both replaced wholesale (see the field docs).
    const sessionRecency = Object.fromEntries(
      rows.map((r) => [r.sessionId, r.lastActiveAt]),
    );
    // `sortOrder` is the `sessions.sort_order` column straight off `list_sessions`
    // (`ORDER BY sort_order`), so this map IS the database's manual order — the
    // baseline a later drag rolls back to (`committedReorder`), and the boot seed
    // every test's boot path runs.
    const sessionOrder = Object.fromEntries(
      rows.map((r) => [r.sessionId, r.sortOrder]),
    );
    committedReorder.sessions = sessionOrder;
    set({ sessionRecency, sessionOrder });
  },

  setTaskNumbers: (rows) => {
    // WHOLESALE replace, the same shape as `setSessionRecency` (see the field
    // doc): the read is a snapshot of every Session that has a live link NOW, so
    // a badge must not outlive the link that produced it. The row's TWO fields
    // are paired into one `TaskBadge` here — the only place the wire shape and the
    // view shape meet — so no call site can hold a number without its lane.
    const taskNumbers = Object.fromEntries(
      rows.map((r) => [r.sessionId, { number: r.taskNumber, stageSlug: r.stageSlug }]),
    );
    set({ taskNumbers });
  },

  refreshTaskNumbers: async () => {
    // The ticket is taken BEFORE the await: it records dispatch order, and
    // dispatch order is the only order that means anything here (see
    // `taskNumbersEpoch`).
    taskNumbersEpoch += 1;
    const ticket = taskNumbersEpoch;
    try {
      const rows = await taskNumbersCommand();
      // A newer refresh has been dispatched since: its snapshot describes a world
      // at least as new as this one, so THIS reply is the stale half and it is
      // dropped rather than allowed to replace the map.
      if (ticket !== taskNumbersEpoch) return;
      get().setTaskNumbers(rows);
    } catch (err) {
      // Logged, never rethrown — the caller's own work (boot, or a launch that has
      // genuinely succeeded) must not fail because a cosmetic map would not refresh.
      console.error("the task badge map did not refresh", err);
    }
  },

  archiveSession: async (sessionId) => {
    // No-op when the id is in NONE of the lists — a Session this app run has
    // never heard of gets no flag and no close. A LIVE id IS accepted (the
    // sidebar offers Archive on a live row too): the stored row is what
    // `historySessions` holds, but the live row is the same Session, and the
    // backend flag does not care which list the id came from. (Re-checked
    // inside `set` below as well — the entry may have been deleted or moved
    // mid-await, and a double click may have landed the move already.)
    const before = get();
    const entry =
      before.historySessions.find((s) => s.sessionId === sessionId) ??
      before.sessions.find((s) => s.sessionId === sessionId);
    if (!entry) return;
    // Captured BEFORE the `await`, deliberately: this is the question "was the
    // row I clicked on live at CLICK time?", and the sticky-live race below
    // turns on the answer. A resume that wins the mid-await race makes the id
    // live by the time the `set` runs, but the user clicked a STORED row — that
    // Session stays live and archived, and nobody asked to close it.
    const wasLive = before.sessions.some((s) => s.sessionId === sessionId);
    await setSessionArchivedCommand(sessionId, true);
    set((state) => {
      // Re-validate against the CURRENT state: a concurrent delete (or a
      // prior move of the same id) must leave no ghost row, and the
      // dedupe below keeps the id in `archivedSessions` exactly once.
      // Distinguish "gone" (in NEITHER list — deleted) from "live" (in
      // `sessions` — a resume landed mid-await and removed the id from
      // `historySessions`): the DB flag is now `true`, so a live id must
      // land in `archivedSessions` (the sticky semantics) — not no-op. The row
      // appended is `entry` — a snapshot taken at CLICK time, from whichever
      // list held the id then (the LIVE `SessionInfo`, or the click-time STORED
      // copy) — so its `.archived` is only how that row last came to be:
      // `false` on a fresh start, the STORED flag on a resume (the Rust
      // `ResumeCtx` carries it), the boot-time read on a stored row. It is in
      // general NOT a trustworthy copy of what this action just committed:
      // these lists are read by MEMBERSHIP, which is the source of truth, and
      // the `.archived` field on a moved row must not be read off them.
      const inHistory = state.historySessions.some(
        (s) => s.sessionId === sessionId,
      );
      const isLive = state.sessions.some(
        (s) => s.sessionId === sessionId,
      );
      if (!inHistory && !isLive) return state;
      return {
        // Only remove from `historySessions` when it is still there (a
        // resume already removed it — the "move" is then just "ensure it
        // is in `archivedSessions`").
        historySessions: inHistory
          ? state.historySessions.filter((s) => s.sessionId !== sessionId)
          : state.historySessions,
        // Append, preserving order (deduped — a concurrent move of the
        // same id already landed it here).
        archivedSessions: [
          ...state.archivedSessions.filter((s) => s.sessionId !== sessionId),
          entry,
        ],
      };
    });
    if (wasLive) {
      // Archive means "put this away", and a live Session is not away while its
      // Worker runs. The order is the whole design: the flag is committed and the
      // lists moved FIRST, so when `session-closed` lands, `handleSessionClosed`'s
      // sticky guard (it refuses to file a closing archived Session under
      // `historySessions`) is what lands the row in `archivedSessions` alone.
      // Close-first would race the async event against the store move and flicker
      // the row through the Space group.
      // Best-effort like `closeSpace`: a mid-await delete makes this
      // `UnknownSession`, and the DB flag has already done Archive's one durable
      // job — hiding it from the next boot — so a failure is logged, not thrown,
      // and the flag is NOT rolled back. A STALLED Session's close no-ops the same
      // way `stopSession`'s does — silently and successfully, no Worker and no
      // `session-closed` — so the flag lands while the row stays visible in its Space
      // group until the next boot.
      await closeSessionCommand(sessionId).catch((err) => {
        console.error(`failed to close the archived session ${sessionId}:`, err);
      });
    }
  },

  unarchiveSession: async (sessionId) => {
    // The mirror of `archiveSession`: no-op when the entry is not in the
    // archived list. (Re-checked inside `set` below as well — the entry
    // may have been deleted or moved mid-await, and a double click may
    // have landed the move already.)
    const entry = get().archivedSessions.find(
      (s) => s.sessionId === sessionId,
    );
    if (!entry) return;
    await setSessionArchivedCommand(sessionId, false);
    set((state) => {
      // Re-validate against the CURRENT state: a concurrent delete (or a
      // prior move of the same id) must leave no ghost row, and the
      // dedupe below keeps the id in `historySessions` exactly once.
      // Distinguish "gone" (in NEITHER list — deleted) from "live" (in
      // `sessions` — a resume landed mid-await): a live id must NOT be
      // appended to `historySessions` (it would be in BOTH lists at once
      // — a duplicate sidebar row) — `handleSessionClosed` lands it in
      // `historySessions` on close (and only when not archived, which it
      // no longer is).
      const inArchived = state.archivedSessions.some(
        (s) => s.sessionId === sessionId,
      );
      const isLive = state.sessions.some(
        (s) => s.sessionId === sessionId,
      );
      if (!inArchived && !isLive) return state;
      return {
        archivedSessions: state.archivedSessions.filter(
          (s) => s.sessionId !== sessionId,
        ),
        // Append, preserving order (deduped — a concurrent move of the
        // same id already landed it here). Skipped while live — see
        // above.
        historySessions: isLive
          ? state.historySessions
          : [
              ...state.historySessions.filter(
                (s) => s.sessionId !== sessionId,
              ),
              entry,
            ],
      };
    });
  },

  stopSession: async (sessionId) => {
    // The whole decision is a CLICK-time read of `inTurn` (see the
    // declaration): a render-time status would be a tick stale by the time the
    // button's handler runs, and the two commands are not interchangeable. A
    // non-live id — stored or archived — has no Worker to stop, so it gets
    // neither command.
    const state = get();
    if (!state.sessions.some((s) => s.sessionId === sessionId)) return;
    if (state.inTurn[sessionId]) {
      await cancelSessionCommand(sessionId);
      return;
    }
    // Unlike `archiveSession`'s best-effort close, these rejections PROPAGATE:
    // Stop has no durable effect behind it, so a Stop that reported success
    // while the Worker kept running would be a lie the row cannot correct.
    await closeSessionCommand(sessionId);
  },

  titleSession: (sessionId, title) =>
    set((state) => {
      // The id lives in ONE of the three lists — `sessions` for a live
      // session (the push is the title's ONLY source there: the boot
      // `list_sessions` fetch predates it), `historySessions` /
      // `archivedSessions` for a stored one (its row carries the title the
      // database already has, and a later write must not leave a stale copy
      // behind). A RESUMED archived session sits in TWO of them at once (the
      // sticky membership), so EVERY list that holds the id is rewritten —
      // its two copies may not disagree. A list without the id keeps its
      // SAME array (no re-render for its rows), and an id in NONE of them (a
      // session deleted while the title was in flight) is a no-op: no ghost
      // row is appended.
      const renamed = (rows: SessionInfo[]) =>
        rows.some((s) => s.sessionId === sessionId)
          ? rows.map((s) =>
              s.sessionId === sessionId ? { ...s, title } : s,
            )
          : rows;
      return {
        sessions: renamed(state.sessions),
        historySessions: renamed(state.historySessions),
        archivedSessions: renamed(state.archivedSessions),
      };
    }),

  openSession: (sessionId) => {
    // The opened session's space (matched by `cwd` — live, stored, OR
    // archived membership) becomes the selected one (the tab bar follows
    // the session); a session whose cwd is no Space (a legacy row) leaves
    // the selection alone.
    const state = get();
    const owner = state.spaces.find((s) => {
      const live = state.sessions.find((x) => x.sessionId === sessionId);
      const stored =
        state.historySessions.find((x) => x.sessionId === sessionId) ??
        state.archivedSessions.find((x) => x.sessionId === sessionId);
      return (live?.cwd ?? stored?.cwd) === s.path;
    });
    set({
      activeSessionId: sessionId,
      ...(owner ? { activeSpacePath: owner.path } : {}),
    });
    // ADR 0073's amendment (issue #155): this is a NAVIGATION, so it owns
    // releasing the transcripts of the sessions it left behind. It runs BEFORE
    // the loaded guard below on purpose — the sweep keeps `sessionId`, so the
    // guard's read of it is unaffected, and a navigation to an ALREADY-LOADED
    // session still leaves something else behind. Deliberately NOT here:
    // `setActiveSession` (a bare `set({ activeSessionId })` with no navigation
    // semantics — component tests call it directly, several times, into a file
    // that only sometimes mocks `loadHistory`) and `handleSessionClosed` (whose
    // allowed write-set subset is pinned by its own test).
    releaseUnseenTranscripts(sessionId);
    // A LIVE session's transcript is owned by its FRAMES, not by a history page.
    // Eviction never releases a live id (see `releaseUnseenTranscripts`), so
    // there is nothing here to reload — and writing a page over a streaming tail
    // would drop the partial message no row holds yet. This is byte-for-byte the
    // pre-existing behaviour for a live id (`addSession` seeds
    // `messages[id] = []`, so the old absence guard always returned here), now
    // spelled as a LIVENESS test instead of left to an array a navigation can
    // delete.
    if (state.sessions.some((s) => s.sessionId === sessionId)) return;
    // A LOADED test, not an absence test — and TWO signals, because one is not
    // enough. `messages[id]` is re-created by paths that survive an eviction and
    // none of them means "the transcript is here":
    //  - `handleSessionClosed` writes `finalizeSessionMessages(state.messages[id]
    //    ?? [])` → `[]`, and `[]` is TRUTHY, so an absence guard short-circuits on
    //    it forever: evict, let a late `session-closed` land, re-open, and the
    //    transcript is blank permanently;
    //  - `addUserMessage` spreads `state.messages[id] ?? []` and appends, so a
    //    message that lands on an evicted id gives it ONE row — a length test
    //    alone reads that as loaded and the session re-opens showing one message
    //    and none of its history.
    // `history[id]` is the signal that cannot lie, because eviction owns it:
    // `releaseUnseenTranscripts` deletes the window and its cursor TOGETHER (the
    // stale-cursor trap), and every path that genuinely LOADS a stored
    // transcript — `openSession`, `resumeSession` — writes both. So "loaded"
    // means the cursor is there AND rows are under it. A genuinely empty session
    // re-fetches once per navigation, which is the honest answer anyway (its rows
    // are in the database; the store just holds none of them).
    if (
      state.history[sessionId] !== undefined &&
      (state.messages[sessionId]?.length ?? 0) > 0
    ) {
      return; // already loaded
    }
    void (async () => {
      try {
        const page = await loadHistory(sessionId, { limit: INITIAL_HISTORY_PAGE });
        // The user may have switched away while the fetch was in flight.
        if (get().activeSessionId !== sessionId) return;
        // Seed the board FIRST, then write the transcript (ADR 0042 no-pop rule)
        if (
          Array.isArray(page.todos) &&
          page.todos.length > 0 &&
          !(sessionId in useInteractive.getState().todos)
        ) {
          useInteractive
            .getState()
            .applyTodoUpdate(sessionId, { todos: page.todos as ChecklistItem[] });
        }
        // Seed the disposition FIRST, then write the transcript (ADR 0042's no-pop
        // ordering, same as the `todos` block above). ADR 0108: the truncated-turn
        // footer reads `stopReasons`, which is an in-memory map with no `persist`
        // and a member of `SESSION_KEYED_FIELDS`, so a restart leaves it `{}` and
        // the line vanishes for every session — the row is the durable record and
        // this is the read that restores it.
        //
        // Seeded UNCONDITIONALLY when one is found — a DELIBERATE deviation from
        // the `todos` / `seedCostFromRow` rule above, which seeds only when no
        // entry exists so a live value is never clobbered. After a crash or a
        // restart the ROW is fresher than whatever the map survived with, so
        // overwriting is the right direction here; harmonising this back to
        // `!(sessionId in …)` restores the bug this exists to fix. And NEVER
        // writing `undefined`/`"end_turn"` for "no row": that would clobber the
        // value the "keeps the previous stop reason" pin protects and resurrect a
        // reason for a turn that never reported one.
        const disposition = dispositionFromRows(page.rows);
        if (disposition) {
          set((state) => ({
            stopReasons: { ...state.stopReasons, [sessionId]: disposition },
          }));
        }
        const messages = page.rows.flatMap(rowToMessages);
        const prevHist = get().history[sessionId];
        const prevGen = prevHist?.generation ?? 0;
        const prevEpoch = prevHist?.epoch ?? 0;
        set((state) => ({
          messages: { ...state.messages, [sessionId]: messages },
          history: {
            ...state.history,
            [sessionId]: {
              oldestRowId: page.rows[0]?.id ?? null,
              hasMore: page.hasMore,
              loadingMore: false,
              generation: prevGen + 1,
              epoch: prevEpoch,
            },
          },
        }));
      } catch (err) {
        console.error(`failed to load history for ${sessionId}`, err);
      }
    })();
  },

  deleteSession: async (sessionId) => {
    await deleteSessionCommand(sessionId);
    useInteractive.getState().applyTodoClear(sessionId);
    // A DELETE has no `onSessionClosed` to fan out through, so the queue is
    // dropped here: the Session is unreachable, its rows never render, `forget`
    // never runs, and without this its queued attachments' object URLs are held
    // by nothing but released by nothing for the process lifetime (ADR 0069).
    useQueuedPrompts.getState().clearSession(sessionId);
    set(
      clearSessionState(sessionId, {
        maps: [...SESSION_KEYED_FIELDS],
        rows: true,
        activeSessionId: true,
      }),
    );
  },

  resumeSession: async (sessionId) => {
    const state = get();
    // Search ALL THREE lists: an archived session must be resumable from
    // the Archived section (otherwise this throws `unknown session`).
    const session = [
      ...state.sessions,
      ...state.historySessions,
      ...state.archivedSessions,
    ].find((s) => s.sessionId === sessionId);
    if (!session) throw new Error(`unknown session: ${sessionId}`);
    const info = await resumeSessionCommand(sessionId, session.cwd);
    // STICKY: `archivedSessions` is deliberately NOT touched — a resumed
    // archived session stays in it while live (the Archived view filters
    // out live ids).
    set((st) => ({
      sessions: [
        ...st.sessions.filter((s) => s.sessionId !== sessionId),
        info,
      ],
      historySessions: st.historySessions.filter(
        (s) => s.sessionId !== sessionId,
      ),
      activeSessionId: st.activeSessionId ?? sessionId,
      // A successful resume clears the stalled state (the Supervisor
      // re-spawned the Worker — the banner hides; the `session-stalled`
      // bookkeeping is backend-side, this is the frontend's view).
      stalled: { ...st.stalled, [sessionId]: undefined },
      configOptions: info.configOptions
        ? { ...st.configOptions, [sessionId]: info.configOptions }
        : st.configOptions,
    }));
    // Seed the cost accumulator from the row (issue #105, Trap 3). The map lost
    // this session's entry when it closed (`dismissSession`), so without this
    // the next priced frame after a resume is THAT CALL's cost alone and the
    // figure the user saw before the reload silently drops. `seedCostFromRow`
    // writes the key DIRECTLY — never `applyCost`, which normalises AND SUMS and
    // would add a stored TOTAL to itself. Cross-store writes are already the
    // pattern here (`sessionLifecycle.ts` reaches `dismissSession` the same way).
    //
    // `!= null`, not a truthiness test: a stored `0` is a FIGURE (D5) and must
    // seed `$0.00`; only `null`/absent ("no call ever reported a cost") seeds
    // nothing — and seeding nothing matters, because an entry holding
    // `costUsd: null` is a live REPORT that `costUsdOf` treats as "render
    // nothing", which would suppress the row figure it just read.
    if (info.costUsd != null) {
      useInteractive.getState().seedCostFromRow(sessionId, info.costUsd);
    }
    // ACP `session/load` does not re-stream the transcript — reload it from
    // the persisted history so the pane shows the conversation on resume.
    void (async () => {
      try {
        // Invalidate in-flight older-page loads at the start of resume
        // without bumping `generation` (Virtuoso remount key).
        // Keep `loadingMore: true` while the resume reload is pending so
        // subsequent `loadOlderHistory` calls refuse to start.
        set((st) => {
          const prev = st.history[sessionId];
          const prevEpoch = prev?.epoch ?? 0;
          return {
            history: {
              ...st.history,
              [sessionId]: prev
                ? { ...prev, epoch: prevEpoch + 1, loadingMore: true }
                : {
                    oldestRowId: null,
                    hasMore: false,
                    loadingMore: true,
                    generation: 0,
                    epoch: 1,
                  },
            },
          };
        });
        // The reload is fire-and-forget (NOT awaited by the caller): a
        // `send()` on the resumed session adds the user message to
        // `messages[sessionId]` WHILE the reload is in flight. Applying the
        // reloaded rows verbatim would WIPE that message (the reload
        // predates its persistence — the user message is `record_message`d
        // by `send_prompt`, which runs after the reload starts). Merge
        // instead: the reloaded rows, then any messages added after the
        // reload started, appended after.
        const prior = get().messages[sessionId] ?? [];
        const page = await loadHistory(sessionId, { limit: INITIAL_HISTORY_PAGE });
        // The user may have switched away while the fetch was in flight.
        if (get().activeSessionId !== sessionId) {
          set((st) => {
            const entry = st.history[sessionId];
            if (!entry) return st;
            return {
              history: {
                ...st.history,
                [sessionId]: { ...entry, loadingMore: false },
              },
            };
          });
          return;
        }
        // Seed the disposition FIRST, then write the transcript — the same
        // ordering `openSession` uses, and the same deliberate deviation from the
        // `todos` / `seedCostFromRow` "only when absent" rule documented there:
        // the row is the record of what actually ended the newest turn, so after a
        // restart it overwrites a stale map entry, and a page with no disposition
        // writes NOTHING.
        const disposition = dispositionFromRows(page.rows);
        if (disposition) {
          set((state) => ({
            stopReasons: { ...state.stopReasons, [sessionId]: disposition },
          }));
        }
        const reloaded = page.rows.flatMap(rowToMessages);
        // WHAT ARRIVED WHILE WE WERE LOADING — selected by IDENTITY, never by
        // position (ADR 0050). `slice(prior.length)` assumed the array could
        // only grow across the await; a Retraction (ADR 0048) REMOVES a
        // message, which shifts every index left and silently dropped a prompt
        // the user sent in the window — and dropped the retry that reused a
        // retracted id, and anything prepended. Identity is `mergeDedupeKey` +
        // the message's own `at`, COUNTED: two identical messages in the same
        // millisecond are two messages, and the second is the new one. Where
        // identity cannot decide we KEEP the message — a duplicated bubble
        // beats a lost prompt. Three duplications are accepted, one per mutator
        // of the window: a live thought (its persisted key is `{stamp}:m1#1`, so
        // it can never match its own row), a pre-existing message the reducer
        // MUTATES in place (`applySessionUpdate`'s same-`messageId` append, or a
        // `tool_call_update` rewriting a card), and a `pending` tool call that
        // `handleSessionClosed`'s `finalizeSessionMessages` flips to `failed`
        // mid-window. `mergeDedupeKey` is content-inclusive — `|<text>` for
        // text, `|<title>|<status>` for a tool card — so a changed message is
        // simply no longer "in the snapshot"; all three replace the old rule's
        // silent truncation of the streamed tail.
        const current = get().messages[sessionId] ?? [];
        let added: Message[];
        if (current === prior) {
          // Nothing landed during the window — the overwhelmingly common case.
          // Every store write that adds or removes a message REPLACES the
          // array (the reducer's arms spread, `addUserMessage` spreads,
          // `finalizeSessionMessages` maps, and the batch reducer stores only
          // what the pure reducer returned — nothing pushes or pops in place),
          // so reference equality proves it. This fast path skips the identity
          // pass and its multiset counting over the LIVE snapshot, and that is
          // all it skips: `mergeDedupeKey`'s `user` case concatenates every
          // attachment's FULL base64 `data`, so keying the live snapshot of an
          // attachment-heavy session on every resume would allocate a copy of
          // every attachment to conclude that nothing changed. The RELOADED
          // side is untouched by this branch — the dedupe pass below still keys
          // every reloaded row, and `rowToMessages` has already hydrated each
          // persisted `user` row with its full base64 `data`, so an
          // attachment-heavy resume still allocates a copy of every attachment,
          // just from the other side: that O(n) allocation lives there, not
          // here.
          //
          // The premise is that no write mutates a transcript in place, so
          // `current === prior` proves nothing landed — which is exactly what
          // SILENCE takes, and why it is cheap rather than what it avoids. One
          // write shape breaks it: a `tool_call_update` whose content changes
          // nothing still returns a fresh array, so it re-keys the slow path.
          // Correct (the identity pass selects nothing) but not O(1).
          added = [];
        } else {
          const priorCount = new Map<string, number>();
          for (const m of prior) {
            const k = `${mergeDedupeKey(m)}|${m.at}`;
            priorCount.set(k, (priorCount.get(k) ?? 0) + 1);
          }
          const seenNow = new Map<string, number>();
          added = current.filter((m) => {
            const k = `${mergeDedupeKey(m)}|${m.at}`;
            const nth = (seenNow.get(k) ?? 0) + 1;
            seenNow.set(k, nth);
            return nth > (priorCount.get(k) ?? 0);
          });
        }
        // DEDUPE the merge: `send_prompt`'s `record_message` can commit
        // the new user message BEFORE the history query reads — then the
        // reloaded rows INCLUDE it while `added` still holds its local
        // copy, and appending verbatim would render the prompt TWICE
        // (attachments included). Drop an `added` message already present
        // in the reloaded rows on the SAME `mergeDedupeKey` the identity pass
        // above uses — so the match is id AND content together
        // (`tool-call|<id>|<title>|<status>`, `agent-text|<messageId>|<text>`),
        // and for a `user` message (NO id on either side) `user|<text>|<images>`
        // — but ONLY when the matching reloaded row is NEWER-OR-EQUAL by
        // timestamp. Content alone is ambiguous because user messages have
        // no stable id: the matching reloaded row is either the SAME
        // message committed after the local copy was created (committed-
        // before-read: the DB commit's `createdAt` >= the local `at` =
        // `Date.now()` at `addUserMessage` time → dedup, no duplicate)
        // or an OLDER re-sent prompt (the reloaded row predates the new
        // message's creation time → the new turn is NOT a duplicate and
        // must be kept). Equal timestamps dedup (the safe direction).
        const reloadedKeys = new Set<string>();
        const reloadedUserAt = new Map<string, number>();
        for (const m of reloaded) {
          const key = mergeDedupeKey(m);
          if (m.kind === "user") {
            // Several reloaded rows can share a content key (the prompt was
            // re-sent earlier): the LATEST one is the only one that could
            // be the just-committed message.
            reloadedUserAt.set(key, Math.max(reloadedUserAt.get(key) ?? 0, m.at));
          } else {
            reloadedKeys.add(key);
          }
        }
        const fresh = added.filter((m) => {
          const key = mergeDedupeKey(m);
          if (m.kind === "user") {
            const reloadedAt = reloadedUserAt.get(key);
            return reloadedAt === undefined || reloadedAt < m.at;
          }
          return !reloadedKeys.has(key);
        });
        if (
          Array.isArray(page.todos) &&
          page.todos.length > 0 &&
          !(sessionId in useInteractive.getState().todos)
        ) {
          useInteractive
            .getState()
            .applyTodoUpdate(sessionId, { todos: page.todos as ChecklistItem[] });
        }
        set((st) => {
          const prevHist = st.history[sessionId];
          const prevGen = prevHist?.generation ?? 0;
          const currentEpoch = prevHist?.epoch ?? 0;
          return {
            messages: { ...st.messages, [sessionId]: [...reloaded, ...fresh] },
            history: {
              ...st.history,
              [sessionId]: {
                oldestRowId: page.rows[0]?.id ?? null,
                hasMore: page.hasMore,
                loadingMore: false,
                generation: prevGen + 1,
                epoch: currentEpoch,
              },
            },
          };
        });
      } catch (err) {
        console.error(`failed to load history for ${sessionId}`, err);
        set((st) => {
          const entry = st.history[sessionId];
          if (!entry) return st;
          return {
            history: {
              ...st.history,
              [sessionId]: { ...entry, loadingMore: false },
            },
          };
        });
      }
    })();
    return info;
  },

  loadOlderHistory: async (sessionId: string) => {
    const sessionHistory = get().history[sessionId];
    if (
      !sessionHistory ||
      !sessionHistory.hasMore ||
      sessionHistory.loadingMore ||
      sessionHistory.oldestRowId === null
    ) {
      return;
    }
    const gen = sessionHistory.generation;
    const ep = sessionHistory.epoch;
    // The cursor THIS request is paginating from, captured for the commit check
    // below. `generation`/`epoch` catch a resume and a delete, but NOT a release:
    // `releaseUnseenTranscripts` deletes `history[sessionId]` outright, so a
    // re-opened window restarts its counters at the very values an in-flight
    // request captured, and its stale page then passes both guards. `beforeId` is
    // the one identity of the request that a release cannot reset, because the
    // released window's cursor is gone with it — a fresh tail window points at a
    // different oldest row, so the reply is refused on the DATA rather than on a
    // counter that has to outlive the window (adding a 13th session-keyed map for
    // that is forbidden by the `SESSION_KEYED_FIELDS` pin).
    const beforeId = sessionHistory.oldestRowId;
    set((state) => ({
      history: {
        ...state.history,
        [sessionId]: { ...state.history[sessionId]!, loadingMore: true },
      },
    }));
    try {
      const page = await loadHistory(sessionId, {
        limit: OLDER_HISTORY_PAGE,
        beforeId: sessionHistory.oldestRowId,
      });
      set((state) => {
        // Bail if session resumed (generation or epoch bumped) or deleted in the
        // interim, or if the window has since been RELEASED and re-opened (its
        // cursor no longer points at the row this page was requested before — see
        // `beforeId` above). Prepending into that window would splice rows from a
        // conversation the current window is not connected to, and would replace
        // the fresh cursor with the stale one.
        const current = state.history[sessionId];
        if (
          !current ||
          current.generation !== gen ||
          current.epoch !== ep ||
          current.oldestRowId !== beforeId
        ) {
          return state;
        }
        const currentMessages = state.messages[sessionId] ?? [];
        const prepended = page.rows.flatMap(rowToMessages);
        return {
          messages: {
            ...state.messages,
            [sessionId]: [...prepended, ...currentMessages],
          },
          history: {
            ...state.history,
            [sessionId]: {
              oldestRowId: page.rows[0]?.id ?? sessionHistory.oldestRowId,
              hasMore: page.hasMore,
              loadingMore: false,
              generation: gen,
              epoch: ep,
            },
          },
        };
      });
    } catch (err) {
      console.error(`failed to load older history for ${sessionId}`, err);
      set((state) => {
        const current = state.history[sessionId];
        if (
          !current ||
          current.generation !== gen ||
          current.epoch !== ep ||
          current.oldestRowId !== beforeId
        ) {
          return state;
        }
        return {
          history: {
            ...state.history,
            [sessionId]: { ...current, loadingMore: false },
          },
        };
      });
    }
  },

  addUserMessage: (sessionId, text, images) =>
    set((state) => ({
      messages: {
        ...state.messages,
        [sessionId]: [
          ...(state.messages[sessionId] ?? []),
          {
            kind: "user" as const,
            text,
            at: Date.now(),
            ...(images && images.length > 0 ? { images } : {}),
          },
        ],
      },
    })),

  beginTurn: (sessionId) => {
    set((state) => ({ inTurn: { ...state.inTurn, [sessionId]: true } }));
    // THE `ready` MARK'S OPTIMISTIC CLEAR: "the next turn on that Session clears it".
    //
    // The DURABLE clear is not here — it is Rust's. `send_prompt_with_images` zeroes
    // `sessions.ready` at turn start (Task 4), so by the time this line runs the
    // column that carries the claim is already `0` and the next board read will say
    // so. What is here is the RENDER half, and it exists because of one scheduling
    // fact: `useTaskBoardAutoRefresh` re-reads the board on the FALLING edge of the
    // in-turn COUNT and on the board-write tick — so a turn that runs without settling
    // a turn or running a board verb repaints nothing, and a bell left in the slot
    // would be worn for the whole of the turn that disproves it. (What the card WEARS
    // during that turn is the rollup's question, not this one's: `cardMarkOf` tests
    // `running` BEFORE `ready` — `sessionStatusRollup.ts` returns `running` and never
    // reaches the `ready` test — so a card whose rollup is running shows the dot, and
    // the stale bell shows again the moment the rollup stops being running, which is
    // exactly the "running but ready" pair the owner rejected.) This call bridges the
    // gap between the column being cleared and the board being read again.
    //
    // Why the mark is an explicit slot and not a derivation: `ready && !inTurn` makes
    // it vanish for the duration of a turn and REAPPEAR when the turn settles, which
    // is the opposite of the rule. Both directions are pinned — `the mark does NOT
    // come back when the turn settles` here and its board twin in
    // `TasksBoardReady.test.tsx`.
    //
    // Why a call into `useInteractive` from `sessions.ts` is not a new kind of edge:
    // this file already writes across it three times — `applyTodoUpdate` in
    // `openSession` and again in `resumeSession` to seed a reopened Session's board,
    // and `applyTodoClear` in `deleteSession` — and `tasks.ts` now makes a fourth
    // (`applyReadyMarks`, the board feed). All of them go through the OTHER store's
    // ACTION rather than poking its map, which is why `clearReady` exists as an
    // action on `useInteractive` instead of a `setState` from here.
    useInteractive.getState().clearReady(sessionId);
  },

  // A Client-authored line, appended through the SAME reducer the harness's own
  // frames go through — see the interface doc for why the `messageId` has to be
  // unique per call. Deliberately NOT a `user` message: a **Composer command**
  // is consumed, it is neither a prompt nor a row the Agent will ever see.
  addSystemLine: (sessionId, text) =>
    get().applySessionUpdate(sessionId, {
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text },
      messageId: clientSystemMessageId(),
    }),

  applySessionUpdate: (sessionId, update) =>
    set((state) => {
      const messages = applySessionUpdate(
        state.messages[sessionId] ?? [],
        update,
        Date.now(),
      );

      let configOptions = state.configOptions;
      if (update.sessionUpdate === "config_option_update") {
        configOptions = { ...state.configOptions, [sessionId]: update.configOptions };
      }

      let contextUsage = state.contextUsage;
      if (update.sessionUpdate === "context_usage_update") {
        contextUsage = {
          ...state.contextUsage,
          [sessionId]: { used: update.usedTokens, window: update.windowTokens },
        };
      }

      // The compaction STATE frame (ADR 0045): the reason while one runs,
      // `undefined` when it ends. `undefined` under a spread rather than
      // `delete` — the store's convention for a cleared per-session flag
      // (see `stalled`), and cheap: the key keeps its slot.
      let compacting = state.compacting;
      if (update.sessionUpdate === "compaction_update") {
        // The stall guard (see `isStaleCompactionStart`): a frame that was in
        // flight when the Worker crashed must not undo the clear `markStalled`
        // already made.
        if (!isStaleCompactionStart(update, state.stalled[sessionId] !== undefined)) {
          compacting = {
            ...state.compacting,
            [sessionId]: update.active ? update.reason : undefined,
          };
        }
      }

      return {
        messages: {
          ...state.messages,
          [sessionId]: messages,
        },
        configOptions,
        contextUsage,
        compacting,
      };
    }),

  // Batch form of `applySessionUpdate`: applies a frame's worth of updates in
  // ONE `setState` (one React render per frame, not one per event — see
  // `createBatchedSessionUpdate`). Grouped per session in arrival order; the
  // pure reducer returns the SAME reference for no-op updates, so a batch that
  // changes nothing returns the same state object and notifies nobody.
  applySessionUpdates: (updates) =>
    set((state) => {
      if (updates.length === 0) return state;
      const now = Date.now();

      const order: string[] = [];
      const bySession = new Map<string, AcpSessionUpdate[]>();
      for (const { sessionId, update } of updates) {
        const list = bySession.get(sessionId);
        if (list) {
          list.push(update);
        } else {
          bySession.set(sessionId, [update]);
          order.push(sessionId);
        }
      }

      let messages = state.messages;
      let messagesChanged = false;
      let configOptions = state.configOptions;
      let configChanged = false;
      let contextUsage = state.contextUsage;
      let contextChanged = false;
      let compacting = state.compacting;
      let compactingChanged = false;
      for (const sessionId of order) {
        const sessionUpdates = bySession.get(sessionId)!;
        const prevMessages = messages[sessionId] ?? [];
        const nextMessages = applySessionUpdateBatch(prevMessages, sessionUpdates, now);
        if (nextMessages !== prevMessages) {
          if (!messagesChanged) messages = { ...messages };
          messages[sessionId] = nextMessages;
          messagesChanged = true;
        }
        for (const update of sessionUpdates) {
          if (update.sessionUpdate === "config_option_update") {
            configOptions = { ...configOptions, [sessionId]: update.configOptions };
            configChanged = true;
          }
          // Last-wins within the batch: a later frame in the same batch
          // replaces the earlier one (the compaction re-estimate lands
          // after the pre-compaction `Usage` frames).
          if (update.sessionUpdate === "context_usage_update") {
            contextUsage = {
              ...contextUsage,
              [sessionId]: { used: update.usedTokens, window: update.windowTokens },
            };
            contextChanged = true;
          }
          // The compaction STATE frame. It carries NO message content, so the
          // pure reducer below reports no change for it — without this own
          // sentinel the early `return state` at the bottom of this reducer
          // would silently DISCARD the frame and the indicator would never
          // appear. Last-wins within the batch, which is what makes a
          // `Skipped` compaction's two frames (active, then inactive — they
          // can coalesce into ONE rAF batch) end cleared rather than stuck on.
          // An ACTIVE frame for a session that is already STALLED is dropped —
          // see `isStaleCompactionStart`.
          if (
            update.sessionUpdate === "compaction_update" &&
            !isStaleCompactionStart(update, state.stalled[sessionId] !== undefined)
          ) {
            compacting = {
              ...compacting,
              [sessionId]: update.active ? update.reason : undefined,
            };
            compactingChanged = true;
          }
        }
      }

      if (
        !messagesChanged &&
        !configChanged &&
        !contextChanged &&
        !compactingChanged
      )
        return state;
      return {
        ...state,
        ...(messagesChanged ? { messages } : {}),
        ...(configChanged ? { configOptions } : {}),
        ...(contextChanged ? { contextUsage } : {}),
        ...(compactingChanged ? { compacting } : {}),
      };
    }),

  handleSessionClosed: (sessionId, reason, closedCostUsd) => {
    const closedInfo = useSessions
      .getState()
      .sessions.find((s) => s.sessionId === sessionId);
    // The run's figure, carried onto the object this reducer files (the caller
    // read it before dismissing `useInteractive.cost` — see the action's doc).
    //
    // A COPY, and only when there IS a figure: `closedInfo` is the live row
    // object, so mutating it in place would write money into `state.sessions` —
    // a list that is about to stop holding it — while an unconditional
    // `{ ...closedInfo, costUsd: closedCostUsd }` would introduce a `costUsd` key
    // for every session with no figure: the spread's value would be
    // `closedCostUsd ?? closedInfo.costUsd`, i.e. `undefined` for a row that
    // never had one, and a key holding `undefined` is a shape NOTHING else in
    // this pipeline carries — the wire spells a `None` column as `"costUsd":
    // null` (`Option<f64>` + `#[serde(default)]`, no `skip_serializing_if`, so
    // it serialises the null), and `makeSessionRow`-style wire-shape
    // expectations model the row with `null` or no key at all, never `undefined`.
    //
    // So an ABSENT run figure files the row exactly as it stands — which is the
    // `??` the carry needs, expressed as a guard rather than as a spread value so
    // the key stays absent: an absent figure must not WIPE a resume-time figure
    // the row already carries (`resumeSession` seeds `useInteractive.cost` from
    // precisely that value, so on a resume-then-close-with-no-new-frames path the
    // row is the surviving copy of it). The `== null` (not `=== undefined`) also
    // rejects a `null` a non-typed caller could hand over — `null` there means
    // "frames arrived, none carried a figure", which is not money to file.
    const filedInfo =
      closedInfo === undefined || closedCostUsd == null
        ? closedInfo
        : { ...closedInfo, costUsd: closedCostUsd };
    set((state) => {
      // The archived branch (sticky, ADR 0016) holds the id ONLY in
      // `archivedSessions` — the row is never moved on a close, so without this
      // it keeps the boot-time `costUsd` while the run's figure dies with the
      // dismissed map. Same staleness as the history branch, hence the same
      // carry, and the same "no figure ⇒ no copy" rule (the untouched list keeps
      // its reference, which is what the passthrough below already means).
      const archivedIndex = state.archivedSessions.findIndex(
        (s) => s.sessionId === sessionId,
      );
      const isArchived = archivedIndex >= 0;
      const archivedSessions =
        isArchived && closedCostUsd != null
          ? state.archivedSessions.map((s, i) =>
              i === archivedIndex ? { ...s, costUsd: closedCostUsd } : s,
            )
          : state.archivedSessions;
      return {
        // The write-set contract: the helper clears ONLY the live-transcript
        // flags (`inTurn`, `stalled`, `compacting`) named in `maps`. The
        // deliberate "pause, not discard" retained set (finalize-merged
        // `messages`, merge-kept `closeReasons`, kept `configOptions` /
        // `contextUsage`, the row lists + `activeSessionId`) is re-stated
        // AFTER the spread — its keys are disjoint from the helper's output,
        // so the spread is safe — and its writes below land in the same `set`
        // (a close is ONE state write, as today).
        ...clearSessionState(sessionId, {
          maps: ["inTurn", "stalled", "compacting"],
          rows: false,
          activeSessionId: false,
        })(state),
        sessions: state.sessions.filter((s) => s.sessionId !== sessionId),
        // The session remains in the database: it moves to the history
        // list — UNLESS it is archived (sticky, ADR 0016): a closing
        // archived session stays ONLY in `archivedSessions`.
        historySessions:
          filedInfo && !isArchived
            ? [
                ...state.historySessions.filter(
                  (s) => s.sessionId !== sessionId,
                ),
                filedInfo,
              ]
            : state.historySessions,
        // A closing archived session keeps its sticky membership; only its
        // figure is refreshed (see the note above).
        archivedSessions,
        // A close is a PAUSE, not a discard: the conversation moves to the
        // history list but STAYS the displayed one, so `ChatStream` keeps
        // rendering that Session's transcript and composer. There is NO banner
        // component for a stored Session — the only banner `ChatStream` mounts
        // is `SessionStalledBanner` (a dead Worker), and the `isHistoryOnly`
        // derivation that once gated one here "had no consumer left in this
        // component". So a closing Session leaves the transcript on screen in its
        // stored state and the first send resumes it; the `No active session`
        // empty belongs to a DIFFERENT state (nothing active at all), and is not
        // what a close lands on. (Origination: the Task 6 `Pause` behavior.)
        activeSessionId: state.activeSessionId,
        // Merge-only: a close reason outlives its event (never delete keys).
        closeReasons: { ...state.closeReasons, [sessionId]: reason },
        // The config options + context usage STAY (a pause, not a
        // discard): the last known values populate the stored session's
        // bottom bar, and since #154 the selectors are ENABLED there —
        // `set_config_option` persists without a Worker — while a resume's
        // `config_option_update` / `context_usage_update` frames refresh
        // them. (The row's own `configOptions` / `contextUsage` — the Rust
        // `list_sessions` shape, persisted on every frame — is the
        // fallback when the store's map has no entry: a session never
        // live in this app session.)
        messages: {
          ...state.messages,
          [sessionId]: finalizeSessionMessages(state.messages[sessionId] ?? []),
        },
        // `inTurn` (the turn is over), `stalled` (a close supersedes the crash
        // — the banner would otherwise linger on the paused transcript) and
        // `compacting` (a close ends the Worker, so the closing
        // `compaction_update` may never arrive and a lingering entry would pin
        // `composerLocked` on a session that can no longer compact) are cleared
        // by the contract spread ABOVE — key deletes, not `false`/`undefined`
        // writes, so no dead `Object.keys` entry survives. (`contextUsage`
        // deliberately SURVIVES the close — a pause, not a discard, pinned by
        // its own test; this flag is not state the bottom bar reads.)
      };
    });
  },

  turnCompleted: (sessionId, stopReason) =>
    set((state) => ({
      inTurn: { ...state.inTurn, [sessionId]: false },
      stopReasons: { ...state.stopReasons, [sessionId]: stopReason },
    })),
}));
