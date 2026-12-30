//! Idle main-session Worker reaping.
//!
//! Main coding sessions run in dedicated `archimedes --worker` child processes
//! (ADR 0025). Without an idle TTL, every coding session opened during a workday
//! keeps its Worker OS process alive indefinitely (~30–50 MiB PSS each), pins its
//! frontend transcript in `useSessions` (`state.sessions`), and keeps
//! `Liveness::is_idle()` permanently `false` so background DB retention
//! (`VACUUM` + WAL truncation) never runs.
//!
//! Narrowed isolated tenants (Chat, Task Assistant, Scratchpad — identified by
//! `SessionStartOverrides::skip_upsert_space == true`) are excluded until their
//! frontend stores transparently resume after `session-closed`.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::{CloseKind, SessionManager, SessionState};

impl SessionManager {
    /// Map of every currently live session id (native Worker or external ACP)
    /// to whether it currently has an agent turn in flight.
    pub fn live_session_states(&self) -> std::collections::HashMap<String, bool> {
        let mut states = self.acp_manager.live_turn_states();
        let sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        for (id, entry) in sessions.iter() {
            if let Some(live) = entry.live.as_ref() {
                let in_turn = live
                    .pending_turn
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .is_some();
                states.insert(id.clone(), in_turn);
            }
        }
        states
    }
}

/// How long a live main-session Worker may sit idle (no turn in flight, no
/// open permission/interactive modal, no active subagent drive) before the
/// retention loop gracefully closes it: **30 minutes**.
pub const DEFAULT_IDLE_WORKER_TTL: Duration = Duration::from_secs(30 * 60);

fn is_narrowed_tenant(row: &SessionState) -> bool {
    row.start_overrides
        .as_ref()
        .is_some_and(|o| o.skip_upsert_space)
}

fn is_row_reapably_idle(
    session_id: &str,
    row: &SessionState,
    active_drive_parents: &HashSet<String>,
    idle_ttl: Duration,
    now: Instant,
) -> bool {
    let Some(live) = row.live.as_ref() else {
        return false;
    };
    if is_narrowed_tenant(row) {
        return false;
    }
    if active_drive_parents.contains(session_id) {
        return false;
    }
    let has_turn = live
        .pending_turn
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .is_some();
    if has_turn {
        return false;
    }
    let has_modal = !live
        .pending_modal_ids
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .is_empty();
    if has_modal {
        return false;
    }
    let already_closing = live
        .close_kind
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .is_some();
    if already_closing {
        return false;
    }
    row.last_activity
        .is_some_and(|at| now.saturating_duration_since(at) >= idle_ttl)
}

impl SessionManager {
    /// Record recent activity on a session so its idle-reap clock resets.
    pub(super) fn touch_activity(&self, session_id: &str) {
        self.with_session_mut(session_id, |row| {
            row.last_activity = Some(Instant::now());
        });
    }

    /// Return the IDs of live Worker-backed coding sessions eligible for idle
    /// reaping at `now` under `idle_ttl`.
    pub fn idle_worker_ids(&self, idle_ttl: Duration, now: Instant) -> Vec<String> {
        let active_drive_parents = self
            .worker_manager
            .get()
            .map(|wm| wm.active_drive_parent_ids())
            .unwrap_or_default();
        let map = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        let mut ids: Vec<String> = map
            .iter()
            .filter(|(id, row)| is_row_reapably_idle(id, row, &active_drive_parents, idle_ttl, now))
            .map(|(id, _)| id.clone())
            .collect();
        ids.sort();
        ids
    }

    /// Atomically verify that `session_id` is still reapably idle and claim
    /// `close_kind = Some(CloseKind::User)` under the `pending_turn` lock.
    ///
    /// Lock order: `self.sessions` → `pending_turn` → `pending_modal_ids` →
    /// `close_kind` (`send_prompt_with_images` acquires `pending_turn` →
    /// `close_kind` without holding `self.sessions`, so there is no cycle).
    /// Once claimed, `send_prompt_with_images` refuses new prompts with
    /// `UnknownSession`, preventing an idle reap from cancelling a racing turn.
    pub(super) fn try_claim_idle_close(
        &self,
        session_id: &str,
        active_drive_parents: &HashSet<String>,
        idle_ttl: Duration,
        now: Instant,
    ) -> bool {
        if active_drive_parents.contains(session_id) {
            return false;
        }
        let map = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        let Some(row) = map.get(session_id) else {
            return false;
        };
        let Some(live) = row.live.as_ref() else {
            return false;
        };
        if is_narrowed_tenant(row) {
            return false;
        }
        if !row
            .last_activity
            .is_some_and(|at| now.saturating_duration_since(at) >= idle_ttl)
        {
            return false;
        }
        let turn_guard = live.pending_turn.lock().unwrap_or_else(|p| p.into_inner());
        if turn_guard.is_some() {
            return false;
        }
        let modals_guard = live
            .pending_modal_ids
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if !modals_guard.is_empty() {
            return false;
        }
        let mut kind_guard = live.close_kind.lock().unwrap_or_else(|p| p.into_inner());
        if kind_guard.is_some() {
            return false;
        }
        *kind_guard = Some(CloseKind::User);
        true
    }

