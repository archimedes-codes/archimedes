//! External ACP subagent execution ([`SessionManager::try_dispatch_external_subagent`]).
//!
//! When a subagent's resolved model is backed by an external ACP harness
//! (`is_acp_model`), this module runs an ephemeral ACP session via
//! `AcpSessionManager`, streams updates/permissions/elicitations to the
//! parent's UI sink under the child's session id, and returns the captured
//! final text as a `SubagentOutcome`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::{oneshot, watch};

use crate::agent::acp::discovery::is_acp_model;
use crate::agent::acp::protocol::AcpContentBlock;
use crate::agent::events::EventSink;
use crate::agent::subagent::{SubagentFailureReason, SubagentMetrics, SubagentOutcome};
use crate::agent::worker::ExternalSubagentRequest;
use crate::types::SessionInfo;

use super::super::{native_capabilities, SessionManager, StopReason};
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
pub(crate) struct AcpChildLiveness {
    pub(crate) seq: u64,
    pub(crate) in_flight: HashSet<String>,
    pub(crate) finished_tools: HashSet<String>,
    pub(crate) open_gates: HashSet<String>,
}

/// Capturing `EventSink` wrapper for one ACP subagent.
///
/// Forwards transcript updates and interactive/permission prompts to the
/// parent's UI sink under `child_id`, suppresses `session-closed` (subagents
/// tear down via `subagent-closed` only), captures the final assistant reply
/// text per `messageId`, and tracks in-flight tool calls + open gates for the
/// dead-bound silence guard.
pub(crate) struct SubagentAcpSink {
    child_id: String,
    inner: Option<Arc<dyn EventSink>>,
    text: StdMutex<HashMap<String, String>>,
    last_message_id: StdMutex<Option<String>>,
    saw_tool_activity: AtomicBool,
    liveness_tx: watch::Sender<AcpChildLiveness>,
}

impl SubagentAcpSink {
    pub(crate) fn new(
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

    pub(crate) fn captured_text(&self) -> String {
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

    pub(crate) fn saw_tool_activity(&self) -> bool {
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
                            let is_announce = kind == Some("tool_call");
                            self.liveness_tx.send_modify(|l| {
                                l.seq += 1;
                                let Some(id) = tc_id else {
                                    return;
                                };
                                match status {
                                    Some("completed" | "failed" | "cancelled" | "error") => {
                                        l.in_flight.remove(&id);
                                        l.finished_tools.insert(id);
                                    }
                                    Some(_) => {
                                        if !l.finished_tools.contains(&id) {
                                            l.in_flight.insert(id);
                                        }
                                    }
                                    None => {
                                        // Only initial `tool_call` announces open a slot without a
                                        // status; status-less `tool_call_update`s (e.g. late content
                                        // chunks) must never reopen a finished tool in `in_flight`.
                                        if is_announce && !l.finished_tools.contains(&id) {
                                            l.in_flight.insert(id);
                                        }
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

        // Enforce the same tenant restriction that governs main sessions:
        // Chat and Task Assistant cannot enforce their tool/file policies
        // through an external ACP subprocess.
        if let Err(err) = self
            .assert_unrestricted_for_external_harness(&req.parent_session_id)
            .await
        {
            return failed_outcome(
                SubagentFailureReason::Other,
                err.to_string(),
                String::new(),
                start,
            );
        }

        // Fail closed when the agent definition declares a `permission:` block:
        // external ACP processes execute their own built-in tools outside
        // Archimedes' native permission gate.
        if req.permission.as_ref().is_some_and(|p| !p.tools.is_empty()) {
            return failed_outcome(
                SubagentFailureReason::Other,
                format!(
                    "external ACP subagent '{}' cannot enforce frontmatter permission rules; \
                     use a native model or remove its permission block",
                    req.agent_name
                ),
                String::new(),
                start,
            );
        }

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

        // Persist the child's initial user task so the stored child transcript
        // records what the subagent was asked to do.
        if let Some(db) = &self.driver.db {
            let user_payload = json!({ "text": req.task }).to_string();
            let _ = db.record_message(&child_id, "user", None, &user_payload);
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
}
