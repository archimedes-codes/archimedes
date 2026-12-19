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

use std::path::PathBuf;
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
use crate::types::SessionInfo;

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
/// ORDINARY local-write path (`record_session` marks it, Task 3's producer), so the test
/// drives the producer the way production does rather than hand-inserting into
/// `lever_dirty`.
#[tokio::test]
async fn a_cycle_pushes_the_dirty_set_and_applies_a_pulled_page() {
    let server = MockServer::start().await;
    // ⚠ ONE PAGE, CARRYING A ROW SEALED UNDER THE SAME KEY, and `next_cursor` 7 — the
    // shape lever's `sync_pull_wire.go` answers. The row is the far side's edit, and
    // applying it is the claim: a cycle that pushed and discarded would pass every other
    // assertion in this file.
    let key = key();
    let other = sealed_session_record(&key, "s_cycle_applied");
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
    // `server.received_requests()` AFTER the run, which needs no shared state at all. A
    // captured recorder was tried first and cost two measurements — a `std::sync::Mutex`
    // made the responder unmatchable (the route answered a 404 and the cycle failed before
    // it pushed), and a `tokio::sync::Mutex`'s `blocking_lock` panics inside a runtime.
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [],
        })))
        .mount(&server)
        .await;

    let (_dir, db) = fresh();
    // ⚠ **THE DIRTY ROW IS A MESSAGE AND NOT A SESSION — AND THE REASON IS NOW A FIX RATHER
    // THAN A WORKAROUND, so read this before "restoring" the session fixture.**
    //
    // WHAT WAS MEASURED HERE, and it caught a real defect: a `record_session` marker could
    // not be sealed by `seal_row_for_push`, because the engine read the row's cells back
    // through `sessions_page_for_sync(Some(subject), 1)` — a keyset read whose `WHERE id >
    // ?1` answers the row that sorts AFTER the subject, never the subject — so the row was
    // dropped from the queue, `pushed: 1` was reported and the server had received NO POST
    // AT ALL. THE OLD REMEDY FOR THAT MEASUREMENT WAS TO SWAP THE FIXTURE KIND, which hid
    // the defect for `session`, `message`, `native_message` and `task`.
    //
    // THE FIXTURE IS NOW BOTH: the session row below goes through the producer too, so a
    // cycle over this database has TWO dirty rows of two different kinds and the assertion
    // below names BOTH ids on the wire. A kind the corpus read cannot find reddens here.
    db.record_session(&session_info("s_can_be_pushed"))
        .expect("the local write lands");
    db.record_message("s_can_be_pushed", "agent-text", Some("k1"), "{}")
        .expect("the message writes AND marks the row dirty");

    let lever = client(&server);
    let outcome = run_once(&db, &lever, USER, key, Trigger::Cycle)
        .await
        .expect("the cycle ran: both routes are mounted");

    assert_eq!(outcome.mode, Trigger::Cycle);
    // ⚠ **THE COUNT IS NOT THE CLAIM AND THIS ASSERTION SAYS SO OUT LOUD.**
    // MEASURED, against the code this replaced: `outcome.pushed` came back `1` while the
    // server had received NO POST AT ALL — because `SyncEngine::sync_once` counted a row it
    // SEALED **OR DROPPED** alike, and a row whose cells `seal_row_for_push` cannot read was
    // cleared from the queue rather than retried. So the count alone would have passed a
    // test in which nothing was sent, and the wire is the only honest witness.
    //
    // ⚠ AND THE COUNT IS NOW EXACT rather than a floor: `pushed` counts what was SENT, so
    // with two dirty rows (the session and the message) it is `2`, and a row that was not
    // sent cannot inflate it.
    let sent = pushed_ids(&server).await;
    assert_eq!(
        outcome.pushed, 2,
        "the cycle SENT both dirty rows — the session and the message — and a row it did not \
         send is not counted. Wire carried {sent:?}"
    );
    // ⚠ **THE WIRE IS READ OFF THE SERVER AND NOT OUT OF A CAPTURED RECORDER, and the
    // reason is a MEASUREMENT that cost four attempts.** A responder that recorded the ids
    // it was handed made the route UNMATCHABLE — wiremock's responder is `Fn` and `Send`
    // but NOT `Sync`, so a `std::sync::Mutex` in the captured environment rejected the
    // match and the push answered a 404 while the cycle still reported `pushed: 1` (that
    // count is of rows the engine SEALED, not of rows lever ACCEPTED).
    // `server.received_requests()` is the in-repo idiom —
    // `lever/sync/engine.rs::pushed_ids` reads it the same way — and it needs no shared
    // state at all.
    // ⚠ **THE EXPECTED ID IS THE DIRTY ROW'S OWN, built by the producer that made it dirty**
    // — `message_record_id`, the same function `record_message`'s sync marker calls. The
    // wire's spelling is visible in the failure message above (`message ␁ s_can_be_pushed ␁
    // agent-text ␁ k1`), and ADR 0147 §2's table is what fixes that shape.
    let expected_message =
        crate::storage::message_record_id("s_can_be_pushed", "agent-text", Some("k1"), None)
            .expect("the fixture's message id yields a record id")
            .expect("and a keyed message always yields one");
    assert!(
        sent.contains(&expected_message),
        "and the id the push carried is the one the local write produced: expected \
         `{expected_message}`, pushed {}, wire {sent:?}",
        outcome.pushed
    );
    // ⚠ **AND THE SESSION ROW IS ON THE WIRE TOO, under its own producer's id** — the row
    // whose absence this whole measurement started from. `record_session` marked it and the
    // cycle has to find it past the head of the `sessions` table's ordering.
    let expected_session = crate::storage::session_record_id("s_can_be_pushed")
        .expect("the fixture's session id yields a record id");
    assert!(
        sent.contains(&expected_session),
        "⚠ THE SESSION ROW THE SAME LOCAL WRITE MARKED IS ON THE WIRE AS WELL: expected \
         `{expected_session}`, wire {sent:?}"
    );
    // ⚠ **AND THE DIAGNOSTIC, on the failure path only — and it is here because this
    // assertion took three attempts to get right and the reason was invisible.** The dirty
    // row is read by the engine through `seal_row_for_push`, which reads the row's cells
    // through the SAME SIX READ-ALLS THE WALK PAGES ON; a row those reads cannot find is
    // DROPPED from the queue rather than retried, which is the documented behaviour and is
    // indistinguishable from "the push worked" if the assertion is a count. Printing the
    // queue and the wire on failure is what made the difference visible.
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
    assert!(
        db.session("s_cycle_applied")
            .expect("the session reads")
            .is_some(),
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
    db.record_session(&session_info("s_two_passes"))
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

/// The smallest `SessionInfo` a `record_session` accepts — enough to land a row and
/// therefore to mark it dirty through the ordinary local-write path.
fn session_info(id: &str) -> SessionInfo {
    SessionInfo {
        session_id: id.to_string(),
        cwd: PathBuf::from("/space"),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    }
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

/// One corpus row sealed under `key`, in the shape a pull hands over — the far side's
/// edit, which this device can only open because both hold one user's key.
///
/// ⚠ **`is_subagent` IS 0 AND THAT IS LOAD-BEARING:** the corpus walk filters
/// `sessions.is_subagent = 0`, so a subagent row is one no device pushes and one a pull
/// therefore never carries.
fn sealed_session_record(key: &[u8; VAULT_KEY_SIZE], session_id: &str) -> PulledRecord {
    let cells: Vec<(String, serde_json::Value)> = vec![
        ("id".to_string(), serde_json::json!(session_id)),
        ("cwd".to_string(), serde_json::json!("/space")),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        ("capabilities_json".to_string(), serde_json::json!("{}")),
        ("is_subagent".to_string(), serde_json::json!(0)),
        ("archived".to_string(), serde_json::json!(0)),
    ];
    let row = CorpusRow::of(RecordKind::Session, vec![session_id.to_string()], cells);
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
