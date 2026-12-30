//! External ACP subagent execution and ACP-parent subagent MCP bridge.
//!
//! Two directions live here, sharing the same `WorkerManager` subagent
//! lifecycle (`subagent-session-started`, `subagent-closed`, cancellation,
//! dead-bound, hidden `is_subagent = 1` transcript persistence):
//!
//! 1. **Any parent → ACP subagent** ([`SessionManager::try_dispatch_external_subagent`]):
//!    when a subagent's resolved model is backed by an external ACP harness
//!    (`is_acp_model`), run an ephemeral ACP session via `AcpSessionManager`,
//!    stream updates/permissions/elicitations to the parent's UI sink under the
//!    child's session id, and return the captured final text as a
//!    `SubagentOutcome`.
//! 2. **ACP parent → Archimedes subagents** ([`SessionAcpSubagentBridge`]):
//!    implements [`AcpSubagentBridge`] for non-subagent ACP sessions so
//!    `list_agents` and `subagent` over the loopback MCP bridge resolve agent
//!    definitions + `agentOverrides` identically to native sessions and
//!    dispatch through `WorkerManager::dispatch_subagent_with_env` (handling
//!    both native Fulcrum and ACP children).

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::{Duration, Instant};

use archimedes_codes_harness::agents::discover_agents;
use archimedes_codes_harness::harness::launch::resolve_launch;
use archimedes_codes_harness::interactive::dispatch_params;
use archimedes_codes_harness::types::mint_session_id;
use serde_json::Value;
use tokio::sync::{oneshot, watch};

use crate::agent::acp::discovery::is_acp_model;
use crate::agent::acp::mcp_bridge::AcpSubagentBridge;
use crate::agent::acp::protocol::AcpContentBlock;
use crate::agent::events::EventSink;
use crate::agent::harness::{Model, ModelKey};
use crate::agent::host_tools::host_tool_specs;
use crate::agent::subagent::{SubagentFailureReason, SubagentMetrics, SubagentOutcome};
use crate::agent::worker::protocol::{DesktopConfig, StartEnv, StartMode, SubagentDispatchWire};
use crate::agent::worker::{ExternalSubagentRequest, WorkerManager};
use crate::config::load_settings;
use crate::types::SessionInfo;

use super::super::{native_capabilities, resolve_native_model, SessionManager, StopReason};
use super::spawn_spec_from;

/// Build the initial user prompt for an ephemeral ACP subagent.
///
/// ACP `session/new` has no portable `systemPrompt` parameter across harnesses,
/// so a subagent's resolved system prompt is framed ahead of `task` in a clear
/// `<instructions>` block.
pub(crate) fn build_acp_subagent_prompt(system_prompt: Option<&str>, task: &str) -> String {
    match system_prompt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sys) => format!("<instructions>\n{sys}\n</instructions>\n\n{task}"),
        None => task.to_string(),
    }
}

#[derive(Clone, Default)]
struct AcpChildLiveness {
    seq: u64,
    in_flight: HashSet<String>,
    open_gates: HashSet<String>,
}

/// Capturing `EventSink` wrapper for one ACP subagent.
///
/// Forwards transcript updates and interactive/permission prompts to the
/// parent's UI sink under `child_id`, suppresses `session-closed` (subagents
/// tear down via `subagent-closed` only), captures the final assistant reply
/// text per `messageId`, and tracks in-flight tool calls + open gates for the
/// dead-bound silence guard.
struct SubagentAcpSink {
    child_id: String,
    inner: Option<Arc<dyn EventSink>>,
    text: StdMutex<HashMap<String, String>>,
    last_message_id: StdMutex<Option<String>>,
    saw_tool_activity: AtomicBool,
    liveness_tx: watch::Sender<AcpChildLiveness>,
}

impl SubagentAcpSink {
    fn new(
        child_id: String,
        inner: Option<Arc<dyn EventSink>>,
        liveness_tx: watch::Sender<AcpChildLiveness>,
    ) -> Self {
        Self {
            child_id,
            inner,
            text: StdMutex::new(HashMap::new()),
            last_message_id: StdMutex::new(None),
            saw_tool_activity: AtomicBool::new(false),
            liveness_tx,
        }
    }

    fn captured_text(&self) -> String {
        let last = self
            .last_message_id
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let Some(id) = last else {
            return String::new();
        };
        self.text
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&id)
            .cloned()
            .unwrap_or_default()
    }

    fn saw_tool_activity(&self) -> bool {
        self.saw_tool_activity.load(Ordering::SeqCst)
    }
}

