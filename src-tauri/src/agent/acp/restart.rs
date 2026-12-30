//! ACP process startup and execution-directory restart (plan §4.4–§4.8).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;
use crate::storage::Db;

use super::client::AcpClient;
use super::elicitation::drain_elicitations;
use super::manager::{
    acp_err_to_session, drain_permissions, unregister_mcp_token, AcpSessionManager,
    AcpSessionSnapshot, AcpSpawnSpec, AcpStartedSession, GatedEventSink, LiveAcpSession,
    PreparedAcpSession,
};
use super::mcp_bridge::{AcpMcpBridge, RegisteredAcpSession};
use super::protocol::AcpMcpServer;
use super::translate::AcpTurnAccumulator;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);

pub(crate) struct AcpRestartRequest {
    pub session_id: String,
    pub execution_cwd: PathBuf,
    pub identity_cwd: PathBuf,
    pub expected_instance_id: Option<u64>,
    pub spec: AcpSpawnSpec,
    pub initial_model_id: String,
    pub initial_thought_level: Option<String>,
    pub resume_external_id: Option<String>,
    pub enabled_tools: Vec<String>,
    pub original_capabilities_json: String,
    pub original_external_id: Option<String>,
    pub original_execution_dir: Option<String>,
    pub db: Arc<Db>,
}

#[derive(Debug)]
pub(crate) struct AcpRestartOutcome {
    pub started: AcpStartedSession,
    pub external_id_changed: bool,
    pub recreated: bool,
}

