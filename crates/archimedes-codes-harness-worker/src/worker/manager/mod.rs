//! The Supervisor-side Worker registry (ADR 0025 Task 3): the
//! `WorkerManager` (the registry of live Workers — session-keyed, the
//! `on_crash` / `on_event` callbacks threaded with the `is_subagent`
//! flag) + the Supervisor-side subagent-dispatch flow (a
//! main-session Worker's `subagent` tool → its `IpcDispatcher` →
//! `Outbound::SubagentDispatch` → here: the model-key resolution
//! (the ADR 0020/0023 resolution moved Supervisor-side), the
//! three-way `enabled_tools` rule, the child `StartEnv`, the
//! `SubagentCapture`, the **Dead bound**, and the
//! `subagent-session-started` / `subagent-closed` UI lifecycle
//! events).
//!
//! The read-loop plumbing: each attached Worker's `events()` is
//! consumed by a pump task that (a) calls `on_event(session_id,
//! is_subagent, evt)` for EVERY variant (the Task-4 router splits UI
//! vs persistence — the `is_subagent` flag is known per attached
//! Worker: main `false`, subagent `true`), (b) on `SubagentDispatch`
//! runs `dispatch_subagent`, and (c) on `Exited` (unexpected — no
//! `detach` / `reap_all` in flight) calls `on_crash(session_id,
//! code, pid)` — the pid being the DEAD child's, captured off the handle
//! at pump start, which is how the router attributes the crash log to the
//! Worker that actually died; an EXPECTED `Exited` (a `detach` / `reap_all`
//! was in flight) fires NO `on_crash` (the Task-4 router's
//! `session-closed` handling, Task 4 step 1).
//!
//! The state is `Arc`-backed (`ManagerState`): the pump / drive tasks
//! are `tokio::spawn`ed (`'static`), so they own clones of the `Arc`
//! — the `&self` methods delegate to the `Arc`-backed free functions.

pub mod external_subagent;
pub mod pump;
pub mod registry;
pub mod subagent_flow;

#[cfg(test)]
#[path = "tests/compaction_update.rs"]
mod compaction_update_tests;
#[cfg(test)]
#[path = "tests/support.rs"]
mod support;

#[cfg(test)]
pub(super) mod tests;

pub use external_subagent::ExternalSubagentRequest;
pub use subagent_flow::SubagentCapture;

use subagent_flow::SubagentOutcomeSink;

pub(crate) use registry::{ManagerState, WorkerEntry};
#[cfg(test)]
pub(crate) use subagent_flow::{
    feed_capture, finish_subagent, note_liveness_event, note_liveness_frame, note_liveness_gate,
    SubagentDrive, SubagentLiveness,
};

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::subagent::SubagentOutcome;
use crate::worker::client::{WorkerError, WorkerErrorKind, WorkerHandle, WorkerInboundEvent};
use crate::worker::protocol::{StartEnv, StartMode, SubagentDispatchWire};
use archimedes_codes_harness_core::debuglog;
use archimedes_codes_harness_core::events::EventSink;

/// The default **Dead bound** (ADR 0055): 30 min of UNEXPLAINED SILENCE **as the
/// Supervisor OBSERVES it**. It is the most a **Subagent session** may go with no
/// frame OBSERVED by the pump AND no `tool_call_id` outstanding — it is NOT a
/// ceiling on the length of the delegation (an **Active Subagent** has no timeout
/// of any kind), and it is NOT a measurement of the child: the clock is rearmed by
/// the frames that actually reach the drive's `liveness_rx`
/// (`subagent_flow.rs`), so a parent starved of CPU can OBSERVE a gap the child
/// never stopped producing into and reap it `Unresponsive` with its partial
/// output. The default is 30 min rather than one second because of exactly that:
/// the observation lag implied by the one recorded CI failure was ~700 ms on a
/// loaded runner (issue #34), 0.04% of this bound, against a provider layer that
/// already self-bounds a stalled stream at 5 min. Overridden in production by
/// `settings.json`'s `subagentDeadBoundSecs`.
pub const DEFAULT_SUBAGENT_DEAD_BOUND: std::time::Duration =
    std::time::Duration::from_secs(30 * 60);

/// The Worker spawn seam (the test injection point): production is
/// `WorkerHandle::spawn(std::env::current_exe().as_path())`; tests are
/// the `fake_worker` binary (resolved through `test_support::target_debug_dir()`
/// — the crate's two-levels-up `target/` resolver; since S8.3 this module lives in
/// `archimedes-codes-harness`, so the manifest-parent convention it used to name is wrong here).
pub trait WorkerFactory: Send + Sync {
    fn spawn(&self) -> Result<WorkerHandle, WorkerError>;
}

