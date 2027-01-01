//! The session CONTEXT DIRECTORY side table (`session_context_dirs`) and the
//! three Db verbs that write and read it.
//!
//! WHY A SEPARATE SIDE TABLE AND NOT A COLUMN ON `sessions`, and why not
//! `session_execution_dirs`: space identity (`sessions.cwd`), execution
//! directory (`session_execution_dirs`) and Git/Sidebar CONTEXT directory are
//! THREE different values. The context directory drives what the Git sidebar
//! shows and which repository the session's worktree tools operate on; it never
//! drives where native tools or ACP actually run. A context change must never
//! rewrite `sessions.cwd`, `session_execution_dirs`, `StartEnv.execution_cwd`,
//! the ACP process cwd, or the shell cwd — so the context value lives in its own
//! table keyed by session id, with `ON DELETE CASCADE` so deleting a session
//! removes its override.
//!
//! ⚠ CANONICALIZE BEFORE THE LOCK. `set_session_context_dir` runs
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
//! AFTER `execution_dirs` — NOT through `SCHEMA` and NOT through a `gate()` entry:
//! `SCHEMA` is the main batch every existing database already ran, and `gate` is a
//! COLUMN factory for a table that exists. A brand-new table belongs in the
//! standalone seam, beside its own verbs.
//!
//! There is NO identity fallback on this table: `session_context_dir` answers
//! `None` when no side row exists, for BOTH "no override" and "unknown session".
//! The context directory is metadata only — absence means "no context override",
//! never "the identity cwd". Callers that need a fallback make that choice
//! explicitly.

use rusqlite::{params, OptionalExtension};

use super::{Db, DbError};

/// Create the side table. Called from `init_standalone_schemas` after
/// `execution_dirs`; idempotent (`IF NOT EXISTS`) so every open re-runs it
/// harmlessly.
pub(super) fn init_schema(conn: &rusqlite::Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_context_dirs (
             session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
             cwd TEXT NOT NULL
         );",
    )?;
    Ok(())
}

impl Db {
    /// Set (or move) the session's context directory.
    ///
    /// Returns `Ok(true)` when the session exists and the override was written,
    /// `Ok(false)` for an UNKNOWN session id (a missing row is a no-op, not an
    /// error — the `set_session_execution_dir` dialect). The directory is
    /// canonicalized BEFORE the mutex is taken; a path that cannot be
    /// canonicalized is `DbError::Io` and stores nothing.
    ///
    /// Session existence and the upsert run in ONE `unchecked_transaction`, so a
    /// session deleted between the check and the write cannot leave an orphan
    /// row behind (the foreign key would reject it anyway, but the transaction
    /// makes the check and the write one atomic unit).
    ///
    /// THIS WRITES ONLY `session_context_dirs`. It never calls
    /// `change_execution_directory`, never mutates `sessions.cwd`, and never
    /// touches `session_execution_dirs`.
    ///
    /// NOT MARKED DIRTY: coding sessions are machine-local and never enter the
    /// Lever corpus.
    pub fn set_session_context_dir(&self, session_id: &str, cwd: &str) -> Result<bool, DbError> {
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
            "INSERT INTO session_context_dirs (session_id, cwd) VALUES (?1, ?2)
             ON CONFLICT(session_id) DO UPDATE SET cwd = excluded.cwd",
            params![session_id, canonical_text],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Clear the session's context-directory override, returning `true`
    /// when a row existed. An unknown session id (or a session with no override)
    /// returns `Ok(false)` — a missing row is a no-op, matching the
    /// `set_session_context_dir` dialect.
    pub fn clear_session_context_dir(&self, session_id: &str) -> Result<bool, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let deleted = guard.execute(
            "DELETE FROM session_context_dirs WHERE session_id = ?1",
            params![session_id],
        )?;
        Ok(deleted > 0)
    }

    /// The stored context directory for a session, VERBATIM — `None` when no
    /// side row exists.
    ///
    /// The read does NOT canonicalize or stat the stored text: it returns exactly
    /// what was written. Callers canonicalize/stat before accepting or using,
    /// so a directory that vanished after the write is the caller's explicit
    /// error, never a silent fallback to identity.
    ///
    /// `None` here means BOTH "no override" and "unknown session" — there is no
    /// identity fallback on this table (unlike `session_execution_dir_or_identity`).
    pub fn session_context_dir(&self, session_id: &str) -> Result<Option<String>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let cwd = guard
            .query_row(
                "SELECT cwd FROM session_context_dirs WHERE session_id = ?1",
                params![session_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(cwd)
    }
}
