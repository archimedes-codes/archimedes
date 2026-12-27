use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::task::JoinHandle;

use crate::worker::client::WorkerHandle;
use crate::worker::protocol::StartEnv;

use super::subagent_flow::SubagentDrive;
use super::{WorkerFactory, WorkerHooks};

/// One live Worker (the `attach`-time `StartEnv` + the `reaping`
/// flag — an `Exited` while reaping is EXPECTED: no `on_crash`).
///
/// `pump_generation` is the incarnation-qualified pump retirement
/// token: every pump spawned for this entry carries the SAME value,
/// and a pump whose generation no longer matches the entry's current
/// generation is RETIRED — it must not deliver `on_event` / `on_crash`
/// or any trailing frame after its Worker was replaced. Clearing the
/// live registry row alone is insufficient: a detached Worker's read
/// task can still broadcast frames that an old pump would deliver to
/// the router after a replacement attached. The generation is minted
/// per [`WorkerManager::attach`] and per subagent drive, so an old
/// pump can never alias a replacement's entry.
pub(crate) struct WorkerEntry {
    pub(crate) handle: WorkerHandle,
    pub(crate) env: StartEnv,
    pub(crate) reaping: bool,
    pub(crate) pump_generation: u64,
    /// The task that owns this entry's event pump. `take_worker` retires the
    /// generation and returns this handle so a restart can await the old pump
    /// before attaching its replacement. Ordinary detach deliberately does
    /// not await it: its expected `Exited` still has to reach the router.
    pub(crate) pump_task: Option<JoinHandle<()>>,
}

/// The `WorkerManager`'s `Arc`-backed state (the pump / drive tasks
/// own clones of the `Arc` — the `&self` methods delegate to the
/// `Arc`-backed free functions; the `StdMutex` fields are NOT
/// `Clone`, so the `Arc` wrap is the `'static` move).
pub(crate) struct ManagerState {
    /// session_id → the live Worker (the `attach`-time `StartEnv` —
    /// the `dispatch_subagent` reads the parent's effective `catalog`
    /// / `config_dir` / `trusted` from it — the Supervisor owns them).
    pub(crate) workers: StdMutex<HashMap<String, WorkerEntry>>,
    /// The test seam (production: `current_exe()`; tests: the
    /// `fake_worker` binary).
    pub(crate) factory: Arc<dyn WorkerFactory>,
    /// The Supervisor lifecycle and routing hooks (`WorkerHooks`).
    pub(crate) hooks: Arc<dyn WorkerHooks>,
    /// Sessions whose attach handshake is in flight. The reservation is made
    /// before spawning so concurrent attaches cannot both pass the liveness
    /// check; it never fabricates a WorkerHandle or registry entry.
    pub(crate) attaching_workers: StdMutex<HashSet<String>>,
    /// The in-flight subagent dispatchs (session_id → the drive —
    /// the pump flips the settle watch on `agent_settled`, checks the
    /// `reaping` flag on `Exited`, and the `cancel_subagent` flips
    /// the cancel watch).
    pub(crate) drives: StdMutex<HashMap<String, SubagentDrive>>,
    /// Monotonic pump-generation counter. Every pump spawned for a
    /// session (main Worker or subagent drive) draws the next value;
    /// the entry (or drive) records it, and a pump whose generation
    /// no longer matches is retired before it delivers anything.
    /// This is the concrete retirement seam the native
    /// execution-directory restart relies on: clearing `live` or
    /// removing a registry row cannot stop an old pump's trailing
    /// frames, but a generation mismatch can.
    pub(crate) next_pump_generation: StdMutex<u64>,
    /// Restart-owned pump retirement, keyed by session and generation. A
    /// removed registry entry normally means "ordinary detach": the router
    /// still needs the expected `Exited`. A restart instead inserts a
    /// tombstone before removing the entry, so every old frame—including a
    /// trailing frame and `Exited`—is suppressed even after a replacement
    /// attaches. The tombstone is cleared by the next ordinary detach/close
    /// or by a later restart of the same generation.
    pub(crate) retired_pumps: StdMutex<HashMap<String, HashSet<u64>>>,
}

