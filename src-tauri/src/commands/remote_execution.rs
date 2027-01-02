//! Target-local transport for the retained session Git-summary probe.
//!
//! The Git probe may run repository commands, so it deliberately uses the
//! controller's long-running request path. No controller filesystem path is
//! sent to or interpreted by a Target.

use serde::{Deserialize, Serialize};

use crate::lever::remote::controller::{
    RemoteController, RemoteControllerError, RemoteControllerResponse,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RemoteExecutionError {
    UnknownSession { id: String },
    Command { message: String },
    Transport { message: String },
    InvalidResponse { message: String },
}

impl RemoteExecutionError {
    pub(crate) fn into_string(self) -> String {
        match self {
            Self::UnknownSession { id } => format!("unknown session: {id}"),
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

/// The target's Git response. The command unwraps `summary` for its result.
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

pub(crate) fn git_summary_path(session_id: &str) -> Result<String, String> {
    validate_session_id(session_id)?;
    Ok(format!("/remote/v1/sessions/{session_id}/git-summary"))
}

fn decode_git_summary_response(
    session_id: &str,
    response: RemoteControllerResponse,
) -> Result<RemoteSessionGitSummary, RemoteExecutionError> {
    if response.status == reqwest::StatusCode::NOT_FOUND {
        return Err(RemoteExecutionError::UnknownSession {
            id: session_id.to_string(),
        });
    }
    if !response.status.is_success() {
        let parsed = serde_json::from_str::<serde_json::Value>(&response.body).ok();
        let message = parsed
            .as_ref()
            .and_then(|value| {
                value
                    .get("error")
                    .and_then(|error| error.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| response.body.clone());
        let message = if message.is_empty() {
            format!("remote Git summary request answered {}", response.status)
        } else {
            message
        };
        return Err(RemoteExecutionError::Command { message });
    }
    serde_json::from_str(&response.body).map_err(|error| RemoteExecutionError::InvalidResponse {
        message: format!("remote Git summary response was invalid: {error}"),
    })
}

/// Probe Git at the Target session's stored identity cwd. This may run Git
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
    decode_git_summary_response(session_id, response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_ids_are_validated_before_url_construction() {
        let valid = format!("arch_{}", uuid::Uuid::new_v4());
        assert!(validate_session_id(&valid).is_ok());
        assert!(git_summary_path(&valid).is_ok());
        for invalid in [
            "session-1",
            "arch_not-a-uuid",
            "arch_00000000-0000-0000-0000-000000000000",
            "../arch_00000000-0000-4000-8000-000000000000",
            "arch_00000000-0000-4000-8000-000000000000/other",
        ] {
            assert!(validate_session_id(invalid).is_err(), "{invalid}");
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
    fn git_summary_response_decoding_retains_transport_errors() {
        let unknown = decode_git_summary_response(
            "arch_1",
            response(reqwest::StatusCode::NOT_FOUND, "not found"),
        )
        .expect_err("404 is typed");
        assert!(matches!(
            unknown,
            RemoteExecutionError::UnknownSession { .. }
        ));

        let rejected = decode_git_summary_response(
            "arch_1",
            response(
                reqwest::StatusCode::BAD_REQUEST,
                r#"{"error":"bad session"}"#,
            ),
        )
        .expect_err("target validation error");
        assert!(matches!(
            rejected,
            RemoteExecutionError::Command { ref message } if message == "bad session"
        ));

        let malformed =
            decode_git_summary_response("arch_1", response(reqwest::StatusCode::OK, "not-json"))
                .expect_err("malformed success body");
        assert!(matches!(
            malformed,
            RemoteExecutionError::InvalidResponse { .. }
        ));
    }

    #[test]
    fn remote_errors_map_to_command_messages() {
        let unknown = RemoteExecutionError::UnknownSession {
            id: "arch_1".to_string(),
        };
        assert_eq!(unknown.into_string(), "unknown session: arch_1");
        let invalid = RemoteExecutionError::InvalidResponse {
            message: "bad response".to_string(),
        };
        assert_eq!(invalid.into_string(), "bad response");
    }
}
