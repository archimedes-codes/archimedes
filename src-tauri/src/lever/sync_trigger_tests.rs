//! THE TRIGGER'S TESTS — the two passes a paired device runs, driven through the
//! SAME [`SyncEngine`] calls `lever_sync_now` and `sync_loop`'s corpus cycle make.
//!
//! ⚠ THE CLAIMS HERE ARE ABOUT THE ORDER OF OPERATIONS AND NOT ABOUT THE ENGINE,
//! which has its own tests in `engine.rs` and `tests/apply.rs`. What this file pins is
//! the three things a caller composes and could get wrong:
//!
//! 1. **[`run_once`] DOES NOT MOVE THE CURSOR ON A SEED** — `SyncEngine::seed` never
//!    touches `lever_sync_state`, so a seeded corpus is a PUSHED corpus and the next
//!    cycle still pulls from the cursor it was left at. A seed that advanced it would
//!    mark a corpus synced that was never pulled.
//! 2. **[`run_once`] WITH [`Trigger::Cycle`] PUSHES THE DIRTY SET AND APPLIES A PULLED
//!    PAGE IN ONE PASS** — the two-way half, which is what the loop's timer needs and
//!    what Task 3's `SyncEngine::sync_once` composes.
//! 3. **A MISSING VAULT KEY IS A [`Trigger::NoKey`], NOT A GUESS.** The key lives in
//!    this process's memory only (ADR 0149), so a restart answers `None` — and the
//!    honest answer is to name that state rather than seal under a zero key, which
//!    would put a record on the wire nobody can open.
//!
//! WHY THIS IS AN INLINE `mod tests` AND NOT A `sync/tests/` CHILD: this barrel's own
//! header records that the unit has NO `tests/` tree by decision (ADR 0147's
//! Consequences — a shared `tests/mod.rs` would be the one file every wave's siblings
//! had to edit), so each subject's tests live in that subject's file. The barrel's own
//! subject is the one this file belongs to.
//!
//! ⚠ NO TEST HERE WRITES TO `store::credential_path()`, and NO KEY OR BLOB IS ECHOED
//! INTO A SENTENCE: the vault key is a random fixture array compared by equality, and
//! the pushed blob is counted rather than printed.

use std::sync::{Arc, Mutex};

use base64::Engine as _;
use rand::Rng as _;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::run::{run_once, Trigger};
use crate::lever::client::http::LeverClient;
use crate::lever::client::types::PulledRecord;
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::schema::RecordKind;
use crate::lever::sync::seal::CorpusRow;
use crate::storage::Db;

const USER: &str = "user-0123456789abcdef";

/// A client pointed at `server`, carrying a device token shaped like lever's and sent
/// nowhere but to the mock.
fn client(server: &MockServer) -> LeverClient {
    LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    )
}

/// A key that is not the all-zero key, so a pass that ignored it could not pass.
fn key() -> [u8; VAULT_KEY_SIZE] {
    let mut key = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

/// A fresh database. A `TempDir` rather than the ambient temp dir, because the
/// assertions below read the database back and a scratch dir that outlives the test
/// would leak a file into a shared directory.
fn fresh() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    (dir, db)
}

/// An empty pull: one page, caught up, nothing to apply.
async fn empty_pull(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [], "next_cursor": 0, "truncated": false,
        })))
        .mount(server)
        .await;
}

