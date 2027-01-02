//! Target-local Git-summary route.
//!
//! The Target reads its own stored session identity (`sessions.cwd`) and probes
//! Git there. A controller never supplies or interprets a filesystem path.

use std::path::{Path, PathBuf};

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::commands::git::git_summary_in;
use crate::commands::remote_execution::{validate_session_id, RemoteSessionGitSummary};
use crate::lever::remote::server::{self, ServerState};
use crate::storage::Db;

/// An explicit route failure. Mapping and validation failures are client
/// errors; database and blocking-task failures are internal errors.
#[derive(Debug)]
pub(crate) struct ExecutionRouteError {
    pub(crate) status: StatusCode,
    pub(crate) message: String,
}

impl ExecutionRouteError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }

    fn internal(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: message.into(),
        }
    }

    fn into_response(self) -> Response {
        (
            self.status,
            Json(serde_json::json!({ "error": self.message })),
        )
            .into_response()
    }
}

fn invalid_session_id(id: &str) -> ExecutionRouteError {
    ExecutionRouteError::bad_request(format!("invalid remote session id: {id}"))
}

fn canonical_identity_directory(path: &Path) -> Result<PathBuf, ExecutionRouteError> {
    let canonical = std::fs::canonicalize(path).map_err(|_| {
        ExecutionRouteError::bad_request(format!(
            "session identity directory not found: {}",
            path.display()
        ))
    })?;
    if !canonical.is_dir() {
        return Err(ExecutionRouteError::bad_request(format!(
            "session identity directory is not a directory: {}",
            path.display()
        )));
    }
    Ok(canonical)
}

fn session_row(db: &Db, id: &str) -> Result<crate::storage::SessionRow, ExecutionRouteError> {
    db.session(id)
        .map_err(|error| ExecutionRouteError::internal(error.to_string()))?
        .ok_or_else(|| ExecutionRouteError::not_found(format!("unknown session: {id}")))
}

/// Probe Git at the Target session's stored context directory (e.g. an active
/// worktree), falling back to its stored identity cwd (`sessions.cwd`) when no
/// context directory is recorded or the recorded directory no longer exists.
pub(crate) async fn get_session_git_summary(
    state: &ServerState,
    id: &str,
) -> Result<RemoteSessionGitSummary, ExecutionRouteError> {
    validate_session_id(id).map_err(|_| invalid_session_id(id))?;
    let row = session_row(&state.db, id)?;
    let context_dir = state
        .db
        .session_context_dir(id)
        .map_err(|error| ExecutionRouteError::internal(error.to_string()))?;
    let dir = match context_dir
        .as_deref()
        .and_then(|dir| std::fs::canonicalize(dir).ok())
        .filter(|path| path.is_dir())
    {
        Some(path) => path,
        None => canonical_identity_directory(Path::new(&row.cwd))?,
    };
    let response_cwd = dir.to_string_lossy().into_owned();
    let summary = tokio::task::spawn_blocking(move || git_summary_in(&dir))
        .await
        .map_err(|error| {
            ExecutionRouteError::internal(format!("session git summary task failed: {error}"))
        })?;
    Ok(RemoteSessionGitSummary {
        session_id: id.to_string(),
        cwd: response_cwd,
        summary,
    })
}

/// `POST /remote/v1/sessions/{id}/git-summary`.
pub(crate) async fn get_session_git_summary_route(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if !server::gate(&state) {
        return server::forbidden();
    }
    match get_session_git_summary(&state, &id).await {
        Ok(result) => Json(result).into_response(),
        Err(error) => error.into_response(),
    }
}
