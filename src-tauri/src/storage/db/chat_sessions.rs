//! Chat Client Mode session tracking (`chat_sessions`).
//!
//! A Chat session is a THIRD narrowed session tenant (beside the Task Assistant
//! sidecar and the Mail sidecar): a real session with a real transcript that must
//! stay invisible to the Spaces sidebar and unresumable through the coding path.
//! This sibling owns the marker rows that make that claim answerable.
//!
//! The table is the Task Assistant's SHAPE, not Mail's — it lives in
//! `archimedes.db` with `REFERENCES sessions(id) ON DELETE CASCADE`, so a marker
//! cannot outlive the Session it describes, cannot drift from it, and needs no
//! hand-written cleanup. What it does NOT carry is a `space_path`: a Task
//! Assistant session runs IN a Space, so the Space is what lists it, while a Chat
//! session runs in its own private directory and belongs to no Space. Its cwd is
//! therefore the tenant filter's business, not this table's (see
//! [`super::tenant_filter`]).

// WHY THIS FILE PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule):
// every `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
// `rusqlite::Connection` — a single, shared resource a panic mid-transaction
// can leave genuinely unusable — so these sites panic rather than recover.

use std::collections::HashSet;

use fulcrum_harness::clock::now_ms;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::{Db, DbError};

/// One recorded Chat session, joined with any generated title and archive flag
/// from `sessions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSessionRecord {
    pub session_id: String,
    pub created_at: i64,
    pub title: Option<String>,
    #[serde(default)]
    pub archived: bool,
}

impl Db {
    /// Record a Chat session.
    ///
    /// IDEMPOTENT, and idempotent in the direction that matters: the conflict arm
    /// re-states the row's OWN `created_at` rather than taking `excluded`, so
    /// resuming an existing Chat session re-records it without moving it. The list
    /// is ordered by `created_at`, so a `DO UPDATE SET created_at = excluded
    /// .created_at` would jump every resumed session to the top of the user's
    /// list — a resume is not a creation.
    pub fn record_chat_session(&self, session_id: &str) -> Result<(), DbError> {
        // Single shared `rusqlite::Connection` — panic on poison.
        self.conn.lock().expect("db mutex poisoned").execute(
            "INSERT INTO chat_sessions (session_id, created_at) VALUES (?1, ?2)
             ON CONFLICT(session_id) DO UPDATE SET created_at = chat_sessions.created_at",
            params![session_id, now_ms()],
        )?;
        Ok(())
    }

    /// Every Chat session, newest first, joined with any generated session title
    /// from `sessions`.
    ///
    /// The `LEFT JOIN` is what keeps a marker row readable in the window where the
    /// `sessions` row it names has no title yet (a session recorded before the
    /// naming pass runs); the marker is the durable fact and the title is the
    /// decoration, exactly as `list_task_assistant_sessions` reads it.
    pub fn list_chat_sessions(&self) -> Result<Vec<ChatSessionRecord>, DbError> {
        // Single shared `rusqlite::Connection` — panic on poison.
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(
            "SELECT cs.session_id, cs.created_at, s.title, COALESCE(s.archived, 0)
             FROM chat_sessions cs
             LEFT JOIN sessions s ON s.id = cs.session_id
             ORDER BY cs.created_at DESC, cs.session_id DESC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ChatSessionRecord {
                    session_id: row.get(0)?,
                    created_at: row.get(1)?,
                    title: row.get(2)?,
                    archived: row.get::<_, i64>(3)? != 0,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Every session id recorded as a Chat session. The Chat tenant's exclusion
    /// evidence — the [`super::tenant_filter::TenantFilter`] this feeds is what
    /// hides these sessions from the Spaces sidebar and from `session_recency`.
    pub fn chat_session_ids(&self) -> Result<HashSet<String>, DbError> {
        // Single shared `rusqlite::Connection` — panic on poison.
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare("SELECT session_id FROM chat_sessions")?;
        let ids = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<HashSet<_>, _>>()?;
        Ok(ids)
    }

    /// `chat_session_ids` UNIONED with every `scratchpad_sessions` marker —
    /// the Chat TENANT as `push_config_update` needs it (Greptile #271,
    /// security). A Scratchpad (Chat's OR a Space's) carries a
    /// `scratchpad_sessions` row and NO `chat_sessions` one, so a
    /// `chat_sessions`-only lookup reads it as an ordinary coding session and
    /// routes the GLOBAL `file_policy` to its Worker — replacing the narrowed
    /// Chat policy that Settings → Chat owns, and under the default global
    /// policy REMOVING Chat's restricted file reads. Unioned here (not in the
    /// caller) because the question is "which sessions run the Chat tenant's
    /// toolset and policy?", and the marker is what answers it.
    pub fn chat_session_ids_with_scratchpads(&self) -> Result<HashSet<String>, DbError> {
        let mut ids = self.chat_session_ids()?;
        ids.extend(self.scratchpad_session_ids()?);
        Ok(ids)
    }
}
