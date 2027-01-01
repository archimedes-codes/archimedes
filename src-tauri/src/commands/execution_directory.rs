//! Unified session execution-directory IPC commands (B5 / plan C4).
//!
//! The three commands in this module are the only directory-change IPC surface.
//! Local changes delegate to [`SessionManager::change_execution_directory`],
//! which remains the sole owner of persistence and the accepted event. Remote
//! changes carry a target-relative path. The controller never reads a local
//! session row or interprets that path as a controller filesystem path; the
//! Target derives the session's Space sync key and resolves it locally.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::agent::{EventSink, SessionError, SessionManager};
use crate::commands::remote_execution::{
    proxy_change_execution_directory, proxy_get_execution_directory, validate_remote_relative_path,
    RemoteExecutionDirectory, RemoteExecutionError,
};
use crate::lever::remote::controller::{ActiveTargetState, RemoteController};
use crate::storage::Db;

/// The unified execution-directory result used by commands, events, and the
/// frontend. `cwd` is the accepted target-local directory, never an identity
/// override.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionExecutionDirectoryResult {
    pub session_id: String,
    pub cwd: String,
    pub outside_space: bool,
}

impl From<RemoteExecutionDirectory> for SessionExecutionDirectoryResult {
    fn from(value: RemoteExecutionDirectory) -> Self {
        Self {
            session_id: value.session_id,
            cwd: value.cwd,
            outside_space: value.outside_space,
        }
    }
}

fn db_io(error: impl std::fmt::Display) -> SessionError {
    SessionError::Io(error.to_string())
}

/// Canonicalize and stat-check a directory. A missing path or a non-directory
/// is an explicit `FolderMissing`, never a silent identity fallback.
fn canonical_directory(path: &Path) -> Result<PathBuf, SessionError> {
    let canonical = std::fs::canonicalize(path).map_err(|_| SessionError::FolderMissing {
        path: path.display().to_string(),
    })?;
    if !canonical.is_dir() {
        return Err(SessionError::FolderMissing {
            path: path.display().to_string(),
        });
    }
    Ok(canonical)
}

/// Validate the requested and identity directories without changing state.
/// The facade repeats its own validation before restarting; this preflight
/// lets the command construct the unified result and the remote reference.
fn change_paths(
    db: &Db,
    session_id: &str,
    cwd: &str,
) -> Result<(PathBuf, PathBuf, bool), SessionError> {
    let row =
        db.session(session_id)
            .map_err(db_io)?
            .ok_or_else(|| SessionError::UnknownSession {
                id: session_id.to_string(),
            })?;
    let requested = canonical_directory(Path::new(cwd))?;
    let identity = canonical_directory(Path::new(&row.cwd))?;
    let outside = !requested.starts_with(&identity);
    Ok((requested, identity, outside))
}

/// Local change preflight followed by the one public facade call. This
/// function deliberately does not write C1 or emit an accepted event.
async fn change_local(
    manager: &SessionManager,
    sink: &Arc<dyn EventSink>,
    db: &Db,
    session_id: &str,
    cwd: &str,
    approved_outside_space: bool,
) -> Result<SessionExecutionDirectoryResult, SessionError> {
    let (requested, identity, _) = change_paths(db, session_id, cwd)?;
    let accepted = manager
        .change_execution_directory(session_id, &requested, approved_outside_space, sink)
        .await?;
    let outside = !accepted.starts_with(&identity);
    Ok(SessionExecutionDirectoryResult {
        session_id: session_id.to_string(),
        cwd: accepted.to_string_lossy().into_owned(),
        outside_space: outside,
    })
}

/// Validate a target-relative directory without interpreting it as a
/// controller filesystem path. The Target derives the Space sync key from its
/// own session row and resolves the path against that target-local Space.
fn validate_remote_relative(relative_path: &str) -> Result<(), SessionError> {
    validate_remote_relative_path(relative_path).map_err(|error| SessionError::Command { error })
}