impl EventSink for SubagentAcpSink {
    fn emit(&self, event: &str, payload: Value) {
        // Subagents never emit `session-closed` — teardown is `subagent-closed`.
        if event == "session-closed"
            && payload.get("sessionId").and_then(Value::as_str) == Some(self.child_id.as_str())
        {
            return;
        }

        match event {
            "session-update" => {
                if let Some(update) = payload.get("update") {
                    let kind = update.get("sessionUpdate").and_then(Value::as_str);
                    match kind {
                        Some("agent_message_chunk") => {
                            let delta = update
                                .get("content")
                                .and_then(|c| c.get("text"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let msg_id = update
                                .get("messageId")
                                .and_then(Value::as_str)
                                .unwrap_or("acp-msg")
                                .to_string();
                            if !delta.is_empty() {
                                let mut map = self.text.lock().unwrap_or_else(|p| p.into_inner());
                                map.entry(msg_id.clone()).or_default().push_str(delta);
                                *self
                                    .last_message_id
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner()) = Some(msg_id);
                            }
                            self.liveness_tx.send_modify(|l| l.seq += 1);
                        }
                        Some("tool_call") | Some("tool_call_update") => {
                            self.saw_tool_activity.store(true, Ordering::SeqCst);
                            let tc_id = update
                                .get("toolCallId")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            let status = update.get("status").and_then(Value::as_str);
                            let terminal = matches!(
                                status,
                                Some("completed" | "failed" | "cancelled" | "error")
                            );
                            self.liveness_tx.send_modify(|l| {
                                l.seq += 1;
                                if let Some(id) = tc_id {
                                    if terminal {
                                        l.in_flight.remove(&id);
                                    } else {
                                        l.in_flight.insert(id);
                                    }
                                }
                            });
                        }
                        _ => {
                            self.liveness_tx.send_modify(|l| l.seq += 1);
                        }
                    }
                }
            }
            "permission-request" | "interactive-request" => {
                if let Some(req_id) = payload.get("requestId").and_then(Value::as_str) {
                    let id = req_id.to_string();
                    self.liveness_tx.send_modify(|l| {
                        l.seq += 1;
                        l.open_gates.insert(id);
                    });
                }
            }
            "interactive-request-close" => {
                if let Some(req_id) = payload.get("requestId").and_then(Value::as_str) {
                    let id = req_id.to_string();
                    self.liveness_tx.send_modify(|l| {
                        l.seq += 1;
                        l.open_gates.remove(&id);
                    });
                }
            }
            _ => {}
        }

        if let Some(inner) = &self.inner {
            inner.emit(event, payload);
        }
    }
}

/// Wait until `dead_bound` elapses with zero liveness progress while no tool
/// call is in flight and no human gate is open.
async fn wait_for_dead_silence(
    mut liveness_rx: watch::Receiver<AcpChildLiveness>,
    dead_bound: Duration,
) {
    loop {
        let paused = {
            let cur = liveness_rx.borrow();
            !cur.in_flight.is_empty() || !cur.open_gates.is_empty()
        };
        if paused {
            if liveness_rx.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
            continue;
        }
        tokio::select! {
            _ = tokio::time::sleep(dead_bound) => return,
            res = liveness_rx.changed() => {
                if res.is_err() {
                    std::future::pending::<()>().await;
                }
            }
        }
    }
}

fn metrics_with(output: &str, start: Instant) -> SubagentMetrics {
    SubagentMetrics {
        output: output.to_string(),
        input_tokens: 0,
        output_tokens: 0,
        cost: None,
        duration_ms: start.elapsed().as_millis() as u64,
    }
}

fn failed_outcome(
    reason: SubagentFailureReason,
    error: impl Into<String>,
    output: String,
    start: Instant,
) -> SubagentOutcome {
    let metrics = metrics_with(&output, start);
    SubagentOutcome::Failed {
        reason,
        error: error.into(),
        output,
        metrics,
    }
}

impl SessionManager {
    /// Desktop-side hook invoked by [`WorkerManager`] during subagent dispatch.
    ///
    /// Returns `Some(rx)` when `req.model` is an external ACP model
    /// (`is_acp_model`), driving the child via `AcpSessionManager`; returns
    /// `None` for native models so `WorkerManager` spawns a native Worker.
    pub(crate) fn try_dispatch_external_subagent(
        self: &Arc<Self>,
        req: ExternalSubagentRequest,
    ) -> Option<oneshot::Receiver<SubagentOutcome>> {
        if !is_acp_model(&req.model) {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        let sm = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = sm.run_acp_subagent(req).await;
            let _ = tx.send(outcome);
        });
        Some(rx)
    }

