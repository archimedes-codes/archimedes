//! The DIRTY SET and the PARK: the two tables total sync's push queue and its
//! hold-for-later shelf, the verbs that drain the queue, and the row-id helpers the
//! nine local writers call after every write.
//!
//! WHY THREE VERBS AND NOT ONE "SYNC THE DIRTY ROWS". `lever_dirty` is a durable
//! queue whose DRAINER lives one layer up, in the sync engine: this sibling owns the
//! two ends of that queue — a local write marks, a landed push clears — and nothing
//! in between, because the middle is the engine's. It seals, batches and pushes, and
//! it is the only party that knows whether a push landed.
//!
//! ⚠ `kind` IS `serde_json::to_string(&kind)`'s EXACT OUTPUT and the read is
//! `serde_json::from_str::<RecordKind>`. [`crate::lever::schema::RecordKind`]'s wire
//! form is serde's `#[serde(rename_all = "snake_case")]`: `session`, `message`,
//! `native_message`, `task`, `task_artifact`, `stage`. `ids::kind_as_str` and
//! `kind_from_str` are PRIVATE and are deliberately NOT reached for. A hand-written
//! `"native-message"` or `"nativeMessage"` stores perfectly well and fails to read
//! back — in a durable queue that is a row that never drains — so
//! [`RecordKindError::Unparseable`] is a LOUD refusal and never a lenient fallback.
//!
//! ⚠ THE PANIC-ON-POISON RULE HERE IS THIS UNIT'S OWN: every
//! `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
//! `rusqlite::Connection`, so these sites panic rather than recover (AGENTS.md —
//! recover when the lock guards independent per-key state, panic when it guards ONE
//! shared resource; the in-repo worked example is `messages.rs`'s
//! `record_messages_batch`).

use rusqlite::{params, OptionalExtension};

use archimedes_codes_harness::clock::now_ms;
use archimedes_codes_harness::debuglog;

use crate::lever::schema::RecordKind;

use super::{BoardError, Db, DbError};

/// The `lever_dirty` lazy-column migrations (`deleted`, then `revision`).
///
/// WHY THIS LIVES HERE AND NOT IN `storage/db/mod.rs`'s `gate(...)`: `lever_dirty`
/// arrives WHOLE from `SCHEMA`'s `CREATE TABLE IF NOT EXISTS`, so a `gate` call in
/// `mod.rs` would violate both `tests/lever_dirty.rs`'s zero-`gate` pin and
/// `tests/open.rs`'s 25-entry `GATED` table — and `gate` is a COLUMN factory for a
/// table an existing database already holds, which is exactly what these columns are.
/// The migration therefore lives beside the table's own verbs, in the same shape
/// [`super::workflow_v2::init_schema`]'s lazy-column guards use: probe
/// `pragma_table_info`, and `ALTER TABLE ... ADD COLUMN` only when the column is
/// absent. `CREATE TABLE IF NOT EXISTS` in `SCHEMA` already carries the columns for
/// a fresh database; these probes are the upgrade path for one that predates them.
/// Existing rows receive `deleted = 0` and `revision = 0`: the former preserves the
/// old live-marker meaning, and the latter is the exact version those rows can be
/// acknowledged with. Every later local write or delete increments the revision.
pub(super) fn init_schema(conn: &rusqlite::Connection) -> Result<(), DbError> {
    super::space_sync::init_schema(conn)?;
    for (table, column, declaration) in [
        ("lever_dirty", "deleted", "INTEGER NOT NULL DEFAULT 0"),
        ("lever_dirty", "revision", "INTEGER NOT NULL DEFAULT 0"),
        ("lever_dirty", "space_path", "TEXT"),
        ("lever_parked", "space_sync_key", "TEXT"),
    ] {
        let present: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
            params![table, column],
            |row| row.get(0),
        )?;
        if present == 0 {
            conn.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN {column} {declaration}"
            ))?;
        }
    }
    // Existing rows keep revision 0, which is a valid exact version. Every local
    // write or delete below increments it, so an acknowledgement captured before
    // that write cannot clear the newer marker.
    Ok(())
}

/// One dirty row, as the engine reads it: the record id and the kind that says
/// which of the six corpus tables to look it up in.
pub type LeverRow = (String, RecordKind);

/// One dirty row, as the engine reads it for the PUSH: the record id, the kind, and
/// whether the row is a TOMBSTONE (the local row was deleted) rather than a live
/// edit.
///
/// WHY A STRUCT AND NOT A THIRD TUPLE ELEMENT: ` LeverRow`'s two-element shape is
/// pinned by every existing `take_dirty` caller and test, and a third element would
/// silently re-shape all of them. `LeverDirtyEntry` is the engine's new read shape;
/// [`Db::take_dirty`] keeps delegating to [`Db::take_dirty_entries`] and projecting
/// the first two fields, so the existing callers stay green.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeverDirtyEntry {
    /// The record id, as ADR 0147 §2 spells it.
    pub record_id: String,
    /// Which of the corpus tables the row belongs to.
    pub kind: RecordKind,
    /// `true` when the local row was DELETED: the engine pushes an ADR 0150
    /// tombstone under this id instead of sealing the (now absent) row.
    pub deleted: bool,
    /// The queue version captured when this entry was read. Every local write or
    /// delete increments it; acknowledging an older version cannot clear a newer
    /// marker. Rows from before this column existed start at revision 0.
    pub revision: i64,
    /// The local parent Space path, when the writer knew it. Workflow rows and
    /// artifacts do not carry that path in their record id, so deletes need this
    /// metadata to produce a portable tombstone after the row is gone.
    pub space_path: Option<String>,
}

/// What went wrong reading a [`RecordKind`] back off a row this unit wrote.
#[derive(Debug, thiserror::Error)]
pub enum RecordKindError {
    /// The cell held no kind at all — a NULL, or a value SQLite stored under
    /// another type.
    #[error("a lever queue row carried no kind (the column held NULL)")]
    Missing,
    /// The cell held text that is not one of the six wire spellings. Carries the
    /// cell as it stands, because the spelling IS the diagnosis.
    #[error(
        "a lever queue row carried the kind {0:?}, which is not one of the six wire spellings \
         (session, message, native_message, task, task_artifact, stage)"
    )]
    Unparseable(String),
    /// A [`RecordKind`] would not SERIALISE. Unreachable for the six variants — the
    /// enum has no `skip` and no untagged arm — and carried rather than `unwrap`ped,
    /// because a panic on a user-reachable write path is the shape this repo refuses.
    #[error("the record kind {0:?} would not serialise into the queue's `kind` column")]
    Unspellable(RecordKind),
}

