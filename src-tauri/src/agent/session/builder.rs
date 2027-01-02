//! Builder for constructing [`SessionManager`] and [`WorkerManager`] pairs
//! via [`Arc::new_cyclic`] to break strong reference cycles.

use std::path::PathBuf;
use std::sync::Arc;

use crate::agent::events::EventSink;
use crate::agent::harness::ModelCatalog;
use crate::agent::persist::TranscriptPersister;
use crate::agent::subagent::SubagentOutcome;
use crate::agent::worker::client::WorkerInboundEvent;
use crate::agent::worker::manager::{
    ExternalSubagentRequest, WorkerFactory, WorkerHooks, WorkerManager, DEFAULT_SUBAGENT_DEAD_BOUND,
};
use crate::storage::Db;

use super::external::SessionAcpSubagentBridge;
use super::SessionManager;

/// `WorkerHooks` implementation bridging `WorkerManager` callbacks
/// to `SessionManager` via a `Weak<SessionManager>` reference.
struct SessionWorkerHooks {
    manager: std::sync::Weak<SessionManager>,
}

impl WorkerHooks for SessionWorkerHooks {
    fn on_event(&self, session_id: &str, is_subagent: bool, evt: WorkerInboundEvent) {
        if let Some(sm) = self.manager.upgrade() {
            sm.on_worker_event(session_id, is_subagent, evt);
        } else {
            crate::agent::debuglog::log("SessionWorkerHooks::on_event: SessionManager dropped");
        }
    }

    fn on_crash(&self, session_id: &str, code: Option<i32>, pid: Option<u32>) {
        if let Some(sm) = self.manager.upgrade() {
            sm.on_worker_crash(session_id, code, pid);
        } else {
            crate::agent::debuglog::log("SessionWorkerHooks::on_crash: SessionManager dropped");
        }
    }

    fn sink_for(&self, parent_session_id: &str) -> Option<Arc<dyn EventSink>> {
        let sm = self.manager.upgrade()?;
        sm.sink_for_subagent(parent_session_id)
    }

    fn register_child_cwd(&self, session_id: &str, cwd: &str) {
        if let Some(sm) = self.manager.upgrade() {
            sm.register_child_cwd(session_id, cwd);
        }
    }

    fn try_dispatch_external_subagent(
        &self,
        req: ExternalSubagentRequest,
    ) -> Option<tokio::sync::oneshot::Receiver<SubagentOutcome>> {
        let sm = self.manager.upgrade()?;
        sm.try_dispatch_external_subagent(req)
    }
}

/// A builder for constructing [`SessionManager`] and [`WorkerManager`] pairs
/// via [`Arc::new_cyclic`] to break strong reference cycles.
pub struct SessionManagerBuilder {
    config_dir: PathBuf,
    db: Arc<Db>,
    catalog: ModelCatalog,
    sink: Arc<dyn EventSink>,
    crash_log_dir: Option<PathBuf>,
    /// The Worker's diagnostics directory (the app data dir — the SAME value
    /// `crash_log_dir` gets in production, for the reason the manager's field
    /// documents). Mirror of `crash_log_dir`'s shape, deliberately a SEPARATE
    /// field: two owners, two reasons, one directory.
    diagnostics_dir: Option<PathBuf>,
    /// (Context-controls Task 4) The Supervisor's app-data root, injected onto
    /// every `start` envelope as [`StartEnv::with_app_data_dir`] so the Worker
    /// can resolve `<app_data_dir>/tool-results/<session-id>/` without calling
    /// `dirs::data_dir()` itself. Mirror of `diagnostics_dir`'s shape — a
    /// SEPARATE field, two owners, one directory.
    app_data_dir: Option<PathBuf>,
    subagent_manager: Option<Arc<crate::agent::subagent::SubagentSessionManager>>,
    app_handle: Option<tauri::AppHandle>,
    worker_factory: Option<Arc<dyn WorkerFactory>>,
    dead_bound: std::time::Duration,
    persister: Arc<TranscriptPersister>,
    /// The batching decorator `persister` wraps (#155, Task 3). `None` when the
    /// caller supplied a persister built straight on the `Db` (the test call
    /// sites in `tests/mod.rs` and `tests/worker_e2e.rs` do exactly that) — and
    /// then there is no buffer, so every flush point is a no-op.
    batched: Option<Arc<crate::storage::BatchingPersistence>>,
    /// The app data dir the Chat tenant joins `chat-workspace/` onto (ADR 0135).
    /// `lib.rs` passes the SAME `app_data_dir` it passes to `with_crash_log_dir`
    /// and `with_diagnostics_dir` — one `dirs::data_dir()` resolution per process,
    /// and this line is the third USE of it, never a second resolution.
    chat_app_data_dir: Option<PathBuf>,
}

