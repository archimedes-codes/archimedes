//! issue #179's Stage-command tests — the WIRE half of the eight Stage verbs
//! (the six of #179 plus the two workflow columns) and the Strict-workflow pair.
//!
//! The storage half (`storage::db::tests`) pins what the database refuses and
//! what it writes. This file pins the one thing only this layer can get wrong:
//! that a refusal ARRIVES at the frontend as a `kind` it branches on and a
//! sentence it renders. `board.rs` sets the shape — `board_call` over an
//! `Ok::<_, …>(db.<call>)` (the join already succeeded, so the only layer left is
//! the storage one) and then `err.kind()` — because `tauri::State` cannot be
//! built in a unit test, exactly the reason `start_task_session_inner` exists.
//!
//! Module path spells `crate::commands::tasks::`, not `super::`: `super` here is
//! `tests`, not `tasks`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::agent::harness::{Model, ModelCatalog};
use crate::agent::worker::client::{WorkerError, WorkerHandle};
use crate::agent::worker::manager::{WorkerFactory, WorkerManager};
use crate::agent::{debuglog, EventSink, SessionManager};
use crate::commands::tasks::{
    board_call, db_call, delete_stage_inner, require_position_pair, stage_slug_from_label,
};
use crate::storage::{BatchingPersistence, Db, DbError, MoveAuthor};
use crate::types::SessionInfo;

// ── the compaction guard's fixtures ─────────────────────────────────────────
//
// FOUR helpers, each a LOCAL COPY of one `archive.rs` / `board.rs` helper.
//
// That duplication is chosen, and it is the cheaper of the two available
// shapes: these helpers are `fn`, not `pub`, so they are private to
// `tests/archive.rs` and `tests/board.rs` and NOT reachable from this file, and
// both of those files already carry their OWN copy of the same four
// (`build_managers` / `batched_for` / `archive_test_catalog` /
// `board_with_linked_card` in `archive.rs`; the same four again in `board.rs`).
// The alternatives were (a) making them `pub(crate)` — which widens the
// cross-module import surface of a test tree to serve ONE new claim — or
// (b) moving this test into `tests/archive.rs`, which would file the Stage
// subject's guard under the Archive cascade's name. The repo's own precedent is
// the third option, and it is the one taken here.

/// The native test catalog (one `fake/m1` model whose `base_url` does not
/// resolve) — a copy of `archive.rs::archive_test_catalog`. The unreachable URL
/// is deliberate: the best-effort metadata refresh degrades to the static entry,
/// so no test here can reach the network.
fn stage_test_catalog() -> ModelCatalog {
    ModelCatalog {
        models: vec![Model {
            id: "m1".to_string(),
            provider: "fake".to_string(),
            base_url: "http://fake".to_string(),
            api_key: "k".to_string(),
            context_window: 128_000,
            max_output_tokens: None,
            cost_per_mtok_in: 0.0,
            cost_per_mtok_out: 0.0,
            supports_tools: true,
            supports_thinking: false,
            thinking_levels: Vec::new(),
            api: Some("openai-completions".to_string()),
        }],
        default_model: Some("fake/m1".to_string()),
        compaction: crate::agent::harness::catalog::CompactionConfig::default(),
    }
}

/// A no-op `EventSink` — nothing here asserts on emitted frames.
struct StageSink;

impl EventSink for StageSink {
    fn emit(&self, _event: &str, _payload: Value) {}
}

/// The `fake_worker` fixture factory — resolved against the WORKSPACE ROOT's
/// `target/debug`, the same shape `archive.rs` and `board.rs` use.
///
/// `AGENTS.md`: **`cargo test --lib` does not rebuild `fake_worker`**, so run
/// `cargo build --all-targets` first or this spawns a stale fixture. The one
/// read this test makes of the fixture is its `worker spawn:` announcement in
/// `supervisor.log`; the compaction frame itself is an UNPINNED GAP at this
/// layer, recorded in
/// `stages.rs::a_relocation_into_a_compact_column_owes_no_compaction`'s doc
/// comment.
struct StageFixtureFactory;

impl WorkerFactory for StageFixtureFactory {
    fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
        WorkerHandle::spawn(&fixture_path())
    }
}

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the src-tauri package has a parent (the repo root)")
        .join("target/debug/fake_worker")
}

/// A real `SessionManager` + `WorkerManager` pair over the same `Db`, built
/// through public API only — a copy of `archive.rs::build_managers`.
///
/// `attach_worker_manager` is load-bearing HERE for the fixture's premise: the
/// test asserts `wm.test_is_attached(&subject.session_id)` right after
/// `start_session`, so a real Worker is attached to the SUBJECT's Session — one
/// a real boost would reach. What the test observes is the `worker spawn:`
/// witness, the cards' new stage, and the unchanged DB fingerprint; the
/// compaction frame is an UNPINNED GAP, recorded in
/// `stages.rs::a_relocation_into_a_compact_column_owes_no_compaction`'s doc
/// comment.
fn build_managers(dir: &Path, db: Arc<Db>) -> (Arc<SessionManager>, Arc<WorkerManager>) {
    let sink: Arc<dyn EventSink> = Arc::new(StageSink);
    let mut manager = SessionManager::new(dir.to_path_buf());
    manager.attach_db(db);
    manager.set_catalog(stage_test_catalog());
    manager.set_sink(sink);
    let manager = Arc::new(manager);
    let wm = {
        let m = manager.clone();
        let m2 = manager.clone();
        Arc::new(WorkerManager::new(
            Arc::new(StageFixtureFactory),
            Arc::new(move |s: String, c: Option<i32>, p: Option<u32>| {
                m.on_worker_crash(&s, c, p);
            }),
            Arc::new(
                move |s: String, b: bool, e: crate::agent::worker::client::WorkerInboundEvent| {
                    m2.on_worker_event(&s, b, e);
                },
            ),
            Arc::new(|_s: &str| None),
        ))
    };
    manager.attach_worker_manager(wm.clone());
    (manager, wm)
}

/// The batching decorator on an HOUR interval — the `archive.rs` copy: a timer
/// firing mid-test would make a flush happen for a reason nothing here measures.
fn batched_for(db: &Arc<Db>) -> Arc<BatchingPersistence> {
    Arc::new(BatchingPersistence::with_interval(
        db.clone(),
        Duration::from_secs(3600),
    ))
}

/// A stored (non-subagent) `sessions` row — the FK source `task_sessions.session_id`
/// points at, copied from `archive.rs::stored_session`.
fn stored_session(id: &str) -> SessionInfo {
    SessionInfo {
        session_id: id.to_string(),
        cwd: PathBuf::from("/tmp/cmd-stage-compaction"),
        capabilities: serde_json::json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    }
}

/// Restores the process-global debug log to DISABLED on scope exit — INCLUDING
/// on a panicking assertion (the `commands/sessions.rs::DisableDebuglogOnExit`
/// shape, kept local for the same reason as the helpers above).
///
/// Declared BEFORE the log dir's guard so it drops AFTER it: `debuglog::init(false,
/// None)` must clear the global `DIR` before this dir is removed, or the global is
/// left naming a path that no longer exists for the next test in this process.
struct StageDisableDebuglogOnExit;
impl Drop for StageDisableDebuglogOnExit {
    fn drop(&mut self) {
        debuglog::init(false, None);
    }
}

