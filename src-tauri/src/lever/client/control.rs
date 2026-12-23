//! The lever CONTROL PLANE's HTTP calls: beat, release, targets, the event
//! stream, and the command routes.
//!
//! This sibling is the control plane's half of the typed edge. It shares
//! [`LeverClient`]'s authentication and error conventions with [`super::http`]
//! — every authenticated method stamps `Authorization: Bearer <token>` and
//! nothing else, and every failure is mapped from the STATUS LINE, never the
//! message text — but it builds its OWN `reqwest::Client` for the stream, because
//! a control stream is LONG-LIVED and must carry no total timeout
//! ([`super::http::build_streaming_client`]).
//!
//! # THE ROUTES
//!
//! | method | route | answers |
//! |---|---|---|
//! | [`LeverClient::control_beat`] | `POST /v1/control/beat` | 204 |
//! | [`LeverClient::control_release`] | `POST /v1/control/release` | 204 |
//! | [`LeverClient::control_targets`] | `GET /v1/control/targets` | 200 |
//! | [`LeverClient::control_open_stream`] | `GET /v1/control/stream` | 200 + `text/event-stream` |
//! | [`LeverClient::control_send_command`] | `POST /v1/control/commands` | 202 |
//! | [`LeverClient::control_recent_commands`] | `GET /v1/control/commands/recent` | 200 |
//!
//! Every path is a flat [`super::http`] constant with NO trailing slash — the same
//! 503-to-a-valid-credential rule as every other lever route.
//!
//! # THE GATE
//!
//! None of these methods checks `LeverSettings::control_enabled` — the gate is the
//! CALLER's job (`lib.rs`'s controller bridge reads the flag before it opens a
//! stream). The methods are the typed edge; whether to call them is a separate
//! decision that belongs to the setting, not to the HTTP layer.

use reqwest::StatusCode;
use serde::{Deserialize, Serialize};

use super::http::{
    build_streaming_client, error_message, join, malformed, read_body, unexpected, LeverClient,
    PATH_CONTROL_BEAT, PATH_CONTROL_COMMANDS, PATH_CONTROL_RECENT_COMMANDS, PATH_CONTROL_RELEASE,
    PATH_CONTROL_STREAM, PATH_CONTROL_TARGETS,
};
use super::types::LeverError;

/// A command the control plane can send to a target.
///
/// The `kind` is lever's command vocabulary (snake_case on the wire), and `target`
/// names WHICH session or space the command applies to. The `payload` is opaque
/// JSON — the control plane's command vocabulary belongs to lever, and this client
/// carries it verbatim rather than interpreting it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlCommand {
    /// The command's kind, snake_case on the wire (e.g. `"stop"`, `"steer"`).
    pub kind: String,
    /// Which session or space the command applies to.
    pub target: String,
    /// The command's payload, opaque to this client.
    pub payload: serde_json::Value,
}

/// One recent command, as lever's `commands/recent` route answers it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentCommand {
    /// The command's kind.
    pub kind: String,
    /// Which target it applied to.
    pub target: String,
    /// When the command was sent, RFC 3339.
    pub sent_at: String,
    /// Whether lever accepted it.
    pub accepted: bool,
}

/// One target the control plane can address.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlTarget {
    /// The target's id, as the control plane names it.
    pub id: String,
    /// A human-readable label, if lever carries one.
    pub label: Option<String>,
}

/// The body of `POST /v1/control/commands`.
#[derive(Debug, Serialize)]
struct CommandRequest {
    kind: String,
    target: String,
    payload: serde_json::Value,
}

impl LeverClient {
    // ── beat and release ─────────────────────────────────────────────────────

