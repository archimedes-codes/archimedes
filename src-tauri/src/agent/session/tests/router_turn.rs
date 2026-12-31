use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use tokio::sync::oneshot;

use super::*;
use crate::agent::crashlog::is_worker_crash_log_name;
use crate::agent::events::RpcEvent;
use crate::agent::session::LiveWorkerSession;

#[test]
fn subagent_agent_settled_does_not_resolve_parent_turn() {
    let manager = SessionManager::new(PathBuf::from("/tmp"));
    let (tx, mut rx) = oneshot::channel();
    let sid = "main-session";
    manager.with_session_entry(sid, |row| {
        row.live = Some(LiveWorkerSession {
            cwd: PathBuf::from("/tmp"),
            close_kind: Arc::new(StdMutex::new(None)),
            pending_turn: Arc::new(StdMutex::new(Some(tx))),
            cancel_requested: Arc::new(StdMutex::new(false)),
            disposition: Arc::new(StdMutex::new(None)),
            pending_modal_ids: StdMutex::new(HashSet::new()),
        });
    });

    // A subagent settles under the parent's delivery id (`is_subagent: true`).
    manager.route_event(
        sid,
        true,
        WorkerInboundEvent::Event(RpcEvent::agent_settled),
    );

    // The parent's turn MUST NOT be resolved!
    assert!(
        rx.try_recv().is_err(),
        "parent turn must still be in flight"
    );

    // When the parent itself settles (`is_subagent: false`), the turn resolves.
    manager.route_event(
        sid,
        false,
        WorkerInboundEvent::Event(RpcEvent::agent_settled),
    );
    assert_eq!(rx.try_recv().unwrap(), StopReason::EndTurn);
}

/// (issue #190) A truncated turn settles as `MaxTokens`, not `EndTurn`.
///
/// The whole desktop half of the fix in one assertion: the engine emits
/// `turn_truncated` BEFORE `turn_end` / `agent_settled` on the same pipe,
/// `route_event` stashes the disposition, and `resolve_turn` maps it. The
/// bug this pins is the SILENT one — a length-truncated turn used to fall
/// through to `EndTurn`, so the composer unlocked, nothing ran, and no
/// error appeared (the turn loop read `FinishReason::Length` at zero sites).
#[test]
fn main_session_turn_truncated_resolves_the_turn_as_max_tokens() {
    let manager = SessionManager::new(PathBuf::from("/tmp"));
    let (tx, mut rx) = oneshot::channel();
    let sid = "main-session";
    manager.with_session_entry(sid, |row| {
        row.live = Some(LiveWorkerSession {
            cwd: PathBuf::from("/tmp"),
            close_kind: Arc::new(StdMutex::new(None)),
            pending_turn: Arc::new(StdMutex::new(Some(tx))),
            cancel_requested: Arc::new(StdMutex::new(false)),
            disposition: Arc::new(StdMutex::new(None)),
            pending_modal_ids: StdMutex::new(HashSet::new()),
        });
    });

    // The engine's order on the pipe: the disposition FIRST, then the settle.
    manager.route_event(
        sid,
        false,
        WorkerInboundEvent::Event(RpcEvent::turn_truncated),
    );
    manager.route_event(
        sid,
        false,
        WorkerInboundEvent::Event(RpcEvent::agent_settled),
    );

    assert_eq!(
        rx.try_recv().unwrap(),
        StopReason::MaxTokens,
        "a truncated turn must settle as max_tokens, not the silent end_turn"
    );
}

/// (issue #193) A turn the ENGINE stopped (its own bound) settles as
/// `MaxTurnRequests`, not `EndTurn`.
///
/// The desktop half of the fix, and the first construction site
/// `StopReason::MaxTurnRequests` has ever had. The engine emits
/// `turn_capped` BEFORE `turn_end` / `agent_settled` on the same pipe (a run
/// of identical refused tool batches — since `archimedes-codes-harness 0.5.1` that run
/// is the ONLY producer of this frame, the per-prompt round bound being
/// deleted with ADR 0116), `route_event` stashes it, `resolve_turn` maps it.
/// The bug this pins is the SAME silent one #190 fixed for `length`: with no
/// arm naming the frame, a capped turn resolved as `end_turn` — the composer
/// unlocked, no footer line, and `attention.ts` announced it as "finished —
/// waiting for you".
#[test]
fn main_session_turn_capped_resolves_the_turn_as_max_turn_requests() {
    let manager = SessionManager::new(PathBuf::from("/tmp"));
    let (tx, mut rx) = oneshot::channel();
    let sid = "main-session";
    manager.with_session_entry(sid, |row| {
        row.live = Some(LiveWorkerSession {
            cwd: PathBuf::from("/tmp"),
            close_kind: Arc::new(StdMutex::new(None)),
            pending_turn: Arc::new(StdMutex::new(Some(tx))),
            cancel_requested: Arc::new(StdMutex::new(false)),
            disposition: Arc::new(StdMutex::new(None)),
            pending_modal_ids: StdMutex::new(HashSet::new()),
        });
    });

    // The engine's order on the pipe: the disposition FIRST, then the settle.
    manager.route_event(sid, false, WorkerInboundEvent::Event(RpcEvent::turn_capped));
    manager.route_event(
        sid,
        false,
        WorkerInboundEvent::Event(RpcEvent::agent_settled),
    );

    assert_eq!(
        rx.try_recv().unwrap(),
        StopReason::MaxTurnRequests,
        "a capped turn must settle as max_turn_requests, not the silent end_turn"
    );
}