/// Poll `supervisor.log` until `needle` is in it, or `timeout` passes (a
/// zero-duration call is a single read).
///
/// Returns the file's whole text either way, because the caller's failure message
/// needs it: an absence assertion is worthless if a red cannot show what the log
/// actually held. The `worker_stderr.rs` integration test's poll loop is the
/// shape (100 ms sleeps, a hard deadline, the whole log in the message).
async fn poll_for_marker(log: &Path, needle: &str, timeout: Duration) -> String {
    let start = tokio::time::Instant::now();
    loop {
        let text = std::fs::read_to_string(log).unwrap_or_default();
        if text.contains(needle) || start.elapsed() >= timeout {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// (spec §4.1's asymmetry — the relocation is not a per-card move) a relocation
/// into a `compact` column runs the BULK `UPDATE` and nothing else: no card's
/// `updated_at` moves and no link row is touched.
///
/// WHAT THIS TEST PROVES, AND THE GAP IT RECORDS. The five-compactions bug is that
/// `delete_stage`'s relocation reaches `move_task`, which reads the DESTINATION's
/// `on_enter` and fires this layer's boost — so N relocated cards attempt N
/// compactions as bookkeeping. Every observable of that compaction was tried from
/// this layer and four are closed:
///
///   * the DATABASE cannot see the compaction itself. It is
///     `compact_linked_session` → `SessionManager::compact_session` →
///     `WorkerHandle::send_compact`, and it writes NOTHING: no link row is created,
///     deleted or altered and the `sessions` table is untouched. So the assertion the
///     storage-layer twin uses (`stage_lifecycle.rs`'s `task_sessions(card).len() == 0`)
///     cannot see a fired compaction, and writing it here would recreate the very
///     defect this card exists to close — a pin that passes on the broken thing.
///   * `MoveTaskOutcome`'s `boost_note` / `boost_error`, the repo's own boost
///     observable, is unreachable: `delete_stage_inner` answers
///     `Result<(), TasksError>`, which is the type claim
///     [`the_relocation_cannot_return_a_boost_outcome`] pins.
///   * counting `compact_session` calls needs a trait seam around a concrete
///     `&Arc<SessionManager>` — a production change this card rules out, and one that
///     cannot compile against a concrete parameter anyway.
///   * the Worker's stderr — the `Inbound::Compact` arm prints
///     `fake worker: compact requested`, drained to `supervisor.log` under the
///     `worker-stderr:` prefix — is the one path that CAN see it, and it is
///     UNREACHABLE from a command-layer test. Five measurements killed every control
///     built on it, and they are recorded at the control below so the next person does
///     not re-derive them: the manager's `live` entry exists only for a Session
///     `start_session` produced; that path's `start` reply is ~4.9 KB because
///     `establish_worker_session` stamps `host_tool_specs()` on every envelope; a
///     frame sent behind that reply is not acted on by the fixture; `detach` races the
///     teardown that clears `live`; and only ONE run in many ever produced the marker.
///
/// **So the compaction frame itself is an UNPINNED GAP at this layer, and this test
/// says so rather than reading like a guard it is not.** What it does pin is real and
/// mutation-proven: a per-card `move_task` runs the WHOLE storage verb per card, so it
/// STAMPS each card's `updated_at` — `storage/db/tasks.rs::move_task`'s single
/// `UPDATE tasks SET stage_slug = …, updated_at = …` is the ONLY thing that verb writes,
/// and it writes `task_sessions` never (the one writer is
/// `storage/db/board.rs::link_session`'s `INSERT OR IGNORE`; a deleted Session drops its
/// link via `ON DELETE CASCADE`, a path `commands/tasks.rs` never takes). The relocation's bulk
/// `UPDATE` (`storage/db/stages.rs`) deliberately does NOT stamp `updated_at` (a
/// delete-forced move is not an edit), so the two diverge on that column and nowhere
/// else.
/// That divergence is only observable if the two stamps differ, so BOTH cards are seeded
/// to a fixed past `updated_at` before `before` is read — a millisecond clock read twice
/// inside one tick agrees with itself either way (see the seed's own comment for why
/// nothing in this test orders the two writes).
/// Under the planted mutation (a loop of `move_task_inner` over the relocated ids, into
/// a `compact` Archive column) this test reddens on exactly that fingerprint, with the
/// mutation's own reach measured in the same run: `relocated.len() = 2`, two
/// `move_task_inner` calls answered `on_enter: "compact"` with a boost, and BOTH cards'
/// `updated_at` moved. Without the mutation it is green in ~4 s.
///
/// The destination is the ARCHIVE for that reason and not by taste:
/// `Db::delete_stage` hands back a non-empty `relocated` list ONLY for an Archive
/// destination, so a dedup loop planted against any other column walks nothing and is
/// green for the wrong reason (measured: the loop body ran zero times).
///
/// The debug-log target is process-global (`debuglog::init` writes two statics), so the
/// test holds `test_support::env_lock` for its whole span: the repo's own precedent
/// (`commands/sessions.rs`, `agent/session/tests/mod.rs`) is the
/// `#[allow(clippy::await_holding_lock)]` guard spanning the awaits, for the same
/// reason — the lock is what stops a sibling's `init` repointing the log mid-test.
/// The lock is shared, NOT this tree's own, and it is what serialises the two tests in
/// the whole binary that repoint the log AND read from it: `provider_auth/refresh.rs`'s
/// `poller_ignores_a_denied_endpoint_without_logging` now takes it too. Neither test
/// awaits the other (each only `.await`s its own work while holding the guard), so this
/// cannot deadlock the suite; and the guard drops the global back to DISABLED on every
/// path, including a panic, so no sibling inherits this test's deleted log dir.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn a_relocation_into_a_compact_column_owes_no_compaction() {
    let _log_lock = crate::test_support::env_lock();

    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-stage-compaction-", "db");
    let log_dir = dir.join("log");
    let _disable = StageDisableDebuglogOnExit;
    debuglog::init(true, Some(log_dir.clone()));
    let log = log_dir.join("supervisor.log");

    let db = Arc::new(Db::open(&dir.join("t.db")).expect("db opens"));
    let batched = batched_for(&db);
    let (sm, wm) = build_managers(&dir, db.clone());
    let space = "/cmd-stage/compaction";
    db.get_board(space).expect("seed the board");

    // THE SUBJECT's Session — the link below is what the boost would target, so it is
    // a REAL Session with a REAL Worker attached, which is the fixture's premise that a
    // compaction for it is deliverable at all. `mut` because the observability control
    // below may replace it with a fresh Session on a retry.
    let space_dir = dir.join("space");
    std::fs::create_dir_all(&space_dir).expect("the space dir");
    let sink: Arc<dyn EventSink> = Arc::new(StageSink);
    let subject = sm
        .start_session(space_dir.clone(), &sink)
        .await
        .expect("the subject's Session starts");
    assert!(
        wm.test_is_attached(&subject.session_id),
        "the premise: a real Worker is attached to the SUBJECT's Session, so the \
         relocation's compaction target is one a real boost would really reach"
    );

    // TWO cards in the source column, the subject's Session linked to ONE of them.
    // The second card is what makes the count a N: the bug is one compaction PER
    // relocated card, so a relocation that fired once for the pair would still be
    // wrong, and one that fired zero is what this test forbids.
    let card = db
        .create_task(space, "Port the guard", None, Some("doing"))
        .expect("create a card in `doing`");
    db.link_session(&card.id, &subject.session_id, Some("doing"))
        .expect("link the live Session at the stage being LEFT");
    let second = db
        .create_task(space, "Second card", None, Some("doing"))
        .expect("create the second card in `doing`");
    db.record_session(&stored_session("sess-second"))
        .expect("record the second card's Session");
    db.link_session(&second.id, "sess-second", Some("doing"))
        .expect("link it");
    assert_eq!(
        db.task_sessions(&card.id).expect("the links read").len(),
        1,
        "the fixture: exactly one link on the moved card"
    );

    // THE FINGERPRINT'S PRECONDITION is seeded just below, beside the independent
    // connection that does the seeding — see it there.

    // The DESTINATION is a `compact` column, and there is exactly one way to make
    // one from a command-layer test: a SECOND independent `rusqlite` connection to
    // the same file. `Db.conn` is private (`error[E0616]`, recorded at
    // `tests/board.rs::make_column_compact`) and no public verb touches `on_enter`,
    // so the public API cannot produce a `compact` column at all.
    //
    // THE DESTINATION IS THE ARCHIVE, and that is not incidental. `Db::delete_stage`
    // hands back a non-empty `relocated` list ONLY for an Archive destination
    // (`storage/db/stages.rs`, the `if is_archive_slug(destination)` gate around the id
    // `SELECT`), and the deduplication this card guards against is a loop over THAT
    // list — so a relocation into any other column gives a dedup loop nothing to walk,
    // and a mutation planted there is green for the wrong reason (measured: the loop
    // body ran zero times and `relocated.len()` printed `0`). The Archive is also
    // where a reviewer would most plausibly land the dedup, because the Archive cascade
    // already walks those ids one card at a time.
    let conn = rusqlite::Connection::open(dir.join("t.db")).expect("an independent connection");
    conn.execute(
        "UPDATE stages SET on_enter = 'compact' WHERE space_path = ?1 AND slug = ?2",
        rusqlite::params![space, "archive"],
    )
    .expect("make the DESTINATION a compact stage");

    // THE FINGERPRINT'S PRECONDITION, and without it the DB-side leg below is a
    // coin-flip: `updated_at` is stamped in MILLISECONDS by the crate's one clock
    // (`archimedes-codes-harness`'s `now_ms`), `create_task` writes it once on `INSERT` and a
    // per-card `move_task` writes it again — so two cards created and moved inside ONE
    // millisecond would keep an identical `updated_at` either way, and the assertion
    // could not tell a relocation from a per-card move. Nothing in this test orders
    // those two writes: the Worker starts first, `poll_for_marker` returns the instant
    // the spawn line lands (often immediately), and `delete_stage_inner` is a
    // `spawn_blocking` hop. So BOTH cards are seeded to a fixed, long-past stamp on the
    // SAME independent connection the `compact` write above just used. No public verb
    // can write a stamp of one's choosing: `create_task`'s `INSERT` and the three
    // `UPDATE tasks` that set `updated_at` (`move_task`, `update_task`,
    // `tags.rs::set_task_tags`) all stamp `now_ms()`, and the bulk relocation
    // deliberately does not stamp at all.
    //
    // The value is the 2020 epoch floor `now_ms`'s own pin uses. The seed only buys
    // anything because it CHANGES the fingerprint, so it has to be a stamp no running
    // clock could produce again; `0` would do the same job but reads as "unset", so the
    // floor is kept.
    const SEEDED_UPDATED_AT: i64 = 1_577_836_800_000;
    conn.execute(
        "UPDATE tasks SET updated_at = ?3 WHERE space_path = ?1 AND stage_slug = ?2",
        rusqlite::params![space, "doing", SEEDED_UPDATED_AT],
    )
    .expect("seed both cards' `updated_at` to a stamp a clock cannot re-produce");
    for id in [&card.id, &second.id] {
        assert_eq!(
            db.get_task(id)
                .expect("the seeded card read")
                .expect("it still exists")
                .updated_at,
            SEEDED_UPDATED_AT,
            "the premise of the DB-side fingerprint: the card's `updated_at` is a stamp \
             the clock will not reproduce, so a per-card `move_task` MUST move it"
        );
    }

    // ── THE COMPACT-MARKER PATH, AND WHAT SURVIVES OF IT ──────────────────────
    //
    // WHAT IT IS FOR. The compaction's own observable is the Worker's stderr, and an
    // absence asserted over a path that cannot fire is worth nothing. So this proves
    // what IS provable about that path and refuses to claim the rest.
    //
    // FIVE MEASUREMENTS, each of which killed a control that would have been green
    // while proving nothing. They are recorded because the next person to touch this
    // fixture will otherwise re-derive them the hard way:
    //   1. `WorkerManager::attach` puts a handle in the registry but does NOT make a
    //      Session LIVE — the `live` entry is written only by
    //      `SessionManager::establish_worker_session`, i.e. only by
    //      `start_session` / `resume_session`. A control built out of a bare
    //      `attach` therefore gets `Ok(false)` from `compact_session` at its
    //      `is_live` guard, deterministically, and no frame is ever sent.
    //   2. A compaction sent to a Session whose `start` frame is the last line the
    //      engine fixture has read produces the outbound `→ {"type":"compact",…}` line
    //      and NO marker: the frame sits in the pipe behind a ~4.9 KB `start` reply
    //      (the fixture echoes `hostTools`), the child is blocked in its next
    //      `read_line`, and nothing downstream of that read runs. A later prompt to
    //      the same session never arrives either.
    //   3. That ~4.9 KB reply is not avoidable from a live Session: the ONE production
    //      `StartEnv` construction (`establish_worker_session`) stamps
    //      `host_tool_specs()` onto every envelope unconditionally (ADR 0102 / #183
    //      D1), so every Session `start_session` can produce carries it.
    //   4. `detach` is a RACE, not a shape: `detach_worker` removes the registry entry
    //      and spawns an async reap, whose Worker exit runs the manager's EXPECTED-exit
    //      teardown, which clears the `live` entry. A compaction asked for right after
    //      a `detach` lands in `Err(UnknownSession)` (reap won) or
    //      `Err(Command …)` (teardown won), and neither window sends a frame. Both
    //      measured, on consecutive runs of this same test.
    //   5. The log the marker is read from has to be provably WHOLE, or "absent" is
    //      indistinguishable from "the file ends before the frame". Hence the
    //      `worker spawn:` witness: a Worker announced itself in this same file, so a
    //      log holding that line is one the drain has been writing all along.
    //
    // THE VERDICT, and it is the honest one. Measurements 1-3 together mean the marker
    // CANNOT be produced by any Session a command-layer test can make live: the only
    // live shape available is one whose Worker is still inside its `start` read, and
    // the frame it is handed lands behind that read. The single exception measured on
    // this branch was a race — one run out of many, on a Session whose reply had
    // happened to drain — and a control that depends on a race is not a control. So
    // this test asserts what is assertable and NARROWS its own claim to match:
    //
    //   * it proves the debug log is being written at all, by the fixture's own
    //     Worker announcing its spawn (witness 5) — so "the file is empty" is never
    //     mistaken for "nothing happened";
    //   * it asserts the relocation leaves each card's `updated_at` exactly as it was.
    //     That is the fingerprint a per-card `move_task` cannot leave: that verb runs
    //     the whole storage verb per card and STAMPS `updated_at` per card, and it
    //     writes nothing else — `storage/db/tasks.rs::move_task`'s one `UPDATE tasks`
    //     sets `stage_slug` and `updated_at` — while the bulk `UPDATE` a delete is
    //     deliberately does not. The link rows ride along in the same assertion as a
    //     true, cheap invariant, NOT as a second signal: `task_sessions`'s ONE statement is
    //     `storage/db/board.rs::link_session`'s `INSERT OR IGNORE` (its `session_id`
    //     `ON DELETE CASCADE` can drop a row on Session delete — a path
    //     `commands/tasks.rs` never takes), so no per-card move could change them. This is
    //     the mutation-proven half of the claim.
    //   * and it does NOT claim to observe the compaction frame itself. That leg is a
    //     RECORDED GAP, not a pin: a command-layer test cannot make a Worker that is
    //     both live and past its `start` read, so no assertion over this fixture can
    //     distinguish "a compaction was owed" from "a compaction was fired and not yet
    //     visible". Naming that gap is the deliverable here — a test that merely read
    //     like a compaction guard is the defect this card exists to close.
    let spawned_witness = poll_for_marker(&log, "worker spawn:", Duration::from_secs(30)).await;
    assert!(
        spawned_witness.contains("worker spawn:"),
        "the debug log is being written at all: a Worker announced its own spawn in \
         this file, which is what stops \"the file is empty\" from reading as \"nothing \
         happened\". The log held:\n{spawned_witness}"
    );
    // THE DB-SIDE FINGERPRINT, taken before the relocation: each card's `updated_at`
    // and its link rows. `updated_at` is the signal and the only one — a per-card
    // `move_task` stamps it per card, and the bulk `UPDATE` deliberately does not
    // (`storage/db/stages.rs` says so at the very statement it forbids becoming). The
    // signal is only real because of the seed above: a millisecond clock read twice
    // inside one tick would agree with itself either way, so the cards arrive here at a
    // stamp the clock cannot reproduce. The link rows are kept as a true, cheap
    // invariant, not as a second signal: no production path writes `task_sessions`
    // outside `storage/db/board.rs::link_session`'s `INSERT OR IGNORE`, so nothing here
    // could move them.
    let db_fingerprint = |db: &Db| -> String {
        let mut shape = String::new();
        for id in [&card.id, &second.id] {
            let row = db
                .get_task(id)
                .expect("the card read")
                .expect("it still exists");
            shape.push_str(&format!("{id}@{}:", row.updated_at));
            for link in db.task_sessions(id).expect("the links read") {
                shape.push_str(&format!(
                    "{}@{};",
                    link.session_id,
                    link.stage_slug.as_deref().unwrap_or("<none>")
                ));
            }
        }
        shape
    };
    let before = db_fingerprint(&db);

    // Now the claim. `delete_stage_inner` relocates `doing` → `archive` through the
    // bulk `UPDATE`, which never reads an `on_enter`.
    delete_stage_inner(&db, &sm, &batched, &wm, space, "doing", Some("archive"))
        .await
        .expect("the delete relocates the column");

    assert_eq!(
        db.get_task(&card.id)
            .expect("read the moved card")
            .expect("it still exists")
            .stage_slug,
        "archive",
        "the cards really moved — a relocation of nothing would leave every assertion \
         below true by doing nothing at all"
    );
    assert_eq!(
        db.get_task(&second.id)
            .expect("read the second card")
            .expect("it still exists")
            .stage_slug,
        "archive"
    );

    // THE CLAIM. A per-card `move_task` runs the whole storage verb per card, so it is
    // not free of observable effects even when the compaction frame itself is
    // invisible: it STAMPS `updated_at` per card, and the bulk `UPDATE` the relocation
    // actually is deliberately does not. The link rows are asserted too, but as a
    // true, cheap invariant and not as a second signal — `task_sessions`'s ONE statement is
    // `link_session`'s `INSERT OR IGNORE`, and its `ON DELETE CASCADE` on `session_id` can
    // drop a row when a Session is deleted, a path `commands/tasks.rs` never takes. This is the
    // mutation-proven half, and the doc comment above states plainly that it is NOT the
    // compaction frame.
    let after = db_fingerprint(&db);
    assert_eq!(
        after, before,
        "the relocation is the BULK `UPDATE` and nothing else, so it deliberately \
         does not stamp `updated_at` (`storage/db/stages.rs`). `Db::move_task`'s ONE \
         write — `UPDATE tasks SET stage_slug = ?3, updated_at = ?4`, \
         `storage/db/tasks.rs::move_task` — is the leg that reddens under a per-card \
         loop; it never writes `task_sessions`, and the link rows are held here as an \
         unchanged invariant, not as a second signal (`task_sessions`'s ONE statement is \
         `link_session`'s `INSERT OR IGNORE`, and its `ON DELETE CASCADE` can drop a row \
         on Session delete — a path `commands/tasks.rs` never takes). \
         Before `{before}`, after `{after}` (spec §4.1)"
    );

    wm.reap_all().await;
}

/// (spec §5) the label→slug derivation: lowercase, runs of anything outside
/// `[a-z0-9-]` collapse to ONE `-`, and a label with no slug characters derives
/// `""` — which `create_stage` refuses rather than writing a column nobody can
/// name.
#[test]
fn stage_slug_from_label_derives_a_lowercase_dashed_slug() {
    assert_eq!(stage_slug_from_label("Deep Dives!"), "deep-dives");
    assert_eq!(
        stage_slug_from_label("  Ready   To Ship  "),
        "ready-to-ship"
    );
    assert_eq!(stage_slug_from_label("Sprint 12"), "sprint-12");
    assert_eq!(
        stage_slug_from_label("Review — Blocked"),
        "review-blocked",
        "an em dash is not a slug character, and the space either side of it \
         collapses INTO the same run rather than making two dashes"
    );
    assert_eq!(
        stage_slug_from_label("already-a-slug"),
        "already-a-slug",
        "a hyphen survives, and a slug stays itself when the editor re-derives it"
    );
    assert_eq!(
        stage_slug_from_label("!!"),
        "",
        "a label with no slug characters derives the empty slug"
    );
    assert_eq!(stage_slug_from_label(""), "");
    assert_eq!(stage_slug_from_label("   "), "");
    assert_eq!(
        stage_slug_from_label("DISCUSS"),
        "discuss",
        "the label is LOWERCASED first and only then non-slug characters collapse \
         (spec §5's order) — an uppercase letter is a letter, not a separator, so \
         the word survives its capitalisation instead of losing its first letter"
    );
    assert_eq!(
        stage_slug_from_label("Backlog"),
        "backlog",
        "which is what makes a re-derived slug collide with the seeded one, so \
         `create_stage` refuses it rather than inventing `b-backlog`"
    );
}

/// (ADR 0090's rule, carried onto the new refusals) a Stage refusal reaches the
/// wire as `not_found` carrying the composed sentence — the frontend renders it
/// through `IpcErrorLine` and a model self-corrects from it, so both need the
/// valid slugs IN the message rather than in a second round trip.
#[test]
fn create_stage_refusals_reach_the_wire_naming_what_was_refused() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-stage-create-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("db should open");
    let space = "/cmd-stage/create";
    db.get_board(space).expect("seed the five");

    let err = board_call(Ok::<_, String>(db.create_stage(
        space,
        "research",
        "Research Two",
        None,
    )))
    .expect_err("a taken slug is refused, never suffixed");
    assert_eq!(
        err.kind(),
        "not_found",
        "the wire kind the board branches on"
    );
    let message = err.to_string();
    assert!(
        message.contains("research"),
        "the message names the colliding slug, got `{message}`"
    );
    assert!(
        message.contains("backlog") && message.contains("done"),
        "and the slugs that ARE valid, got `{message}`"
    );
    assert!(
        !message.contains("research-2"),
        "the refusal must not offer a suffixed slug nobody typed, got `{message}`"
    );

    let empty = board_call(Ok::<_, String>(db.create_stage(
        space,
        "   ",
        "Ghost Column",
        None,
    )))
    .expect_err("an empty slug is refused");
    assert_eq!(empty.kind(), "not_found");
    assert!(empty.to_string().contains("empty slug"), "got `{empty}`");
}

/// (spec §4.1's three refusals) each one names its OWN evidence: the card count,
/// the Stage that points here, the last column's slug. A refusal that names
/// nothing is a dialog the user cannot act on.
#[test]
fn delete_stage_refusals_reach_the_wire_naming_what_was_refused() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-stage-del-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("db should open");
    let space = "/cmd-stage/delete";
    db.get_board(space).expect("seed the five");

    // Refusal 1: the count.
    db.create_task(space, "one", None, Some("doing"))
        .expect("create");
    db.create_task(space, "two", None, Some("doing"))
        .expect("create");
    let err = board_call(Ok::<_, String>(db.delete_stage(space, "doing", None)))
        .expect_err("a Stage with cards is not deletable");
    assert_eq!(err.kind(), "not_found");
    let message = err.to_string();
    assert!(
        message.contains("2"),
        "the refusal counts the cards it is refusing, got `{message}`"
    );
    assert!(
        message.contains("done"),
        "and names where they could go, got `{message}`"
    );

    // Refusal 2: the pointing Stage.
    db.set_stage_next(space, "backlog", &["done".to_string()], &[None])
        .expect("backlog → done");
    let err = board_call(Ok::<_, String>(db.delete_stage(space, "done", None)))
        .expect_err("a referenced Stage is not deletable");
    assert_eq!(err.kind(), "not_found");
    let message = err.to_string();
    assert!(
        message.contains("backlog"),
        "the refusal names the Stage whose graph leads here, got `{message}`"
    );

    // Refusal 3: the last column. ADR 0124 moved this arm out of reach on a board that has been
    // READ — the Archive is seeded on every read and refuses to be deleted, so a read board never
    // drops below two columns. `create_stage` does not seed, so a hand-made column on an untouched
    // Space really can be the only row, and that is the board this refusal still guards.
    let solo = "/cmd-stage/solo";
    db.create_stage(solo, "only", "Only", None)
        .expect("create_stage");
    let err = board_call(Ok::<_, String>(db.delete_stage(solo, "only", None)))
        .expect_err("the last column is not deletable");
    assert_eq!(err.kind(), "not_found");
    assert!(
        err.to_string().contains("only"),
        "and it names the column it refused to delete, got `{err}`"
    );
}

