//! Tauri commands for the remote-switcher controller surface.
//!
//! Four commands manage the ActiveTarget state:
//!
//! * [`remote_list_targets`] — list discoverable targets (self filtered out).
//! * [`remote_get_active_target`] — the currently connected target, if any.
//! * [`remote_connect`] — connect to a target by device id.
//! * [`remote_disconnect`] — disconnect and reset to Local.
//!
//! The proxy hooks that forward session/space/history commands to the target
//! live in the respective command files (`sessions.rs`, `spaces.rs`,
//! `history.rs`); they read the managed `Arc<ActiveTargetState>` and forward
//! when Remote, preserving local behavior exactly when Local.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;
use tauri::State;

use crate::agent::SessionManager;
use crate::lever::remote::controller::{
    ActiveTargetState, LeverTargetDiscovery, RemoteTargetSummary, TargetDiscovery,
};
use crate::lever::remote::events::TeeEventSink;
use crate::lever::remote::session_transfer::{
    RemoteSessionTransferRequest, RemoteSessionTransferResult, TransferMessageRow,
};
use crate::lever::store;
use crate::storage::{BatchingPersistence, Db};
use crate::types::ContextUsage;

/// Shared per-credential-dir discovery instances so `own_device_id`, recent
/// target lists, and the pooled Lever HTTP client survive across IPC calls.
fn discovery_for(dir: &Path) -> Arc<LeverTargetDiscovery> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<LeverTargetDiscovery>>>> = OnceLock::new();
    let mut map = CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    map.entry(dir.to_path_buf())
        .or_insert_with(|| Arc::new(LeverTargetDiscovery::new(dir.to_path_buf())))
        .clone()
}

/// The result of `remote_list_targets`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTargetList {
    pub targets: Vec<RemoteTargetSummary>,
}

/// The result of `remote_get_active_target`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTargetInfo {
    /// Whether a remote target is connected.
    pub is_remote: bool,
    /// The connected target's summary, when Remote.
    pub target: Option<RemoteTargetSummary>,
}

/// The error type for the remote commands.
#[derive(Debug, Clone, thiserror::Error)]
pub enum RemoteError {
    /// The device is not paired — no credential on disk.
    #[error("lever: not paired")]
    NotPaired,
    /// Discovery or connect failed.
    #[error("{0}")]
    Other(String),
}

impl From<RemoteError> for tauri::ipc::InvokeError {
    fn from(err: RemoteError) -> Self {
        let payload = serde_json::json!({
            "kind": "remote",
            "message": err.to_string(),
        });
        Self(payload)
    }
}

/// List every target the control plane knows about, self filtered out.
///
/// Uses the lever-backed discovery (`LeverTargetDiscovery`), which reads the
/// credential from the managed `Arc<LeverCredentialDir>` state.
#[tauri::command]
pub async fn remote_list_targets(
    credential_dir: State<'_, Arc<crate::commands::lever::LeverCredentialDir>>,
) -> Result<RemoteTargetList, RemoteError> {
    let discovery = discovery_for(&credential_dir.0);
    let targets = discovery.list_targets().await.map_err(RemoteError::Other)?;
    Ok(RemoteTargetList { targets })
}

/// The currently connected target, if any.
#[tauri::command]
pub fn remote_get_active_target(state: State<'_, Arc<ActiveTargetState>>) -> ActiveTargetInfo {
    let is_remote = state.is_remote();
    let target = state.active_summary();
    ActiveTargetInfo { is_remote, target }
}

/// Connect to a target by device id.
///
/// Looks up the target in the discovery results, then dials its LAN
/// addresses. On success the state flips to Remote and every proxied command
/// forwards to the target.
///
/// Takes the managed `Arc<TeeEventSink>` — the SSE reader uses its
/// connection-checked delivery path and lifecycle notices use `emit_local_only`.
#[tauri::command]
pub async fn remote_connect(
    state: State<'_, Arc<ActiveTargetState>>,
    sink: State<'_, Arc<TeeEventSink>>,
    credential_dir: State<'_, Arc<crate::commands::lever::LeverCredentialDir>>,
    device_id: String,
) -> Result<(), RemoteError> {
    // Reserve the operation before discovery. A disconnect during discovery
    // invalidates this request, so its late result cannot install a stale
    // Remote after the user asked for Local.
    let operation = state.inner().begin_connect();
    let state_arc = state.inner().clone();
    let sink_arc = sink.inner().clone();
    let credential_dir_arc = credential_dir.0.clone();
    let result = async move {
        // Load the credential.
        let cred = store::load(&store::credential_path_in(&credential_dir_arc))
            .ok_or(RemoteError::NotPaired)?;

        // Find the target by device id (reusing recent picker discovery when warm).
        let discovery = discovery_for(&credential_dir_arc);
        let target = discovery
            .find_target(&device_id)
            .await
            .map_err(RemoteError::Other)?;

        state_arc
            .connect_with_operation(target, cred, sink_arc, operation)
            .await
            .map_err(RemoteError::Other)
    }
    .await;
    if result.is_err() {
        // Discovery and lookup errors happen before `connect_with_operation`
        // can clear its reservation. The failure path is idempotent if the
        // connect method already resolved it.
        state.inner().connect_failed(operation);
    }
    result
}

