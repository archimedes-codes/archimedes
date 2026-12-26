//! Target-local execution-directory and Git routes.
//!
//! A controller never supplies a filesystem path to these handlers. A change
//! carries a portable Space sync key plus a relative path; the Target resolves
//! that reference against its own [`Db`] and filesystem, then delegates the
//! actual restart, persistence, and accepted-event emission to the one session
//! facade.

use std::path::{Component, Path, PathBuf};

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;

use crate::commands::git::git_summary_in;
use crate::commands::remote_execution::{
    validate_session_id, RemoteDirectoryRef, RemoteExecutionDirectory, RemoteSessionGitSummary,
};
use crate::lever::remote::server::{self, ServerState};
use crate::storage::Db;

/// A request body for a portable target-local directory change.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChangeExecutionDirectoryBody {
    pub reference: RemoteDirectoryRef,
    pub approved_outside_space: bool,
}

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
        let body = serde_json::json!({ "error": self.message });
        (self.status, Json(body)).into_response()
    }
}

fn invalid_session_id(id: &str) -> ExecutionRouteError {
    ExecutionRouteError::bad_request(format!("invalid remote session id: {id}"))
}

fn canonical_directory(path: &Path) -> Result<PathBuf, ExecutionRouteError> {
    let canonical = std::fs::canonicalize(path).map_err(|_| {
        ExecutionRouteError::bad_request(format!(
            "session execution directory not found: {}",
            path.display()
        ))
    })?;
    if !canonical.is_dir() {
        return Err(ExecutionRouteError::bad_request(format!(
            "session execution directory is not a directory: {}",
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

fn session_identity(db: &Db, id: &str) -> Result<PathBuf, ExecutionRouteError> {
    canonical_directory(Path::new(&session_row(db, id)?.cwd))
}

fn execution_directory(db: &Db, id: &str) -> Result<(PathBuf, PathBuf), ExecutionRouteError> {
    let execution = db
        .session_execution_dir_or_identity(id)
        .map_err(|error| ExecutionRouteError::internal(error.to_string()))?
        .ok_or_else(|| ExecutionRouteError::not_found(format!("unknown session: {id}")))?;
    let execution = canonical_directory(Path::new(&execution))?;
    let identity = session_identity(db, id)?;
    Ok((execution, identity))
}

/// Read the accepted directory from the Target's own C1 row or identity
/// fallback, canonicalizing and stat-checking both values.
pub(crate) async fn get_execution_directory(
    state: &ServerState,
    id: &str,
) -> Result<RemoteExecutionDirectory, ExecutionRouteError> {
    validate_session_id(id).map_err(|_| invalid_session_id(id))?;
    let (execution, identity) = execution_directory(&state.db, id)?;
    Ok(RemoteExecutionDirectory {
        session_id: id.to_string(),
        cwd: execution.to_string_lossy().into_owned(),
        outside_space: !execution.starts_with(&identity),
    })
}

/// Resolve a portable reference without ever treating its raw text as a path.
///
/// The sync key must name a Space linked on this Target. The relative path must
/// contain no absolute/root/prefix component and no parent traversal. Both the
/// Space and final directory are canonicalized and stat-checked, and the final
/// canonical path must remain inside the canonical Target Space.
pub(crate) fn resolve_directory_reference(
    db: &Db,
    reference: &RemoteDirectoryRef,
) -> Result<PathBuf, ExecutionRouteError> {
    let relative = Path::new(&reference.relative_path);
    if relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(ExecutionRouteError::bad_request(
            "remote directory reference must be relative and cannot contain parent traversal",
        ));
    }

    let space = db
        .local_space_path_for_sync_key(&reference.space_sync_key)
        .map_err(|error| ExecutionRouteError::internal(error.to_string()))?
        .ok_or_else(|| {
            ExecutionRouteError::bad_request(
                "remote directory reference has no target-local Space mapping; an explicit mapping is required",
            )
        })?;
    let space = canonical_directory(Path::new(&space)).map_err(|_| {
        ExecutionRouteError::bad_request(
            "remote directory reference target Space is missing on this device",
        )
    })?;
    let requested = canonical_directory(&space.join(relative)).map_err(|_| {
        ExecutionRouteError::bad_request(format!(
            "remote execution directory not found on target: {}",
            relative.display()
        ))
    })?;
    if !requested.starts_with(&space) {
        return Err(ExecutionRouteError::bad_request(
            "remote directory reference resolves outside the target Space; an explicit mapping is required",
        ));
    }
    Ok(requested)
}

/// Change the Target-local execution directory through the session facade.
/// The facade alone persists and emits the accepted event.
pub(crate) async fn change_execution_directory(
    state: &ServerState,
    id: &str,
    body: ChangeExecutionDirectoryBody,
) -> Result<RemoteExecutionDirectory, ExecutionRouteError> {
    validate_session_id(id).map_err(|_| invalid_session_id(id))?;
    session_row(&state.db, id)?;
    let requested = resolve_directory_reference(&state.db, &body.reference)?;
    let identity = session_identity(&state.db, id)?;
    let accepted = state
        .sessions
        .change_execution_directory(id, &requested, body.approved_outside_space, &state.sink)
        .await
        .map_err(|error| match error {
            crate::agent::SessionError::UnknownSession { .. } => {
                ExecutionRouteError::not_found(error.to_string())
            }
            _ => ExecutionRouteError::bad_request(error.to_string()),
        })?;
    Ok(RemoteExecutionDirectory {
        session_id: id.to_string(),
        cwd: accepted.to_string_lossy().into_owned(),
        outside_space: !accepted.starts_with(&identity),
    })
}

/// Probe Git on the Target after reading and validating its accepted directory.
pub(crate) async fn get_session_git_summary(
    state: &ServerState,
    id: &str,
) -> Result<RemoteSessionGitSummary, ExecutionRouteError> {
    validate_session_id(id).map_err(|_| invalid_session_id(id))?;
    let execution = state
        .db
        .session_execution_dir_or_identity(id)
        .map_err(|error| ExecutionRouteError::internal(error.to_string()))?
        .ok_or_else(|| ExecutionRouteError::not_found(format!("unknown session: {id}")))?;
    let execution = canonical_directory(Path::new(&execution))?;
    let response_cwd = execution.to_string_lossy().into_owned();
    let summary = tokio::task::spawn_blocking(move || git_summary_in(&execution))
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

/// `GET /remote/v1/sessions/{id}/execution-directory`.
pub(crate) async fn get_execution_directory_route(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if !server::gate(&state) {
        return server::forbidden();
    }
    match get_execution_directory(&state, &id).await {
        Ok(result) => Json(result).into_response(),
        Err(error) => error.into_response(),
    }
}

/// `POST /remote/v1/sessions/{id}/execution-directory`.
pub(crate) async fn change_execution_directory_route(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<ChangeExecutionDirectoryBody>,
) -> Response {
    if !server::gate(&state) {
        return server::forbidden();
    }
    match change_execution_directory(&state, &id, body).await {
        Ok(result) => Json(result).into_response(),
        Err(error) => error.into_response(),
    }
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