/// (spec §4.2) a Strict refusal reaches the wire naming the legal destinations —
/// the sentence the card snaps back with. `store/tasks.ts` already reverts an
/// optimistic drag on rejection, so this message is the entire UI the feature
/// needs, and it is why every #179 refusal rides `not_found` rather than a new
/// kind nothing branches on.
#[test]
fn strict_move_refusals_reach_the_wire_naming_the_legal_destinations() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-stage-strict-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("db should open");
    let space = "/cmd-stage/strict";
    db.upsert_space(space, false).expect("upsert_space");
    db.set_board_strict(space, true).expect("strict ON");
    db.get_board(space).expect("seed");
    db.set_stage_next(space, "backlog", &["research".to_string()], &[None])
        .expect("backlog → research only");
    let card = db
        .create_task(space, "governed", None, None)
        .expect("create_task");

    let err = board_call(Ok::<_, String>(db.move_task(
        space,
        &card.id,
        "done",
        MoveAuthor::Person,
    )))
    .expect_err("done is not an edge of backlog");
    assert_eq!(err.kind(), "not_found", "the kind the board reverts on");
    let message = err.to_string();
    assert!(
        message.contains("backlog") && message.contains("done"),
        "both stages are named, got `{message}`"
    );
    assert!(
        message.contains("research"),
        "and so is the destination the graph DOES allow, got `{message}`"
    );

    // A self-loop refusal, same family, same kind.
    let err = board_call(Ok::<_, String>(db.set_stage_next(
        space,
        "doing",
        &["doing".to_string()],
        &[None],
    )))
    .expect_err("a stage cannot lead to itself");
    assert_eq!(err.kind(), "not_found");
    assert!(err.to_string().contains("doing"), "got `{err}`");
}

