//! Chat Client Mode session lifecycle IPC commands.
//!
//! The third narrowed session tenant (ADR 0133) beside the Task Assistant sidecar
//! above and the Mail sidecar in `mail/ai.rs`, and it reaches its tenant through the
//! SAME managed `SessionManager` those two do. What differs is only what the wire
//! carries: a Chat Session owns its cwd (`<app_data_dir>/chat-workspace/`), so
//! neither session command takes a path — the tenant decides where it runs, and the
//! IPC layer has no say. `chat_app_data_dir` is `pub(crate)` to `agent::session`
//! for exactly that reason.
//!
//! The error type is chosen by the WIRE, not by convenience, and the rule is the one
//! `task_assistant.rs` states: a session command's failure is a `SessionError`
//! (the frontend's session-start path renders it), while the list command is a
//! history read and answers with `HistoryError` like every other history row.

use std::sync::Arc;

use tauri::State;

use crate::agent::errors::HistoryError;
use crate::agent::{EventSink, SessionError, SessionInfo, SessionManager};
use crate::storage::{ChatSessionRecord, Db};

pub(crate) async fn chat_start_session_inner(
    sessions: &SessionManager,
    sink: &Arc<dyn EventSink>,
) -> Result<SessionInfo, SessionError> {
    sessions.start_chat_session(sink).await
}

pub(crate) async fn chat_resume_session_inner(
    sessions: &SessionManager,
    sink: &Arc<dyn EventSink>,
    session_id: &str,
) -> Result<SessionInfo, SessionError> {
    sessions.resume_chat_session(session_id, sink).await
}

pub(crate) fn chat_list_sessions_inner(db: &Db) -> Result<Vec<ChatSessionRecord>, HistoryError> {
    db.list_chat_sessions().map_err(HistoryError::from)
}

#[tauri::command]
pub async fn chat_start_session(
    sink: State<'_, Arc<dyn EventSink>>,
    sessions: State<'_, Arc<SessionManager>>,
) -> Result<SessionInfo, SessionError> {
    chat_start_session_inner(sessions.inner(), sink.inner()).await
}

#[tauri::command]
pub async fn chat_resume_session(
    sink: State<'_, Arc<dyn EventSink>>,
    sessions: State<'_, Arc<SessionManager>>,
    session_id: String,
) -> Result<SessionInfo, SessionError> {
    chat_resume_session_inner(sessions.inner(), sink.inner(), &session_id).await
}

#[tauri::command]
pub async fn chat_list_sessions(
    db: State<'_, Arc<Db>>,
) -> Result<Vec<ChatSessionRecord>, HistoryError> {
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || chat_list_sessions_inner(&db))
        .await
        .map_err(|e| HistoryError::Io(e.to_string()))?
}
