//! The session execution-directory facade (B3 / plan §4.1–4.3).
//!
//! ONE public entry point — [`SessionManager::change_execution_directory`] —
//! changes where a native Worker session EXECUTES without touching its Space
//! IDENTITY. The identity cwd (`sessions.cwd`, `SessionInfo.cwd`, Space
//! upserts, Lever sync) never moves; only the Worker envelope's
//! `execution_cwd` and the retained [`SessionDirectoryContext`] do.
//!
//! The restart ordering (plan §4.3 / contract 13):
//!
//! 1. Claim the per-session transition guard (shared with send / close /
//!    rewind / idle across the whole async operation).
//! 2. Refuse while a turn is in flight, a modal is open, or an active
//!    subagent drive exists.
//! 3. Temporarily clear `SessionState.live` so the old expected `Exited`
//!    is a no-op, retaining the old row / configuration for rollback.
//! 4. Detach the old Worker DIRECTLY (`take_worker`, not the background
//!    `detach_worker` reap path).
//! 5. Retire the old incarnation in the pump FIRST — the pump carries a
//!    generation token; once the entry is gone the old pump delivers
//!    NOTHING (not even a trailing frame). Then await / kill the old
//!    exit with a bounded timeout.
//! 6. Only after the old exit is settled, spawn / `wait_ready` /
//!    `start_pump` / `send_start` / insert the replacement `WorkerEntry`
//!    at the requested directory with a FRESH incarnation.
//! 7. Persist through C1 (`set_session_execution_dir`) ONLY after the
//!    new incarnation accepts, then emit exactly one accepted event.
//!
//! On failure: no C1 write, no accepted event, and the old configuration
//! is restored (reattach the retained old `StartEnv`); rollback errors
//! are reported combined with the replacement error.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;
use crate::agent::worker::client::WorkerHandle;
use crate::agent::worker::protocol::{StartEnv, StartMode};

use super::config_options::resolve_native_model;
use super::directory_context::SessionDirectoryContext;
use super::overrides::resolve_override_thinking_level;
use super::{
    resolve_composed_model, LiveWorkerSession, NativeConfigState, SessionManager,
    SessionStartOverrides,
};

/// Bounded wait for the old Worker's process exit during a restart.
const EXIT_TIMEOUT: Duration = Duration::from_secs(3);

/// The old Worker's detached parts, retained for rollback.
struct OldWorker {
    handle: WorkerHandle,
    env: StartEnv,
    pump_generation: u64,
    pump_task: Option<tokio::task::JoinHandle<()>>,
}

/// Everything the facade retains about a session before the restart, so
/// a failure can put the old configuration back exactly.
struct RetainedSession {
    live: Option<LiveWorkerSession>,
    overrides: Option<SessionStartOverrides>,
    config: Option<NativeConfigState>,
    enabled_tools: Option<Vec<String>>,
    directories: SessionDirectoryContext,
    pending_handoff: bool,
}

