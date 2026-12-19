//! The Lever sync CURSOR: the two verbs the total-sync engine reads and writes the
//! `lever_sync_state` table through, the ONE page bound every corpus read-all in this
//! unit shares, and the raw-cell shape those read-alls hand back.
//!
//! WHY THIS IS ITS OWN SUBJECT AND NOT A HANDFUL OF LINES IN `sessions.rs`: the
//! cursor is PER-USER, not per-Session, and the page bound is PER-CORPUS-KIND — one
//! constant and one row shape shared by six readers across five files. Neither fact
//! belongs to the `sessions` table, and ADR 0113's split puts each table's queries
//! beside it, which means the `lever_sync_state` table's queries go beside IT.
//!
//! The cursor stores lever's OWN per-user sequence number (the `version` column of
//! the server's `sync_record_versions` table) and never interprets it: "the last
//! version this install saw" is the engine's fact. It is stored RAW here, which is
//! also why nothing in this file converts it to an age, a count or an offset.

use super::{Db, DbError};

/// ONE row of a corpus, as its raw columns: the key the reader pages on, and every
/// column of that row in DDL order as `(name, value)` pairs.
///
/// WHY A TYPE ALIAS AND NOT A STRUCT. The task this serves asked for a type that
/// "CANNOT silently drop a column", and a struct of named fields cannot be that — a
/// struct drops a column by not having a field for it, which is exactly the
/// `SessionRow` defect this corpus read exists to avoid (it carries ten of the
/// `sessions` table's seventeen columns). A `(name, value)` list is the only shape
/// whose completeness is a property of the DATA rather than of a declaration, and the
/// pin that checks it is a runtime assertion against `pragma_table_info`
/// (`the_session_read_all_returns_every_column_the_session_row_drops`), not a
/// compile-time one.
///
/// WHY THE PAIRS AND NOT A `serde_json::Map`: the name order is the DDL's, and
/// `serde_json`'s default map is a `BTreeMap`, which would silently re-sort every
/// row into alphabetical order and destroy that. A `Vec` of pairs keeps the order a
/// reader of the table would expect, and keeps a duplicate name visible instead of
/// collapsing it.
///
/// The key's TYPE differs per kind because each table's primary key does: `String`
/// for `sessions` / `tasks` (`TEXT PRIMARY KEY`), `i64` for `messages` (the
/// `INTEGER PRIMARY KEY` rowid), and a PAIR for the three tables whose key is
/// composite (`native_messages` `(session_id, seq)`, `task_artifacts`
/// `(task_id, key)`, `stages` `(space_path, slug)`).
pub type SyncRow<K> = (K, Vec<(String, serde_json::Value)>);