impl SessionManagerBuilder {
    pub fn new(
        config_dir: PathBuf,
        db: Arc<Db>,
        sink: Arc<dyn EventSink>,
        persister: Arc<TranscriptPersister>,
    ) -> Self {
        Self {
            config_dir,
            db,
            catalog: ModelCatalog::default(),
            sink,
            crash_log_dir: None,
            diagnostics_dir: None,
            // (Context-controls Task 4) No app-data root at builder
            // construction; `lib.rs` supplies it via `with_app_data_dir`.
            app_data_dir: None,
            subagent_manager: None,
            app_handle: None,
            worker_factory: None,
            dead_bound: DEFAULT_SUBAGENT_DEAD_BOUND,
            persister,
            batched: None,
            chat_app_data_dir: None,
        }
    }

    /// Hand the builder the decorator that `persister` wraps (#155, Task 3).
    ///
    /// REQUIRED for batching to be reachable at all on this path: `attach_db`
    /// deliberately does NOT build a second decorator when a persister is
    /// already installed (a second buffer nobody writes to would be flushed by
    /// every flush point while the real one filled up and was never drained), so
    /// a caller that wraps the `Db` itself must hand over the handle. `lib.rs`
    /// does; the persister-shaped test call sites do not, and get the unbatched
    /// behaviour they were written against.
    pub fn with_batched(mut self, batched: Arc<crate::storage::BatchingPersistence>) -> Self {
        self.batched = Some(batched);
        self
    }

    pub fn with_crash_log_dir(mut self, dir: PathBuf) -> Self {
        self.crash_log_dir = Some(dir);
        self
    }

    /// The Worker's diagnostics directory (see the field). `lib.rs` passes the
    /// SAME `app_data_dir` it passes to `with_crash_log_dir`, and that
    /// sameness is what the tests pin.
    pub fn with_diagnostics_dir(mut self, dir: PathBuf) -> Self {
        self.diagnostics_dir = Some(dir);
        self
    }

    /// (Context-controls Task 4) The Supervisor's app-data root — the SAME
    /// `app_data_dir` the `with_crash_log_dir`, `with_diagnostics_dir`, and
    /// `with_chat_workspace` setters receive. `lib.rs` resolves
    /// `dirs::data_dir()` once in `setup()` and passes that one value to all
    /// four, so a session never resolves a data directory itself. The Worker
    /// joins `tool-results/<session-id>` onto this root for the session's
    /// saved-output directory. Unset leaves the envelope's `app_data_dir` as
    /// `None` (the bounded inline-excerpt fallback), which is the shape every
    /// test fixture keeps.
    pub fn with_app_data_dir(mut self, dir: PathBuf) -> Self {
        self.app_data_dir = Some(dir);
        self
    }

    /// The app data dir the Chat tenant's `chat-workspace/` is joined onto (ADR
    /// 0133). The SAME `app_data_dir` the two directory setters above receive —
    /// `lib.rs` resolves `dirs::data_dir()` once in `setup()` and passes that one
    /// value to all three, so a tenant never resolves a data directory itself.
    /// Unset leaves the Chat surface unavailable (`start_chat_session` refuses
    /// with `FolderMissing`), which is the shape every test fixture keeps.
    pub fn with_chat_workspace(mut self, dir: PathBuf) -> Self {
        self.chat_app_data_dir = Some(dir);
        self
    }

    pub fn with_subagent_manager(
        mut self,
        subagent: Arc<crate::agent::subagent::SubagentSessionManager>,
    ) -> Self {
        self.subagent_manager = Some(subagent);
        self
    }

    pub fn with_app_handle(mut self, app_handle: tauri::AppHandle) -> Self {
        self.app_handle = Some(app_handle);
        self
    }

    pub fn with_worker_factory(mut self, factory: Arc<dyn WorkerFactory>) -> Self {
        self.worker_factory = Some(factory);
        self
    }

    pub fn with_dead_bound(mut self, bound: std::time::Duration) -> Self {
        self.dead_bound = bound;
        self
    }

    pub fn with_dead_bound_secs(mut self, secs: u64) -> Self {
        self.dead_bound = std::time::Duration::from_secs(secs);
        self
    }