/// The child-cwd registrar signature (the `TranscriptPersister`'s
/// `set_cwd` — `(session_id, cwd)`; a type alias to keep the
/// `OnceLock<Arc<dyn Fn>>` out of the field's type — the clippy
/// `type_complexity` lint).
pub type CwdRegistrar = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// Closure hook types for [`ClosureHooks`].
pub type BoxOnCrash = Box<dyn Fn(&str, Option<i32>, Option<u32>) + Send + Sync>;
pub type BoxOnEvent = Box<dyn Fn(&str, bool, WorkerInboundEvent) + Send + Sync>;
pub type BoxSinkFor = Box<dyn Fn(&str) -> Option<Arc<dyn EventSink>> + Send + Sync>;

/// The Supervisor-side lifecycle and routing hooks for Workers.
pub trait WorkerHooks: Send + Sync {
    fn on_event(&self, session_id: &str, is_subagent: bool, evt: WorkerInboundEvent);
    fn on_crash(&self, session_id: &str, code: Option<i32>, pid: Option<u32>);
    fn sink_for(&self, parent_session_id: &str) -> Option<Arc<dyn EventSink>>;
    fn register_child_cwd(&self, session_id: &str, cwd: &str);
    fn attach_cwd_registrar(&self, _registrar: CwdRegistrar) {}
    /// Optional desktop-side seam for subagents whose resolved model targets an
    /// external harness (e.g. `base_url` starting with `acp://`). Returning
    /// `Some(rx)` hands execution to the external runtime; `None` falls through
    /// to the native Fulcrum Worker path.
    fn try_dispatch_external_subagent(
        &self,
        _req: ExternalSubagentRequest,
    ) -> Option<tokio::sync::oneshot::Receiver<SubagentOutcome>> {
        None
    }
}

/// A `WorkerHooks` implementation wrapping individual closures with a late-bound
/// `cwd_registrar`.
pub struct ClosureHooks {
    pub on_crash: BoxOnCrash,
    pub on_event: BoxOnEvent,
    pub sink_for: BoxSinkFor,
    pub cwd_registrar: std::sync::OnceLock<CwdRegistrar>,
}

impl ClosureHooks {
    pub fn attach_cwd_registrar(&self, registrar: CwdRegistrar) {
        let _ = self.cwd_registrar.set(registrar);
    }
}

impl WorkerHooks for ClosureHooks {
    fn on_event(&self, session_id: &str, is_subagent: bool, evt: WorkerInboundEvent) {
        (self.on_event)(session_id, is_subagent, evt);
    }
    fn on_crash(&self, session_id: &str, code: Option<i32>, pid: Option<u32>) {
        (self.on_crash)(session_id, code, pid);
    }
    fn sink_for(&self, parent_session_id: &str) -> Option<Arc<dyn EventSink>> {
        (self.sink_for)(parent_session_id)
    }
    fn register_child_cwd(&self, session_id: &str, cwd: &str) {
        if let Some(registrar) = self.cwd_registrar.get() {
            registrar(session_id, cwd);
        }
    }
    fn attach_cwd_registrar(&self, registrar: CwdRegistrar) {
        let _ = self.cwd_registrar.set(registrar);
    }
}

/// The parent-scope sink lookup (session_id → the session's
/// `TauriSink` — the `subagent-session-started` /
/// `subagent-closed` UI lifecycle events are delivered on the
/// PARENT session's sink; `None` = no UI delivery).
pub type SinkLookup = Arc<dyn Fn(&str) -> Option<Arc<dyn EventSink>> + Send + Sync>;

/// The Worker-crash callback (session_id, exit code, the DEAD child's pid) —
/// a type alias to keep the `Arc<dyn Fn>` out of the field's and the ctor
/// parameter's types (the clippy `type_complexity` lint; the same remedy
/// [`SinkLookup`] exists for). The pid is the attribution key: the crash log's
/// name carries the writing process's pid, so the router selects the log that
/// belongs to the Worker that actually died instead of the newest one on disk.
pub type OnCrash = Arc<dyn Fn(String, Option<i32>, Option<u32>) + Send + Sync>;

/// A registry of live Workers (session-keyed) + the Supervisor-side
/// subagent-dispatch flow. The `dead_bound` is OUTSIDE the `Arc`
/// (the `with_dead_bound` test variant swaps it without rebuilding
/// the `Arc`-backed state — the `StdMutex` maps are not `Clone`).
pub struct WorkerManager {
    state: Arc<ManagerState>,
    hooks: Arc<dyn WorkerHooks>,
    /// The **Dead bound** (default 30 min of unexplained silence AS THE
    /// SUPERVISOR OBSERVES IT — the gap between frames the pump actually read,
    /// not the child's own; see [`DEFAULT_SUBAGENT_DEAD_BOUND`]; production
    /// reads it from `settings.json`'s `subagentDeadBoundSecs` via
    /// `with_dead_bound_secs`, tests shorten it via `with_dead_bound`).
    dead_bound: Duration,
}