/// (the edge-label arity refusal, the wire half) `BoardError::EdgeOutcomeCount`
/// rides `NotFound` with the other Stage refusals and its sentence names BOTH
/// counts, because the caller's question is "which of my two lists is the wrong
/// length" and one number cannot answer that. The `kind` is NOT new — nothing
/// branches on a distinct one here, and `store/tasks.ts` reverts on ANY rejection.
#[test]
fn an_outcome_count_mismatch_refuses_as_not_found_naming_both_counts() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-outcome-arity-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("db should open");
    let space = "/cmd-outcome-arity";
    db.get_board(space).expect("seed the five");

    let err = board_call(Ok::<_, String>(db.set_stage_next(
        space,
        "backlog",
        &["research".to_string(), "approved".to_string()],
        &[Some("ok".to_string())],
    )))
    .expect_err("two edges and one label is refused, not padded");
    assert_eq!(
        err.kind(),
        "not_found",
        "the arity refusal rides the Stage refusals' kind — nothing branches on \
         a distinct one"
    );
    let message = err.to_string();
    assert!(
        message.contains("backlog")
            && message.contains("2 edge")
            && message.contains("1 edge label"),
        "the sentence names the slug and BOTH counts, got `{message}`"
    );
    assert_eq!(
        db.get_board(space).expect("get_board")[0].stage.next_slugs,
        None,
        "and the refusal wrote nothing — the two columns can never be seen disagreeing"
    );
}