/// (issue #190) A CHILD's truncation must not mark its PARENT's turn — the
/// same reason `subagent_agent_settled_does_not_resolve_parent_turn`
/// documents for the settle: a subagent's frames arrive under the parent's
/// delivery id, and the parent's own reply may have ended normally.
#[test]
fn subagent_turn_truncated_leaves_the_parent_resolving_end_turn() {
    let manager = SessionManager::new(PathBuf::from("/tmp"));
    let (tx, mut rx) = oneshot::channel();
    let sid = "main-session";
    manager.with_session_entry(sid, |row| {
        row.live = Some(LiveWorkerSession {
            cwd: PathBuf::from("/tmp"),
            close_kind: Arc::new(StdMutex::new(None)),
            pending_turn: Arc::new(StdMutex::new(Some(tx))),
            cancel_requested: Arc::new(StdMutex::new(false)),
            disposition: Arc::new(StdMutex::new(None)),
            pending_modal_ids: StdMutex::new(HashSet::new()),
        });
    });

    manager.route_event(
        sid,
        true,
        WorkerInboundEvent::Event(RpcEvent::turn_truncated),
    );
    manager.route_event(
        sid,
        false,
        WorkerInboundEvent::Event(RpcEvent::agent_settled),
    );

    assert_eq!(
        rx.try_recv().unwrap(),
        StopReason::EndTurn,
        "a child's truncation is the CHILD's outcome — the parent ended normally"
    );
}

/// (issue #190, ADR 0108's amendment) `Cancelled` BEATS `MaxTokens`: a user who
/// pressed Stop on a turn whose reply was also cut off cancelled it — the
/// more specific fact about what happened.
#[test]
fn cancel_requested_wins_over_truncated() {
    let manager = SessionManager::new(PathBuf::from("/tmp"));
    let (tx, mut rx) = oneshot::channel();
    let sid = "main-session";
    manager.with_session_entry(sid, |row| {
        row.live = Some(LiveWorkerSession {
            cwd: PathBuf::from("/tmp"),
            close_kind: Arc::new(StdMutex::new(None)),
            pending_turn: Arc::new(StdMutex::new(Some(tx))),
            cancel_requested: Arc::new(StdMutex::new(true)),
            disposition: Arc::new(StdMutex::new(Some(TurnDisposition::Truncated))),
            pending_modal_ids: StdMutex::new(HashSet::new()),
        });
    });

    manager.route_event(
        sid,
        false,
        WorkerInboundEvent::Event(RpcEvent::agent_settled),
    );

    assert_eq!(
        rx.try_recv().unwrap(),
        StopReason::Cancelled,
        "Stop beats a truncation (ADR 0108 amendment)"
    );
}

/// (issue #190) A FORCED resolve retires the truncation it ends.
///
/// `resolve_turn` is the flag's only consumer and `send_prompt` its only
/// clearer, so a turn that ends WITHOUT a settle strands the flag: the
/// per-Worker transport is a 256-slot broadcast whose `Lagged` arm logs and
/// `continue`s (`worker/client.rs`), so a dropped `agent_settled` means
/// nothing ever reads the disposition. The crash / close path already forces
/// the turn over regardless of `cancel_requested`; it must clear the flag for
/// the same reason — the flag describes the turn that just ended. Without
/// the clear, the next turn's `send_prompt` clears it only AFTER claiming
/// `pending_turn`, so a late settle in that window resolves the NEW turn with
/// the OLD turn's `MaxTokens`.
#[test]
fn a_forced_resolve_retires_a_stranded_truncation() {
    let manager = SessionManager::new(PathBuf::from("/tmp"));
    let (tx, mut rx) = oneshot::channel();
    let sid = "main-session";
    manager.with_session_entry(sid, |row| {
        row.live = Some(LiveWorkerSession {
            cwd: PathBuf::from("/tmp"),
            close_kind: Arc::new(StdMutex::new(None)),
            pending_turn: Arc::new(StdMutex::new(Some(tx))),
            cancel_requested: Arc::new(StdMutex::new(false)),
            disposition: Arc::new(StdMutex::new(Some(TurnDisposition::Truncated))),
            pending_modal_ids: StdMutex::new(HashSet::new()),
        });
    });

    // The crash: the forced resolve ends the turn (`Cancelled` unlocks the
    // composer) and the row stays LIVE — which is exactly the shape that
    // strands the flag, since the live entry survives to seed the next turn.
    manager.handle_crash(sid, Some(1), None);

    assert_eq!(
        rx.try_recv().unwrap(),
        StopReason::Cancelled,
        "the crash forces the turn to Cancelled"
    );
    let stranded = manager
        .with_session(sid, |s| {
            s.live
                .as_ref()
                .map(|live| *live.disposition.lock().unwrap_or_else(|p| p.into_inner()))
        })
        .flatten();
    assert_eq!(
        stranded,
        Some(None),
        "a forced resolve ends the turn the truncation describes — the flag \
             must not outlive it and strand a stale MaxTokens for the next turn"
    );
}

