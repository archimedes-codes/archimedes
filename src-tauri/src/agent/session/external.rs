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

    /// Reject external ACP harnesses for restricted session tenants (Chat, Mail,
    /// Task Assistant, Scratchpad) whose tool allowlists / file policies cannot
    /// be enforced by an external ACP process.
    async fn assert_unrestricted_for_external_harness(
        &self,
        session_id: &str,
    ) -> Result<(), SessionError> {
        self.assert_not_chat_session(session_id)
            .await
            .map_err(|_| SessionError::Command {
                error: "external ACP harnesses are not supported in Chat sessions".to_string(),
            })?;
        self.assert_not_mail_session(session_id)
            .await
            .map_err(|_| SessionError::Command {
                error: "external ACP harnesses are not supported in Mail sessions".to_string(),
            })?;
        self.assert_not_task_assistant_session(session_id)
            .await
            .map_err(|_| SessionError::Command {
                error: "external ACP harnesses are not supported in Task Assistant sessions"
                    .to_string(),
            })?;
        self.assert_not_scratchpad_session(session_id)
            .await
            .map_err(|_| SessionError::Command {
                error: "external ACP harnesses are not supported in Scratchpad sessions"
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
                let mut caps: Value =
                    serde_json::from_str(&row.capabilities_json).unwrap_or_else(|_| json!({}));
                set_pending_handoff_flag(&mut caps, true);
                let _ = db.update_session_capabilities(session_id, &caps.to_string());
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
                let mut caps: Value =
                    serde_json::from_str(&row.capabilities_json).unwrap_or(Value::Null);
                if caps
                    .get("pendingHandoff")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    had_persisted = true;
                    set_pending_handoff_flag(&mut caps, false);
                    let _ = db.update_session_capabilities(session_id, &caps.to_string());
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

        // Use the shared recording path so the Space row and its trust defaults
        // are created/touched alongside the session row.
        self.record_session(&info, false);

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

        let mut caps = with_image_capability(
            native_capabilities(&model, thinking_level.as_deref()),
            started.supports_images,
        );
        let reloaded_same =
            binding.external_session_id.as_deref() == Some(started.external_session_id.as_str());
        let had_pending = stored_caps
            .get("pendingHandoff")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !reloaded_same {
            let _ = db.set_session_external_id(session_id, Some(&started.external_session_id));
            if had_pending
                || db
                    .messages_for(session_id)
                    .map(|m| !m.is_empty())
                    .unwrap_or(false)
            {
                set_pending_handoff_flag(&mut caps, true);
                self.pending_handoffs
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(session_id.to_string());
            }
        } else if had_pending {
            set_pending_handoff_flag(&mut caps, true);
        }

        let _ = db.update_session_capabilities(session_id, &caps.to_string());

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

        // Refuse unsupported image attachments BEFORE saving the user message
        // rather than silently dropping them.
        if !images.is_empty() && !self.acp_manager.supports_images(session_id) {
            return Err(SessionError::InvalidPrompt {
                reason: "this external ACP harness does not advertise image attachment support"
                    .to_string(),
            });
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
        for img in images {
            blocks.push(AcpContentBlock::Image {
                data: img.data.clone(),
                mime_type: img.mime_type.clone(),
            });
        }

        let stop = self.acp_manager.send_prompt(session_id, blocks).await?;
        Ok(Some(stop))
    }

    /// If a session was handed off (or empty-switched) from an external ACP
    /// harness back to native Fulcrum, ensure a live native Worker is resumed
    /// and return any handoff preamble to prepend ONLY to the Worker prompt.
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
            self.with_session_mut(session_id, |s| {
                s.parked_native_handoff = false;
            });
        }

        Ok(self.take_handoff_preamble(session_id))
    }

    /// Close any live ACP process before a rewind truncates SQLite messages.
    pub(super) async fn before_rewind_external(&self, session_id: &str) {
        if self.acp_manager.is_live(session_id) {
            self.acp_manager.close(session_id).await;
        }
    }

    /// After SQLite messages are rewound, clear any external ACP session id so
    /// the next prompt starts a fresh ACP conversation seeded only from the
    /// surviving messages.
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

                // Restricted tenants (Chat, Mail, Task Assistant, Scratchpad)
                // cannot enforce their tool/file policies through an external
                // ACP process.
                if target_harness.is_some() {
                    self.assert_unrestricted_for_external_harness(session_id)
                        .await?;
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

                let mut caps = native_capabilities(&target_model, current_level.as_deref());
                let mut mark_handoff = false;

                if current_harness == target_harness {
                    // Same external ACP harness — forward live if running.
                    if current_live_acp.is_some() {
                        self.acp_manager
                            .set_config_option(session_id, "model", &target_model.id)
                            .await?;
                        if let Some(level) = &current_level {
                            self.acp_manager
                                .set_config_option(session_id, "thought_level", level)
                                .await?;
                        }
                        caps = with_image_capability(
                            caps,
                            self.acp_manager.supports_images(session_id),
                        );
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
                        mark_handoff = true;
                        set_pending_handoff_flag(&mut caps, true);
                    }
                }

                let _ = db.update_session_capabilities(session_id, &caps.to_string());
                if mark_handoff {
                    self.pending_handoffs
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .insert(session_id.to_string());
                }
                self.with_session_entry(session_id, |state| {
                    state.config_state = Some(NativeConfigState {
                        model: target_model.clone(),
                        thinking_level: current_level.clone(),
                    });
                    state.parked_native_handoff =
                        current_harness != target_harness && target_harness.is_none();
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

                let mut caps = native_capabilities(&model, Some(value));
                if current_live_acp.is_some() {
                    caps =
                        with_image_capability(caps, self.acp_manager.supports_images(session_id));
                }
                if stored_caps
                    .get("pendingHandoff")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    set_pending_handoff_flag(&mut caps, true);
                }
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
        let closed_live = self.acp_manager.close(session_id).await;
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
        // Also handle a parked post-switch session (neither Worker nor ACP is
        // currently running, waiting for the next prompt) without touching
        // unrelated stopped restricted sessions.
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
mod tests {
    use super::*;
    use crate::agent::harness::{Model, DEFAULT_CONTEXT_WINDOW};
    use crate::storage::Db;
    use tempfile::TempDir;

    fn dummy_model() -> Model {
        Model {
            id: "m1".to_string(),
            provider: "p1".to_string(),
            base_url: "http://localhost".to_string(),
            api_key: String::new(),
            context_window: DEFAULT_CONTEXT_WINDOW,
            cost_per_mtok_in: 0.0,
            cost_per_mtok_out: 0.0,
            supports_tools: true,
            supports_thinking: false,
            thinking_levels: vec![],
            api: None,
        }
    }

    #[tokio::test]
    async fn prepare_native_after_handoff_requires_parked_flag_and_rejects_chat() {
        let dir = TempDir::new().unwrap();
        let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
        let mut mgr = SessionManager::new(dir.path().to_path_buf());
        mgr.attach_db(Arc::clone(&db));

        // 1. Stopped native session with config_state but parked_native_handoff = false:
        // must NOT attempt resume_native_session (which would fail without WorkerManager).
        mgr.with_session_entry("stopped-native", |s| {
            s.config_state = Some(NativeConfigState {
                model: dummy_model(),
                thinking_level: None,
            });
            s.parked_native_handoff = false;
        });
        assert!(mgr
            .prepare_native_after_handoff("stopped-native")
            .await
            .unwrap()
            .is_none());

        // 2. Chat session with parked_native_handoff = true: defense-in-depth rejects it.
        let chat_info = SessionInfo {
            session_id: "chat-1".to_string(),
            cwd: dir.path().to_path_buf(),
            capabilities: json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        };
        db.record_session(&chat_info).unwrap();
        db.record_chat_session("chat-1").unwrap();
        mgr.with_session_entry("chat-1", |s| {
            s.parked_native_handoff = true;
        });
        let err = mgr
            .prepare_native_after_handoff("chat-1")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Chat sessions"));
    }

    #[tokio::test]
    async fn try_close_external_respects_parked_flag_and_ignores_stopped_native() {
        let dir = TempDir::new().unwrap();
        let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
        let mut mgr = SessionManager::new(dir.path().to_path_buf());
        mgr.attach_db(Arc::clone(&db));

        mgr.with_session_entry("stopped-native", |s| {
            s.config_state = Some(NativeConfigState {
                model: dummy_model(),
                thinking_level: None,
            });
        });
        assert!(!mgr.try_close_external("stopped-native").await);

        mgr.with_session_entry("parked-native", |s| {
            s.config_state = Some(NativeConfigState {
                model: dummy_model(),
                thinking_level: None,
            });
            s.parked_native_handoff = true;
        });
        assert!(mgr.try_close_external("parked-native").await);
        assert_eq!(
            mgr.with_session("parked-native", |s| (
                s.config_state.is_some(),
                s.parked_native_handoff
            )),
            Some((false, false))
        );
    }
}