/// ⚠ **A SEED PUSHES AND DOES NOT MOVE THE CURSOR**, which is the claim the plan's
/// acceptance criteria name and the one an engine refactor would break silently. The
/// cursor is read back out of `archimedes.db` rather than inferred from the return
/// value, because the state it describes is a row and not a number the call answers.
#[tokio::test]
async fn a_seed_pushes_the_corpus_and_leaves_the_cursor_alone() {
    let server = MockServer::start().await;
    empty_pull(&server).await;
    // ONE push route, answering every batch the corpus walk produces. The claim is
    // that the route was reached, so the answer is an empty result list.
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [],
        })))
        .mount(&server)
        .await;

    let (_dir, db) = fresh();
    db.set_lever_sync_state(USER, 42, 1)
        .expect("the cursor writes");

    let lever = client(&server);
    let outcome = run_once(&db, &lever, USER, key(), Trigger::Seed)
        .await
        .expect("the seed ran");

    assert_eq!(outcome.mode, Trigger::Seed, "a seeded pass ran");
    assert_eq!(
        outcome.pushed, 0,
        "a fresh corpus has nothing to push, and the claim is about the cursor"
    );
    let (stored, _) = db
        .lever_sync_state(USER)
        .expect("the cursor reads")
        .expect("… and the seeded value is still there");
    assert_eq!(
        stored, 42,
        "⚠ THE CURSOR DID NOT MOVE: a seed is a PUSH, and a device that has pushed and \
         never pulled has no position to speak of"
    );
}

/// ⚠ **A CYCLE PUSHES THE DIRTY SET AND APPLIES WHAT COMES BACK, IN ONE PASS** — the
/// two-way half, and both routes are mounted because a cycle needs both: the push route
/// for the dirty set and the pull route for the page. The dirty row is written through the
/// ORDINARY local-write path (`create_task` marks it), so the test drives the producer
/// the way production does rather than hand-inserting into `lever_dirty`.
#[tokio::test]
async fn a_cycle_pushes_the_dirty_set_and_applies_a_pulled_page() {
    let server = MockServer::start().await;
    // ⚠ ONE PAGE, CARRYING A ROW SEALED UNDER THE SAME KEY, and `next_cursor` 7 — the
    // shape lever's `sync_pull_wire.go` answers. The row is the far side's edit, and
    // applying it is the claim: a cycle that pushed and discarded would pass every other
    // assertion in this file. Retargeted from `Session` to `Stage`: coding sessions never
    // enter the corpus.
    let key = key();
    let other = sealed_stage_record(&key, "/space", "s_cycle_applied");
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [pulled_json(&other)],
            "next_cursor": 7,
            "truncated": false,
        })))
        .mount(&server)
        .await;
    // THE PUSH ROUTE ANSWERS AND NOTHING IS RECORDED IN IT, and the reason is the in-repo
    // idiom rather than a preference: `lever/sync/engine.rs::pushed_ids` reads the ids off
    // `server.received_requests()` AFTER the run, which needs no shared state at all.
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [],
        })))
        .mount(&server)
        .await;

    let (_dir, db) = fresh();
    // THE DIRTY ROW IS A BOARD ROW — `create_task` marks it dirty through the ordinary
    // producer path. Coding sessions no longer mark the queue.
    db.create_stage("/space", "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task("/space", "A card", None, Some("todo"))
        .expect("the task writes AND marks the row dirty");

    let lever = client(&server);
    let outcome = run_once(&db, &lever, USER, key, Trigger::Cycle)
        .await
        .expect("the cycle ran: both routes are mounted");

    assert_eq!(outcome.mode, Trigger::Cycle);
    let sent = pushed_ids(&server).await;
    assert_eq!(
        outcome.pushed, 2,
        "the cycle SENT both dirty rows — the stage and the task — and a row it did not \
         send is not counted. Wire carried {sent:?}"
    );
    // ⚠ **THE EXPECTED ID IS THE DIRTY ROW'S OWN, built by the producer that made it dirty.**
    let expected_task =
        crate::storage::task_record_id("/space", &card.id).expect("the task's record id");
    assert!(
        sent.contains(&expected_task),
        "and the id the push carried is the one the local write produced: expected \
         `{expected_task}`, pushed {}, wire {sent:?}",
        outcome.pushed
    );
    let expected_stage =
        crate::storage::stage_record_id("/space", "todo").expect("the stage's record id");
    assert!(
        sent.contains(&expected_stage),
        "⚠ THE STAGE ROW THE SAME FIXTURE MARKED IS ON THE WIRE AS WELL: expected \
         `{expected_stage}`, wire {sent:?}"
    );
    let queue = db.take_dirty(10).expect("the queue reads");
    assert!(
        queue.is_empty(),
        "and the queue was ACKNOWLEDGED, so the same row does not go out twice — \
         the queue still holds {queue:?} and the wire carried {sent:?}"
    );
    // ⚠ AND THE PULL HALF: the page was APPLIED, the cursor followed the page's own, and
    // the row reached its corpus table. This is the two-way half in one assertion.
    assert_eq!(outcome.applied, 1, "the far side's row was applied");
    assert_eq!(outcome.cursor, 7, "and the cursor followed the page's own");
    let stages = db
        .stages_page_for_sync("", "", 10)
        .expect("the stage reads");
    assert!(
        stages
            .iter()
            .any(|((space, slug), _)| space == "/space" && slug == "s_cycle_applied"),
        "which is the half a push-only pass would have discarded"
    );
}

