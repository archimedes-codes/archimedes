//! Supervisor-side routing between native Fulcrum workers and external ACP
//! harnesses (`src-tauri/src/agent/acp/`).
//!
//! Kept as a child module of `session` so it can reach `SessionManager`'s
//! private fields without widening visibility or bloating `session/mod.rs`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::agent::acp::discovery::is_acp_model;
use crate::agent::acp::handoff::{build_handoff_preamble, DEFAULT_HANDOFF_MAX_CHARS};
use crate::agent::acp::manager::AcpSpawnSpec;
use crate::agent::acp::protocol::AcpContentBlock;
use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;
use crate::agent::harness::ModelKey;
use crate::agent::permission::PermissionOutcome;
use crate::agent::types::mint_session_id;
use crate::config::{load_settings, ExternalHarnessConfig};
use crate::types::SessionInfo;

use super::{
    native_capabilities, remembered_thinking_level, resolve_composed_model, resolve_native_model,
    synthesize_catalog_config_options, user_message_payload, validate_images, ImagePayload,
    NativeConfigState, SessionManager, StopReason,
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

    fn take_handoff_preamble(&self, session_id: &str) -> Option<String> {
        let had_pending = self
            .pending_handoffs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(session_id);
        if !had_pending {
            return None;
        }
        let db = self.driver.db.as_ref()?;
        let messages = db.messages_for(session_id).ok()?;
        build_handoff_preamble(&messages, DEFAULT_HANDOFF_MAX_CHARS)
    }

    /// Start a new session on an external ACP harness if the resolved default
    /// model belongs to one; returns `Ok(None)` when the default model is native.
    pub(super) async fn try_start_external_session(
        &self,
        cwd: &Path,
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
        let caps = native_capabilities(&model, thinking_level.as_deref());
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

        if let Some(db) = &self.driver.db {
            let _ = db.record_session(&info);
        }

        let started = self
            .acp_manager
            .start_session(
                &session_id,
                cwd,
                &spawn_spec_from(&harness),
                &model.id,
                thinking_level.as_deref(),
                None,
                Arc::clone(sink),
                self.driver.db.clone(),
            )
            .await?;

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

    /// Resume a stored session on an external ACP harness if its `harness_id`
    /// column is populated; returns `Ok(None)` for native sessions.
    pub(super) async fn try_resume_external_session(
        &self,
        session_id: &str,
        cwd: &Path,
        sink: &Arc<dyn EventSink>,
    ) -> Result<Option<SessionInfo>, SessionError> {
        let Some(db) = &self.driver.db else {
            return Ok(None);
        };
        let Some(binding) = db
            .session_harness(session_id)
            .map_err(|e| SessionError::Io(format!("failed to read session harness: {e}")))?
        else {
            return Ok(None);
        };
        let Some(harness_id) = binding.harness_id else {
            return Ok(None);
        };

        let harness = self.require_external_harness(&harness_id)?;
        let row = db
            .session(session_id)
            .map_err(|e| SessionError::Io(format!("failed to read session row: {e}")))?
            .ok_or_else(|| SessionError::NotResumable {
                id: session_id.to_string(),
            })?;

        let catalog = self.effective_catalog(None, true).await;
        let stored_caps: Value =
            serde_json::from_str(&row.capabilities_json).unwrap_or(Value::Null);
        let stored_model_key = stored_caps.get("model").and_then(Value::as_str);
        let thinking_level = stored_caps
            .get("thinkingLevel")
            .and_then(Value::as_str)
            .map(str::to_string);

        let model = stored_model_key
            .and_then(|k| resolve_composed_model(&catalog, k))
            .or_else(|| {
                catalog
                    .models
                    .iter()
                    .find(|m| m.provider == harness_id)
                    .cloned()
            })
            .ok_or_else(|| SessionError::Command {
                error: format!("no models available for external harness '{harness_id}'"),
            })?;

        let started = self
            .acp_manager
            .start_session(
                session_id,
                cwd,
                &spawn_spec_from(&harness),
                &model.id,
                thinking_level.as_deref(),
                binding.external_session_id.as_deref(),
                Arc::clone(sink),
                Some(Arc::clone(db)),
            )
            .await?;

        // If the server gave us a fresh external session id (could not load the
        // old one) and we have prior messages, mark a handoff so context carries over.
        let reloaded_same =
            binding.external_session_id.as_deref() == Some(started.external_session_id.as_str());
        if !reloaded_same {
            let _ = db.set_session_external_id(session_id, Some(&started.external_session_id));
            if db
                .messages_for(session_id)
                .map(|m| !m.is_empty())
                .unwrap_or(false)
            {
                self.pending_handoffs
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(session_id.to_string());
            }
        }

        let caps = native_capabilities(&model, thinking_level.as_deref());
        let config_options =
            synthesize_catalog_config_options(&catalog, &model, thinking_level.as_deref());

        self.with_session_entry(session_id, |state| {
            state.config_state = Some(NativeConfigState {
                model: model.clone(),
                thinking_level: thinking_level.clone(),
            });
        });

        Ok(Some(SessionInfo {
            session_id: session_id.to_string(),
            cwd: cwd.to_path_buf(),
            capabilities: caps,
            config_options,
            archived: row.archived,
            title: row.title,
            context_usage: None,
            cost_usd: row.cost_usd,
            is_subagent: row.is_subagent,
        }))
    }

    /// Route a prompt to a live (or lazily-started post-handoff) external ACP
    /// session. Returns `Ok(None)` if the session belongs to the native Fulcrum
    /// harness.
    pub(super) async fn try_send_prompt_external(
        &self,
        session_id: &str,
        text: &str,
        images: &[ImagePayload],
    ) -> Result<Option<StopReason>, SessionError> {
        let is_live_acp = self.acp_manager.is_live(session_id);
        let persisted_harness = if !is_live_acp {
            self.driver
                .db
                .as_ref()
                .and_then(|db| db.session_harness(session_id).ok().flatten())
                .and_then(|b| b.harness_id)
        } else {
            None
        };

        if !is_live_acp && persisted_harness.is_none() {
            return Ok(None);
        }

        validate_images(images)?;

        // Lazily spawn the external ACP session if a mid-session cross-harness
        // switch parked it until the next prompt.
        if !is_live_acp {
            let sink = self
                .sink
                .get()
                .cloned()
                .ok_or_else(|| SessionError::Io("event sink is not attached".to_string()))?;
            let cwd = self
                .driver
                .db
                .as_ref()
                .and_then(|db| db.session(session_id).ok().flatten())
                .map(|r| PathBuf::from(r.cwd))
                .ok_or_else(|| SessionError::UnknownSession {
                    id: session_id.to_string(),
                })?;
            self.try_resume_external_session(session_id, &cwd, &sink)
                .await?;
        }

        // Persist the user's clean message in SQLite (never the handoff preamble).
        if let Some(db) = &self.driver.db {
            let payload = user_message_payload(text, images);
            let _ = db.record_message(session_id, "user", None, &payload.to_string());
        }

        let effective_text = match self.take_handoff_preamble(session_id) {
            Some(preamble) => format!("{preamble}{text}"),
            None => text.to_string(),
        };

        let mut blocks = vec![AcpContentBlock::Text {
            text: effective_text,
        }];
        if !images.is_empty() && self.acp_manager.supports_images(session_id) {
            for img in images {
                blocks.push(AcpContentBlock::Image {
                    data: img.data.clone(),
                    mime_type: img.mime_type.clone(),
                });
            }
        }

        let stop = self.acp_manager.send_prompt(session_id, blocks).await?;
        Ok(Some(stop))
    }

    /// If a session was handed off from an external ACP harness back to native
    /// Fulcrum, ensure a live native Worker is resumed and return the handoff
    /// preamble to prepend to the prompt text (while keeping the persisted user
    /// bubble clean).
    pub(super) async fn prepare_native_after_handoff(
        &self,
        session_id: &str,
    ) -> Result<Option<String>, SessionError> {
        let has_handoff = self
            .pending_handoffs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(session_id);
        if !has_handoff {
            return Ok(None);
        }

        // Ensure a live native Worker exists if the switch closed the old backend.
        let is_live_native = self
            .with_session(session_id, |s| s.live.is_some())
            .unwrap_or(false);
        if !is_live_native {
            if let (Some(sink), Some(db)) = (self.sink.get().cloned(), &self.driver.db) {
                if let Ok(Some(row)) = db.session(session_id) {
                    let cwd = PathBuf::from(row.cwd);
                    let _ = self.resume_native_session(session_id, cwd, &sink).await?;
                }
            }
        }

        Ok(self.take_handoff_preamble(session_id))
    }

    /// Handle `set_config_option` when either the current session or the target
    /// model involves an external ACP harness. Returns `Ok(None)` for pure
    /// native-to-native changes.
    pub(super) async fn try_set_config_option_external(
        &self,
        session_id: &str,
        config_id: &str,
        value: &str,
        sink: &Arc<dyn EventSink>,
    ) -> Result<Option<Vec<Value>>, SessionError> {
        let Some(db) = &self.driver.db else {
            return Ok(None);
        };
        let Some(row) = db
            .session(session_id)
            .map_err(|e| SessionError::Io(format!("failed to read session row: {e}")))?
        else {
            return Ok(None);
        };

        let current_live_acp = self.acp_manager.harness_id_of(session_id);
        let persisted_harness = db
            .session_harness(session_id)
            .ok()
            .flatten()
            .and_then(|b| b.harness_id);
        let current_harness = current_live_acp.clone().or(persisted_harness.clone());

        let catalog = self.effective_catalog(None, true).await;

        match config_id {
            "model" => {
                let Some(key) = ModelKey::parse(value) else {
                    return Ok(None);
                };
                let Some(target_model) = catalog
                    .models
                    .iter()
                    .find(|m| m.provider == key.provider && m.id == key.id)
                    .cloned()
                else {
                    return Ok(None);
                };

                let target_harness: Option<String> = if is_acp_model(&target_model) {
                    Some(target_model.provider.clone())
                } else {
                    None
                };

                // Pure native → native: let the existing native path run untouched.
                if current_harness.is_none() && target_harness.is_none() {
                    return Ok(None);
                }

                let stored_caps: Value =
                    serde_json::from_str(&row.capabilities_json).unwrap_or(Value::Null);
                let mut current_level = self
                    .with_session(session_id, |s| {
                        s.config_state
                            .as_ref()
                            .and_then(|c| c.thinking_level.clone())
                    })
                    .flatten()
                    .or_else(|| {
                        stored_caps
                            .get("thinkingLevel")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    });

                if let Some(level) = &current_level {
                    let valid = !target_model.thinking_levels.is_empty()
                        && target_model.supports_thinking_level(level);
                    if !valid {
                        current_level = remembered_thinking_level(
                            &load_settings(&self.config_dir).default_thinking_levels,
                            &target_model,
                        );
                    }
                }

                if current_harness == target_harness {
                    // Same external ACP harness — forward live if running.
                    if current_live_acp.is_some() {
                        self.acp_manager
                            .set_config_option(session_id, "model", &target_model.id)
                            .await?;
                        if let Some(level) = &current_level {
                            let _ = self
                                .acp_manager
                                .set_config_option(session_id, "thought_level", level)
                                .await;
                        }
                    }
                } else {
                    // Cross-harness switch! Tear down the old live backend cleanly
                    // while preserving the Archimedes session row & transcript.
                    if current_live_acp.is_some() {
                        self.acp_manager.close(session_id).await;
                    } else if let Some(wm) = self.worker_manager.get() {
                        if wm.handle_for(session_id).is_some() {
                            let _ = wm.detach(session_id);
                            self.with_session_mut(session_id, |s| {
                                s.live = None;
                            });
                        }
                    }

                    db.set_session_harness(session_id, target_harness.as_deref(), None)
                        .map_err(|e| {
                            SessionError::Io(format!("failed to update session harness: {e}"))
                        })?;

                    let has_prior_messages = db
                        .messages_for(session_id)
                        .map(|m| !m.is_empty())
                        .unwrap_or(false);
                    if has_prior_messages {
                        self.pending_handoffs
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(session_id.to_string());
                    }
                }

                let caps = native_capabilities(&target_model, current_level.as_deref());
                let _ = db.update_session_capabilities(session_id, &caps.to_string());
                self.with_session_entry(session_id, |state| {
                    state.config_state = Some(NativeConfigState {
                        model: target_model.clone(),
                        thinking_level: current_level.clone(),
                    });
                });

                let options = synthesize_catalog_config_options(
                    &catalog,
                    &target_model,
                    current_level.as_deref(),
                )
                .ok_or_else(|| SessionError::Command {
                    error: "no config options available".to_string(),
                })?;
                sink.emit(
                    "session-update",
                    json!({
                        "sessionId": session_id,
                        "update": { "sessionUpdate": "config_option_update", "configOptions": options },
                    }),
                );
                Ok(Some(options))
            }
            "thought_level" => {
                if current_harness.is_none() {
                    return Ok(None);
                }
                if value.is_empty() {
                    return Err(SessionError::Command {
                        error: "a thinking level must be non-empty".to_string(),
                    });
                }
                if current_live_acp.is_some() {
                    self.acp_manager
                        .set_config_option(session_id, "thought_level", value)
                        .await?;
                }

                let stored_caps: Value =
                    serde_json::from_str(&row.capabilities_json).unwrap_or(Value::Null);
                let model = self
                    .with_session(session_id, |s| {
                        s.config_state.as_ref().map(|c| c.model.clone())
                    })
                    .flatten()
                    .or_else(|| {
                        stored_caps
                            .get("model")
                            .and_then(Value::as_str)
                            .and_then(|k| resolve_composed_model(&catalog, k))
                    })
                    .ok_or_else(|| SessionError::UnknownSession {
                        id: session_id.to_string(),
                    })?;

                let caps = native_capabilities(&model, Some(value));
                let _ = db.update_session_capabilities(session_id, &caps.to_string());
                self.with_session_entry(session_id, |state| {
                    state.config_state = Some(NativeConfigState {
                        model: model.clone(),
                        thinking_level: Some(value.to_string()),
                    });
                });

                let options = synthesize_catalog_config_options(&catalog, &model, Some(value))
                    .ok_or_else(|| SessionError::Command {
                        error: "no config options available".to_string(),
                    })?;
                sink.emit(
                    "session-update",
                    json!({
                        "sessionId": session_id,
                        "update": { "sessionUpdate": "config_option_update", "configOptions": options },
                    }),
                );
                Ok(Some(options))
            }
            _ => Ok(None),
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
        request_id: &str,
        outcome: &PermissionOutcome,
    ) -> Result<bool, SessionError> {
        self.acp_manager.respond_permission(request_id, outcome)
    }

    pub(super) async fn try_close_external(&self, session_id: &str) -> bool {
        let closed = self.acp_manager.close(session_id).await;
        if closed {
            self.pending_handoffs
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(session_id);
            if let Some(sink) = self.sink.get() {
                sink.emit(
                    "session-closed",
                    json!({ "sessionId": session_id, "reason": "user" }),
                );
            }
        }
        closed
    }
}