    async fn run_acp_subagent(&self, mut req: ExternalSubagentRequest) -> SubagentOutcome {
        let start = Instant::now();
        let harness = match self.require_external_harness(&req.model.provider) {
            Ok(h) => h,
            Err(err) => {
                return failed_outcome(
                    SubagentFailureReason::Other,
                    err.to_string(),
                    String::new(),
                    start,
                );
            }
        };

        let child_id = req.child_session_id.clone();
        let identity_cwd = PathBuf::from(&req.parent_cwd);
        let execution_cwd = PathBuf::from(&req.execution_cwd);

        // Record the ephemeral hidden child row (`is_subagent = true`) so ACP
        // transcript rows persist and link back to the parent session.
        if let Some(db) = &self.driver.db {
            let caps = native_capabilities(&req.model, req.thinking.as_deref());
            let _ = db.record_session(&SessionInfo {
                session_id: child_id.clone(),
                cwd: identity_cwd.clone(),
                capabilities: caps,
                config_options: None,
                archived: false,
                title: None,
                context_usage: None,
                cost_usd: None,
                is_subagent: true,
            });
            let _ = db.set_session_parent_if_unset(&child_id, &req.parent_session_id);
            let _ = db.set_session_harness(&child_id, Some(&harness.id), None);
            if execution_cwd != identity_cwd {
                let _ = db.set_session_execution_dir(&child_id, &req.execution_cwd);
            }
        }

        let (liveness_tx, liveness_rx) = watch::channel(AcpChildLiveness::default());
        let parent_sink = self.sink_for_subagent(&req.parent_session_id);
        let capture_sink = Arc::new(SubagentAcpSink::new(
            child_id.clone(),
            parent_sink,
            liveness_tx,
        ));
        let event_sink: Arc<dyn EventSink> = capture_sink.clone();

        let started = match self
            .acp_manager
            .start_subagent_session(
                &child_id,
                &identity_cwd,
                &execution_cwd,
                &spawn_spec_from(&harness),
                &req.model.id,
                req.thinking.as_deref(),
                &req.enabled_tools,
                event_sink,
                self.driver.db.clone(),
            )
            .await
        {
            Ok(started) => started,
            Err(err) => {
                return failed_outcome(
                    SubagentFailureReason::Other,
                    format!("failed to start ACP subagent '{}': {err}", req.agent_name),
                    String::new(),
                    start,
                );
            }
        };

        if let Some(db) = &self.driver.db {
            let _ = db.set_session_harness(
                &child_id,
                Some(&harness.id),
                Some(&started.external_session_id),
            );
        }

        // Honour an early cancel that landed during startup.
        if *req.cancel_rx.borrow() {
            self.acp_manager.close(&child_id).await;
            return failed_outcome(
                SubagentFailureReason::Cancelled,
                "cancelled",
                String::new(),
                start,
            );
        }

        let prompt_text = build_acp_subagent_prompt(req.system_prompt.as_deref(), &req.task);
        let prompt_fut = self
            .acp_manager
            .send_prompt(&child_id, vec![AcpContentBlock::Text { text: prompt_text }]);
        tokio::pin!(prompt_fut);

        let cancel_fut = async {
            loop {
                if *req.cancel_rx.borrow() {
                    return;
                }
                if req.cancel_rx.changed().await.is_err() {
                    std::future::pending::<()>().await;
                }
            }
        };
        let dead_fut = wait_for_dead_silence(liveness_rx, req.dead_bound);

        enum ChildRace {
            Prompt(Result<StopReason, crate::agent::errors::SessionError>),
            Cancelled,
            Dead,
        }

        let race = tokio::select! {
            res = &mut prompt_fut => ChildRace::Prompt(res),
            _ = cancel_fut => {
                let _ = self.acp_manager.cancel(&child_id);
                ChildRace::Cancelled
            }
            _ = dead_fut => {
                let _ = self.acp_manager.cancel(&child_id);
                ChildRace::Dead
            }
        };

        // Always tear down the ephemeral ACP subprocess, revoke its MCP token,
        // and cancel any lingering permissions/elicitations.
        self.acp_manager.close(&child_id).await;

        let captured = capture_sink.captured_text();
        let saw_tools = capture_sink.saw_tool_activity();

        match race {
            ChildRace::Cancelled => failed_outcome(
                SubagentFailureReason::Cancelled,
                "cancelled",
                captured,
                start,
            ),
            ChildRace::Dead => failed_outcome(
                SubagentFailureReason::Unresponsive,
                "unresponsive",
                captured,
                start,
            ),
            ChildRace::Prompt(Ok(StopReason::Cancelled)) => failed_outcome(
                SubagentFailureReason::Cancelled,
                "cancelled",
                captured,
                start,
            ),
            ChildRace::Prompt(Ok(StopReason::Refusal)) => failed_outcome(
                SubagentFailureReason::Other,
                "external ACP subagent refused the request",
                captured,
                start,
            ),
            ChildRace::Prompt(Ok(StopReason::Error)) => failed_outcome(
                SubagentFailureReason::Other,
                "external ACP subagent ended with an error",
                captured,
                start,
            ),
            ChildRace::Prompt(Ok(
                StopReason::EndTurn | StopReason::MaxTokens | StopReason::MaxTurnRequests,
            )) => {
                if captured.trim().is_empty() && !saw_tools {
                    failed_outcome(
                        SubagentFailureReason::Other,
                        "external ACP subagent settled without producing output",
                        String::new(),
                        start,
                    )
                } else {
                    let metrics = metrics_with(&captured, start);
                    SubagentOutcome::Completed {
                        output: captured,
                        metrics,
                    }
                }
            }
            ChildRace::Prompt(Err(err)) => failed_outcome(
                SubagentFailureReason::Other,
                format!("external ACP subagent failed: {err}"),
                captured,
                start,
            ),
        }
    }

