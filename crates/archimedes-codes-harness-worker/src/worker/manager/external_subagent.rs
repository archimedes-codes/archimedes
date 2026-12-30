//! External-harness subagent dispatch seam for [`WorkerManager`](super::WorkerManager).
//!
//! When a subagent's resolved model is backed by an external harness (e.g.
//! `base_url` starting with `acp://`), `WorkerManager` cannot drive it with a
//! native Fulcrum Worker. This module holds the request payload handed to
//! [`WorkerHooks::try_dispatch_external_subagent`](super::WorkerHooks::try_dispatch_external_subagent),
//! the shared `subagent-closed` lifecycle emitter, and the lightweight drive
//! task that bridges cancellation, drive-table bookkeeping, and outcome
//! delivery back to the parent session.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::{oneshot, watch};

use crate::subagent::{
    AgentNameResolution, SubagentFailureReason, SubagentMetrics, SubagentOutcome,
};
use crate::worker::protocol::SubagentDispatchWire;
use archimedes_codes_harness_core::catalog::Model;

use super::registry::ManagerState;
use super::subagent_flow::{SubagentCapture, SubagentDrive, SubagentLiveness, SubagentOutcomeSink};

/// Everything a desktop-side external harness runner needs to execute one
/// subagent dispatch.
pub struct ExternalSubagentRequest {
    pub child_session_id: String,
    pub parent_session_id: String,
    pub parent_cwd: String,
    pub execution_cwd: String,
    pub model: Model,
    pub thinking: Option<String>,
    pub agent_name: String,
    pub name_resolution: AgentNameResolution,
    pub task: String,
    pub system_prompt: Option<String>,
    pub enabled_tools: Vec<String>,
    pub permission: Option<archimedes_codes_harness_coding::definition_permission::PermissionBlock>,
    pub dead_bound: Duration,
    pub cancel_rx: watch::Receiver<bool>,
}

pub(crate) fn preflight_failed(error: String) -> SubagentOutcome {
    SubagentOutcome::Failed {
        reason: SubagentFailureReason::Other,
        error,
        output: String::new(),
        metrics: SubagentMetrics::default(),
    }
}

pub(crate) fn metrics_json(m: &SubagentMetrics) -> Value {
    json!({
        "output": m.output,
        "inputTokens": m.input_tokens,
        "outputTokens": m.output_tokens,
        "cost": m.cost,
        "durationMs": m.duration_ms,
    })
}

/// Emit the `subagent-closed` UI lifecycle event on the parent session's sink.
pub(crate) fn emit_subagent_closed(
    state: &ManagerState,
    child_id: &str,
    parent_session_id: &str,
    outcome: &SubagentOutcome,
) {
    let Some(sink) = state.hooks.sink_for(parent_session_id) else {
        return;
    };
    match outcome {
        SubagentOutcome::Completed { metrics, .. } => {
            sink.emit(
                "subagent-closed",
                json!({
                    "sessionId": child_id,
                    "status": "completed",
                    "metrics": metrics_json(metrics),
                }),
            );
        }
        SubagentOutcome::Failed {
            reason,
            error,
            metrics,
            ..
        } => {
            sink.emit(
                "subagent-closed",
                json!({
                    "sessionId": child_id,
                    "status": "failed",
                    "reason": reason,
                    "error": error,
                    "metrics": metrics_json(metrics),
                }),
            );
        }
    }
}

/// Try handing a resolved subagent dispatch off to the desktop's external
/// harness hook. Returns `true` when the hook accepted the dispatch (in which
/// case a drive entry has been registered and the caller must return early).
#[allow(clippy::too_many_arguments)]
pub(crate) fn try_spawn_external_subagent(
    state: &Arc<ManagerState>,
    child_id: &str,
    parent_session_id: &str,
    execution_cwd: &str,
    model: &Model,
    thinking: &Option<String>,
    system_prompt: &Option<String>,
    child_tools: &[String],
    dead_bound: Duration,
    wire: &SubagentDispatchWire,
    sink: &SubagentOutcomeSink,
) -> bool {
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let req = ExternalSubagentRequest {
        child_session_id: child_id.to_string(),
        parent_session_id: parent_session_id.to_string(),
        parent_cwd: wire.parent_cwd.clone(),
        execution_cwd: execution_cwd.to_string(),
        model: model.clone(),
        thinking: thinking.clone(),
        agent_name: wire.agent_name.clone(),
        name_resolution: wire.name_resolution,
        task: wire.task.clone(),
        system_prompt: system_prompt.clone(),
        enabled_tools: child_tools.to_vec(),
        permission: wire.launch.permission.as_deref().cloned(),
        dead_bound,
        cancel_rx,
    };
    let Some(outcome_rx) = state.hooks.try_dispatch_external_subagent(req) else {
        return false;
    };
    spawn_external_subagent_drive(
        Arc::clone(state),
        child_id.to_string(),
        parent_session_id.to_string(),
        wire.clone(),
        sink.clone(),
        cancel_tx,
        outcome_rx,
    );
    true
}

/// Track an externally-driven subagent in `state.drives` so parent/UI
/// cancellation reaches `cancel_rx`, emit `subagent-closed` on completion,
/// remove the drive entry, and deliver the outcome to `sink`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_external_subagent_drive(
    state: Arc<ManagerState>,
    child_id: String,
    parent_session_id: String,
    wire: SubagentDispatchWire,
    sink: SubagentOutcomeSink,
    cancel_tx: watch::Sender<bool>,
    outcome_rx: oneshot::Receiver<SubagentOutcome>,
) {
    let (settle_tx, _settle_rx) = watch::channel(false);
    let (exit_tx, _exit_rx) = watch::channel(None);
    let (liveness_tx, _liveness_rx) = watch::channel(SubagentLiveness {
        seq: 0,
        in_flight: Default::default(),
        open_gates: Default::default(),
    });
    let capture = Arc::new(SubagentCapture::new());
    let pump_generation = state.mint_pump_generation();
    {
        let mut drives = state.drives.lock().unwrap_or_else(|p| p.into_inner());
        drives.insert(
            child_id.clone(),
            SubagentDrive {
                parent_session_id: parent_session_id.clone(),
                dispatch_id: wire.id.clone(),
                settle_tx,
                cancel_tx,
                exit_tx,
                liveness_tx,
                capture,
                handle: None,
                reaping: false,
                pump_generation,
            },
        );
    }

    tokio::spawn(async move {
        let outcome = outcome_rx.await.unwrap_or_else(|_| {
            preflight_failed("external subagent driver closed unexpectedly".to_string())
        });
        emit_subagent_closed(&state, &child_id, &parent_session_id, &outcome);
        {
            let mut drives = state.drives.lock().unwrap_or_else(|p| p.into_inner());
            drives.remove(&child_id);
        }
        sink.deliver(&state, &parent_session_id, &wire, outcome);
    });
}