/// (issue #193, ADR 0108's amendment) `Cancelled` BEATS a cap: a user who
/// pressed Stop on a turn the engine also stopped cancelled it — the more
/// specific fact about what happened. Same precedence as
/// `cancel_requested_wins_over_truncated`, and the reason the exhaustive
/// match puts `(true, _)` FIRST.
///
/// The cap is stashed through the REAL event path rather than hand-seeded, so
/// the first assertion proves the test is not vacuous — under a `resolve_turn`
/// with no arm naming `turn_capped` the slot is empty and "Stop wins" is
/// trivially true of nothing.
#[test]
fn cancel_requested_wins_over_a_cap() {
    let manager = SessionManager::new(PathBuf::from("/tmp"));
    let (tx, mut rx) = oneshot::channel();
    let sid = "main-session";
    manager.with_session_entry(sid, |row| {
        row.live = Some(LiveWorkerSession {
            cwd: PathBuf::from("/tmp"),
            close_kind: Arc::new(StdMutex::new(None)),
            pending_turn: Arc::new(StdMutex::new(Some(tx))),
            cancel_requested: Arc::new(StdMutex::new(false)),
            disposition: Arc::new(StdMutex::new(None)),
            pending_modal_ids: StdMutex::new(HashSet::new()),
        });
    });

    // Precondition: the cap is stashed (so the precedence below is real).
    manager.route_event(sid, false, WorkerInboundEvent::Event(RpcEvent::turn_capped));
    let stashed = manager
        .with_session(sid, |s| {
            s.live
                .as_ref()
                .map(|live| *live.disposition.lock().unwrap_or_else(|p| p.into_inner()))
        })
        .flatten();
    assert_eq!(
        stashed,
        Some(Some(TurnDisposition::Capped)),
        "precondition: the router stashed the cap as a disposition"
    );

    // The Stop lands after the cap (the user pressed Stop on a capped turn).
    *manager
        .with_session(sid, |s| {
            s.live.as_ref().map(|live| live.cancel_requested.clone())
        })
        .flatten()
        .expect("the live row is still there")
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = true;

    manager.route_event(
        sid,
        false,
        WorkerInboundEvent::Event(RpcEvent::agent_settled),
    );

    assert_eq!(
        rx.try_recv().unwrap(),
        StopReason::Cancelled,
        "Stop beats the engine's own bound (ADR 0108 amendment)"
    );
}

/// (issue #193) A FORCED resolve retires the CAP it ends — the same stranded-
/// disposition bug `a_forced_resolve_retires_a_stranded_truncation` exists to
/// prevent, for the new variant. A cap that outlives its turn resolves the
/// NEXT turn as `max_turn_requests` (see that test for the full mechanism:
/// `resolve_turn` is the only consumer, `send_prompt` clears only AFTER
/// claiming the slot, and the Worker's broadcast can drop an
/// `agent_settled` off a LIVING Worker).
#[test]
fn a_forced_resolve_retires_a_stranded_cap() {
    let manager = SessionManager::new(PathBuf::from("/tmp"));
    let (tx, mut rx) = oneshot::channel();
    let sid = "main-session";
    manager.with_session_entry(sid, |row| {
        row.live = Some(LiveWorkerSession {
            cwd: PathBuf::from("/tmp"),
            close_kind: Arc::new(StdMutex::new(None)),
            pending_turn: Arc::new(StdMutex::new(Some(tx))),
            cancel_requested: Arc::new(StdMutex::new(false)),
            disposition: Arc::new(StdMutex::new(None)),
            pending_modal_ids: StdMutex::new(HashSet::new()),
        });
    });

    // Stash the cap through the real event path (no arm → nothing is stashed,
    // which is what makes the clear un-testable until the stash exists).
    manager.route_event(sid, false, WorkerInboundEvent::Event(RpcEvent::turn_capped));
    let stashed = manager
        .with_session(sid, |s| {
            s.live
                .as_ref()
                .map(|live| *live.disposition.lock().unwrap_or_else(|p| p.into_inner()))
        })
        .flatten();
    assert_eq!(
        stashed,
        Some(Some(TurnDisposition::Capped)),
        "precondition: the router stashed the cap"
    );

    // The crash: the forced resolve ends the turn and the row stays LIVE —
    // exactly the shape that strands the disposition.
    manager.handle_crash(sid, Some(1), None);

    assert_eq!(
        rx.try_recv().unwrap(),
        StopReason::Cancelled,
        "the crash forces the turn to Cancelled"
    );
    let stranded = manager
        .with_session(sid, |s| {
            s.live
                .as_ref()
                .map(|live| *live.disposition.lock().unwrap_or_else(|p| p.into_inner()))
        })
        .flatten();
    assert_eq!(
        stranded,
        Some(None),
        "a forced resolve ends the turn the cap describes — the disposition \
             must not outlive it and strand a stale max_turn_requests for the \
             next turn"
    );
}