    /// Build a synthetic parent [`StartEnv`] for an ACP parent session so
    /// `WorkerManager::dispatch_subagent_with_env` can dispatch either native
    /// Fulcrum or ACP subagents using the exact same pipeline as native parents.
    fn build_parent_env_for_acp_subagent(
        &self,
        parent_session_id: &str,
        identity_cwd: &Path,
        execution_cwd: &Path,
        parent_model: &Model,
        catalog: &archimedes_codes_harness::catalog::ModelCatalog,
        enabled_tools: &[String],
    ) -> StartEnv {
        let settings = load_settings(&self.config_dir);
        let space_trusted = self
            .driver
            .db
            .as_ref()
            .and_then(|db| db.space_trusted(identity_cwd).ok())
            .unwrap_or(false);
        let enabled = if enabled_tools.is_empty() {
            None
        } else {
            Some(enabled_tools.to_vec())
        };
        let env = StartEnv::from_parts(
            parent_session_id.to_string(),
            identity_cwd.display().to_string(),
            StartMode::Fresh,
            None,
            parent_model.clone(),
            catalog.clone(),
            None,
            space_trusted,
            enabled,
            self.config_dir.display().to_string(),
            true,
            None,
            None,
        )
        .with_diagnostics_dir(self.diagnostics_dir.get().cloned())
        .with_app_data_dir(self.app_data_dir.get().cloned())
        .with_desktop_config(DesktopConfig {
            file_policy: settings.file_policy,
            web: settings.web,
            mcp_servers: settings.mcp_servers,
            agent_overrides: settings.agent_overrides,
            providers: settings.providers,
        })
        .with_host_tools(host_tool_specs());
        if execution_cwd != identity_cwd {
            env.with_execution_cwd(Some(execution_cwd.to_string_lossy().to_string()))
        } else {
            env
        }
    }
}

/// RAII guard cancelling a dispatched subagent if the ACP parent's MCP
/// `tools/call` future is dropped (e.g. parent turn cancelled or closed).
struct CancelChildOnDrop {
    wm: Arc<WorkerManager>,
    child_id: String,
    armed: bool,
}

