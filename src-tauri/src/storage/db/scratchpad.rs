//! Ephemeral per-Space Scratchpad session tracking (`scratchpad_sessions`).
//!
//! Scratchpad sessions run inside a Space's `cwd` with the full toolset, but
//! stay incognito — hidden from the Spaces sidebar session list and recency
//! queries, and purged automatically on app startup or when the user clicks
//! Clear. Clicking "Save as Session" removes the marker row (`promote_scratchpad_session`),
//! turning the live session into a normal persistent coding session with zero
//! transcript or context loss.

// WHY THIS FILE PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule):
// every `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
// `rusqlite::Connection` — a single, shared resource a panic mid-transaction
// can leave genuinely unusable — so these sites panic rather than recover.

use std::collections::HashSet;

use fulcrum_harness::clock::now_ms;
use rusqlite::params;

use super::seams::space_key;
use super::{Db, DbError};

impl Db {
    /// Mark `session_id` as an ephemeral Scratchpad session for `space_path`.
    pub fn record_scratchpad_session(
        &self,
        session_id: &str,
        space_path: &str,
    ) -> Result<(), DbError> {
        let key = space_key(space_path).unwrap_or_else(|| space_path.to_string());
        // Single shared `rusqlite::Connection` — panic on poison.
        self.conn.lock().expect("db mutex poisoned").execute(
            "INSERT INTO scratchpad_sessions (session_id, space_path, created_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(session_id) DO UPDATE SET space_path = excluded.space_path",
            params![session_id, key, now_ms()],
        )?;
        Ok(())
    }

    /// Every session id currently marked as a Scratchpad session.
    /// Used to keep incognito Scratchpad sessions out of `list_sessions` and
    /// `session_recency`.
    pub fn scratchpad_session_ids(&self) -> Result<HashSet<String>, DbError> {
        // Single shared `rusqlite::Connection` — panic on poison.
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare("SELECT session_id FROM scratchpad_sessions")?;
        let ids = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<HashSet<_>, _>>()?;
        Ok(ids)
    }

    /// Union of Space-scoped hidden tenant session ids (Task Assistant +
    /// Scratchpad) for `TenantFilter` exclusions.
    pub fn hidden_space_session_ids(&self) -> Result<HashSet<String>, DbError> {
        let mut ids = self.task_assistant_session_ids()?;
        ids.extend(self.scratchpad_session_ids()?);
        Ok(ids)
    }

    /// Promote a Scratchpad session into a normal persistent coding session by
    /// removing its marker row from `scratchpad_sessions`. Returns the Space
    /// path if the session was a Scratchpad (`None` if it was not).
    pub fn promote_scratchpad_session(&self, session_id: &str) -> Result<Option<String>, DbError> {
        // Single shared `rusqlite::Connection` — panic on poison.
        let guard = self.conn.lock().expect("db mutex poisoned");
        let space_path: Option<String> = match guard
            .prepare("SELECT space_path FROM scratchpad_sessions WHERE session_id = ?1")?
            .query_row(params![session_id], |row| row.get(0))
        {
            Ok(p) => Some(p),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(e.into()),
        };
        if space_path.is_some() {
            guard.execute(
                "DELETE FROM scratchpad_sessions WHERE session_id = ?1",
                params![session_id],
            )?;
        }
        Ok(space_path)
    }

    /// Delete every leftover Scratchpad session from `sessions` (which cascades
    /// to `messages`, `native_messages`, and `scratchpad_sessions`). Called at
    /// app startup so Scratchpad sessions never outlive a restart.
    pub fn purge_scratchpad_sessions(&self) -> Result<usize, DbError> {
        let ids = self.scratchpad_session_ids()?;
        let mut deleted = 0;
        for id in ids {
            self.delete_session(&id)?;
            deleted += 1;
        }
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tempfile::TempDir;

    use super::*;
    use crate::types::SessionInfo;

    fn test_db() -> (TempDir, Db) {
        let dir = TempDir::new().unwrap();
        let db = Db::open(&dir.path().join("test.db")).unwrap();
        (dir, db)
    }

    fn make_session(id: &str, cwd: &str) -> SessionInfo {
        SessionInfo {
            session_id: id.to_string(),
            cwd: PathBuf::from(cwd),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        }
    }

    #[test]
    fn record_list_and_promote_scratchpad_session() {
        let (_dir, db) = test_db();
        db.record_session(&make_session("s_scratch", "/tmp/space"))
            .unwrap();
        db.record_session(&make_session("s_normal", "/tmp/space"))
            .unwrap();

        db.record_scratchpad_session("s_scratch", "/tmp/space")
            .unwrap();

        let ids = db.scratchpad_session_ids().unwrap();
        assert!(ids.contains("s_scratch"));
        assert!(!ids.contains("s_normal"));

        let hidden = db.hidden_space_session_ids().unwrap();
        assert!(hidden.contains("s_scratch"));

        let promoted_space = db.promote_scratchpad_session("s_scratch").unwrap();
        assert!(promoted_space.is_some());
        assert!(!db.scratchpad_session_ids().unwrap().contains("s_scratch"));
        // The underlying session row survives promotion.
        assert!(db.session("s_scratch").unwrap().is_some());
        // Promoting a non-scratchpad session is a no-op returning None.
        assert_eq!(db.promote_scratchpad_session("s_normal").unwrap(), None);
    }

    #[test]
    fn purge_deletes_only_scratchpad_sessions() {
        let (_dir, db) = test_db();
        db.record_session(&make_session("s_scratch", "/tmp/space"))
            .unwrap();
        db.record_session(&make_session("s_normal", "/tmp/space"))
            .unwrap();
        db.record_scratchpad_session("s_scratch", "/tmp/space")
            .unwrap();

        let purged = db.purge_scratchpad_sessions().unwrap();
        assert_eq!(purged, 1);
        assert!(db.session("s_scratch").unwrap().is_none());
        assert!(db.session("s_normal").unwrap().is_some());
        assert!(db.scratchpad_session_ids().unwrap().is_empty());
    }
}