#[test]
fn subagent_exited_does_not_close_parent_session() {
    let manager = SessionManager::new(PathBuf::from("/tmp"));
    let (tx, mut rx) = oneshot::channel();
    let sid = "main-session";
    manager.with_session_entry(sid, |row| {
        row.live = Some(LiveWorkerSession {
            cwd: PathBuf::from("/tmp"),
            close_kind: Arc::new(StdMutex::new(None)),
            pending_turn: Arc::new(StdMutex::new(Some(tx))),
            cancel_requested: Arc::new(StdMutex::new(false)),
            disposition: Arc::new(StdMutex::new(None)),
            pending_modal_ids: StdMutex::new(HashSet::new()),
        });
    });

    // A subagent exits under the parent's delivery id (`is_subagent: true`).
    manager.route_event(sid, true, WorkerInboundEvent::Exited(Some(0)));

    // The parent's session must still be live and pending turn untouched!
    // (The same `contains_key` predicate the `live` map answered — now the
    // row's `live` slice, read through the accessor.)
    assert!(manager
        .with_session(sid, |s| s.live.is_some())
        .unwrap_or(false));
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn fetch_render_request_does_not_track_modal() {
    let manager = SessionManager::new(PathBuf::from("/tmp"));
    let sid = "main-session";
    manager.with_session_entry(sid, |row| {
        row.live = Some(LiveWorkerSession {
            cwd: PathBuf::from("/tmp"),
            close_kind: Arc::new(StdMutex::new(None)),
            pending_turn: Arc::new(StdMutex::new(None)),
            cancel_requested: Arc::new(StdMutex::new(false)),
            disposition: Arc::new(StdMutex::new(None)),
            pending_modal_ids: StdMutex::new(HashSet::new()),
        });
    });

    manager.route_event(
        sid,
        false,
        WorkerInboundEvent::FetchRenderRequest {
            id: "render-1".to_string(),
            payload: serde_json::json!({
                "sessionId": sid,
                "requestId": "render-1",
                "url": "https://example.com",
                "timeoutMs": 5000,
            }),
        },
    );

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let modals = manager
        .with_session(sid, |s| {
            s.live
                .as_ref()
                .map(|session| session.pending_modal_ids.lock().unwrap().clone())
        })
        .flatten()
        .expect("the seeded live session is still there");
    assert!(
        !modals.contains("render-1"),
        "fetch render request must NOT be tracked as a user modal"
    );
}

/// The crash-log NAME matcher accepts BOTH shapes — the pre-amendment
/// `crash-<ts>-worker.log` and the pid-stamped `crash-<ts>-worker-<pid>.log`
/// — because the rename and the matcher land in one commit: a banner
/// whose link silently stops matching is invisible to the integration
/// suite (`tests/ipc.rs`'s crash case asserts only `at`, never
/// `crashLog`).
///
/// Tested as a PURE function (no filesystem) on purpose: the two shapes
/// it accepts are a string rule, and the selector that consumes it
/// ([`find_crash_log_for_pid`]) is tested separately over temp dirs.
#[test]
fn is_worker_crash_log_name_accepts_both_shapes() {
    // The pre-amendment shape (still on disk from before the rename)
    // and the pid-stamped shape.
    assert!(
        is_worker_crash_log_name("crash-1-worker.log"),
        "the pid-less pre-amendment name still matches"
    );
    assert!(
        is_worker_crash_log_name("crash-1-worker-4242.log"),
        "the pid-stamped name matches"
    );

    // Every negative: a different tag, an empty pid, a non-numeric
    // pid, the wrong extension, and a name that merely ENDS like ours
    // without the `crash-` prefix.
    for rejected in [
        "crash-1-supervisor.log",
        "crash-1-worker-.log",
        "crash-1-worker-abc.log",
        "crash-1-worker-4242.txt",
        "notes-worker-1.log",
    ] {
        assert!(
            !is_worker_crash_log_name(rejected),
            "`{rejected}` is not a Worker crash log"
        );
    }
}

// ── The pid-based crash-log selector ──────────────────────────────────

/// Seed `<dir>/<name>` with a given age (seconds ago), so a test can
/// state which of two crash logs is the NEWER one without racing the
/// filesystem's mtime granularity. `now - secs_ago` — the larger
/// `secs_ago`, the OLDER the file.
fn seed_crash_log(dir: &std::path::Path, name: &str, secs_ago: u64) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, "x").expect("the seeded crash log is writable");
    let mtime = std::time::SystemTime::now() - std::time::Duration::from_secs(secs_ago);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("the seeded crash log is re-openable")
        .set_modified(mtime)
        .expect("the seeded crash log's mtime is settable");
    path
}

/// A throwaway directory to seed crash logs into (the selector takes
/// the directory — that is the whole point of Task 6's seam).
///
/// An owning [`ScratchDir`](crate::test_support::ScratchDir) (#96 task 04):
/// this used to mint a bare `crashsel-{uuid}` and remove nothing, leaking
/// one dir per test per run. The prefix stays VERBATIM — only the tag is
/// new — so #96's census keeps attributing it here.
fn crash_dir() -> crate::test_support::ScratchDir {
    crate::test_support::ScratchDir::in_env_temp("crashsel-", "select")
}

