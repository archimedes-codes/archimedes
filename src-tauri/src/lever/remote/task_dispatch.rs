//! The Target task-dispatch DTOs, route, and structured errors.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::agent::errors::{SessionError, TasksError};
use crate::lever::remote::server::ServerState;
use crate::storage::RemoteTaskSessionRow;

/// The controller-supplied launch request. The prompt is assembled by the dispatcher
/// so the Target does not need to reproduce the frontend's launch-message rules.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTaskDispatchRequest {
    pub task_id: String,
    pub space_sync_key: String,
    pub stage_slug: String,
    pub prompt: String,
}

/// A small response body shared by the dispatch route's structured failures.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteTaskDispatchErrorBody {
    pub kind: String,
    pub message: String,
}

/// A testable error response; the route converts it with `into_response`.
#[derive(Debug, Clone)]
pub struct DispatchErrorResponse {
    pub status: StatusCode,
    pub body: Vec<u8>,
}

impl DispatchErrorResponse {
    pub fn into_response(self) -> Response {
        (
            self.status,
            Json(
                serde_json::from_slice::<RemoteTaskDispatchErrorBody>(&self.body).unwrap_or_else(
                    |_| RemoteTaskDispatchErrorBody {
                        kind: "remote_dispatch_error".to_string(),
                        message: "remote task dispatch failed".to_string(),
                    },
                ),
            ),
        )
            .into_response()
    }
}

/// Build the route's stable `{kind, message}` error shape.
pub fn dispatch_error_response(kind: &str, message: &str) -> DispatchErrorResponse {
    let status = match kind {
        "remote_space_unmapped" | "remote_task_already_running" => StatusCode::CONFLICT,
        "remote_task_not_found" => StatusCode::NOT_FOUND,
        "remote_sync_pending" => StatusCode::SERVICE_UNAVAILABLE,
        "remote_storage_error" | "remote_start_error" => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::BAD_REQUEST,
    };
    let body = serde_json::to_vec(&RemoteTaskDispatchErrorBody {
        kind: kind.to_string(),
        message: message.to_string(),
    })
    .unwrap_or_else(|_| b"{\"kind\":\"remote_dispatch_error\"}".to_vec());
    DispatchErrorResponse { status, body }
}

fn error_response(kind: &str, message: impl Into<String>) -> DispatchErrorResponse {
    dispatch_error_response(kind, &message.into())
}

fn storage_error(error: impl std::fmt::Display) -> DispatchErrorResponse {
    error_response("remote_storage_error", error.to_string())
}

fn invalid_move(error: impl std::fmt::Display) -> DispatchErrorResponse {
    error_response("remote_invalid_move", error.to_string())
}

fn invalid_start(error: impl std::fmt::Display) -> DispatchErrorResponse {
    error_response("remote_invalid_start", error.to_string())
}

pub(crate) fn move_error(error: TasksError) -> DispatchErrorResponse {
    match error {
        TasksError::Database(message) | TasksError::Other(message) => storage_error(message),
        other => invalid_move(other.to_string()),
    }
}

pub(crate) fn start_error(error: SessionError) -> DispatchErrorResponse {
    match error {
        SessionError::FolderMissing { path } => invalid_start(format!("folder not found: {path}")),
        other => error_response("remote_start_error", other.to_string()),
    }
}

fn join_error(error: tokio::task::JoinError) -> DispatchErrorResponse {
    storage_error(format!("dispatch blocking task failed: {error}"))
}

async fn blocking<T, F>(f: F) -> Result<T, DispatchErrorResponse>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(f).await.map_err(join_error)
}

