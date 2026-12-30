//! Supervisor-side routing between native Fulcrum workers and external ACP
//! harnesses (`src-tauri/src/agent/acp/`).

mod config;
mod restart;
mod subagent;
mod subagent_bridge;

pub(crate) use subagent_bridge::SessionAcpSubagentBridge;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::agent::acp::discovery::is_acp_model;
use crate::agent::acp::handoff::{build_handoff_preamble, DEFAULT_HANDOFF_MAX_CHARS};
use crate::agent::acp::manager::AcpSpawnSpec;
use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;
use crate::agent::permission::PermissionOutcome;
use crate::agent::types::mint_session_id;
use crate::config::{load_settings, ExternalHarnessConfig};
use crate::types::SessionInfo;

use super::{
    native_capabilities, remembered_thinking_level, resolve_native_model,
    synthesize_catalog_config_options, ImagePayload, NativeConfigState, SessionManager, StopReason,
};

fn spawn_spec_from(cfg: &ExternalHarnessConfig) -> AcpSpawnSpec {
    AcpSpawnSpec {
        harness_id: cfg.id.clone(),
        command: cfg.command.clone(),
        args: cfg.args.clone(),
        env: cfg.env.clone(),
        auto_approve: cfg.auto_approve,
    }
}

fn with_image_capability(mut caps: Value, supports_images: bool) -> Value {
    if let Some(prompt_caps) = caps
        .get_mut("promptCapabilities")
        .and_then(Value::as_object_mut)
    {
        prompt_caps.insert("image".to_string(), Value::Bool(supports_images));
    }
    caps
}

fn set_pending_handoff_flag(caps: &mut Value, pending: bool) {
    if let Some(obj) = caps.as_object_mut() {
        if pending {
            obj.insert("pendingHandoff".to_string(), Value::Bool(true));
        } else {
            obj.remove("pendingHandoff");
        }
    }
}

pub(super) fn parse_external_capabilities(
    session_id: &str,
    raw: &str,
) -> Result<serde_json::Map<String, Value>, SessionError> {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(other) => {
            let kind = match other {
                Value::Null => "null",
                Value::Bool(_) => "boolean",
                Value::Number(_) => "number",
                Value::String(_) => "string",
                Value::Array(_) => "array",
                Value::Object(_) => unreachable!(),
            };
            let msg =
                format!("session '{session_id}' has non-object capabilities_json (got {kind})");
            crate::agent::debuglog::log(&format!("external capabilities: {msg}"));
            Err(SessionError::Io(msg))
        }
        Err(err) => {
            let msg = format!("session '{session_id}' has malformed capabilities_json: {err}");
            crate::agent::debuglog::log(&format!("external capabilities: {msg}"));
            Err(SessionError::Io(msg))
        }
    }
}

impl SessionManager {
    fn find_external_harness(&self, harness_id: &str) -> Option<ExternalHarnessConfig> {
        let settings = load_settings(&self.config_dir);
        settings
            .external_harnesses
            .into_iter()
            .find(|h| h.enabled && h.id == harness_id)
    }

    fn require_external_harness(
        &self,
        harness_id: &str,
    ) -> Result<ExternalHarnessConfig, SessionError> {
        self.find_external_harness(harness_id)
            .ok_or_else(|| SessionError::Command {
                error: format!("external ACP harness '{harness_id}' is not configured or enabled"),
            })
    }

    async fn assert_unrestricted_for_external_harness(
        &self,
        session_id: &str,
    ) -> Result<(), SessionError> {
        self.assert_not_chat_session(session_id)
            .await
            .map_err(|_| SessionError::Command {
                error: "external ACP harnesses are not supported in Chat sessions".to_string(),
            })?;
        self.assert_not_task_assistant_session(session_id)
            .await
            .map_err(|_| SessionError::Command {
                error: "external ACP harnesses are not supported in Task Assistant sessions"
                    .to_string(),
            })?;
        Ok(())
    }

    fn mark_pending_handoff(&self, session_id: &str) {
        self.pending_handoffs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(session_id.to_string());
        if let Some(db) = &self.driver.db {
            if let Ok(Some(row)) = db.session(session_id) {
                if let Ok(mut map) = parse_external_capabilities(session_id, &row.capabilities_json)
                {
                    map.insert("pendingHandoff".to_string(), Value::Bool(true));
                    let _ =
                        db.update_session_capabilities(session_id, &Value::Object(map).to_string());
                }
            }
        }
    }

