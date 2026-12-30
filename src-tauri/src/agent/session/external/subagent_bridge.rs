//! ACP-parent → Archimedes subagents MCP bridge ([`SessionAcpSubagentBridge`]).
//!
//! Implements [`AcpSubagentBridge`] for non-subagent ACP sessions so
//! `list_agents` and `subagent` over the loopback MCP bridge resolve agent
//! definitions + `agentOverrides` identically to native sessions, dispatch
//! through `WorkerManager::dispatch_subagent_with_env` (supporting both native
//! Fulcrum and ACP children), and propagate parent cancellation / close
//! directly to active children.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Weak};

use archimedes_codes_harness::agents::discover_agents;
use archimedes_codes_harness::harness::launch::resolve_launch;
use archimedes_codes_harness::interactive::dispatch_params;
use archimedes_codes_harness::types::mint_session_id;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::agent::acp::mcp_bridge::AcpSubagentBridge;
use crate::agent::harness::{Model, ModelKey};
use crate::agent::host_tools::host_tool_specs;
use crate::agent::subagent::SubagentOutcome;
use crate::agent::worker::protocol::{DesktopConfig, StartEnv, StartMode, SubagentDispatchWire};
use crate::agent::worker::WorkerManager;
use crate::config::load_settings;

use super::super::{resolve_native_model, SessionManager};

impl SessionManager {
    /// Build a synthetic parent [`StartEnv`] for an ACP parent session so
    /// `WorkerManager::dispatch_subagent_with_env` can dispatch either native
    /// Fulcrum or ACP subagents using the exact same pipeline as native parents.
    pub(super) fn build_parent_env_for_acp_subagent(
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
/// `tools/call` future is dropped before completing.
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

            // Subscribe BEFORE dispatching so a parent cancel/close racing
            // dispatch still interrupts the child immediately.
            let mut parent_cancel_rx = sm.acp_manager.subscribe_parent_cancel(parent_session_id);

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
            wm.dispatch_subagent_with_env(
                parent_session_id,
                parent_env,
                wire,
                child_id.clone(),
                tx,
            );

            let outcome = tokio::select! {
                res = rx => res.map_err(|_| "subagent channel closed before completing".to_string())?,
                _ = parent_cancel_rx.changed() => {
                    wm.cancel_subagent(&child_id);
                    cancel_guard.disarm();
                    return Err("parent session was cancelled or closed".to_string());
                }
            };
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