    /// Gracefully close every live main coding Worker that has been idle for
    /// at least `idle_ttl`, returning the IDs that were closed.
    ///
    /// Each close acquires the per-session transition guard, so an idle
    /// reap cannot interleave with a directory change / prompt / rewind.
    pub async fn reap_idle_workers(&self, idle_ttl: Duration) -> Vec<String> {
        let Some(wm) = self.worker_manager.get().cloned() else {
            return Vec::new();
        };
        let candidates = self.idle_worker_ids(idle_ttl, Instant::now());
        let mut reaped = Vec::new();
        for id in candidates {
            // The transition guard is shared with native resume, directory
            // restart, rewind, close and prompt setup. Hold it while claiming
            // and detaching so the idle incarnation cannot be replaced between
            // those operations.
            let guard = self.transition_guard(&id);
            let _transition = guard.lock().await;
            let generation = wm.pump_generation_for(&id);
            let active_drive_parents = wm.active_drive_parent_ids();
            if !self.try_claim_idle_close(&id, &active_drive_parents, idle_ttl, Instant::now()) {
                continue;
            }
            let claimed_generation = generation;
            // Last-chance titling before detach (same ordering as `close_session`).
            self.maybe_name_session(&id);
            if !wm.detach_idle(&id, claimed_generation) {
                self.with_session(&id, |row| {
                    if let Some(live) = row.live.as_ref() {
                        let mut kind = live.close_kind.lock().unwrap_or_else(|p| p.into_inner());
                        if *kind == Some(CloseKind::User) {
                            *kind = None;
                        }
                    }
                });
                continue;
            }
            reaped.push(id);
        }
        reaped
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex as StdMutex};
    use std::time::{Duration, Instant};

    use tokio::sync::oneshot;

    use super::*;
    use crate::agent::errors::SessionError;
    use crate::agent::harness::{Model, ModelCatalog};
    use crate::agent::session::overrides::SessionStartOverrides;
    use crate::agent::session::{CloseKind, LiveWorkerSession};
    use crate::agent::worker::client::{WorkerError, WorkerErrorKind, WorkerHandle};
    use crate::agent::worker::manager::WorkerFactory;
    use crate::agent::worker::protocol::{StartEnv, StartMode};
    use crate::agent::{EventSink, SessionManagerBuilder, StopReason, TranscriptPersister};
    use crate::storage::Db;
    use archimedes_codes_harness::seams::FulcrumPersistence;

    struct DiscardingSink;
    impl EventSink for DiscardingSink {
        fn emit(&self, _event: &str, _payload: serde_json::Value) {}
    }