impl SessionManager {
    /// Change the accepted native execution directory. Identity cwd
    /// remains the stored session cwd; only the Worker envelope and the
    /// retained context move. Emits exactly one `session-execution-directory`
    /// event through `sink` after the C1 write; on failure writes no C1
    /// row, emits no event, and restores the old incarnation.
    pub async fn change_execution_directory(
        &self,
        session_id: &str,
        requested_dir: &Path,
        approved_outside_space: bool,
        sink: &Arc<dyn EventSink>,
    ) -> Result<PathBuf, SessionError> {
        let db = self.driver.db.clone().ok_or_else(|| {
            SessionError::Io("a native session requires an attached database".to_string())
        })?;
        let row = db
            .session(session_id)
            .map_err(|e| SessionError::Io(format!("failed to read session row: {e}")))?
            .ok_or_else(|| SessionError::UnknownSession {
                id: session_id.to_string(),
            })?;
        // Canonicalize / stat-check the requested directory BEFORE any
        // restart or write: a missing path is `FolderMissing`.
        let requested = canonical_directory(requested_dir)?;
        let identity = canonical_directory(Path::new(&row.cwd))?;
        let outside = !requested.starts_with(&identity);
        if outside && !approved_outside_space {
            return Err(SessionError::ApprovalRequired {
                reason: "execution directory is outside the session Space; approval is required"
                    .to_string(),
            });
        }
        // Narrowed tenants (Chat, Task Assistant, Scratchpad, Mail) keep
        // execution == identity and are refused BEFORE any restart.
        if self
            .is_narrowed_tenant(session_id, &identity, &row.cwd, &db)
            .await?
        {
            return Err(SessionError::Command {
                error: "narrowed tenants keep their identity execution directory".to_string(),
            });
        }
        // Claim the transition guard for the WHOLE async operation, including
        // the ACP branch. The ACP restart primitive assumes this guard is held.
        let guard = self.transition_guard(session_id);
        let _transition = guard.lock().await;
        // ACP-backed sessions use the same public facade, but their lifecycle
        // primitive owns process replacement and rollback.
        let binding = db
            .session_harness(session_id)
            .map_err(|e| SessionError::Io(format!("failed to read session harness: {e}")))?;
        if binding.and_then(|b| b.harness_id).is_some() {
            if !self.acp_manager.is_live(session_id) {
                // A stored ACP session has no live incarnation to restart. Keep
                // the accepted directory without spawning a harness as a side
                // effect of the directory change.
                let written = db
                    .set_session_execution_dir(session_id, &requested.to_string_lossy())
                    .map_err(|e| SessionError::Io(e.to_string()))?;
                if !written {
                    return Err(SessionError::UnknownSession {
                        id: session_id.to_string(),
                    });
                }
                self.with_session_mut(session_id, |state| {
                    state.directory = Some(SessionDirectoryContext {
                        identity_cwd: identity.clone(),
                        execution_cwd: requested.clone(),
                    });
                });
                sink.emit(
                    "session-execution-directory",
                    json!({
                        "sessionId": session_id,
                        "cwd": requested.to_string_lossy().to_string(),
                        "outsideSpace": outside,
                    }),
                );
                return Ok(requested);
            }
            self.restart_external_execution_directory(session_id, &requested, &identity)
                .await?;
            self.with_session_mut(session_id, |state| {
                state.directory = Some(SessionDirectoryContext {
                    identity_cwd: identity.clone(),
                    execution_cwd: requested.clone(),
                });
            });
            sink.emit(
                "session-execution-directory",
                json!({
                    "sessionId": session_id,
                    "cwd": requested.to_string_lossy().to_string(),
                    "outsideSpace": outside,
                }),
            );
            return Ok(requested);
        }

        self.assert_idle_for_directory_change(session_id)?;

        let wm = self.worker_manager.get().cloned().ok_or_else(|| {
            SessionError::Io("the session's WorkerManager is not attached".to_string())
        })?;
        let original_execution_dir = db
            .session_execution_dir(session_id)
            .map_err(|e| SessionError::Io(e.to_string()))?;
        // A malformed transcript must be rejected before the old Worker is
        // detached. Stored sessions skip this preflight and use the fast path.
        let replacement_transcript = if wm.handle_for(session_id).is_some() {
            self.load_transcript(session_id)?
        } else {
            None
        };
        let old = wm
            .take_worker(session_id)
            .map(|(handle, env, generation, pump_task)| OldWorker {
                handle,
                env,
                pump_generation: generation,
                pump_task,
            });
        let Some(old_worker) = old else {
            // A stored session has no live incarnation to restart. Persist the
            // accepted directory without changing liveness or reconstructing a
            // startup envelope.
            let written = db
                .set_session_execution_dir(session_id, &requested.to_string_lossy())
                .map_err(|e| SessionError::Io(e.to_string()))?;
            if !written {
                return Err(SessionError::UnknownSession {
                    id: session_id.to_string(),
                });
            }
            self.with_session_entry(session_id, |row| {
                row.directory = Some(SessionDirectoryContext {
                    identity_cwd: identity.clone(),
                    execution_cwd: requested.clone(),
                });
            });
            sink.emit(
                "session-execution-directory",
                json!({
                    "sessionId": session_id,
                    "cwd": requested.to_string_lossy().to_string(),
                    "outsideSpace": outside,
                }),
            );
            return Ok(requested);
        };

        let old_env = old_worker.env.clone();
        let mut retained = self.retained_session(
            session_id,
            &identity,
            &original_execution_dir,
            &row.capabilities_json,
        );
        let result = async {
            self.replace_native_worker(
                session_id,
                &requested,
                &retained,
                old_worker,
                replacement_transcript,
            )
            .await?;
            // C1 persistence ONLY after the new incarnation accepts.
            let written = db
                .set_session_execution_dir(session_id, &requested.to_string_lossy())
                .map_err(|e| SessionError::Io(e.to_string()))?;
            if !written {
                return Err(SessionError::UnknownSession {
                    id: session_id.to_string(),
                });
            }
            Ok(())
        }
        .await;

        match result {
            Ok(()) => {
                self.with_session_entry(session_id, |row| {
                    row.directory = Some(SessionDirectoryContext {
                        identity_cwd: identity.clone(),
                        execution_cwd: requested.clone(),
                    });
                });
                sink.emit(
                    "session-execution-directory",
                    json!({
                        "sessionId": session_id,
                        "cwd": requested.to_string_lossy().to_string(),
                        "outsideSpace": outside,
                    }),
                );
                Ok(requested)
            }
            Err(replacement_error) => {
                let mut errors = vec![format!("replacement failed: {replacement_error}")];
                if let Err(error) = self
                    .restore_old_worker(session_id, old_env, &retained)
                    .await
                {
                    errors.push(format!("rollback failed: {error}"));
                }
                // Restore coordinator/configuration state even if reattachment
                // failed, and restore the exact pre-change side-table value.
                self.with_session_entry(session_id, |row| {
                    row.live = retained.live.take();
                    row.start_overrides = retained.overrides.clone();
                    row.config_state = retained.config.clone();
                    row.enabled_tools = retained.enabled_tools.clone();
                    row.directory = Some(retained.directories.clone());
                });
                if retained.pending_handoff {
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
                if let Some(original) = original_execution_dir.as_deref() {
                    if let Err(error) = db.set_session_execution_dir(session_id, original) {
                        errors.push(format!("execution-directory rollback failed: {error}"));
                    }
                } else if let Err(error) = db.clear_session_execution_dir(session_id) {
                    errors.push(format!("execution-directory rollback failed: {error}"));
                }
                if errors.len() > 1 {
                    Err(SessionError::Command {
                        error: errors.join("; "),
                    })
                } else {
                    Err(replacement_error)
                }
            }
        }
    }

    /// Retire the old Worker (pump generation + bounded exit wait + kill),
    /// then attach the replacement at the requested directory with a fresh
    /// incarnation. The replacement envelope is built through the SAME
    /// resume-envelope construction path `establish_worker_session` uses —
    /// never by cloning the old `StartEnv` and patching a few fields — so
    /// every mutable field (model, thinking, enabled tools, trust, cost seed,
    /// desktop config, providers, MCP, catalog) reflects CURRENT persisted
    /// state, not the session's start-time snapshot. Only the identity and
    /// accepted execution directories are carried over explicitly.
    async fn replace_native_worker(
        &self,
        session_id: &str,
        requested: &Path,
        retained: &RetainedSession,
        old: OldWorker,
        replacement_transcript: Option<Vec<crate::agent::harness::ChatMessage>>,
    ) -> Result<(), SessionError> {
        let wm = self.worker_manager.get().cloned().ok_or_else(|| {
            SessionError::Io("the session's WorkerManager is not attached".to_string())
        })?;
        let db = self.driver.db.clone().ok_or_else(|| {
            SessionError::Io("a native session requires an attached database".to_string())
        })?;
        let retired_pump = old.pump_generation;
        if let Some(task) = old.pump_task {
            task.abort();
            let _ = task.await;
        }
        let _ = old.handle.send_close();
        let _ = tokio::time::timeout(EXIT_TIMEOUT, old.handle.exited()).await;
        let _ = old.handle.kill().await;
        let _ = tokio::time::timeout(EXIT_TIMEOUT, old.handle.exited()).await;
        wm.finish_worker_retirement(session_id, retired_pump);

        // Build the replacement envelope through the normal resume-envelope
        // construction path so every mutable field is refreshed from current
        // DB/settings/config state. The stored row carries the model /
        // thinking / cost the resume chain resolves; the retained overrides
        // carry the tenant shape. The execution directory rides the envelope
        // explicitly (`with_execution_cwd`) because the C1 side row still
        // holds the ORIGINAL directory at this point (the C1 write happens
        // only after the new incarnation accepts).
        let row = db
            .session(session_id)
            .map_err(|e| SessionError::Io(format!("failed to read session row: {e}")))?
            .ok_or_else(|| SessionError::UnknownSession {
                id: session_id.to_string(),
            })?;
        let caps: serde_json::Value =
            serde_json::from_str(&row.capabilities_json).unwrap_or(serde_json::Value::Null);
        let catalog = self.effective_catalog(None, true).await;
        let settings = crate::config::load_settings(&self.config_dir);
        let model = caps
            .get("model")
            .and_then(serde_json::Value::as_str)
            .and_then(|key| resolve_composed_model(&catalog, key))
            .or_else(|| resolve_native_model(&catalog, &settings.default_model).ok())
            .ok_or_else(|| SessionError::Command {
                error: "no models available for the native session".to_string(),
            })?;
        let stored_level = caps
            .get("thinkingLevel")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        let pending_handoff = caps
            .get("pendingHandoff")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
            || self
                .pending_handoffs
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(session_id);
        let overrides = retained
            .overrides
            .clone()
            .unwrap_or_else(SessionStartOverrides::default_main);
        let identity = retained.directories.identity_cwd.clone();
        let env = self.build_resume_envelope(
            session_id,
            &identity,
            requested,
            model,
            stored_level,
            row.cost_usd,
            &catalog,
            &settings,
            &overrides,
            replacement_transcript,
        )?;
        wm.attach(session_id, &env)
            .await
            .map_err(|e| SessionError::Command {
                error: format!("restart native Worker: {e}"),
            })?;
        if pending_handoff {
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
        self.with_session_entry(session_id, |row| {
            row.live = Some(LiveWorkerSession::fresh(
                retained.directories.identity_cwd.clone(),
            ));
            row.start_overrides = retained.overrides.clone();
            row.config_state = Some(NativeConfigState {
                model: env.model.clone(),
                thinking_level: env.thinking.clone(),
            });
            row.enabled_tools = env.enabled_tools.clone();
            row.directory = Some(SessionDirectoryContext {
                identity_cwd: retained.directories.identity_cwd.clone(),
                execution_cwd: requested.to_path_buf(),
            });
        });
        Ok(())
    }

    /// Build the replacement `StartEnv` for a native directory restart,
    /// mirroring `establish_worker_session`'s RESUME envelope construction
    /// field-for-field: the model + thinking level resolve from the stored
    /// row against the EFFECTIVE catalog, the cost seed comes from the
    /// stored `cost_usd`, the desktop config / providers / MCP / agent
    /// overrides come from a fresh `load_settings`, trust from the Space
    /// lookup, and the transcript is the re-read `native_messages`. The
    /// identity cwd and the REQUESTED execution directory ride the envelope
    /// explicitly. Context usage is intentionally not carried on `StartEnv`:
    /// the Worker derives context usage from the resumed transcript and next
    /// model turn on `StartMode::Resume`. This is the ONE place the restart
    /// envelope is built, so no mutable field can go stale versus current
    /// persisted state.
    #[allow(clippy::too_many_arguments)]
    fn build_resume_envelope(
        &self,
        session_id: &str,
        identity: &Path,
        requested_execution: &Path,
        model: crate::agent::harness::Model,
        stored_level: Option<String>,
        cost_usd: Option<f64>,
        catalog: &crate::agent::harness::ModelCatalog,
        settings: &crate::config::Settings,
        overrides: &SessionStartOverrides,
        transcript: Option<Vec<crate::agent::harness::ChatMessage>>,
    ) -> Result<StartEnv, SessionError> {
        use std::collections::HashMap;

        let thinking_level = resolve_override_thinking_level(
            &overrides.default_thinking_level,
            &settings.default_thinking_levels,
            &stored_level,
            &settings.default_thinking_level,
            &model,
        );
        let enabled_tools = overrides.enabled_tools.clone().or_else(|| {
            if settings.enabled_tools.is_empty() {
                None
            } else {
                Some(settings.enabled_tools.clone())
            }
        });
        let space_trusted = !overrides.skip_upsert_space
            && self
                .driver
                .db
                .as_ref()
                .and_then(|db| db.space_trusted(identity).ok())
                .unwrap_or(false);
        let env = StartEnv::from_parts(
            session_id.to_string(),
            identity.display().to_string(),
            StartMode::Resume,
            transcript,
            model.clone(),
            catalog.clone(),
            thinking_level.clone(),
            space_trusted,
            enabled_tools,
            self.config_dir.display().to_string(),
            overrides.subagent_enabled,
            overrides.system_prompt.clone(),
            None,
        )
        .with_diagnostics_dir(self.diagnostics_dir.get().cloned())
        .with_app_data_dir(self.app_data_dir.get().cloned())
        .with_execution_cwd(Some(requested_execution.to_string_lossy().to_string()))
        .with_desktop_config(crate::agent::worker::protocol::DesktopConfig {
            file_policy: overrides
                .file_policy
                .clone()
                .unwrap_or_else(|| settings.file_policy.clone()),
            web: settings.web.clone(),
            mcp_servers: if overrides.mcp_enabled {
                settings.mcp_servers.clone()
            } else {
                HashMap::new()
            },
            agent_overrides: settings.agent_overrides.clone(),
            providers: settings.providers.clone(),
        })
        .with_host_tools(crate::agent::host_tools::host_tool_specs())
        .with_seed_cost(cost_usd);
        Ok(env)
    }

    /// Reattach the retained old `StartEnv` and old configuration after a
    /// failed replacement. The old pump was already retired; this attaches
    /// a FRESH Worker (new generation) with the old directories.
    async fn restore_old_worker(
        &self,
        session_id: &str,
        old: StartEnv,
        _retained: &RetainedSession,
    ) -> Result<(), SessionError> {
        // Remove any partial new state before reattaching the old one. This
        // also covers the stored-session case where there was no old Worker:
        // a replacement attached before persistence failed must not survive
        // the failed change as a live session.
        if let Some((handle, _, generation, pump_task)) = self
            .worker_manager
            .get()
            .and_then(|wm| wm.take_worker(session_id))
        {
            if let Some(task) = pump_task {
                task.abort();
                let _ = task.await;
            }
            let _ = handle.send_close();
            let _ = tokio::time::timeout(EXIT_TIMEOUT, handle.exited()).await;
            let _ = handle.kill().await;
            if let Some(wm) = self.worker_manager.get() {
                wm.finish_worker_retirement(session_id, generation);
            }
        }
        let mut old = old;
        old.incarnation = archimedes_codes_harness::types::mint_incarnation();
        old.mode = StartMode::Resume;
        old.transcript = self.load_transcript(session_id)?;
        let wm = self.worker_manager.get().ok_or_else(|| {
            SessionError::Io("the session's WorkerManager is not attached".to_string())
        })?;
        wm.attach(session_id, &old)
            .await
            .map_err(|e| SessionError::Command {
                error: format!("restore old Worker: {e}"),
            })?;
        Ok(())
    }

    /// Snapshot the old row's slices and directories for rollback. The caller
    /// clears `live` before retiring the Worker so its expected exit is a no-op.
    fn retained_session(
        &self,
        session_id: &str,
        identity: &Path,
        original_execution_dir: &Option<String>,
        capabilities_json: &str,
    ) -> RetainedSession {
        let fallback = || SessionDirectoryContext {
            identity_cwd: identity.to_path_buf(),
            execution_cwd: original_execution_dir
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| identity.to_path_buf()),
        };
        let (live, overrides, config, enabled_tools, directories) = self
            .with_session_mut(session_id, |row| {
                let live = row.live.take();
                let directories = row.directory.clone().unwrap_or_else(fallback);
                (
                    live,
                    row.start_overrides.clone(),
                    row.config_state.clone(),
                    row.enabled_tools.clone(),
                    directories,
                )
            })
            .unwrap_or_else(|| (None, None, None, None, fallback()));
        let persisted_pending_handoff =
            serde_json::from_str::<serde_json::Value>(capabilities_json)
                .ok()
                .and_then(|caps| {
                    caps.get("pendingHandoff")
                        .and_then(serde_json::Value::as_bool)
                })
                .unwrap_or(false);
        let pending_handoff = persisted_pending_handoff
            || self
                .pending_handoffs
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(session_id);
        RetainedSession {
            live,
            overrides,
            config,
            enabled_tools,
            directories,
            pending_handoff,
        }
    }

    /// Refuse the change while a turn is in flight, a modal is open, or
    /// an active subagent drive exists (plan §4.3 step 2).
    fn assert_idle_for_directory_change(&self, session_id: &str) -> Result<(), SessionError> {
        let busy = self
            .with_session(session_id, |row| {
                row.live.as_ref().is_some_and(|live| {
                    live.pending_turn
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .is_some()
                        || !live
                            .pending_modal_ids
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .is_empty()
                })
            })
            .unwrap_or(false);
        let active_drive = self
            .worker_manager
            .get()
            .map(|wm| wm.active_drive_parent_ids().contains(session_id))
            .unwrap_or(false);
        if busy || active_drive {
            return Err(SessionError::Command {
                error: "cannot change execution directory during a turn, modal, or active drive"
                    .to_string(),
            });
        }
        Ok(())
    }

    /// Load the session's transcript for the replacement envelope (the
    /// same `SessionStore::load_messages` path resume uses).
    fn load_transcript(
        &self,
        session_id: &str,
    ) -> Result<Option<Vec<crate::agent::harness::ChatMessage>>, SessionError> {
        let db = self.driver.db.clone().ok_or_else(|| {
            SessionError::Io("a native session requires an attached database".to_string())
        })?;
        let store = crate::agent::harness::SessionStore::new(db);
        store
            .load_messages(session_id)
            .map(Some)
            .map_err(|e| SessionError::Io(e.to_string()))
    }

    /// Whether the session belongs to a narrowed tenant (Chat, Task
    /// Assistant, Scratchpad, or retired Mail workspace). Those keep
    /// execution == identity.
    ///
    /// Marker-read errors propagate as `SessionError::Io` so a broken
    /// database fails CLOSED instead of allowing a narrowed tenant to
    /// bypass the guard. When `chat_app_data_dir` is configured, the
    /// session's identity `cwd` is also checked against
    /// `chat_workspace_cwd_keys` and `mail_workspace_cwd_keys` to close
    /// the crash-window bypass where a Chat/Mail row exists without a
    /// marker row.
    pub(crate) async fn is_narrowed_tenant(
        &self,
        session_id: &str,
        identity: &Path,
        raw_cwd: &str,
        db: &Arc<crate::storage::Db>,
    ) -> Result<bool, SessionError> {
        let id = session_id.to_string();
        let identity = identity.to_path_buf();
        let raw_cwd = raw_cwd.to_string();
        let app_data = self.chat_app_data_dir();
        let db = (*db).clone();
        let narrowed = tauri::async_runtime::spawn_blocking(move || {
            let is_marked = db.chat_session_ids()?.contains(&id)
                || db.scratchpad_session_ids()?.contains(&id)
                || db.task_assistant_session_ids()?.contains(&id);
            if is_marked {
                return Ok::<bool, crate::storage::DbError>(true);
            }
            if let Some(app_data) = app_data.as_deref() {
                let raw_path = Path::new(&raw_cwd);
                let matches_keys = |keys: Vec<String>| {
                    keys.iter().any(|key| {
                        let key_path = Path::new(key);
                        key_path == identity.as_path() || key_path == raw_path
                    })
                };
                if super::chat_workspace::chat_workspace_cwd_keys(app_data)
                    .is_some_and(matches_keys)
                    || super::mail_workspace::mail_workspace_cwd_keys(app_data)
                        .is_some_and(matches_keys)
                {
                    return Ok(true);
                }
            }
            Ok(false)
        })
        .await
        .map_err(|e| SessionError::Io(e.to_string()))?
        .map_err(|e| SessionError::Io(e.to_string()))?;
        Ok(narrowed)
    }
}

/// Canonicalize and stat-check a directory; a missing path or a
/// non-directory is `FolderMissing`.
fn canonical_directory(path: &Path) -> Result<PathBuf, SessionError> {
    let canonical = std::fs::canonicalize(path).map_err(|_| SessionError::FolderMissing {
        path: path.display().to_string(),
    })?;
    if !canonical.is_dir() {
        return Err(SessionError::FolderMissing {
            path: path.display().to_string(),
        });
    }
    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Db;
    use crate::test_support::ScratchDir;
    use crate::types::SessionInfo;

    struct NoopSink;
    impl EventSink for NoopSink {
        fn emit(&self, _event: &str, _payload: serde_json::Value) {}
    }

    #[tokio::test]
    async fn outside_space_without_approval_returns_approval_required_error() {
        let dir = ScratchDir::in_env_temp("exec-dir-", "approval-required");
        let db = Arc::new(Db::open(&dir.join("test.db")).expect("db opens"));
        let identity = dir.join("space");
        let outside = dir.join("outside");
        std::fs::create_dir(&identity).expect("space dir");
        std::fs::create_dir(&outside).expect("outside dir");

        db.record_session(&SessionInfo {
            session_id: "ses_outside".to_string(),
            cwd: identity.clone(),
            capabilities: json!({ "loadSession": true }),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("record session");

        let mut manager = SessionManager::new(dir.path().to_path_buf());
        manager.attach_db(db);
        let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
        let err = manager
            .change_execution_directory("ses_outside", &outside, false, &sink)
            .await
            .expect_err("unapproved outside-Space directory must fail");

        assert!(
            matches!(err, SessionError::ApprovalRequired { .. }),
            "expected ApprovalRequired, got {err:?}"
        );
        assert_eq!(err.kind(), "approval_required");
    }
}
