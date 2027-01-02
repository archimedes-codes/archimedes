//! Internal facade adapter for ACP resume and prompt.

use std::sync::Arc;

use serde_json::Value;

use crate::agent::acp::protocol::AcpContentBlock;
use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;
use crate::config::load_settings;
use crate::types::SessionInfo;

use super::super::{
    native_capabilities, resolve_composed_model, synthesize_catalog_config_options,
    user_message_payload, validate_images, ImagePayload, NativeConfigState, SessionManager,
    StopReason,
};
use super::{
    parse_external_capabilities, set_pending_handoff_flag, spawn_spec_from, with_image_capability,
};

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
        let stored = parse_external_capabilities(session_id, &row.capabilities_json)?;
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
        // The STORED identity cwd is both the identity and the execution
        // directory. Preserve the retired helper's canonicalization and
        // missing-directory error behavior without reading an override.
        let identity_cwd =
            std::fs::canonicalize(&row.cwd).map_err(|_| SessionError::FolderMissing {
                path: row.cwd.clone(),
            })?;
        if !identity_cwd.is_dir() {
            return Err(SessionError::FolderMissing {
                path: row.cwd.clone(),
            });
        }
        let started = self
            .acp_manager
            .start_session_locked(
                session_id,
                &identity_cwd,
                &identity_cwd,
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
        _transition: tokio::sync::OwnedMutexGuard<()>,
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
        // Claim the ACP turn BEFORE any prompt side effect: the transcript
        // DB write below and the handoff-preamble consumption must never run
        // for a prompt that loses a turn race. An overlapping prompt is
        // rejected here, before the DB write or preamble are touched.
        let claim = self.acp_manager.claim_acp_turn(session_id)?;
        if let Some(db) = &self.driver.db {
            let payload = user_message_payload(text, images);
            let _ = db.record_message(session_id, "user", None, &payload.to_string());
            let _ = db.set_session_ready(session_id, Some(false), None);
        }
        let effective_text = match self.take_handoff_preamble(session_id) {
            Some(prefix) => format!("{prefix}{text}"),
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
        let pending = self
            .acp_manager
            .send_prompt_claimed(session_id, blocks, claim)?;
        // Registration and the outbound send are complete. Release the shared
        // lifecycle guard before awaiting the ACP response: close can then
        // remove the live session and fail this request through close_and_kill.
        drop(_transition);
        let stop = pending.wait().await?;
        Ok(Some(stop))
    }
}