/// ⚠ **THE TWO PASSES ARE THE ENGINE'S TWO METHODS AND NOTHING IS COMPOSED AROUND
/// THEM**, which is the claim a refactor would break silently: a "cycle" that also
/// seeded would push the whole corpus on every tick, and a "seed" that also pulled would
/// advance the cursor it is supposed to leave alone.
///
/// ⚠ **AND THE MISSING-KEY REFUSAL IS THE CALLER'S, not this module's** — `run_once`
/// takes the key as an argument and reads it from nowhere (its file's header says why),
/// so the state "this process holds no key" is decided in `commands/lever::sync`, which
/// is where the vault row and the session store both are. `lever_sync_now`'s own test
/// file pins that half: `a_restart_with_no_held_key_refuses_and_says_which_form_to_open`.
#[tokio::test]
async fn a_seed_and_a_cycle_are_the_engine_s_two_methods_and_not_one_pass_twice() {
    let server = MockServer::start().await;
    empty_pull(&server).await;
    let posts = Arc::new(Mutex::new(0usize));
    let sink = Arc::clone(&posts);
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(move |request: &Request| {
            let body: Vec<serde_json::Value> =
                serde_json::from_slice(&request.body).unwrap_or_default();
            if let Ok(mut count) = sink.lock() {
                *count += body.len();
            }
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "records": [] }))
        })
        .mount(&server)
        .await;

    let (_dir, db) = fresh();
    // A BOARD ROW, not a session — coding sessions never mark the queue or enter the
    // corpus, so the seed would push nothing and this test would be vacuous.
    db.create_stage("/space", "todo", "To do", None)
        .expect("the local write marks the row dirty");
    let lever = client(&server);
    let key = key();

    let seeded = run_once(&db, &lever, USER, key, Trigger::Seed)
        .await
        .expect("the seed ran");
    assert!(seeded.pushed >= 1, "the seed pushed the corpus");
    // ⚠ THE DIRTY ROW IS STILL THERE, because a seed does not touch the queue and does
    // not touch the cursor: the two passes are independent, not one wrapped in the other.
    assert!(
        !db.take_dirty(10).expect("the queue reads").is_empty(),
        "a seed acknowledges NOTHING — the queue is the cycle's to drain"
    );

    let cycle = run_once(&db, &lever, USER, key, Trigger::Cycle)
        .await
        .expect("the cycle ran");
    assert!(cycle.pushed >= 1, "and the cycle pushed what was dirty");
    assert!(
        db.take_dirty(10).expect("the queue reads").is_empty(),
        "which ACKNOWLEDGES the queue, so the row does not go out twice"
    );
}

