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
    /// Whether this session is bound to an external ACP harness.
    ///
    /// Native rows also have a binding record, but their `harness_id` is NULL.
    pub fn session_uses_external_harness(&self, id: &str) -> Result<bool, DbError> {
        Ok(self
            .session_harness(id)?
            .is_some_and(|binding| binding.harness_id.is_some()))
    }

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
    /// NOT MARKED DIRTY: coding sessions never enter the Lever corpus.
    pub fn set_session_harness(
        &self,
        id: &str,
        harness_id: Option<&str>,
        external_session_id: Option<&str>,
    ) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "UPDATE sessions SET harness_id = ?2, external_session_id = ?3 WHERE id = ?1",
            params![id, harness_id, external_session_id],
        )?;
        Ok(())
    }

    /// Update only the external ACP session id for a session row.
    ///
    /// NOT MARKED DIRTY: coding sessions never enter the Lever corpus.
    pub fn set_session_external_id(
        &self,
        id: &str,
        external_session_id: Option<&str>,
    ) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "UPDATE sessions SET external_session_id = ?2 WHERE id = ?1",
            params![id, external_session_id],
        )?;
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
