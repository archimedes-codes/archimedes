//! Idle main-session Worker reaping.
//!
//! Main sessions run in dedicated `archimedes --worker` child processes
//! (ADR 0025). Without an idle TTL, every session opened during a workday keeps
//! its Worker OS process alive indefinitely (~30–50 MiB PSS each), pins its
//! frontend transcript in `useSessions` (`state.sessions`), and keeps
//! `Liveness::is_idle()` permanently `false` so background DB retention
//! (`VACUUM` + WAL truncation) never runs.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::{SessionManager, SessionState};

/// How long a live main-session Worker may sit idle (no turn in flight, no
/// open permission/interactive modal, no active subagent drive) before the
/// retention loop gracefully closes it: **30 minutes**.
pub const DEFAULT_IDLE_WORKER_TTL: Duration = Duration::from_secs(30 * 60);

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

    /// Return the IDs of live Worker-backed main sessions eligible for idle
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

    /// Gracefully close every live main-session Worker that has been idle for
    /// at least `idle_ttl`, returning the IDs that were closed.
    pub async fn reap_idle_workers(&self, idle_ttl: Duration) -> Vec<String> {
        let candidates = self.idle_worker_ids(idle_ttl, Instant::now());
        let mut reaped = Vec::new();
        for id in candidates {
            // Re-check immediately before closing so a prompt, modal, or
            // subagent arriving after the initial scan is never disrupted.
            let still_idle = {
                let active_drive_parents = self
                    .worker_manager
                    .get()
                    .map(|wm| wm.active_drive_parent_ids())
                    .unwrap_or_default();
                let now = Instant::now();
                self.with_session(&id, |row| {
                    is_row_reapably_idle(&id, row, &active_drive_parents, idle_ttl, now)
                })
                .unwrap_or(false)
            };
            if !still_idle {
                continue;
            }
            if self.close_session(&id).await.is_ok() {
                reaped.push(id);
            }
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
    use crate::agent::session::{CloseKind, LiveWorkerSession};
    use crate::agent::worker::client::{WorkerError, WorkerErrorKind, WorkerHandle};
    use crate::agent::worker::manager::WorkerFactory;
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

    fn seed_live_session(
        mgr: &SessionManager,
        id: &str,
        last_activity: Instant,
        in_turn: bool,
        pending_modal: Option<&str>,
    ) {
        let mut modals = HashSet::new();
        if let Some(req) = pending_modal {
            modals.insert(req.to_string());
        }
        let pending_turn = if in_turn {
            let (tx, _rx) = oneshot::channel::<StopReason>();
            Arc::new(StdMutex::new(Some(tx)))
        } else {
            Arc::new(StdMutex::new(None))
        };
        mgr.with_session_entry(id, |row| {
            row.last_activity = Some(last_activity);
            row.live = Some(LiveWorkerSession {
                cwd: PathBuf::from("/tmp"),
                close_kind: Arc::new(StdMutex::new(None)),
                pending_turn,
                cancel_requested: Arc::new(StdMutex::new(false)),
                disposition: Arc::new(StdMutex::new(None)),
                pending_modal_ids: StdMutex::new(modals),
            });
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
    async fn reap_idle_workers_closes_only_idle_sessions() {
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
    }
}