/// One cell of one raw row: column `index` of `row`, as JSON.
///
/// THE ONE CONVERSION, shared by all six readers — which is why it is here rather
/// than six copies. It exists to keep the SQLite type SYSTEM out of the wire shape
/// rather than to be clever: a `NULL` stays `Null`, an INTEGER stays a number (so
/// `archived`'s `0`/`1` never becomes the string `"0"`), a REAL stays a number, and
/// TEXT stays text. Every one of those four is a column in this corpus, and each of
/// the six readers has at least one nullable column, so a `get::<_, String>`
/// ladder — the shape [`super::rows::session_row_from`] uses — would fail at
/// runtime on the first row whose `title` is NULL.
///
/// A BLOB becomes an ARRAY of numbers rather than a base64 string, and that is a
/// decision rather than a default: nothing in these six tables stores a BLOB, so
/// the arm exists so a future column cannot silently serialise as
/// `Value::String(garbage)`. `Text` is read with `from_utf8_lossy` because SQLite
/// TEXT is not required to be valid UTF-8, and a sync that REFUSED a malformed
/// transcript would be a sync the user could not complete.
pub(super) fn cell(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<serde_json::Value> {
    use rusqlite::types::ValueRef;
    let value = match row.get_ref(index)? {
        ValueRef::Null => serde_json::Value::Null,
        ValueRef::Integer(n) => serde_json::json!(n),
        ValueRef::Real(r) => serde_json::Number::from_f64(r)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        ValueRef::Text(bytes) => {
            serde_json::Value::String(String::from_utf8_lossy(bytes).into_owned())
        }
        ValueRef::Blob(bytes) => {
            serde_json::Value::Array(bytes.iter().map(|byte| serde_json::json!(byte)).collect())
        }
    };
    Ok(value)
}

/// How many rows ONE page of a corpus read-all may return.
///
/// WHY A BOUND AT ALL. A total-sync initial pass walks the whole transcript corpus,
/// and the measured one this design answers holds 85,816 `messages` and 77,196
/// `native_messages` rows across 613 MB of `payload_json` / `content_json`
/// (`lever:docs/research/total-sync-design.md`'s measurement of ONE machine's
/// Archimedes state, 2026-12-14 — NOT a measurement of any particular user's
/// database, and quoted as the size of the corpus class rather than as a figure
/// about this install). A `SELECT` with no `LIMIT` over that is a `Vec` holding
/// 613 MB, assembled before the first byte is encrypted. Every read-all in this
/// unit is bounded by this constant, so the engine pages instead.
///
/// WHY A COUNT AND NOT A BYTE BOUND, when lever's own design bounds by bytes: the
/// bound on the DESKTOP side is a memory bound, not a wire bound. lever's
/// per-sync byte budget is the engine's to compute from the sealed sizes it
/// already has; what storage must guarantee is that one call cannot allocate the
/// corpus. A row-count bound gives that, and it is the same shape
/// `messages_page`'s `limit` already has — so this is a carried convention rather
/// than a new idea in this file.
///
/// 2,000 rows ≈ 3 MB at the measured median payload (1,479 B) and ≈ 130 MB at the
/// measured MAX (129,491 B), so the pathological page is bounded by the corpus
/// rather than by this constant. That is stated rather than tuned: a byte budget
/// would need a size the reader only learns after fetching.
pub(super) const LEVER_SYNC_PAGE_ROWS: i64 = 2_000;

/// The one clamp every corpus read-all applies to its `limit`: a page is between
/// ONE row and [`LEVER_SYNC_PAGE_ROWS`], so a caller passing `0`, a negative or an
/// absurd `i64::MAX` gets a bounded page rather than an empty loop or an unbounded
/// allocation.
///
/// WHY THE BOUND IS NOT SKIPPED WHEN THE CALLER ASKS FOR LESS: a negative bound
/// means "no limit" in SQLite — `LIMIT -1` returns the whole table — so passing a
/// caller's number through unclamped would turn a bug in the engine into the exact
/// unbounded read this constant exists to prevent.
///
/// A FREE FUNCTION and not a method, and that is deliberate rather than incidental:
/// the bound is per CORPUS KIND and shared by six readers in five files, none of
/// which owns it, so it has no natural host — every candidate (`Db`,
/// [`RAW_SESSION_COLUMNS`]'s module) would be a subject that does not exist. It is
/// `pub(super)`, so it is a sibling→sibling helper in the sense `stages.rs`'s slug
/// helpers are, and nothing wider than `db` can name it.
pub(super) fn clamp_page_rows(limit: i64) -> i64 {
    limit.clamp(1, LEVER_SYNC_PAGE_ROWS)
}

impl Db {
    /// The stored sync cursor for `user_key`: `(version, updated_at)`, or `None`
    /// when no cursor row exists yet — a first pairing, which the engine reads as
    /// "start from the beginning" and never as an error.
    pub fn lever_sync_state(&self, user_key: &str) -> Result<Option<(i64, i64)>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let found = match guard.query_row(
            "SELECT version, updated_at FROM lever_sync_state WHERE user_key = ?1",
            rusqlite::params![user_key],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        ) {
            Ok(found) => Some(found),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(e.into()),
        };
        Ok(found)
    }

    /// Advance the stored sync cursor for `user_key` to `version`, stamped `updated_at`.
    ///
    /// An UPSERT, and that is the whole point of the table's primary key: a second
    /// open of the same install writes the same row rather than a second one. The
    /// version is stored as handed over — this verb does NOT compare it against the
    /// stored one, and a caller that needs the comparison owes it [`Self::
    /// advance_lever_sync_state`], which is the compare-and-set the pull loop's
    /// persist goes through so a stale pass cannot rewind the stored position.
    /// (The old doc here claimed the comparison was unnecessary because "monotonic"
    /// is the engine's invariant; two overlapping passes broke that invariant from
    /// inside the engine, and the carried-page arm of the persist bypassed the only
    /// guard that existed.)
    pub fn set_lever_sync_state(
        &self,
        user_key: &str,
        version: i64,
        updated_at: i64,
    ) -> Result<(), DbError> {
        self.conn.lock().expect("db mutex poisoned").execute(
            "INSERT INTO lever_sync_state (user_key, version, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(user_key) DO UPDATE SET
               version = excluded.version,
               updated_at = excluded.updated_at",
            rusqlite::params![user_key, version, updated_at],
        )?;
        Ok(())
    }

    /// Advance the stored sync cursor for `user_key` to `version` ONLY when `version`
    /// is not BEHIND the stored one — a COMPARE-AND-SET, and the pull loop's persist
    /// goes through this verb rather than [`Self::set_lever_sync_state`].
    ///
    /// WHY THE COMPARE LIVES HERE AND NOT ONLY IN THE ENGINE. `set_lever_sync_state`
    /// is a plain UPSERT and compares nothing, which is correct for a writer that
    /// KNOWS it is ahead — but the pull loop's persist runs per page, and two
    /// overlapping passes each read the stored cursor once at the top. The older pass
    /// starts from an older position, its first page CARRIES records, and the carried
    /// arm of the persist stored its older `next_cursor` over the newer one the newer
    /// pass had already written: the stored cursor went BACKWARD, the next pass
    /// re-pulled the range between the two, and four of the six kinds have no conflict
    /// rule at all — they were blind-overwritten on the re-pull. A compare inside the
    /// verb closes that hole for EVERY caller, not just the one that remembers.
    ///
    /// THE ANSWER IS "REFUSED, NOT ERRORED": a stale write is not a failure of the
    /// database, it is the guard doing its job, so the verb returns `Ok(())` with the
    /// row untouched and the caller's local position is free to move on. An EQUAL
    /// write lands — the same value twice is lever's own caught-up answer and is not a
    /// rewind — and a first write (no row yet) lands unconditionally.
    pub fn advance_lever_sync_state(
        &self,
        user_key: &str,
        version: i64,
        updated_at: i64,
    ) -> Result<(), DbError> {
        self.conn.lock().expect("db mutex poisoned").execute(
            "INSERT INTO lever_sync_state (user_key, version, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(user_key) DO UPDATE SET
               version = excluded.version,
               updated_at = excluded.updated_at
             WHERE lever_sync_state.version <= excluded.version",
            rusqlite::params![user_key, version, updated_at],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    /// The new-table claim's SECOND half, from the other side: `lever_sync_state`
    /// appears in `SCHEMA` exactly ONCE, and no `gate(` call in `db/mod.rs` names it.
    ///
    /// WHY THIS LIVES HERE AND NOT ONLY IN `db/tests/open.rs`: that file's pin names
    /// its tables in a HAND-MAINTAINED list (`tasks`, `task_sessions`,
    /// `task_artifacts`, `workflow_runs`, `chat_sessions`, `stages`) and its own
    /// comment says the list grows as tables arrive — so a table added after it can
    /// pass every assertion there while `SCHEMA` grows a SECOND `CREATE TABLE` for
    /// the same name, which `execute_batch` would turn into a hard open failure on
    /// every existing database. This is the arm that catches that, on the table this
    /// change adds. It reads `SCHEMA` through the same `include_str!` instrument the
    /// parent's pin uses, so it cannot drift from the file it talks about.
    ///
    /// SHOWN RED, once per arm, and both reverted: a second `CREATE TABLE IF NOT
    /// EXISTS lever_sync_state` fails the first assertion (left 2, right 1), and a
    /// `gate(&mut conn, "lever_sync_state", "version", …)` call fails the second
    /// (left 1, right 0).
    #[test]
    fn lever_sync_state_rides_the_schema_batch_once_and_names_no_gate() {
        let source: &str = include_str!("mod.rs");
        let statement = "CREATE TABLE IF NOT EXISTS lever_sync_state";
        assert_eq!(
            source.matches(statement).count(),
            1,
            "`{statement}` must appear EXACTLY ONCE in this file — a second copy is a \
             `CREATE TABLE … already exists` on the next open of every existing \
             database, because `SCHEMA` runs as ONE `execute_batch`"
        );
        let gated = "gate(&mut conn, \"lever_sync_state\"";
        assert_eq!(
            source.matches(gated).count(),
            0,
            "`lever_sync_state` is a NEW TABLE, not a new column — it must not appear \
             in a `gate(` call ({gated}). `gate` is a factory for a COLUMN on a table \
             an existing database already holds; this table arrives whole from `SCHEMA` \
             and `IF NOT EXISTS` already covers the re-open"
        );
    }

    /// The page bound is a bound: a negative and an absurd limit both land inside
    /// `[1, LEVER_SYNC_PAGE_ROWS]`, because SQLite reads `LIMIT -1` as "no limit".
    #[test]
    fn the_page_bound_clamps_both_ways() {
        assert_eq!(super::clamp_page_rows(-1), 1, "`-1` floors at one row");
        assert_eq!(super::clamp_page_rows(0), 1, "`0` floors at one row");
        assert_eq!(
            super::clamp_page_rows(i64::MAX),
            super::LEVER_SYNC_PAGE_ROWS,
            "an absurd limit is the BOUND"
        );
        assert_eq!(
            super::clamp_page_rows(500),
            500,
            "a limit under the bound passes through unchanged"
        );
    }
}
