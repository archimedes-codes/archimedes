//! Permission and interactive gate responses for [`SessionManager`].
//!
//! Routes user answers first to live external ACP sessions (permissions and
//! `elicitation/create` asks), then falls back to native Fulcrum Workers
//! (main sessions and subagents).

use crate::agent::errors::SessionError;
use crate::agent::permission;

use super::{SessionManager, PERMISSION_OPTION_ALLOW_DIRECTORY, PERMISSION_OPTION_TRUST_SPACE};

impl SessionManager {
    /// Deliver the user's answer to a pending permission request.
    ///
    /// Routes external ACP permissions first, then relays to the session's
    /// native Worker (`send_permission_response`), applying `trust-space` and
    /// `allow-directory` persistence on the Supervisor side.
    pub async fn respond_permission(
        &self,
        session_id: &str,
        request_id: &str,
        outcome: permission::PermissionOutcome,
    ) -> Result<bool, SessionError> {
        if self.try_respond_permission_external(session_id, request_id, &outcome)? {
            return Ok(true);
        }
        let wm = self.worker_manager.get().cloned().ok_or_else(|| {
            SessionError::Io("the session's WorkerManager is not attached".to_string())
        })?;
        let cwd = self
            .with_session(session_id, |s| s.live.as_ref().map(|live| live.cwd.clone()))
            .flatten();
        let Some(handle) = wm.handle_for(session_id) else {
            return Ok(false);
        };
        match handle.send_permission_response(request_id, &outcome) {
            Ok(()) => {
                if let permission::PermissionOutcome::Selected { option_id, value } = &outcome {
                    match option_id.as_str() {
                        PERMISSION_OPTION_TRUST_SPACE => {
                            if let (Some(db), Some(cwd)) = (&self.driver.db, cwd) {
                                let _ = db.set_space_trusted(&cwd.display().to_string(), true);
                            }
                        }
                        PERMISSION_OPTION_ALLOW_DIRECTORY => {
                            self.persist_allow_directory_rule(value.as_deref())
                        }
                        _ => {}
                    }
                }
                self.mark_modal_answered(session_id, request_id, &wm);
                Ok(true)
            }
            Err(_) => Ok(false),
        }
    }

    /// Persist an `allow-directory` answer as one `allow` rule in `settings.json`.
    pub(super) fn persist_allow_directory_rule(&self, value: Option<&str>) {
        use crate::agent::policy::{AccessRule, RuleDecision, RuleDirection};

        let Some(raw) = value else { return };
        if raw.trim().is_empty() {
            return;
        }
        let path = raw.to_string();
        if let Err(e) = crate::config::load_mutate_write(&self.config_dir, |s| {
            crate::config::append_rule(
                &mut s.file_policy.rules,
                AccessRule {
                    path,
                    direction: RuleDirection::ReadWrite,
                    decision: RuleDecision::Allow,
                },
            )
        }) {
            eprintln!("allow-directory: rule save failed: {e}");
        }
    }

    fn mark_modal_answered(
        &self,
        session_id: &str,
        request_id: &str,
        wm: &crate::agent::worker::WorkerManager,
    ) {
        self.with_session_mut(session_id, |row| {
            row.last_activity = Some(std::time::Instant::now());
            if let Some(live) = row.live.as_mut() {
                live.pending_modal_ids
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(request_id);
            }
        });
        wm.note_gate_answered(session_id, request_id);
    }

    /// Deliver the user's answer to a pending interactive request (`ask`,
    /// `confirm`, `password`).
    ///
    /// Routes external ACP `elicitation/create` requests first, then relays to
    /// the session's native Worker (`send_interactive_response`).
    pub async fn respond_interactive_request(
        &self,
        session_id: &str,
        request_id: &str,
        result: serde_json::Value,
    ) -> Result<bool, SessionError> {
        if self.try_respond_interactive_external(session_id, request_id, &result)? {
            return Ok(true);
        }
        let wm = self.worker_manager.get().cloned().ok_or_else(|| {
            SessionError::Io("the session's WorkerManager is not attached".to_string())
        })?;
        let Some(handle) = wm.handle_for(session_id) else {
            return Ok(false);
        };
        match handle.send_interactive_response(request_id, &result) {
            Ok(()) => {
                self.mark_modal_answered(session_id, request_id, &wm);
                Ok(true)
            }
            Err(_) => Ok(false),
        }
    }
}
