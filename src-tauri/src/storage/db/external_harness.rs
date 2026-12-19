//! The **external harness** subject of `db`: reads and writes
//! `sessions.harness_id` and `sessions.external_session_id`.
//!
//! Both columns are nullable (`NULL` = native Fulcrum session, no external ACP
//! session id), so every pre-existing session upgrades untouched.

// WHY THIS FILE PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule):
// every `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
// `rusqlite::Connection` — a single, shared resource a panic mid-transaction
// can leave genuinely unusable — so these sites panic rather than recover.

use rusqlite::params;

use crate::lever::schema::RecordKind;

use super::lever_dirty::{session_record_id, LeverMarker};
use super::messages::lever_marker_error;
use super::{Db, DbError};

/// Persisted external-harness binding for a session row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionHarnessBinding {
    /// Configured external harness id (e.g. `"antigravity"`), or `None` for
    /// the native Fulcrum harness.
    pub harness_id: Option<String>,
    /// External ACP `sessionId` returned by `session/new`, used for
    /// `session/load` on resume.
    pub external_session_id: Option<String>,
}

impl Db {
    /// Read a session's persisted external harness binding (`None` if the
    /// session row does not exist).
    pub fn session_harness(&self, id: &str) -> Result<Option<SessionHarnessBinding>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt =
            guard.prepare("SELECT harness_id, external_session_id FROM sessions WHERE id = ?1")?;
        match stmt.query_row(params![id], |row| {
            Ok(SessionHarnessBinding {
                harness_id: row.get(0)?,
                external_session_id: row.get(1)?,
            })
        }) {
            Ok(binding) => Ok(Some(binding)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Persist a session's harness id and external ACP session id.
    ///
    /// A missing session row is a no-op; returns `Ok(())`.
    ///
    /// A MARKED WRITE: both columns are columns `apply_session` writes back, so an
    /// unmarked binding leaves the server's resume pointer stale forever — the marker
    /// is consumed by `take_dirty` and no rescan path exists to find the edit.
    pub fn set_session_harness(
        &self,
        id: &str,
        harness_id: Option<&str>,
        external_session_id: Option<&str>,
    ) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let changed = guard.execute(
            "UPDATE sessions SET harness_id = ?2, external_session_id = ?3 WHERE id = ?1",
            params![id, harness_id, external_session_id],
        )?;
        if changed > 0 {
            // THE SYNC MARKER, under the same guard as the UPDATE — a missing row
            // (zero rows changed) marks nothing.
            let record = session_record_id(id).map_err(lever_marker_error)?;
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Session))
                .map_err(lever_marker_error)?;
        }
        Ok(())
    }

    /// Update only the external ACP session id for a session row.
    ///
    /// A MARKED WRITE, for the same reason [`Self::set_session_harness`] gives:
    /// `external_session_id` is a column `apply_session` writes back.
    pub fn set_session_external_id(
        &self,
        id: &str,
        external_session_id: Option<&str>,
    ) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let changed = guard.execute(
            "UPDATE sessions SET external_session_id = ?2 WHERE id = ?1",
            params![id, external_session_id],
        )?;
        if changed > 0 {
            let record = session_record_id(id).map_err(lever_marker_error)?;
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Session))
                .map_err(lever_marker_error)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::SessionInfo;
    use std::path::PathBuf;

    #[test]
    fn session_harness_defaults_to_none_and_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("test.db")).unwrap();
        let info = SessionInfo {
            session_id: "sess-1".to_string(),
            cwd: PathBuf::from("/tmp"),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        };
        db.record_session(&info).unwrap();

        let initial = db.session_harness("sess-1").unwrap().unwrap();
        assert_eq!(initial, SessionHarnessBinding::default());

        db.set_session_harness("sess-1", Some("antigravity"), Some("ext-123"))
            .unwrap();
        let updated = db.session_harness("sess-1").unwrap().unwrap();
        assert_eq!(
            updated,
            SessionHarnessBinding {
                harness_id: Some("antigravity".to_string()),
                external_session_id: Some("ext-123".to_string()),
            }
        );

        // Switching back to native clears both columns.
        db.set_session_harness("sess-1", None, None).unwrap();
        assert_eq!(
            db.session_harness("sess-1").unwrap().unwrap(),
            SessionHarnessBinding::default()
        );

        // Unknown session returns None.
        assert_eq!(db.session_harness("missing").unwrap(), None);
    }
}