/// Attribution is by IDENTITY, not by recency: with N concurrent
/// **Subagent** Workers, the newest log on disk is routinely a
/// *different* Worker's crash, and a banner that names it sends the
/// user to the wrong post-mortem. The pid the Supervisor holds (the
/// handle's, captured at spawn) picks the owner's log even when some
/// other Worker died LATER.
#[test]
fn the_pid_named_log_wins_over_a_newer_foreign_one() {
    let dir = crash_dir();
    let mine = seed_crash_log(&dir, "crash-1000-worker-4242.log", 120);
    // A FOREIGN Worker's crash, stamped NEWER — recency would pick it.
    seed_crash_log(&dir, "crash-2000-worker-9999.log", 0);

    assert_eq!(
        find_crash_log_for_pid(&dir, Some(4242)).as_deref(),
        Some(mine.as_path()),
        "the log belonging to pid 4242 wins over a newer foreign crash log"
    );
}

/// A crash log written before the pid stamping landed sits in the
/// user's data dir with NO pid in its name, and a crash whose pid the
/// Supervisor could not capture queries with `None` — that pair must
/// still resolve, or the amendment silently drops the banner's link
/// for exactly the users whose old logs are already on disk.
#[test]
fn a_pid_less_log_is_still_found_when_the_pid_is_unknown() {
    let dir = crash_dir();
    let old = seed_crash_log(&dir, "crash-1000-worker.log", 0);

    assert_eq!(
        find_crash_log_for_pid(&dir, None).as_deref(),
        Some(old.as_path()),
        "the pre-amendment pid-less log is still attributed when no pid is known"
    );
}

/// A pid-less query never blames a log that names a SPECIFIC process.
///
/// ⚠ This is NOT a vacuous clause, which is easy to assume:
/// [`is_worker_crash_log_name`] accepts BOTH name shapes (so a rename can
/// never strand the banner), which means a pid-stamped name DOES satisfy
/// the predicate — only this suffix check keeps it out of a pid-less
/// answer. Delete it and a query that explicitly does not know a pid
/// picks a named process's log.
#[test]
fn a_pid_less_query_never_names_a_pid_stamped_log() {
    let dir = crash_dir();
    // Only pid-stamped logs — nobody's pid is known, so nothing is
    // attributable to an anonymous query.
    seed_crash_log(&dir, "crash-1000-worker-4242.log", 0);

    assert_eq!(
        find_crash_log_for_pid(&dir, None),
        None,
        "a query with no pid must not answer with a log that names pid 4242"
    );
}

/// A pid that matches NOTHING yields `None`, NOT "the newest log I
/// could find". The old recency rule always returned *a* path, so a
/// crashed Worker whose log was already pruned pointed the user at an
/// unrelated crash — a wrong link is worse than no link, and
/// `StalledInfo.crash_log` is an `Option` the banner already renders.
#[test]
fn an_unmatched_pid_returns_no_log_rather_than_guessing() {
    let dir = crash_dir();
    // A perfectly good Worker crash log — belonging to somebody else.
    seed_crash_log(&dir, "crash-2000-worker-9999.log", 0);
    // And a file whose TAIL matches the queried pid but that is no crash
    // log at all: the pid tail alone must not be the whole rule (the
    // shared `crash-`-anchored predicate still has to agree).
    seed_crash_log(&dir, "notes-worker-1.log", 0);

    assert_eq!(
        find_crash_log_for_pid(&dir, Some(1)),
        None,
        "a pid with no matching log must not borrow another Worker's crash, \
             and must not pick a non-crash file that merely ends `worker-1.log`"
    );
}

#[test]
fn sink_frame_interactive_event_todos_update_persists_for_main_not_subagent() {
    let dir = crate::test_support::ScratchDir::in_env_temp("router-todos-", "persist");
    let db = Arc::new(crate::storage::Db::open(&dir.join("t.db")).unwrap());

    let mut manager = SessionManager::new(dir.to_path_buf());
    manager.attach_db(db.clone());

    struct LocalTestSink {
        emitted: Arc<StdMutex<Vec<(String, serde_json::Value)>>>,
    }
    impl crate::agent::events::EventSink for LocalTestSink {
        fn emit(&self, event: &str, payload: serde_json::Value) {
            self.emitted
                .lock()
                .unwrap()
                .push((event.to_string(), payload));
        }
    }
    let emitted = Arc::new(StdMutex::new(Vec::new()));
    manager.set_sink(Arc::new(LocalTestSink {
        emitted: emitted.clone(),
    }));

    let main_sid = "main-session";
    let sub_sid = "sub-session";

    db.record_session(&crate::agent::SessionInfo {
        session_id: main_sid.to_string(),
        cwd: dir.to_path_buf(),
        capabilities: serde_json::Value::Null,
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .unwrap();

    db.record_session(&crate::agent::SessionInfo {
        session_id: sub_sid.to_string(),
        cwd: dir.to_path_buf(),
        capabilities: serde_json::Value::Null,
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: true,
    })
    .unwrap();

    let todos_payload = serde_json::json!({
        "sessionId": main_sid,
        "seq": 0,
        "event": "todos_update",
        "payload": {
            "source": "native",
            "todos": [
                { "content": "do laundry", "status": "pending" }
            ]
        }
    });

    // (a) Main session (is_subagent: false):
    // receiving SinkFrame writes todos_json in db AND re-emits to sink.
    manager.route_event(
        main_sid,
        false,
        WorkerInboundEvent::SinkFrame {
            event: "interactive-event".to_string(),
            payload: todos_payload.clone(),
        },
    );

    let stored = db
        .session_todos(main_sid)
        .unwrap()
        .expect("main session todos should be stored");
    assert!(stored.contains("do laundry"));
    {
        let frames = emitted.lock().unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].0, "interactive-event");
        assert_eq!(frames[0].1, todos_payload);
    }

    // (b) Subagent session (is_subagent: true):
    // receiving the same frame does NOT touch db.session_todos(sub_sid)
    let sub_payload = serde_json::json!({
        "sessionId": sub_sid,
        "seq": 0,
        "event": "todos_update",
        "payload": {
            "source": "native",
            "todos": [
                { "content": "subagent work", "status": "pending" }
            ]
        }
    });
    manager.route_event(
        sub_sid,
        true,
        WorkerInboundEvent::SinkFrame {
            event: "interactive-event".to_string(),
            payload: sub_payload.clone(),
        },
    );

    assert_eq!(
        db.session_todos(sub_sid).unwrap(),
        None,
        "subagent todos must not be written to db"
    );
    {
        let frames = emitted.lock().unwrap();
        assert_eq!(frames.len(), 2, "sink frame is still re-emitted to UI");
        assert_eq!(frames[1].0, "interactive-event");
        assert_eq!(frames[1].1, sub_payload);
    }
}

