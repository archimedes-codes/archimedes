//! Ephemeral per-Space Scratchpad sessions.
//!
//! A Scratchpad session runs inside the active Space's `cwd` with the full
//! coding toolset, but is isolated from the Spaces sidebar and recency queries
//! via `scratchpad_sessions` and purged on Clear or app restart. Calling
//! [`SessionManager::promote_scratchpad_session`] removes the marker row and
//! upserts the Space so the live session seamlessly becomes a normal persistent
//! coding session.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use super::overrides::SessionStartOverrides;
use super::{EventSink, SessionError, SessionInfo, SessionManager};

/// Builds the system prompt for an ephemeral per-Space Scratchpad session.
pub(crate) fn build_scratchpad_system_prompt(space_path: &str) -> String {
    let mut prompt = String::from(
        "You are in a Scratchpad — an ephemeral, incognito session inside this Space.\n\
         \n\
         Important context:\n\
         - This conversation is NOT saved to session history and will be discarded when cleared \
         or when the app restarts, unless the user clicks \"Save as Session\".\n\
         - You have full access to this Space's tools to explore, answer questions, run checks, \
         brainstorm, and prototype freely.\n\
         - If the user asks for substantial file writes, code edits, or multi-step implementation \
         work, briefly ask whether they would like to promote this Scratchpad to a regular \
         Session (using the \"Save as Session\" button) or create a Task card instead, unless \
         they explicitly want to proceed right here in the Scratchpad.\n",
    );
    let _ = writeln!(prompt, "\nActive Space path: {space_path}");
    prompt
}

impl SessionManager {
    /// Start a fresh ephemeral Scratchpad session inside `space_path`.
    pub async fn start_scratchpad_session(
        &self,
        space_path: PathBuf,
        sink: &Arc<dyn EventSink>,
    ) -> Result<SessionInfo, SessionError> {
        let cwd = std::fs::canonicalize(&space_path).map_err(|_| SessionError::FolderMissing {
            path: space_path.display().to_string(),
        })?;
        let cwd_str = cwd.display().to_string();
        let db = self.driver.db.clone().ok_or_else(|| {
            SessionError::Io("Scratchpad requires an attached database".to_string())
        })?;
        let prompt = build_scratchpad_system_prompt(&cwd_str);
        let overrides = SessionStartOverrides {
            system_prompt: Some(prompt),
            skip_upsert_space: true,
            ..SessionStartOverrides::default_main()
        };
        let info = self
            .establish_worker_session(cwd, None, overrides, sink)
            .await?;

        let session_id = info.session_id.clone();
        tauri::async_runtime::spawn_blocking(move || -> Result<(), SessionError> {
            db.record_scratchpad_session(&session_id, &cwd_str)
                .map_err(|e| SessionError::Io(format!("record scratchpad session: {e}")))
        })
        .await
        .map_err(|join| SessionError::Io(join.to_string()))??;

        Ok(info)
    }

    /// Close a live Scratchpad session and delete its ephemeral DB rows.
    pub async fn clear_scratchpad_session(&self, session_id: &str) -> Result<(), SessionError> {
        let _ = self.close_session(session_id).await;
        if let Some(db) = self.driver.db.clone() {
            let id = session_id.to_string();
            tauri::async_runtime::spawn_blocking(move || -> Result<(), SessionError> {
                db.delete_session(&id)
                    .map_err(|e| SessionError::Io(format!("delete scratchpad session: {e}")))
            })
            .await
            .map_err(|join| SessionError::Io(join.to_string()))??;
        }
        Ok(())
    }

    /// Promote a Scratchpad session into a normal persistent coding session.
    /// Removes its `scratchpad_sessions` marker and upserts the Space row while
    /// keeping the live Worker session running uninterrupted.
    pub async fn promote_scratchpad_session(
        &self,
        session_id: &str,
    ) -> Result<String, SessionError> {
        let db = self.driver.db.clone().ok_or_else(|| {
            SessionError::Io("Scratchpad promote requires an attached database".to_string())
        })?;
        let id = session_id.to_string();
        let space_path = tauri::async_runtime::spawn_blocking(
            move || -> Result<Option<String>, SessionError> {
                let space = db
                    .promote_scratchpad_session(&id)
                    .map_err(|e| SessionError::Io(format!("promote scratchpad session: {e}")))?;
                if let Some(ref sp) = space {
                    let _ = db.upsert_space(sp, false);
                }
                Ok(space)
            },
        )
        .await
        .map_err(|join| SessionError::Io(join.to_string()))??;

        space_path.ok_or_else(|| SessionError::Command {
            error: format!("session `{session_id}` is not a Scratchpad session"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratchpad_system_prompt_steers_write_work_to_session_or_task() {
        let prompt = build_scratchpad_system_prompt("/tmp/my-space");
        assert!(prompt.contains("Scratchpad"));
        assert!(prompt.contains("Save as Session"));
        assert!(prompt.contains("Task"));
        assert!(prompt.contains("/tmp/my-space"));
    }
}