impl WorkerManager {
    pub fn new(
        factory: Arc<dyn WorkerFactory>,
        on_crash: OnCrash,
        on_event: Arc<dyn Fn(String, bool, WorkerInboundEvent) + Send + Sync>,
        sink_for: SinkLookup,
    ) -> Self {
        let hooks = Arc::new(ClosureHooks {
            on_crash: Box::new(move |session_id, code, pid| {
                on_crash(session_id.to_string(), code, pid);
            }),
            on_event: Box::new(move |session_id, is_subagent, evt| {
                on_event(session_id.to_string(), is_subagent, evt);
            }),
            sink_for: Box::new(move |parent_session_id| sink_for(parent_session_id)),
            cwd_registrar: std::sync::OnceLock::new(),
        });
        Self::with_hooks(factory, hooks)
    }

    pub fn with_hooks(factory: Arc<dyn WorkerFactory>, hooks: Arc<dyn WorkerHooks>) -> Self {
        Self {
            state: Arc::new(ManagerState::new(factory, hooks.clone())),
            hooks,
            dead_bound: DEFAULT_SUBAGENT_DEAD_BOUND,
        }
    }

    pub fn hooks(&self) -> &Arc<dyn WorkerHooks> {
        &self.hooks
    }

    /// A test variant with a shortened **Dead bound** (the `__slow__`
    /// silence-bound tests — the fixture's 10 s settle is longer than
    /// the bound). The `dead_bound` is outside the `Arc`, so the
    /// swap is a field assignment (the `Arc`-backed state is shared).
    pub fn with_dead_bound(self, bound: Duration) -> Self {
        Self {
            state: self.state,
            hooks: self.hooks,
            dead_bound: bound,
        }
    }

    /// The production seam for the ADR 0055 **Dead bound** (the `settings.json`
    /// `subagentDeadBoundSecs` key, applied at the one `lib.rs` construction
    /// site): SECONDS of unexplained silence AS THE SUPERVISOR OBSERVES IT after
    /// which a **Subagent session** is reaped as Dead. Tests inject their bound in
    /// `Duration`s via [`Self::with_dead_bound`]; the unit here is seconds because
    /// that is the unit the setting is written in.
    pub fn with_dead_bound_secs(self, secs: u64) -> Self {
        self.with_dead_bound(Duration::from_secs(secs))
    }

    /// Spawn a Worker for `session_id` + the `ready` handshake (5 s
    /// bound) + the `start` envelope. The read-loop pump is spawned
    /// (the `on_event` / `on_crash` routing — `is_subagent: false`).
    ///
    /// Each attach mints a fresh pump generation: the pump carries it,
    /// the `WorkerEntry` records it, and an older pump for the same
    /// session (e.g. from a previous attach after an execution-
    /// directory restart) retires on its first frame instead of
    /// delivering to the replacement. Attach is transactional: every
    /// failure after spawn closes/kills the child and awaits its exit,
    /// and no registry entry or pump is left behind.
    pub async fn attach(&self, session_id: &str, env: &StartEnv) -> Result<(), WorkerError> {
        // A resume replaces the current incarnation only after its replacement
        // has completed the handshake. Fresh attaches keep the strict duplicate
        // guard in [`Self::attach_fresh`].
        if env.mode == StartMode::Resume
            && self
                .state
                .workers
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains_key(session_id)
        {
            return self.attach_resume(session_id, env).await;
        }
        self.attach_fresh(session_id, env).await
    }

