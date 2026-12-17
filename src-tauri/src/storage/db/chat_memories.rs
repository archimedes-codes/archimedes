//! The Chat tenant's MEMORY (`chat_memories`): the caps the digest and the write
//! share, the row the verbs answer with, and the five scoped verbs.
//!
//! The table's SHAPE — four columns, no foreign key, no `CHECK`, and an index that
//! is the read's `ORDER BY` — is argued in `super`'s `SCHEMA` batch, above the DDL,
//! and this file is deliberately NOT a second copy of that argument. What belongs
//! HERE is the shape the batch cannot carry:
//!
//! - **The scope is `workspace_key` and nothing else.** One store per Chat tenant
//!   installation, so "a memory written in one chat is present in a different chat
//!   started after a restart" is true BY CONSTRUCTION rather than by a lookup that
//!   can miss. There is NO `session_id` column and NO `space_path` column, and
//!   there is **NO unscoped verb**: all five verbs below take the key first, which
//!   is the tenant boundary expressed in the type system rather than in a review —
//!   a caller that cannot resolve a Chat workspace cannot read or write a memory,
//!   and cannot even spell the call.
//! - **What the table does NOT carry:** no cascade off `sessions(id)` (a memory
//!   outlives the chat that learned it — that is the feature, and the pin is
//!   `tests/chat_memories.rs`'s no-cascade test), no `archived` flag, no
//!   `updated_at` (an edit writes the body in place and keeps the row's own birth
//!   time, so editing a memory cannot silently reorder the digest), and no
//!   per-session or per-Space narrowing of any kind.
//! - **Where the caps are enforced, and why only here.** `agent/retention.rs`
//!   prunes `is_subagent = 1` rows and would never see this table, the engine caps
//!   no prompt text, and `body` is `TEXT NOT NULL` with no `CHECK`. So the row cap
//!   and the byte cap are owned by the two write verbs below and nowhere else:
//!   `MAX_CHAT_MEMORIES` and `MAX_CHAT_MEMORY_BYTES` are `pub const` so the
//!   composer (Task 3's digest) and the panel's counter read the SAME numbers
//!   rather than keeping a second copy that can drift.

// WHY THIS FILE PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule):
// every `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
// `rusqlite::Connection` — a single, shared resource a panic mid-transaction
// can leave genuinely unusable — so these sites panic rather than recover.

use archimedes_codes_harness::clock::now_ms;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::{Db, DbError};

// The three caps are inherent ASSOCIATED CONSTS on `Db`, not free module items, and
// the reason is one line of precedent: `Db::MAX_ARTIFACT_MARKDOWN_BYTES` (in
// `db/artifacts.rs`) is read by `commands/tasks.rs` as `Db::MAX_ARTIFACT_…` — the
// command layer imports no sibling, it names the type whose table the number caps.
// `Db` is re-exported through both hops already, so an associated const needs NO
// third `pub use` line to be reachable, which is what keeps `super`'s ledger row at
// a two-line rise. They stay `usize`, the type a length comparison and a serde
// field count want, and the one binding that needs an integer casts once at the
// `LIMIT` parameter inside `add_chat_memory`.
impl Db {
    /// How many memories one Chat workspace may hold (D9).
    ///
    /// The digest renders the newest `MAX_CHAT_MEMORIES` rows and the panel lists
    /// the same set, so one number serves both — and `add_chat_memory` enforces it
    /// at the WRITE, which is the only place that can: retention prunes subagent
    /// transcripts and never looks here, and nothing in the engine caps prompt
    /// text. A `pub const` rather than a literal in each caller so the composer and
    /// the write cannot drift apart on the figure.
    pub const MAX_CHAT_MEMORIES: usize = 20;

    /// The byte cap on ONE memory's body.
    ///
    /// A memory is a fact in a sentence, not a document — "the deploy key lives in
    /// 1Password", not a 400-line pasted log — so the cap is small on purpose: it
    /// is what keeps one careless `remember` from crowding nineteen others out of
    /// the digest, and what keeps the digest's size bounded by a multiplication
    /// (`MAX_CHAT_MEMORIES * MAX_CHAT_MEMORY_BYTES`) rather than by luck. The
    /// refusal names the cap AND the actual length, the way
    /// `Db::write_artifact`'s `ArtifactTooLarge` does, because a refusal that only
    /// says "too large" sends the caller back to guess.
    pub const MAX_CHAT_MEMORY_BYTES: usize = 256;

