//! The **message** subject of `db`: the `messages` transcript verbs and the
//! `native_messages` display-transcript verbs, lifted verbatim out of the unit
//! that was `storage/db.rs` (ADR 0113).
//!
//! The batched write (`record_messages_batch`) is AGENTS.md's cited in-repo
//! example of a correct panic-on-poison site; it moved with its rationale intact.

// WHY THIS FILE PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule):
// every `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
// `rusqlite::Connection` — a single, shared resource a panic mid-transaction
// can leave genuinely unusable — so these sites panic rather than recover.
// They moved here with the methods that hold them; the rule and the in-repo
// worked example (`record_messages_batch`) are documented on that method.

use rusqlite::params;

use archimedes_codes_harness::clock::now_ms;

use super::rows::{message_row_from, MESSAGE_COLUMNS};
use crate::lever::schema::RecordKind;

use super::lever_dirty::{message_record_id, native_message_record_id, LeverMarker};
use super::{Db, DbError, MessageRow};

impl Db {
    /// Insert or update a message.
    ///
    /// `INSERT ... ON CONFLICT(session_id, kind, message_key) DO UPDATE` —
    /// the same `(session_id, kind, message_key)` triple always collapses to
    /// one row, so re-sent or replayed updates never duplicate.
    pub fn record_message(
        &self,
        session_id: &str,
        kind: &str,
        message_key: Option<&str>,
        payload_json: &str,
    ) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let changed = guard.execute(
            "INSERT INTO messages (session_id, kind, message_key, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(session_id, kind, message_key) DO UPDATE SET
               payload_json = excluded.payload_json,
               created_at = excluded.created_at",
            params![session_id, kind, message_key, payload_json, now_ms()],
        )?;
        // THE SYNC MARKER. `record_message` is the single-message door and it marks
        // under its own lock, because the batch door below marks under ITS transaction
        // and a marker that took a second lock here would be a second critical section
        // around one fact.
        //
        // ⚠ A NULL `message_key` IS MARKED WITH THE ROW'S OWN `id`, and the row id is
        // read back with a `SELECT` and NOT with `last_insert_rowid()`: this is an
        // UPSERT, so on the `DO UPDATE` branch NOTHING was inserted and
        // `last_insert_rowid()` still holds whatever a PREVIOUS statement on this
        // shared connection last inserted — a stale id that would stamp the WRONG
        // row onto the queue, which is worse than no marker at all. The keyed arm needs
        // no read-back (the key IS the name) and the replayed-keyless arm re-marks the
        // one row it updated, whose id the `SELECT` answers either way.
        //
        // THE CARRIER, and it is `advise.rs:499`'s precedent: `record_message` answers
        // with `DbError`, `BoardError` has no variant that holds one, so `ToSqlConversionFailure`
        // carries it — the one `rusqlite::Error` variant that holds an arbitrary boxed
        // error. Both `From` impls downstream preserve `Display`, so the sentence a
        // caller reads is the marker's own.
        let row_id: Option<i64> = if message_key.is_some() || changed == 0 {
            None
        } else {
            guard
                .query_row(
                    "SELECT id FROM messages WHERE session_id = ?1 AND kind = ?2 \
                     AND message_key IS NULL ORDER BY id DESC LIMIT 1",
                    params![session_id, kind],
                    |row| row.get(0),
                )
                .ok()
        };
        // THE SYNC MARKER. `record_message` is the single-message door and it marks
        // under its own lock, because the batch door below marks under ITS transaction
        // and a marker that took a second lock here would be a second critical section
        // around one fact.
        let record =
            message_record_id(session_id, kind, message_key, row_id).map_err(lever_marker_error)?;
        if let Some(record) = record {
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Message))
                .map_err(lever_marker_error)?;
        }
        Ok(())
    }

    /// Insert or update MANY messages in ONE transaction — one commit for the
    /// whole batch (#155).
    ///
    /// The batch path exists because `record_message` takes the mutex and runs
    /// one statement in autocommit, so it commits per call. A caller that
    /// buffers streamed frames and then flushes them by calling
    /// `record_message` per key therefore pays one commit per key — which under
    /// the old rollback-journal default was 14–17 ms of `fdatasync` per frame,
    /// and even under WAL is a durability round-trip per frame. One transaction
    /// makes the whole flush a single commit.
    ///
    /// Same statement and same upsert semantics as [`Self::record_message`]
    /// (a repeated `(session_id, kind, message_key)` collapses to one row
    /// holding the LAST payload — the accumulated-text case in the module
    /// docs), and the same one-transaction-many-rows shape as
    /// [`Self::replace_native_messages`]: one `transaction()`, one `execute`
    /// per row, one `commit()`. A failure on any row rolls the whole batch
    /// back, so a flush is all-or-nothing — never a half-written transcript.
    ///
    /// `created_at` is stamped ONCE for the batch: the frames were flushed
    /// together, and transcript order is `id` (`messages_for` orders by it),
    /// never this column — so a per-row clock read would buy nothing but a
    /// syscall per row.
    ///
    /// `record_message` stays public and unchanged: `SessionStore`
    /// (`agent/harness/store.rs`) is built on it and is not this task's scope.
    ///
    /// PANICS ON A POISONED MUTEX, and that is the correct call here rather than
    /// the recover that `batching.rs`'s per-session map does: this lock guards
    /// `Db`'s ONE shared `rusqlite::Connection`, so a panic mid-transaction can
    /// leave that single connection unusable, and recovering would hand the next
    /// caller a connection of unknown state (an open transaction, or a rolled-back
    /// batch it believes landed). AGENTS.md's poisoned-mutex rule — recover when
    /// the lock guards independent per-key state, panic when it guards one shared
    /// resource — and this is the file's own sites, now arguing for itself instead
    /// of merely asserting. NO COUNT IS QUOTED HERE, deliberately: an earlier
    /// revision of this sentence named how many sites there were, named the wrong
    /// number, and had to be corrected in the very next commit. A count in a comment
    /// rots while the rule it illustrates does not.
    pub fn record_messages_batch(
        &self,
        rows: &[(&str, &str, Option<&str>, &str)],
    ) -> Result<(), DbError> {
        let mut guard = self.conn.lock().expect("db mutex poisoned");
        let tx = guard.transaction()?;
        let now = now_ms();
        // THE SYNC MARKERS, collected under the SAME transaction as the rows and
        // committed with them: a flush whose rows landed and whose markers did not would
        // be a transcript the push never hears about, and a marker outside the
        // transaction would survive a rollback of the rows it names.
        //
        // ⚠ A NULL `message_key` IS MARKED WITH THE ROW'S OWN `id`, which is read back
        // after the insert: `walk.rs` names such a row `<kind> ␁ <key=""> ␁ <id>`, and a
        // marker that mapped NULL to `""` would build ONE id for every keyless prompt in
        // the session — one record on lever's primary key, with the second overwriting
        // the first.
        let mut records: Vec<String> = Vec::with_capacity(rows.len());
        for (session_id, kind, message_key, payload_json) in rows {
            tx.execute(
                "INSERT INTO messages (session_id, kind, message_key, payload_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(session_id, kind, message_key) DO UPDATE SET
                   payload_json = excluded.payload_json,
                   created_at = excluded.created_at",
                params![session_id, kind, message_key, payload_json, now],
            )?;
            let row_id: Option<i64> = if message_key.is_some() {
                None
            } else {
                tx.query_row(
                    "SELECT id FROM messages WHERE session_id = ?1 AND kind = ?2 \
                     AND message_key IS NULL ORDER BY id DESC LIMIT 1",
                    params![session_id, kind],
                    |row| row.get(0),
                )
                .ok()
            };
            if let Some(record) = message_record_id(session_id, kind, *message_key, row_id)
                .map_err(lever_marker_error)?
            {
                records.push(record);
            }
        }
        let markers: Vec<LeverMarker<'_>> = records
            .iter()
            .map(|record| LeverMarker::of(record, RecordKind::Message))
            .collect();
        Db::mark_dirty_many_on(&tx, &markers).map_err(lever_marker_error)?;
        tx.commit()?;
        Ok(())
    }

    /// A session's messages in insertion order (the transcript order).
    pub fn messages_for(&self, session_id: &str) -> Result<Vec<MessageRow>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&format!(
            "SELECT {} FROM messages
             WHERE session_id = ?1
             ORDER BY id",
            MESSAGE_COLUMNS.join(", ")
        ))?;
        let rows = stmt
            .query_map(params![session_id], message_row_from)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// A page of a session's messages, newest-first by id up to `limit`
    /// rows, returned in ascending transcript order, with `has_more`
    /// indicating whether older messages exist (ADR 0073).
    ///
    /// When `limit` is `None`, all messages (prior to `before_id`, if specified)
    /// are returned in insertion order and `has_more` is `false`.
    pub fn messages_page(
        &self,
        session_id: &str,
        before_id: Option<i64>,
        limit: Option<u32>,
    ) -> Result<(Vec<MessageRow>, bool), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        if let Some(n) = limit {
            let limit_probe = (n as i64) + 1;
            let mut stmt = guard.prepare(&format!(
                "SELECT {} FROM messages
                 WHERE session_id = ?1 AND id < COALESCE(?2, 9223372036854775807)
                 ORDER BY id DESC
                 LIMIT ?3",
                MESSAGE_COLUMNS.join(", ")
            ))?;
            let mut rows = stmt
                .query_map(
                    params![session_id, before_id, limit_probe],
                    message_row_from,
                )?
                .collect::<Result<Vec<_>, _>>()?;
            let has_more = rows.len() > n as usize;
            if has_more {
                rows.truncate(n as usize);
            }
            rows.reverse();
            Ok((rows, has_more))
        } else {
            let mut stmt = guard.prepare(&format!(
                "SELECT {} FROM messages
                 WHERE session_id = ?1 AND id < COALESCE(?2, 9223372036854775807)
                 ORDER BY id",
                MESSAGE_COLUMNS.join(", ")
            ))?;
            let rows = stmt
                .query_map(params![session_id, before_id], message_row_from)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok((rows, false))
        }
    }

    /// Insert or refresh one native transcript message (the native
    /// `AgentLoop`'s provider transcript — native-agent-harness Task 6).
    ///
    /// `INSERT ... ON CONFLICT(session_id, seq) DO UPDATE` — the same
    /// `(session_id, seq)` always collapses to one row (idempotent). The
    /// `role` column is a DENORMALIZED index for cheap queries; the
    /// content is the serialized full `ChatMessage` (`content_json` —
    /// role + content + `tool_calls` + `tool_call_id` round-trip).
    pub fn insert_native_message(
        &self,
        session_id: &str,
        seq: i64,
        role: &str,
        content_json: &str,
    ) -> Result<(), DbError> {
        self.conn.lock().expect("db mutex poisoned").execute(
            "INSERT INTO native_messages (session_id, seq, role, content_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(session_id, seq) DO UPDATE SET
               content_json = excluded.content_json,
               created_at = excluded.created_at",
            params![session_id, seq, role, content_json, now_ms()],
        )?;
        // THE SYNC MARKER, under the same lock as the insert.
        let record = native_message_record_id(session_id, seq).map_err(lever_marker_error)?;
        self.mark_dirty(&LeverMarker::of(&record, RecordKind::NativeMessage))
            .map_err(lever_marker_error)?;
        Ok(())
    }

    /// A session's native transcript in `seq` order (the provider
    /// transcript — the `content_json` rows; the `role` column is a
    /// denormalized index and is NOT read here). A malformed row is a
    /// `Json` error (a corrupt transcript must not silently load as an
    /// empty one).
    pub fn load_native_messages(&self, session_id: &str) -> Result<Vec<String>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(
            "SELECT content_json FROM native_messages WHERE session_id = ?1 ORDER BY seq",
        )?;
        let rows = stmt
            .query_map(params![session_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Delete a session's native transcript (`native_messages` ONLY —
    /// the display `messages` table is NOT touched: the native resume
    /// path must NOT clear before `load_messages`).
    pub fn clear_native_messages(&self, session_id: &str) -> Result<(), DbError> {
        self.conn.lock().expect("db mutex poisoned").execute(
            "DELETE FROM native_messages WHERE session_id = ?1",
            params![session_id],
        )?;
        Ok(())
    }

    /// Replace a session's native transcript ATOMICALLY: delete all its
    /// rows, then insert the new ones — in a SINGLE transaction (the
    /// `run_compaction` rewrite: a crash mid-rewrite must never leave an
    /// empty / partial transcript). The same `(session_id, seq)` upsert
    /// semantics as [`Self::insert_native_message`] apply to each row.
    pub fn replace_native_messages(
        &self,
        session_id: &str,
        rows: &[(i64, String, String)],
    ) -> Result<(), DbError> {
        let mut guard = self.conn.lock().expect("db mutex poisoned");
        let tx = guard.transaction()?;
        tx.execute(
            "DELETE FROM native_messages WHERE session_id = ?1",
            params![session_id],
        )?;
        // THE SYNC MARKERS, under the same transaction as the rewrite — the compaction
        // rewrite is the one place a transcript is REPLACED, so a marker outside it
        // would name rows a rollback took away.
        let mut records: Vec<String> = Vec::with_capacity(rows.len());
        for (seq, role, content_json) in rows {
            tx.execute(
                "INSERT INTO native_messages (session_id, seq, role, content_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(session_id, seq) DO UPDATE SET
                   content_json = excluded.content_json,
                   created_at = excluded.created_at",
                params![session_id, *seq, *role, *content_json, now_ms()],
            )?;
            records.push(native_message_record_id(session_id, *seq).map_err(lever_marker_error)?);
        }
        let markers: Vec<LeverMarker<'_>> = records
            .iter()
            .map(|record| LeverMarker::of(record, RecordKind::NativeMessage))
            .collect();
        Db::mark_dirty_many_on(&tx, &markers).map_err(lever_marker_error)?;
        tx.commit()?;
        Ok(())
    }

    /// Atomically rewind a session's display (`messages`) AND provider
    /// (`native_messages`) transcripts back to strictly BEFORE the
    /// `trailing_user_count`-th user message from the end (1 = remove the
    /// latest user message and everything after it; 2 = remove the latest
    /// two user messages and everything after them; etc.).
    ///
    /// Preserves the `role = 'system'` row in `native_messages` so resuming
    /// the Worker after rewinding to the very first user turn (or past a
    /// compaction boundary) starts from the original system prompt.
    ///
    /// Returns the number of display `messages` rows deleted, or `0` when
    /// `trailing_user_count` is `0` or exceeds the stored user-message count
    /// (no rows deleted in either case).
    ///
    /// PANICS ON A POISONED MUTEX: guards `Db`'s single shared
    /// `rusqlite::Connection` across one atomic transaction (AGENTS.md).
    pub fn rewind_session_messages(
        &self,
        session_id: &str,
        trailing_user_count: usize,
    ) -> Result<usize, DbError> {
        if trailing_user_count == 0 {
            return Ok(0);
        }
        let mut guard = self.conn.lock().expect("db mutex poisoned");
        let tx = guard.transaction()?;

        let user_ids: Vec<i64> = {
            let mut stmt = tx.prepare(
                "SELECT id FROM messages
                 WHERE session_id = ?1 AND kind = 'user'
                 ORDER BY id DESC
                 LIMIT ?2",
            )?;
            let rows = stmt
                .query_map(params![session_id, trailing_user_count as i64], |r| {
                    r.get::<_, i64>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };

        if user_ids.len() < trailing_user_count {
            return Ok(0);
        }
        let cutoff_id = *user_ids.last().expect("user_ids is non-empty");
        let deleted_display = tx.execute(
            "DELETE FROM messages WHERE session_id = ?1 AND id >= ?2",
            params![session_id, cutoff_id],
        )?;

        let native_user_seqs: Vec<i64> = {
            let mut stmt = tx.prepare(
                "SELECT seq FROM native_messages
                 WHERE session_id = ?1 AND role = 'user'
                 ORDER BY seq DESC
                 LIMIT ?2",
            )?;
            let rows = stmt
                .query_map(params![session_id, trailing_user_count as i64], |r| {
                    r.get::<_, i64>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };

        if native_user_seqs.len() == trailing_user_count {
            let cutoff_seq = *native_user_seqs
                .last()
                .expect("native_user_seqs is non-empty");
            tx.execute(
                "DELETE FROM native_messages WHERE session_id = ?1 AND seq >= ?2",
                params![session_id, cutoff_seq],
            )?;
        } else {
            tx.execute(
                "DELETE FROM native_messages WHERE session_id = ?1 AND role != 'system'",
                params![session_id],
            )?;
        }

        tx.commit()?;
        Ok(deleted_display)
    }

    /// EVERY column of every `messages` row past `after_id`, paged — the Lever
    /// total-sync read for the `message` kind.
    ///
    /// ⚠ RAW COLUMNS for the reason the `sessions` read states at length:
    /// [`MessageRow`] happens to carry all six of this table's columns today, so a
    /// struct read would NOT drop one here — but the guarantee this read exists to
    /// give is that a column ADDED to the table later syncs the day it lands, not
    /// the day someone remembers to widen a wire type in
    /// `archimedes-codes-harness` (a crate release, per `db/mod.rs`'s re-import
    /// note). The raw form makes that a non-event, and it keeps one shape for all
    /// six kinds so the engine has one serialiser.
    ///
    /// THE EXCLUSIONS, and why the subagent filter lives HERE rather than on
    /// `sessions`:
    /// a message row carries NO session kind — `is_subagent` lives on `sessions`, and a
    /// SUBAGENT'S CHILD ROWS live in `messages` keyed by the SUBAGENT's own session id.
    /// So filtering `sessions` excludes the child's SESSION RECORD and not one of its
    /// transcript rows: the parent's session row disappears from the corpus while every
    /// row of the child's transcript is still walked and uploaded, which is precisely the
    /// transcript the stated exclusion exists to withhold. Hence
    /// `session_id IN (SELECT id FROM sessions WHERE is_subagent = 0)` on this read, which
    /// is the `IN (SELECT …)` shape `db/board.rs` and `db/artifacts.rs` already use for
    /// the same "scope through the owning row" question — and it is NOT redundant with the
    /// `sessions` read's own `is_subagent = 0`, which cannot reach this table's rows.
    ///
    /// What this read excludes BEYOND that: (2) `mail.db` — which is not in
    /// `archimedes.db` at all. MEASURED: no `mail_sidecar` and no `mail.db` code path
    /// exists in this repo (the only mentions are the comments this feature adds and one
    /// SCHEMA COMMENT citing lever's ADR 0132 for a table that does not live here), so
    /// that exclusion is a no-op today and a guard for later: lever's v1 defers `mail.db`
    /// (card #37), and the reason a future attach must not be swept into these reads is
    /// stated here rather than left implicit.
    ///
    /// Keyset on the `INTEGER PRIMARY KEY` (`id`): `after_id` is the last id seen, so
    /// a page is one contiguous run with no OFFSET's re-scan, and `limit` is clamped
    /// to [`super::lever_sync::LEVER_SYNC_PAGE_ROWS`].
    pub fn messages_page_for_sync(
        &self,
        after_id: i64,
        limit: i64,
    ) -> Result<Vec<super::lever_sync::SyncRow<i64>>, DbError> {
        let page = super::lever_sync::clamp_page_rows(limit);
        let sql = format!(
            "SELECT {} FROM messages
             WHERE id > ?1
               AND session_id IN (SELECT id FROM sessions WHERE is_subagent = 0)
             ORDER BY id ASC LIMIT ?2",
            MESSAGE_RAW_COLUMNS.join(", ")
        );
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&sql)?;
        let rows = stmt.query_and_then(params![after_id, page], |row| {
            // `id` is read TWICE — once as the key the caller pages on, once as the
            // column the wire needs. It is the FIRST name in the const, so both reads
            // are the same cell.
            let id = row.get::<_, i64>(0)?;
            let mut cells: Vec<(String, serde_json::Value)> =
                Vec::with_capacity(MESSAGE_RAW_COLUMNS.len());
            for (index, name) in MESSAGE_RAW_COLUMNS.iter().enumerate() {
                // `ValueRef` → `Value` is the ONE conversion that keeps NULL a NULL and
                // an INTEGER an INTEGER. `row.get::<_, Option<String>>` would collapse
                // `id`/`created_at` into strings; `get::<_, String>` would fail on
                // `message_key`, which is NULL for the rows whose key is a tool-call
                // id only sometimes. The positional ladder this avoids is the one
                // `message_row_from` has and the raw form does not — the whole point.
                let value = super::lever_sync::cell(row, index)?;
                cells.push(((*name).to_string(), value));
            }
            Ok((id, cells))
        })?;
        rows.collect()
    }

    /// EVERY column of every `native_messages` row past `(session_id, seq)`, paged —
    /// the Lever total-sync read for the `native_message` kind.
    ///
    /// ⚠ The cursor is a PAIR and not an `id`, because this table has no surrogate
    /// key: its primary key is `(session_id, seq)`, so `after_id` as an `i64` cannot
    /// express "past this row". The keyset is `(session_id > ?1) OR (session_id =
    /// ?1 AND seq > ?2)` — the standard composite keyset — which needs no index of
    /// its own to stay ordered because the PRIMARY KEY already is one.
    ///
    /// Raw columns, and the same reason the two reads above give. THE SUBAGENT EXCLUSION
    /// IS HERE TOO, for the same reason `messages_page_for_sync` states it: this table's
    /// rows are keyed by `session_id` and carry no session kind, so the `sessions` read's
    /// own `is_subagent = 0` cannot reach them — a subagent's native transcript would
    /// otherwise walk straight into the corpus under a session the corpus does not even
    /// contain. `mail.db` remains a separate database file, unreachable by construction
    /// and deferred by lever's v1 anyway (card #37).
    pub fn native_messages_page_for_sync(
        &self,
        after_session_id: &str,
        after_seq: i64,
        limit: i64,
    ) -> Result<Vec<super::lever_sync::SyncRow<(String, i64)>>, DbError> {
        let page = super::lever_sync::clamp_page_rows(limit);
        let sql = format!(
            "SELECT {} FROM native_messages
             WHERE (session_id > ?1 OR (session_id = ?1 AND seq > ?2))
               AND session_id IN (SELECT id FROM sessions WHERE is_subagent = 0)
             ORDER BY session_id ASC, seq ASC LIMIT ?3",
            NATIVE_MESSAGE_RAW_COLUMNS.join(", ")
        );
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&sql)?;
        let rows = stmt.query_and_then(params![after_session_id, after_seq, page], |row| {
            // The composite key, read as a PAIR: `session_id` and `seq` are the first
            // two names in the const, so both reads are the cells the wire also gets.
            let session_id = row.get::<_, String>(0)?;
            let seq = row.get::<_, i64>(1)?;
            let mut cells: Vec<(String, serde_json::Value)> =
                Vec::with_capacity(NATIVE_MESSAGE_RAW_COLUMNS.len());
            for (index, name) in NATIVE_MESSAGE_RAW_COLUMNS.iter().enumerate() {
                let value = super::lever_sync::cell(row, index)?;
                cells.push(((*name).to_string(), value));
            }
            Ok(((session_id, seq), cells))
        })?;
        rows.collect()
    }
}

/// The `messages` table's columns IN DDL ORDER — the raw twin of
/// [`MESSAGE_COLUMNS`], and the same rule: every column, not the six [`MessageRow`]
/// happens to carry today. See [`Db::messages_page_for_sync`] for why a raw form is
/// worth having when no column is dropped yet.
pub(super) const MESSAGE_RAW_COLUMNS: [&str; 6] = [
    "id",
    "session_id",
    "kind",
    "message_key",
    "payload_json",
    "created_at",
];

/// The `native_messages` table's columns IN DDL ORDER, with `(session_id, seq)` —
/// the composite PRIMARY KEY — leading, because that pair is the page cursor and the
/// read maps it positionally. See [`Db::native_messages_page_for_sync`].
pub(super) const NATIVE_MESSAGE_RAW_COLUMNS: [&str; 5] =
    ["session_id", "seq", "role", "content_json", "created_at"];

/// A sync marker's failure, carried into the `DbError`-answering transcript verbs.
///
/// THE CARRIER IS `ToSqlConversionFailure`, and it is `advise.rs:499`'s precedent
/// verbatim: `BoardError` has no variant that holds a `DbError` and `DbError` has no
/// variant that holds a `BoardError`, so the sqlite arm carries the sqlite error it
/// wraps and the other arm rides the one `rusqlite::Error` variant that holds an
/// arbitrary boxed error. Both `From` impls downstream preserve `Display`, so the
/// sentence a caller reads is the marker's own — and a marker failure is a REAL
/// failure here: it means a local write landed and the queue does not know about it.
pub(super) fn lever_marker_error(error: crate::storage::BoardError) -> DbError {
    match error {
        crate::storage::BoardError::Sqlite(error) => DbError::Sqlite(error),
        other => DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(other))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::SessionInfo;
    use std::path::PathBuf;

    fn test_db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::TempDir::new().unwrap();
        let db = Db::open(&dir.path().join("test.db")).unwrap();
        (dir, db)
    }

    fn session(id: &str) -> SessionInfo {
        SessionInfo {
            session_id: id.to_string(),
            cwd: PathBuf::from("/tmp/proj"),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        }
    }

    /// Both transcript reads return EVERY column their table holds, paged, with NULL
    /// staying NULL — the shape check the `sessions` pin does for `sessions`, applied
    /// to the two tables that carry 93.1% of a measured corpus's bytes.
    ///
    /// The expected column set comes from `pragma_table_info` and not from the
    /// const, for the reason the `sessions` pin states: a const and the read that
    /// interpolates it can agree while both are wrong.
    #[test]
    fn both_transcript_read_alls_return_every_column_and_page() {
        let (dir, db) = test_db();
        db.record_session(&session("sess_main")).expect("record");
        for index in 0..3 {
            db.record_message(
                "sess_main",
                "agent-text",
                Some(&format!("k{index}")),
                &format!("payload {index}"),
            )
            .expect("record_message");
        }
        db.record_message("sess_main", "user", None, "no key")
            .expect("record_message");
        for seq in 0..3 {
            db.insert_native_message("sess_main", seq, "user", &format!("ctx {seq}"))
                .expect("insert_native_message");
        }

        // ── `messages`: every column, and the page resumes ─────────────────────
        let page = db
            .messages_page_for_sync(0, 2)
            .expect("messages_page_for_sync");
        assert_eq!(page.len(), 2, "one page, not the transcript");
        assert_eq!(page[0].0, 1, "the keyset is the INTEGER PRIMARY KEY");
        assert_eq!(page[1].0, 2);
        let probe = rusqlite::Connection::open(dir.path().join("test.db")).unwrap();
        let table_columns = |table: &str| {
            let mut stmt = probe
                .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
                .unwrap();
            let mut names: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .map(|name| name.unwrap())
                .collect();
            names.sort();
            names
        };
        let read_columns = {
            let mut names: Vec<String> = page[0].1.iter().map(|(name, _)| name.clone()).collect();
            names.sort();
            names
        };
        assert_eq!(
            read_columns,
            table_columns("messages"),
            "`messages_page_for_sync` must carry EVERY column `messages` holds"
        );
        // The keyless row is the one that proves NULL survives: `message_key` is
        // nullable, and a `get::<_, String>` ladder would fail on it rather than
        // hand over a null.
        //
        // Four rows, ids 1..=4 — the three keyed ones and the keyless one — so this
        // page resumes after id 2 and returns ids 3 and 4.
        let last = db
            .messages_page_for_sync(2, 10)
            .expect("messages_page_for_sync");
        assert_eq!(
            last.iter().map(|(id, _)| *id).collect::<Vec<i64>>(),
            vec![3, 4],
            "the keyset resumes after id 2"
        );
        let key = last[1]
            .1
            .iter()
            .find(|(name, _)| name == "message_key")
            .map(|(_, value)| value.clone());
        assert_eq!(
            key,
            Some(serde_json::Value::Null),
            "the keyless row's `message_key` is NULL — not an empty string, and \
             not an error"
        );

        // ── `native_messages`: the composite keyset ────────────────────────────
        let native = db
            .native_messages_page_for_sync("", -1, 2)
            .expect("native_messages_page_for_sync");
        assert_eq!(native.len(), 2, "one page of the native transcript");
        assert_eq!(
            native[0].0,
            ("sess_main".to_string(), 0),
            "the pair is the key"
        );
        let read_columns = {
            let mut names: Vec<String> = native[0].1.iter().map(|(name, _)| name.clone()).collect();
            names.sort();
            names
        };
        assert_eq!(
            read_columns,
            table_columns("native_messages"),
            "`native_messages_page_for_sync` must carry EVERY column the table holds"
        );
        let tail = db
            .native_messages_page_for_sync("sess_main", 1, 10)
            .expect("native_messages_page_for_sync");
        assert_eq!(
            tail.iter().map(|(key, _)| key.1).collect::<Vec<i64>>(),
            vec![2],
            "the `seq` half of the composite keyset resumes"
        );
        let past_the_end = db
            .native_messages_page_for_sync("sess_main", 99, 10)
            .expect("native_messages_page_for_sync");
        assert!(
            past_the_end.is_empty(),
            "past the end the page is EMPTY, not a repeat"
        );
    }

    /// A SUBAGENT'S TRANSCRIPT DOES NOT REACH THE WIRE — the exclusion the `sessions`
    /// read states, applied to the two tables that actually CARRY the transcript.
    ///
    /// ⚠ **FILTERING `sessions` ALONE EXCLUDES THE PARENT AND NOT THE CHILD'S ROWS.** A
    /// message row carries no session kind: `is_subagent` lives on `sessions`, and the
    /// child's rows live in `messages` keyed by the SUBAGENT's own session id. So a
    /// `sessions_page_for_sync` that drops `is_subagent = 1` removes the child's SESSION
    /// record and leaves every one of its transcript rows in the corpus — the upload
    /// carried exactly what the stated exclusion exists to withhold.
    ///
    /// The fixture is the real shape: one main session and one `is_subagent: true` child,
    /// each with both kinds of transcript row, so a reader that filtered nothing reddens
    /// on both tables and a reader that filtered only `messages` reddens on the other.
    #[test]
    fn a_subagents_transcript_is_excluded_from_both_transcript_reads() {
        let (_dir, db) = test_db();
        let main = SessionInfo {
            session_id: "sess_main".to_string(),
            is_subagent: false,
            ..session("sess_main")
        };
        let child = SessionInfo {
            session_id: "sess_child".to_string(),
            is_subagent: true,
            ..session("sess_child")
        };
        db.record_session(&main).expect("record the main session");
        db.record_session(&child)
            .expect("record the subagent session");
        // THE PREMISE, and the reason this defect is invisible from the `sessions` read:
        // the SESSIONS reader already drops the child, so the corpus's session table is
        // clean — while the child's transcript rows are still there underneath it.
        let synced_sessions: Vec<String> = db
            .sessions_page_for_sync(None, i64::MAX)
            .expect("sessions_page_for_sync")
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(
            synced_sessions,
            vec!["sess_main".to_string()],
            "the `sessions` read-all already excludes the subagent — which is exactly why \
             the leak below is easy to miss"
        );

        for session_id in ["sess_main", "sess_child"] {
            db.record_message(session_id, "agent-text", Some("k1"), "a payload")
                .expect("record_message");
            db.insert_native_message(session_id, 1, "assistant", "{}")
                .expect("insert_native_message");
        }

        let messages = db
            .messages_page_for_sync(0, i64::MAX)
            .expect("messages_page_for_sync");
        let sessions: Vec<&str> = messages
            .iter()
            .map(|(_, cells)| {
                cells
                    .iter()
                    .find(|(name, _)| name == "session_id")
                    .and_then(|(_, value)| value.as_str())
                    .expect("a session_id cell")
            })
            .collect();
        assert_eq!(
            sessions,
            vec!["sess_main"],
            "the main session's row is the ONLY `messages` row on the read-all: the \
             subagent's child row is keyed by the SUBAGENT's session id, so excluding \
             `sessions` does not exclude it"
        );

        let native = db
            .native_messages_page_for_sync("", -1, i64::MAX)
            .expect("native_messages_page_for_sync");
        let native_sessions: Vec<&str> = native
            .iter()
            .map(|((session_id, _), _)| session_id.as_str())
            .collect();
        assert_eq!(
            native_sessions,
            vec!["sess_main"],
            "and the same for `native_messages`, whose rows are keyed by session id too"
        );
    }

    /// The transcript reads are BOUNDED: an absurd limit is the shared bound, and a
    /// zero limit is one row rather than a page that returns nothing forever.
    #[test]
    fn the_transcript_read_alls_are_bounded() {
        let (_dir, db) = test_db();
        db.record_session(&session("sess_main")).expect("record");
        for index in 0..5 {
            db.record_message("sess_main", "user", Some(&format!("k{index}")), "p")
                .expect("record_message");
        }
        assert_eq!(
            super::super::lever_sync::clamp_page_rows(i64::MAX),
            super::super::lever_sync::LEVER_SYNC_PAGE_ROWS,
            "an absurd limit is the BOUND, not `no limit` — `LIMIT -1` in SQLite means \
             \"everything\", so an unclamped value is an unbounded read of the corpus"
        );
        let bounded = db
            .messages_page_for_sync(0, i64::MAX)
            .expect("messages_page_for_sync");
        assert_eq!(
            bounded.len(),
            5,
            "all five, because five is under the bound"
        );
        let zeroed = db
            .messages_page_for_sync(0, 0)
            .expect("a zero limit is clamped to one row");
        assert_eq!(zeroed.len(), 1, "`0` would loop forever returning nothing");
    }
}