/// (Decision 6, the wire guarantee T3's Switch seed relies on) `get_board_strict`
/// carries the storage `Result<bool, DbError>` across the `spawn_blocking` shape
/// untouched — `1` → `true`, `0` → `false`, and NO `spaces` row → `false`.
///
/// It goes through `db_call` and not `board_call`, because the storage call
/// answers `DbError`; the third case below is the one the Switch must not get
/// wrong, and it is asserted through the SAME helper the command body uses rather
/// than by reading the body and agreeing.
#[test]
fn get_board_strict_returns_the_primitive_bool_across_the_spawn_blocking_shape() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-stage-strict-read-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("db should open");

    let on = "/cmd-stage-strict/on";
    db.upsert_space(on, false).expect("upsert_space");
    db.set_board_strict(on, true).expect("strict ON");
    assert!(
        db_call(Ok::<_, String>(db.board_strict(on))).expect("read 1"),
        "`board_strict = 1` arrives as the primitive `true`"
    );

    let off = "/cmd-stage-strict/off";
    db.upsert_space(off, false).expect("upsert_space");
    db.set_board_strict(off, false).expect("strict OFF");
    assert!(
        !db_call(Ok::<_, String>(db.board_strict(off))).expect("read 0"),
        "`board_strict = 0` arrives as `false`"
    );

    // The case the whole read exists for: a Space with NO `spaces` row. The
    // board's own tests (`board_space`) never upsert one, so this is the ordinary
    // state, and it must read `false` — the identical answer `move_task`'s gate
    // computes, so the Switch can never light over a board that accepts drags.
    assert!(
        !db_call(Ok::<_, String>(db.board_strict("/cmd-stage-strict/no-row")))
            .expect("a missing row is Ok(false), not an error"),
        "a Space with no `spaces` row reads false"
    );

    // And a real failure maps to `other`, NOT to `not_found`: absence is a
    // `false` in this family, so anything that reaches the wire as an error is
    // the database (or the join) — never "the row is not there". Both of
    // `db_call`'s two layers are exercised, the same two the helper documents.
    let storage_failed = db_call(Ok::<_, String>(Err::<bool, _>(DbError::Io(
        std::io::Error::other("disk on fire"),
    ))));
    let err = storage_failed.expect_err("a DbError is still an error at the wire");
    assert_eq!(err.kind(), "other");
    assert!(err.to_string().contains("disk on fire"), "got `{err}`");

    let join_failed = db_call::<bool, DbError>(Err(DbError::Io(std::io::Error::other(
        "worker thread gone",
    ))));
    let err = join_failed.expect_err("a failed join is an error too");
    assert_eq!(
        err.kind(),
        "other",
        "the join layer maps to the same kind `board_call` gives it"
    );
    assert!(
        err.to_string().contains("worker thread gone"),
        "and keeps the sentence, got `{err}`"
    );
}

