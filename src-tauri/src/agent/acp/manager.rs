//! Supervisor-side manager for live external ACP sessions.
//!
//! Mirrors `WorkerManager`'s lifecycle role for external ACP binaries (e.g.
//! `agy acp`): spawns the child process, runs `initialize` + `session/new` (or
//! `session/load`), routes `session/update` notifications to the UI sink and
//! SQLite display transcript, bridges `session/request_permission` to the
//! existing permission modal, and cleans up cleanly on close or exit.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);

use serde_json::json;

use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;
use crate::agent::permission::PermissionOutcome;
use crate::agent::session::StopReason;
use crate::storage::Db;

use super::client::{AcpClient, AcpClientCallbacks, AcpError, AcpResponder};
use super::mcp_bridge::{AcpMcpBridge, RegisteredAcpSession};
use super::protocol::{
    permission_cancelled_result, permission_selected_result, AcpConfigOption, AcpContentBlock,
    AcpMcpServer, AcpPermissionRequest,
};
use super::translate::{map_stop_reason, translate_permission_request, AcpTurnAccumulator};

/// Specification needed to spawn an external ACP harness process.
#[derive(Debug, Clone)]
pub struct AcpSpawnSpec {
    pub harness_id: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
    pub auto_approve: bool,
}

/// Information returned after an ACP session is live.
#[derive(Debug, Clone)]
pub struct AcpStartedSession {
    pub external_session_id: String,
    pub config_options: Vec<AcpConfigOption>,
    pub supports_images: bool,
}

struct LiveAcpSession {
    instance_id: u64,
    harness_id: String,
    external_session_id: String,
    cwd: PathBuf,
    supports_images: bool,
    model_option_id: String,
    thought_option_id: String,
    client: Arc<AcpClient>,
    accumulator: Arc<StdMutex<AcpTurnAccumulator>>,
    expected_close: Arc<AtomicBool>,
    mcp_token: Arc<StdMutex<Option<String>>>,
}

struct PendingAcpPermission {
    session_id: String,
    responder: AcpResponder,
}

struct GatedEventSink {
    inner: Arc<dyn EventSink>,
    closed: Arc<AtomicBool>,
}

impl EventSink for GatedEventSink {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        if !self.closed.load(Ordering::SeqCst) {
            self.inner.emit(event, payload);
        }
    }
}

/// Manages all live external ACP sessions owned by the desktop Supervisor.
#[derive(Default)]
pub struct AcpSessionManager {
    sessions: Arc<StdMutex<HashMap<String, LiveAcpSession>>>,
    pending_permissions: Arc<StdMutex<HashMap<String, PendingAcpPermission>>>,
    mcp_bridge: Arc<tokio::sync::OnceCell<Arc<AcpMcpBridge>>>,
    next_perm_id: AtomicU64,
    next_instance_id: AtomicU64,
}