impl CancelChildOnDrop {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CancelChildOnDrop {
    fn drop(&mut self) {
        if self.armed {
            self.wm.cancel_subagent(&self.child_id);
        }
    }
}

/// Bridges `AcpMcpBridge`'s `list_agents` and `subagent` MCP tools back to
/// [`SessionManager`] without creating an `Arc` cycle.
pub(crate) struct SessionAcpSubagentBridge {
    manager: Weak<SessionManager>,
}

impl SessionAcpSubagentBridge {
    pub(crate) fn new(manager: Weak<SessionManager>) -> Self {
        Self { manager }
    }
}

impl AcpSubagentBridge for SessionAcpSubagentBridge {
    fn list_agents<'a>(
        &'a self,
        _parent_session_id: &'a str,
        identity_cwd: &'a Path,
        _enabled_tools: &'a [String],
    ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>> {
        Box::pin(async move {
            let Some(sm) = self.manager.upgrade() else {
                return Err("session manager is no longer available".to_string());
            };
            let settings = load_settings(&sm.config_dir);
            let agents = discover_agents(Some(identity_cwd));
            if agents.is_empty() {
                return Ok("none".to_string());
            }
            let lines: Vec<String> = agents
                .iter()
                .map(|a| {
                    let description = a.description.replace('\n', " ");
                    let mut line = format!("{} ({}): {}", a.name, a.scope, description);
                    let ov = settings
                        .agent_overrides
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(&a.name))
                        .map(|(_, v)| v);
                    let mut notes = Vec::new();
                    if let Some(m) = ov.and_then(|o| o.model.as_deref()).or(a.model.as_deref()) {
                        notes.push(format!("model: {m}"));
                    }
                    if let Some(t) = ov
                        .and_then(|o| o.thinking.as_deref())
                        .or(a.thinking.as_deref())
                    {
                        notes.push(format!("thinking: {t}"));
                    }
                    if let Some(tools) = ov
                        .and_then(|o| o.tools.as_ref())
                        .or(a.tools.as_ref())
                        .filter(|t| !t.is_empty())
                    {
                        notes.push(format!("tools: {}", tools.join(", ")));
                    }
                    if !notes.is_empty() {
                        line.push_str(&format!(" [{}]", notes.join("; ")));
                    }
                    line
                })
                .collect();
            Ok(lines.join("\n"))
        })
    }