    fn clear_pending_handoff(&self, session_id: &str) -> bool {
        let had_in_mem = self
            .pending_handoffs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(session_id);
        let mut had_persisted = false;
        if let Some(db) = &self.driver.db {
            if let Ok(Some(row)) = db.session(session_id) {
                if let Ok(mut map) = parse_external_capabilities(session_id, &row.capabilities_json)
                {
                    if map
                        .get("pendingHandoff")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                    {
                        had_persisted = true;
                        map.remove("pendingHandoff");
                        let _ = db.update_session_capabilities(
                            session_id,
                            &Value::Object(map).to_string(),
                        );
                    }
                }
            }
        }
        had_in_mem || had_persisted
    }

    fn take_handoff_preamble(&self, session_id: &str) -> Option<String> {
        if !self.clear_pending_handoff(session_id) {
            return None;
        }
        let db = self.driver.db.as_ref()?;
        let messages = db.messages_for(session_id).ok()?;
        build_handoff_preamble(&messages, DEFAULT_HANDOFF_MAX_CHARS)
    }

    pub(super) async fn try_start_external_session(
        &self,
        cwd: &Path,
        skip_upsert_space: bool,
        sink: &Arc<dyn EventSink>,
    ) -> Result<Option<SessionInfo>, SessionError> {
        let settings = load_settings(&self.config_dir);
        let catalog = self.effective_catalog(None, true).await;
        let Ok(model) = resolve_native_model(&catalog, &settings.default_model) else {
            return Ok(None);
        };
        if !is_acp_model(&model) {
            return Ok(None);
        }
        let harness = self.require_external_harness(&model.provider)?;
        let thinking_level = remembered_thinking_level(&settings.default_thinking_levels, &model)
            .or_else(|| {
                settings
                    .default_thinking_level
                    .as_deref()
                    .filter(|l| model.supports_thinking_level(l))
                    .map(str::to_string)
            });
        let session_id = mint_session_id();
        let guard = self.transition_guard(&session_id);
        let _transition = guard.lock().await;
        let started = self
            .acp_manager
            .start_session_locked(
                &session_id,
                cwd,
                cwd,
                &spawn_spec_from(&harness),
                &model.id,
                thinking_level.as_deref(),
                None,
                &settings.enabled_tools,
                Arc::clone(sink),
                self.driver.db.clone(),
            )
            .await?;
        let caps = with_image_capability(
            native_capabilities(&model, thinking_level.as_deref()),
            started.supports_images,
        );
        let config_options =
            synthesize_catalog_config_options(&catalog, &model, thinking_level.as_deref());
        let info = SessionInfo {
            session_id: session_id.clone(),
            cwd: cwd.to_path_buf(),
            capabilities: caps,
            config_options,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        };
        self.record_session(&info, skip_upsert_space);
        if let Some(db) = &self.driver.db {
            let _ = db.set_session_harness(
                &session_id,
                Some(&harness.id),
                Some(&started.external_session_id),
            );
        }
        self.with_session_entry(&session_id, |state| {
            state.config_state = Some(NativeConfigState {
                model: model.clone(),
                thinking_level: thinking_level.clone(),
            });
        });
        Ok(Some(info))
    }

    pub(super) async fn try_resume_external_session(
        &self,
        session_id: &str,
        _cwd: &Path,
        sink: &Arc<dyn EventSink>,
    ) -> Result<Option<SessionInfo>, SessionError> {
        // The public `resume_session` facade holds the session guard. This
        // internal adapter deliberately does not acquire it again.
        self.try_resume_external_session_locked(session_id, sink)
            .await
    }

    /// Public prompt wrapper. The ACP branch takes the shared session guard
    /// before probing ACP liveness, so lifecycle changes cannot race the probe.
    /// External resume, validation, persistence and prompt setup/dispatch run
    /// under that guard; the response is awaited only after the guard is dropped
    /// so close/cancel can interrupt a turn. The native facade acquires its guard
    /// after this wrapper returns `None`.
    pub(super) async fn try_send_prompt_external(
        &self,
        session_id: &str,
        text: &str,
        images: &[ImagePayload],
    ) -> Result<Option<StopReason>, SessionError> {
        // The guard covers the ACP liveness probe as well as external resume,
        // validation, persistence and prompt dispatch. It is released before
        // the response waiter is awaited; the native facade acquires its guard
        // only after this wrapper returns `None`.
        let guard = self.transition_guard(session_id);
        let transition = guard.lock_owned().await;
        let is_acp = self.acp_manager.is_live(session_id)
            || self
                .driver
                .db
                .as_ref()
                .and_then(|db| db.session_harness(session_id).ok().flatten())
                .and_then(|binding| binding.harness_id)
                .is_some();
        if !is_acp {
            drop(transition);
            return Ok(None);
        }
        self.try_send_prompt_external_locked(session_id, text, images, transition)
            .await
    }