    struct NeverFactory;
    impl WorkerFactory for NeverFactory {
        fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
            Err(WorkerError {
                kind: WorkerErrorKind::SpawnFailed,
            })
        }
    }

    struct FixtureFactory;
    impl WorkerFactory for FixtureFactory {
        fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
            let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .expect("repo root")
                .join("target/debug/fake_worker");
            WorkerHandle::spawn(&path)
        }
    }

    fn resume_env(session_id: &str) -> StartEnv {
        let model = Model {
            id: "m1".to_string(),
            provider: "fake".to_string(),
            base_url: "http://fake/v1".to_string(),
            api_key: "k".to_string(),
            context_window: 100_000,
            supports_tools: true,
            api: Some("openai-completions".to_string()),
            ..Default::default()
        };
        StartEnv::from_parts(
            session_id.to_string(),
            "/tmp/space".to_string(),
            StartMode::Resume,
            Some(Vec::new()),
            model.clone(),
            ModelCatalog {
                models: vec![model],
                ..Default::default()
            },
            None,
            true,
            None,
            "/tmp/config".to_string(),
            true,
            None,
            None,
        )
    }

    fn seed_live_session(
        mgr: &SessionManager,
        id: &str,
        last_activity: Instant,
        in_turn: bool,
        pending_modal: Option<&str>,
    ) {
        let pending_turn = if in_turn {
            let (tx, _rx) = oneshot::channel::<StopReason>();
            Arc::new(StdMutex::new(Some(tx)))
        } else {
            Arc::new(StdMutex::new(None))
        };
        let mut modals = HashSet::new();
        if let Some(req) = pending_modal {
            modals.insert(req.to_string());
        }
        mgr.with_session_entry(id, |row| {
            row.start_overrides = Some(SessionStartOverrides::default_main());
            row.last_activity = Some(last_activity);
            let mut live = LiveWorkerSession::fresh(PathBuf::from("/tmp"));
            live.pending_turn = pending_turn;
            live.pending_modal_ids = StdMutex::new(modals);
            row.live = Some(live);
        });
    }

    #[test]
    fn idle_worker_ids_selects_only_idle_past_ttl_with_no_turn_or_modal() {
        let mgr = SessionManager::new(PathBuf::from("/tmp"));
        let ttl = Duration::from_secs(30 * 60);
        let now = Instant::now();
        let old = now - Duration::from_secs(31 * 60);
        let fresh = now - Duration::from_secs(5 * 60);

        seed_live_session(&mgr, "s-idle", old, false, None);
        seed_live_session(&mgr, "s-fresh", fresh, false, None);
        seed_live_session(&mgr, "s-in-turn", old, true, None);
        seed_live_session(&mgr, "s-modal", old, false, Some("req-1"));
        // Stalled / non-live row (live == None) must never be selected.
        mgr.with_session_entry("s-non-live", |row| {
            row.last_activity = Some(old);
        });

        let ids = mgr.idle_worker_ids(ttl, now);
        assert_eq!(ids, vec!["s-idle".to_string()]);
    }

    #[test]
    fn idle_worker_ids_excludes_narrowed_tenant_sessions() {
        let mgr = SessionManager::new(PathBuf::from("/tmp"));
        let ttl = Duration::from_secs(30 * 60);
        let now = Instant::now();
        let old = now - Duration::from_secs(45 * 60);

        seed_live_session(&mgr, "s-coding", old, false, None);
        seed_live_session(&mgr, "s-chat-or-ta", old, false, None);
        mgr.with_session_mut("s-chat-or-ta", |row| {
            row.start_overrides = Some(SessionStartOverrides {
                skip_upsert_space: true,
                ..SessionStartOverrides::default_main()
            });
        });

        assert_eq!(
            mgr.idle_worker_ids(ttl, now),
            vec!["s-coding".to_string()],
            "narrowed tenants (Chat, Task Assistant, Scratchpad) must be excluded from idle reaping"
        );
        assert!(
            !mgr.try_claim_idle_close("s-chat-or-ta", &HashSet::new(), ttl, now),
            "atomic claim must also refuse narrowed tenant sessions"
        );
    }

    #[test]
    fn touch_activity_resets_idle_clock() {
        let mgr = SessionManager::new(PathBuf::from("/tmp"));
        let ttl = Duration::from_secs(30 * 60);
        let old = Instant::now() - Duration::from_secs(45 * 60);
        seed_live_session(&mgr, "s-touched", old, false, None);

        assert_eq!(
            mgr.idle_worker_ids(ttl, Instant::now()),
            vec!["s-touched".to_string()]
        );

        mgr.touch_activity("s-touched");
        assert!(
            mgr.idle_worker_ids(ttl, Instant::now()).is_empty(),
            "touch_activity must refresh last_activity so the session is no longer idle"
        );
    }

    #[test]
    fn default_idle_worker_ttl_is_30_minutes() {
        assert_eq!(DEFAULT_IDLE_WORKER_TTL, Duration::from_secs(30 * 60));
    }

    #[tokio::test]
    async fn reap_idle_workers_closes_only_idle_coding_sessions() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db = Arc::new(Db::open(&dir.path().join("t.db")).expect("db opens"));
        let persister = Arc::new(TranscriptPersister::new(
            db.clone() as Arc<dyn FulcrumPersistence>
        ));
        let sink: Arc<dyn EventSink> = Arc::new(DiscardingSink);
        let (mgr, _wm) = SessionManagerBuilder::new(dir.path().to_path_buf(), db, sink, persister)
            .with_worker_factory(Arc::new(NeverFactory))
            .build();

        let ttl = Duration::from_secs(30 * 60);
        let old = Instant::now() - Duration::from_secs(40 * 60);
        let fresh = Instant::now() - Duration::from_secs(60);

        seed_live_session(&mgr, "s-idle", old, false, None);
        seed_live_session(&mgr, "s-fresh", fresh, false, None);
        seed_live_session(&mgr, "s-busy", old, true, None);
        seed_live_session(&mgr, "s-tenant", old, false, None);
        mgr.with_session_mut("s-tenant", |row| {
            row.start_overrides = Some(SessionStartOverrides {
                skip_upsert_space: true,
                ..SessionStartOverrides::default_main()
            });
        });

        let reaped = mgr.reap_idle_workers(ttl).await;
        assert_eq!(reaped, vec!["s-idle".to_string()]);

        let close_kind_of = |id: &str| {
            mgr.with_session(id, |row| {
                row.live
                    .as_ref()
                    .and_then(|l| *l.close_kind.lock().unwrap_or_else(|p| p.into_inner()))
            })
            .flatten()
        };
        assert_eq!(close_kind_of("s-idle"), Some(CloseKind::User));
        assert_eq!(close_kind_of("s-fresh"), None);
        assert_eq!(close_kind_of("s-busy"), None);
        assert_eq!(close_kind_of("s-tenant"), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn idle_reap_waits_for_a_guarded_replacement() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db = Arc::new(Db::open(&dir.path().join("t.db")).expect("db opens"));
        let persister = Arc::new(TranscriptPersister::new(
            db.clone() as Arc<dyn FulcrumPersistence>
        ));
        let sink: Arc<dyn EventSink> = Arc::new(DiscardingSink);
        let (mgr, wm) = SessionManagerBuilder::new(dir.path().to_path_buf(), db, sink, persister)
            .with_worker_factory(Arc::new(FixtureFactory))
            .build();

        let id = "s-idle-replacement";
        seed_live_session(
            &mgr,
            id,
            Instant::now() - Duration::from_secs(40 * 60),
            false,
            None,
        );
        wm.attach(id, &resume_env(id))
            .await
            .expect("initial worker");

        // Hold the same guard used by native resume. The reaper must wait
        // before claiming; the replacement below models the guarded attach and
        // its fresh live/activity state.
        let guard = mgr.transition_guard(id);
        let _held = guard.lock().await;
        let reaping = {
            let mgr = mgr.clone();
            tokio::spawn(async move { mgr.reap_idle_workers(Duration::from_secs(30 * 60)).await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;

        wm.attach(id, &resume_env(id))
            .await
            .expect("guarded replacement worker");
        mgr.with_session_entry(id, |row| {
            row.live = Some(LiveWorkerSession::fresh(PathBuf::from("/tmp")));
            row.last_activity = Some(Instant::now());
        });

        drop(_held);
        let reaped = reaping.await.expect("reaper task");
        assert!(reaped.is_empty(), "the replacement must not be reaped");
        assert!(wm.test_is_attached(id));
        assert!(mgr
            .with_session(id, |row| {
                row.live.as_ref().is_some_and(|live| {
                    live.close_kind
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .is_none()
                })
            })
            .unwrap());
        let _ = wm.detach(id);
    }

    #[tokio::test]
    async fn send_prompt_rejects_session_already_claimed_for_idle_close() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db = Arc::new(Db::open(&dir.path().join("t.db")).expect("db opens"));
        let persister = Arc::new(TranscriptPersister::new(
            db.clone() as Arc<dyn FulcrumPersistence>
        ));
        let sink: Arc<dyn EventSink> = Arc::new(DiscardingSink);
        let (mgr, _wm) = SessionManagerBuilder::new(dir.path().to_path_buf(), db, sink, persister)
            .with_worker_factory(Arc::new(NeverFactory))
            .build();

        let ttl = Duration::from_secs(30 * 60);
        let now = Instant::now();
        let old = now - Duration::from_secs(40 * 60);
        seed_live_session(&mgr, "s-race", old, false, None);

        assert!(
            mgr.try_claim_idle_close("s-race", &HashSet::new(), ttl, now),
            "first idle claim succeeds"
        );
        assert!(
            !mgr.try_claim_idle_close("s-race", &HashSet::new(), ttl, now),
            "second idle claim is rejected"
        );

        let err = mgr
            .send_prompt_with_images("s-race", "hello".to_string(), vec![])
            .await
            .expect_err("prompt must be rejected once idle close is claimed");
        assert!(
            matches!(err, SessionError::UnknownSession { ref id } if id == "s-race"),
            "expected UnknownSession for claimed-closing session, got {err:?}"
        );
        let turn_claimed = mgr
            .with_session("s-race", |row| {
                row.live
                    .as_ref()
                    .is_some_and(|l| l.pending_turn.lock().unwrap().is_some())
            })
            .unwrap_or(false);
        assert!(
            !turn_claimed,
            "rejected prompt must not leave pending_turn occupied"
        );
    }
}