    /// The byte ceiling the RENDERED digest is held to once it exists (D9).
    ///
    /// Held here, with the other two, so all three figures live in one file rather
    /// than one in storage and two in the composer. The composer is the consumer
    /// and it is a later task's edit; declaring the number here means the digest's
    /// three bounds are readable together and that a change to any one of them is
    /// visible beside the other two.
    pub const MAX_CHAT_MEMORY_DIGEST_BYTES: usize = 2048;
}

/// One stored memory.
///
/// `workspace_key` is deliberately NOT a field: it is the SCOPE, and a caller
/// holding it already knows it, so carrying it on the row would offer a second
/// spelling of a fact the verbs already take as an argument — and the digest would
/// then hold rows whose scope it had to check rather than rows it had asked for.
/// Declared HERE rather than in `rows.rs`, following [`super::chat_sessions`]'s
/// `ChatSessionRecord`, which declares its own record in its sibling: the shape is
/// the subject's, and the subject is this file. `#[serde(rename_all = "camelCase")]`
/// is what the panel's `ChatMemoryRow` mirror in `src/lib/tauri/types.ts` reads —
/// the same convention, and the same declaration order, as that record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMemoryRow {
    pub id: i64,
    pub body: String,
    pub created_at: i64,
}

// The two-hop widening (`pub use` in `db/mod.rs`, then this name in
// `storage/mod.rs`'s `pub use db::{…}`) is what makes [`ChatMemoryRow`] nameable
// outside `storage/`: `mod db;` is PRIVATE there, so a `pub` item in a private
// sibling is unreachable past `storage/` without both lines. Once it IS reachable
// it is exported from the lib crate, which is why `dead_code` cannot fire on it and
// why no `allow(dead_code)` belongs in this file.
impl Db {
    /// The two PURE refusals both write verbs run, BEFORE the lock.
    ///
    /// Refusals before the lock, in the shape `Db::write_artifact` states: a
    /// rejection then touches no connection at all, so the "a rejection writes
    /// NOTHING" rule holds for every door and not only for the command's.
    ///
    /// A refusal rather than a clean, for the reason `Db::require_title`'s history
    /// in `db/artifacts.rs` gives: silently rewriting what the caller asked to
    /// store is a lie about a row the caller then believes it wrote. And
    /// `io::Error::other` rather than a new `DbError` variant, because `DbError`'s
    /// three variants are all `#[from]` conversions from a LIBRARY failure and a
    /// fourth would be the first hand-constructed one — the same ruling
    /// `db/workflow_runs.rs`'s `workflow_run_step` makes, in the same words.
    fn chat_memory_body(body: &str) -> Result<(), DbError> {
        if body.trim().is_empty() {
            return Err(DbError::Io(std::io::Error::other(
                "chat memory: the body is empty — a memory is a fact in a sentence",
            )));
        }
        if body.len() > Self::MAX_CHAT_MEMORY_BYTES {
            return Err(DbError::Io(std::io::Error::other(format!(
                "chat memory: body is {} bytes, which exceeds the {} byte cap \
                 (MAX_CHAT_MEMORY_BYTES) — a memory is a fact, not a document",
                body.len(),
                Self::MAX_CHAT_MEMORY_BYTES
            ))));
        }
        Ok(())
    }

    /// Store one memory under `workspace_key` and answer with the row as written.
    ///
    /// THE ROW CAP IS ENFORCED IN THE SAME LOCK ACQUISITION as the insert, and
    /// that is the whole reason this is not `INSERT`-then-a-second-call: the cap's
    /// purpose is that the digest never renders more than `MAX_CHAT_MEMORIES`, and
    /// a second acquisition would leave a window in which a burst of writes had
    /// pushed the scope over cap and the trim had not yet run. Eviction is by the
    /// read's own order (`created_at DESC, id DESC`), so what survives is the
    /// newest `MAX_CHAT_MEMORIES` and what goes is the oldest — the same rows the
    /// digest would have shown.
    ///
    /// The returned row's `id` is read back with `last_insert_rowid()` on the SAME
    /// guard as the insert: a second `SELECT … ORDER BY created_at DESC LIMIT 1`
    /// would answer correctly only while the clock distinguishes the write from
    /// the row before it, and two memories written inside one millisecond are two
    /// rows.
    pub fn add_chat_memory(
        &self,
        workspace_key: &str,
        body: &str,
    ) -> Result<ChatMemoryRow, DbError> {
        Self::chat_memory_body(body)?;
        // Single shared `rusqlite::Connection` — panic on poison.
        let guard = self.conn.lock().expect("db mutex poisoned");
        let created_at = now_ms();
        guard.execute(
            "INSERT INTO chat_memories (workspace_key, body, created_at) VALUES (?1, ?2, ?3)",
            params![workspace_key, body, created_at],
        )?;
        let id = guard.last_insert_rowid();
        guard.execute(
            "DELETE FROM chat_memories WHERE workspace_key = ?1 AND id NOT IN ( \
                 SELECT id FROM chat_memories WHERE workspace_key = ?1 \
                 ORDER BY created_at DESC, id DESC LIMIT ?2 )",
            params![workspace_key, Self::MAX_CHAT_MEMORIES as i64],
        )?;
        Ok(ChatMemoryRow {
            id,
            body: body.to_string(),
            created_at,
        })
    }

