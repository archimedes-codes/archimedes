//! Tauri IPC commands for external ACP harnesses.

use std::sync::Arc;

use tauri::State;

use crate::agent::acp::usage::{fetch_acp_usage, ExternalHarnessUsageDto};
use crate::agent::{SessionManager, SettingsError};
use crate::config::load_settings;

/// Fetch account quota / usage-left buckets for a configured external ACP
/// harness (e.g. `agy usage --json`). Returns `Ok(None)` if the harness is not
/// configured or does not expose usage JSON.
#[tauri::command]
pub async fn get_external_harness_usage(
    state: State<'_, Arc<SessionManager>>,
    harness_id: String,
) -> Result<Option<ExternalHarnessUsageDto>, SettingsError> {
    let settings = load_settings(state.config_dir());
    let Some(harness) = settings
        .external_harnesses
        .into_iter()
        .find(|h| h.enabled && h.id == harness_id)
    else {
        return Ok(None);
    };
    match fetch_acp_usage(&harness).await {
        Ok(dto) => Ok(Some(dto)),
        Err(err) => {
            crate::agent::debuglog::log(&format!("acp-usage: failed for '{}': {err}", harness.id));
            Ok(None)
        }
    }
}

/// Explicit, local-only setup. The renderer cannot supply a URL or executable.
#[tauri::command]
pub async fn prepare_codex(
    progress: tauri::ipc::Channel<String>,
) -> Result<crate::config::ExternalHarnessConfig, String> {
    crate::agent::acp::managed_codex::prepare(|stage| {
        let _ = progress.send(stage.to_owned());
    })
    .await
}
