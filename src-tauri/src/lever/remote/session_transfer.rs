//! Target LAN route for receiving a transferred session from a peer and
//! resuming it in the matching local Space.

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::events::SESSION_RECEIVED_EVENT;
use crate::agent::SessionInfo;
use crate::lever::store::LeverCredential;
use crate::types::ContextUsage;

use super::discovery::order_candidates;
use super::server::{bad_request, forbidden, gate, internal, ServerState};
use super::RemoteTargetSummary;

const TRANSFER_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const TRANSFER_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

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
    pub is_external_harness: bool,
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

/// Reject only a persisted external ACP binding. A native session row also
/// has a harness binding record, but its `harness_id` is `NULL`.
fn ensure_native_transfer_target(
    db: &crate::storage::Db,
    session_id: &str,
) -> Result<(), (StatusCode, String)> {
    if db
        .session_uses_external_harness(session_id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    {
        return Err((
            StatusCode::CONFLICT,
            "Target already has an external ACP harness session with this ID.".to_string(),
        ));
    }
    Ok(())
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
    if body.is_external_harness {
        return bad_request(
            "Sending external ACP harness sessions to another device is not supported yet.",
        );
    }

    let db = state.db.clone();
    let req = body.clone();
    let persisted = tokio::task::spawn_blocking(move || -> Result<String, (StatusCode, String)> {
        ensure_native_transfer_target(&db, &req.session_id)?;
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
            title: req.title.clone(),
            context_usage: req.context_usage.clone(),
            cost_usd: req.cost_usd,
            is_subagent: false,
        };
        db.record_session(&info)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        if let Some(title) = req.title.as_deref() {
            db.set_session_title(&req.session_id, title)
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }
        db.set_session_archived(&req.session_id, req.archived)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        if let Some(usage) = req.context_usage.as_ref() {
            db.record_session_context_usage(&req.session_id, usage.used, usage.window)
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }
        if let Some(cost) = req.cost_usd {
            db.record_session_cost(&req.session_id, cost)
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }

        if !req.messages.is_empty() {
            let batch: Vec<(&str, Option<&str>, &str)> = req
                .messages
                .iter()
                .map(|m| {
                    (
                        m.kind.as_str(),
                        m.message_id.as_deref(),
                        m.payload_json.as_str(),
                    )
                })
                .collect();
            db.replace_messages_batch(&req.session_id, &batch)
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
        Ok(info) => {
            state.sink.emit(
                SESSION_RECEIVED_EVENT,
                serde_json::json!({ "sessionId": body.session_id }),
            );
            Json(serde_json::to_value(info).unwrap_or(Value::Null)).into_response()
        }
        Err(e) => bad_request(&e.to_string()),
    }
}

/// Request-only LAN transfer helper: races the target's pinned LAN addresses
/// and posts the transfer payload WITHOUT opening `/remote/v1/events`, so
/// closing the temporary client never claims or cancels unrelated pending
/// permission/ask requests on the target.
pub async fn send_transfer_request(
    target: &RemoteTargetSummary,
    credential: &LeverCredential,
    payload: &RemoteSessionTransferRequest,
) -> Result<(), String> {
    let pin = target
        .tls_pin
        .clone()
        .ok_or_else(|| "remote: target has no TLS SPKI pin; refusing to connect".to_string())?;
    if !pin.is_supported() {
        return Err("remote: target TLS pin is malformed or unsupported".to_string());
    }
    if target.lan_addrs.is_empty() {
        return Err(format!(
            "remote: target {} has no LAN addresses to dial",
            target.device_id
        ));
    }

    let ordered = order_candidates(&target.lan_addrs);
    let probe = super::pinned_client::build_pinned_client(
        pin.clone(),
        TRANSFER_PROBE_TIMEOUT,
        Some(TRANSFER_PROBE_TIMEOUT),
    )?;
    let mut join_set = tokio::task::JoinSet::new();
    for addr in ordered {
        let url = Url::parse(&format!("https://{addr}"))
            .map_err(|e| format!("remote: bad address {addr}: {e}"))?;
        let probe_url = url
            .join("/remote/v1/spaces")
            .map_err(|e| format!("remote: bad probe URL: {e}"))?;
        let probe = probe.clone();
        let auth = format!("Bearer {}", credential.token);
        join_set.spawn(async move {
            match probe
                .get(probe_url)
                .header("Authorization", auth)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => Ok(url),
                Ok(resp) => Err(format!("remote: {addr} answered {}", resp.status())),
                Err(e) => Err(format!("remote: {addr} unreachable: {e}")),
            }
        });
    }
    let mut last_err = String::new();
    let mut connected_base: Option<Url> = None;
    while let Some(res) = join_set.join_next().await {
        match res {
            Ok(Ok(url)) => {
                connected_base = Some(url);
                join_set.abort_all();
                break;
            }
            Ok(Err(err)) => last_err = err,
            Err(err) => last_err = format!("remote: probe task failed: {err}"),
        }
    }
    let base_url = connected_base.ok_or_else(|| {
        format!(
            "remote: no candidate address accepted a connection for target {} ({last_err})",
            target.device_id
        )
    })?;

    let client = super::pinned_client::build_pinned_client(
        pin,
        TRANSFER_PROBE_TIMEOUT,
        Some(TRANSFER_REQUEST_TIMEOUT),
    )?;
    let transfer_url = base_url
        .join("/remote/v1/sessions/transfer")
        .map_err(|e| format!("remote: bad transfer URL: {e}"))?;
    let resp = client
        .post(transfer_url)
        .header("Authorization", format!("Bearer {}", credential.token))
        .json(payload)
        .send()
        .await
        .map_err(|e| format!("remote: transfer request failed: {e}"))?;
    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    let text = resp.text().await.unwrap_or_default();
    if let Ok(v) = serde_json::from_str::<Value>(&text) {
        if let Some(msg) = v.get("error").and_then(Value::as_str) {
            return Err(msg.to_string());
        }
    }
    Err(format!("remote: transfer returned HTTP {status}: {text}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Db;
    use crate::types::SessionInfo;

    #[test]
    fn transfer_target_distinguishes_native_rows_from_external_acp_bindings() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db = Db::open(&dir.path().join("test.db")).expect("database opens");
        db.record_session(&SessionInfo {
            session_id: "native-session".to_string(),
            cwd: dir.path().to_path_buf(),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("session row");

        assert!(ensure_native_transfer_target(&db, "native-session").is_ok());
        db.set_session_harness("native-session", None, Some("stale-acp-id"))
            .expect("native binding with a stale external id");
        assert!(ensure_native_transfer_target(&db, "native-session").is_ok());

        db.set_session_harness("native-session", Some("test-acp"), Some("acp-session"))
            .expect("external ACP binding");
        let error = ensure_native_transfer_target(&db, "native-session")
            .expect_err("an external ACP binding is rejected");
        assert_eq!(error.0, StatusCode::CONFLICT);
    }
}
