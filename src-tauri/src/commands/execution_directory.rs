//! Unified session execution-directory IPC commands (B5 / plan C4).
//!
//! The three commands in this module are the only directory-change IPC surface.
//! Local changes delegate to [`SessionManager::change_execution_directory`],
//! which remains the sole owner of persistence and the accepted event. Remote
//! changes build a portable reference from the controller's local session row;
//! C5 supplies the actual proxy transport and target routes separately.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::agent::{EventSink, SessionError, SessionManager};
use crate::commands::remote_execution::{
    proxy_change_execution_directory, proxy_get_execution_directory, RemoteDirectoryRef,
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

fn db_io(error: impl std::fmt::Display) -> SessionError {
    SessionError::Io(error.to_string())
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

/// Build the C5 reference for a remote change. Only identity or a descendant
/// can be mapped; an outside path is refused before any network operation.
fn remote_reference(
    db: &Db,
    session_id: &str,
    cwd: &str,
) -> Result<RemoteDirectoryRef, SessionError> {
    let (requested, identity, outside) = change_paths(db, session_id, cwd)?;
    if outside {
        return Err(SessionError::Command {
            error: "remote execution directory is outside the session identity; an explicit target-local mapping is required"
                .to_string(),
        });
    }
    let identity_text = identity.to_string_lossy().into_owned();
    let space_sync_key = db
        .space_sync_key_for(&identity_text)
        .map_err(db_io)?
        .ok_or_else(|| SessionError::Command {
            error: "remote execution directory has no Space sync-key mapping".to_string(),
        })?;
    let relative = requested
        .strip_prefix(&identity)
        .map_err(|_| SessionError::Command {
            error: "remote execution directory could not be made relative to identity".to_string(),
        })?;
    Ok(RemoteDirectoryRef {
        space_sync_key,
        relative_path: relative.to_string_lossy().into_owned(),
    })
}

async fn change_remote(
    controller: &RemoteController,
    db: &Db,
    session_id: &str,
    cwd: &str,
    approved_outside_space: bool,
) -> Result<SessionExecutionDirectoryResult, SessionError> {
    let reference = remote_reference(db, session_id, cwd)?;
    let accepted = proxy_change_execution_directory(
        controller,
        session_id,
        &reference,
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

#[tauri::command]
pub async fn change_session_execution_directory(
    sink: State<'_, Arc<dyn EventSink>>,
    state: State<'_, Arc<SessionManager>>,
    active: State<'_, Arc<ActiveTargetState>>,
    db: State<'_, Arc<Db>>,
    session_id: String,
    cwd: String,
    approved_outside_space: bool,
) -> Result<SessionExecutionDirectoryResult, SessionError> {
    if let Some(controller) = active.controller() {
        change_remote(
            &controller,
            db.inner(),
            &session_id,
            &cwd,
            approved_outside_space,
        )
        .await
    } else {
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
    fn remote_reference_maps_only_identity_or_a_descendant() {
        let (dir, db) = fresh();
        let identity = dir.join("identity");
        let nested = identity.join("nested");
        let outside = dir.join("outside");
        std::fs::create_dir_all(&nested).expect("nested");
        std::fs::create_dir(&outside).expect("outside");
        record(&db, "s1", &identity);
        db.set_space_sync_key(&identity.to_string_lossy(), "git:example.test/repo")
            .expect("sync key");

        let reference =
            remote_reference(&db, "s1", nested.to_str().unwrap()).expect("descendant reference");
        assert_eq!(reference.space_sync_key, "git:example.test/repo");
        assert_eq!(reference.relative_path, "nested");

        let error = remote_reference(&db, "s1", outside.to_str().unwrap())
            .expect_err("outside identity must not be proxied");
        assert!(error.to_string().contains("mapping is required"));
    }

    #[test]
    fn remote_reference_requires_a_sync_key() {
        let (dir, db) = fresh();
        let identity = dir.join("identity");
        std::fs::create_dir(&identity).expect("identity");
        record(&db, "s1", &identity);
        let error =
            remote_reference(&db, "s1", identity.to_str().unwrap()).expect_err("unmapped identity");
        assert!(error.to_string().contains("sync-key mapping"));
    }
}
