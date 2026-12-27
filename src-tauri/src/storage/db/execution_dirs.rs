//! The session EXECUTION DIRECTORY side table (`session_execution_dirs`) and the
//! three Db verbs that write and read it.
//!
//! WHY A SIDE TABLE AND NOT A COLUMN ON `sessions`: space identity
//! (`sessions.cwd`) and execution directory are DIFFERENT values. The identity
//! drives Space membership, sync links, tenant isolation and persistence; the
//! execution directory drives where native tools and ACP actually run. A directory
//! change must never rewrite `sessions.cwd`, `SessionRow`, `SessionInfo`,
//! `record_session`'s cwd upsert, the Space joins or the Lever sync — so the
//! execution value lives in its own table keyed by session id, with
//! `ON DELETE CASCADE` so deleting a session removes its override.
//!
//! ⚠ CANONICALIZE BEFORE THE LOCK. `set_session_execution_dir` runs
//! `std::fs::canonicalize` BEFORE `self.conn.lock()`: the filesystem probe is the
//! slow part of the write and it does not touch the one shared connection, so it
//! must not hold the mutex. A path that cannot be canonicalized (missing folder)
//! is `DbError::Io` and writes NOTHING.
//!
//! ⚠ THE PANIC-ON-POISON RULE is this unit's own: every
//! `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
//! `rusqlite::Connection`, so these sites panic rather than recover (AGENTS.md —
//! panic when the lock guards ONE shared resource).
//!
//! The table is initialized through [`super::migrations::init_standalone_schemas`]
//! AFTER `lever_dirty` — NOT through `SCHEMA` and NOT through a `gate()` entry:
//! `SCHEMA` is the main batch every existing database already ran, and `gate` is a
//! COLUMN factory for a table that exists. A brand-new table belongs in the
//! standalone seam, beside its own verbs.

use rusqlite::{params, OptionalExtension};

use super::{Db, DbError};

/// Create the side table. Called from `init_standalone_schemas` after
/// `lever_dirty`; idempotent (`IF NOT EXISTS`) so every open re-runs it harmlessly.
pub(super) fn init_schema(conn: &rusqlite::Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_execution_dirs (
             session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
             cwd TEXT NOT NULL
         );",
    )?;
    Ok(())
}

impl Db {
    /// Set (or move) the session's execution directory.
    ///
    /// Returns `Ok(true)` when the session exists and the override was written,
    /// `Ok(false)` for an UNKNOWN session id (a missing row is a no-op, not an
    /// error — the `set_session_archived` dialect). The directory is canonicalized
    /// BEFORE the mutex is taken; a path that cannot be canonicalized is
    /// `DbError::Io` and stores nothing.
    ///
    /// Session existence and the upsert run in ONE `unchecked_transaction`, so a
    /// session deleted between the check and the write cannot leave an orphan
    /// row behind (the foreign key would reject it anyway, but the transaction
    /// makes the check and the write one atomic unit).
    ///
    /// NOT MARKED DIRTY: coding sessions are machine-local and never enter the
    /// Lever corpus.
    pub fn set_session_execution_dir(&self, session_id: &str, cwd: &str) -> Result<bool, DbError> {
        // Canonicalize BEFORE the lock: the filesystem probe is the slow part and
        // it never touches the shared connection.
        let canonical = std::fs::canonicalize(cwd)?;
        let canonical_text = canonical.to_string_lossy().to_string();
        let guard = self.conn.lock().expect("db mutex poisoned");
        let tx = guard.unchecked_transaction()?;
        let exists: i64 = tx.query_row(
            "SELECT COUNT(*) FROM sessions WHERE id = ?1",
            params![session_id],
            |row| row.get(0),
        )?;
        if exists == 0 {
            // Unknown id: nothing was written. ROLL BACK the transaction
            // explicitly (rather than returning `Ok(false)` while the
            // `tx` guard is still alive and its Drop would roll back
            // implicitly) so the "no write happened" claim is a statement
            // about the database, not about a destructor.
            tx.rollback()?;
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO session_execution_dirs (session_id, cwd) VALUES (?1, ?2)
             ON CONFLICT(session_id) DO UPDATE SET cwd = excluded.cwd",
            params![session_id, canonical_text],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Clear the session's execution-directory override, returning `true`
    /// when a row existed. Used by restart rollback to restore the exact
    /// pre-change state (`None` versus a saved directory). An unknown session
    /// id (or a session with no override) returns `Ok(false)` — a missing row
    /// is a no-op, matching the `set_session_execution_dir` dialect.
    pub fn clear_session_execution_dir(&self, session_id: &str) -> Result<bool, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let deleted = guard.execute(
            "DELETE FROM session_execution_dirs WHERE session_id = ?1",
            params![session_id],
        )?;
        Ok(deleted > 0)
    }

    /// The stored execution directory for a session, VERBATIM — `None` when no
    /// side row exists.
    ///
    /// The read does NOT canonicalize or stat the stored text: it returns exactly
    /// what was written. Callers canonicalize/stat before accepting or executing,
    /// so a directory that vanished after the write is the caller's explicit
    /// `FolderMissing`, never a silent fallback to identity.
    ///
    /// `None` here means BOTH "no override" and "unknown session" — use
    /// [`Self::session_execution_dir_or_identity`] when the distinction matters.
    pub fn session_execution_dir(&self, session_id: &str) -> Result<Option<String>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let cwd = guard
            .query_row(
                "SELECT cwd FROM session_execution_dirs WHERE session_id = ?1",
                params![session_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(cwd)
    }

    /// The execution directory a session should run at: the side row when one
    /// exists, otherwise the session's identity cwd (`sessions.cwd`).
    ///
    /// THREE-WAY SEMANTICS, and the reason this is two reads rather than one
    /// scalar `COALESCE`:
    ///
    /// 1. side row present → the stored execution directory (verbatim);
    /// 2. no side row, session exists → the identity cwd;
    /// 3. unknown session → `None`.
    ///
    /// A scalar `COALESCE(side.cwd, sessions.cwd)` cannot express case 3: it
    /// returns NULL only when BOTH are absent, which conflates "no override" with
    /// "unknown session" whenever the identity read is also missing. The fallback
    /// is therefore an explicit second read of `sessions.cwd` for the same id.
    pub fn session_execution_dir_or_identity(
        &self,
        session_id: &str,
    ) -> Result<Option<String>, DbError> {
        if let Some(cwd) = self.session_execution_dir(session_id)? {
            return Ok(Some(cwd));
        }
        let guard = self.conn.lock().expect("db mutex poisoned");
        let identity = guard
            .query_row(
                "SELECT cwd FROM sessions WHERE id = ?1",
                params![session_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(identity)
    }
}
