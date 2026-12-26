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

use super::super::{
    native_capabilities, resolve_composed_model, synthesize_catalog_config_options,
    user_message_payload, validate_images, ImagePayload, NativeConfigState,
    SessionDirectoryContext, SessionManager, StopReason,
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
        cwd: &Path,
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
        let started = self
            .acp_manager
            .start_session_locked(
                session_id,
                cwd,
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
                identity_cwd: cwd.to_path_buf(),
                execution_cwd,
            });
        });
        Ok(Some(SessionInfo {
            session_id: session_id.to_string(),
            cwd: cwd.to_path_buf(),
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
            let cwd = self
                .driver
                .db
                .as_ref()
                .and_then(|db| db.session(session_id).ok().flatten())
                .map(|row| PathBuf::from(row.cwd))
                .ok_or_else(|| SessionError::UnknownSession {
                    id: session_id.to_string(),
                })?;
            self.try_resume_external_session_locked(session_id, &cwd, &sink)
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
        let stop = self
            .acp_manager
            .send_prompt_locked(session_id, blocks)
            .await?;
        Ok(Some(stop))
    }

    pub(crate) async fn restart_external_execution_directory(
        &self,
        session_id: &str,
        requested_dir: &Path,
        identity_dir: &Path,
        commit: impl FnOnce() -> Result<(), SessionError>,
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
        let had_pending = stored
            .get("pendingHandoff")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || self
                .pending_handoffs
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(session_id);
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
        };
        let outcome = self
            .acp_manager
            .restart_execution_directory(request, commit, |outcome| {
                if outcome.recreated && (had_messages || had_pending) {
                    self.mark_pending_handoff(session_id);
                }
            })
            .await?;
        let mut caps = with_image_capability(
            native_capabilities(&model, thinking.as_deref()),
            outcome.started.supports_images,
        );
        if (outcome.recreated && (had_messages || had_pending)) || had_pending {
            set_pending_handoff_flag(&mut caps, true);
        }
        let _ = db.update_session_capabilities(session_id, &caps.to_string());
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
        let _ = synthesize_catalog_config_options(&catalog, &model, thinking.as_deref());
        crate::agent::debuglog::log(&format!(
            "external restart: session '{}' external_id_changed={} recreated={}",
            session_id, outcome.external_id_changed, outcome.recreated
        ));
        Ok(outcome)
    }
}