    pub fn build(self) -> (Arc<SessionManager>, Arc<WorkerManager>) {
        let factory = self
            .worker_factory
            .unwrap_or_else(|| Arc::new(crate::ProductionWorkerFactory));

        let mut wm_holder = None;

        let manager = Arc::new_cyclic(|weak_sm| {
            let hooks = Arc::new(SessionWorkerHooks {
                manager: weak_sm.clone(),
            });

            let wm = Arc::new(
                WorkerManager::with_hooks(factory, hooks).with_dead_bound(self.dead_bound),
            );

            let mut sm = SessionManager::new(self.config_dir);
            if let Some(batched) = self.batched {
                let _ = sm.batched.set(batched);
            }
            let _ = sm.persister.set(self.persister);
            sm.attach_db(self.db);
            sm.set_catalog(self.catalog);
            sm.set_sink(self.sink);

            if let Some(subagent) = self.subagent_manager {
                sm.set_subagent_manager(subagent);
            }
            if let Some(app_handle) = self.app_handle {
                sm.attach_app_handle(app_handle);
            }
            if let Some(dir) = self.crash_log_dir {
                sm.set_crash_log_dir(dir);
            }
            if let Some(dir) = self.diagnostics_dir {
                sm.set_diagnostics_dir(dir);
            }
            // The Chat tenant's workspace parent (ADR 0135). THIS line is what makes
            // `with_chat_workspace` mean anything: `start_chat_session` resolves
            // `chat-workspace/` through `SessionManager::chat_app_data_dir`, and an
            // unset `OnceLock` there is a `FolderMissing` refusal — so a `build()`
            // that reads every other directory field and skips this one ships an app
            // where the Chat surface cannot start a session at all. Every unit
            // fixture escaped that because it goes through `attach_chat_workspace`
            // (the door that exists precisely because the builder cannot set a
            // catalog), so no test exercised the production leg until
            // `build_installs_the_chat_workspace_directory_it_is_given`.
            //
            // Wired BEFORE copying `sm.mail_workspace_cwd_keys()` into
            // `acp_manager` so ACP receives the retired Mail workspace paths
            // instead of `None`.
            if let Some(dir) = self.chat_app_data_dir {
                sm.attach_chat_workspace(dir);
            }
            // (Context-controls Task 4) The Supervisor's app-data root, the
            // SAME `app_data_dir` `lib.rs` passes to `with_crash_log_dir`,
            // `with_diagnostics_dir`, and `with_chat_workspace` — one
            // `dirs::data_dir()` resolution per process. The Worker joins
            // `tool-results/<session-id>` onto it for the session's
            // saved-output directory; an unset builder leaves the envelope's
            // `app_data_dir` as `None` (the pre-Task-4 inline-excerpt
            // fallback), which is what every test fixture keeps.
            if let Some(dir) = self.app_data_dir {
                sm.set_app_data_dir(dir.clone());
                sm.acp_manager
                    .set_app_data_dir(dir, sm.mail_workspace_cwd_keys());
            } else if let Some(keys) = sm.mail_workspace_cwd_keys() {
                let _ = sm.acp_manager.mail_workspace_cwd_keys.set(Some(keys));
            }

            let _ = sm.worker_manager.set(wm.clone());
            sm.acp_manager
                .set_subagent_bridge(Arc::new(SessionAcpSubagentBridge::new(weak_sm.clone())));
            if let Some(m) = sm.subagent_manager.get() {
                m.set_dispatcher(wm.clone());
            }

            wm_holder = Some(wm);
            sm
        });

        let wm = wm_holder.expect("WorkerManager was constructed inside cyclic closure");
        (manager, wm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::events::NoopEventSink;
    use tempfile::TempDir;

    #[test]
    fn build_forwards_mail_workspace_cwd_keys_to_acp_after_attaching_chat_workspace() {
        let dir = TempDir::new().expect("tempdir");
        let app_data = dir.path().join("app-data");
        std::fs::create_dir_all(&app_data).expect("create app_data");
        let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).expect("open db"));
        let sink: Arc<dyn EventSink> = Arc::new(NoopEventSink);
        let persister = Arc::new(TranscriptPersister::new(db.clone()));

        let (manager, _wm) =
            SessionManagerBuilder::new(dir.path().to_path_buf(), db, sink, persister)
                .with_app_data_dir(app_data.clone())
                .with_chat_workspace(app_data.clone())
                .build();

        let expected_keys = manager
            .mail_workspace_cwd_keys()
            .expect("chat workspace is attached so mail_workspace_cwd_keys must be Some");
        assert!(
            !expected_keys.is_empty(),
            "expected at least one retired mail-workspace cwd key"
        );
        assert_eq!(manager.acp_manager.app_data_dir.get(), Some(&app_data));
        assert_eq!(
            manager
                .acp_manager
                .mail_workspace_cwd_keys
                .get()
                .cloned()
                .flatten(),
            Some(expected_keys),
            "ACP must receive the retired mail-workspace cwd keys from SessionManagerBuilder::build"
        );
    }
}
