//! C5 target-local transport for the execution-directory commands.
//!
//! The helpers send only portable Space references; a controller absolute path
//! is never a target filesystem path. Directory reads/changes have a finite
//! bound. Git inspection retains the controller's long-running request path.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::agent::SessionError;
pub use crate::commands::execution_directory::SessionExecutionDirectoryResult;
use crate::lever::remote::controller::{
    RemoteController, RemoteControllerError, RemoteControllerResponse,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RemoteExecutionError {
    UnknownSession { id: String },
    ApprovalRequired { reason: String },
    Command { message: String },
    Transport { message: String },
    InvalidResponse { message: String },
}

impl RemoteExecutionError {
    pub(crate) fn into_session_error(self) -> SessionError {
        match self {
            Self::UnknownSession { id } => SessionError::UnknownSession { id },
            Self::ApprovalRequired { reason } => SessionError::ApprovalRequired { reason },
            Self::Command { message } => SessionError::Command { error: message },
            Self::Transport { message } | Self::InvalidResponse { message } => {
                SessionError::Io(message)
            }
        }
    }

    pub(crate) fn into_string(self) -> String {
        match self {
            Self::UnknownSession { id } => format!("unknown session: {id}"),
            Self::ApprovalRequired { reason } => reason,
            Self::Command { message }
            | Self::Transport { message }
            | Self::InvalidResponse { message } => message,
        }
    }
}

impl From<RemoteControllerError> for RemoteExecutionError {
    fn from(error: RemoteControllerError) -> Self {
        match error {
            RemoteControllerError::Transport { message } => Self::Transport { message },
        }
    }
}

/// A target-local directory reference. `relative_path` is relative to the
/// Space identified by `space_sync_key`; it is never a controller path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDirectoryRef {
    pub space_sync_key: String,
    pub relative_path: String,
}

/// Validate the portable reference without interpreting it as a controller
/// filesystem path. Both controller and Target use this so absolute paths and
/// parent traversal are rejected consistently, including Windows spellings
/// when validation runs on POSIX.
pub(crate) fn validate_remote_relative_path(relative: &str) -> Result<(), String> {
    let windows_absolute =
        (relative.len() >= 2 && relative.as_bytes()[1] == b':') || relative.starts_with("\\\\");
    let windows_parent = relative.split(['/', '\\']).any(|part| part == "..");
    let path = Path::new(relative);
    if path.is_absolute()
        || windows_absolute
        || path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
        || windows_parent
    {
        return Err(
            "remote directory reference must be relative and cannot contain parent traversal"
                .to_string(),
        );
    }
    Ok(())
}

pub(crate) fn validate_remote_directory_ref(reference: &RemoteDirectoryRef) -> Result<(), String> {
    if reference.space_sync_key.trim().is_empty() {
        return Err("the remote Space sync key is required".to_string());
    }
    validate_remote_relative_path(&reference.relative_path)
}

/// The target's execution-directory response.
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

/// Build the change body exclusively from a target-relative path. The Target
/// derives the session's Space sync key; no controller path or local session
/// lookup participates in this request.
pub(crate) fn change_body(relative_path: &str, approved_outside_space: bool) -> serde_json::Value {
    serde_json::json!({
        "relativePath": relative_path,
        "approvedOutsideSpace": approved_outside_space,
    })
}

fn decode_execution_response<T: serde::de::DeserializeOwned>(
    session_id: &str,
    response: RemoteControllerResponse,
) -> Result<T, RemoteExecutionError> {
    if response.status == reqwest::StatusCode::NOT_FOUND {
        return Err(RemoteExecutionError::UnknownSession {
            id: session_id.to_string(),
        });
    }
    if !response.status.is_success() {
        let parsed = serde_json::from_str::<serde_json::Value>(&response.body).ok();
        let kind = parsed
            .as_ref()
            .and_then(|value| value.get("kind").and_then(|kind| kind.as_str()));
        let message = parsed
            .as_ref()
            .and_then(|value| {
                value
                    .get("error")
                    .and_then(|error| error.as_str())
                    .map(str::to_string)
            })
            .unwrap_or(response.body);
        let message = if message.is_empty() {
            format!("remote execution request answered {}", response.status)
        } else {
            message
        };
        if kind == Some("approval_required") {
            return Err(RemoteExecutionError::ApprovalRequired { reason: message });
        }
        return Err(RemoteExecutionError::Command { message });
    }
    let value = serde_json::from_str(&response.body).map_err(|error| {
        RemoteExecutionError::InvalidResponse {
            message: format!("remote execution response was invalid JSON: {error}"),
        }
    })?;
    serde_json::from_value(value).map_err(|error| RemoteExecutionError::InvalidResponse {
        message: format!("remote execution response was invalid: {error}"),
    })
}