    /// Send a control beat — **204, no body**.
    ///
    /// A beat tells lever "this device is alive and holding the control plane".
    /// It is the keepalive half of the control plane: a device that stops beating
    /// is presumed gone, and its held control session is released.
    ///
    /// The taxonomy: **204** `Ok(())` · **401** [`LeverError::Unauthenticated`] ·
    /// **403** [`LeverError::Forbidden`] · **500** [`LeverError::Internal`] ·
    /// **503** [`LeverError::Unavailable`]. No 400 — the route takes no body.
    pub async fn control_beat(&self) -> Result<(), LeverError> {
        let response = self
            .post(PATH_CONTROL_BEAT)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::NO_CONTENT => Ok(()),
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    /// Release the control plane — **204, no body**.
    ///
    /// The release half of the beat/release pair: it tells lever this device is
    /// letting go of the control plane, so its held control session can be
    /// reassigned. A device that releases cleanly frees the session for another
    /// device of the same user; a device that simply stops beating is reaped by
    /// lever's own timeout.
    ///
    /// The taxonomy mirrors [`Self::control_beat`]: **204** `Ok(())` · **401** ·
    /// **403** · **500** · **503**.
    pub async fn control_release(&self) -> Result<(), LeverError> {
        let response = self
            .post(PATH_CONTROL_RELEASE)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::NO_CONTENT => Ok(()),
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    // ── targets ──────────────────────────────────────────────────────────────

    /// List the control plane's targets — **200**, `{"targets":[…]}`.
    ///
    /// A target is something the control plane can address — a session, a space,
    /// a device. The route takes no input, so there is no 400 on it.
    ///
    /// The taxonomy: **200** `Vec<[ControlTarget]>` · **401**
    /// [`LeverError::Unauthenticated`] · **403** [`LeverError::Forbidden`] ·
    /// **500** [`LeverError::Internal`] · **503** [`LeverError::Unavailable`].
    pub async fn control_targets(&self) -> Result<Vec<ControlTarget>, LeverError> {
        let response = self
            .get(PATH_CONTROL_TARGETS)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::OK => {
                let parsed: TargetsResponse =
                    serde_json::from_slice(&body).map_err(|e| malformed("control/targets", e))?;
                Ok(parsed.targets)
            }
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    // ── the event stream ─────────────────────────────────────────────────────

    /// Open the control event stream — **200**, `Content-Type: text/event-stream`.
    ///
    /// ⚠ **THIS RETURNS THE LIVE RESPONSE, NOT A COLLECTED BODY.** The stream stays
    /// open and carries frames as lever pushes them; the caller reads them off the
    /// response's byte stream. That is why this method uses the STREAMING client
    /// ([`build_streaming_client`]) rather than the 30 s one: a total timeout on a
    /// long-lived stream would kill a healthy session at 30 s.
    ///
    /// The caller owns the response and must read it to the end (or drop it) — a
    /// stream that is never read holds the connection open. The taxonomy up to the
    /// 200 is the same as every other authenticated route: **401** · **403** ·
    /// **500** · **503**, each carrying lever's `{"error":"…"}` body.
    pub async fn control_open_stream(&self) -> Result<reqwest::Response, LeverError> {
        let url = join(&self.base_url, PATH_CONTROL_STREAM);
        let token = format!("Bearer {}", self.token);
        let response = build_streaming_client()
            .get(url)
            .header("Authorization", token)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();

        if status == StatusCode::OK {
            return Ok(response);
        }
        // A non-200 is an ERROR with a body to classify — read it before returning.
        let body = read_body(response).await?;
        let message = error_message(&body);
        match status {
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    // ── commands ─────────────────────────────────────────────────────────────

    /// Send a command to a target — **202, no body**.
    ///
    /// The command's `kind` and `target` are required; the `payload` is opaque JSON
    /// carried verbatim. lever answers **202 Accepted** — the command was accepted
    /// for delivery, which is NOT the same as delivered. A 202 with no body is the
    /// route's only success shape.
    ///
    /// The taxonomy: **202** `Ok(())` · **400** [`LeverError::BadRequest`] (an
    /// unknown command kind or a malformed payload) · **401**
    /// [`LeverError::Unauthenticated`] · **403** [`LeverError::Forbidden`] ·
    /// **413** [`LeverError::TooLarge`] (over the route's bound) · **500**
    /// [`LeverError::Internal`] · **503** [`LeverError::Unavailable`].
    pub async fn control_send_command(&self, command: &ControlCommand) -> Result<(), LeverError> {
        let response = self
            .post(PATH_CONTROL_COMMANDS)
            .json(&CommandRequest {
                kind: command.kind.clone(),
                target: command.target.clone(),
                payload: command.payload.clone(),
            })
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::ACCEPTED => Ok(()),
            StatusCode::BAD_REQUEST => Err(LeverError::BadRequest { body: message }),
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::PAYLOAD_TOO_LARGE => Err(LeverError::TooLarge { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    /// List the recent commands — **200**, `{"commands":[…]}`.
    ///
    /// The route takes no input, so there is no 400 on it. It answers the commands
    /// this device's control plane sent most recently, newest first.
    ///
    /// The taxonomy: **200** `Vec<[RecentCommand]>` · **401**
    /// [`LeverError::Unauthenticated`] · **403** [`LeverError::Forbidden`] ·
    /// **500** [`LeverError::Internal`] · **503** [`LeverError::Unavailable`].
    pub async fn control_recent_commands(&self) -> Result<Vec<RecentCommand>, LeverError> {
        let response = self
            .get(PATH_CONTROL_RECENT_COMMANDS)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::OK => {
                let parsed: RecentCommandsResponse = serde_json::from_slice(&body)
                    .map_err(|e| malformed("control/commands/recent", e))?;
                Ok(parsed.commands)
            }
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }
}

/// The body of `GET /v1/control/targets`: `{"targets":[…]}`.
#[derive(Debug, Deserialize)]
struct TargetsResponse {
    targets: Vec<ControlTarget>,
}

/// The body of `GET /v1/control/commands/recent`: `{"commands":[…]}`.
#[derive(Debug, Deserialize)]
struct RecentCommandsResponse {
    commands: Vec<RecentCommand>,
}