/// (spec §4.1's asymmetry — the boost is UNREPRESENTABLE on this verb's signature)
/// `delete_stage` answers `Result<(), TasksError>`, so there is no `MoveTaskOutcome`
/// and no boost note for a relocation to carry.
///
/// WHAT THIS TEST IS NOW, AND WHAT WAS DELETED FROM IT. It used to claim two
/// source-text facts and one type fact. BOTH source-text arms are gone, because both
/// were UNFAILABLE and a pin that passes on the broken thing is worse than no pin
/// (`docs/agents/repo-gotchas.md`):
///
///   * `!body.contains("db.move_task(")` — `db.move_task(` occurs ZERO times in the
///     whole of `commands/tasks.rs`, so the needle was absent from every window anyone
///     could scan, honest or not;
///   * `!body.contains("compact_linked_session")` — all three occurrences (the prose,
///     the call site and the declaration) sit ABOVE this command, so the window could
///     not contain them either;
///   * and the window's extent was set by the next `#[tauri::command]` in the file
///     rather than by the subject, which is why a reader could not tell what the scan
///     covered.
///
/// Measured, not inferred: the mutation this test existed to catch — a per-card
/// `move_task` over the relocated ids — shipped through the WHOLE lib suite green.
///
/// What survives is the type claim, re-delimited so it cannot pass on an empty or a
/// wrong slice: the block is the subject's OWN body (from `pub async fn delete_stage(`
/// to that function's own top-level `}` — the delimiter
/// `tests/workflows.rs::the_run_commands_signatures_match_the_db_verbs_they_delegate_to`
/// and this file's `set_stage_position_command_signature_matches_the_db_verb_it_delegates_to`
/// both use, and the reason is the same in both: the next command's DOC COMMENT sits
/// between the two and a doc comment is prose about a neighbour), the delimiter is
/// `.expect`ed so a missing brace panics loudly, and a positive arm asserts the slice
/// is this function's and longer than a bare signature.
///
/// THE BOUNDS OF THE CLAIM, stated so no reader over-reads it: this proves the boost is
/// UNREPRESENTABLE on this verb's signature — a `MoveTaskOutcome` cannot be returned, so
/// a boost note cannot ride out. It does NOT prove a compaction is never FIRED; the
/// behavioural twin `a_relocation_into_a_compact_column_owes_no_compaction` owns that
/// claim, and it records — with the measurements — that the compaction frame itself is
/// an UNPINNED GAP at this layer. Neither half may be read as the other.
#[test]
fn the_relocation_cannot_return_a_boost_outcome() {
    let source = include_str!("../../tasks.rs");
    let body = {
        let start = source
            .find("pub async fn delete_stage(")
            .expect("delete_stage is defined in this file");
        let rest = &source[start..];
        // The subject's OWN closing brace, and not the next command's attribute: the
        // next command's DOC COMMENT sits between the two and mentions this verb's
        // parameters, so reading it as part of this body is how a structure pin starts
        // convicting the wrong verb. `.expect` rather than an `unwrap_or`, because a
        // slice that silently came out empty is the failure this whole test exists to
        // stop — see the positive arm below.
        let end = rest
            .find("\n}\n")
            .expect("the function's own closing brace delimits the block");
        &rest[..end]
    };
    // THE DELIMITER'S HONESTY, asserted positively so an empty or mis-cut slice cannot
    // pass. Both arms are needed: the first names the subject (a slice that started at
    // some other function would not contain this signature at all), the second is a
    // vacuity floor (a bare signature is one line; a command with a body is not).
    assert!(
        body.starts_with("pub async fn delete_stage("),
        "the block must BE `delete_stage`'s own body, or the type claim below is being \
         read off some other verb: got `{}`",
        body.chars().take(60).collect::<String>()
    );
    assert!(
        body.lines().count() > 5,
        "the block must be the whole command, not a bare signature — a slice of one or \
         two lines would satisfy the `Result` arm below without covering the body: got \
         {} lines",
        body.lines().count()
    );
    assert!(
        body.contains("Result<(), TasksError>"),
        "the command returns `()`, so a `MoveOutcome` (and with it the boost \
         note) cannot be produced by this verb at all"
    );
    // The relocation lives in storage, where the bypass of the Strict gate costs
    // nothing — the reason the gate is in `Db::move_task` and not here.
    let db_source = include_str!("../../../storage/db/stages.rs");
    let delete_body = {
        let start = db_source
            .find("pub fn delete_stage(")
            .expect("delete_stage is defined in db/stages.rs");
        let rest = &db_source[start..];
        // The body ends at the first line that is exactly `    }` — the close of
        // the method. It used to end at the NEXT method's doc line, which worked
        // only because `set_board_strict` happened to follow `delete_stage` in the
        // single `db.rs`; the ADR 0113 split made `delete_stage` the LAST method in
        // its own `impl Db` block, so the next thing is the `impl`'s own brace.
        // The method's own indentation is therefore the delimiter, and it is
        // subject-independent: no future reordering can move it.
        let end = rest
            .find("\n    }")
            .expect("the method's closing brace delimits the body");
        &rest[..end]
    };
    assert!(
        !delete_body.contains("self.move_task(") && !delete_body.contains("move_task("),
        "the storage relocation must be the bulk UPDATE, not a per-card `move_task`"
    );
    assert!(
        delete_body.contains("UPDATE tasks SET stage_slug"),
        "the relocation is exactly ONE bulk UPDATE (spec §4.1)"
    );
}