/// A local write's sync MARKER — and it is NOT a cache.
///
/// WHAT IT CARRIES AND WHY. `record` is the record id the dirty set stores, built by
/// one of this file's `*_record_id` helpers so the marker and the sealed record can
/// never disagree about what the row is called. `kind` says which of the six tables
/// the row belongs to. `sealed` is the record's payload as base64, and it is EMPTY
/// for the ordinary case: a marker that can be built has a record id, and the
/// engine seals the row when it pushes it. `sealed` exists for the one arm where it
/// cannot — a record id over lever's 256-byte bound, which is ordinary data at these
/// sizes because `space_path` is an absolute path. Such a row cannot be pushed (the
/// id is the AAD's second half, so nothing can seal under an id too long to be one)
/// and cannot be marked either (the marker would name a record nothing can build),
/// so the writer parks the SEALED blob and logs, and the row is a row a human can
/// see instead of an edit that vanished.
#[derive(Debug, Clone)]
pub struct LeverMarker<'a> {
    /// The record id, as ADR 0147 §2 spells it.
    pub record: &'a str,
    /// Which of the six corpus tables the row belongs to.
    pub kind: RecordKind,
    /// The sealed blob as base64, for the unmarkable arm only.
    pub sealed: &'a str,
    /// Why the blob is parked, for the log line.
    pub reason: &'a str,
    /// The local parent Space path, when the writer knew it.
    pub space_path: Option<&'a str>,
}

impl<'a> LeverMarker<'a> {
    /// A marker for an ordinary local write: the row HAS an identity, the engine
    /// seals it when it pushes.
    pub fn of(record: &'a str, kind: RecordKind) -> Self {
        Self {
            record,
            kind,
            sealed: "",
            reason: "",
            space_path: None,
        }
    }

    /// A marker for a row whose id could not be built. `record` is the empty string
    /// here — there is no id to mark — and `sealed` is the payload the writer
    /// already has in hand, which is the ONLY reason the park is reachable at all.
    pub fn parked(record: &'a str, kind: RecordKind, sealed: &'a str, reason: &'a str) -> Self {
        Self {
            record,
            kind,
            sealed,
            reason,
            space_path: None,
        }
    }

    /// A marker with the local parent Space path. This is needed for rows whose
    /// record id does not itself contain a Space scope, notably workflow rows and
    /// task artifacts.
    pub fn in_space(record: &'a str, kind: RecordKind, space_path: &'a str) -> Self {
        Self {
            space_path: Some(space_path),
            ..Self::of(record, kind)
        }
    }
}

impl Db {
    // ── the queue's two ends ────────────────────────────────────────────────────

    /// Mark one local write dirty: the sync engine pushes this row on its next
    /// cycle.
    ///
    /// ⚠ A LOCAL WRITE AND ITS MARK ARE ONE FACT, and that is why this verb takes a
    /// marker rather than a bare id: the marker is what the writer knows at the
    /// moment it knows, and a caller that had to re-derive it would be a second
    /// spelling of the record-id convention one layer away from the row.
    ///
    /// ⚠ THE MARKER CARRIES A SEALED BLOB IT ALMOST NEVER USES, and the arm it exists
    /// for is worth stating because it looks like dead weight: a record id over
    /// lever's 256-byte bound cannot be built (`space_path` is an absolute path, so a
    /// deep one plus a `tsk_<uuid>` id is ordinary data), and a row with no id cannot be
    /// marked at all. Such a row is PARKED with its blob rather than dropped — the blob
    /// is the only thing that survives, and `lever_parked`'s key is a record id, so two
    /// unaddressable rows UPSERT onto the one empty-keyed row and the second replaces
    /// the first. That limit is stated at the park arm rather than discovered.
    pub fn mark_dirty(&self, marker: &LeverMarker<'_>) -> Result<(), BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        self.mark_dirty_locked(&guard, marker)
    }

    /// Mark MANY local writes dirty, ONE ROW PER MARKER.
    ///
    /// THE SHAPE THE TWO BULK WRITERS NEED: `board.rs`'s `reorder_tasks` renames
    /// positions for every id it is handed inside one `tx`, and
    /// `stages.rs`'s `delete_stage` rewrites `stage_slug` for every card in a column
    /// being deleted. Marking one row per STATEMENT would be N locks and N commits
    /// against a verb whose own contract is atomicity, and a half-marked reorder is the
    /// failure this shape exists to refuse.
    ///
    /// ⚠ THERE IS NO `&self` BULK VERB AND THAT IS A LOCKING FACT, not an omission: the
    /// connection mutex is NOT reentrant, so a bulk verb that took `self.conn` and then
    /// called a writer's own `mark_dirty` would DEADLOCK rather than double-write. Every
    /// bulk writer in this tree is already inside a `Transaction`, so the one entry point
    /// is [`Self::mark_dirty_many_on`] and the caller's transaction is the one that
    /// commits — which is also what makes "the rows landed and the markers did not" a
    /// state neither of them can leave behind.
    pub fn mark_dirty_many_on(
        tx: &rusqlite::Transaction<'_>,
        markers: &[LeverMarker<'_>],
    ) -> Result<(), BoardError> {
        for marker in markers {
            Self::mark_dirty_in(tx, marker)?;
        }
        Ok(())
    }

    /// The next page of locally-dirty rows, OLDEST MARK FIRST.
    ///
    /// ⚠ THE ORDER IS `marked_at ASC, record_id ASC` AND BOTH TERMS ARE
    /// LOAD-BEARING. With no order at all, a row marked at position N is never
    /// taken, because 1..N-1 refill under churn and the queue starves — which is
    /// what `marked_at` exists to prevent. The `record_id` tie-break makes the order
    /// TOTAL: a burst inside one millisecond (a board reorder, a transcript flush)
    /// stamps many rows the same value, and without a tie-break SQLite is free to
    /// return them in any order it likes, so one row could sit at the head of every
    /// page while the rest waited.
    ///
    /// THE READ IS POSITIONAL — `record_id`, `kind`, `marked_at`, in that SELECT
    /// order — because that is this unit's house pattern (every corpus read-all in
    /// it indexes cells by a name list's position). `kind` is read through
    /// [`serde_json::from_str`] and a cell that does not parse is
    /// [`RecordKindError::Unparseable`], never a default: defaulting a kind would
    /// write the row into the WRONG table.
    ///
    /// `marked_at` IS SELECTED AND NOT RETURNED, and that is not an oversight — its
    /// only job is the ORDER BY, and this verb's ORDER BY IS the contract, so a
    /// caller re-sorting what it was handed would be a second party deciding the
    /// order of the queue.
    ///
    /// ⚠ THE ROWS ARE NOT CLEARED HERE. Taking a page is a PEEK and not a POP: the
    /// push that consumes them is the thing that knows whether they landed, so
    /// [`Self::clear_dirty`] runs after the push and never inside this verb. A crash
    /// between the two costs one redundant re-push, and `record_id` IS lever's
    /// primary key, so a re-push replaces the record rather than duplicating it.
    pub fn take_dirty(&self, limit: i64) -> Result<Vec<LeverRow>, DbError> {
        let entries = self.take_dirty_entries(limit)?;
        Ok(entries
            .into_iter()
            .map(|entry| (entry.record_id, entry.kind))
            .collect())
    }

    /// The next page of locally-dirty rows, OLDEST MARK FIRST, WITH THE TOMBSTONE
    /// FLAG — the engine's push-shape read.
    ///
    /// THE SAME ORDER AND THE SAME PEEK-NOT-POP CONTRACT AS [`Self::take_dirty`]:
    /// `marked_at ASC, record_id ASC`, and the rows are NOT cleared here — the push
    /// that consumes them is the thing that knows whether they landed.
    ///
    /// `deleted` IS READ AS AN INTEGER AND ANSWERED AS A `bool`: SQLite stores the
    /// column as `INTEGER NOT NULL DEFAULT 0`, and any non-zero value reads as a
    /// tombstone. A row this build never wrote cannot carry a non-zero value, so
    /// the read is total rather than a refusal.
    pub fn take_dirty_entries(&self, limit: i64) -> Result<Vec<LeverDirtyEntry>, DbError> {
        let page = limit.clamp(1, super::lever_sync::LEVER_SYNC_PAGE_ROWS);
        let guard = self.conn.lock().expect("db mutex poisoned");
        read_dirty_entries_page(&guard, page)
    }

    /// Read the whole dirty queue as versioned acknowledgement snapshots.
    ///
    /// Pull write-back is not a paged corpus read: its acknowledgement must cover
    /// every dirty row that existed when the cycle started, not merely the first
    /// 2,000. The bound remains on the ordinary push read; this explicit snapshot
    /// is the one place the queue is read in full because correctness requires it.
    pub fn take_dirty_snapshot(&self) -> Result<Vec<LeverDirtyEntry>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        read_dirty_entries_page(&guard, i64::MAX)
    }

