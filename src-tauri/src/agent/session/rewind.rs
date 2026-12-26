//! Rewinding a session's conversation history back to strictly before a chosen
//! user turn (used by the UI's Edit and Resend actions on user messages).

use std::sync::Arc;
use std::time::Duration;

use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;

use super::SessionManager;

const REWIND_WORKER_EXIT_TIMEOUT: Duration = Duration::from_secs(3);

impl SessionManager {
    /// Rewind a session's conversation history back to strictly BEFORE the
    /// `trailing_user_count`-th user message from the end (`1` = remove the
    /// last user message and everything after it; `2` = remove the last two
    /// user messages and everything after them; etc.).
    ///
    /// - Refuses while a turn is currently in flight (`pending_turn` occupied).
    /// - If a live Worker is attached, detaches it silently (no `session-closed`
    ///   event emitted), waits for the old Worker to exit so no trailing store
    ///   frames race the delete, flushes any buffered display rows, atomically
    ///   truncates `messages` + `native_messages` in SQLite, and re-attaches a
    ///   fresh Worker against the rewound transcript with the same `cwd` and
    ///   tenant overrides.
    /// - If the session is stopped/history-only, flushes any buffered rows and
    ///   truncates SQLite in place so the next resume/send starts from the
    ///   rewound history.
    pub async fn rewind_session(
        &self,
        session_id: &str,
        trailing_user_count: usize,
        sink: &Arc<dyn EventSink>,
    ) -> Result<(), SessionError> {
        // The per-session transition guard, held across the whole
        // detach → truncate → reattach sequence (plan §0 contract 7).
        let guard = self.transition_guard(session_id);
        let _transition = guard.lock().await;
        if trailing_user_count == 0 {
            return Err(SessionError::InvalidPrompt {
                reason: "trailing_user_count must be at least 1".to_string(),
            });
        }
        let db = self.driver.db.clone().ok_or_else(|| {
            SessionError::Io("a native session requires an attached database".to_string())
        })?;
        let exists = db
            .session(session_id)
            .map_err(|e| SessionError::Io(format!("failed to read session row: {e}")))?
            .is_some();
        if !exists {
            return Err(SessionError::UnknownSession {
                id: session_id.to_string(),
            });
        }

        let in_flight = self
            .with_session(session_id, |s| {
                s.live.as_ref().is_some_and(|live| {
                    live.pending_turn
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .is_some()
                })
            })
            .unwrap_or(false);
        if in_flight {
            return Err(SessionError::Command {
                error: "cannot rewind while a turn is in flight".to_string(),
            });
        }

        self.before_rewind_external(session_id).await;

        let live_restart = if let Some(wm) = self.worker_manager.get().cloned() {
            if wm.handle_for(session_id).is_some() {
                // Clear `row.live` BEFORE detaching so the old Worker's
                // expected `Exited` hits `on_session_exited_expected`'s no-op
                // arm and never emits a bogus `session-closed` event.
                let taken = self
                    .with_session_mut(session_id, |row| {
                        let overrides = row
                            .start_overrides
                            .clone()
                            .unwrap_or_else(super::SessionStartOverrides::default_main);
                        row.live.take().map(|live| (live.cwd, overrides))
                    })
                    .flatten();
                if let Some(handle) = wm.detach(session_id) {
                    let _ = tokio::time::timeout(REWIND_WORKER_EXIT_TIMEOUT, handle.exited()).await;
                }
                taken
            } else {
                None
            }
        } else {
            None
        };

        self.flush_batched(session_id, "rewind");

        let db_for_rewind = db.clone();
        let sid = session_id.to_string();
        tauri::async_runtime::spawn_blocking(move || {
            db_for_rewind.rewind_session_messages(&sid, trailing_user_count)
        })
        .await
        .map_err(|join| SessionError::Io(join.to_string()))?
        .map_err(|e| SessionError::Io(e.to_string()))?;

        self.after_rewind_external(session_id);

        if let Some((cwd, overrides)) = live_restart {
            self.resume_worker_session(session_id, cwd, overrides, sink)
                .await?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use serde_json::Value;

    use crate::agent::events::EventSink;
    use crate::agent::session::SessionManager;
    use crate::agent::SessionError;
    use crate::storage::Db;
    use crate::types::SessionInfo;

    struct CaptureSink(Mutex<Vec<(String, Value)>>);
    impl CaptureSink {
        fn new() -> Arc<Self> {
            Arc::new(Self(Mutex::new(Vec::new())))
        }
    }
    impl EventSink for CaptureSink {
        fn emit(&self, event: &str, payload: Value) {
            self.0.lock().unwrap().push((event.to_string(), payload));
        }
    }

    #[tokio::test]
    async fn rewind_session_validates_args_and_rewinds_stopped_session() {
        let dir = crate::test_support::ScratchDir::in_env_temp("session-rewind-", "cfg");
        let db = Arc::new(Db::open(&dir.join("db.sqlite")).unwrap());
        let mut mgr = SessionManager::new(dir.path().to_path_buf());
        mgr.attach_db(db.clone());
        let sink: Arc<dyn EventSink> = CaptureSink::new();

        // 0 is rejected.
        let err = mgr.rewind_session("s1", 0, &sink).await.unwrap_err();
        assert!(matches!(err, SessionError::InvalidPrompt { .. }));

        // Unknown session is rejected.
        let err = mgr.rewind_session("missing", 1, &sink).await.unwrap_err();
        assert!(matches!(err, SessionError::UnknownSession { .. }));

        // Seed a stored (non-live) session with two turns.
        db.record_session(&SessionInfo {
            session_id: "s1".to_string(),
            cwd: PathBuf::from(dir.path()),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .unwrap();
        db.record_message("s1", "user", None, r#"{"text":"first"}"#)
            .unwrap();
        db.record_message("s1", "agent_message_chunk", Some("a1"), r#"{"text":"r1"}"#)
            .unwrap();
        db.record_message("s1", "user", None, r#"{"text":"second"}"#)
            .unwrap();
        db.record_message("s1", "agent_message_chunk", Some("a2"), r#"{"text":"r2"}"#)
            .unwrap();
        db.insert_native_message("s1", 0, "system", r#"{"role":"system"}"#)
            .unwrap();
        db.insert_native_message("s1", 1, "user", r#"{"role":"user","content":"first"}"#)
            .unwrap();
        db.insert_native_message(
            "s1",
            2,
            "assistant",
            r#"{"role":"assistant","content":"r1"}"#,
        )
        .unwrap();
        db.insert_native_message("s1", 3, "user", r#"{"role":"user","content":"second"}"#)
            .unwrap();
        db.insert_native_message(
            "s1",
            4,
            "assistant",
            r#"{"role":"assistant","content":"r2"}"#,
        )
        .unwrap();

        mgr.rewind_session("s1", 1, &sink)
            .await
            .expect("rewind of stored session should succeed");

        assert_eq!(db.messages_for("s1").unwrap().len(), 2);
        assert_eq!(db.load_native_messages("s1").unwrap().len(), 3);
    }
}