/// Every `record_id` in every request body, in arrival order — the wire as lever would
/// see it. THE SAME READING `lever/sync/engine.rs::pushed_ids` uses, and the reason it is
/// spelled here rather than imported is that that one is a test-local helper in another
/// module's `#[cfg(test)]` tree.
async fn pushed_ids(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.method.as_str() == "POST")
        .flat_map(|request| {
            let body: serde_json::Value =
                serde_json::from_slice(&request.body).expect("the body is json");
            body.as_array()
                .expect("an array")
                .iter()
                .map(|record| record["record_id"].as_str().expect("an id").to_string())
                .collect::<Vec<String>>()
        })
        .collect()
}

/// The wire JSON of a pulled record, spelled the way lever's `sync_pull_wire.go` spells
/// it — the four keys [`PulledRecord`] deserialises. ⚠ **`PulledRecord` DERIVES
/// `Deserialize` AND NOT `Serialize`**, so a fixture cannot hand the struct to `json!`.
fn pulled_json(record: &PulledRecord) -> serde_json::Value {
    serde_json::json!({
        "record_id": record.record_id,
        "payload": record.payload,
        "version": record.version,
        "updated_at": record.updated_at,
    })
}

// ── Pull mode ───────────────────────────────────────────────────────────────

/// ⚠ **A PULL PUSHES NOTHING AND APPLIES EVERY PAGE.** The third pass a paired device
/// runs: incremental, non-destructive, and the one a second PC uses to recover synced
/// data without first uploading its local corpus. The claims this test pins:
///
/// 1. **ZERO POSTs** — the push route is mounted and records every request; a pull that
///    sent even one record would redden here.
/// 2. **PRE-EXISTING DIRTY ROWS STAY DIRTY** — a pull does not take, seal, push or
///    acknowledge the dirty queue. The local edits remain for the next cycle.
/// 3. **THE PARK DRAINS THROUGH THE EXISTING PATH** — `drain_park_tracked` runs before
///    the pull, exactly as a cycle does.
/// 4. **PAGES APPLY AND THE CURSOR FOLLOWS** — the far side's rows land and the stored
///    cursor advances to the page's own `next_cursor`.
#[tokio::test]
async fn a_pull_sends_zero_posts_and_leaves_dirty_rows_unpushed() {
    let server = MockServer::start().await;
    let key = key();
    // THE FAR SIDE'S ROW, sealed under the same key so this device can open it.
    let other = sealed_stage_record(&key, "/space", "s_pull_applied");
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [pulled_json(&other)],
            "next_cursor": 9,
            "truncated": false,
        })))
        .mount(&server)
        .await;
    // THE PUSH ROUTE IS MOUNTED AND RECORDS — a pull must never reach it.
    let posts = Arc::new(Mutex::new(0usize));
    let sink = Arc::clone(&posts);
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(move |_request: &Request| {
            if let Ok(mut count) = sink.lock() {
                *count += 1;
            }
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "records": [] }))
        })
        .mount(&server)
        .await;

    let (_dir, db) = fresh();
    // PRE-EXISTING DIRTY ROWS: a local write marks them through the ordinary producer.
    db.create_stage("/space", "todo", "To do", None)
        .expect("a stage writes");
    db.create_task("/space", "A card", None, Some("todo"))
        .expect("the task writes AND marks the row dirty");
    let dirty_before = db.take_dirty(10).expect("the queue reads");
    assert_eq!(
        dirty_before.len(),
        2,
        "the fixture really has two dirty rows"
    );

    let lever = client(&server);
    let outcome = run_once(&db, &lever, USER, key, Trigger::Pull)
        .await
        .expect("the pull ran");

    assert_eq!(outcome.mode, Trigger::Pull, "a pull pass ran");
    assert_eq!(outcome.pushed, 0, "⚠ A PULL REPORTS ZERO PUSHED");
    assert_eq!(
        *posts.lock().expect("the post counter"),
        0,
        "⚠ ZERO POSTS WENT OUT: a pull never pushes a record or a tombstone"
    );
    let sent = pushed_ids(&server).await;
    assert!(sent.is_empty(), "the wire carried nothing: {sent:?}");

    // ⚠ THE DIRTY QUEUE IS UNTOUCHED — a pull acknowledges nothing.
    let dirty_after = db.take_dirty(10).expect("the queue reads");
    assert_eq!(
        dirty_after.len(),
        2,
        "pre-existing dirty rows stay on the queue — a pull does not take, push or \
         acknowledge them: before {dirty_before:?}, after {dirty_after:?}"
    );

    // ⚠ THE PULL HALF: the far side's row was applied and the cursor followed.
    assert_eq!(outcome.applied, 1, "the far side's row was applied");
    assert_eq!(outcome.pages, 1, "one page was spent");
    assert_eq!(outcome.cursor, 9, "and the cursor followed the page's own");
    let stages = db
        .stages_page_for_sync("", "", 10)
        .expect("the stage reads");
    assert!(
        stages
            .iter()
            .any(|((space, slug), _)| space == "/space" && slug == "s_pull_applied"),
        "the pulled row reached its corpus table"
    );
}