    pub(super) async fn prepare_native_after_handoff(
        &self,
        session_id: &str,
    ) -> Result<Option<String>, SessionError> {
        let (is_live_native, is_parked_native_handoff) = self
            .with_session(session_id, |s| (s.live.is_some(), s.parked_native_handoff))
            .unwrap_or((false, false));
        if !is_live_native && is_parked_native_handoff {
            self.assert_unrestricted_for_external_harness(session_id)
                .await?;
            if let (Some(sink), Some(db)) = (self.sink.get().cloned(), &self.driver.db) {
                if let Ok(Some(row)) = db.session(session_id) {
                    let is_native = db
                        .session_harness(session_id)
                        .ok()
                        .flatten()
                        .and_then(|b| b.harness_id)
                        .is_none();
                    if is_native {
                        let cwd = PathBuf::from(row.cwd);
                        let _ = self.resume_native_session(session_id, cwd, &sink).await?;
                    }
                }
            }
            self.with_session_mut(session_id, |s| s.parked_native_handoff = false);
        }
        Ok(self.take_handoff_preamble(session_id))
    }

    pub(super) async fn before_rewind_external(&self, session_id: &str) {
        if self.acp_manager.is_live(session_id) {
            // `rewind_session` holds the shared session guard.
            self.acp_manager.close_locked(session_id, None).await;
        }
    }

    pub(super) fn after_rewind_external(&self, session_id: &str) {
        let Some(db) = &self.driver.db else {
            return;
        };
        let is_acp = db
            .session_harness(session_id)
            .ok()
            .flatten()
            .and_then(|b| b.harness_id)
            .is_some();
        if !is_acp {
            return;
        }
        let _ = db.set_session_external_id(session_id, None);
        if db
            .messages_for(session_id)
            .map(|m| !m.is_empty())
            .unwrap_or(false)
        {
            self.mark_pending_handoff(session_id);
        } else {
            self.clear_pending_handoff(session_id);
        }
    }

    pub(super) fn try_cancel_external(&self, session_id: &str) -> Result<bool, SessionError> {
        if !self.acp_manager.is_live(session_id) {
            return Ok(false);
        }
        self.acp_manager.cancel(session_id)?;
        Ok(true)
    }

    pub(super) fn try_respond_permission_external(
        &self,
        session_id: &str,
        request_id: &str,
        outcome: &PermissionOutcome,
    ) -> Result<bool, SessionError> {
        if let Some(instance_id) = self.acp_manager.instance_id(session_id) {
            self.acp_manager
                .respond_permission_for(session_id, instance_id, request_id, outcome)
        } else {
            self.acp_manager
                .respond_permission_for_session(session_id, request_id, outcome)
        }
    }

    pub(super) fn try_respond_interactive_external(
        &self,
        session_id: &str,
        request_id: &str,
        result: &Value,
    ) -> Result<bool, SessionError> {
        if let Some(instance_id) = self.acp_manager.instance_id(session_id) {
            self.acp_manager
                .respond_elicitation_for(session_id, instance_id, request_id, result)
        } else {
            self.acp_manager
                .respond_elicitation_for_session(session_id, request_id, result)
        }
    }

    pub(super) async fn try_close_external(&self, session_id: &str) -> bool {
        // `close_session` already holds this same session guard. Use the
        // locked ACP close so the facade does not recursively acquire it.
        let closed_live = self.acp_manager.close_locked(session_id, None).await;
        let (is_live_native, has_config_state, is_parked_native_handoff) = self
            .with_session(session_id, |s| {
                (
                    s.live.is_some(),
                    s.config_state.is_some(),
                    s.parked_native_handoff,
                )
            })
            .unwrap_or((false, false, false));
        let persisted_harness =
            if !closed_live && !is_live_native && !is_parked_native_handoff && has_config_state {
                self.driver
                    .db
                    .as_ref()
                    .and_then(|db| db.session_harness(session_id).ok().flatten())
                    .and_then(|b| b.harness_id)
            } else {
                None
            };
        let is_parked_switch = !closed_live
            && !is_live_native
            && (is_parked_native_handoff || persisted_harness.is_some());
        if closed_live || is_parked_switch {
            self.with_session_mut(session_id, |s| {
                s.config_state = None;
                s.parked_native_handoff = false;
            });
            if let Some(sink) = self.sink.get() {
                sink.emit(
                    "session-closed",
                    json!({ "sessionId": session_id, "reason": "user" }),
                );
            }
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests;
