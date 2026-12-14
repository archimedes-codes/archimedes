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

use archimedes_codes_harness::clock::now_ms;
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

    /// `chat_session_ids` UNIONED with the CHAT-SCRATCHPAD markers of ONE named
    /// workspace — the Chat TENANT as `push_config_update` needs it (Greptile #271,
    /// security). A Chat Scratchpad carries a `scratchpad_sessions` marker and NO
    /// `chat_sessions` one, so a `chat_sessions`-only lookup reads it as an
    /// ordinary coding session and routes the GLOBAL `file_policy` to its Worker —
    /// replacing the narrowed Chat policy that Settings → Chat owns, and under the
    /// default global policy REMOVING Chat's restricted file reads. Unioned here
    /// (not in the caller) because the question is "which sessions run the Chat
    /// tenant's toolset and policy?", and the marker is what answers it.
    ///
    /// THE WORKSPACE ARGUMENT IS THE SCOPE, and the round-1 version of this method
    /// had none: it unioned [`Self::scratchpad_session_ids`], which is
    /// `SELECT session_id FROM scratchpad_sessions` with NO predicate, so a Space
    /// Scratchpad's marker joined the set too and the Settings push replaced that
    /// Worker's GLOBAL policy with `settings.chat`'s — the direction depending on
    /// which of the two is narrower, and either way overriding a design choice
    /// (`start_scratchpad_session` starts a Space Scratchpad on
    /// `SessionStartOverrides::default_main()` with no `file_policy`, on purpose).
    /// The filter is per-MARKER, not per-table: the caller passes the workspace
    /// the Chat Scratchpad claimed its marker with, so both kinds of marker are
    /// in the table and only the Chat one joins the tenant.
    ///
    /// The argument is ALREADY a stored `scratchpad_sessions.space_path` KEY —
    /// exactly what `Db::claim_scratchpad_session` wrote for this tenant — and is
    /// used VERBATIM, with no second `space_key` pass. Double-canonicalizing would
    /// be idempotent on a path that exists and would SILENTLY EMPTY the set on one
    /// that does not (a moved Space, a deleted one), which is the failure mode
    /// `Db::scratchpad_session_space`'s docblock rules out for the same reason: an
    /// id's marker outlives its directory. Compare
    /// [`Self::list_scratchpad_sessions`], whose input IS a path and so must be
    /// re-keyed.
    pub fn chat_scratchpad_session_ids(
        &self,
        chat_workspace_key: &str,
    ) -> Result<HashSet<String>, DbError> {
        // Single shared `rusqlite::Connection` — panic on poison.
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt =
            guard.prepare("SELECT session_id FROM scratchpad_sessions WHERE space_path = ?1")?;
        let ids = stmt
            .query_map(params![chat_workspace_key], |row| row.get::<_, String>(0))?
            .collect::<Result<HashSet<_>, _>>()?;
        Ok(ids)
    }

    /// [`Self::chat_session_ids`] UNIONED with the Chat Scratchpad markers of
    /// `chat_workspace_key` — see that method for why the union is scoped to one
    /// workspace and not to the whole `scratchpad_sessions` table.
    pub fn chat_session_ids_with_scratchpads(
        &self,
        chat_workspace_key: &str,
    ) -> Result<HashSet<String>, DbError> {
        let mut ids = self.chat_session_ids()?;
        ids.extend(self.chat_scratchpad_session_ids(chat_workspace_key)?);
        Ok(ids)
    }

    /// [`Self::chat_session_ids_with_scratchpads`] with the workspace key DERIVED
    /// here from the app data dir — the one the push reads through.
    ///
    /// The two-argument form above stays the primitive (a test can hand it any key,
    /// which is what pins the predicate); this is the production entry point, and it
    /// exists so the caller in `agent/session/` passes a DIRECTORY and never
    /// re-derives a key this unit already owns.
    ///
    /// The dir name is spelled HERE, in the unit that owns the marker table's key
    /// shape, and that is a DUPLICATION rather than a shared constant: `agent`'s
    /// `mod session;` is PRIVATE (`agent/mod.rs`), so `storage/` cannot import
    /// `agent/session/chat_workspace.rs`'s `CHAT_WORKSPACE_DIR_NAME`. The two sides
    /// cannot drift unnoticed either, because the caller's suite pins the agreement
    /// through the REAL start path — `push_config_update_leaves_a_space_scratchpad_on_
    /// the_global_policy` asserts this verb's key finds the marker
    /// `start_chat_scratchpad_session` claimed, so a divergence empties the set and
    /// reddens there rather than silently routing every Chat Scratchpad to the
    /// global policy.
    pub fn chat_session_ids_with_scratchpads_for(
        &self,
        app_data_dir: &std::path::Path,
    ) -> Result<HashSet<String>, DbError> {
        let raw = app_data_dir.join("chat-workspace");
        let key = super::seams::space_key(&raw).unwrap_or_else(|| raw.display().to_string());
        self.chat_session_ids_with_scratchpads(&key)
    }
}