/// Close a just-started dispatch session after its first prompt fails, then
/// project the failure as `stalled`. Cleanup is best-effort: a close error is
/// logged and must not prevent the lifecycle projection. The worker exit is
/// awaited before projecting so a real close's own `session-closed` event is
/// queued before `stalled`; no synthetic close is published when none arrives.
pub(crate) async fn prompt_failed(
    manager: &Arc<crate::agent::SessionManager>,
    workers: &Arc<crate::agent::worker::manager::WorkerManager>,
    bus: &super::events::RemoteEventBus,
    db: &Arc<crate::storage::Db>,
    device_id: &str,
    session_id: &str,
    error: SessionError,
) {
    crate::agent::debuglog::log(&format!(
        "remote task dispatch prompt failed for {session_id}: {error}"
    ));
    let worker = workers.handle_for(session_id);
    // Subscribe before cleanup so the close cannot be missed. This is the
    // dedicated lossless lifecycle stream, not the general observability bus.
    let mut lifecycle_events = bus.subscribe_lifecycle();
    if let Err(close_error) = manager.close_session(session_id).await {
        crate::agent::debuglog::log(&format!(
            "remote task dispatch cleanup failed for {session_id}: {close_error}"
        ));
    }
    if let Some(worker) = worker {
        if tokio::time::timeout(Duration::from_secs(3), worker.exited())
            .await
            .is_err()
        {
            crate::agent::debuglog::log(&format!(
                "remote task dispatch cleanup timed out for {session_id}"
            ));
        }
    }
    // The close is emitted asynchronously by the worker's exit handling. Wait
    // for that exact session before publishing the failure projection; a real
    // close therefore precedes `stalled` on the installed consumer's ordered
    // stream, while a missing close must not invent a `session-closed` frame.
    let observed_close = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match lifecycle_events.recv().await {
                Some(frame)
                    if frame.kind == "session-closed"
                        && frame.payload.get("sessionId").and_then(|v| v.as_str())
                            == Some(session_id) =>
                {
                    return Some(frame);
                }
                Some(_) => continue,
                None => return None,
            }
        }
    })
    .await
    .unwrap_or(None);
    // The installed consumer applies the observed close asynchronously. Apply
    // the real close and then the failure projection directly before returning,
    // so a queued close cannot overwrite `stalled` after `prompt_failed` returns.
    // Publish stalled afterward on the ordered stream as well; its consumer
    // applies real close -> stalled in order, and a later explicit user close
    // can still supersede the failure projection.
    let stalled = super::events::RemoteEventFrame::new(
        "session-stalled",
        serde_json::json!({ "sessionId": session_id, "status": "stalled" }),
    );
    if let Some(closed) = observed_close {
        if let Err(error) = super::task_lifecycle::apply_event(db, device_id, &closed).await {
            crate::agent::debuglog::log(&format!(
                "remote task dispatch close projection failed for {session_id}: {error}"
            ));
        }
    }
    if let Err(error) = super::task_lifecycle::apply_event(db, device_id, &stalled).await {
        crate::agent::debuglog::log(&format!(
            "remote task dispatch stalled projection failed for {session_id}: {error}"
        ));
    }
    bus.publish_lifecycle_only(stalled);
}

/// `POST /remote/v1/tasks/dispatch` — start a linked local Task session.
pub(crate) async fn dispatch_task(
    State(state): State<ServerState>,
    Json(request): Json<RemoteTaskDispatchRequest>,
) -> impl IntoResponse {
    if !super::server::gate(&state) {
        return super::server::forbidden();
    }
    match dispatch_for_test(state, request).await {
        Ok(row) => {
            Json(serde_json::to_value(row).unwrap_or(serde_json::Value::Null)).into_response()
        }
        Err(response) => response.into_response(),
    }
}

/// How long dispatch waits for a bounded synchronization before declaring the
/// target's board "sync-pending". The Target may have just pulled the Space
/// link or the Task row; a short bounded wait covers that without relying on
/// a lucky background sync cycle.
pub const DISPATCH_SYNC_WAIT: Duration = Duration::from_millis(500);

/// The distinct error kind returned when the Task is not yet visible on the
/// Target after a bounded wait — the board is sync-pending, not missing.
pub const SYNC_PENDING_ERROR_KIND: &str = "remote_sync_pending";

