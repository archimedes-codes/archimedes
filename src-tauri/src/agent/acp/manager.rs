//! Supervisor-side manager for live external ACP sessions.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use tokio::sync::Mutex as AsyncMutex;

use serde_json::json;

use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;
use crate::agent::permission::PermissionOutcome;
use crate::agent::session::StopReason;
use crate::storage::Db;

use super::client::{AcpClient, AcpClientCallbacks, AcpError, AcpResponder, AcpResponse};
use super::elicitation::{
    drain_elicitations, elicitation_cancelled_result, handle_elicitation_request,
    PendingAcpElicitation,
};
use super::mcp_bridge::{AcpMcpBridge, AcpSubagentBridge};
use super::protocol::{
    permission_cancelled_result, permission_selected_result, AcpConfigOption, AcpContentBlock,
    AcpPermissionRequest,
};
use super::translate::{map_stop_reason, translate_permission_request, AcpTurnAccumulator};

/// Atomic per-session ACP turn claim, owned by the `PendingAcpPrompt` that
/// claimed it. A prompt turn is claimed with a compare-exchange on
/// `turn_active` BEFORE any prompt side effect (accumulator `begin_turn`, the
/// external facade's DB write, handoff-preamble consumption and dispatch), so
/// a second prompt can never interleave with the first on the same
/// accumulator. The claim carries a generation counter: cleanup clears
/// `turn_active` only while the generation still matches, so a dropped or
/// late-settling waiter can never clear a NEWER turn's claim.
pub(crate) struct AcpTurnClaim {
    turn_active: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    mine: u64,
}

impl AcpTurnClaim {
    /// Try to claim the session's turn. Returns `None` when a turn is already
    /// active (or the claim generation counter is exhausted). A FAILED claim
    /// does not touch the generation counter, so the current owner's release
    /// can never be invalidated by a rejected overlapping prompt.
    fn try_claim(turn_active: &Arc<AtomicBool>, generation: &Arc<AtomicU64>) -> Option<Self> {
        if turn_active
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return None;
        }
        let mine = generation.fetch_add(1, Ordering::SeqCst) + 1;
        if mine == 0 {
            // Generation wraparound: undo the flag and refuse the claim
            // rather than risk a stale waiter clearing a newer turn.
            turn_active.store(false, Ordering::SeqCst);
            return None;
        }
        Some(Self {
            turn_active: Arc::clone(turn_active),
            generation: Arc::clone(generation),
            mine,
        })
    }

    /// Release THIS claim. A waiter that no longer owns the current
    /// generation leaves `turn_active` untouched — a newer turn holds it.
    fn release(&self) {
        if self
            .generation
            .compare_exchange(self.mine, self.mine + 1, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            self.turn_active.store(false, Ordering::SeqCst);
        }
    }
}

impl Drop for AcpTurnClaim {
    fn drop(&mut self) {
        // RAII cleanup: an aborted prompt future drops this claim exactly
        // once, on the same ownership-checked path as normal settlement.
        self.release();
    }
}

#[derive(Debug, Clone)]
pub struct AcpSpawnSpec {
    pub harness_id: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
    pub auto_approve: bool,
}

#[derive(Debug, Clone)]
pub struct AcpStartedSession {
    pub external_session_id: String,
    pub config_options: Vec<AcpConfigOption>,
    pub supports_images: bool,
}

pub(crate) struct PreparedAcpSession {
    pub started: AcpStartedSession,
    pub instance_id: u64,
    pub harness_id: String,
    pub identity_cwd: PathBuf,
    pub execution_cwd: PathBuf,
    pub model_option_id: String,
    pub thought_option_id: String,
    pub client: Arc<AcpClient>,
    pub accumulator: Arc<StdMutex<AcpTurnAccumulator>>,
    pub expected_close: Arc<AtomicBool>,
    pub mcp_token: Arc<StdMutex<Option<String>>>,
    pub turn_active: Arc<AtomicBool>,
    pub turn_generation: Arc<AtomicU64>,
    pub recreated: bool,
    pub sink: Arc<dyn EventSink>,
}

