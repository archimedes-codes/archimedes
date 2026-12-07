//! Ephemeral per-Space Scratchpad IPC commands.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::State;

use crate::agent::{EventSink, SessionError, SessionInfo, SessionManager};

#[tauri::command]
pub async fn scratchpad_start_session(
    sink: State<'_, Arc<dyn EventSink>>,
    sessions: State<'_, Arc<SessionManager>>,
    space_path: String,
) -> Result<SessionInfo, SessionError> {
    sessions
        .start_scratchpad_session(PathBuf::from(space_path), sink.inner())
        .await
}

#[tauri::command]
pub async fn scratchpad_clear_session(
    sessions: State<'_, Arc<SessionManager>>,
    session_id: String,
) -> Result<(), SessionError> {
    sessions.clear_scratchpad_session(&session_id).await
}

#[tauri::command]
pub async fn scratchpad_promote_session(
    sessions: State<'_, Arc<SessionManager>>,
    session_id: String,
) -> Result<String, SessionError> {
    sessions.promote_scratchpad_session(&session_id).await
}