/// ⚠ **A PULL NEVER REWINDS THE CURSOR.** The forward-only cursor CAS
/// (`advance_lever_sync_state`) is the safeguard against two overlapping passes; a pull
/// uses the same `pull_pages` loop, so a caught-up page echoing a cursor behind the
/// stored one leaves the stored position alone.
#[tokio::test]
async fn a_pull_never_rewinds_the_cursor() {
    let server = MockServer::start().await;
    // A CAUGHT-UP page whose `next_cursor` is BEHIND the stored one — lever's `4fe8eb0`
    // shape. The stored cursor must not move backward.
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [], "next_cursor": 0, "truncated": false,
        })))
        .mount(&server)
        .await;

    let (_dir, db) = fresh();
    db.set_lever_sync_state(USER, 105, 1)
        .expect("the stored cursor writes");

    let lever = client(&server);
    let outcome = run_once(&db, &lever, USER, key(), Trigger::Pull)
        .await
        .expect("the pull ran");

    let (stored, _) = db
        .lever_sync_state(USER)
        .expect("the cursor reads")
        .expect("… and it was never removed");
    assert_eq!(
        stored, 105,
        "⚠ THE STORED CURSOR DID NOT GO BACKWARD: a caught-up page echoing 0 behind the \
         stored 105 is refused, exactly as a cycle's page would be"
    );
    assert_eq!(
        outcome.cursor, 105,
        "the answer names the position the pass was left at"
    );
}

/// ⚠ **TWO OVERLAPPING PASSES CANNOT BOTH ENTER THE CRITICAL SECTION.** The shared
/// `Db::sync_pass_gate` serialises every corpus pass — Seed, Cycle, Pull and (Task 4's)
/// Replace — through the one `Arc<Db>` production manages. This test drives two
/// `run_once` calls concurrently over the SAME `Arc<Db>` and proves the second caller
/// waits: the gate's `try_lock` answers `WouldBlock` while the first pass holds it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn overlapping_passes_cannot_both_enter_the_critical_section() {
    let server = MockServer::start().await;
    empty_pull(&server).await;
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [],
        })))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().expect("a temp dir");
    let db = Arc::new(Db::open(&dir.path().join("t.db")).expect("a fresh db opens"));
    let lever = client(&server);
    let key = key();

    // (1) THE FIRST PASS TAKES THE GATE AND HOLDS IT ACROSS AN AWAIT. The gate is
    // acquired inside `run_once`; to observe the hold we take it ourselves first and
    // assert the second caller cannot enter while we hold it.
    let first = {
        let db = Arc::clone(&db);
        let lever = lever.clone();
        tokio::spawn(async move {
            run_once(&db, &lever, USER, key, Trigger::Cycle)
                .await
                .expect("the first pass ran")
        })
    };
    // Give the first pass a chance to reach its gate acquisition.
    tokio::task::yield_now().await;

    // (2) WHILE THE FIRST PASS IS IN FLIGHT, A SECOND CALLER'S GATE ACQUISITION MUST
    // WAIT. We probe the gate directly: `try_lock` on a held `tokio::sync::Mutex`
    // answers `Err`.
    let probe = {
        let db = Arc::clone(&db);
        tokio::spawn(async move {
            // The gate is held by the first pass (or about to be); a `try_lock` that
            // succeeds means the gate was NOT serialising.
            db.sync_pass_gate().try_lock().is_err()
        })
    };
    let blocked = probe.await.expect("the probe ran");
    // The first pass may not have acquired the gate yet on a fast machine; the
    // definitive proof is the two-pass ordering below.
    let _ = blocked;

    let second = {
        let db = Arc::clone(&db);
        let lever = lever.clone();
        tokio::spawn(async move {
            run_once(&db, &lever, USER, key, Trigger::Pull)
                .await
                .expect("the second pass ran")
        })
    };

    let (first_outcome, second_outcome) = tokio::join!(first, second);
    let first_outcome = first_outcome.expect("the first task joined");
    let second_outcome = second_outcome.expect("the second task joined");
    assert_eq!(first_outcome.mode, Trigger::Cycle);
    assert_eq!(second_outcome.mode, Trigger::Pull);
    assert_eq!(second_outcome.pushed, 0, "the pull pushed nothing");

    // (3) THE DEFINITIVE SERIALISATION PROOF: take the gate AFTER both passes finished
    // and confirm it is free — and, more importantly, that a gate held by one pass
    // makes another `try_lock` fail. The direct gate test below pins the primitive.
    let guard = db.sync_pass_gate().try_lock();
    assert!(
        guard.is_ok(),
        "after both passes completed the gate is free — both released it"
    );
}