    fn dispatch_subagent<'a>(
        &'a self,
        parent_session_id: &'a str,
        identity_cwd: &'a Path,
        execution_cwd: &'a Path,
        enabled_tools: &'a [String],
        arguments: Value,
    ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>> {
        Box::pin(async move {
            let Some(sm) = self.manager.upgrade() else {
                return Err("session manager is no longer available".to_string());
            };
            let Some(wm) = sm.worker_manager.get().cloned() else {
                return Err("subagent worker manager is not attached".to_string());
            };

            let Some((task, explicit_launch)) = dispatch_params(&arguments) else {
                return Err(
                    "invalid arguments for `subagent`: `task` must be a non-empty string"
                        .to_string(),
                );
            };
            let agent_name = arguments
                .get("agentName")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string();

            let settings = load_settings(&sm.config_dir);
            let catalog = sm.effective_catalog(None, false).await;

            let parent_model = sm
                .with_session(parent_session_id, |s| {
                    s.config_state.as_ref().map(|c| c.model.clone())
                })
                .flatten()
                .or_else(|| resolve_native_model(&catalog, &settings.default_model).ok())
                .or_else(|| catalog.models.first().cloned())
                .ok_or_else(|| "no models available in catalog to run subagent".to_string())?;

            let host_names: Vec<String> = host_tool_specs().into_iter().map(|t| t.name).collect();
            let enabled_slice = (!enabled_tools.is_empty()).then_some(enabled_tools);
            let (resolved_launch, name_resolution, refusal) = resolve_launch(
                &explicit_launch,
                &agent_name,
                &catalog,
                Some(&settings.agent_overrides),
                identity_cwd,
                &host_names,
                enabled_slice,
            );
            if let Some(refused) = refusal {
                return Err(format!(
                    "subagent '{agent_name}' tools were refused by parent tool allowlist: {}",
                    refused.dropped.join(", ")
                ));
            }

            let live_exec_cwd = sm
                .acp_manager
                .cwd_of(parent_session_id)
                .unwrap_or_else(|| execution_cwd.to_path_buf());
            let parent_env = sm.build_parent_env_for_acp_subagent(
                parent_session_id,
                identity_cwd,
                &live_exec_cwd,
                &parent_model,
                &catalog,
                enabled_tools,
            );

            let child_id = mint_session_id();
            let (tx, rx) = oneshot::channel();
            let wire = SubagentDispatchWire {
                id: uuid::Uuid::new_v4().to_string(),
                parent_session_id: parent_session_id.to_string(),
                parent_cwd: identity_cwd.display().to_string(),
                parent_execution_cwd: Some(live_exec_cwd.display().to_string()),
                parent_enabled_tools: enabled_tools.to_vec(),
                agent_name: if agent_name.is_empty() {
                    "subagent".to_string()
                } else {
                    agent_name
                },
                name_resolution,
                launch: resolved_launch,
                task,
                model_key: ModelKey::from(&parent_model).to_string(),
            };

            let mut cancel_guard = CancelChildOnDrop {
                wm: Arc::clone(&wm),
                child_id: child_id.clone(),
                armed: true,
            };
            wm.dispatch_subagent_with_env(parent_session_id, parent_env, wire, child_id, tx);

            let outcome = rx
                .await
                .map_err(|_| "subagent channel closed before completing".to_string())?;
            cancel_guard.disarm();

            match outcome {
                SubagentOutcome::Completed { output, .. } => Ok(output),
                SubagentOutcome::Failed {
                    error,
                    output,
                    reason,
                    ..
                } => {
                    if output.trim().is_empty() {
                        Err(format!("subagent failed ({reason:?}): {error}"))
                    } else {
                        Err(format!(
                            "subagent failed ({reason:?}): {error}\n\nPartial output:\n{output}"
                        ))
                    }
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn acp_subagent_prompt_frames_system_prompt_only_when_non_empty() {
        assert_eq!(
            build_acp_subagent_prompt(None, "review diff"),
            "review diff"
        );
        assert_eq!(
            build_acp_subagent_prompt(Some("   "), "review diff"),
            "review diff"
        );
        assert_eq!(
            build_acp_subagent_prompt(Some("You are a strict reviewer."), "review diff"),
            "<instructions>\nYou are a strict reviewer.\n</instructions>\n\nreview diff"
        );
    }

    #[test]
    fn subagent_acp_sink_captures_last_message_and_suppresses_session_closed() {
        let forwarded: Arc<StdMutex<Vec<(String, Value)>>> = Arc::new(StdMutex::new(Vec::new()));
        struct VecSink(Arc<StdMutex<Vec<(String, Value)>>>);
        impl EventSink for VecSink {
            fn emit(&self, event: &str, payload: Value) {
                self.0.lock().unwrap().push((event.to_string(), payload));
            }
        }

        let (liveness_tx, liveness_rx) = watch::channel(AcpChildLiveness::default());
        let sink = SubagentAcpSink::new(
            "child-1".to_string(),
            Some(Arc::new(VecSink(Arc::clone(&forwarded)))),
            liveness_tx,
        );

        sink.emit(
            "session-update",
            json!({
                "sessionId": "child-1",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "messageId": "m1",
                    "content": { "type": "text", "text": "Hello " }
                }
            }),
        );
        sink.emit(
            "session-update",
            json!({
                "sessionId": "child-1",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "messageId": "m1",
                    "content": { "type": "text", "text": "reviewer!" }
                }
            }),
        );
        sink.emit(
            "session-update",
            json!({
                "sessionId": "child-1",
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "tc-1",
                    "status": "in_progress"
                }
            }),
        );
        assert!(sink.saw_tool_activity());
        assert!(liveness_rx.borrow().in_flight.contains("tc-1"));

        sink.emit(
            "session-update",
            json!({
                "sessionId": "child-1",
                "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc-1",
                    "status": "completed"
                }
            }),
        );
        assert!(!liveness_rx.borrow().in_flight.contains("tc-1"));

        sink.emit(
            "interactive-request",
            json!({ "sessionId": "child-1", "requestId": "ask-1", "method": "ask" }),
        );
        assert!(liveness_rx.borrow().open_gates.contains("ask-1"));

        sink.emit(
            "interactive-request-close",
            json!({ "sessionId": "child-1", "requestId": "ask-1" }),
        );
        assert!(!liveness_rx.borrow().open_gates.contains("ask-1"));

        // `session-closed` for child_id must be suppressed.
        sink.emit(
            "session-closed",
            json!({ "sessionId": "child-1", "reason": "agent-exited" }),
        );

        assert_eq!(sink.captured_text(), "Hello reviewer!");
        let events = forwarded.lock().unwrap();
        assert!(
            !events.iter().any(|(name, _)| name == "session-closed"),
            "session-closed must be suppressed for ACP subagents"
        );
        assert_eq!(events.len(), 6);
    }
}
