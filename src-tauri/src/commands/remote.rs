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

use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use crate::lever::remote::controller::{
    ActiveTargetState, LeverTargetDiscovery, RemoteTargetSummary, TargetDiscovery,
};
use crate::lever::remote::events::TeeEventSink;
use crate::lever::store;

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
    let discovery = LeverTargetDiscovery::new(credential_dir.0.clone());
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
/// Takes the managed `Arc<TeeEventSink>` — the SSE bridge needs
/// `emit_local_only`, which is not on the `EventSink` trait. lib.rs manages
/// the tee under BOTH `Arc<dyn EventSink>` (for the existing commands) and
/// `Arc<TeeEventSink>` (for this command).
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

        // Find the target by device id.
        let discovery = LeverTargetDiscovery::new(credential_dir_arc);
        let targets = discovery.list_targets().await.map_err(RemoteError::Other)?;
        let target = targets
            .into_iter()
            .find(|t| t.device_id == device_id)
            .ok_or_else(|| RemoteError::Other(format!("remote: target {device_id} not found")))?;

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