    /// Prepare a replacement Worker before retiring the current one. The old
    /// entry stays live throughout spawn/ready/start, so any failure leaves it
    /// untouched. The registry swap is the commit point; afterwards the old
    /// pump is tombstoned and the old process is reaped.
    async fn attach_resume(&self, session_id: &str, env: &StartEnv) -> Result<(), WorkerError> {
        let mut env = env.clone();
        env.incarnation = archimedes_codes_harness_core::types::mint_incarnation();
        let env = &env;
        let old_generation = {
            let workers = self.state.workers.lock().unwrap_or_else(|p| p.into_inner());
            let mut attaching = self
                .state
                .attaching_workers
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if !attaching.insert(session_id.to_string()) {
                return Err(WorkerError {
                    kind: WorkerErrorKind::Protocol(format!(
                        "worker for session '{session_id}' is already attaching"
                    )),
                });
            }
            match workers.get(session_id) {
                Some(entry) if !entry.reaping => Some(entry.pump_generation),
                Some(_) => {
                    attaching.remove(session_id);
                    return Err(WorkerError {
                        kind: WorkerErrorKind::Protocol(format!(
                            "worker for session '{session_id}' is already reaping"
                        )),
                    });
                }
                None => None,
            }
        };
        let Some(old_generation) = old_generation else {
            self.state
                .attaching_workers
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(session_id);
            return self.attach_fresh(session_id, env).await;
        };

        let handle = match (self.state.factory).spawn() {
            Ok(handle) => handle,
            Err(error) => {
                self.state
                    .attaching_workers
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(session_id);
                return Err(error);
            }
        };
        let result = async {
            handle.wait_ready(Duration::from_secs(5)).await?;
            debuglog::log(&format!("worker ready: {session_id}"));
            let rx = handle.events();
            let replacement_generation = self.state.mint_pump_generation();
            let old_entry = {
                let mut workers = self.state.workers.lock().unwrap_or_else(|p| p.into_inner());
                let mut retired = self
                    .state
                    .retired_pumps
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                let current_is_old = workers
                    .get(session_id)
                    .is_some_and(|entry| entry.pump_generation == old_generation && !entry.reaping);
                if !current_is_old {
                    return Err(WorkerError {
                        kind: WorkerErrorKind::Protocol(format!(
                            "worker for session '{session_id}' changed during resume"
                        )),
                    });
                }
                handle.send_start(env)?;
                let old_entry = workers
                    .remove(session_id)
                    .expect("the old worker was present at the swap");
                retired
                    .entry(session_id.to_string())
                    .or_default()
                    .insert(old_generation);
                workers.insert(
                    session_id.to_string(),
                    WorkerEntry {
                        handle: handle.clone(),
                        env: env.clone(),
                        reaping: false,
                        pump_generation: replacement_generation,
                        pump_task: None,
                    },
                );
                let pump_task = pump::start_pump_with_receiver(
                    self.state.clone(),
                    self.dead_bound,
                    session_id.to_string(),
                    false,
                    handle.clone(),
                    rx,
                    replacement_generation,
                );
                workers
                    .get_mut(session_id)
                    .expect("resume inserted its replacement")
                    .pump_task = Some(pump_task);
                old_entry
            };
            self.state
                .attaching_workers
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(session_id);
            Ok(old_entry)
        }
        .await;
        let old_entry = match result {
            Ok(old_entry) => old_entry,
            Err(error) => {
                self.state
                    .attaching_workers
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(session_id);
                let _ = handle.send_close();
                let _ = tokio::time::timeout(Duration::from_secs(2), handle.exited()).await;
                let _ = handle.kill().await;
                let _ = tokio::time::timeout(Duration::from_secs(2), handle.exited()).await;
                return Err(error);
            }
        };

        let WorkerEntry {
            handle: old_handle,
            pump_task,
            ..
        } = old_entry;
        if let Some(task) = pump_task {
            task.abort();
            let _ = task.await;
        }
        self.finish_worker_retirement(session_id, old_generation);
        let _ = old_handle.send_close();
        let _ = tokio::time::timeout(Duration::from_secs(3), old_handle.exited()).await;
        let _ = old_handle.kill().await;
        let _ = tokio::time::timeout(Duration::from_secs(3), old_handle.exited()).await;
        Ok(())
    }

