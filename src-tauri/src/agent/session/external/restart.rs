//! Internal facade adapter for ACP resume, prompt, and restart.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use crate::agent::acp::protocol::AcpContentBlock;
use crate::agent::acp::restart::{AcpRestartOutcome, AcpRestartRequest};
use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;
use crate::config::load_settings;
use crate::storage::Db;
use crate::types::SessionInfo;

use super::super::directory_context::SessionDirectoryContext;
use super::super::{
    native_capabilities, resolve_composed_model, synthesize_catalog_config_options,
    user_message_payload, validate_images, ImagePayload, NativeConfigState, SessionManager,
    StopReason,
};
use super::{set_pending_handoff_flag, spawn_spec_from, with_image_capability};

pub(super) fn resume_execution_directory(
    db: &Db,
    session_id: &str,
) -> Result<PathBuf, SessionError> {
    let saved = db
        .session_execution_dir_or_identity(session_id)
        .map_err(|e| SessionError::Io(e.to_string()))?
        .ok_or_else(|| SessionError::NotResumable {
            id: session_id.to_string(),
        })?;
    let canonical = std::fs::canonicalize(&saved).map_err(|_| SessionError::FolderMissing {
        path: saved.clone(),
    })?;
    if !canonical.is_dir() {
        return Err(SessionError::FolderMissing { path: saved });
    }
    Ok(canonical)
}