/// What `manager_with_rows` hands back. The scratch dir comes FIRST so a
/// caller that destructures it into a `_dir` binding declared first drops
/// it LAST — the `Db`'s SQLite file lives INSIDE the dir (the same
/// ordering rule the `persist.rs` `temp_db` doc records; Linux cannot show
/// the failure, Windows can). Named because a 4-tuple return trips
/// `clippy::type_complexity` and this crate runs clippy at 0 warnings.
pub(in crate::agent::session) type Harness = (
    crate::test_support::ScratchDir,
    SessionManager,
    Arc<crate::storage::Db>,
    Arc<StdMutex<Vec<(String, serde_json::Value)>>>,
);

/// A harness: a `SessionManager` over a real `Db` + a recording sink (its
/// `persister` wired by `attach_db`), with EXACTLY the rows `rows` names
/// pre-recorded (`(session_id, is_subagent)`).
///
/// Which rows exist is the caller's business on purpose: a test that wants
/// the ROUTER's gate alone pre-seeds both rows (`manager_with_rows`), while
/// a test that wants the row-ensure in the frame — the shape a cold child
/// really has — seeds only the parent.
pub(in crate::agent::session) fn manager_seeded(tag: &str, rows: &[(&str, bool)]) -> Harness {
    let dir = crate::test_support::ScratchDir::in_env_temp(tag, "persist");
    let db = Arc::new(crate::storage::Db::open(&dir.join("t.db")).unwrap());

    struct LocalTestSink {
        emitted: Arc<StdMutex<Vec<(String, serde_json::Value)>>>,
    }
    impl crate::agent::events::EventSink for LocalTestSink {
        fn emit(&self, event: &str, payload: serde_json::Value) {
            self.emitted
                .lock()
                .unwrap()
                .push((event.to_string(), payload));
        }
    }
    let emitted = Arc::new(StdMutex::new(Vec::new()));

    let mut manager = SessionManager::new(dir.to_path_buf());
    manager.attach_db(db.clone());
    manager.set_sink(Arc::new(LocalTestSink {
        emitted: emitted.clone(),
    }));

    for (sid, is_subagent) in rows {
        db.record_session(&crate::agent::SessionInfo {
            session_id: sid.to_string(),
            cwd: dir.to_path_buf(),
            capabilities: serde_json::Value::Null,
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: *is_subagent,
        })
        .unwrap();
    }
    (dir, manager, db, emitted)
}

/// The both-rows harness: parent AND child rows pre-recorded, so the test
/// sees the ROUTER's gate and its target extraction with the persister's
/// row-ensure already out of the way (the row-ensure has its own pin in
/// `persist.rs`).
fn manager_with_rows(tag: &str, main_sid: &str, sub_sid: &str) -> Harness {
    manager_seeded(tag, &[(main_sid, false), (sub_sid, true)])
}