    /// Drop rows the push LANDED from the dirty set.
    ///
    /// ⚠ A CLEAR FAILURE KEEPS THE IDS. The delete is ONE statement, so the two
    /// outcomes are "all of these are gone" and "none of them are" — there is no
    /// partial clear for this verb to leave behind. A caller that got an error keeps
    /// every id it passed and tries again next cycle: a redundant re-push, which is
    /// the cheap direction. An EMPTY list is a no-op and not an error, because
    /// `IN ()` is not valid SQLite and a caught-up cycle is the common case.
    pub fn clear_dirty(&self, record_ids: &[&str]) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        Self::clear_dirty_on(&guard, record_ids)
    }

    /// [`Self::clear_dirty`] for a writer already holding the lock.
    pub fn clear_dirty_on(conn: &rusqlite::Connection, record_ids: &[&str]) -> Result<(), DbError> {
        if record_ids.is_empty() {
            return Ok(());
        }
        let mut sql = String::from("DELETE FROM lever_dirty WHERE record_id IN (");
        for index in 0..record_ids.len() {
            if index > 0 {
                sql.push_str(", ");
            }
            sql.push('?');
        }
        sql.push(')');
        let bound: Vec<&dyn rusqlite::ToSql> = record_ids
            .iter()
            .map(|record| record as &dyn rusqlite::ToSql)
            .collect();
        conn.execute(&sql, bound.as_slice())?;
        Ok(())
    }

    /// Acknowledge only the queue versions the sync engine actually read and sent.
    /// A newer local edit or delete has a different revision and stays active.
    ///
    /// Migrated rows start at revision 0 and every later local write or delete
    /// increments it, so an older snapshot cannot acknowledge a newer marker.
    pub fn clear_dirty_versions(&self, entries: &[LeverDirtyEntry]) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        Self::clear_dirty_versions_on(&guard, entries)
    }

    /// Version-checked clear for a writer already holding the lock.
    pub fn clear_dirty_versions_on(
        conn: &rusqlite::Connection,
        entries: &[LeverDirtyEntry],
    ) -> Result<(), DbError> {
        if entries.is_empty() {
            return Ok(());
        }
        let tx = conn.unchecked_transaction()?;
        for entry in entries {
            tx.execute(
                "DELETE FROM lever_dirty WHERE record_id = ?1 AND revision = ?2",
                params![entry.record_id, entry.revision],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    // ── the marker's two arms ───────────────────────────────────────────────────

    /// Mark under a lock the CALLER holds.
    fn mark_dirty_locked(
        &self,
        guard: &rusqlite::Connection,
        marker: &LeverMarker<'_>,
    ) -> Result<(), BoardError> {
        if marker.record.is_empty() {
            // THE PARK ARM. No id, so no mark — the sealed blob is what survives.
            //
            // ⚠ THE PARKED ROW CARRIES AN EMPTY `record_id`, and that is the honest
            // shape rather than a placeholder: the row has no record id, which is
            // precisely why it could not be marked. Two unaddressable rows therefore
            // UPSERT onto the ONE empty-keyed row and the SECOND's blob replaces the
            // first's — a real limit, stated here rather than discovered: the park's
            // key is a record id, and a row with none has no key to be found under.
            // The reason is logged by `park`, so the loss is at least visible.
            let parked = self.park("", marker.kind, marker.sealed, marker.reason);
            return match parked {
                Ok(()) => Ok(()),
                // THE CARRIER, and it is `advise.rs:499`'s precedent verbatim:
                // `BoardError` has no variant that holds a `DbError`, so the sqlite
                // arm carries the sqlite error it wraps and the other two arms ride
                // `ToSqlConversionFailure` — the one `rusqlite::Error` variant that
                // holds an arbitrary boxed error. Both `From` impls downstream
                // preserve `Display`, so the sentence a caller reads is unchanged.
                Err(DbError::Sqlite(error)) => Err(BoardError::Sqlite(error)),
                Err(other) => Err(BoardError::Sqlite(rusqlite::Error::ToSqlConversionFailure(
                    Box::new(other),
                ))),
            };
        }
        Self::mark_dirty_in(guard, marker)
    }

    /// THE ONE STATEMENT, spelled once: an UPSERT on the primary key, so a second
    /// local write to the same row re-stamps the one row instead of adding a second
    /// and `marked_at` holds the LAST local write — which is what [`Self::take_dirty`]'s
    /// order reads.
    ///
    /// `pub(super)` AND NOT PRIVATE, and that is the nine writers' whole access: each
    /// marks under the guard it ALREADY holds, because a marker that took a second lock
    /// would be a second critical section around one fact — and `board.rs`'s
    /// `reorder_tasks` marks inside a `Transaction`, where taking `self.conn`'s mutex
    /// would DEADLOCK rather than double-write (the connection mutex is not reentrant).
    pub(super) fn mark_dirty_in(
        conn: &rusqlite::Connection,
        marker: &LeverMarker<'_>,
    ) -> Result<(), BoardError> {
        if marker.record.is_empty() {
            return Err(BoardError::MissingRecordId);
        }
        // THE SPELLING IS SERDE'S AND NOTHING ELSE — see this file's header for the
        // two spellings that store fine and never read back.
        let spelled = serde_json::to_string(&marker.kind)
            .map_err(|_| BoardError::Sqlite(kind_error(marker.kind)))?;
        conn.execute(
            "INSERT INTO lever_dirty \
             (record_id, kind, marked_at, deleted, revision, space_path) \
             VALUES (?1, ?2, ?3, 0, 1, ?4) \
             ON CONFLICT(record_id) DO UPDATE SET \
               kind = excluded.kind, \
               marked_at = excluded.marked_at, \
               deleted = 0, \
               space_path = excluded.space_path, \
               revision = lever_dirty.revision + 1",
            params![marker.record, spelled, now_ms(), marker.space_path],
        )?;
        Ok(())
    }

    /// Mark one local DELETE dirty: the row is GONE, so the engine pushes an ADR
    /// 0150 tombstone under this id instead of sealing a row that no longer exists.
    ///
    /// THE MIRROR OF [`Self::mark_dirty_in`], under the connection the caller
    /// already holds. An over-bound id is NOT a local failure: the delete SAVED and
    /// the queue gets no marker for it (see [`syncable_record_id`]'s doc).
    pub(super) fn mark_tombstone_in(
        conn: &rusqlite::Connection,
        marker: &LeverMarker<'_>,
    ) -> Result<(), BoardError> {
        if marker.record.is_empty() {
            return Err(BoardError::MissingRecordId);
        }
        let spelled = serde_json::to_string(&marker.kind)
            .map_err(|_| BoardError::Sqlite(kind_error(marker.kind)))?;
        conn.execute(
            "INSERT INTO lever_dirty \
             (record_id, kind, marked_at, deleted, revision, space_path) \
             VALUES (?1, ?2, ?3, 1, 1, ?4) \
             ON CONFLICT(record_id) DO UPDATE SET \
               kind = excluded.kind, \
               marked_at = excluded.marked_at, \
               deleted = 1, \
               space_path = excluded.space_path, \
               revision = lever_dirty.revision + 1",
            params![marker.record, spelled, now_ms(), marker.space_path],
        )?;
        Ok(())
    }

    /// Mark MANY local DELETES dirty, ONE ROW PER MARKER, inside the caller's
    /// transaction — the bulk shape [`Self::mark_dirty_many_on`] is for live edits.
    pub fn mark_tombstone_many_on(
        tx: &rusqlite::Transaction<'_>,
        markers: &[LeverMarker<'_>],
    ) -> Result<(), BoardError> {
        for marker in markers {
            Self::mark_tombstone_in(tx, marker)?;
        }
        Ok(())
    }
}

impl Db {
    /// Re-mark every live corpus row belonging to one Space after its portable
    /// link is established or changed. The markers retain raw local ids; the
    /// push module performs the wire conversion.
    pub(super) fn remark_space_rows_on(
        conn: &rusqlite::Connection,
        space_path: &str,
    ) -> Result<(), DbError> {
        let tx = conn.unchecked_transaction()?;
        let mut stage = tx.prepare("SELECT slug, space_path FROM stages")?;
        let slugs = stage
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|(_, stored)| super::seams::space_paths_match(stored, space_path))
            .collect::<Vec<_>>();
        drop(stage);
        for (slug, stored_space) in slugs {
            let raw = crate::storage::stage_record_id(&stored_space, &slug).map_err(|error| {
                DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
            })?;
            Self::mark_dirty_in(
                &tx,
                &LeverMarker::in_space(&raw, RecordKind::Stage, &stored_space),
            )
            .map_err(|error| match error {
                BoardError::Sqlite(error) => DbError::Sqlite(error),
                other => DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(other))),
            })?;
        }

        let mut task = tx.prepare("SELECT id, space_path FROM tasks")?;
        let task_rows = task
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|(_, stored)| super::seams::space_paths_match(stored, space_path))
            .collect::<Vec<_>>();
        drop(task);
        for (id, stored_space) in task_rows {
            let raw = crate::storage::task_record_id(&stored_space, &id).map_err(|error| {
                DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
            })?;
            Self::mark_dirty_in(
                &tx,
                &LeverMarker::in_space(&raw, RecordKind::Task, &stored_space),
            )
            .map_err(|error| match error {
                BoardError::Sqlite(error) => DbError::Sqlite(error),
                other => DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(other))),
            })?;
            let mut artifact = tx.prepare("SELECT key FROM task_artifacts WHERE task_id = ?1")?;
            let keys = artifact
                .query_map([&id], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            drop(artifact);
            for key in keys {
                let raw = crate::storage::artifact_record_id(&id, &key).map_err(|error| {
                    DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
                })?;
                Self::mark_dirty_in(
                    &tx,
                    &LeverMarker::in_space(&raw, RecordKind::TaskArtifact, &stored_space),
                )
                .map_err(|error| match error {
                    BoardError::Sqlite(error) => DbError::Sqlite(error),
                    other => {
                        DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(other)))
                    }
                })?;
            }

            let mut remote = tx.prepare(
                "SELECT r.task_id, r.device_id, r.session_id
                 FROM remote_task_sessions AS r
                 WHERE r.task_id = ?1",
            )?;
            let remote_sessions = remote
                .query_map([&id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            drop(remote);
            for (task_id, device_id, session_id) in remote_sessions {
                let raw = crate::lever::ids::record_id(
                    RecordKind::RemoteTaskSession,
                    &["", &task_id, &device_id, &session_id],
                )
                .map_err(|error| {
                    DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
                })?;
                Self::mark_dirty_in(
                    &tx,
                    &LeverMarker::in_space(&raw, RecordKind::RemoteTaskSession, &stored_space),
                )
                .map_err(|error| match error {
                    BoardError::Sqlite(error) => DbError::Sqlite(error),
                    other => {
                        DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(other)))
                    }
                })?;
            }
        }

        let mut action = tx.prepare("SELECT id, space_path FROM workflow_actions")?;
        let action_rows = action
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|(_, stored)| super::seams::space_paths_match(stored, space_path))
            .collect::<Vec<_>>();
        drop(action);
        for (id, stored_space) in action_rows {
            let raw = crate::storage::workflow_action_record_id(&id).map_err(|error| {
                DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
            })?;
            Self::mark_dirty_in(
                &tx,
                &LeverMarker::in_space(&raw, RecordKind::WorkflowAction, &stored_space),
            )
            .map_err(|error| match error {
                BoardError::Sqlite(error) => DbError::Sqlite(error),
                other => DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(other))),
            })?;
        }
        let mut edge = tx.prepare("SELECT id, space_path FROM workflow_edges")?;
        let edge_rows = edge
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|(_, stored)| super::seams::space_paths_match(stored, space_path))
            .collect::<Vec<_>>();
        drop(edge);
        for (id, stored_space) in edge_rows {
            let raw = crate::storage::workflow_edge_record_id(&id).map_err(|error| {
                DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
            })?;
            Self::mark_dirty_in(
                &tx,
                &LeverMarker::in_space(&raw, RecordKind::WorkflowEdge, &stored_space),
            )
            .map_err(|error| match error {
                BoardError::Sqlite(error) => DbError::Sqlite(error),
                other => DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(other))),
            })?;
        }

        let stored_space = tx
            .query_row(
                "SELECT path FROM spaces WHERE path = ?1",
                [space_path],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .unwrap_or_else(|| space_path.to_string());
        let raw = crate::lever::ids::record_id(RecordKind::SpaceConfig, &["", &stored_space])
            .map_err(|error| {
                DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
            })?;
        Self::mark_dirty_in(
            &tx,
            &LeverMarker::in_space(&raw, RecordKind::SpaceConfig, &stored_space),
        )
        .map_err(|error| match error {
            BoardError::Sqlite(error) => DbError::Sqlite(error),
            other => DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(other))),
        })?;
        tx.commit()?;
        Ok(())
    }
}