pub(crate) struct LiveAcpSession {
    pub instance_id: u64,
    pub harness_id: String,
    pub external_session_id: String,
    pub identity_cwd: PathBuf,
    pub execution_cwd: PathBuf,
    pub supports_images: bool,
    pub model_option_id: String,
    pub thought_option_id: String,
    pub client: Arc<AcpClient>,
    pub accumulator: Arc<StdMutex<AcpTurnAccumulator>>,
    pub expected_close: Arc<AtomicBool>,
    pub mcp_token: Arc<StdMutex<Option<String>>>,
    pub turn_active: Arc<AtomicBool>,
    pub turn_generation: Arc<AtomicU64>,
    pub sink: Arc<dyn EventSink>,
}

pub(crate) struct AcpSessionSnapshot {
    pub instance_id: u64,
    pub external_session_id: String,
    pub identity_cwd: PathBuf,
    pub execution_cwd: PathBuf,
    pub expected_close: bool,
    pub turn_active: bool,
    pub sink: Arc<dyn EventSink>,
}

pub(crate) struct PendingAcpPermission {
    pub session_id: String,
    pub instance_id: u64,
    pub responder: AcpResponder,
    pub sink: Arc<dyn EventSink>,
}

/// A prompt whose setup and outbound dispatch are complete. The response is
/// deliberately separate from prompt setup so a caller can release the shared
/// transition guard before awaiting a user-paced ACP turn.
///
/// The struct owns the session's ACP turn claim. Dropping it — whether the
/// future is aborted after dispatch, or the response settles — releases the
/// claim exactly once, and only if no newer turn has claimed the session in
/// the meantime.
pub(crate) struct PendingAcpPrompt {
    response: AcpResponse,
    claim: AcpTurnClaim,
}

impl PendingAcpPrompt {
    pub(crate) async fn wait(self) -> Result<StopReason, SessionError> {
        // `self` (and therefore the claim) drops at the end of this method on
        // EVERY path: a settled response, an error, or a cancelled future.
        // Keep the claim alive until the response has been awaited so the
        // turn stays marked active for the whole turn.
        let PendingAcpPrompt { response, claim } = self;
        let result = response
            .wait::<crate::agent::acp::protocol::SessionPromptResult>()
            .await
            .map_err(acp_err_to_session);
        // Release the claim explicitly (idempotent with `Drop`): a settled
        // response frees the turn before the result is returned to the
        // caller, and a newer prompt may claim the session immediately.
        claim.release();
        Ok(map_stop_reason(&result?.stop_reason))
    }
}

pub(crate) struct GatedEventSink {
    pub inner: Arc<dyn EventSink>,
    pub closed: Arc<AtomicBool>,
}

impl EventSink for GatedEventSink {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        if !self.closed.load(Ordering::SeqCst) {
            self.inner.emit(event, payload);
        }
    }
}

pub struct AcpSessionManager {
    pub(crate) sessions: Arc<StdMutex<HashMap<String, LiveAcpSession>>>,
    /// The exact per-session guard map owned by `SessionManager`. ACP locked
    /// internals assume the caller holds this guard; public ACP entry points
    /// acquire it here. No second transition map exists.
    pub(crate) transition_guards: Arc<StdMutex<HashMap<String, Arc<AsyncMutex<()>>>>>,
    pub(crate) pending_permissions: Arc<StdMutex<HashMap<String, PendingAcpPermission>>>,
    pub(crate) pending_elicitations: Arc<StdMutex<HashMap<String, PendingAcpElicitation>>>,
    pub(crate) mcp_bridge: Arc<tokio::sync::OnceCell<Arc<AcpMcpBridge>>>,
    pub(crate) subagent_bridge: Arc<std::sync::OnceLock<Arc<dyn AcpSubagentBridge>>>,
    pub(crate) next_perm_id: AtomicU64,
    pub(crate) next_instance_id: AtomicU64,
}

impl Default for AcpSessionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AcpSessionManager {
    pub fn new() -> Self {
        Self::with_transition_guards(Arc::new(StdMutex::new(HashMap::new())))
    }