/// Disconnect from the remote target and reset to Local.
#[tauri::command]
pub fn remote_disconnect(state: State<'_, Arc<ActiveTargetState>>) {
    state.disconnect();
}

fn session_uses_external_harness(db: &Db, session_id: &str) -> Result<bool, String> {
    db.session_harness(session_id)
        .map(|binding| binding.is_some_and(|binding| binding.harness_id.is_some()))
        .map_err(|e| e.to_string())
}

/// Transfer a local session and its transcript over LAN to another paired
/// Archimedes device, resume it there, and close the local live session.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn send_session_to_remote(
    active: State<'_, Arc<ActiveTargetState>>,
    _sink: State<'_, Arc<TeeEventSink>>,
    credential_dir: State<'_, Arc<crate::commands::lever::LeverCredentialDir>>,
    db: State<'_, Arc<Db>>,
    batched: State<'_, Arc<BatchingPersistence>>,
    sessions: State<'_, Arc<SessionManager>>,
    session_id: String,
    device_id: String,
) -> Result<RemoteSessionTransferResult, RemoteError> {
    active
        .ensure_local("send_session_to_remote")
        .map_err(RemoteError::Other)?;

    // Reject external ACP harness sessions before stopping or transferring
    // anything, since their local external binary binding cannot be rebuilt on
    // a remote target.
    let db_check = db.inner().clone();
    let sid_check = session_id.clone();
    let has_external_harness = tauri::async_runtime::spawn_blocking(move || {
        session_uses_external_harness(&db_check, &sid_check)
    })
    .await
    .map_err(|e| RemoteError::Other(e.to_string()))?
    .map_err(RemoteError::Other)?;
    if has_external_harness {
        return Err(RemoteError::Other(
            "Sending external ACP harness sessions to another device is not supported yet."
                .to_string(),
        ));
    }

    // Stop any live local worker BEFORE snapshotting so in-flight turns and
    // tool writes settle cleanly and nothing is left behind. The DB row stays
    // intact, so if the transfer fails the user can resume locally.
    let _ = sessions.close_session(&session_id).await;
    let _ = batched.flush();

    let db_arc = db.inner().clone();
    let sid = session_id.clone();
    let payload = tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
        let row = db_arc
            .session(&sid)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("session {sid} not found"))?;
        let space_sync_key = db_arc
            .space_sync_key_for(&row.cwd)
            .map_err(|e| e.to_string())?;
        let messages = db_arc
            .messages_for(&sid)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|m| TransferMessageRow {
                kind: m.kind,
                message_id: m.message_key,
                payload_json: m.payload_json,
            })
            .collect();
        let native_messages = db_arc
            .load_native_messages(&sid)
            .map_err(|e| e.to_string())?;
        let todos_json = db_arc.session_todos(&sid).map_err(|e| e.to_string())?;
        let capabilities =
            serde_json::from_str(&row.capabilities_json).unwrap_or(serde_json::Value::Null);
        let context_usage = row
            .context_usage_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<ContextUsage>(s).ok());
        Ok(RemoteSessionTransferRequest {
            session_id: row.id,
            space_sync_key,
            source_cwd: row.cwd,
            capabilities,
            title: row.title,
            archived: row.archived,
            context_usage,
            cost_usd: row.cost_usd,
            todos_json,
            is_external_harness: false,
            messages,
            native_messages,
        })
    })
    .await
    .map_err(|e| RemoteError::Other(e.to_string()))?
    .map_err(RemoteError::Other)?;

    let cred =
        store::load(&store::credential_path_in(&credential_dir.0)).ok_or(RemoteError::NotPaired)?;
    let target = discovery_for(&credential_dir.0)
        .find_target(&device_id)
        .await
        .map_err(RemoteError::Other)?;
    let device_name = target.name.clone();

    crate::lever::remote::session_transfer::send_transfer_request(&target, &cred, &payload)
        .await
        .map_err(RemoteError::Other)?;

    Ok(RemoteSessionTransferResult {
        device_id,
        device_name,
        session_id,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::types::SessionInfo;

    use super::*;

    fn record_session(db: &Db, session_id: &str) {
        db.record_session(&SessionInfo {
            session_id: session_id.to_string(),
            cwd: PathBuf::from("/tmp"),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("session row");
    }

    #[test]
    fn native_session_does_not_use_an_external_harness() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db = Db::open(&dir.path().join("test.db")).expect("database opens");
        record_session(&db, "native-session");

        assert!(!session_uses_external_harness(&db, "native-session").unwrap());
    }

    #[test]
    fn external_session_uses_an_external_harness() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db = Db::open(&dir.path().join("test.db")).expect("database opens");
        record_session(&db, "external-session");
        db.set_session_harness("external-session", Some("test-acp"), Some("acp-session"))
            .expect("external harness binding");

        assert!(session_uses_external_harness(&db, "external-session").unwrap());
    }
}