fn unparseable(spelled: &str) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(RecordKindError::Unparseable(
        spelled.to_string(),
    )))
}

/// A `kind` cell that held nothing at all.
fn unspellable_missing() -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(RecordKindError::Missing))
}

/// A [`RecordKind`] that would not serialise, as a [`rusqlite::Error`].
fn kind_error(kind: RecordKind) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(RecordKindError::Unspellable(kind)))
}

/// Read one page of the dirty queue, ordered, as [`LeverDirtyEntry`]s.
fn read_dirty_entries_page(
    conn: &rusqlite::Connection,
    page: i64,
) -> Result<Vec<LeverDirtyEntry>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT record_id, kind, deleted, revision, space_path FROM lever_dirty
         ORDER BY marked_at ASC, record_id ASC LIMIT ?1",
    )?;
    let rows = stmt
        .query_map(params![page], |row| {
            let record_id = row.get::<_, String>(0)?;
            let spelled: Option<String> = row.get(1)?;
            let kind = match spelled {
                Some(spelled) => serde_json::from_str::<RecordKind>(&spelled)
                    .map_err(|_| unparseable(&spelled))?,
                None => return Err(unspellable_missing()),
            };
            let deleted: i64 = row.get(2)?;
            let revision: i64 = row.get(3)?;
            let space_path: Option<String> = row.get(4)?;
            Ok(LeverDirtyEntry {
                record_id,
                kind,
                deleted: deleted != 0,
                revision,
                space_path,
            })
        })?
        .collect::<Result<Vec<LeverDirtyEntry>, _>>()?;
    Ok(rows)
}