    pub(crate) fn with_transition_guards(
        transition_guards: Arc<StdMutex<HashMap<String, Arc<AsyncMutex<()>>>>>,
    ) -> Self {
        Self {
            sessions: Arc::new(StdMutex::new(HashMap::new())),
            transition_guards,
            pending_permissions: Arc::new(StdMutex::new(HashMap::new())),
            pending_elicitations: Arc::new(StdMutex::new(HashMap::new())),
            mcp_bridge: Arc::new(tokio::sync::OnceCell::new()),
            subagent_bridge: Arc::new(std::sync::OnceLock::new()),
            next_perm_id: AtomicU64::new(0),
            next_instance_id: AtomicU64::new(0),
        }
    }

    pub(crate) fn set_subagent_bridge(&self, bridge: Arc<dyn AcpSubagentBridge>) {
        let _ = self.subagent_bridge.set(bridge);
    }

    pub fn is_live(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(session_id)
    }

    pub fn live_turn_states(&self) -> HashMap<String, bool> {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(id, s)| (id.clone(), s.turn_active.load(Ordering::SeqCst)))
            .collect()
    }

    pub fn harness_id_of(&self, session_id: &str) -> Option<String> {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .map(|s| s.harness_id.clone())
    }

    /// Execution consumers always receive the accepted execution directory.
    pub fn cwd_of(&self, session_id: &str) -> Option<PathBuf> {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .map(|s| s.execution_cwd.clone())
    }

    pub(crate) fn transition_guard(&self, session_id: &str) -> Arc<AsyncMutex<()>> {
        let mut guards = self
            .transition_guards
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        guards
            .entry(session_id.to_string())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    pub(crate) fn instance_id(&self, session_id: &str) -> Option<u64> {
        self.snapshot(session_id).map(|s| s.instance_id)
    }

    pub(crate) fn snapshot(&self, session_id: &str) -> Option<AcpSessionSnapshot> {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .map(|live| AcpSessionSnapshot {
                instance_id: live.instance_id,
                external_session_id: live.external_session_id.clone(),
                identity_cwd: live.identity_cwd.clone(),
                execution_cwd: live.execution_cwd.clone(),
                expected_close: live.expected_close.load(Ordering::SeqCst),
                turn_active: live.turn_active.load(Ordering::SeqCst),
                sink: Arc::clone(&live.sink),
            })
    }

    pub(crate) fn has_pending_permission(&self, session_id: &str, instance_id: u64) -> bool {
        self.pending_permissions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .any(|p| p.session_id == session_id && p.instance_id == instance_id)
    }

    /// Public startup acquires the transition guard; internal startup assumes
    /// the caller already holds it.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_session(
        &self,
        session_id: &str,
        cwd: &Path,
        spec: &AcpSpawnSpec,
        initial_model_id: &str,
        initial_thought_level: Option<&str>,
        resume_external_id: Option<&str>,
        enabled_tools: &[String],
        sink: Arc<dyn EventSink>,
        db: Option<Arc<Db>>,
    ) -> Result<AcpStartedSession, SessionError> {
        self.start_session_at(
            session_id,
            cwd,
            cwd,
            spec,
            initial_model_id,
            initial_thought_level,
            resume_external_id,
            enabled_tools,
            sink,
            db,
        )
        .await
    }

    /// Claim the session's ACP turn WITHOUT dispatching. The external facade
    /// calls this BEFORE its prompt side effects (the transcript DB write and
    /// handoff-preamble consumption) so an overlapping prompt is rejected
    /// before any of them run. The returned claim must be handed to
    /// [`AcpSessionManager::send_prompt_claimed`]; dropping it without
    /// dispatching releases the turn.
    pub(crate) fn claim_acp_turn(&self, session_id: &str) -> Result<AcpTurnClaim, SessionError> {
        let (turn_active, turn_generation) = {
            let sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
            let live = sessions
                .get(session_id)
                .ok_or_else(|| SessionError::UnknownSession {
                    id: session_id.to_string(),
                })?;
            (
                Arc::clone(&live.turn_active),
                Arc::clone(&live.turn_generation),
            )
        };
        AcpTurnClaim::try_claim(&turn_active, &turn_generation).ok_or_else(|| {
            SessionError::Command {
                error: format!("session '{session_id}' already has an active ACP turn"),
            }
        })
    }

    /// Dispatch an ACP prompt with an ALREADY-HELD turn claim (from
    /// [`AcpSessionManager::claim_acp_turn`]). Used by the external facade,
    /// which claims before its DB write / handoff-preamble side effects.
    pub(crate) fn send_prompt_claimed(
        &self,
        session_id: &str,
        prompt: Vec<AcpContentBlock>,
        claim: AcpTurnClaim,
    ) -> Result<PendingAcpPrompt, SessionError> {
        let (client, ext_id, accumulator) = {
            let sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
            let live = sessions
                .get(session_id)
                .ok_or_else(|| SessionError::UnknownSession {
                    id: session_id.to_string(),
                })?;
            (
                Arc::clone(&live.client),
                live.external_session_id.clone(),
                Arc::clone(&live.accumulator),
            )
        };
        accumulator
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .begin_turn();
        let response = match client.dispatch_session_prompt(&ext_id, prompt) {
            Ok(response) => response,
            Err(error) => {
                // Dispatch failed: drop the claim so a later prompt can run.
                drop(claim);
                return Err(acp_err_to_session(error));
            }
        };
        Ok(PendingAcpPrompt { response, claim })
    }

    /// Dispatch an ACP prompt while the caller holds the shared transition
    /// guard. Setup and outbound dispatch finish before this returns; awaiting
    /// [`PendingAcpPrompt::wait`] happens after the guard is released so a
    /// user-paced permission prompt cannot block close or directory restart.
    ///
    /// The per-session ACP turn is claimed with an atomic compare-exchange
    /// BEFORE any prompt side effect (accumulator `begin_turn`, the external
    /// facade's DB write / handoff-preamble consumption, and dispatch). A
    /// second prompt arriving while the first is still pending is REJECTED,
    /// so two prompts can never interleave `begin_turn()` on one accumulator,
    /// and no response can clear the shared flag while another turn is
    /// active. The claim is owned by the returned [`PendingAcpPrompt`], whose
    /// drop releases it exactly once (response, error, or cancelled future).
    pub(crate) fn send_prompt_locked(
        &self,
        session_id: &str,
        prompt: Vec<AcpContentBlock>,
    ) -> Result<PendingAcpPrompt, SessionError> {
        let claim = self.claim_acp_turn(session_id)?;
        self.send_prompt_claimed(session_id, prompt, claim)
    }

    pub async fn send_prompt(
        &self,
        session_id: &str,
        prompt: Vec<AcpContentBlock>,
    ) -> Result<StopReason, SessionError> {
        // Prompt setup/dispatch is serialized through the transition guard,
        // but the guard is released BEFORE awaiting the turn's completion
        // (`session/prompt`'s response). A turn can block indefinitely on a
        // user-paced permission prompt; holding the transition guard across
        // that await would make `close`, `change_execution_directory` and
        // `rewind_session` wait for the whole turn. ACP cancellation does not
        // await the transition mutex, and close removes the live registration
        // so `close_and_kill` fails the in-flight prompt with `TransportClosed`.
        let guard = self.transition_guard(session_id);
        let _transition = guard.lock().await;
        let pending = self.send_prompt_locked(session_id, prompt)?;
        drop(_transition);
        pending.wait().await
    }

    pub fn supports_images(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .map(|s| s.supports_images)
            .unwrap_or(false)
    }

    /// Cancellation deliberately does not await the transition mutex.
    pub fn cancel(&self, session_id: &str) -> Result<(), SessionError> {
        let (client, ext_id) = {
            let guard = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
            let live = guard
                .get(session_id)
                .ok_or_else(|| SessionError::UnknownSession {
                    id: session_id.to_string(),
                })?;
            (Arc::clone(&live.client), live.external_session_id.clone())
        };
        client.session_cancel(&ext_id).map_err(acp_err_to_session)
    }

    pub async fn set_config_option(
        &self,
        session_id: &str,
        config_id: &str,
        value: &str,
    ) -> Result<Vec<AcpConfigOption>, SessionError> {
        let guard = self.transition_guard(session_id);
        let _transition = guard.lock().await;
        self.set_config_option_locked(session_id, config_id, value)
            .await
    }

    /// Internal config update assumes the shared session guard is held.
    pub(crate) async fn set_config_option_locked(
        &self,
        session_id: &str,
        config_id: &str,
        value: &str,
    ) -> Result<Vec<AcpConfigOption>, SessionError> {
        let (client, ext_id, actual_config_id) = {
            let guard = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
            let live = guard
                .get(session_id)
                .ok_or_else(|| SessionError::UnknownSession {
                    id: session_id.to_string(),
                })?;
            let mapped_id = match config_id {
                "model" => live.model_option_id.clone(),
                "thought_level" => live.thought_option_id.clone(),
                other => other.to_string(),
            };
            (
                Arc::clone(&live.client),
                live.external_session_id.clone(),
                mapped_id,
            )
        };
        let res = client
            .session_set_config_option(&ext_id, &actual_config_id, value)
            .await
            .map_err(acp_err_to_session)?;
        Ok(res.config_options)
    }

    pub fn respond_permission(
        &self,
        request_id: &str,
        outcome: &PermissionOutcome,
    ) -> Result<bool, SessionError> {
        let scoped = {
            let guard = self
                .pending_permissions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            guard
                .get(request_id)
                .map(|p| (p.session_id.clone(), p.instance_id))
        };
        let Some((session_id, instance_id)) = scoped else {
            return Ok(false);
        };
        self.respond_permission_for(&session_id, instance_id, request_id, outcome)
    }

    pub(crate) fn respond_permission_for_session(
        &self,
        session_id: &str,
        request_id: &str,
        outcome: &PermissionOutcome,
    ) -> Result<bool, SessionError> {
        let scoped = {
            let guard = self
                .pending_permissions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            guard
                .get(request_id)
                .map(|p| (p.session_id.clone(), p.instance_id))
        };
        let Some((pending_session_id, instance_id)) = scoped else {
            return Ok(false);
        };
        if pending_session_id != session_id {
            return Ok(false);
        }
        self.respond_permission_for(session_id, instance_id, request_id, outcome)
    }

    pub(crate) fn respond_permission_for(
        &self,
        session_id: &str,
        instance_id: u64,
        request_id: &str,
        outcome: &PermissionOutcome,
    ) -> Result<bool, SessionError> {
        let pending = {
            let mut guard = self
                .pending_permissions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            match guard.get(request_id) {
                Some(pending)
                    if pending.session_id == session_id && pending.instance_id == instance_id =>
                {
                    guard.remove(request_id)
                }
                _ => None,
            }
        };
        let Some(pending) = pending else {
            return Ok(false);
        };
        let result = match outcome {
            PermissionOutcome::Selected { option_id, .. } => permission_selected_result(option_id),
            PermissionOutcome::Cancelled => permission_cancelled_result(),
        };
        let response = pending.responder.respond_ok(result);
        pending.sink.emit(
            "interactive-request-close",
            json!({ "sessionId": session_id, "requestId": request_id }),
        );
        response.map_err(acp_err_to_session)?;
        Ok(true)
    }

    pub async fn close(&self, session_id: &str) -> bool {
        let guard = self.transition_guard(session_id);
        let _transition = guard.lock().await;
        self.close_locked(session_id, None).await
    }

    /// Close while the caller already holds the shared transition guard.
    pub(crate) async fn close_locked(
        &self,
        session_id: &str,
        expected_instance_id: Option<u64>,
    ) -> bool {
        let live = {
            let mut guard = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
            match guard.get(session_id) {
                Some(live)
                    if expected_instance_id
                        .is_none_or(|instance_id| live.instance_id == instance_id) =>
                {
                    guard.remove(session_id)
                }
                _ => None,
            }
        };
        let Some(live) = live else {
            return false;
        };
        live.expected_close.store(true, Ordering::SeqCst);
        unregister_mcp_token(&self.mcp_bridge, &live.mcp_token);
        drain_permissions(&self.pending_permissions, session_id, live.instance_id);
        drain_elicitations(&self.pending_elicitations, session_id, live.instance_id);
        live.client
            .close_and_kill(Some(&live.external_session_id))
            .await;
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build_callbacks(
        &self,
        session_id: &str,
        my_instance_id: u64,
        auto_approve: bool,
        accumulator: Arc<StdMutex<AcpTurnAccumulator>>,
        expected_close: Arc<AtomicBool>,
        mcp_token: Arc<StdMutex<Option<String>>>,
        sink: Arc<dyn EventSink>,
        db: Option<Arc<Db>>,
    ) -> AcpClientCallbacks {
        let sid_notif = session_id.to_string();
        let acc_notif = Arc::clone(&accumulator);
        let sink_notif = Arc::clone(&sink);
        let db_notif = db;
        let expected_notif = Arc::clone(&expected_close);
        let sessions_notif = Arc::clone(&self.sessions);
        let sid_req = session_id.to_string();
        let sink_req = Arc::clone(&sink);
        let perms_req = Arc::clone(&self.pending_permissions);
        let elicitations_req = Arc::clone(&self.pending_elicitations);
        let expected_req = Arc::clone(&expected_close);
        let sessions_req = Arc::clone(&self.sessions);
        let next_perm = Arc::new(AtomicU64::new(
            self.next_perm_id.fetch_add(1000, Ordering::Relaxed) + 1,
        ));
        let sid_exit = session_id.to_string();
        let sessions_exit = Arc::clone(&self.sessions);
        let perms_exit = Arc::clone(&self.pending_permissions);
        let elicitations_exit = Arc::clone(&self.pending_elicitations);
        let mcp_bridge_exit = Arc::clone(&self.mcp_bridge);
        let mcp_token_exit = mcp_token;
        let sink_exit = sink;
        let expected_exit = expected_close;

        AcpClientCallbacks {
            on_notification: Arc::new(move |method, params| {
                let current_instance = sessions_notif
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get(&sid_notif)
                    .map(|live| live.instance_id);
                if current_instance.is_some_and(|instance_id| instance_id != my_instance_id)
                    || expected_notif.load(Ordering::SeqCst)
                    || method != "session/update"
                {
                    return;
                }
                let Some(update) = params.get("update") else {
                    return;
                };
                let translated = {
                    let mut guard = acc_notif.lock().unwrap_or_else(|p| p.into_inner());
                    guard.translate_update(&sid_notif, update)
                };
                if let Some(t) = translated {
                    if let Some(row) = &t.db_row {
                        if let Some(db) = &db_notif {
                            let _ = db.record_message(
                                &sid_notif,
                                &row.kind,
                                Some(&row.message_key),
                                &row.payload_json,
                            );
                        }
                    }
                    sink_notif.emit("session-update", t.ui_payload);
                }
            }),
            on_request: Arc::new(move |method, params, responder| {
                let current_instance = sessions_req
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get(&sid_req)
                    .map(|live| live.instance_id);
                if current_instance.is_some_and(|instance_id| instance_id != my_instance_id)
                    || expected_req.load(Ordering::SeqCst)
                {
                    let cancel_payload = if method == "elicitation/create" {
                        elicitation_cancelled_result()
                    } else {
                        permission_cancelled_result()
                    };
                    let _ = responder.respond_ok(cancel_payload);
                    return;
                }
                if method == "elicitation/create" {
                    let req_num = next_perm.fetch_add(1, Ordering::Relaxed);
                    let request_id = format!("acp-ask-{sid_req}-{req_num}");
                    handle_elicitation_request(
                        &sid_req,
                        my_instance_id,
                        request_id,
                        params,
                        responder,
                        &elicitations_req,
                        &sink_req,
                    );
                    return;
                }
                if method != "session/request_permission" {
                    let _ = responder.respond_err(-32601, format!("unsupported method: {method}"));
                    return;
                }
                let Ok(req) = serde_json::from_value::<AcpPermissionRequest>(params) else {
                    let _ = responder.respond_ok(permission_cancelled_result());
                    return;
                };
                if auto_approve {
                    let chosen = req
                        .options
                        .iter()
                        .find(|o| o.kind.starts_with("allow"))
                        .or_else(|| req.options.first());
                    if let Some(opt) = chosen {
                        let _ = responder.respond_ok(permission_selected_result(&opt.option_id));
                    } else {
                        let _ = responder.respond_ok(permission_cancelled_result());
                    }
                    return;
                }
                let req_num = next_perm.fetch_add(1, Ordering::Relaxed);
                let request_id = format!("acp-perm-{sid_req}-{req_num}");
                let payload = translate_permission_request(&sid_req, &request_id, &req);
                perms_req.lock().unwrap_or_else(|p| p.into_inner()).insert(
                    request_id,
                    PendingAcpPermission {
                        session_id: sid_req.clone(),
                        instance_id: my_instance_id,
                        responder,
                        sink: Arc::clone(&sink_req),
                    },
                );
                sink_req.emit("permission-request", payload);
            }),
            on_exit: Arc::new(move |_reason| {
                unregister_mcp_token(&mcp_bridge_exit, &mcp_token_exit);
                let removed = {
                    let mut guard = sessions_exit.lock().unwrap_or_else(|p| p.into_inner());
                    match guard.get(&sid_exit) {
                        Some(live) if live.instance_id == my_instance_id => {
                            guard.remove(&sid_exit).is_some()
                        }
                        _ => false,
                    }
                };
                if removed {
                    drain_permissions(&perms_exit, &sid_exit, my_instance_id);
                    drain_elicitations(&elicitations_exit, &sid_exit, my_instance_id);
                    if !expected_exit.load(Ordering::SeqCst) {
                        sink_exit.emit(
                            "session-closed",
                            json!({ "sessionId": sid_exit, "reason": "agent-exited" }),
                        );
                    }
                    expected_exit.store(true, Ordering::SeqCst);
                }
            }),
        }
    }
}