    /// Spawn and install one fresh Worker, preserving the original strict
    /// duplicate-attach reservation and transactional cleanup.
    async fn attach_fresh(&self, session_id: &str, env: &StartEnv) -> Result<(), WorkerError> {
        // duplicate attach replaces the live entry and drops its pump handle,
        // leaving the old process running without event delivery.
        {
            let workers = self.state.workers.lock().unwrap_or_else(|p| p.into_inner());
            let mut attaching = self
                .state
                .attaching_workers
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if workers.contains_key(session_id) || !attaching.insert(session_id.to_string()) {
                return Err(WorkerError {
                    kind: WorkerErrorKind::Protocol(format!(
                        "worker for session '{session_id}' is already attached or attaching"
                    )),
                });
            }
        }
        let handle = match (self.state.factory).spawn() {
            Ok(handle) => handle,
            Err(error) => {
                self.state
                    .attaching_workers
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(session_id);
                return Err(error);
            }
        };
        let result = async {
            handle.wait_ready(Duration::from_secs(5)).await?;
            debuglog::log(&format!("worker ready: {session_id}"));
            let rx = handle.events();
            handle.send_start(env)?;
            let pump_generation = self.state.mint_pump_generation();
            // Hold the registry and reservation locks across entry insertion,
            // pump startup, and reservation release. A concurrent detach sees
            // either the complete entry or no entry, never a half-installed one.
            let mut workers = self.state.workers.lock().unwrap_or_else(|p| p.into_inner());
            let mut attaching = self
                .state
                .attaching_workers
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if workers.contains_key(session_id) {
                return Err(WorkerError {
                    kind: WorkerErrorKind::Protocol(format!(
                        "worker for session '{session_id}' was attached concurrently"
                    )),
                });
            }
            workers.insert(
                session_id.to_string(),
                WorkerEntry {
                    handle: handle.clone(),
                    env: env.clone(),
                    reaping: false,
                    pump_generation,
                    pump_task: None,
                },
            );
            let pump_task = pump::start_pump_with_receiver(
                self.state.clone(),
                self.dead_bound,
                session_id.to_string(),
                false,
                handle.clone(),
                rx,
                pump_generation,
            );
            workers
                .get_mut(session_id)
                .expect("attach inserted its worker entry")
                .pump_task = Some(pump_task);
            attaching.remove(session_id);
            drop(attaching);
            drop(workers);
            Ok(())
        }
        .await;
        if result.is_err() {
            self.state
                .attaching_workers
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(session_id);
            // No registry entry was installed by this attempt. Close and reap
            // only the newly spawned process; an existing worker is untouched.
            let _ = handle.send_close();
            let _ = tokio::time::timeout(Duration::from_secs(2), handle.exited()).await;
            let _ = handle.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(2), handle.exited()).await;
        }
        result
    }

    /// Detach a session's Worker (the `workers` map bookkeeping — the
    /// entry is REMOVED (the `Exited` is EXPECTED: NO `on_crash`);
    /// the graceful `close` + 2 s grace + `kill` runs in the
    /// background). Returns the detached handle.
    pub fn detach(&self, session_id: &str) -> Option<WorkerHandle> {
        self.state.detach_worker(session_id)
    }

    /// Detach an idle Worker only if its captured generation still matches.
    /// Returns `true` for the historical no-op when no Worker or attach exists.
    pub fn detach_idle(&self, session_id: &str, generation: Option<u64>) -> bool {
        self.state.detach_worker_idle(session_id, generation)
    }

    /// Retire a main-session Worker for an incarnation restart. The registry
    /// entry and its pump tombstone are installed atomically, and the returned
    /// pump task lets the caller stop delivery before the process exits.
    pub fn take_worker(
        &self,
        session_id: &str,
    ) -> Option<(
        WorkerHandle,
        StartEnv,
        u64,
        Option<tokio::task::JoinHandle<()>>,
    )> {
        let entry = {
            let mut workers = self.state.workers.lock().unwrap_or_else(|p| p.into_inner());
            let mut retired = self
                .state
                .retired_pumps
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let entry = workers.remove(session_id)?;
            retired
                .entry(session_id.to_string())
                .or_default()
                .insert(entry.pump_generation);
            entry
        };
        Some((
            entry.handle,
            entry.env,
            entry.pump_generation,
            entry.pump_task,
        ))
    }

    /// Finish retiring a pump after its task has stopped. This is separate
    /// from `take_worker`: clearing the tombstone while the pump is still
    /// alive would allow one final frame through.
    pub fn finish_worker_retirement(&self, session_id: &str, generation: u64) {
        self.state.clear_retired_pump(session_id, generation);
    }

    /// The pump generation currently recorded for a session's main
    /// Worker entry, or `None` when not attached. Used by the restart
    /// path to confirm the old pump is retired before the replacement
    /// attaches.
    pub fn pump_generation_for(&self, session_id: &str) -> Option<u64> {
        let map = self.state.workers.lock().unwrap_or_else(|p| p.into_inner());
        map.get(session_id).map(|e| e.pump_generation)
    }

    /// Reap ALL attached Workers (a `close` + grace (2 s) + `kill` —
    /// called on app exit; the `reaping` flags make the `Exited`s
    /// EXPECTED — NO `on_crash`).
    pub async fn reap_all(&self) {
        registry::reap_all(&self.state).await;
    }

    /// The Supervisor-side subagent-dispatch flow (a main-session
    /// Worker's `subagent` tool → its `IpcDispatcher` →
    /// `Outbound::SubagentDispatch` → here): resolve the `model_key`
    /// against the effective catalog (the ADR 0020/0066 resolution — the
    /// `agentOverrides` entry is already folded into
    /// `launch.model` by the Worker's `resolve_launch`, soft-degraded),
    /// build the child `StartEnv` (the resolved `Model` with its
    /// provider config, the catalog, `cwd` = `parent_cwd`, `trusted` =
    /// the parent Space's trust — the Supervisor owns the `spaces`
    /// table, `system_prompt` =
    /// `build_child_system_message(launch.system_prompt,
    /// has_todo_tool)` — a `None` there means the child gets NO system
    /// message at all and NO seq-0 row, `mode: FreshChild` (the start
    /// signal that keeps a child out of the main-prompt arm — issue #9),
    /// `enabled_tools` = the FULL three-way rule
    /// VERBATIM, `subagent_enabled: false` — the recursion guard),
    /// spawn the subagent Worker (a fresh ephemeral session —
    /// `mint_session_id`), `wait_ready` + `send_start` + the initial
    /// `prompt` (the `task`), then the drive task (`agent_settled` →
    /// the `SubagentCapture`'s final text → `Completed`; an unexpected
    /// `Exited` → `Failed { reason: Crashed, error: "subagent worker exited
    /// unexpectedly (code N)" }`; the **Dead bound** → `Failed { reason:
    /// Unresponsive, error: "unresponsive" }`; a `SubagentCancel` →
    /// `send_abort` + reap → `Failed { reason: Cancelled }`). EVERY `Failed`
    /// carries the `SubagentCapture`'s partial text + the real usage (ADR 0055
    /// — a **Dead Subagent** is never `Completed`, but its work is not thrown
    /// away). The `Inbound::SubagentResult { id, outcome }` is sent to
    /// the REQUESTING (main-session) Worker. The
    /// `subagent-session-started` / `subagent-closed` UI lifecycle
    /// events fire on the PARENT session's sink (the `subagent.rs:635`
    /// / `721/743` payload shapes — the `metrics` captured from the
    /// subagent's event stream + the wall clock).
    pub fn dispatch_subagent(&self, parent_session_id: &str, wire: SubagentDispatchWire) {
        subagent_flow::dispatch_subagent(
            self.state.clone(),
            self.dead_bound,
            parent_session_id.to_string(),
            wire,
            SubagentOutcomeSink::Requester,
            None,
        );
    }

    /// The in-process `dispatch_native` variant (ADR 0025 Task 5 — the
    /// `SubagentSessionManager` re-plumb): the outcome RESOLVES the
    /// oneshot (NOT delivered to a requesting Worker — there is none),
    /// and the child session id is PRE-MINTED (the caller's
    /// `SubagentCancel` targets it via `cancel_subagent`).
    pub fn dispatch_subagent_to(
        &self,
        parent_session_id: &str,
        wire: SubagentDispatchWire,
        child_session_id: String,
        outcome: tokio::sync::oneshot::Sender<SubagentOutcome>,
    ) {
        subagent_flow::dispatch_subagent(
            self.state.clone(),
            self.dead_bound,
            parent_session_id.to_string(),
            wire,
            SubagentOutcomeSink::Oneshot(std::sync::Arc::new(std::sync::Mutex::new(Some(outcome)))),
            Some(child_session_id),
        );
    }

    /// Dispatch a subagent using an explicit parent [`StartEnv`] (used when the
    /// parent session is hosted by an external ACP harness and therefore has no
    /// native `WorkerEntry` in `state.workers`).
    pub fn dispatch_subagent_with_env(
        &self,
        parent_session_id: &str,
        parent_env: StartEnv,
        wire: SubagentDispatchWire,
        child_session_id: String,
        outcome: tokio::sync::oneshot::Sender<SubagentOutcome>,
    ) {
        subagent_flow::dispatch_subagent_with_env(
            self.state.clone(),
            self.dead_bound,
            parent_session_id.to_string(),
            parent_env,
            wire,
            SubagentOutcomeSink::Oneshot(std::sync::Arc::new(std::sync::Mutex::new(Some(outcome)))),
            Some(child_session_id),
        );
    }

    /// Set the child-cwd registrar (the `lib.rs` late-wire — the persister lives
    /// in the `SessionManager`, which the `WorkerManager` cannot see at construction).
    pub fn set_cwd_registrar(&self, registrar: CwdRegistrar) {
        self.hooks.attach_cwd_registrar(registrar);
    }

    /// Cancel an in-flight subagent dispatch (a parent turn abort —
    /// the `SubagentCancel` flow: `send_abort` + the drive task's
    /// `cancel` flag → the `Cancelled` outcome + the reap).
    pub fn cancel_subagent(&self, session_id: &str) {
        subagent_flow::cancel_subagent_by_child_id(&self.state, session_id);
    }

    // ── Test support (the registry view) ────────────────────────────

    /// Whether a session's `Exited` is EXPECTED (a `detach` / `reap_all` was in
    /// flight — the `SessionManager`'s router `Exited` handling uses this to decide
    /// the `session-closed` cleanup vs. the `on_crash` path): `true` when the
    /// session is NOT in the `workers` map (already `detach`ed) OR is reaping
    /// (`reap_all` set the flag); `false` when it is in the map and NOT reaping
    /// (a crash — the `on_crash` fires).
    pub fn is_exit_expected(&self, session_id: &str) -> bool {
        self.state.is_exit_expected(session_id)
    }

    /// The registry view (the `test_support`-exposed accessor — the
    /// session count). NOT `#[cfg(test)]`-gated: the headless IPC test
    /// (an integration target — the lib's `cfg(test)` is not compiled
    /// there) asserts through the `test_support` accessor.
    pub fn test_session_count(&self) -> usize {
        self.state.worker_count()
    }

    /// The in-flight SUBAGENT view (how many `drives` entries exist — a
    /// subagent Worker is NOT in `workers`, so `test_session_count` never
    /// sees it: the count here is the leak check for a dispatch that was
    /// cancelled / settled but never torn down). NOT `#[cfg(test)]`-gated
    /// (see `test_session_count`).
    pub fn test_drive_count(&self) -> usize {
        self.state.drive_count()
    }

    /// Parent session IDs that currently have at least one in-flight subagent
    /// drive. Used by idle-worker reaping so a parent waiting on a child
    /// subagent is never considered idle.
    pub fn active_drive_parent_ids(&self) -> std::collections::HashSet<String> {
        self.state.active_drive_parent_ids()
    }

    /// The registry view (is the session attached?). NOT `#[cfg(test)]`-gated
    /// (the headless IPC test asserts through it — see `test_session_count`).
    pub fn test_is_attached(&self, session_id: &str) -> bool {
        self.state.is_worker_attached(session_id)
    }

    /// The registry view (are ALL sessions reaping?). NOT `#[cfg(test)]`-gated
    /// (the headless IPC test asserts through it — see `test_session_count`).
    pub fn test_all_reaping(&self) -> bool {
        self.state.all_workers_reaping()
    }

    /// Send a `Config { trusted }` frame to every RUNNING Worker in the
    /// `cwd` Space (the `set_space_trusted` mid-session trust toggle —
    /// the Worker's `StaticTrustSource` flip + the `ControlCmd` queue;
    /// the `trust-space` permission-outcome path is the separate
    /// `respond_permission` `db` write + flip). Returns the number of
    /// Workers the frame was DELIVERED to (a failed send — the Worker
    /// died / the pipe closed — is not counted; a mid-session toggle
    /// for a dead Worker is a no-op, not an error).
    pub fn send_config_to_space(&self, cwd: &str, trusted: bool) -> usize {
        let map = self.state.workers.lock().unwrap_or_else(|p| p.into_inner());
        let mut delivered = 0;
        for entry in map.values() {
            if entry.env.cwd == cwd && entry.handle.send_config(None, None, Some(trusted)).is_ok() {
                delivered += 1;
            }
        }
        delivered
    }

    /// (Fulcrum T3) Mirror the three live-reload fields into a session's
    /// STORED `StartEnv`, after the `config-update` frame was DELIVERED.
    ///
    /// This is the half that makes the push reach CHILDREN, and it is the
    /// reason the registry keeps the env at all: `subagent_flow` builds every
    /// child's five packaged fields from the PARENT's stored env
    /// (`DesktopConfig::from_env(&parent_env)`), so refreshing this copy is
    /// what gives a subagent the edited policy / override layer on the NEXT
    /// dispatch — ADR 0023's "next dispatch, no restart", which a frame sent
    /// only to the parent's stdin would not provide.
    ///
    /// Callers must send FIRST and mirror ONLY on success (finding 12's rule,
    /// the `refresh_live_models` discipline): a frame that never arrived means
    /// the loop never applied it, and mirroring then would make the next child
    /// inherit a policy its parent is not running.
    ///
    /// Only the three fields the frame carries move. `providers` /
    /// `mcp_servers` stay the construction snapshot — the recorded residual
    /// hole — so a mid-session provider or MCP edit still needs a restart.
    pub fn mirror_stored_desktop_config(
        &self,
        session_id: &str,
        file_policy: Option<&archimedes_codes_harness_coding::policy::FilePolicy>,
        web: Option<&archimedes_codes_harness_web::config::WebSettings>,
        agent_overrides: Option<
            &std::collections::HashMap<
                String,
                archimedes_codes_harness_core::config_types::AgentOverrideFields,
            >,
        >,
    ) {
        let mut map = self.state.workers.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = map.get_mut(session_id) else {
            return;
        };
        if let Some(p) = file_policy {
            entry.env.file_policy = p.clone();
        }
        if let Some(w) = web {
            entry.env.web = w.clone();
        }
        if let Some(o) = agent_overrides {
            entry.env.agent_overrides = o.clone();
        }
    }

    /// Send the automatic threshold to every live native Worker, including
    /// subagent drives. The result is keyed by session id and records actual
    /// stdin delivery, never a presumed loop application.
    pub fn send_compaction_update_to_all(
        &self,
        threshold_tokens: Option<u32>,
    ) -> HashMap<String, bool> {
        let handles: Vec<(String, WorkerHandle)> = {
            let workers = self.state.workers.lock().unwrap_or_else(|p| p.into_inner());
            let drives = self.state.drives.lock().unwrap_or_else(|p| p.into_inner());
            workers
                .iter()
                .map(|(id, entry)| (id.clone(), entry.handle.clone()))
                .chain(drives.iter().filter_map(|(id, drive)| {
                    drive.handle.clone().map(|handle| (id.clone(), handle))
                }))
                .collect()
        };
        handles
            .into_iter()
            .map(|(id, handle)| {
                let delivered = handle.send_compaction_update(threshold_tokens).is_ok();
                (id, delivered)
            })
            .collect()
    }

    /// Mirror an automatically delivered compaction threshold into the stored
    /// catalog used to construct future child envelopes.
    pub fn mirror_stored_compaction_threshold(
        &self,
        session_id: &str,
        threshold_tokens: Option<u32>,
    ) {
        let mut map = self.state.workers.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = map.get_mut(session_id) {
            entry.env.catalog.compaction.threshold_tokens = threshold_tokens;
        }
    }

    /// (test only) The ATTACH-time `StartEnv` the registry holds for a session
    /// — the copy `subagent_flow` builds each child's five packaged fields from.
    /// `None` when the session is not attached. Follows the `test_*` naming
    /// convention of the accessors above; production reads this map only through
    /// the typed methods, never through a getter.
    pub fn test_env_for(&self, session_id: &str) -> Option<StartEnv> {
        let map = self.state.workers.lock().unwrap_or_else(|p| p.into_inner());
        map.get(session_id).map(|e| e.env.clone())
    }

    /// Whether the session has a Worker whose process is still running.
    /// Registry presence alone is insufficient: crash paths retain both the
    /// session's `live` row and this entry after the process has exited.
    pub async fn is_worker_running(&self, session_id: &str) -> bool {
        self.state.is_worker_running(session_id).await
    }

    /// The session's `WorkerHandle` (a clone) — `None` when the session is not
    /// attached (or was already reaped). The `SessionManager` uses this to relay
    /// frames (prompt / config / abort / responses) to the session's Worker.
    /// The `drives` fallback (ADR 0025 Task 5 — the `dispatch_native` re-plumb):
    /// a SUBAGENT session's handle is in the `drives` map (the in-flight
    /// dispatchs — the subagent's pending maps live in its Worker; the
    /// `respond_*` commands route through this lookup — main AND subagent
    /// sessions both resolve).
    pub fn handle_for(&self, session_id: &str) -> Option<WorkerHandle> {
        self.state.get_handle_for(session_id)
    }

    /// The TRUE answer moment for a **gate** (ADR 0055 review): the Supervisor's
    /// `respond_permission` / `respond_interactive_request` relay the user's
    /// answer to the session's Worker, and this clears the child's record of it
    /// so teardown stops re-emitting a close for a card the user already
    /// answered. The `session_id` is the CHILD id for a child gate (the gate
    /// payload is stored child-keyed and the Client answers with that same
    /// `sessionId`).
    ///
    /// A MISSING drive is a NO-OP — a main session has no `drives` entry at all,
    /// and a child whose dispatch is already gone has nothing left to tear down.
    ///
    /// This is the ONLY place `open_gates` is cleared: inferring the answer from
    /// the gate's `tool_execution_end` would be wrong, because a cancelled gate
    /// also closes its tool call (the loop fabricates the "permission denied"
    /// result) while the card stays on screen.
    pub fn note_gate_answered(&self, session_id: &str, request_id: &str) {
        let drives = self.state.drives.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(drive) = drives.get(session_id) {
            drive.liveness_tx.send_modify(|l| {
                l.open_gates.remove(request_id);
            });
        }
    }
}

