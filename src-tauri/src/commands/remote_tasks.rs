use std::sync::Arc;

use tauri::State;

use crate::lever::remote::controller::{
    LeverTargetDiscovery, RemoteController, RemoteTargetSummary, TargetDiscovery,
};
use crate::lever::remote::events::TeeEventSink;
use crate::lever::remote::task_dispatch::RemoteTaskDispatchRequest;
use crate::lever::remote::ActiveTargetState;
use crate::lever::store;
use crate::lever::sync::{run_once, Trigger};
use crate::storage::{Db, RemoteTaskSessionRow};

/// The error type shared by the remote Task commands.
#[derive(Debug, Clone, thiserror::Error)]
pub enum RemoteTasksError {
    #[error("{0}")]
    Other(String),
    #[error("{message}")]
    Dispatch { kind: String, message: String },
}

impl From<RemoteTasksError> for tauri::ipc::InvokeError {
    fn from(error: RemoteTasksError) -> Self {
        Self(match error {
            RemoteTasksError::Dispatch { kind, message } => serde_json::json!({
                "kind": kind,
                "message": message,
            }),
            other => serde_json::json!({
                "kind": "remote_tasks",
                "message": other.to_string(),
            }),
        })
    }
}

/// Resolve the portable identity the Target route needs without trusting a
/// caller-supplied path. The Space must already have a portable sync-key link;
/// dispatch must not silently link an unlinked Space.
fn dispatch_request(
    db: &Db,
    task_id: &str,
    stage_slug: &str,
    prompt: &str,
) -> Result<RemoteTaskDispatchRequest, RemoteTasksError> {
    let task = db
        .get_task(task_id)
        .map_err(|error| RemoteTasksError::Other(error.to_string()))?
        .ok_or_else(|| RemoteTasksError::Other(format!("remote task {task_id} was not found")))?;
    let space_sync_key = db
        .space_sync_key_for(&task.space_path)
        .map_err(|error| RemoteTasksError::Other(error.to_string()))?
        .ok_or_else(|| {
            RemoteTasksError::Other(format!(
                "Space {} has no portable sync key; link it before dispatching remotely",
                task.space_path
            ))
        })?;
    Ok(RemoteTaskDispatchRequest {
        task_id: task.id,
        space_sync_key,
        stage_slug: stage_slug.to_string(),
        prompt: prompt.to_string(),
    })
}

/// Select the requested target from fresh Lever discovery. The selected summary
/// carries the TLS pin used by `RemoteController::connect`; no plaintext
/// fallback exists.
async fn discover_target(
    credential_dir: &Arc<crate::commands::lever::LeverCredentialDir>,
    device_id: &str,
) -> Result<RemoteTargetSummary, RemoteTasksError> {
    let discovery = LeverTargetDiscovery::new(credential_dir.0.clone());
    let targets = discovery
        .list_targets()
        .await
        .map_err(RemoteTasksError::Other)?;
    targets
        .into_iter()
        .find(|target| target.device_id == device_id)
        .ok_or_else(|| RemoteTasksError::Other(format!("remote target {device_id} was not found")))
}

/// Connect the selected target when it is not already active, then dispatch via
/// that controller's pinned HTTPS client. The connection uses the same lifecycle
/// as the Target switcher, so a failed dispatch cannot leave a plaintext or
/// unpinned transport behind.
async fn dispatch_to_controller(
    sink: &Arc<TeeEventSink>,
    credential_dir: &Arc<crate::commands::lever::LeverCredentialDir>,
    active: &Arc<ActiveTargetState>,
    device_id: &str,
    request: RemoteTaskDispatchRequest,
) -> Result<RemoteTaskSessionRow, RemoteTasksError> {
    if let Some(controller) = active.controller() {
        if controller.summary.device_id == device_id {
            return dispatch_with_controller(controller, request).await;
        }
    }
    let target = discover_target(credential_dir, device_id).await?;
    let credential = store::load(&store::credential_path_in(&credential_dir.0))
        .ok_or_else(|| RemoteTasksError::Other("lever: not paired".to_string()))?;
    let (controller, _events) = RemoteController::connect(target, credential, sink.clone())
        .await
        .map_err(RemoteTasksError::Other)?;
    let result = dispatch_with_controller(controller.clone(), request).await;
    controller.shutdown();
    result
}