impl ManagerState {
    pub(crate) fn new(factory: Arc<dyn WorkerFactory>, hooks: Arc<dyn WorkerHooks>) -> Self {
        Self {
            workers: StdMutex::new(HashMap::new()),
            attaching_workers: StdMutex::new(HashSet::new()),
            factory,
            hooks,
            drives: StdMutex::new(HashMap::new()),
            next_pump_generation: StdMutex::new(0),
            retired_pumps: StdMutex::new(HashMap::new()),
        }
    }

    /// Mint the next pump generation. Every pump spawn draws one; the
    /// caller stores it on the entry / drive it attaches.
    pub(crate) fn mint_pump_generation(&self) -> u64 {
        let mut g = self
            .next_pump_generation
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *g += 1;
        *g
    }

    /// Whether a pump carrying `generation` is still current for
    /// `session_id`. Main-session pumps read the `workers` map; a
    /// subagent pump (`is_subagent`) reads the `drives` map.
    ///
    /// RETIREMENT RULE: a pump retires only when its session has a
    /// CURRENT entry / drive with a DIFFERENT generation (a replacement
    /// attached after a restart) or a reaping drive. When the entry is
    /// simply ABSENT (a normal `detach` / `close_session`), the pump
    /// keeps delivering — the router's `is_exit_expected` arm needs the
    /// `Exited` frame to run the expected-exit cleanup (`session-closed`
    /// etc.). Clearing the live registry row alone cannot distinguish
    /// "detached, deliver the exit" from "replaced, retire silently";
    /// the generation token and restart-owned tombstone can.
    pub(crate) fn pump_is_current(
        &self,
        session_id: &str,
        is_subagent: bool,
        generation: u64,
    ) -> bool {
        if is_subagent {
            let drives = self.drives.lock().unwrap_or_else(|p| p.into_inner());
            return match drives.get(session_id) {
                // A replacement drive with a different generation, or a
                // reaping drive: retire the old pump.
                Some(d) => d.pump_generation == generation && !d.reaping,
                // No drive: the dispatch is gone; let the pump deliver its
                // trailing frames (the drive task's teardown handles the exit
                // classification through `publish_pump_exit`).
                None => true,
            };
        }
        // Keep the registry and tombstone locks for the whole decision. A
        // replacement may attach between two separate reads; in that window an
        // old pump could otherwise deliver one final frame to the replacement.
        let workers = self.workers.lock().unwrap_or_else(|p| p.into_inner());
        let retired = self.retired_pumps.lock().unwrap_or_else(|p| p.into_inner());
        if retired
            .get(session_id)
            .is_some_and(|generations| generations.contains(&generation))
        {
            return false;
        }
        match workers.get(session_id) {
            // A replacement entry with a different generation, or a
            // reaping entry: retire the old pump.
            Some(e) => e.pump_generation == generation && !e.reaping,
            // No entry (detached): keep delivering — the router's
            // expected-exit arm needs the `Exited` frame.
            None => true,
        }
    }

    /// Clear a tombstone only after its pump task has been awaited. The task
    /// can no longer deliver frames, so retaining the generation would just
    /// grow this map for the lifetime of the manager.
    pub(crate) fn clear_retired_pump(&self, session_id: &str, generation: u64) {
        let mut retired = self.retired_pumps.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(generations) = retired.get_mut(session_id) {
            generations.remove(&generation);
            if generations.is_empty() {
                retired.remove(session_id);
            }
        }
    }

    pub(crate) fn is_exit_expected(&self, session_id: &str) -> bool {
        let map = self.workers.lock().unwrap_or_else(|p| p.into_inner());
        match map.get(session_id) {
            Some(e) => e.reaping,
            None => true,
        }
    }