// ── T5/S4 — the crate's subagent-dispatch seam, implemented (plan Step E.2) ───
//
// THE SECOND INSTANTIATION PIN OF S4. `crate::seams::Dispatcher` (the crate's
// own name for `archimedes_codes_harness::seams::Dispatcher` from inside the package) exists
// because `SubagentSessionManager` (moving in S5) currently holds an
// `Arc<WorkerManager>` — edge E2, `subagent.rs:28` — and the crate cannot import
// `archimedes_lib` to keep holding it. After S5 the manager holds
// `Arc<dyn Dispatcher>` and this block is what makes that resolve back here.
//
// The proof S4 asks for is that this COMPILES, not that it runs: both bodies are a
// one-line delegation to the inherent method of the same name, so there is no new
// behaviour to test — the behaviour is `dispatch_subagent_to`'s and
// `cancel_subagent`'s, already covered by `worker_e2e.rs` and the manager's own
// tests. `src-tauri/tests/fulcrum_seams.rs` asserts the instantiation and records
// the deletion that reddens it.
//
// Exactly TWO methods, matching the trait: the plain `dispatch_subagent` above is
// NOT exposed through the seam, because nothing in the crate's set calls it (it is
// the `Outbound::SubagentDispatch` route that answers a requesting Worker rather
// than a oneshot) — the S3 RULING's standing instruction is to stop writing seam
// methods with no caller.
impl crate::seams::Dispatcher for WorkerManager {
    fn dispatch_subagent_to(
        &self,
        parent_session_id: &str,
        wire: crate::worker_types::SubagentDispatchWire,
        child_session_id: String,
        outcome: tokio::sync::oneshot::Sender<crate::subagent_types::SubagentOutcome>,
    ) {
        WorkerManager::dispatch_subagent_to(
            self,
            parent_session_id,
            wire,
            child_session_id,
            outcome,
        );
    }

    fn cancel_subagent(&self, child_session_id: &str) {
        WorkerManager::cancel_subagent(self, child_session_id);
    }
}
