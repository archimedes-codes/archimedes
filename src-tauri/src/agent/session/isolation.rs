//! Cross-resume isolation guards for the coding-session resume path.
//!
//! Mail Sessions (ADR 0132), Task Assistant sessions, Chat Sessions (ADR 0135)
//! and Scratchpad sessions run with narrowed tool allowlists or their own
//! start overrides. None of the four may be resumed through
//! `SessionManager::resume_session` (which applies the full
//! coding toolset and registers the cwd as a Space).
//!
//! Every guard here takes TWO markers — the tenant's id set AND its private
//! workspace `cwd` — for the reason `mail_session.rs` states: the marker row is
//! written AFTER the Worker session exists, so a crash between the two leaves a
//! genuine narrowed Session with no marker, and a Session the coding path can resume
//! is a Session with the full coding toolset. The Task Assistant guard is the one
//! exception, and it is a shape fact rather than an oversight: that tenant runs IN a
//! real Space and owns no private directory, so it has no `cwd` to fall back on and
//! its `task_assistant_sessions` row is the whole evidence.
//!
//! THE SCRATCHPAD IS THE SAME SHAPE FOR THE SAME REASON, and its guard inherits the
//! licence above rather than asking for a new one: a Scratchpad session runs IN the
//! active Space's `cwd`, owns no private directory and has no `cwd` of its own to
//! fall back on, so its `scratchpad_sessions` row is the whole evidence too. It is
//! marker-only for a second reason as well — the marker is written by the SAME
//! `start_scratchpad_session` that records the `sessions` row, so there is no
//! "session exists, marker does not" window of the kind the Chat guard's `cwd`
//! backstop exists to cover.

use std::path::Path;

use crate::agent::errors::SessionError;

use super::chat_workspace::chat_workspace_cwd_keys;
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

    /// Refuse to resume a Scratchpad session through the coding resume path.
    ///
    /// MARKER-ONLY, and that is the Task Assistant exception extended rather than a
    /// new one: a Scratchpad session runs IN a real Space and owns no private
    /// directory, so it has no `cwd` to fall back on and its `scratchpad_sessions`
    /// row is the whole evidence.
    ///
    /// WHAT THE CODING PATH WOULD COST: `resume_session` applies
    /// `SessionStartOverrides::default_main()` and registers the resume `cwd` as a
    /// Space with `skip_upsert_space: false`, so opening a Scratchpad id here would
    /// re-apply the full toolset to a session that was started with the Scratchpad's
    /// own overrides and rewrite the Space row from the resume side. Harmless while
    /// the boot purge deleted every marker at startup — "rows exist" and "rows are
    /// reachable" were equivalent — and NOT harmless once transcripts persist.
    ///
    /// FAILS OPEN on an unwired `Db`, like [`Self::assert_not_task_assistant_session`]:
    /// with no database there is no marker to read.
    pub(super) async fn assert_not_scratchpad_session(
        &self,
        session_id: &str,
    ) -> Result<(), SessionError> {
        let Some(db) = self.driver.db.clone() else {
            return Ok(());
        };
        let id = session_id.to_string();
        let is_scratchpad = tauri::async_runtime::spawn_blocking(move || {
            db.scratchpad_session_space(&id)
                .map(|opt| opt.is_some())
                .unwrap_or(false)
        })
        .await
        .map_err(|join| SessionError::Io(join.to_string()))?;
        if is_scratchpad {
            return Err(SessionError::Command {
                error: format!(
                    "session `{session_id}` is a Scratchpad session and cannot be resumed \
                     with the coding toolset — resume it from the Scratchpad instead"
                ),
            });
        }
        Ok(())
    }

    /// Refuse to resume a Chat Session through the coding resume path (ADR 0135).
    ///
    /// The mirror of [`SessionManager::resume_chat_session`]'s own guard, and the
    /// direction that costs the user more: the coding path applies the FULL toolset
    /// (`bash`, `write`, `edit`, `codemode` — every verb the Chat allowlist removes)
    /// and registers the resume `cwd` as a Space, so one id would turn the directory
    /// a Chat Session's `Sandboxed` reads were confined to into a trusted root.
    ///
    /// TWO markers, either one enough: the `chat_sessions` row, or a stored row whose
    /// `cwd` IS the chat workspace. The marker is written after the Worker exists, so
    /// a crash in between leaves a Chat Session with no row, and its `cwd` — set by
    /// the start path itself — is present in exactly that window. This is the same
    /// asymmetry the tenant filter's `cwd` backstop pins for `list_sessions`, read
    /// from the resume side.
    ///
    /// FAILS OPEN on an unwired `Db`, like [`Self::assert_not_task_assistant_session`]:
    /// with no database there is no marker to read, no stored `cwd`, and no session to
    /// resume (`resume_native_session` refuses a missing row on its own). An unwired
    /// chat workspace is the same shape — [`chat_workspace_cwd_keys`] answers `None`,
    /// which means "no Chat Session was ever started here", never "refuse everything".
    pub(super) async fn assert_not_chat_session(
        &self,
        session_id: &str,
    ) -> Result<(), SessionError> {
        let db = self.driver.db.clone();
        // The app data dir, not the workspace path: the key resolution is a
        // `canonicalize` and therefore blocking I/O, so it belongs on the pool with
        // the two database reads rather than on the async worker.
        let app_data = self.chat_app_data_dir();
        let id = session_id.to_string();
        let rejected = tauri::async_runtime::spawn_blocking(move || -> bool {
            let Some(db) = db.as_ref() else {
                return false;
            };
            if db
                .chat_session_ids()
                .map(|ids| ids.contains(&id))
                .unwrap_or(false)
            {
                return true;
            }
            let Some(row) = db.session(&id).ok().flatten() else {
                return false;
            };
            let Some(keys) = app_data.as_deref().and_then(chat_workspace_cwd_keys) else {
                return false;
            };
            keys.iter().any(|key| Path::new(key) == Path::new(&row.cwd))
        })
        .await
        .map_err(|join| SessionError::Io(join.to_string()))?;
        if rejected {
            return Err(SessionError::Command {
                error: format!(
                    "session `{session_id}` is a Chat Session and cannot be resumed with the \
                     coding toolset — resume it from the Chat area instead"
                ),
            });
        }
        Ok(())
    }
}