/// The gate is narrowed PER EVENT, not deleted: a subagent's own
/// `cost_update` now persists to the CHILD's row (a child's spend is its
/// own money, and issue #105 needs the child's stored figure to match its
/// card), while a subagent's `todos_update` STILL does not — the todo
/// panel is a main-session surface, and that half is pinned unmodified by
/// `sink_frame_interactive_event_todos_update_persists_for_main_not_subagent`.
/// Re-emission to the UI is unaffected either way (the sink arm is
/// unconditional).
///
/// The delivery mirrors the PUMP's real shape, not a convenient one: a
/// subagent's frames arrive under the PARENT's delivery id (`pump.rs`'s
/// `delivery_id`) with the CHILD's id only in the payload's `sessionId`.
/// So this test also pins WHICH row the child's money lands on — the
/// child's. Getting that wrong is not cosmetic, and since Fulcrum T2 the
/// failure mode has changed SHAPE: the frames carry TOTALS and the write
/// overwrites, so a child's figure routed to the parent's delivery id would
/// not accumulate onto the parent — it would REPLACE the parent's own total
/// with the child's, silently losing the parent's money. (The retired
/// roll-up compounded this: it overwrote the parent's row with the child's
/// total too, so the parent's own spend was unrecoverable — which is the
/// same two-writers-on-one-key defect the roll-up's removal ended.)
#[test]
fn a_subagent_cost_frame_persists_but_a_subagent_todo_frame_still_does_not() {
    let (main_sid, sub_sid) = ("main-session", "sub-session");
    let (_dir, manager, db, emitted) = manager_with_rows("router-cost", main_sid, sub_sid);

    // Delivered under the PARENT's id (what the pump does), payload keyed
    // to the CHILD (what the emitting loop writes).
    manager.route_event(
        main_sid,
        true,
        WorkerInboundEvent::SinkFrame {
            event: "interactive-event".to_string(),
            payload: serde_json::json!({
                "sessionId": sub_sid,
                "seq": 0,
                "event": "cost_update",
                "payload": { "costUsd": 0.00001243, "source": "main" },
            }),
        },
    );
    assert_eq!(
        db.session_cost(sub_sid).unwrap(),
        Some(0.00001243),
        "a child's own cost frame writes the CHILD's row"
    );
    assert_eq!(
        db.session_cost(main_sid).unwrap(),
        None,
        "the child's money must NOT land on the delivery id's row — that id \
             is the PARENT's, and a snapshot write there would replace the \
             parent's own total with the child's figure"
    );

    // A LATER frame from the same child carries the child's NEW total, and
    // the child's row reads exactly that — the stored figure EQUALS the last
    // frame's total (the snapshot contract), where the retired increment
    // would have read the sum `0.00003243`.
    manager.route_event(
        main_sid,
        true,
        WorkerInboundEvent::SinkFrame {
            event: "interactive-event".to_string(),
            payload: serde_json::json!({
                "sessionId": sub_sid,
                "seq": 0,
                "event": "cost_update",
                "payload": { "costUsd": 0.00002, "source": "main" },
            }),
        },
    );
    assert_eq!(
        db.session_cost(sub_sid).unwrap(),
        Some(0.00002),
        "the child's row tracks the LAST total, not the sum of its frames"
    );

    manager.route_event(
        main_sid,
        true,
        WorkerInboundEvent::SinkFrame {
            event: "interactive-event".to_string(),
            payload: serde_json::json!({
                "sessionId": sub_sid,
                "seq": 0,
                "event": "todos_update",
                "payload": {
                    "source": "native",
                    "todos": [{ "content": "subagent work", "status": "pending" }],
                },
            }),
        },
    );
    assert_eq!(
        db.session_todos(sub_sid).unwrap(),
        None,
        "todos persistence stays MAIN-ONLY — the gate must not be widened \
             generically (this is the assertion the pre-existing gate test pins)"
    );
    assert_eq!(
        db.session_todos(main_sid).unwrap(),
        None,
        "and a child's todo frame must not be redirected onto the parent's row either"
    );

    let frames = emitted.lock().unwrap();
    assert_eq!(
        frames.len(),
        3,
        "every frame is still re-emitted to the UI verbatim (two cost frames \
             and one todo frame)"
    );
    assert_eq!(frames[0].1["event"], "cost_update");
    assert_eq!(frames[1].1["event"], "cost_update");
    assert_eq!(frames[2].1["event"], "todos_update");
}

/// A COLD child's first cost frame — the row does not exist yet — still
/// lands on the CHILD's row, created by the persister's `ensure_session_row`,
/// under the PARENT's delivery id.
///
/// Why this needs a router-level pin at all: `persist.rs`'s
/// `a_cost_frame_for_a_session_with_no_row_yet_still_persists` proves the
/// no-row case by calling `apply_interactive_event` DIRECTLY with the child
/// id — so the target the router computes is never involved. And the two
/// sibling router pins pre-record BOTH rows, so the row-ensure is never
/// involved. Neither half covers the combination, which is exactly what the
/// real wire delivers: the pump re-targets a child frame's delivery id to
/// the PARENT (`pump.rs`'s `delivery_id`) while the loop stamps the payload
/// with the CHILD's `sessionId`, and the child's row is created by THIS
/// frame.
///
/// The combination is load-bearing in both directions. If the router keyed
/// the write off the delivery id (`session_id`) instead of extracting the
/// payload's id, the money would land on the parent's row — and here it
/// would ALSO create the parent's `cost_usd` before the parent had spent
/// anything, so the parent's row would carry a child's figure as its own
/// total, and the snapshot write would leave no trace of what it replaced
/// (the parent's own money then unrecoverable — the same last-frame-wins loss
/// that made the retired parent-keyed roll-up a defect rather than a
/// feature). And if the row-ensure were dropped for this path,
/// `record_session_cost`'s silent no-op on a missing row would discard the
/// child's first figure without a sound — the child's card would show a cost
/// its row never had.
#[test]
fn a_childs_first_cost_frame_under_the_parents_delivery_id_creates_and_writes_the_childs_row() {
    let (main_sid, sub_sid) = ("parent-cold", "child-cold");
    // ONLY the parent's row exists — the child is COLD (no `StoreFrame` has
    // created its row yet, which is the real ordering for a fast first call).
    let (_dir, manager, db, emitted) = manager_seeded("router-cold-child", &[(main_sid, false)]);
    assert!(
        db.session(sub_sid).unwrap().is_none(),
        "precondition: the child has NO row at all"
    );

    // Delivered under the PARENT's id (what the pump does), payload keyed
    // to the CHILD (what the emitting loop writes) — `is_subagent: true`.
    manager.route_event(
        main_sid,
        true,
        WorkerInboundEvent::SinkFrame {
            event: "interactive-event".to_string(),
            payload: serde_json::json!({
                "sessionId": sub_sid,
                "seq": 0,
                "event": "cost_update",
                "payload": { "costUsd": 0.00001243, "source": "main" },
            }),
        },
    );

    // The row now exists — created by THIS frame — and carries the flag.
    let row = db
        .session(sub_sid)
        .unwrap()
        .expect("the router must reach the persister's ensure_session_row for a no-row child");
    assert!(
        row.is_subagent,
        "the row the router's target created is the ephemeral CHILD row"
    );
    assert_eq!(
        db.session_cost(sub_sid).unwrap(),
        Some(0.00001243),
        "the child's first total lands on the CHILD's row, not into the void \
             (a first frame's total IS that call's figure — the loop started at zero)"
    );
    assert_eq!(
        db.session_cost(main_sid).unwrap(),
        None,
        "the delivery id is the PARENT's: nothing of the child's money may \
             touch its row (that id has no figure yet, and a snapshot write would \
             leave the parent reporting a child's spend as its own)"
    );

    let frames = emitted.lock().unwrap();
    assert_eq!(
        frames.len(),
        1,
        "re-emission is unaffected — the UI still sees the frame verbatim"
    );
    assert_eq!(frames[0].0, "interactive-event");
    assert_eq!(frames[0].1["sessionId"], sub_sid);
}

