//! ACP process startup.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;
use crate::storage::Db;

use super::client::AcpClient;
use super::elicitation::drain_elicitations;
use super::manager::{
    acp_err_to_session, drain_permissions, unregister_mcp_token, AcpSessionManager, AcpSpawnSpec,
    AcpStartedSession, GatedEventSink, LiveAcpSession, PreparedAcpSession,
};
use super::mcp_bridge::{AcpMcpBridge, RegisteredAcpSession};
use super::protocol::AcpMcpServer;
use super::translate::AcpTurnAccumulator;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);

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
                                app_data_dir: self.app_data_dir.get().cloned(),
                                mail_workspace_cwd_keys: self
                                    .mail_workspace_cwd_keys
                                    .get()
                                    .cloned()
                                    .flatten(),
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

            let (external_session_id, mut config_options, _) = if let (Some(ext_id), true) =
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
            ))
        };

        let (
            external_session_id,
            config_options,
            supports_images,
            model_option_id,
            thought_option_id,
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
            execution_cwd: execution_cwd.to_path_buf(),
            model_option_id,
            thought_option_id,
            client,
            accumulator,
            expected_close,
            mcp_token: mcp_token_slot,
            turn_active,
            turn_generation,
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
                },
            );
    }
}

#[cfg(test)]
mod tests;