/// (the file's registration claim) all ELEVEN Stage commands are in
/// `lib.rs`'s `generate_handler!` list, inside the board block. `seed.rs` pins
/// this shape for `start_task_session`, [`super::workflows`] pins it for the two
/// auto-guard commands AND the three `workflow_runs` commands, and THIS pin is
/// what proves the board's enumerated names are actually wired:
/// `commands/tasks.rs`'s header deliberately makes no count claim at all (a prose
/// total is true for exactly one commit — see `docs/agents/test-counts-and-splits.md`),
/// so nothing in a comment asserts that every name is reachable; a missing entry is
/// a command the webview cannot reach and no Rust test would notice, which is what
/// this pin is for. This pin stays at the Stage
/// names on purpose: it is named for the Stage commands, and widening it to cover
/// unrelated verbs would make its own name a lie. `set_stage_position` joins the
/// list because it edits the `stages` row like the ten before it; the canvas that
/// drags a node is its caller.
#[test]
fn the_eleven_stage_commands_are_registered_in_the_invoke_handler() {
    let lib = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs"))
        .expect("src/lib.rs reads");
    for command in [
        "commands::tasks::create_stage",
        "commands::tasks::rename_stage",
        "commands::tasks::set_stage_skill",
        "commands::tasks::set_stage_next",
        "commands::tasks::set_stage_auto",
        "commands::tasks::set_stage_prompt_prefix",
        "commands::tasks::set_stage_position",
        "commands::tasks::reorder_stages",
        "commands::tasks::delete_stage",
        "commands::tasks::set_board_strict",
        "commands::tasks::get_board_strict",
    ] {
        assert!(
            lib.contains(command),
            "`{command}` is missing from lib.rs's generate_handler! list — the \
             webview reaches commands through that list alone"
        );
    }
}
/// (the wire shape `src/lib/tauri/types.ts` mirrors) the workflow and canvas
/// fields `StageRow` carries serialise with camelCase keys, inside all ELEVEN.
///
/// `StageRow` was serialised by NO test at all before this one, and the two fields
/// the workflow-graph work added are the ones the board renders and the chain
/// consults: `auto` is the flag `advanceWorkflowChainOnSettle` reads before it moves
/// a card, and `promptPrefix` is prepended to the launch prompt. Drop
/// `#[serde(rename_all = "camelCase")]` from the struct and both arrive as
/// `auto` / `prompt_prefix` — `auto` survives by luck (one word, no case to fold)
/// while `promptPrefix` becomes `undefined`, so a column's extra prompt silently
/// stops reaching the Session it configures. `StageDto` in types.ts is the mirror
/// this pins.
///
/// The two canvas coordinates join the same pin for the same reason and one of
/// their own: `positionX`/`positionY` are the pair the canvas reads BEFORE it runs
/// dagre, so a key that arrives as `position_x` is read as `undefined` and the
/// node silently snaps back to the computed layout — a drag that visibly fails to
/// persist, which is the exact defect this feature exists to fix.
///
/// The whole object is asserted, following the row pin above: a `contains`-style
/// check would pass while the sibling keys carried the wrong spelling.
#[test]
fn the_stage_row_serialises_with_the_camel_case_keys_the_ts_mirror_declares() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-stage-shape-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("db should open");
    let space = "/cmd-stage/shape";
    db.upsert_space(space, false).expect("upsert_space");
    db.create_stage(space, "doing", "Doing", None)
        .expect("create_stage");
    // Configure BOTH workflow fields, so neither can hide behind a `null`: the
    // point of the test is the KEY SPELLING of the two, and an unset field would
    // let a dropped `rename_all` slip past a check that only looked at values.
    db.set_stage_auto(space, "doing", true)
        .expect("set_stage_auto");
    db.set_stage_prompt_prefix(space, "doing", Some("carry the spec forward"))
        .expect("set_stage_prompt_prefix");
    // And BOTH coordinates, on the asymmetric pair `-40.5`/`0.0`: a swapped ladder
    // or a key that arrives snake_cased cannot survive an asymmetric value, and
    // `0.0` proves a stored zero serialises as `0` rather than dropping out.
    db.set_stage_position(space, "doing", Some((-40.5, 0.0)))
        .expect("set_stage_position");

    let row = db
        .list_stages(space)
        .expect("list_stages")
        .into_iter()
        .find(|stage| stage.slug == "doing")
        .expect("the column exists");
    let value = serde_json::to_value(&row).expect("the stage row serialises");
    let object = value.as_object().expect("as an object");

    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "auto",
            "label",
            "nextOutcomes",
            "nextSlugs",
            "onEnter",
            "onEnterSkill",
            "positionX",
            "positionY",
            "promptPrefix",
            "slug",
            "sortOrder",
            "spacePath",
        ],
        "EXACTLY the twelve camelCase keys the mirror declares — `auto` and \
         `promptPrefix` are the two the workflow-graph work added, `positionX` and \
         `positionY` the two the canvas adds, `nextOutcomes` the edge label the \
         completion signal adds, and a dropped `rename_all` would deliver \
         `prompt_prefix` / `position_x`, both of which the reader sees as \
         `undefined` and drops"
    );
    assert_eq!(
        object.len(),
        12,
        "exactly the twelve — a thirteenth is a field nothing reads"
    );
    // `nextOutcomes` on an unlabelled column serialises as JSON `null` and NOT as
    // an absent key: there is no `skip_serializing_if` on the field, so the reader
    // can tell "the backend predates the column" (absent — only reachable through a
    // build skew) from "this column's edges carry no labels" (`null`).
    assert_eq!(
        object["nextOutcomes"],
        serde_json::Value::Null,
        "an unlabelled column delivers `null`, and the key is PRESENT — the wire \
         never has to guess between an absent field and an unlabelled graph"
    );
    assert_eq!(
        object["auto"],
        serde_json::json!(true),
        "`auto` is a JSON boolean, so the chain's `from.auto` test is a real \
         branch and not a truthy string"
    );
    assert_eq!(
        object["promptPrefix"],
        serde_json::json!("carry the spec forward"),
        "and the prompt arrives under the camelCase key the launch path reads"
    );
    assert_eq!(
        object["positionX"],
        serde_json::json!(-40.5),
        "`positionX` is a JSON number under the camelCase key the canvas reads"
    );
    assert_eq!(
        object["positionY"],
        serde_json::json!(0.0),
        "and a stored `0.0` arrives as `0` — it is a coordinate a person placed, \
         not an absent value, so it must NOT serialise as `null` or drop out"
    );

    // The `null` arms of the two nullable workflow-adjacent fields are PRESENT and
    // NULL (the row pin's reasoning, same reason): a column with no Skill and an
    // UNCONFIGURED graph must arrive as `null`, not as an absent key, or the board
    // cannot tell "configured, leads nowhere" (`[]`) from "never configured"
    // (`null`) — the distinction `nextStepOf` branches on.
    let bare = db
        .create_stage(space, "backlog", "Backlog", None)
        .expect("a second column, nothing configured");
    let bare = serde_json::to_value(&bare).expect("serialises");
    let bare = bare.as_object().expect("as an object");
    assert!(
        bare.contains_key("onEnterSkill") && bare["onEnterSkill"].is_null(),
        "`null` onEnterSkill is present-and-null, got {:?}",
        bare.keys().collect::<Vec<_>>()
    );
    assert!(
        bare.contains_key("nextSlugs") && bare["nextSlugs"].is_null(),
        "`null` nextSlugs is present-and-null — UNCONFIGURED, and the board needs \
         the key to exist to tell it from `[]`"
    );
    assert!(
        bare.contains_key("promptPrefix") && bare["promptPrefix"].is_null(),
        "`null` promptPrefix is present-and-null (NO extra prompt)"
    );
    assert_eq!(
        bare["auto"],
        serde_json::json!(false),
        "and a fresh column defaults to NOT auto-advancing — the compatibility \
         rule: adding the capability must not make an existing board move anything"
    );
    // The pair's `null` arms, and these two are the UPGRADE case: every column in
    // every pre-canvas database arrives here, and the canvas branches on exactly
    // this pair to decide "run dagre for this node". An absent key and a `null`
    // read the same in JS, but the mirror declares them REQUIRED (`number | null`,
    // not `number?`), so the key must be there — the same argument
    // `nextSlugs`'s arm above makes about `[]` versus `null`.
    assert!(
        bare.contains_key("positionX") && bare["positionX"].is_null(),
        "`null` positionX is present-and-null — NEVER hand-arranged, so dagre \
         lays this node out; got {:?}",
        bare.keys().collect::<Vec<_>>()
    );
    assert!(
        bare.contains_key("positionY") && bare["positionY"].is_null(),
        "and `null` positionY arrives present-and-null beside it — a half-pair on \
         the wire would mean a node at a known X and an unknown Y, which is the \
         state `require_position_pair` refuses and no row may hold"
    );
}

