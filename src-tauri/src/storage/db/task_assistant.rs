//! Per-Space Task Assistant sidecar session tracking (`task_assistant_sessions`).
//!
//! Task Assistant sessions run in the Space's own `cwd` (so read-only codebase
//! tools can inspect the repository), but stay isolated from the main Spaces
//! sidebar session list and from coding-session resume. This sibling owns the
//! marker rows that list them per Space, exclude them from `list_sessions` /
//! `session_recency`, and guard cross-resume in both directions.

// WHY THIS FILE PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule):
// every `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
// `rusqlite::Connection` — a single, shared resource a panic mid-transaction
// can leave genuinely unusable — so these sites panic rather than recover.

use std::collections::HashSet;

use archimedes_codes_harness::clock::now_ms;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::seams::space_key;
use super::{Db, DbError};

/// One recorded Task Assistant sidecar session for a Space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskAssistantSessionRecord {
    pub session_id: String,
    pub space_path: String,
    pub created_at: i64,
    pub title: Option<String>,
}

impl Db {
    /// Record a Task Assistant sidecar session for `space_path`.
    pub fn record_task_assistant_session(
        &self,
        session_id: &str,
        space_path: &str,
    ) -> Result<(), DbError> {
        let key = space_key(space_path).unwrap_or_else(|| space_path.to_string());
        // Single shared `rusqlite::Connection` — panic on poison.
        self.conn.lock().expect("db mutex poisoned").execute(
            "INSERT INTO task_assistant_sessions (session_id, space_path, created_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(session_id) DO UPDATE SET space_path = excluded.space_path",
            params![session_id, key, now_ms()],
        )?;
        Ok(())
    }

    /// List Task Assistant sessions for one Space, newest first, joined with any
    /// generated session title from `sessions`.
    pub fn list_task_assistant_sessions(
        &self,
        space_path: &str,
    ) -> Result<Vec<TaskAssistantSessionRecord>, DbError> {
        let key = space_key(space_path).unwrap_or_else(|| space_path.to_string());
        // Single shared `rusqlite::Connection` — panic on poison.
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(
            "SELECT tas.session_id, tas.space_path, tas.created_at, s.title
             FROM task_assistant_sessions tas
             LEFT JOIN sessions s ON s.id = tas.session_id
             WHERE tas.space_path = ?1
             ORDER BY tas.created_at DESC, tas.session_id DESC",
        )?;
        let rows = stmt
            .query_map(params![key], |row| {
                Ok(TaskAssistantSessionRecord {
                    session_id: row.get(0)?,
                    space_path: row.get(1)?,
                    created_at: row.get(2)?,
                    title: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Every session id recorded as a Task Assistant sidecar session across all
    /// Spaces. Used to hide Task Assistant sessions from the main Spaces sidebar
    /// (`list_sessions`) and from `session_recency`.
    pub fn task_assistant_session_ids(&self) -> Result<HashSet<String>, DbError> {
        // Single shared `rusqlite::Connection` — panic on poison.
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare("SELECT session_id FROM task_assistant_sessions")?;
        let ids = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<HashSet<_>, _>>()?;
        Ok(ids)
    }

    /// Return the Space path owning `session_id` iff it is a recorded Task
    /// Assistant session (`None` otherwise).
    pub fn task_assistant_session_space(
        &self,
        session_id: &str,
    ) -> Result<Option<String>, DbError> {
        // Single shared `rusqlite::Connection` — panic on poison.
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard
            .prepare("SELECT space_path FROM task_assistant_sessions WHERE session_id = ?1")?;
        match stmt.query_row(params![session_id], |row| row.get::<_, String>(0)) {
            Ok(space) => Ok(Some(space)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}