impl AcpSessionManager {
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn start_session_locked(
        &self,
        session_id: &str,
        identity_cwd: &Path,
        execution_cwd: &Path,
        spec: &AcpSpawnSpec,
        initial_model_id: &str,
        initial_thought_level: Option<&str>,
        resume_external_id: Option<&str>,
        enabled_tools: &[String],
        sink: Arc<dyn EventSink>,
        db: Option<Arc<Db>>,
    ) -> Result<AcpStartedSession, SessionError> {
        let prepared = self
            .prepare_session(
                session_id,
                identity_cwd,
                execution_cwd,
                spec,
                initial_model_id,
                initial_thought_level,
                resume_external_id,
                enabled_tools,
                sink,
                db,
            )
            .await?;
        let started = prepared.started.clone();
        self.install_prepared(session_id, prepared);
        Ok(started)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn start_session_at(
        &self,
        session_id: &str,
        identity_cwd: &Path,
        execution_cwd: &Path,
        spec: &AcpSpawnSpec,
        initial_model_id: &str,
        initial_thought_level: Option<&str>,
        resume_external_id: Option<&str>,
        enabled_tools: &[String],
        sink: Arc<dyn EventSink>,
        db: Option<Arc<Db>>,
    ) -> Result<AcpStartedSession, SessionError> {
        let guard = self.transition_guard(session_id);
        let _transition = guard.lock().await;
        self.start_session_locked(
            session_id,
            identity_cwd,
            execution_cwd,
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

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn start_subagent_session(
        &self,
        session_id: &str,
        identity_cwd: &Path,
        execution_cwd: &Path,
        spec: &AcpSpawnSpec,
        initial_model_id: &str,
        initial_thought_level: Option<&str>,
        enabled_tools: &[String],
        sink: Arc<dyn EventSink>,
        db: Option<Arc<Db>>,
    ) -> Result<AcpStartedSession, SessionError> {
        let guard = self.transition_guard(session_id);
        let _transition = guard.lock().await;
        let prepared = self
            .prepare_session_inner(
                session_id,
                identity_cwd,
                execution_cwd,
                spec,
                initial_model_id,
                initial_thought_level,
                None,
                true,
                true,
                enabled_tools,
                sink,
                db,
            )
            .await?;
        let started = prepared.started.clone();
        self.install_prepared(session_id, prepared);
        Ok(started)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn prepare_session(
        &self,
        session_id: &str,
        identity_cwd: &Path,
        execution_cwd: &Path,
        spec: &AcpSpawnSpec,
        initial_model_id: &str,
        initial_thought_level: Option<&str>,
        resume_external_id: Option<&str>,
        enabled_tools: &[String],
        sink: Arc<dyn EventSink>,
        db: Option<Arc<Db>>,
    ) -> Result<PreparedAcpSession, SessionError> {
        self.prepare_session_inner(
            session_id,
            identity_cwd,
            execution_cwd,
            spec,
            initial_model_id,
            initial_thought_level,
            resume_external_id,
            true,
            false,
            enabled_tools,
            sink,
            db,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn prepare_session_inner(
        &self,
        session_id: &str,
        identity_cwd: &Path,
        execution_cwd: &Path,
        spec: &AcpSpawnSpec,
        initial_model_id: &str,
        initial_thought_level: Option<&str>,
        resume_external_id: Option<&str>,
        recreate_on_load_failure: bool,
        is_subagent: bool,
        enabled_tools: &[String],
        sink: Arc<dyn EventSink>,
        db: Option<Arc<Db>>,
    ) -> Result<PreparedAcpSession, SessionError> {
        let accumulator = Arc::new(StdMutex::new(AcpTurnAccumulator::default()));
        let expected_close = Arc::new(AtomicBool::new(false));
        let turn_active = Arc::new(AtomicBool::new(false));
        let turn_generation = Arc::new(AtomicU64::new(0));
        let mcp_token_slot: Arc<StdMutex<Option<String>>> = Arc::new(StdMutex::new(None));
        let instance_id = self.next_instance_id.fetch_add(1, Ordering::Relaxed) + 1;
        let callbacks = self.build_callbacks(
            session_id,
            instance_id,
            spec.auto_approve,
            Arc::clone(&accumulator),
            Arc::clone(&expected_close),
            Arc::clone(&mcp_token_slot),
            Arc::clone(&sink),
            db.clone(),
        );
        let client = Arc::new(
            AcpClient::spawn(
                &spec.command,
                &spec.args,
                &spec.env,
                execution_cwd,
                callbacks,
            )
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
                            let subagent_bridge = if is_subagent {
                                None
                            } else {
                                self.subagent_bridge.get().cloned()
                            };
                            let (token, server) = bridge.register(RegisteredAcpSession {
                                session_id: session_id.to_string(),
                                identity_cwd: identity_cwd.to_path_buf(),
                                execution_cwd: execution_cwd.to_path_buf(),
                                db: Arc::clone(db_ref),
                                enabled_tools: enabled_tools.to_vec(),
                                sink: Some(mcp_sink),
                                is_subagent,
                                subagent_bridge,
                            });
                            *mcp_token_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(token);
                            mcp_servers.push(server);
                        }
                        Err(err) => crate::agent::debuglog::log(&format!(
                            "acp-mcp-bridge: failed to start for session '{session_id}': {err}"
                        )),
                    }
                }
            }

            let (external_session_id, mut config_options, recreated) = if let (Some(ext_id), true) =
                (resume_external_id, init.agent_capabilities.load_session)
            {
                match client
                    .session_load(ext_id, execution_cwd, mcp_servers.clone())
                    .await
                {
                    Ok(loaded) => (ext_id.to_string(), loaded.config_options, false),
                    Err(error) if !recreate_on_load_failure => {
                        return Err(acp_err_to_session(error));
                    }
                    Err(_) => {
                        let created = client
                            .session_new(execution_cwd, mcp_servers)
                            .await
                            .map_err(acp_err_to_session)?;
                        (created.session_id, created.config_options, true)
                    }
                }
            } else {
                let created = client
                    .session_new(execution_cwd, mcp_servers)
                    .await
                    .map_err(acp_err_to_session)?;
                (created.session_id, created.config_options, true)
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
            if let Some(level) = initial_thought_level.filter(|level| !level.is_empty()) {
                let updated = client
                    .session_set_config_option(&external_session_id, &thought_option_id, level)
                    .await
                    .map_err(acp_err_to_session)?;
                if !updated.config_options.is_empty() {
                    config_options = updated.config_options;
                }
            }
            Ok::<_, SessionError>((
                external_session_id,
                config_options,
                supports_images,
                model_option_id,
                thought_option_id,
                recreated,
            ))
        };

        let (
            external_session_id,
            config_options,
            supports_images,
            model_option_id,
            thought_option_id,
            recreated,
        ) = match tokio::time::timeout(STARTUP_TIMEOUT, startup).await {
            Ok(Ok(result)) => result,
            Ok(Err(error)) => {
                expected_close.store(true, Ordering::SeqCst);
                drain_permissions(&self.pending_permissions, session_id, instance_id);
                drain_elicitations(&self.pending_elicitations, session_id, instance_id);
                unregister_mcp_token(&self.mcp_bridge, &mcp_token_slot);
                client.close_and_kill(None).await;
                return Err(error);
            }
            Err(_) => {
                expected_close.store(true, Ordering::SeqCst);
                drain_permissions(&self.pending_permissions, session_id, instance_id);
                drain_elicitations(&self.pending_elicitations, session_id, instance_id);
                unregister_mcp_token(&self.mcp_bridge, &mcp_token_slot);
                client.close_and_kill(None).await;
                return Err(SessionError::Io(format!(
                    "timed out starting ACP harness '{}'",
                    spec.harness_id
                )));
            }
        };

        Ok(PreparedAcpSession {
            started: AcpStartedSession {
                external_session_id,
                config_options,
                supports_images,
            },
            instance_id,
            harness_id: spec.harness_id.clone(),
            identity_cwd: identity_cwd.to_path_buf(),
            execution_cwd: execution_cwd.to_path_buf(),
            model_option_id,
            thought_option_id,
            client,
            accumulator,
            expected_close,
            mcp_token: mcp_token_slot,
            turn_active,
            turn_generation,
            recreated,
            sink,
        })
    }

    pub(crate) fn install_prepared(&self, session_id: &str, prepared: PreparedAcpSession) {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                session_id.to_string(),
                LiveAcpSession {
                    instance_id: prepared.instance_id,
                    harness_id: prepared.harness_id,
                    external_session_id: prepared.started.external_session_id.clone(),
                    identity_cwd: prepared.identity_cwd,
                    execution_cwd: prepared.execution_cwd,
                    supports_images: prepared.started.supports_images,
                    model_option_id: prepared.model_option_id,
                    thought_option_id: prepared.thought_option_id,
                    client: prepared.client,
                    accumulator: prepared.accumulator,
                    expected_close: prepared.expected_close,
                    mcp_token: prepared.mcp_token,
                    turn_active: prepared.turn_active,
                    turn_generation: prepared.turn_generation,
                    sink: prepared.sink,
                },
            );
    }

    pub(crate) async fn restart_execution_directory_locked(
        &self,
        request: AcpRestartRequest,
        commit: impl FnOnce(&AcpRestartOutcome) -> Result<(), SessionError>,
        after_install: impl FnOnce(&AcpRestartOutcome),
    ) -> Result<AcpRestartOutcome, SessionError> {
        // The caller holds the shared SessionManager transition guard. This
        // locked primitive never acquires another transition mutex.
        let instance_id = request
            .expected_instance_id
            .or_else(|| self.instance_id(&request.session_id))
            .ok_or_else(|| SessionError::UnknownSession {
                id: request.session_id.clone(),
            })?;
        let old = self
            .snapshot(&request.session_id)
            .filter(|snapshot| snapshot.instance_id == instance_id)
            .ok_or_else(|| SessionError::UnknownSession {
                id: request.session_id.clone(),
            })?;
        if old.expected_close || old.turn_active {
            return Err(SessionError::Command {
                error: "cannot restart a closing or active ACP session".to_string(),
            });
        }
        if self.has_pending_permission(&request.session_id, instance_id)
            || self.has_pending_elicitation(&request.session_id, instance_id)
        {
            return Err(SessionError::Command {
                error: "cannot restart ACP session with a pending permission".to_string(),
            });
        }

        // Prepare-first replacement. ACP permits a NEW process to register its
        // own external session while the old one is still live: the MCP bridge
        // keys registrations by a fresh per-session Bearer token (not by
        // session_id), and the `sessions` map swap happens only at
        // `install_prepared` AFTER the replacement has fully started. The old
        // incarnation is closed only AFTER the replacement accepts, so a
        // preparation failure leaves the original process running — rollback
        // then only restores persisted state (external id, capabilities,
        // execution directory), never resurrecting a killed process.
        let prepared = match self
            .prepare_session_inner(
                &request.session_id,
                &request.identity_cwd,
                &request.execution_cwd,
                &request.spec,
                &request.initial_model_id,
                request.initial_thought_level.as_deref(),
                request.resume_external_id.as_deref(),
                false,
                false,
                &request.enabled_tools,
                Arc::clone(&old.sink),
                Some(Arc::clone(&request.db)),
            )
            .await
        {
            Ok(prepared) => prepared,
            Err(error) => {
                // A preparation failure must NOT silently create a
                // replacement external session: the original incarnation is
                // still live (we have not closed it), so rollback only
                // restores the persisted side-table values. No cosmetic
                // persistence or event occurs on this failure path.
                let mut errors = vec![format!("replacement failed: {error}")];
                errors.extend(self.rollback_persisted_only(&request).await);
                return Err(SessionError::Command {
                    error: errors.join("; "),
                });
            }
        };

        let recreated = prepared.recreated;
        let external_id_changed = prepared.started.external_session_id != old.external_session_id;
        if external_id_changed {
            if let Err(error) = request.db.set_session_external_id(
                &request.session_id,
                Some(&prepared.started.external_session_id),
            ) {
                let mut errors = vec![format!("external-id persistence failed: {error}")];
                errors.extend(self.rollback_restart(&request, &old, Some(prepared)).await);
                return Err(SessionError::Command {
                    error: errors.join("; "),
                });
            }
        }

        if let Err(error) = request.db.set_session_execution_dir(
            &request.session_id,
            &request.execution_cwd.to_string_lossy(),
        ) {
            let mut errors = vec![format!("execution-directory persistence failed: {error}")];
            errors.extend(self.rollback_restart(&request, &old, Some(prepared)).await);
            return Err(SessionError::Command {
                error: errors.join("; "),
            });
        }

        // Capability state, the external id, and the execution-directory write
        // are one logical transaction. The closure receives the completed
        // restart outcome so it can persist the capabilities the replacement
        // actually advertised; any failure discards it and restores the old
        // incarnation.
        let outcome = AcpRestartOutcome {
            started: prepared.started.clone(),
            external_id_changed,
            recreated,
        };
        if let Err(error) = commit(&outcome) {
            let mut errors = vec![format!("commit failed: {error}")];
            errors.extend(self.rollback_restart(&request, &old, Some(prepared)).await);
            return Err(SessionError::Command {
                error: errors.join("; "),
            });
        }

        // The replacement has fully started and all persistence has
        // committed. Only NOW close the old incarnation and swap the live
        // registration. The old process is killed, not restored — rollback
        // after this point recreates/reloads a fresh process and the error
        // message says so.
        if !self
            .close_locked(&request.session_id, Some(instance_id))
            .await
        {
            // The old session was already gone (e.g. its process exited on
            // its own between the snapshot and now). The replacement is
            // fully prepared and persisted; install it rather than failing.
            crate::agent::debuglog::log(&format!(
                "acp restart: session '{}' old incarnation already gone; installing replacement",
                request.session_id
            ));
        }

        crate::agent::debuglog::log(&format!(
            "acp restart: session '{}' recreated={} external_id_changed={}",
            request.session_id, recreated, external_id_changed
        ));
        self.install_prepared(&request.session_id, prepared);
        after_install(&outcome);
        Ok(outcome)
    }

    /// Roll back ONLY the persisted side-table values (external id,
    /// capabilities, execution directory) after a PREPARATION failure. The
    /// original live incarnation was never closed on this path, so there is
    /// nothing to recreate — no process is killed or restored. No cosmetic
    /// persistence or event occurs: the values written are the ORIGINAL
    /// ones, restoring the exact pre-change state.
    async fn rollback_persisted_only(&self, request: &AcpRestartRequest) -> Vec<String> {
        let mut errors = Vec::new();
        if let Err(error) = request
            .db
            .set_session_external_id(&request.session_id, request.original_external_id.as_deref())
        {
            errors.push(format!("external-id rollback failed: {error}"));
        }
        if let Err(error) = request
            .db
            .update_session_capabilities(&request.session_id, &request.original_capabilities_json)
        {
            errors.push(format!("capabilities rollback failed: {error}"));
        }
        if let Some(original) = request.original_execution_dir.as_deref() {
            if let Err(error) = request
                .db
                .set_session_execution_dir(&request.session_id, original)
            {
                errors.push(format!("execution-directory rollback failed: {error}"));
            }
        } else if let Err(error) = request.db.clear_session_execution_dir(&request.session_id) {
            errors.push(format!("execution-directory rollback failed: {error}"));
        }
        errors
    }

    async fn rollback_restart(
        &self,
        request: &AcpRestartRequest,
        old: &AcpSessionSnapshot,
        prepared: Option<PreparedAcpSession>,
    ) -> Vec<String> {
        let mut errors = Vec::new();
        if let Some(prepared) = prepared {
            self.discard_prepared(&request.session_id, &prepared).await;
        }
        if let Err(error) = request
            .db
            .set_session_external_id(&request.session_id, request.original_external_id.as_deref())
        {
            errors.push(format!("external-id rollback failed: {error}"));
        }
        if let Err(error) = request
            .db
            .update_session_capabilities(&request.session_id, &request.original_capabilities_json)
        {
            errors.push(format!("capabilities rollback failed: {error}"));
        }
        if let Some(original) = request.original_execution_dir.as_deref() {
            if let Err(error) = request
                .db
                .set_session_execution_dir(&request.session_id, original)
            {
                errors.push(format!("execution-directory rollback failed: {error}"));
            }
        } else if let Err(error) = request.db.clear_session_execution_dir(&request.session_id) {
            errors.push(format!("execution-directory rollback failed: {error}"));
        }
        if let Err(rollback) = self.restore_old(request, old).await {
            errors.push(format!("rollback failed: {rollback}"));
        }
        errors
    }

    async fn discard_prepared(&self, session_id: &str, prepared: &PreparedAcpSession) {
        prepared.expected_close.store(true, Ordering::SeqCst);
        unregister_mcp_token(&self.mcp_bridge, &prepared.mcp_token);
        drain_permissions(&self.pending_permissions, session_id, prepared.instance_id);
        drain_elicitations(&self.pending_elicitations, session_id, prepared.instance_id);
        prepared.client.close_and_kill(None).await;
    }

    async fn restore_old(
        &self,
        request: &AcpRestartRequest,
        old: &AcpSessionSnapshot,
    ) -> Result<(), SessionError> {
        self.prepare_session_inner(
            &request.session_id,
            &old.identity_cwd,
            &old.execution_cwd,
            &request.spec,
            &request.initial_model_id,
            request.initial_thought_level.as_deref(),
            Some(old.external_session_id.as_str()),
            false,
            false,
            &request.enabled_tools,
            Arc::clone(&old.sink),
            Some(Arc::clone(&request.db)),
        )
        .await
        .map(|prepared| {
            let started = prepared.started.clone();
            self.install_prepared(&request.session_id, prepared);
            started
        })
        .map(|_| ())
    }
}

/// The test-only guarding entry point. Kept in the `#[cfg(test)] mod tests`
/// child (declared at the bottom of this file, at brace depth 0) rather than as
/// a `#[cfg(test)]` method inside the production `impl AcpSessionManager`
/// block: the layering census refuses a `#[cfg(test)]` attribute met at brace
/// depth 1, and every live test attribute in `agent/` sits at depth 0.
#[cfg(test)]
impl AcpSessionManager {
    pub(crate) async fn restart_execution_directory(
        &self,
        request: AcpRestartRequest,
        commit: impl FnOnce(&AcpRestartOutcome) -> Result<(), SessionError>,
        after_install: impl FnOnce(&AcpRestartOutcome),
    ) -> Result<AcpRestartOutcome, SessionError> {
        let guard = self.transition_guard(&request.session_id);
        let _transition = guard.try_lock().map_err(|_| SessionError::Command {
            error: "cannot restart ACP session while another transition is in flight".to_string(),
        })?;
        self.restart_execution_directory_locked(request, commit, after_install)
            .await
    }
}

#[cfg(test)]
mod tests;