    pub(crate) fn worker_count(&self) -> usize {
        self.workers.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    pub(crate) fn drive_count(&self) -> usize {
        self.drives.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    pub(crate) fn active_drive_parent_ids(&self) -> HashSet<String> {
        self.drives
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .map(|d| d.parent_session_id.clone())
            .collect()
    }

    pub(crate) fn is_worker_attached(&self, session_id: &str) -> bool {
        self.workers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(session_id)
    }

    pub(crate) fn all_workers_reaping(&self) -> bool {
        let map = self.workers.lock().unwrap_or_else(|p| p.into_inner());
        map.values().all(|e| e.reaping)
    }

    pub(crate) fn get_handle_for(&self, session_id: &str) -> Option<WorkerHandle> {
        {
            let map = self.workers.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(e) = map.get(session_id) {
                return Some(e.handle.clone());
            }
        }
        self.drives
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .and_then(|d| d.handle.clone())
    }

    /// Whether a registered main-session Worker is genuinely running. Crash and
    /// expected-exit paths deliberately retain registry entries, so presence in
    /// the map is not liveness. Reaping is not live either: its process is being
    /// torn down and a new dispatch must not be blocked by that entry.
    pub(crate) async fn is_worker_running(&self, session_id: &str) -> bool {
        let handle = {
            let map = self.workers.lock().unwrap_or_else(|p| p.into_inner());
            match map.get(session_id) {
                Some(entry) if !entry.reaping => entry.handle.clone(),
                _ => return false,
            }
        };
        handle.is_running().await
    }

    pub(crate) fn detach_worker(&self, session_id: &str) -> Option<WorkerHandle> {
        let entry = {
            let mut map = self.workers.lock().unwrap_or_else(|p| p.into_inner());
            map.remove(session_id)?
        };
        self.finish_detach(entry)
    }

    /// Detach an idle Worker only if its captured generation still matches.
    /// Returns `true` for the historical no-op when no Worker or attach exists.
    pub(crate) fn detach_worker_idle(&self, session_id: &str, generation: Option<u64>) -> bool {
        let entry = {
            let mut workers = self.workers.lock().unwrap_or_else(|p| p.into_inner());
            let attaching = self
                .attaching_workers
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if attaching.contains(session_id) {
                return false;
            }
            match (workers.get(session_id), generation) {
                (Some(entry), Some(expected))
                    if entry.pump_generation == expected && !entry.reaping => {}
                (None, None) => return true,
                _ => return false,
            }
            match workers.remove(session_id) {
                Some(entry) => entry,
                None => return false,
            }
        };
        self.finish_detach(entry).is_some()
    }

    fn finish_detach(&self, entry: WorkerEntry) -> Option<WorkerHandle> {
        // Ordinary detach is not restart retirement: the expected `Exited`
        // must still reach the router. Discard the pump task handle without
        // awaiting it, exactly as the background reap did before.
        drop(entry.pump_task);
        let reap_handle = entry.handle.clone();
        tokio::spawn(async move {
            reap_worker(reap_handle).await;
        });
        Some(entry.handle)
    }
}

/// An UNEXPECTED `Exited` (the `on_crash` fires): the session is still
/// registered (the `workers` map for main sessions, the `drives` map
/// for subagents) AND not reaping. An already-detached / torn-down
/// session (absent from both) is EXPECTED — no `on_crash`.
pub(crate) fn unexpected_exit(
    state: &ManagerState,
    session_id: &str,
    is_subagent: bool,
    generation: u64,
) -> bool {
    if !state.pump_is_current(session_id, is_subagent, generation) {
        return false;
    }
    if is_subagent {
        let drives = state.drives.lock().unwrap_or_else(|p| p.into_inner());
        return drives
            .get(session_id)
            .is_some_and(|drive| drive.pump_generation == generation && !drive.reaping);
    }
    let workers = state.workers.lock().unwrap_or_else(|p| p.into_inner());
    workers
        .get(session_id)
        .is_some_and(|entry| entry.pump_generation == generation && !entry.reaping)
}

/// The graceful reap (the `close` + grace (2 s) + `kill` — the
/// `reaping` flag is set by the caller BEFORE this runs, so the
/// `Exited` is EXPECTED: NO `on_crash`).
pub(crate) async fn reap_worker(handle: WorkerHandle) {
    let _ = handle.send_close();
    let _ = tokio::time::timeout(Duration::from_secs(2), handle.exited()).await;
    let _ = handle.kill().await;
}

/// Reap ALL attached Workers (a `close` + grace (2 s) + `kill` —
/// called on app exit; the `reaping` flags make the `Exited`s
/// EXPECTED — NO `on_crash`).
pub(crate) async fn reap_all(state: &ManagerState) {
    let handles: Vec<WorkerHandle> = {
        let mut map = state.workers.lock().unwrap_or_else(|p| p.into_inner());
        for entry in map.values_mut() {
            entry.reaping = true;
        }
        map.values().map(|e| e.handle.clone()).collect()
    };
    for handle in handles {
        reap_worker(handle).await;
    }
}