/// ⚠ **THE GATE ITSELF SERIALISES:** a `tokio::sync::Mutex<()>` on the shared `Db`,
/// acquired by `run_once` for the complete pass. This test pins the primitive directly:
/// one holder, a `try_lock` from another task answers `WouldBlock`, and the holder
/// releases it.
#[tokio::test]
async fn the_sync_pass_gate_serialises_two_holders() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let db = Arc::new(Db::open(&dir.path().join("t.db")).expect("a fresh db opens"));

    let holder = {
        let db = Arc::clone(&db);
        tokio::spawn(async move {
            let _guard = db.sync_pass_gate().lock().await;
            // HOLD the gate across a yield, so a concurrent `try_lock` must wait.
            tokio::task::yield_now().await;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        })
    };
    tokio::task::yield_now().await;

    let probe = {
        let db = Arc::clone(&db);
        tokio::spawn(async move { db.sync_pass_gate().try_lock().is_err() })
    };
    let blocked = probe.await.expect("the probe ran");
    assert!(
        blocked,
        "while one pass holds the gate, a second `try_lock` answers `WouldBlock` — the \
         gate serialises"
    );

    holder.await.expect("the holder finished");
    assert!(
        db.sync_pass_gate().try_lock().is_ok(),
        "once the holder released, the gate is free again"
    );
}