/// How many times ONE parked record is RETRIEVED for a re-open before it stops being
/// re-opened.
///
/// WHY A CAP AT ALL: `lever_sync_state` has no retry column and lever has no GC, so a
/// parent that never arrives would be a permanent row AND a permanent re-open cost on
/// every cycle. Five is enough for a parent that lands a page later (the normal case)
/// and small enough that the cost of a parent that never lands is bounded.
///
/// ⚠ THE CAP GATES THE **RE-OPEN COST** AND NEVER THE ROW'S EXISTENCE, and that
/// distinction is the whole of this change. The row is a local row a human can see and
/// a later cycle can still apply; deleting it at the threshold would destroy data
/// because of a fact about the SERVER's corpus. Past the cap the drain logs once with
/// the reason and leaves the row parked.
///
/// AND AN ATTEMPT IS ONE RETRIEVAL, NOT ONE PARK: re-parking a row that is already
/// parked adds nothing (the parent is still missing and nothing was learned), so the
/// count moves only where a retrieval actually happened.
pub const PARK_ATTEMPT_CAP: i64 = 5;

/// One row of the park, as the engine's drain reads it.
pub type ParkedRow = (String, RecordKind, String);

impl Db {
    // ── the park ────────────────────────────────────────────────────────────────

    /// Park `payload` — the SEALED blob, base64, VERBATIM — against `record_id`,
    /// logging `reason`.
    ///
    /// ⚠ THE SEALED BLOB AND NEVER AN OPENED RECORD. Re-sealing would rebuild the AAD
    /// from a different `record_id` and store a row that authenticates under an id the
    /// server never saw, so the parked row would be undecryptable by the only reader
    /// that can read it. The blob is stored as the wire sent it and re-opened on the
    /// drain, when its parent may have arrived.
    ///
    /// ⚠ A RE-PARK OF A ROW THAT IS ALREADY PARKED ADDS **NOTHING** — not an attempt,
    /// not a new `parked_at`. The parent is still missing and nothing was learned, so
    /// the only thing a second park could change is the counter that decides when the
    /// row stops being re-opened, and moving it there would let a record whose parent
    /// arrives in ten cycles be silently retired at five. The FIRST park counts as its
    /// first attempt; every later one is a no-op on the count.
    ///
    /// `reason` is LOGGED, never stored: it is diagnostic text about a local row, and
    /// the table's columns are the record, its kind, the blob, when it landed and how
    /// many times it has been tried.
    pub fn park(
        &self,
        record_id: &str,
        kind: RecordKind,
        payload: &str,
        reason: &str,
    ) -> Result<(), DbError> {
        self.park_with_sync_key(record_id, kind, payload, reason, None)
    }

    /// Park with the portable Space identity already known by the caller. The key
    /// is metadata, not payload: it lets a later link reset retries for this exact
    /// record without decrypting the sealed blob or guessing from its record id.
    pub fn park_with_sync_key(
        &self,
        record_id: &str,
        kind: RecordKind,
        payload: &str,
        reason: &str,
        sync_key: Option<&str>,
    ) -> Result<(), DbError> {
        let spelled =
            serde_json::to_string(&kind).map_err(|_| DbError::Sqlite(unspellable(&kind)))?;
        debuglog::log(&format!(
            "lever: a record could not be applied yet and is parked as {} — {reason}",
            serde_json::to_string(&kind).unwrap_or_else(|_| "?".to_string())
        ));
        let guard = self.conn.lock().expect("db mutex poisoned");
        Self::park_on_with_sync_key(&guard, record_id, &spelled, payload, sync_key)
    }