impl SessionManager {
    pub(super) async fn try_resume_external_session_locked(
        &self,
        session_id: &str,
        sink: &Arc<dyn EventSink>,
    ) -> Result<Option<SessionInfo>, SessionError> {
        let Some(db) = &self.driver.db else {
            return Ok(None);
        };
        let Some(binding) = db
            .session_harness(session_id)
            .map_err(|e| SessionError::Io(e.to_string()))?
        else {
            return Ok(None);
        };
        let Some(harness_id) = binding.harness_id else {
            return Ok(None);
        };
        let harness = self.require_external_harness(&harness_id)?;
        let row = db
            .session(session_id)
            .map_err(|e| SessionError::Io(e.to_string()))?
            .ok_or_else(|| SessionError::NotResumable {
                id: session_id.to_string(),
            })?;
        let catalog = self.effective_catalog(None, true).await;
        let stored: Value = serde_json::from_str(&row.capabilities_json).unwrap_or(Value::Null);
        let model = stored
            .get("model")
            .and_then(Value::as_str)
            .and_then(|key| resolve_composed_model(&catalog, key))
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
        let thinking = stored
            .get("thinkingLevel")
            .and_then(Value::as_str)
            .map(str::to_string);
        let execution_cwd = resume_execution_directory(db, session_id)?;
        let identity_cwd = self
            .with_session(session_id, |state| {
                state
                    .directory
                    .as_ref()
                    .map(|directory| directory.identity_cwd.clone())
            })
            .flatten()
            .unwrap_or_else(|| PathBuf::from(&row.cwd));
        let started = self
            .acp_manager
            .start_session_locked(
                session_id,
                &identity_cwd,
                &execution_cwd,
                &spawn_spec_from(&harness),
                &model.id,
                thinking.as_deref(),
                binding.external_session_id.as_deref(),
                &load_settings(&self.config_dir).enabled_tools,
                Arc::clone(sink),
                Some(Arc::clone(db)),
            )
            .await?;
        let mut caps = with_image_capability(
            native_capabilities(&model, thinking.as_deref()),
            started.supports_images,
        );
        let same =
            binding.external_session_id.as_deref() == Some(started.external_session_id.as_str());
        let had_pending = stored
            .get("pendingHandoff")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !same {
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
        self.with_session_entry(session_id, |state| {
            state.config_state = Some(NativeConfigState {
                model: model.clone(),
                thinking_level: thinking.clone(),
            });
            state.directory = Some(SessionDirectoryContext {
                identity_cwd: identity_cwd.clone(),
                execution_cwd,
            });
        });
        Ok(Some(SessionInfo {
            session_id: session_id.to_string(),
            cwd: identity_cwd.clone(),
            capabilities: caps,
            config_options: synthesize_catalog_config_options(
                &catalog,
                &model,
                thinking.as_deref(),
            ),
            archived: row.archived,
            title: row.title,
            context_usage: None,
            cost_usd: row.cost_usd,
            is_subagent: row.is_subagent,
        }))
    }

    pub(super) async fn try_send_prompt_external_locked(
        &self,
        session_id: &str,
        text: &str,
        images: &[ImagePayload],
    ) -> Result<Option<StopReason>, SessionError> {
        let is_live = self.acp_manager.is_live(session_id);
        if !is_live {
            let Some(db) = &self.driver.db else {
                return Ok(None);
            };
            if db
                .session_harness(session_id)
                .ok()
                .flatten()
                .and_then(|b| b.harness_id)
                .is_none()
            {
                return Ok(None);
            }
            let sink = self
                .sink
                .get()
                .cloned()
                .ok_or_else(|| SessionError::Io("event sink is not attached".to_string()))?;
            self.try_resume_external_session_locked(session_id, &sink)
                .await?;
        }
        validate_images(images)?;
        if !images.is_empty() && !self.acp_manager.supports_images(session_id) {
            return Err(SessionError::InvalidPrompt {
                reason: "this external ACP harness does not advertise image attachment support"
                    .to_string(),
            });
        }
        if let Some(db) = &self.driver.db {
            let payload = user_message_payload(text, images);
            let _ = db.record_message(session_id, "user", None, &payload.to_string());
            let _ = db.set_session_ready(session_id, Some(false), None);
        }
        let effective_text = match self.take_handoff_preamble(session_id) {
            Some(preamble) => format!("{preamble}{text}"),
            None => text.to_string(),
        };
        let mut blocks = vec![AcpContentBlock::Text {
            text: effective_text,
        }];
        for image in images {
            blocks.push(AcpContentBlock::Image {
                data: image.data.clone(),
                mime_type: image.mime_type.clone(),
            });
        }
        let stop = {
            // Prompt setup/dispatch runs under the transition guard the
            // public `send_prompt_with_images` holds. The ACP turn itself
            // (`session/prompt`) can block indefinitely on a user-paced
            // permission prompt, so the guard is released BEFORE awaiting
            // the turn — close/cancel must be able to interrupt an active
            // ACP turn, and `close_locked` fails the in-flight prompt via
            // the client's `close_and_kill`. `turn_active` (set inside
            // `send_prompt_locked`) is what the restart primitive reads to
            // refuse a directory restart while a turn is in flight.
            //
            // The public caller (`send_prompt_with_images`) holds the guard
            // via `lock_owned` (an owned guard it drops explicitly on the
            // ACP return path). The tokio mutex is NOT reentrant, so we do
            // NOT `try_lock` here (that would fail while the caller holds
            // it). Instead `send_prompt_with_images` drops its owned guard
            // BEFORE calling into this branch, so by the time we reach here
            // the guard is free. We acquire it fresh, run the setup, and
            // drop it before the turn await.
            let guard = self.transition_guard(session_id);
            let _transition = guard.lock().await;
            let result = self
                .acp_manager
                .send_prompt_locked(session_id, blocks)
                .await;
            drop(_transition);
            result?
        };
        Ok(Some(stop))
    }

    pub(crate) async fn restart_external_execution_directory(
        &self,
        session_id: &str,
        requested_dir: &Path,
        identity_dir: &Path,
    ) -> Result<AcpRestartOutcome, SessionError> {
        // The public native facade acquires the session guard before choosing
        // the ACP branch. Move that acquisition ahead of the branch in
        // `change_execution_directory`; this internal method is locked-only.
        self.restart_external_execution_directory_locked(session_id, requested_dir, identity_dir)
            .await
    }

    async fn restart_external_execution_directory_locked(
        &self,
        session_id: &str,
        requested_dir: &Path,
        identity_dir: &Path,
    ) -> Result<AcpRestartOutcome, SessionError> {
        let db = self.driver.db.clone().ok_or_else(|| {
            SessionError::Io("an ACP session requires an attached database".to_string())
        })?;
        let row = db
            .session(session_id)
            .map_err(|e| SessionError::Io(e.to_string()))?
            .ok_or_else(|| SessionError::UnknownSession {
                id: session_id.to_string(),
            })?;
        let binding = db
            .session_harness(session_id)
            .map_err(|e| SessionError::Io(e.to_string()))?
            .ok_or_else(|| SessionError::UnknownSession {
                id: session_id.to_string(),
            })?;
        let harness_id = binding.harness_id.ok_or_else(|| SessionError::Command {
            error: "session is not backed by an external ACP harness".to_string(),
        })?;
        let harness = self.require_external_harness(&harness_id)?;
        let catalog = self.effective_catalog(None, true).await;
        let stored: Value = serde_json::from_str(&row.capabilities_json).unwrap_or(Value::Null);
        let model = stored
            .get("model")
            .and_then(Value::as_str)
            .and_then(|key| resolve_composed_model(&catalog, key))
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
        let thinking = stored
            .get("thinkingLevel")
            .and_then(Value::as_str)
            .map(str::to_string);
        let original_execution_dir = db
            .session_execution_dir(session_id)
            .map_err(|e| SessionError::Io(e.to_string()))?;
        let original_capabilities_json = row.capabilities_json.clone();
        let original_pending_handoff = stored
            .get("pendingHandoff")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || self
                .pending_handoffs
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(session_id);
        let original_directory = match self
            .with_session(session_id, |state| state.directory.clone())
            .flatten()
        {
            Some(directory) => directory,
            None => SessionDirectoryContext {
                identity_cwd: identity_dir.to_path_buf(),
                execution_cwd: resume_execution_directory(&db, session_id)?,
            },
        };
        let original_config = self
            .with_session(session_id, |state| state.config_state.clone())
            .flatten();
        let original_external_id = binding.external_session_id.clone();
        let had_pending = original_pending_handoff;
        let had_messages = db
            .messages_for(session_id)
            .map(|m| !m.is_empty())
            .unwrap_or(false);
        let request = AcpRestartRequest {
            session_id: session_id.to_string(),
            execution_cwd: requested_dir.to_path_buf(),
            identity_cwd: identity_dir.to_path_buf(),
            expected_instance_id: self.acp_manager.instance_id(session_id),
            spec: spawn_spec_from(&harness),
            initial_model_id: model.id.clone(),
            initial_thought_level: thinking.clone(),
            resume_external_id: binding.external_session_id.clone(),
            enabled_tools: load_settings(&self.config_dir).enabled_tools,
            db: Arc::clone(&db),
            original_capabilities_json: original_capabilities_json.clone(),
            original_external_id: original_external_id.clone(),
            original_execution_dir: original_execution_dir.clone(),
        };
        let outcome = match self
            .acp_manager
            .restart_execution_directory_locked(
                request,
                |outcome| {
                    let mut caps = with_image_capability(
                        native_capabilities(&model, thinking.as_deref()),
                        outcome.started.supports_images,
                    );
                    if had_pending || (outcome.recreated && (had_messages || had_pending)) {
                        set_pending_handoff_flag(&mut caps, true);
                    }
                    db.update_session_capabilities(session_id, &caps.to_string())
                        .map_err(|e| SessionError::Io(e.to_string()))?;
                    if outcome.recreated && (had_messages || had_pending) {
                        self.pending_handoffs
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(session_id.to_string());
                    }
                    Ok(())
                },
                |_| {},
            )
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                self.with_session_entry(session_id, |state| {
                    state.directory = Some(original_directory.clone());
                    state.config_state = original_config.clone();
                    if original_pending_handoff {
                        self.pending_handoffs
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(session_id.to_string());
                    } else {
                        self.pending_handoffs
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .remove(session_id);
                    }
                });
                return Err(error);
            }
        };
        self.with_session_entry(session_id, |state| {
            state.directory = Some(SessionDirectoryContext {
                identity_cwd: identity_dir.to_path_buf(),
                execution_cwd: requested_dir.to_path_buf(),
            });
            state.config_state = Some(NativeConfigState {
                model: model.clone(),
                thinking_level: thinking.clone(),
            });
        });
        crate::agent::debuglog::log(&format!(
            "external restart: session '{}' external_id_changed={} recreated={}",
            session_id, outcome.external_id_changed, outcome.recreated
        ));
        Ok(outcome)
    }
}