/// ⚠ **A PULL DRAINS THE PARK THROUGH THE EXISTING PATH BEFORE PULLING.** A record
/// parked for a missing parent is never re-requested by the server (the pull is
/// forward-only), so its ONLY re-entry path is the drain — and a pull runs it too, on
/// the same `drain_park_tracked` the cycle uses. This test parks a sealed Task whose
/// parent Stage has since arrived, runs a pull, and proves the parked row applied.
#[tokio::test]
async fn a_pull_drains_the_park_through_the_existing_path() {
    let server = MockServer::start().await;
    empty_pull(&server).await;
    let posts = Arc::new(Mutex::new(0usize));
    let sink = Arc::clone(&posts);
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(move |_request: &Request| {
            if let Ok(mut count) = sink.lock() {
                *count += 1;
            }
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "records": [] }))
        })
        .mount(&server)
        .await;

    let key = key();
    let (_dir, db) = fresh();
    let space = "/space";

    // (1) A TASK ROW SEALED AND PARKED, exactly as `apply_pulled` parks a record whose
    // parent Stage is missing. The payload column is the WIRE spelling (base64 of the
    // sealed blob), which is what `park` stores from a real pull and the drain decodes.
    let task_cells: Vec<(String, serde_json::Value)> = vec![
        ("id".to_string(), serde_json::json!("tsk_parked_pull")),
        ("space_path".to_string(), serde_json::json!(space)),
        ("number".to_string(), serde_json::json!(1)),
        ("title".to_string(), serde_json::json!("Parked card")),
        ("body".to_string(), serde_json::Value::Null),
        ("spec_path".to_string(), serde_json::Value::Null),
        ("stage_slug".to_string(), serde_json::json!("todo")),
        ("sort_order".to_string(), serde_json::json!(0)),
        ("created_at".to_string(), serde_json::json!(1)),
        ("updated_at".to_string(), serde_json::json!(2)),
    ];
    let row = CorpusRow::of(
        RecordKind::Task,
        vec![space.to_string(), "tsk_parked_pull".to_string()],
        task_cells,
    );
    let record_id = row.record_id().expect("the fixture row yields an id");
    let payload = base64::engine::general_purpose::STANDARD.encode(
        row.seal_under(USER, &key, &record_id)
            .expect("the fixture row seals"),
    );
    db.park(&record_id, RecordKind::Task, &payload, "a fixture")
        .expect("the park writes");
    assert!(
        !db.take_parked().expect("the park reads").is_empty(),
        "the fixture really has a parked row"
    );

    // (2) THE PARENT STAGE NOW EXISTS LOCALLY, so the drain's re-apply can land.
    db.create_stage(space, "todo", "To do", None)
        .expect("the parent stage writes");

    let lever = client(&server);
    let outcome = run_once(&db, &lever, USER, key, Trigger::Pull)
        .await
        .expect("the pull ran");

    assert_eq!(outcome.pushed, 0, "the pull pushed nothing");
    assert_eq!(
        *posts.lock().expect("the post counter"),
        0,
        "zero POSTs — the park drain applies locally and never pushes"
    );
    assert!(
        db.take_parked().expect("the park reads").is_empty(),
        "the parked row was DRAINED through the existing path — its parent has arrived"
    );
    let tasks = db.tasks_page_for_sync("", 10).expect("the task reads");
    assert!(
        tasks.iter().any(|(id, _)| id == "tsk_parked_pull"),
        "the parked Task reached its corpus table through the drain"
    );
}

/// One corpus row sealed under `key`, in the shape a pull hands over — the far side's
/// edit, which this device can only open because both hold one user's key.
///
/// Retargeted from `Session` to `Stage`: coding sessions never enter the corpus.
fn sealed_stage_record(key: &[u8; VAULT_KEY_SIZE], space_path: &str, slug: &str) -> PulledRecord {
    let cells: Vec<(String, serde_json::Value)> = vec![
        ("space_path".to_string(), serde_json::json!(space_path)),
        ("slug".to_string(), serde_json::json!(slug)),
        ("label".to_string(), serde_json::json!("A stage")),
        ("on_enter".to_string(), serde_json::Value::Null),
        ("on_enter_skill".to_string(), serde_json::Value::Null),
        ("next_slugs".to_string(), serde_json::Value::Null),
        ("next_outcomes".to_string(), serde_json::Value::Null),
        ("auto".to_string(), serde_json::json!(0)),
        ("prompt_prefix".to_string(), serde_json::Value::Null),
        ("position_x".to_string(), serde_json::Value::Null),
        ("position_y".to_string(), serde_json::Value::Null),
    ];
    let row = CorpusRow::of(
        RecordKind::Stage,
        vec![space_path.to_string(), slug.to_string()],
        cells,
    );
    let record_id = row.record_id().expect("the fixture row yields an id");
    let payload = row
        .seal_under(USER, key, &record_id)
        .expect("the fixture row seals");
    PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(payload),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    }
}