/// Get the accepted execution directory from the target's own database and
/// filesystem. No controller path participates in this request.
pub(crate) async fn proxy_get_execution_directory(
    controller: &RemoteController,
    session_id: &str,
) -> Result<RemoteExecutionDirectory, RemoteExecutionError> {
    let path = execution_directory_path(session_id)
        .map_err(|message| RemoteExecutionError::Command { message })?;
    let response = controller
        .execution_request(reqwest::Method::GET, &path, None)
        .await?;
    decode_execution_response(session_id, response)
}

/// Change the target-local directory through a portable Space reference.
pub(crate) async fn proxy_change_execution_directory(
    controller: &RemoteController,
    session_id: &str,
    relative_path: &str,
    approved_outside_space: bool,
) -> Result<RemoteExecutionDirectory, RemoteExecutionError> {
    validate_remote_relative_path(relative_path)
        .map_err(|message| RemoteExecutionError::Command { message })?;
    let path = execution_directory_path(session_id)
        .map_err(|message| RemoteExecutionError::Command { message })?;
    let body = change_body(relative_path, approved_outside_space);
    let response = controller
        .execution_request(reqwest::Method::POST, &path, Some(&body))
        .await?;
    decode_execution_response(session_id, response)
}

/// Probe the target's accepted execution directory for Git. This may run Git
/// commands, so it deliberately uses the controller's no-total-timeout client.
pub(crate) async fn proxy_get_session_git_summary(
    controller: &RemoteController,
    session_id: &str,
) -> Result<RemoteSessionGitSummary, RemoteExecutionError> {
    let path = git_summary_path(session_id)
        .map_err(|message| RemoteExecutionError::Command { message })?;
    let response = controller
        .post_json_long_response(&path, &serde_json::json!({}))
        .await?;
    decode_execution_response(session_id, response)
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
    fn change_body_contains_only_a_target_relative_path() {
        let controller_absolute = "/home/controller/private/work";
        let body = change_body("nested/work", true);
        assert_eq!(
            body,
            serde_json::json!({
                "relativePath": "nested/work",
                "approvedOutsideSpace": true,
            })
        );
        assert!(!body.to_string().contains(controller_absolute));
        assert!(!body.to_string().contains("cwd"));
        assert!(!body.to_string().contains("spaceSyncKey"));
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

    fn response(status: reqwest::StatusCode, body: &str) -> RemoteControllerResponse {
        RemoteControllerResponse {
            status,
            body: body.to_string(),
        }
    }

    #[test]
    fn response_decoding_maps_status_and_malformed_bodies() {
        let unknown = decode_execution_response::<RemoteExecutionDirectory>(
            "arch_1",
            response(reqwest::StatusCode::NOT_FOUND, "not found"),
        )
        .expect_err("404 is typed");
        assert!(matches!(
            unknown,
            RemoteExecutionError::UnknownSession { .. }
        ));

        let rejected = decode_execution_response::<RemoteExecutionDirectory>(
            "arch_1",
            response(
                reqwest::StatusCode::BAD_REQUEST,
                r#"{"error":"bad directory"}"#,
            ),
        )
        .expect_err("target validation error");
        assert!(matches!(
            rejected,
            RemoteExecutionError::Command { ref message } if message == "bad directory"
        ));

        let malformed = decode_execution_response::<RemoteExecutionDirectory>(
            "arch_1",
            response(reqwest::StatusCode::OK, "not-json"),
        )
        .expect_err("malformed success body");
        assert!(matches!(
            malformed,
            RemoteExecutionError::InvalidResponse { .. }
        ));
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

    #[test]
    fn response_decoding_preserves_approval_required_kind_and_ignores_prose_without_kind() {
        let approval = decode_execution_response::<RemoteExecutionDirectory>(
            "arch_1",
            response(
                reqwest::StatusCode::BAD_REQUEST,
                r#"{"kind":"approval_required","error":"custom outside-space notice"}"#,
            ),
        )
        .expect_err("approval_required kind is typed");
        assert_eq!(
            approval,
            RemoteExecutionError::ApprovalRequired {
                reason: "custom outside-space notice".to_string(),
            }
        );
        let session_err = approval.into_session_error();
        assert_eq!(session_err.kind(), "approval_required");
        assert_eq!(session_err.to_string(), "custom outside-space notice");

        let prose_only = decode_execution_response::<RemoteExecutionDirectory>(
            "arch_1",
            response(
                reqwest::StatusCode::BAD_REQUEST,
                r#"{"error":"execution directory is outside the session Space; approval is required"}"#,
            ),
        )
        .expect_err("prose without approval_required kind stays Command");
        assert!(matches!(prose_only, RemoteExecutionError::Command { .. }));
    }

    #[test]
    fn remote_errors_map_without_widening_session_error() {
        let unknown = RemoteExecutionError::UnknownSession {
            id: "arch_1".to_string(),
        };
        assert!(matches!(
            unknown.into_session_error(),
            SessionError::UnknownSession { .. }
        ));
        let invalid = RemoteExecutionError::InvalidResponse {
            message: "bad response".to_string(),
        };
        assert!(matches!(invalid.into_session_error(), SessionError::Io(_)));
    }
}