    /// [`Self::park`] under a connection the caller holds.
    pub fn park_on(
        conn: &rusqlite::Connection,
        record_id: &str,
        spelled_kind: &str,
        payload: &str,
    ) -> Result<(), DbError> {
        Self::park_on_with_sync_key(conn, record_id, spelled_kind, payload, None)
    }

    /// The connection-held form with optional portable Space metadata.
    pub fn park_on_with_sync_key(
        conn: &rusqlite::Connection,
        record_id: &str,
        spelled_kind: &str,
        payload: &str,
        sync_key: Option<&str>,
    ) -> Result<(), DbError> {
        conn.execute(
            "INSERT INTO lever_parked
               (record_id, kind, payload, parked_at, attempts, space_sync_key)
             VALUES (?1, ?2, ?3, ?4, 1, ?5)
             ON CONFLICT(record_id) DO UPDATE SET
               kind = excluded.kind,
               payload = excluded.payload,
               parked_at = excluded.parked_at,
               space_sync_key = COALESCE(excluded.space_sync_key, lever_parked.space_sync_key),
               attempts = CASE
                 WHEN lever_parked.payload = excluded.payload THEN lever_parked.attempts
                 ELSE 1
               END",
            params![record_id, spelled_kind, payload, now_ms(), sync_key],
        )?;
        Ok(())
    }

    /// How many rows the park holds.
    pub fn parked_count(&self) -> Result<i64, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let count: i64 =
            guard.query_row("SELECT COUNT(*) FROM lever_parked", [], |row| row.get(0))?;
        Ok(count)
    }

    /// The park's rows, OLDEST PARK FIRST — `(record_id, kind, payload)`.
    ///
    /// THE ORDER IS THE DRAIN'S CONTRACT and it is the same reasoning as
    /// `take_dirty`'s: oldest first, with `record_id` as the tie-break so the order is
    /// total. The engine re-opens each row and hands the ones that open back through
    /// the same apply path, in this order, so a parent that landed late unblocks its
    /// children in the order they were parked.
    ///
    /// ⚠ THE ROW IS TAKEN WHETHER OR NOT IT IS AT THE CAP, and that is the second half
    /// of the no-destroy rule: the drain decides what to do with a row it can see, and a
    /// reader that filtered the retired ones out here would make "present but no longer
    /// re-opened" indistinguishable from "gone".
    pub fn take_parked(&self) -> Result<Vec<ParkedRow>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(
            "SELECT record_id, kind, payload FROM lever_parked
             ORDER BY parked_at ASC, record_id ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                let record_id = row.get::<_, String>(0)?;
                let spelled: String = row.get(1)?;
                let kind = serde_json::from_str::<RecordKind>(&spelled)
                    .map_err(|_| unparseable(&spelled))?;
                let payload = row.get::<_, String>(2)?;
                Ok((record_id, kind, payload))
            })?
            .collect::<Result<Vec<ParkedRow>, _>>()?;
        Ok(rows)
    }

    /// The portable Space key stored for one parked record, if it was known when
    /// the record was parked. The key is metadata and never needs payload decryption.
    pub fn parked_sync_key(&self, record_id: &str) -> Result<Option<String>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let found = guard
            .query_row(
                "SELECT space_sync_key FROM lever_parked WHERE record_id = ?1",
                [record_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        Ok(found.flatten())
    }

    /// The `attempts` count for one parked row, or `None` when it is not parked.
    pub fn parked_attempts(&self, record_id: &str) -> Result<Option<i64>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let found = guard
            .query_row(
                "SELECT attempts FROM lever_parked WHERE record_id = ?1",
                params![record_id],
                |row| row.get::<_, i64>(0),
            )
            .ok();
        Ok(found)
    }

    /// Add ONE attempt to a parked row, WITHOUT re-parking its payload.
    ///
    /// THE DISTINCTION FROM [`Self::park`] is the whole point of the cap: a retry that
    /// failed must not reset `parked_at` (that would make the drain order churn) and
    /// must not rewrite the payload (it is the same blob), but it MUST move `attempts`,
    /// or a parent that never arrives is a permanent row and a permanent re-open cost
    /// per cycle.
    ///
    /// ⚠ ONE CALL PER RETRIEVAL AND NO MORE. The count is what retires a row from the
    /// drain's re-open set, so it moves where a re-open actually happened — never on a
    /// re-park of a row that is already parked, and never for a row a pull simply
    /// observed. [`Self::retire_parked_row`] is the verb that logs the retirement; this
    /// one only counts.
    pub fn bump_parked_attempts(&self, record_id: &str) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "UPDATE lever_parked SET attempts = attempts + 1 WHERE record_id = ?1",
            params![record_id],
        )?;
        Ok(())
    }

    /// Is `record_id` at or past [`PARK_ATTEMPT_CAP`]?
    ///
    /// THE DRAIN'S QUESTION, answered by the table rather than by the caller's own
    /// arithmetic: the cap gates the RE-OPEN cost and never the row's existence, so a
    /// caller needs to know the threshold has been reached before it spends a re-open.
    /// A row that is not parked answers `false` — there is nothing to retire.
    pub fn parked_at_cap(&self, record_id: &str) -> Result<bool, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let found = guard
            .query_row(
                "SELECT attempts FROM lever_parked WHERE record_id = ?1",
                params![record_id],
                |row| row.get::<_, i64>(0),
            )
            .ok();
        Ok(found.is_some_and(|attempts| attempts >= PARK_ATTEMPT_CAP))
    }

    /// LOG that `record_id` has reached [`PARK_ATTEMPT_CAP`] and will no longer be
    /// re-opened, and LEAVE THE ROW WHERE IT IS.
    ///
    /// ⚠ THE ROW IS A LOCAL ROW AND IT IS NOT THIS BUILD'S TO DESTROY. The old shape
    /// dropped it at the cap, and the drop was data loss on ordinary input: a `task`
    /// whose `stage_slug` names no row in `stages` is not corruption — `tasks.stage_slug`
    /// is `NOT NULL` with no foreign key — so a record the server parked once, four
    /// times, was deleted locally on the fifth, and the record it named was gone from
    /// this device with nothing on the far side saying so.
    ///
    /// THE RETIREMENT IS THEREFORE A COUNTER AND A SENTENCE, and the sentence is the
    /// only durable trace of it: the id, the count, and the reason a row can sit at the
    /// cap (its parent never arrived). Never the payload, which is ciphertext.
    pub fn retire_parked_row(&self, record_id: &str, attempts: i64) -> Result<(), DbError> {
        debuglog::log(&format!(
            "lever: parked record `{record_id}` reached {attempts} attempts and is no longer \
             re-opened each cycle — its parent never arrived; the row STAYS parked and the \
             record stays on the server, so a later cycle or a re-seed can still apply it"
        ));
        let _ = attempts;
        Ok(())
    }

    /// Drop `record_ids` from the park.
    ///
    /// ⚠ A CLEAR FAILURE KEEPS THE IDS, and it keeps them by being ONE statement: the
    /// outcomes are "all gone" and "none gone", never a partial clear. The engine
    /// clears a parked row only after its record has been APPLIED, so an error here
    /// means the row is applied locally and still parked — and the next drain re-applies
    /// it, which is idempotent (every writer is an UPSERT on the table's own key).
    pub fn clear_parked(&self, record_ids: &[&str]) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        Self::clear_rows_on(&guard, "lever_parked", record_ids)
    }

    /// Drop rows from a lever queue table by primary key. ONE statement, so a
    /// failure loses none of the ids it was asked to clear.
    fn clear_rows_on(
        conn: &rusqlite::Connection,
        table: &str,
        record_ids: &[&str],
    ) -> Result<(), DbError> {
        if record_ids.is_empty() {
            return Ok(());
        }
        // `table` is a compile-time literal at every call site in this file; it is a
        // parameter to the statement text for the same reason `gate`'s table and column
        // are bound as parameters — a name that cannot be bound cannot be checked.
        let mut sql = format!("DELETE FROM {table} WHERE record_id IN (");
        for index in 0..record_ids.len() {
            if index > 0 {
                sql.push_str(", ");
            }
            sql.push('?');
        }
        sql.push(')');
        let bound: Vec<&dyn rusqlite::ToSql> = record_ids
            .iter()
            .map(|record| record as &dyn rusqlite::ToSql)
            .collect();
        conn.execute(&sql, bound.as_slice())?;
        Ok(())
    }

    /// Drop a row from the park by primary key — for the arms where the PARK ITSELF is
    /// what cannot stand, and never for a row that merely reached
    /// [`PARK_ATTEMPT_CAP`].
    ///
    /// ⚠ THE CAP IS NOT THIS VERB'S CALLER ANY MORE, and the reason is data loss: a row
    /// at the cap is a LOCAL row whose parent never arrived, and deleting it destroyed
    /// the row over a fact about the server's corpus. [`Self::retire_parked_row`] is the
    /// cap's answer — a logged sentence and a counter that stops the re-open. What this
    /// verb is still for is the three arms where the parked ROW is the thing that is
    /// broken rather than the record: a payload that is not base64, a blob that will not
    /// open, and a row the writer refuses on its own shape. In all three the row can
    /// never become applicable, so it holds the park's key and nothing else.
    pub fn drop_parked(&self, record_id: &str, attempts: i64) -> Result<(), DbError> {
        debuglog::log(&format!(
            "lever: parked record `{record_id}` was DROPPED after {attempts} attempt(s) because \
             the parked row itself can never become applicable (an unreadable payload, an \
             unopenable blob, or a shape its own writer refuses) — the record stays on the \
             server and a re-seed will bring it"
        ));
        let guard = self.conn.lock().expect("db mutex poisoned");
        Self::clear_rows_on(&guard, "lever_parked", &[record_id])
    }
}