async fn dispatch_with_controller(
    controller: RemoteController,
    request: RemoteTaskDispatchRequest,
) -> Result<RemoteTaskSessionRow, RemoteTasksError> {
    let body = serde_json::to_value(request).map_err(|error| {
        RemoteTasksError::Other(format!("could not encode remote dispatch: {error}"))
    })?;
    let value = controller
        .post_json("/remote/v1/tasks/dispatch", &body)
        .await
        .map_err(|error| {
            if let Some(start) = error.find('{') {
                if let Some(end) = error.rfind('}') {
                    if end > start {
                        if let Ok(body) =
                            serde_json::from_str::<serde_json::Value>(&error[start..=end])
                        {
                            if let (Some(kind), Some(message)) = (
                                body.get("kind").and_then(|v| v.as_str()),
                                body.get("message").and_then(|v| v.as_str()),
                            ) {
                                return RemoteTasksError::Dispatch {
                                    kind: kind.to_string(),
                                    message: message.to_string(),
                                };
                            }
                        }
                    }
                }
            }
            RemoteTasksError::Other(error)
        })?;
    serde_json::from_value(value).map_err(|error| {
        RemoteTasksError::Other(format!("remote dispatch returned an invalid link: {error}"))
    })
}

/// List the Lever-synchronised remote Session links for one Space. Remote
/// Sessions deliberately have no local `sessions` row, so this is the only read
/// that can paint their badges without inventing transcript state.
#[tauri::command]
pub async fn list_remote_task_sessions(
    db: State<'_, Arc<Db>>,
    space_path: String,
) -> Result<Vec<RemoteTaskSessionRow>, RemoteTasksError> {
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        db.list_remote_task_sessions_for_space(&space_path)
            .map_err(|error| RemoteTasksError::Other(error.to_string()))
    })
    .await
    .map_err(|error| RemoteTasksError::Other(error.to_string()))?
}

/// Run one best-effort Lever cycle before dispatch when pairing and the vault are unlocked.
/// Failures are deliberately logged and ignored: they must not make a valid dispatch fail.
async fn best_effort_pre_dispatch_sync(
    db: &Arc<Db>,
    credential_dir: &Arc<crate::commands::lever::LeverCredentialDir>,
) {
    let Some(credential) = store::load(&store::credential_path_in(&credential_dir.0)) else {
        return;
    };
    let Some(vault_key) = crate::commands::lever::take_vault_key(&credential.owner_hint) else {
        return;
    };
    let Some(client) = crate::lever::sync::client_for(&credential) else {
        crate::agent::debuglog::log("lever remote: pre-dispatch sync skipped: invalid lever URL");
        return;
    };
    let db = db.clone();
    let owner = credential.owner_hint.clone();
    let result = run_once(&db, &client, &owner, vault_key, Trigger::Cycle).await;
    if let Err(error) = result {
        crate::agent::debuglog::log(&format!(
            "lever remote: pre-dispatch sync failed; continuing dispatch: {error}"
        ));
    }
}

/// Write the Target's returned row into the dispatcher's local DB immediately.
async fn upsert_dispatched_row(
    db: &Arc<Db>,
    row: RemoteTaskSessionRow,
) -> Result<(), RemoteTasksError> {
    let db = db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let existing = db
            .list_remote_task_sessions_for_device_session(&row.device_id, &row.session_id)
            .map_err(|error| RemoteTasksError::Other(error.to_string()))?;
        if existing
            .iter()
            .any(|current| current.task_id == row.task_id && current.updated_at >= row.updated_at)
        {
            return Ok(());
        }
        db.upsert_remote_task_session(&row)
            .map_err(|error| RemoteTasksError::Other(error.to_string()))
    })
    .await
    .map_err(|error| RemoteTasksError::Other(error.to_string()))?
}