/// (the pair arrives together, or not at all) the wire's half-set refusal, at the
/// one door where a half-pair is expressible.
///
/// JSON has no tuple type, so the command takes two `Option<f64>`s and four
/// combinations arrive; two of them are positions and two are lies. `Some(x),
/// None` is a node at a known X and an unknown Y — the renderer would have to
/// invent a Y, which is the invented-state move this repo refuses at every
/// nullable column's missing SQL `DEFAULT`. `(None, None)` is honest and is the
/// clear.
///
/// `require_position_pair` is a pure function, so the refusal is pinned directly
/// rather than through `board_call`: `tauri::State` cannot be built in a unit test
/// (the header's reason), and unlike the delegations this check has no storage
/// call to stand behind — it runs BEFORE the hop, so there is no `BoardError` in
/// its path at all.
#[test]
fn a_half_set_stage_position_is_refused_at_the_wire_naming_both_values() {
    // The two honest combinations.
    assert_eq!(
        require_position_pair(Some(1.5), Some(-2.0)),
        Ok(Some((1.5, -2.0)))
    );
    assert_eq!(require_position_pair(None, None), Ok(None));

    for (x, y) in [(Some(1.5), None), (None, Some(-2.0))] {
        let err =
            require_position_pair(x, y).expect_err("a half-set pair is refused — a node is a BOX");
        let message = err.to_string();
        assert!(
            message.contains("BOTH") && message.contains("NEITHER"),
            "the sentence states the rule it refused, got `{message}`"
        );
        // BOTH halves are echoed AS THEY ARRIVED, `None` included: the caller is a
        // canvas mid-drag, and the whole point of the refusal is that it does not
        // know which half it lost — a message that printed only the present value
        // would leave it guessing (the `require_artifact_key` rule: rejects, never
        // cleans, because the caller is the only party that can fix it).
        assert!(
            message.contains(&format!("x={x:?}")) && message.contains(&format!("y={y:?}")),
            "the refusal names BOTH coordinates as they arrived, got `{message}`"
        );
        assert_eq!(
            err.kind(),
            "other",
            "the pair's refusal rides `other`: nothing branches on a wire `kind` \
             it does not already handle, and `agent/errors.rs` is baselined at \
             exactly its code-line count — a new kind costs a ledger diff this \
             change has no business making. `store/tasks.ts` reverts on ANY kind."
        );
    }
}

/// (the command's signature IS the `Db` verb's, not an improvement on it) every
/// spelling in the new command's parameter list is a fact the canvas is written
/// against and none is checked by a compiler on either side of the wire — the
/// [`super::workflows`] structure-pin idiom, for the same reason and with the same
/// delimiter (`the run_commands' signatures…`'s note: the block ends at the
/// function's OWN `}`, because a neighbour's doc comment is prose about a
/// different verb).
#[test]
fn set_stage_position_command_signature_matches_the_db_verb_it_delegates_to() {
    let source = include_str!("../../tasks.rs");
    let start = source
        .find("pub async fn set_stage_position(")
        .expect("`set_stage_position` is defined in commands/tasks.rs");
    let rest = &source[start..];
    let end = rest
        .find("\n}\n")
        .expect("the function's own closing brace delimits the block");
    let block = &rest[..end];

    for spelling in [
        "space_path: String",
        "slug: String",
        "x: Option<f64>",
        "y: Option<f64>",
        "Result<StageRow, TasksError>",
    ] {
        assert!(
            block.contains(spelling),
            "the command must take `{spelling}` — the canvas passes camelCase \
             `x`/`y` and Tauri folds them to these, so a rename is a runtime \
             failure on one side and a green compile on both"
        );
    }
    // The pair is refused BEFORE the spawn, and the order is load-bearing: a
    // half-pair must not spend a worker thread or open a connection.
    let refusal = block
        .find("require_position_pair")
        .expect("the pre-flight runs in the command body");
    let hop = block
        .find("spawn_blocking")
        .expect("the delegation is a spawn_blocking");
    assert!(
        refusal < hop,
        "`require_position_pair` must run BEFORE the hop, the `write_artifact` \
         and `create_task` pre-flight rule"
    );
}