async fn change_remote(
    controller: &RemoteController,
    relative_path: String,
    session_id: &str,
    approved_outside_space: bool,
) -> Result<SessionExecutionDirectoryResult, SessionError> {
    validate_remote_relative(&relative_path)?;
    let accepted = proxy_change_execution_directory(
        controller,
        session_id,
        &relative_path,
        approved_outside_space,
    )
    .await
    .map_err(RemoteExecutionError::into_session_error)?;
    Ok(accepted.into())
}

/// Read the local C1 execution directory (or identity fallback), validate it,
/// and compute `outsideSpace` against the session's identity cwd. Unknown
/// sessions answer `None`; a saved directory that vanished is an error.
pub(crate) fn local_execution_directory(
    db: &Db,
    session_id: &str,
) -> Result<Option<SessionExecutionDirectoryResult>, String> {
    let Some(execution) = db
        .session_execution_dir_or_identity(session_id)
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    let Some(row) = db.session(session_id).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let cwd = canonical_directory(Path::new(&execution)).map_err(|e| e.to_string())?;
    let identity = canonical_directory(Path::new(&row.cwd)).map_err(|e| e.to_string())?;
    Ok(Some(SessionExecutionDirectoryResult {
        session_id: session_id.to_string(),
        cwd: cwd.to_string_lossy().into_owned(),
        outside_space: !cwd.starts_with(&identity),
    }))
}