/// Dispatch a Task to a selected remote Target. The renderer composes the launch
/// message with the existing `buildLaunchMessage` rules; Rust resolves the Task
/// and portable Space identity and the Target performs the linked local start.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn dispatch_task_to_remote(
    db: State<'_, Arc<Db>>,
    active: State<'_, Arc<ActiveTargetState>>,
    sink: State<'_, Arc<TeeEventSink>>,
    credential_dir: State<'_, Arc<crate::commands::lever::LeverCredentialDir>>,
    task_id: String,
    device_id: String,
    stage_slug: String,
    prompt: String,
) -> Result<RemoteTaskSessionRow, RemoteTasksError> {
    let db = db.inner().clone();
    let credential_dir = credential_dir.inner().clone();
    let request = {
        let db = db.clone();
        tauri::async_runtime::spawn_blocking(move || {
            dispatch_request(&db, &task_id, &stage_slug, &prompt)
        })
        .await
        .map_err(|error| RemoteTasksError::Other(error.to_string()))?
    }?;
    best_effort_pre_dispatch_sync(&db, &credential_dir).await;
    let row = dispatch_to_controller(
        sink.inner(),
        &credential_dir,
        active.inner(),
        &device_id,
        request,
    )
    .await?;
    upsert_dispatched_row(&db, row.clone()).await?;
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::TaskRow;

    fn db_with_task() -> (crate::test_support::ScratchDir, Db, String, TaskRow) {
        let dir = crate::test_support::ScratchDir::in_env_temp("remote-task-command-", "scratch");
        let db = Db::open(&dir.join("test.db")).expect("test database opens");
        let space = dir.join("space");
        std::fs::create_dir(&space).expect("Space directory exists");
        // Use the CANONICAL path — the stored key APIs (stages, tasks, remote
        // links) key by the canonical `spaces.path`.
        let space = std::fs::canonicalize(&space)
            .expect("canonicalize space")
            .display()
            .to_string();
        db.upsert_space(&space, true).expect("Space row exists");
        let task = db
            .create_task(&space, "Remote card", None, Some("research"))
            .expect("Task row exists");
        db.set_space_sync_key(&space, "git:example.com/team/shared")
            .expect("portable Space key exists");
        (dir, db, space, task)
    }

    #[test]
    fn dispatch_request_resolves_the_task_and_portable_space_identity() {
        let (_dir, db, _space, task) = db_with_task();
        let request = dispatch_request(&db, &task.id, "research", "Let's work on Research.")
            .expect("dispatch request resolves");
        assert_eq!(request.task_id, task.id);
        assert_eq!(request.space_sync_key, "git:example.com/team/shared");
        assert_eq!(request.stage_slug, "research");
        assert_eq!(request.prompt, "Let's work on Research.");
    }

    #[test]
    fn dispatch_request_refuses_an_unlinked_space() {
        let dir = crate::test_support::ScratchDir::in_env_temp("remote-task-unlinked-", "scratch");
        let db = Db::open(&dir.join("test.db")).expect("test database opens");
        let space = dir.join("missing-space").to_string_lossy().to_string();
        db.upsert_space(&space, true).expect("Space row exists");
        let task = db
            .create_task(&space, "Remote card", None, Some("research"))
            .expect("Task row exists");
        let error = dispatch_request(&db, &task.id, "research", "prompt")
            .expect_err("an unlinked Space cannot be dispatched");
        assert!(error.to_string().contains("no portable sync key"));
    }

    #[test]
    fn dispatch_request_refuses_a_missing_task() {
        let (_dir, db, _space, _task) = db_with_task();
        let error = dispatch_request(&db, "tsk_missing", "research", "prompt")
            .expect_err("a missing Task cannot be dispatched");
        assert!(error.to_string().contains("was not found"));
    }

    #[tokio::test]
    async fn successful_dispatch_row_is_upserted_into_the_local_database() {
        let (_dir, db, space, task) = db_with_task();
        let row = RemoteTaskSessionRow {
            task_id: task.id.clone(),
            device_id: "device-b".to_string(),
            device_name: "PC B".to_string(),
            session_id: "arch_dispatched".to_string(),
            stage_slug: Some("research".to_string()),
            status: "running".to_string(),
            updated_at: 100,
        };
        let db = Arc::new(db);
        upsert_dispatched_row(&db, row).await.expect("local upsert");
        let rows = db
            .list_remote_task_sessions_for_space(&space)
            .expect("remote rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].session_id, "arch_dispatched");
        assert_eq!(rows[0].device_id, "device-b");
    }

    #[tokio::test]
    async fn a_stale_running_dispatch_row_does_not_overwrite_a_newer_local_row() {
        let (_dir, db, _space, task) = db_with_task();
        let db = Arc::new(db);
        let current = RemoteTaskSessionRow {
            task_id: task.id.clone(),
            device_id: "device-b".to_string(),
            device_name: "PC B".to_string(),
            session_id: "arch_dispatched".to_string(),
            stage_slug: Some("research".to_string()),
            status: "closed".to_string(),
            updated_at: 200,
        };
        db.upsert_remote_task_session(&current).expect("local row");
        let stale = RemoteTaskSessionRow {
            status: "running".to_string(),
            updated_at: 100,
            ..current.clone()
        };

        upsert_dispatched_row(&db, stale)
            .await
            .expect("stale upsert is ignored");

        let rows = db
            .list_remote_task_sessions_for_device_session("device-b", "arch_dispatched")
            .expect("remote row");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, "closed");
        assert_eq!(rows[0].updated_at, 200);

        upsert_dispatched_row(
            &db,
            RemoteTaskSessionRow {
                status: "running".to_string(),
                updated_at: 200,
                ..current
            },
        )
        .await
        .expect("equal-timestamp upsert is ignored");
        let rows = db
            .list_remote_task_sessions_for_device_session("device-b", "arch_dispatched")
            .expect("remote row");
        assert_eq!(rows[0].status, "closed");
        assert_eq!(rows[0].updated_at, 200);
    }

    #[tokio::test]
    async fn an_unpaired_install_skips_optional_pre_dispatch_sync() {
        let (_dir, db, _space, _task) = db_with_task();
        let credentials =
            crate::test_support::ScratchDir::in_env_temp("remote-task-credentials-", "scratch");
        let credential_dir = Arc::new(crate::commands::lever::LeverCredentialDir(
            credentials.to_path_buf(),
        ));
        best_effort_pre_dispatch_sync(&Arc::new(db), &credential_dir).await;
    }
}
