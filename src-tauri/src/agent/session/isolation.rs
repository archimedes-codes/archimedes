//! Cross-resume isolation guards for the coding-session resume path.
//!
//! Both Mail Sessions (ADR 0132) and Task Assistant sessions run with narrowed
//! tool allowlists and `skip_upsert_space: true`. Neither may be resumed
//! through `SessionManager::resume_session` (which applies the full coding
//! toolset and registers the cwd as a Space).

use crate::agent::errors::SessionError;

use super::SessionManager;

impl SessionManager {
    /// Refuse to resume a Mail Session through the coding resume path (ADR 0132).
    pub(super) async fn assert_not_mail_session(
        &self,
        session_id: &str,
    ) -> Result<(), SessionError> {
        let Some(mail) = self.mail_service.get().cloned() else {
            return Ok(());
        };
        let db = self.driver.db.clone();
        let id = session_id.to_string();
        let rejected = tauri::async_runtime::spawn_blocking(move || -> bool {
            if mail
                .mail_sidecar_session_ids()
                .map(|ids| ids.contains(&id))
                .unwrap_or(false)
            {
                return true;
            }
            let Some(row) = db.as_ref().and_then(|db| db.session(&id).ok().flatten()) else {
                return false;
            };
            mail.mail_workspace_cwd_keys()
                .is_some_and(|keys| keys.matches(&row.cwd))
        })
        .await
        .map_err(|join| SessionError::Io(join.to_string()))?;
        if rejected {
            return Err(SessionError::Command {
                error: format!(
                    "session `{session_id}` is an isolated Mail Session and cannot be resumed \
                     with the coding toolset — resume it as a Mail Session instead"
                ),
            });
        }
        Ok(())
    }

    /// Refuse to resume a Task Assistant session through the coding resume path.
    pub(super) async fn assert_not_task_assistant_session(
        &self,
        session_id: &str,
    ) -> Result<(), SessionError> {
        let Some(db) = self.driver.db.clone() else {
            return Ok(());
        };
        let id = session_id.to_string();
        let is_assistant = tauri::async_runtime::spawn_blocking(move || {
            db.task_assistant_session_space(&id)
                .map(|opt| opt.is_some())
                .unwrap_or(false)
        })
        .await
        .map_err(|join| SessionError::Io(join.to_string()))?;
        if is_assistant {
            return Err(SessionError::Command {
                error: format!(
                    "session `{session_id}` is a Task Assistant session and cannot be resumed \
                     with the coding toolset — resume it from the Task Assistant instead"
                ),
            });
        }
        Ok(())
    }
}
