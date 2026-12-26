//! C5 target-local transport for the execution-directory commands.
//!
//! C4 owns the three Tauri commands and their local branches. This module
//! intentionally contains no Tauri command attributes and no target routes. The
//! helpers below send only portable Space references; a controller absolute
//! path is never a target filesystem path.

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

/// Validate the session-id shape before it can become part of a target URL.
///
/// Production ids are `arch_<uuidv4>`; parsing the suffix as a UUID also
/// rejects path separators, query syntax, and non-v4 lookalikes.
pub(crate) fn validate_session_id(session_id: &str) -> Result<(), String> {
    let Some(suffix) = session_id.strip_prefix("arch_") else {
        return Err(format!("invalid remote session id: {session_id}"));
    };
    let uuid = uuid::Uuid::parse_str(suffix)
        .map_err(|_| format!("invalid remote session id: {session_id}"))?;
    if uuid.get_version_num() != 4 || uuid.hyphenated().to_string() != suffix {
        return Err(format!("invalid remote session id: {session_id}"));
    }
    Ok(())
}

pub(crate) fn execution_directory_path(session_id: &str) -> Result<String, String> {
    validate_session_id(session_id)?;
    Ok(format!(
        "/remote/v1/sessions/{session_id}/execution-directory"
    ))
}

pub(crate) fn git_summary_path(session_id: &str) -> Result<String, String> {
    validate_session_id(session_id)?;
    Ok(format!("/remote/v1/sessions/{session_id}/git-summary"))
}

/// Build the change body exclusively from the portable reference.
pub(crate) fn change_body(
    reference: &RemoteDirectoryRef,
    approved_outside_space: bool,
) -> serde_json::Value {
    serde_json::json!({
        "reference": reference,
        "approvedOutsideSpace": approved_outside_space,
    })
}

fn decode<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> Result<T, String> {
    serde_json::from_value(value)
        .map_err(|error| format!("remote execution response was invalid: {error}"))
}

/// Get the accepted execution directory from the target's own database and
/// filesystem. No controller path participates in this request.
pub(crate) async fn proxy_get_execution_directory(
    controller: &RemoteController,
    session_id: &str,
) -> Result<RemoteExecutionDirectory, String> {
    let path = execution_directory_path(session_id)?;
    decode(controller.get_json(&path).await?)
}

/// Change the target-local directory through a portable Space reference.
pub(crate) async fn proxy_change_execution_directory(
    controller: &RemoteController,
    session_id: &str,
    reference: &RemoteDirectoryRef,
    approved_outside_space: bool,
) -> Result<RemoteExecutionDirectory, String> {
    let path = execution_directory_path(session_id)?;
    let body = change_body(reference, approved_outside_space);
    decode(controller.post_json(&path, &body).await?)
}

/// Probe the target's accepted execution directory for Git. This may run Git
/// commands, so it deliberately uses the controller's no-total-timeout client.
pub(crate) async fn proxy_get_session_git_summary(
    controller: &RemoteController,
    session_id: &str,
) -> Result<RemoteSessionGitSummary, String> {
    let path = git_summary_path(session_id)?;
    decode(
        controller
            .post_json_long(&path, &serde_json::json!({}))
            .await?,
    )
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
    fn change_body_contains_only_the_portable_reference() {
        let reference = RemoteDirectoryRef {
            space_sync_key: "git:example.test/repo".to_string(),
            relative_path: "nested/work".to_string(),
        };
        let controller_absolute = "/home/controller/private/work";
        let body = change_body(&reference, true);
        assert_eq!(
            body,
            serde_json::json!({
                "reference": {
                    "spaceSyncKey": "git:example.test/repo",
                    "relativePath": "nested/work",
                },
                "approvedOutsideSpace": true,
            })
        );
        assert!(!body.to_string().contains(controller_absolute));
        assert!(!body.to_string().contains("cwd"));
    }

    #[test]
    fn session_ids_are_validated_before_url_construction() {
        let valid = format!("arch_{}", uuid::Uuid::new_v4());
        assert!(validate_session_id(&valid).is_ok());
        assert!(execution_directory_path(&valid).is_ok());
        assert!(git_summary_path(&valid).is_ok());
        for invalid in [
            "session-1",
            "arch_not-a-uuid",
            "arch_00000000-0000-0000-0000-000000000000",
            "../arch_00000000-0000-4000-8000-000000000000",
            "arch_00000000-0000-4000-8000-000000000000/other",
        ] {
            assert!(validate_session_id(invalid).is_err(), "{invalid}");
            assert!(execution_directory_path(invalid).is_err(), "{invalid}");
            assert!(git_summary_path(invalid).is_err(), "{invalid}");
        }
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
