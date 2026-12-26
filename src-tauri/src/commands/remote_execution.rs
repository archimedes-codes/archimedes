//! C5 transport contracts for the execution-directory commands.
//!
//! C4 owns the three Tauri commands and their local branches. This module
//! intentionally contains no `#[tauri::command]` and no target routes: C5
//! will provide the authenticated proxy implementation and target handlers.
//! Until then the helper bodies fail explicitly instead of pretending a
//! controller-side filesystem is target-local.

use serde::{Deserialize, Serialize};

pub use crate::commands::execution_directory::SessionExecutionDirectoryResult;
use crate::lever::remote::controller::RemoteController;

/// A target-local directory reference. `relative_path` is relative to the
/// Space identified by `space_sync_key`; it is never a controller path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDirectoryRef {
    pub space_sync_key: String,
    pub relative_path: String,
}

/// The target's execution-directory response. It has the same wire shape as
/// the unified C4 result, while retaining the C5 type name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteExecutionDirectory {
    pub session_id: String,
    pub cwd: String,
    pub outside_space: bool,
}

/// The target's Git response. C4 unwraps `summary` for its command result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSessionGitSummary {
    pub session_id: String,
    pub cwd: String,
    pub summary: Option<crate::commands::git::GitSummary>,
}

fn c5_not_implemented<T>() -> Result<T, String> {
    Err("remote execution-directory transport is not implemented (C5 helpers and target routes are absent)".to_string())
}

/// C5 proxy contract. Implemented by C5, not by this B5/C4 change.
#[allow(unused_variables)]
pub(crate) async fn proxy_get_execution_directory(
    controller: &RemoteController,
    session_id: &str,
) -> Result<RemoteExecutionDirectory, String> {
    c5_not_implemented()
}

/// C5 proxy contract. Implemented by C5, not by this B5/C4 change.
#[allow(unused_variables)]
pub(crate) async fn proxy_change_execution_directory(
    controller: &RemoteController,
    session_id: &str,
    reference: &RemoteDirectoryRef,
    approved_outside_space: bool,
) -> Result<RemoteExecutionDirectory, String> {
    c5_not_implemented()
}

/// C5 proxy contract. Implemented by C5, not by this B5/C4 change.
#[allow(unused_variables)]
pub(crate) async fn proxy_get_session_git_summary(
    controller: &RemoteController,
    session_id: &str,
) -> Result<RemoteSessionGitSummary, String> {
    c5_not_implemented()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_dtos_use_the_unified_camel_case_shape() {
        let remote = RemoteExecutionDirectory {
            session_id: "s1".to_string(),
            cwd: "/target/work".to_string(),
            outside_space: false,
        };
        let value = serde_json::to_value(remote).expect("serialize");
        assert_eq!(
            value,
            serde_json::json!({
                "sessionId": "s1",
                "cwd": "/target/work",
                "outsideSpace": false,
            })
        );
        let decoded: SessionExecutionDirectoryResult =
            serde_json::from_value(value).expect("decode unified DTO");
        assert_eq!(decoded.cwd, "/target/work");
    }

    #[test]
    fn directory_reference_is_a_portable_relative_reference() {
        let reference = RemoteDirectoryRef {
            space_sync_key: "git:example.test/repo".to_string(),
            relative_path: "nested/work".to_string(),
        };
        let value = serde_json::to_value(reference).expect("serialize");
        assert_eq!(
            value,
            serde_json::json!({
                "spaceSyncKey": "git:example.test/repo",
                "relativePath": "nested/work",
            })
        );
    }
}