async fn get_remote(
    controller: &RemoteController,
    session_id: &str,
) -> Result<Option<SessionExecutionDirectoryResult>, String> {
    let accepted = proxy_get_execution_directory(controller, session_id)
        .await
        .map_err(RemoteExecutionError::into_string)?;
    Ok(Some(accepted.into()))
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn change_session_execution_directory(
    sink: State<'_, Arc<dyn EventSink>>,
    state: State<'_, Arc<SessionManager>>,
    active: State<'_, Arc<ActiveTargetState>>,
    db: State<'_, Arc<Db>>,
    session_id: String,
    cwd: Option<String>,
    relative_path: Option<String>,
    approved_outside_space: bool,
) -> Result<SessionExecutionDirectoryResult, SessionError> {
    if let Some(controller) = active.controller() {
        let relative_path = relative_path.ok_or_else(|| SessionError::Command {
            error: "a remote execution-directory change requires a target-relative path"
                .to_string(),
        })?;
        change_remote(
            &controller,
            relative_path,
            &session_id,
            approved_outside_space,
        )
        .await
    } else {
        let cwd = cwd.ok_or_else(|| SessionError::Command {
            error: "a local execution-directory change requires cwd".to_string(),
        })?;
        change_local(
            state.inner(),
            sink.inner(),
            db.inner(),
            &session_id,
            &cwd,
            approved_outside_space,
        )
        .await
    }
}

#[tauri::command]
pub async fn get_session_execution_directory(
    active: State<'_, Arc<ActiveTargetState>>,
    db: State<'_, Arc<Db>>,
    session_id: String,
) -> Result<Option<SessionExecutionDirectoryResult>, String> {
    if let Some(controller) = active.controller() {
        get_remote(&controller, &session_id).await
    } else {
        local_execution_directory(db.inner(), &session_id)
    }
}

/// The session CONTEXT directory pull API (ADR: session context and worktree
/// tools). This reads the `session_context_dirs` side table — the metadata-only
/// Git/Sidebar context directory — and NEVER touches `sessions.cwd`,
/// `session_execution_dirs`, `StartEnv.execution_cwd`, the ACP process cwd, or
/// the shell cwd. It is the renderer's PULL form of the
/// `session-context-directory` event: the event is the instant push, this
/// command is the reload backstop (the same push/pull pairing the execution
/// directory uses).
///
/// Unlike `get_session_execution_directory`, there is NO identity fallback and
/// NO remote proxy: the context directory is metadata only, and `None` means
/// "no context override" — never "the identity cwd". Callers that need a
/// fallback (the SidePane Git summary) make that choice explicitly.
#[tauri::command]
pub async fn get_session_context_directory(
    db: State<'_, Arc<Db>>,
    session_id: String,
) -> Result<Option<String>, String> {
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        db.session_context_dir(&session_id)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::ScratchDir;
    use crate::types::SessionInfo;

    fn record(db: &Db, id: &str, cwd: &Path) {
        db.record_session(&SessionInfo {
            session_id: id.to_string(),
            cwd: cwd.to_path_buf(),
            capabilities: serde_json::json!({ "loadSession": true }),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("record session");
    }

    fn fresh() -> (ScratchDir, Db) {
        let dir = ScratchDir::in_env_temp("execution-directory-", "commands");
        let db = Db::open(&dir.join("test.db")).expect("db opens");
        (dir, db)
    }

    #[test]
    fn context_directory_command_delegates_its_sync_db_read_to_spawn_blocking() {
        let source = include_str!("execution_directory.rs");
        let start = source
            .find("pub async fn get_session_context_directory")
            .expect("context-directory command");
        let end = source[start..]
            .find("#[cfg(test)]")
            .map(|offset| start + offset)
            .expect("test module after context-directory command");
        let command = &source[start..end];
        assert!(
            command.contains("spawn_blocking"),
            "the synchronous Db read must not run on the async worker"
        );
    }

    #[test]
    fn dto_serializes_exactly_the_unified_keys() {
        let value = serde_json::to_value(SessionExecutionDirectoryResult {
            session_id: "s1".to_string(),
            cwd: "/work".to_string(),
            outside_space: true,
        })
        .expect("serialize");
        assert_eq!(
            value,
            serde_json::json!({
                "sessionId": "s1",
                "cwd": "/work",
                "outsideSpace": true,
            })
        );
    }

    #[test]
    fn local_read_falls_back_to_identity_and_reports_unknown_as_none() {
        let (dir, db) = fresh();
        let identity = dir.join("identity");
        std::fs::create_dir(&identity).expect("identity");
        record(&db, "s1", &identity);

        let result = local_execution_directory(&db, "s1")
            .expect("local read")
            .expect("known session");
        let canonical = std::fs::canonicalize(&identity).expect("canonical");
        assert_eq!(result.cwd, canonical.to_string_lossy());
        assert!(!result.outside_space);
        assert_eq!(local_execution_directory(&db, "missing").unwrap(), None);
    }

    #[test]
    fn local_read_uses_the_accepted_descendant_and_marks_outside_space() {
        let (dir, db) = fresh();
        let identity = dir.join("identity");
        let nested = identity.join("nested");
        let outside = dir.join("outside");
        std::fs::create_dir_all(&nested).expect("nested");
        std::fs::create_dir(&outside).expect("outside");
        record(&db, "s1", &identity);
        db.set_session_execution_dir("s1", nested.to_str().unwrap())
            .expect("set nested");
        assert!(
            !local_execution_directory(&db, "s1")
                .unwrap()
                .unwrap()
                .outside_space
        );

        db.set_session_execution_dir("s1", outside.to_str().unwrap())
            .expect("set outside");
        assert!(
            local_execution_directory(&db, "s1")
                .unwrap()
                .unwrap()
                .outside_space
        );
    }

    #[test]
    fn local_read_rejects_a_missing_saved_directory() {
        let (dir, db) = fresh();
        let identity = dir.join("identity");
        std::fs::create_dir(&identity).expect("identity");
        record(&db, "s1", &identity);
        let missing = dir.join("missing");
        std::fs::create_dir(&missing).expect("temporary directory");
        db.set_session_execution_dir("s1", missing.to_str().unwrap())
            .expect("set temporary directory");
        std::fs::remove_dir(&missing).expect("remove saved directory");
        assert!(local_execution_directory(&db, "s1").is_err());
    }

    #[test]
    fn portable_remote_reference_is_validated_without_a_controller_session_row() {
        validate_remote_relative_path("nested/work").expect("valid target-relative path");

        for relative_path in [
            "/controller/absolute",
            "../outside",
            "nested/../../outside",
            r"C:\controller\absolute",
            "C:controller-relative-with-drive",
            r"\\server\share\outside",
        ] {
            let error = validate_remote_relative_path(relative_path)
                .expect_err("unsafe references must not reach the Target");
            assert!(error.to_string().contains("relative"));
        }
    }
}