/// A PARENT-KEYED cost frame's persistence, proven where a `Db` is
/// reachable.
///
/// The frame synthesised below IS the envelope the parent's own loop emits
/// — `emit_cost_update` for its own calls and `fold_child_cost` for a
/// child's, which is the SAME envelope with the child's figure already added
/// in: `sessionId` = the PARENT, `seq: 0`, `event: "cost_update"`,
/// `payload: { costUsd, source: "main" }`. It reaches this router the way
/// every main-session frame does: `hooks.on_event(session, false,
/// WorkerInboundEvent::SinkFrame { event, payload })`. Routing rather than
/// emitting straight to the Tauri sink is what makes the parent's STORED
/// total agree with the figure under its own title.
///
/// What used to be documented here was the Supervisor's parent-keyed
/// ROLL-UP frame, and that frame is DELETED: two writers on the parent's
/// store key lose money, because a frame is a snapshot the store overwrites
/// and the parent's accumulator had never seen the child. The write this
/// test proves is unchanged; only WHO WRITES the frame moved to the parent's
/// loop. `subagent_flow.rs`'s `rollup_tests` pin the removal (no
/// parent-keyed frame from the Supervisor at all).
///
/// Why the assertion lives here and not in `subagent_flow.rs`: `ManagerState`
/// holds only `workers` / `factory` / `hooks` / `drives` (`registry.rs`) — it
/// has NO `db` field, so that module can prove what is EMITTED but cannot
/// assert a write at all. This test closes the link: a parent's frame,
/// through this router, lands on the PARENT's row. The end-to-end proof
/// through the real IPC surface is `tests/ipc.rs` (Task 3).
#[test]
fn a_parent_keyed_cost_frame_from_the_router_writes_the_parents_row() {
    let (main_sid, sub_sid) = ("parent-1", "child-1");
    let (_dir, manager, db, emitted) = manager_with_rows("router-rollup", main_sid, sub_sid);

    let frame = serde_json::json!({
        "sessionId": main_sid,
        "seq": 0,
        "event": "cost_update",
        "payload": { "costUsd": 0.0000341, "source": "main" },
    });
    manager.route_event(
        main_sid,
        false,
        WorkerInboundEvent::SinkFrame {
            event: "interactive-event".to_string(),
            payload: frame.clone(),
        },
    );

    assert_eq!(
        db.session_cost(main_sid).unwrap(),
        Some(0.0000341),
        "the parent's frame writes the PARENT's row — without this the \
             parent's stored figure disagrees with its displayed one. The stored \
             figure EQUALS the frame's total (the frame carries a TOTAL — the \
             parent's own, or the parent's plus a folded child's — and the write \
             is a snapshot, so nothing is added to it here)"
    );
    // Re-delivering the SAME frame leaves the parent's row exactly where it
    // was — the property the whole change exists to buy, proven on the
    // parent's producer and not only on the child's.
    manager.route_event(
        main_sid,
        false,
        WorkerInboundEvent::SinkFrame {
            event: "interactive-event".to_string(),
            payload: frame.clone(),
        },
    );
    assert_eq!(
        db.session_cost(main_sid).unwrap(),
        Some(0.0000341),
        "a replayed frame overwrites to the SAME figure — the doubling \
             ADR 0082's limit 7 pinned is gone at this producer too"
    );
    assert_eq!(
        db.session_cost(sub_sid).unwrap(),
        None,
        "a parent-keyed frame is the parent's money: the child's row must stay clean"
    );
    let frames = emitted.lock().unwrap();
    assert_eq!(frames.len(), 2, "both deliveries still reach the UI");
    assert_eq!(frames[0].0, "interactive-event");
    assert_eq!(
        frames[0].1, frame,
        "re-emitted VERBATIM — the frontend contract is unchanged"
    );
}