pub(crate) fn drain_permissions(
    pending_permissions: &Arc<StdMutex<HashMap<String, PendingAcpPermission>>>,
    session_id: &str,
    instance_id: u64,
) -> Vec<String> {
    let drained: Vec<(String, PendingAcpPermission)> = {
        let mut guard = pending_permissions
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let ids: Vec<String> = guard
            .iter()
            .filter(|(_, pending)| {
                pending.session_id == session_id && pending.instance_id == instance_id
            })
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| guard.remove(&id).map(|pending| (id, pending)))
            .collect()
    };
    for (request_id, pending) in &drained {
        let _ = pending.responder.respond_ok(permission_cancelled_result());
        pending.sink.emit(
            "interactive-request-close",
            json!({ "sessionId": session_id, "requestId": request_id }),
        );
    }
    drained.into_iter().map(|(id, _)| id).collect()
}

pub(crate) fn unregister_mcp_token(
    bridge_cell: &tokio::sync::OnceCell<Arc<AcpMcpBridge>>,
    token_slot: &StdMutex<Option<String>>,
) {
    let token = token_slot.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let (Some(token), Some(bridge)) = (token, bridge_cell.get()) {
        bridge.unregister(&token);
    }
}

pub(crate) fn acp_err_to_session(err: AcpError) -> SessionError {
    match err {
        AcpError::Spawn(msg) => SessionError::Io(format!("failed to spawn ACP harness: {msg}")),
        AcpError::Rpc(rpc) => SessionError::Command {
            error: format!("ACP error ({}): {}", rpc.code, rpc.message),
        },
        other => SessionError::Io(other.to_string()),
    }
}

#[cfg(test)]
pub(super) mod tests;