impl AcpSessionManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if `session_id` currently has a live ACP process.
    pub fn is_live(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(session_id)
    }

    /// Returns the `harness_id` of a live ACP session, if any.
    pub fn harness_id_of(&self, session_id: &str) -> Option<String> {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .map(|s| s.harness_id.clone())
    }

    /// Returns the working directory of a live ACP session, if any.
    pub fn cwd_of(&self, session_id: &str) -> Option<PathBuf> {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .map(|s| s.cwd.clone())
    }

    /// Spawn and initialize an ACP session, optionally resuming via
    /// `session/load` when `resume_external_id` is provided and supported.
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
        let accumulator = Arc::new(StdMutex::new(AcpTurnAccumulator::default()));
        let expected_close = Arc::new(AtomicBool::new(false));
        let mcp_token_slot: Arc<StdMutex<Option<String>>> = Arc::new(StdMutex::new(None));
        let my_instance_id = self.next_instance_id.fetch_add(1, Ordering::Relaxed) + 1;

        let callbacks = self.build_callbacks(
            session_id,
            my_instance_id,
            spec.auto_approve,
            Arc::clone(&accumulator),
            Arc::clone(&expected_close),
            Arc::clone(&mcp_token_slot),
            Arc::clone(&sink),
            db.clone(),
        );

        let client = Arc::new(
            AcpClient::spawn(&spec.command, &spec.args, &spec.env, cwd, callbacks)
                .map_err(acp_err_to_session)?,
        );

        let startup = async {
            let init = client.initialize().await.map_err(acp_err_to_session)?;
            let supports_images = init.agent_capabilities.prompt_capabilities.image;

            let mut mcp_servers: Vec<AcpMcpServer> = Vec::new();
            if init.agent_capabilities.mcp_capabilities.http {
                if let Some(db_ref) = &db {
                    match self
                        .mcp_bridge
                        .get_or_try_init(|| async { AcpMcpBridge::start().await.map(Arc::new) })
                        .await
                    {
                        Ok(bridge) => {
                            let mcp_sink: Arc<dyn EventSink> = Arc::new(GatedEventSink {
                                inner: Arc::clone(&sink),
                                closed: Arc::clone(&expected_close),
                            });
                            let (token, server) = bridge.register(RegisteredAcpSession {
                                session_id: session_id.to_string(),
                                cwd: cwd.to_path_buf(),
                                db: Arc::clone(db_ref),
                                enabled_tools: enabled_tools.to_vec(),
                                sink: Some(mcp_sink),
                            });
                            *mcp_token_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(token);
                            mcp_servers.push(server);
                        }
                        Err(err) => {
                            crate::agent::debuglog::log(&format!(
                                "acp-mcp-bridge: failed to start for session '{session_id}': {err}"
                            ));
                        }
                    }
                }
            }

            let (external_session_id, mut config_options) = if let (Some(ext_id), true) =
                (resume_external_id, init.agent_capabilities.load_session)
            {
                match client.session_load(ext_id, cwd, mcp_servers.clone()).await {
                    Ok(loaded) => (ext_id.to_string(), loaded.config_options),
                    Err(_) => {
                        let created = client
                            .session_new(cwd, mcp_servers)
                            .await
                            .map_err(acp_err_to_session)?;
                        (created.session_id, created.config_options)
                    }
                }
            } else {
                let created = client
                    .session_new(cwd, mcp_servers)
                    .await
                    .map_err(acp_err_to_session)?;
                (created.session_id, created.config_options)
            };

            let model_option_id = config_options
                .iter()
                .find(|o| o.id == "model" || o.category.as_deref() == Some("model"))
                .map(|o| o.id.clone())
                .unwrap_or_else(|| "model".to_string());
            let thought_option_id = config_options
                .iter()
                .find(|o| o.id == "thought_level" || o.category.as_deref() == Some("thought_level"))
                .map(|o| o.id.clone())
                .unwrap_or_else(|| "thought_level".to_string());

            if !initial_model_id.is_empty() {
                let updated = client
                    .session_set_config_option(
                        &external_session_id,
                        &model_option_id,
                        initial_model_id,
                    )
                    .await
                    .map_err(acp_err_to_session)?;
                if !updated.config_options.is_empty() {
                    config_options = updated.config_options;
                }
            }
            if let Some(level) = initial_thought_level {
                if !level.is_empty() {
                    let updated = client
                        .session_set_config_option(&external_session_id, &thought_option_id, level)
                        .await
                        .map_err(acp_err_to_session)?;
                    if !updated.config_options.is_empty() {
                        config_options = updated.config_options;
                    }
                }
            }

            Ok::<_, SessionError>((
                external_session_id,
                config_options,
                supports_images,
                model_option_id,
                thought_option_id,
            ))
        };

        let (
            external_session_id,
            config_options,
            supports_images,
            model_option_id,
            thought_option_id,
        ) = match tokio::time::timeout(STARTUP_TIMEOUT, startup).await {
            Ok(Ok(res)) => res,
            Ok(Err(err)) => {
                expected_close.store(true, Ordering::SeqCst);
                unregister_mcp_token(&self.mcp_bridge, &mcp_token_slot);
                client.close_and_kill(None).await;
                return Err(err);
            }
            Err(_) => {
                expected_close.store(true, Ordering::SeqCst);
                unregister_mcp_token(&self.mcp_bridge, &mcp_token_slot);
                client.close_and_kill(None).await;
                return Err(SessionError::Io(format!(
                    "timed out starting ACP harness '{}'",
                    spec.harness_id
                )));
            }
        };

        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                session_id.to_string(),
                LiveAcpSession {
                    instance_id: my_instance_id,
                    harness_id: spec.harness_id.clone(),
                    external_session_id: external_session_id.clone(),
                    cwd: cwd.to_path_buf(),
                    supports_images,
                    model_option_id,
                    thought_option_id,
                    client,
                    accumulator,
                    expected_close,
                    mcp_token: mcp_token_slot,
                },
            );

        Ok(AcpStartedSession {
            external_session_id,
            config_options,
            supports_images,
        })
    }

    /// Send a prompt turn (text + optional images) to a live ACP session.
    pub async fn send_prompt(
        &self,
        session_id: &str,
        prompt: Vec<AcpContentBlock>,
    ) -> Result<StopReason, SessionError> {
        let (client, ext_id, accumulator) = {
            let guard = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
            let live = guard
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

        let res = client
            .session_prompt(&ext_id, prompt)
            .await
            .map_err(acp_err_to_session)?;
        Ok(map_stop_reason(&res.stop_reason))
    }

    /// Returns whether the live ACP session supports image attachments.
    pub fn supports_images(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .map(|s| s.supports_images)
            .unwrap_or(false)
    }

    /// Cancel an in-flight turn on a live ACP session.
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

    /// Forward a `session/set_config_option` call to a live ACP session.
    pub async fn set_config_option(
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

    /// Answer a pending ACP permission request; returns `true` if the request
    /// belonged to an ACP session and was resolved.
    pub fn respond_permission(
        &self,
        request_id: &str,
        outcome: &PermissionOutcome,
    ) -> Result<bool, SessionError> {
        let pending = self
            .pending_permissions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(request_id);
        let Some(pending) = pending else {
            return Ok(false);
        };
        let result = match outcome {
            PermissionOutcome::Selected { option_id, .. } => permission_selected_result(option_id),
            PermissionOutcome::Cancelled => permission_cancelled_result(),
        };
        pending
            .responder
            .respond_ok(result)
            .map_err(acp_err_to_session)?;
        Ok(true)
    }

    /// Cleanly close a live ACP session (marking it expected so `on_exit` does
    /// not emit an unexpected `agent-exited` event).
    pub async fn close(&self, session_id: &str) -> bool {
        let live = self
            .sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(session_id);
        let Some(live) = live else {
            return false;
        };
        live.expected_close.store(true, Ordering::SeqCst);
        unregister_mcp_token(&self.mcp_bridge, &live.mcp_token);

        // Clear any pending permissions for this session.
        {
            let mut guard = self
                .pending_permissions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            guard.retain(|_, p| p.session_id != session_id);
        }

        live.client
            .close_and_kill(Some(&live.external_session_id))
            .await;
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn build_callbacks(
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

        let sid_req = session_id.to_string();
        let sink_req = Arc::clone(&sink);
        let perms_req = Arc::clone(&self.pending_permissions);
        let expected_req = Arc::clone(&expected_close);
        let next_perm = Arc::new(AtomicU64::new(
            self.next_perm_id.fetch_add(1000, Ordering::Relaxed) + 1,
        ));

        let sid_exit = session_id.to_string();
        let sessions_exit = Arc::clone(&self.sessions);
        let perms_exit = Arc::clone(&self.pending_permissions);
        let mcp_bridge_exit = Arc::clone(&self.mcp_bridge);
        let mcp_token_exit = mcp_token;
        let sink_exit = sink;
        let expected_exit = expected_close;

        AcpClientCallbacks {
            on_notification: Arc::new(move |method, params| {
                if expected_notif.load(Ordering::SeqCst) || method != "session/update" {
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
                if expected_req.load(Ordering::SeqCst) {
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
                        responder,
                    },
                );
                sink_req.emit("permission-request", payload);
            }),
            on_exit: Arc::new(move |_reason| {
                unregister_mcp_token(&mcp_bridge_exit, &mcp_token_exit);
                {
                    let mut guard = sessions_exit.lock().unwrap_or_else(|p| p.into_inner());
                    if guard.get(&sid_exit).map(|s| s.instance_id) == Some(my_instance_id) {
                        guard.remove(&sid_exit);
                    }
                }

                if !expected_exit.load(Ordering::SeqCst) {
                    // Cancel any pending permission modals belonging to this session.
                    let orphan_ids: Vec<String> = {
                        let mut guard = perms_exit.lock().unwrap_or_else(|p| p.into_inner());
                        let ids: Vec<String> = guard
                            .iter()
                            .filter(|(_, p)| p.session_id == sid_exit)
                            .map(|(k, _)| k.clone())
                            .collect();
                        for id in &ids {
                            guard.remove(id);
                        }
                        ids
                    };
                    for id in orphan_ids {
                        sink_exit.emit(
                            "permission-resolved",
                            json!({ "sessionId": sid_exit, "requestId": id }),
                        );
                    }
                    sink_exit.emit(
                        "session-closed",
                        json!({ "sessionId": sid_exit, "reason": "agent-exited" }),
                    );
                }
            }),
        }
    }
}

fn unregister_mcp_token(
    bridge_cell: &tokio::sync::OnceCell<Arc<AcpMcpBridge>>,
    token_slot: &StdMutex<Option<String>>,
) {
    let token = token_slot.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let (Some(token), Some(bridge)) = (token, bridge_cell.get()) {
        bridge.unregister(&token);
    }
}

fn acp_err_to_session(err: AcpError) -> SessionError {
    match err {
        AcpError::Spawn(msg) => SessionError::Io(format!("failed to spawn ACP harness: {msg}")),
        AcpError::Rpc(rpc) => SessionError::Command {
            error: format!("ACP error ({}): {}", rpc.code, rpc.message),
        },
        other => SessionError::Io(other.to_string()),
    }
}

#[cfg(test)]
impl AcpSessionManager {
    pub(crate) fn insert_test_session(
        &self,
        session_id: &str,
        cwd: PathBuf,
        supports_images: bool,
        client: Arc<AcpClient>,
    ) {
        let my_instance_id = self.next_instance_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                session_id.to_string(),
                LiveAcpSession {
                    instance_id: my_instance_id,
                    harness_id: "test-acp".to_string(),
                    external_session_id: format!("ext-{session_id}"),
                    cwd,
                    supports_images,
                    model_option_id: "model".to_string(),
                    thought_option_id: "thought_level".to_string(),
                    client,
                    accumulator: Arc::new(StdMutex::new(AcpTurnAccumulator::default())),
                    expected_close: Arc::new(AtomicBool::new(false)),
                    mcp_token: Arc::new(StdMutex::new(None)),
                },
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[derive(Default)]
    struct CaptureSink(StdMutex<Vec<(String, Value)>>);

    impl EventSink for CaptureSink {
        fn emit(&self, event: &str, payload: Value) {
            self.0.lock().unwrap().push((event.to_string(), payload));
        }
    }

    #[tokio::test]
    async fn expected_close_suppresses_callbacks_and_scopes_on_exit_by_instance_id() {
        let mgr = AcpSessionManager::new();
        let sink = Arc::new(CaptureSink::default());
        let expected_old = Arc::new(AtomicBool::new(true));
        let cb_old = mgr.build_callbacks(
            "sess-1",
            1,
            false,
            Arc::new(StdMutex::new(AcpTurnAccumulator::default())),
            Arc::clone(&expected_old),
            Arc::new(StdMutex::new(None)),
            sink.clone(),
            None,
        );

        // Insert a NEWER instance (instance_id = 2) under the same session_id.
        let (r1, _w1) = tokio::io::duplex(64);
        let (_r2, w2) = tokio::io::duplex(64);
        let client_new = Arc::new(AcpClient::from_io(
            r1,
            w2,
            None,
            AcpClientCallbacks::default(),
        ));
        mgr.sessions.lock().unwrap().insert(
            "sess-1".to_string(),
            LiveAcpSession {
                instance_id: 2,
                harness_id: "h".to_string(),
                external_session_id: "ext-2".to_string(),
                cwd: PathBuf::from("/tmp"),
                supports_images: false,
                model_option_id: "model".to_string(),
                thought_option_id: "thought_level".to_string(),
                client: client_new,
                accumulator: Arc::new(StdMutex::new(AcpTurnAccumulator::default())),
                expected_close: Arc::new(AtomicBool::new(false)),
                mcp_token: Arc::new(StdMutex::new(None)),
            },
        );

        // Post-close notification from old instance is ignored, and stale on_exit
        // from old instance (1) does NOT evict newer instance (2) or emit events.
        (cb_old.on_notification)(
            "session/update".to_string(),
            json!({ "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "stale" } } }),
        );
        (cb_old.on_exit)(None);

        assert!(
            mgr.is_live("sess-1"),
            "stale on_exit must not evict newer instance_id"
        );
        assert!(
            sink.0.lock().unwrap().is_empty(),
            "expected close must suppress session-update and session-closed emits"
        );
    }

    #[test]
    fn gated_event_sink_suppresses_emits_after_expected_close() {
        let inner = Arc::new(CaptureSink::default());
        let closed = Arc::new(AtomicBool::new(false));
        let gated = GatedEventSink {
            inner: inner.clone(),
            closed: Arc::clone(&closed),
        };

        gated.emit("session-update", json!({ "n": 1 }));
        assert_eq!(inner.0.lock().unwrap().len(), 1);

        closed.store(true, Ordering::SeqCst);
        gated.emit("session-update", json!({ "n": 2 }));
        assert_eq!(
            inner.0.lock().unwrap().len(),
            1,
            "post-close emit through GatedEventSink must be suppressed"
        );
    }
}
