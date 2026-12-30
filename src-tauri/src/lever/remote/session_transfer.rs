//! Target LAN route for receiving a transferred session from a peer and
//! resuming it in the matching local Space.

use std::path::{Path, PathBuf};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::SessionInfo;
use crate::types::ContextUsage;

use super::server::{bad_request, forbidden, gate, internal, ServerState};

/// One persisted UI transcript row carried over the LAN transfer payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferMessageRow {
    pub kind: String,
    pub message_id: Option<String>,
    pub payload_json: String,
}

/// Complete session snapshot sent from a peer to `POST /remote/v1/sessions/transfer`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSessionTransferRequest {
    pub session_id: String,
    pub space_sync_key: Option<String>,
    pub source_cwd: String,
    pub capabilities: Value,
    pub title: Option<String>,
    pub archived: bool,
    pub context_usage: Option<ContextUsage>,
    pub cost_usd: Option<f64>,
    pub todos_json: Option<String>,
    #[serde(default)]
    pub messages: Vec<TransferMessageRow>,
    #[serde(default)]
    pub native_messages: Vec<String>,
}

/// Result returned to the controller after handing off a session.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSessionTransferResult {
    pub device_id: String,
    pub device_name: String,
    pub session_id: String,
}

fn resolve_target_space(
    db: &crate::storage::Db,
    space_sync_key: Option<&str>,
    source_cwd: &str,
) -> Result<Option<String>, String> {
    if let Some(key) = space_sync_key {
        if let Some(mapped) = db
            .local_space_path_for_sync_key(key)
            .map_err(|e| e.to_string())?
        {
            if Path::new(&mapped).is_dir() {
                return Ok(Some(mapped));
            }
        }
    }
    let spaces = db.list_spaces().map_err(|e| e.to_string())?;
    if spaces
        .iter()
        .any(|s| s.path == source_cwd && Path::new(&s.path).is_dir())
    {
        return Ok(Some(source_cwd.to_string()));
    }
    Ok(None)
}

/// `POST /remote/v1/sessions/transfer` — receive a peer's session + transcript,
/// persist it in the matching local Space, and resume it live on this Target.
pub(super) async fn transfer(
    State(state): State<ServerState>,
    Json(body): Json<RemoteSessionTransferRequest>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    if body.session_id.trim().is_empty() {
        return bad_request("sessionId is required");
    }

    let db = state.db.clone();
    let req = body.clone();
    let persisted = tokio::task::spawn_blocking(move || -> Result<String, (StatusCode, String)> {
        let target_cwd = resolve_target_space(&db, req.space_sync_key.as_deref(), &req.source_cwd)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
            .ok_or_else(|| {
                (
                    StatusCode::CONFLICT,
                    "This Space is not mapped on the target device. Link the Space in Settings → Sync or open the matching folder on the target device first.".to_string(),
                )
            })?;

        let canonical_cwd = std::fs::canonicalize(&target_cwd).map_err(|_| {
            (
                StatusCode::CONFLICT,
                format!("Target Space folder does not exist: {target_cwd}"),
            )
        })?;

        let info = SessionInfo {
            session_id: req.session_id.clone(),
            cwd: canonical_cwd.clone(),
            capabilities: req.capabilities,
            config_options: None,
            archived: req.archived,
            title: req.title,
            context_usage: req.context_usage,
            cost_usd: req.cost_usd,
            is_subagent: false,
        };
        db.record_session(&info)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        let existing_messages = db
            .messages_for(&req.session_id)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        if existing_messages.is_empty() && !req.messages.is_empty() {
            let batch: Vec<(&str, &str, Option<&str>, &str)> = req
                .messages
                .iter()
                .map(|m| {
                    (
                        req.session_id.as_str(),
                        m.kind.as_str(),
                        m.message_id.as_deref(),
                        m.payload_json.as_str(),
                    )
                })
                .collect();
            db.record_messages_batch(&batch)
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }
        if !req.native_messages.is_empty() {
            let native_rows: Vec<(i64, String, String)> = req
                .native_messages
                .into_iter()
                .enumerate()
                .map(|(seq, content_json)| {
                    let role = serde_json::from_str::<Value>(&content_json)
                        .ok()
                        .and_then(|v| v.get("role").and_then(Value::as_str).map(str::to_string))
                        .unwrap_or_else(|| "unknown".to_string());
                    (seq as i64, role, content_json)
                })
                .collect();
            db.replace_native_messages(&req.session_id, &native_rows)
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }
        if let Some(todos) = req.todos_json.as_deref() {
            db.record_session_todos(&req.session_id, Some(todos))
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }
        Ok(canonical_cwd.display().to_string())
    })
    .await;

    let target_cwd = match persisted {
        Ok(Ok(cwd)) => cwd,
        Ok(Err((status, msg))) => {
            return (status, Json(serde_json::json!({ "error": msg }))).into_response()
        }
        Err(join) => return internal(&format!("session transfer task failed: {join}")),
    };

    match state
        .sessions
        .resume_session(&body.session_id, PathBuf::from(target_cwd), &state.sink)
        .await
    {
        Ok(info) => Json(serde_json::to_value(info).unwrap_or(Value::Null)).into_response(),
        Err(e) => bad_request(&e.to_string()),
    }
}