/// A `kind` cell that held nothing, as a [`DbError`] — the same carrier and the same
/// precedent as `lever_dirty.rs`'s two.
fn unspellable(kind: &RecordKind) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(
        super::lever_dirty::RecordKindError::Unspellable(*kind),
    ))
}

/// The record id of ONE row of ONE of the six corpus tables, per ADR 0147 §2's
/// table — the SAME spelling `CorpusRow::record_id` seals under, which is why a
/// marker and the record it names can never disagree.
///
/// ⚠ AN OVER-LONG ID IS NOT AN ERROR THE LOCAL WRITE ANSWERS WITH. `space_path` is
/// an absolute path, so a deep one plus a `tsk_<uuid>` id is ordinary data against
/// lever's 256-byte bound (`RECORD_ID_MAX_BYTES`). The bound is a fact about the
/// PUSH, and a push-side bound surfacing as a LOCAL write failure would break every
/// verb in a workspace nested ~215 bytes deep — with sync disabled even. The
/// writers therefore take [`syncable_record_id`]'s shape: `.ok()` the id,
/// mark when it is `Some`, and when it is `None` log that the row saved locally and
/// will not sync. `MissingRecordId` is kept for the readers that HAVE to name a row
/// (`messages.rs`'s keyless-message lookup, the board's id spellings) — never for a
/// writer whose write already landed.
pub fn lever_row_id(
    kind: RecordKind,
    subject: &str,
    components: &[&str],
) -> Result<String, BoardError> {
    let mut parts: Vec<&str> = Vec::with_capacity(components.len() + 1);
    parts.push(subject);
    parts.extend(components);
    crate::lever::ids::record_id(kind, &parts).map_err(|e| {
        debuglog::log(&format!(
            "lever: a local row could not be named for the dirty set ({e}) — \
             the writer parks it rather than syncing an edit nobody can address"
        ));
        BoardError::MissingRecordId
    })
}

/// The record id of a local row, or `None` when lever's 256-byte bound refuses it —
/// the writer-side answer, and NOT an error: the row SAVED, and the only thing that
/// failed is naming it for the dirty set.
///
/// THE PATTERN IS `messages.rs`'s (`if let Some(record) = record`): a row with no
/// id simply is not marked. When this answers `None` the caller logs a line saying
/// the row saved locally and will not sync — the bound is `space_path`'s length
/// against a wire limit, and a workspace nested deep enough to hit it is ordinary
/// data (`upsert_space` does no folder validation), so refusing the LOCAL write
/// would fail every board verb in that workspace with sync disabled even.
///
/// ⚠ DO NOT enqueue an empty id in place of the refusal: [`Self::mark_dirty_in`]
/// refuses one, and an empty-keyed row would be a marker no push can address.
pub fn syncable_record_id(kind: RecordKind, subject: &str, components: &[&str]) -> Option<String> {
    lever_row_id(kind, subject, components).ok()
}

/// [`syncable_record_id`] for a `task` row, and a log line for the `None` arm — the
/// sentence every task-side caller would otherwise re-spell (and drift apart).
pub fn syncable_task_record_id(space_path: &str, task_id: &str) -> Option<String> {
    match syncable_record_id(RecordKind::Task, space_path, &[task_id]) {
        Some(record) => Some(record),
        None => {
            debuglog::log(&format!(
                "lever: task `{task_id}` saved locally and will NOT sync — its record id is \
                 over lever's {}-byte bound (a `space_path` nested deep enough); the row is \
                 not enqueued, because an unaddressable marker can never be pushed",
                crate::lever::ids::RECORD_ID_MAX_BYTES
            ));
            None
        }
    }
}