/// Compare two Space path spellings for equality after canonicalization.
///
/// The tasks/stages tables store whatever path spelling the caller passed
/// (raw), while `space_sync_links` stores the canonical key. A raw spelling
/// with `..`, a symlink, or different case on a case-insensitive FS must still
/// match the mapped Space. When either path cannot be canonicalized (missing
/// folder), fall back to the exact string comparison.
fn space_paths_match(stored: &str, linked: &str) -> bool {
    if stored == linked {
        return true;
    }
    match (std::fs::canonicalize(stored), std::fs::canonicalize(linked)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Reconcile saved `running` remote-link rows against live session/worker
/// state before the dispatch guard reads them.
///
/// A row saved as `running` whose session is NOT live (no live session in the
/// manager and no attached worker) is STALE: the app crashed or the worker
/// died without a lifecycle event. Mark it `stalled` through the existing
/// dirty status writer so the board and sync converge. A genuinely live
/// session is left untouched and still excludes a second dispatch.
async fn reconcile_stale_running_rows(
    state: &ServerState,
    space_path: &str,
    task_id: &str,
    device_id: &str,
) -> Result<(), DispatchErrorResponse> {
    let db = state.db.clone();
    let space = space_path.to_string();
    let task = task_id.to_string();
    let device = device_id.to_string();
    let rows = blocking(move || db.list_remote_task_sessions_for_space(&space))
        .await?
        .map_err(storage_error)?;
    for row in rows {
        if row.task_id != task || row.device_id != device || row.status != "running" {
            continue;
        }
        // Process liveness, not registry presence: crash paths deliberately
        // retain both the session's `live` row and its worker entry. A live
        // session still excludes a second dispatch; an exited/reaping worker
        // does not.
        let live = state.sessions.has_live_session(&row.session_id).await;
        if live {
            continue;
        }
        // Stale: mark it `stalled` through the existing dirty status writer.
        let db = state.db.clone();
        let task_id = row.task_id.clone();
        let device_id = row.device_id.clone();
        let session_id = row.session_id.clone();
        blocking(move || {
            db.update_remote_task_session_status(&task_id, &device_id, &session_id, "stalled")
        })
        .await?
        .map_err(storage_error)?;
    }
    Ok(())
}

/// Testable dispatch core, shared by the HTTP route and the loopback integration test.
pub async fn dispatch_for_test(
    state: ServerState,
    request: RemoteTaskDispatchRequest,
) -> Result<RemoteTaskSessionRow, DispatchErrorResponse> {
    let _dispatch = state.task_dispatch.lock().await;
    let db = state.db.clone();
    let sync_key = request.space_sync_key.clone();
    let local_space = blocking(move || db.local_space_path_for_sync_key(&sync_key))
        .await?
        .map_err(storage_error)?
        .ok_or_else(|| {
            error_response(
                "remote_space_unmapped",
                "This Space is not linked on the target machine.",
            )
        })?;

    // The Task lookup and its Space comparison are canonical-safe: the stored
    // `space_path` may be a raw spelling of the linked Space. A bounded wait
    // covers the case where a pull just landed the Task row; on timeout the
    // board is sync-pending, not missing.
    let db = state.db.clone();
    let task_id = request.task_id.clone();
    let linked = local_space.clone();
    let task = blocking(move || db.get_task(&task_id))
        .await?
        .map_err(storage_error)?
        .filter(|task| space_paths_match(&task.space_path, &linked));
    let task = match task {
        Some(task) => task,
        None => {
            // Bounded wait: the Target may have just pulled the Task. Poll
            // briefly, then return a distinct sync-pending error on timeout.
            let deadline = tokio::time::Instant::now() + DISPATCH_SYNC_WAIT;
            loop {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let db = state.db.clone();
                let task_id = request.task_id.clone();
                let linked = local_space.clone();
                let found = blocking(move || db.get_task(&task_id))
                    .await?
                    .map_err(storage_error)?
                    .filter(|task| space_paths_match(&task.space_path, &linked));
                if let Some(task) = found {
                    break task;
                }
                if tokio::time::Instant::now() >= deadline {
                    return Err(error_response(
                        SYNC_PENDING_ERROR_KIND,
                        "The Task is not yet visible on the target machine; the board may still be syncing. Please retry.",
                    ));
                }
            }
        }
    };

    // Reconcile stale `running` rows against live state BEFORE the guard, so a
    // crashed session's saved row does not block a restart forever.
    reconcile_stale_running_rows(
        &state,
        &local_space,
        &request.task_id,
        &state.device.device_id,
    )
    .await?;

    let db = state.db.clone();
    let task_id = request.task_id.clone();
    let device_id = state.device.device_id.clone();
    let running_space = local_space.clone();
    let running = blocking(move || db.list_remote_task_sessions_for_space(&running_space))
        .await?
        .map_err(storage_error)?
        .into_iter()
        .any(|row| row.task_id == task_id && row.device_id == device_id && row.status == "running");
    if running {
        return Err(error_response(
            "remote_task_already_running",
            "This Task already has a running session on this device.",
        ));
    }

    if task.stage_slug != request.stage_slug {
        crate::commands::tasks::move_task_inner(
            &state.db,
            &state.sessions,
            &state.batched,
            &state.workers,
            &local_space,
            &request.task_id,
            &request.stage_slug,
        )
        .await
        .map_err(move_error)?;
    }

    let manager = state.sessions.clone();
    let sink = state.sink.clone();
    let db = state.db.clone();
    let cwd = PathBuf::from(local_space);
    let task_id = request.task_id.clone();
    let stage_slug = request.stage_slug.clone();
    let info = crate::commands::tasks::start_task_session_inner(
        &manager,
        db.clone(),
        &sink,
        cwd,
        task_id.clone(),
        Some(stage_slug.clone()),
    )
    .await
    .map_err(start_error)?;

    let row = RemoteTaskSessionRow {
        task_id: request.task_id,
        device_id: state.device.device_id.clone(),
        device_name: state.device.device_name.clone(),
        session_id: info.session_id.clone(),
        stage_slug: Some(request.stage_slug),
        status: "running".to_string(),
        updated_at: archimedes_codes_harness::clock::now_ms(),
    };
    let db = state.db.clone();
    let row_for_write = row.clone();
    let write_result = match blocking(move || db.upsert_remote_task_session(&row_for_write)).await {
        Ok(result) => result.map_err(storage_error),
        Err(response) => Err(response),
    };
    if let Err(response) = write_result {
        if let Err(close_error) = manager.close_session(&info.session_id).await {
            crate::agent::debuglog::log(&format!(
                "remote task dispatch cleanup after link failure for {}: {close_error}",
                info.session_id
            ));
        }
        return Err(response);
    }

    let prompt_manager = manager.clone();
    let prompt_workers = state.workers.clone();
    let prompt_bus = state.bus.clone();
    let prompt_db = state.db.clone();
    let prompt_device = state.device.device_id.clone();
    let prompt_session = info.session_id.clone();
    let prompt = request.prompt;
    tokio::spawn(async move {
        if let Err(error) = prompt_manager.send_prompt(&prompt_session, prompt).await {
            prompt_failed(
                &prompt_manager,
                &prompt_workers,
                &prompt_bus,
                &prompt_db,
                &prompt_device,
                &prompt_session,
                error,
            )
            .await;
            return;
        }
        let frame = super::events::RemoteEventFrame::new(
            "agent_settled",
            serde_json::json!({ "sessionId": prompt_session, "status": "settled" }),
        );
        // `agent_settled` is internal router bookkeeping and is deliberately not
        // forwarded to the UI sink. The awaited prompt is the settle boundary, so
        // project it here rather than inventing a second bus event.
        prompt_bus.publish_lifecycle_only(frame);
    });
    Ok(row)
}