    /// Every memory of one workspace, NEWEST FIRST.
    ///
    /// Newest first is BOTH orders this read serves — the digest renders the
    /// newest `MAX_CHAT_MEMORIES` in that order (D9) and the panel lists rows in
    /// it — so one query and one `ORDER BY` (which is the index's, so the read is
    /// a scan and not a sort) serve both and neither can drift from the other.
    /// The `id DESC` tie-break is what makes two rows written in the same
    /// millisecond order the same way twice.
    pub fn list_chat_memories(&self, workspace_key: &str) -> Result<Vec<ChatMemoryRow>, DbError> {
        // Single shared `rusqlite::Connection` — panic on poison.
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(
            "SELECT id, body, created_at FROM chat_memories WHERE workspace_key = ?1 \
             ORDER BY created_at DESC, id DESC",
        )?;
        let rows = stmt
            .query_map(params![workspace_key], |row| {
                Ok(ChatMemoryRow {
                    id: row.get(0)?,
                    body: row.get(1)?,
                    created_at: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Rewrite one memory's body IN PLACE, and answer with the row as it now reads
    /// — or `None` when no row matched.
    ///
    /// THE `workspace_key` PREDICATE IS THE SCOPE CHECK, and it is the reason this
    /// verb is `Option` rather than a bare `bool`: a row in another scope is
    /// INVISIBLE, not editable, and the caller turns `None` into a not-found —
    /// never into a silent insert, which is the shape that would let an edit of a
    /// row someone else owns create a row the caller does own.
    ///
    /// `created_at` is left alone on purpose: an edit is not a creation, and moving
    /// the row would silently reorder the digest every time the user fixed a
    /// typo. `updated_at` is deliberately NOT a column (see the module header) —
    /// the row's identity is its own and the only thing that moves is `body`.
    pub fn update_chat_memory(
        &self,
        workspace_key: &str,
        id: i64,
        body: &str,
    ) -> Result<Option<ChatMemoryRow>, DbError> {
        Self::chat_memory_body(body)?;
        // Single shared `rusqlite::Connection` — panic on poison.
        let guard = self.conn.lock().expect("db mutex poisoned");
        let changed = guard.execute(
            "UPDATE chat_memories SET body = ?3 WHERE workspace_key = ?1 AND id = ?2",
            params![workspace_key, id, body],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        let row = guard.query_row(
            "SELECT body, created_at FROM chat_memories WHERE workspace_key = ?1 AND id = ?2",
            params![workspace_key, id],
            |row| {
                Ok(ChatMemoryRow {
                    id,
                    body: row.get(0)?,
                    created_at: row.get(1)?,
                })
            },
        )?;
        Ok(Some(row))
    }

    /// Forget one memory of one workspace, answering whether there was one to
    /// forget.
    ///
    /// `false` for an id that was never there AND for an id belonging to another
    /// scope, for the same reason `update_chat_memory` answers `None`: the
    /// predicate is the scope check, and a caller that cannot see the row must not
    /// be told which of the two absences it hit.
    pub fn delete_chat_memory(&self, workspace_key: &str, id: i64) -> Result<bool, DbError> {
        // Single shared `rusqlite::Connection` — panic on poison.
        let changed = self.conn.lock().expect("db mutex poisoned").execute(
            "DELETE FROM chat_memories WHERE workspace_key = ?1 AND id = ?2",
            params![workspace_key, id],
        )?;
        Ok(changed > 0)
    }

    /// Forget every memory of one workspace, answering how many went.
    ///
    /// The count is the panel's own answer to "what did I just clear", and it is a
    /// count of ROWS REMOVED rather than of rows seen beforehand, so a concurrent
    /// clear cannot report a number the user's click did not cause. Other scopes
    /// are untouched — the predicate is the same predicate every verb here carries.
    pub fn clear_chat_memories(&self, workspace_key: &str) -> Result<usize, DbError> {
        // Single shared `rusqlite::Connection` — panic on poison.
        let removed = self.conn.lock().expect("db mutex poisoned").execute(
            "DELETE FROM chat_memories WHERE workspace_key = ?1",
            params![workspace_key],
        )?;
        Ok(removed)
    }
}