/// [`syncable_record_id`] for a `stage` row, same log-line shape.
pub fn syncable_stage_record_id(space_path: &str, slug: &str) -> Option<String> {
    match syncable_record_id(RecordKind::Stage, "", &[space_path, slug]) {
        Some(record) => Some(record),
        None => {
            debuglog::log(&format!(
                "lever: stage `{slug}` saved locally and will NOT sync — its record id is \
                 over lever's {}-byte bound (a `space_path` nested deep enough); the row is \
                 not enqueued, because an unaddressable marker can never be pushed",
                crate::lever::ids::RECORD_ID_MAX_BYTES
            ));
            None
        }
    }
}

/// The record id of a `session` row: `session ␁ <empty subject> ␁ <session id>`.
///
/// ⚠ THE EMPTY SUBJECT IS LEGAL AND NOT A LOST VALUE. ADR 0147 §2's `session` row is
/// `parts = ["", id]`, and the empty first part is what keeps the arity at three.
pub fn session_record_id(session_id: &str) -> Result<String, BoardError> {
    lever_row_id(RecordKind::Session, "", &[session_id])
}

/// The record id of a `message` row: `message ␁ <session> ␁ <message kind> ␁
/// <message key>`, with the row's own id appended WHERE THE KEY IS ABSENT.
///
/// ⚠ THE NULL-KEY ARM IS THE REASON THIS FUNCTION EXISTS, and it is copied from
/// `walk.rs`'s message arm rather than reinvented: `message_key` is nullable and two
/// production writers pass `None`, so a marker that mapped NULL to `""` would build
/// the SAME id for every keyless prompt in a session — one record id colliding on
/// lever's `(user_id, record_id)` primary key, with the second prompt overwriting
/// the first. The row's own `id` is the tiebreak precisely because it is already
/// this table's primary key.
///
/// `row_id` is `None` where the caller has not read the row back; a keyless row with
/// no rowid has no id to mark, and the answer is `Ok(None)` rather than an error —
/// there is nothing wrong with the write, only nothing to name.
pub fn message_record_id(
    session_id: &str,
    message_kind: &str,
    message_key: Option<&str>,
    row_id: Option<i64>,
) -> Result<Option<String>, BoardError> {
    match message_key {
        Some(key) => lever_row_id(RecordKind::Message, session_id, &[message_kind, key]).map(Some),
        None => row_id
            .map(|id| {
                let id = id.to_string();
                lever_row_id(RecordKind::Message, session_id, &[message_kind, "", &id])
            })
            .transpose(),
    }
}

/// The record id of a `native_message` row: `native_message ␁ <session> ␁ <seq>`.
pub fn native_message_record_id(session_id: &str, seq: i64) -> Result<String, BoardError> {
    let seq = seq.to_string();
    lever_row_id(RecordKind::NativeMessage, session_id, &[&seq])
}

/// The record id of a `task_artifact` row: `task_artifact ␁ <empty subject> ␁
/// <task_id> ␁ <key>`.
///
/// ⚠ THE SUBJECT IS EMPTY AND `task_id` IS NOT REPEATED, which is ADR 0147 §2's
/// amendment: an earlier reading put `task_id` in the subject slot and produced
/// `task_artifact ␁ task_id ␁ task_id ␁ key` — a duplicated column, not a scoping
/// key. `task_artifacts` has no `space_path` column, so it reads like `stage`: every
/// key column is a component.
pub fn artifact_record_id(task_id: &str, key: &str) -> Result<String, BoardError> {
    lever_row_id(RecordKind::TaskArtifact, "", &[task_id, key])
}

/// The record id of a `stage` row: `stage ␁ <empty subject> ␁ <space_path> ␁ <slug>`,
/// the same composite-key shape as an artifact.
pub fn stage_record_id(space_path: &str, slug: &str) -> Result<String, BoardError> {
    lever_row_id(RecordKind::Stage, "", &[space_path, slug])
}

/// The record id of a `task` row: `task ␁ <space_path> ␁ <task_id>`.
///
/// ⚠ THE SUBJECT IS THE ROW'S `space_path` AND NOT ITS OWN ID, per ADR 0147 §2's
/// `task` row — which is also why a Space remap is a record-id change and not a
/// column update.
pub fn task_record_id(space_path: &str, task_id: &str) -> Result<String, BoardError> {
    lever_row_id(RecordKind::Task, space_path, &[task_id])
}

/// The record id of a `workflow_action` row: `workflow_action ␁ <empty subject> ␁
/// <act_<uuid>>` (ADR 0147 §2's Workflows v2 addendum).
///
/// ⚠ THE SUBJECT IS EMPTY AND THE GLOBALLY UNIQUE UUID PRIMARY KEY IS THE SOLE
/// COMPONENT: an empty subject keeps the id ~51–53 bytes whatever `space_path` a
/// Space has, and keeps the machine-local path out of the AAD. `space_path` travels
/// inside `row` and is guarded against cross-Space overwrite by the writer.
pub fn workflow_action_record_id(id: &str) -> Result<String, BoardError> {
    lever_row_id(RecordKind::WorkflowAction, "", &[id])
}

/// The record id of a `workflow_edge` row: `workflow_edge ␁ <empty subject> ␁
/// <edg_<uuid>>` (ADR 0147 §2's Workflows v2 addendum), the same shape as an action.
pub fn workflow_edge_record_id(id: &str) -> Result<String, BoardError> {
    lever_row_id(RecordKind::WorkflowEdge, "", &[id])
}

/// [`syncable_record_id`] for a `workflow_action` row, same log-line shape as the
/// task/stage variants: the row SAVED and an over-bound id is not a local failure.
pub fn syncable_workflow_action_record_id(id: &str) -> Option<String> {
    match syncable_record_id(RecordKind::WorkflowAction, "", &[id]) {
        Some(record) => Some(record),
        None => {
            debuglog::log(&format!(
                "lever: workflow action `{id}` saved locally and will NOT sync — its record id is \
                 over lever's {}-byte bound; the row is not enqueued, because an unaddressable \
                 marker can never be pushed",
                crate::lever::ids::RECORD_ID_MAX_BYTES
            ));
            None
        }
    }
}

/// [`syncable_record_id`] for a `workflow_edge` row, same log-line shape.
pub fn syncable_workflow_edge_record_id(id: &str) -> Option<String> {
    match syncable_record_id(RecordKind::WorkflowEdge, "", &[id]) {
        Some(record) => Some(record),
        None => {
            debuglog::log(&format!(
                "lever: workflow edge `{id}` saved locally and will NOT sync — its record id is \
                 over lever's {}-byte bound; the row is not enqueued, because an unaddressable \
                 marker can never be pushed",
                crate::lever::ids::RECORD_ID_MAX_BYTES
            ));
            None
        }
    }
}
