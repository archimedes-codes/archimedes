import type { SessionInfo } from "./tauri";

/**
 * The sidebar's two **stored** row lists, computed from a `list_sessions` snapshot.
 *
 * Both readings of a snapshot live here because they must agree about ONE thing —
 * which ids are LIVE — and they used to be the same eleven lines spelled twice, once
 * for boot and once (by a later caller) for mid-run. They are NOT the same question,
 * and the difference is the sticky pair:
 *
 *  - {@link splitStoredRows} is the BOOT split. Nothing is live yet at boot except
 *    what the caller says is, so a live id belongs in NEITHER list.
 *  - {@link mergeArchivedRowLists} is the MID-RUN merge. Mid-run, an id the store has
 *    already filed as archived must STAY filed whatever the snapshot's live-id
 *    arithmetic says, because the store's membership is what the rest of the store
 *    reads (see the doc on that function).
 *
 * Both take `liveSessions` as the LIVE list itself and not a `Set` of ids, so a caller
 * cannot hand over a set derived from something else — the derivation is the part that
 * must not drift from `state.sessions`. And the sticky live+archived invariant the merge
 * preserves is OWNED and pinned outside this module, at `src/store/sessions.test.ts`'s
 * `resumeSession finds an archived session and keeps it sticky (in BOTH live and
 * archived)` case — this file keeps the merge from erasing that entry, that test keeps
 * `resumeSession` creating it.
 */

/** The two stored lists, in the shape the store holds them in. */
export interface StoredSessionRows {
  historySessions: SessionInfo[];
  archivedSessions: SessionInfo[];
}

/** The **boot** split: the snapshot partitioned by the `archived` flag, with every
 *  live id dropped from BOTH lists (a live row renders from `sessions`, and a row in
 *  two lists at once is a duplicate sidebar row).
 *
 *  This is the operation `sessions.ts`'s `setHistorySessions` doc forbids re-running
 *  mid-run, and the reason it forbids it is the live-id filter on the ARCHIVED arm: a
 *  resumed archived Session is deliberately kept in `archivedSessions` WHILE it is
 *  live (CONTEXT.md "Archived session"; `archivedInSpace` filters live ids at render
 *  time so it shows once, in its Space group), and this filter erases that entry. */
export function splitStoredRows(
  liveSessions: readonly SessionInfo[],
  rows: readonly SessionInfo[],
): StoredSessionRows {
  const liveIds = new Set(liveSessions.map((s) => s.sessionId));
  return {
    historySessions: rows.filter(
      (r) => !r.archived && !liveIds.has(r.sessionId),
    ),
    archivedSessions: rows.filter(
      (r) => r.archived && !liveIds.has(r.sessionId),
    ),
  };
}

/** The **mid-run** merge: the same snapshot, APPEND-ONLY on `archivedSessions`.
 *
 *  APPEND-ONLY is the whole safety property, and it is a stronger guarantee than any
 *  refinement of the live-id filter could give: an id the store already holds in
 *  `archivedSessions` is never removed by this function, so nothing downstream can
 *  learn the erased version of the row. Erasure is not cosmetic — three readers key off
 *  that list's membership: `handleSessionClosed`'s sticky guard (an id it does not find
 *  is filed into `historySessions`, which silently un-archives a Session the database
 *  flags), `unarchiveSession` (which no-ops on an absent entry, so the flag and the
 *  lists then disagree permanently), and `archivedInSpace` (the section's rows).
 *
 *  `historySessions` keeps the boot arm UNCHANGED — replacing it is correct, because a
 *  stored row the snapshot does not name is a row the database says is gone, and a live
 *  id is never in this list anyway (`resumeSession` removes it).
 *
 *  The archived arm deliberately does NOT re-apply the live-id filter. `archivedSessions`
 *  is read by MEMBERSHIP, and a row the database flags is archived whether or not a
 *  Worker is still running against it — that is the sticky state `archiveSession`
 *  produces locally. Dropping a flag the database set is the failure direction this
 *  merge must not have.
 *
 *  THE COST, stated because it is real: a row UNARCHIVED in another window (or by a
 *  second surface this store has not been told about) survives here until the next boot,
 *  because append-only cannot remove it. That is the cheaper of the two errors — a stale
 *  Archived row until restart, against a silently un-archived Session whose flag and
 *  lists never agree again. */
export function mergeArchivedRowLists(
  current: StoredSessionRows,
  liveSessions: readonly SessionInfo[],
  rows: readonly SessionInfo[],
): StoredSessionRows {
  // One live-id derivation, shared with the boot split, so the two cannot disagree
  // about which ids are live.
  const { historySessions } = splitStoredRows(liveSessions, rows);
  const held = new Set(current.archivedSessions.map((s) => s.sessionId));
  // Grow `held` AS the rows arrive, so the dedupe covers a repeat INSIDE the snapshot
  // and not only a repeat of something the store already holds — a `filter` over a set
  // built once here cannot see the second copy of a fresh id and appends both.
  const arriving: SessionInfo[] = [];
  for (const r of rows) {
    if (!r.archived || held.has(r.sessionId)) continue;
    held.add(r.sessionId);
    arriving.push(r);
  }
  return {
    historySessions,
    // Append, preserving the store's order — the same rule `archiveSession` follows
    // when it files a row locally, and deduped by `held` so a row the snapshot repeats
    // cannot appear twice.
    archivedSessions: [...current.archivedSessions, ...arriving],
  };
}
