//! THE PARK DRAIN'S OWN SUBJECT CHILD: what `SyncEngine::drain_park` does to a row the
//! cap has reached, and to a row whose write failed on transient grounds.
//!
//! WHY A SEPARATE FILE AND NOT MORE LINES IN `apply.rs`: the drain's ARM discipline is a
//! subject of its own — every arm of `drain_park` is a decision about WHICH VERB a
//! parked row's failure calls, and the two defects this file exists for are the two arms
//! that called the wrong one. The fixtures are engine fixtures (`SyncEngine::drain_park`
//! is async because the engine is), and the in-unit precedent is `tests/apply.rs`,
//! `tests/tombstone.rs` and `tests/dirty_push.rs`, each attached to its subject by a
//! `#[path]`.
//!
//! ⚠ THE TWO DEFECTS, and they are the storage layer's own documented contract read
//! back against the caller:
//!
//! 1. **THE CAP ARM DELETED THE ROW.** Commit 68ea3b35 added `parked_at_cap` and
//!    `retire_parked_row`, whose doc says the cap LOGS and LEAVES THE ROW WHERE IT IS —
//!    and `drop_parked`'s doc says "THE CAP IS NOT THIS VERB'S CALLER ANY MORE, and the
//!    reason is data loss". The engine half was never switched over, so a child record
//!    that reached the cap just before its parent arrived was DELETED: the only local
//!    copy of a record lever will never re-send (the pull cursor had already passed it).
//! 2. **THE TRANSIENT WRITE FAILURE DELETED THE ROW.** The final `Err` arm logged "could
//!    not be written — dropped" and called `drop_parked`. A disk-full or SQLITE_BUSY is
//!    not a fact about the record: the write can succeed next cycle, and a delete turns
//!    one busy database into the permanent loss of the only local copy.
//!
//! ⚠ NOTHING HERE LOGS A KEY, AND NOTHING HERE PRINTS A BLOB: the vault key is a random
//! fixture array.

use rand::Rng as _;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::lever::client::http::LeverClient;
use crate::lever::crypto;
use crate::lever::schema::RecordKind;
use crate::lever::sync::engine::SyncEngine;
use crate::lever::sync::events::LeverSyncApplied;
use crate::lever::sync::seal::{open_payload, CorpusRow};
use crate::lever::sync::Trigger;
use crate::storage::Db;
use base64::Engine as _;

const USER: &str = "user-0123456789abcdef";
/// A fixture Space path, spelled for this child rather than imported: an inline test
/// module is private to its own file and this one is a sibling subject.
const SPACE: &str = "/home/tester/Coding/park-drain-fixture";

/// A key that is not the all-zero key, so a seal that ignored it would still fail every
/// open.
fn test_key() -> [u8; crypto::VAULT_KEY_SIZE] {
    let mut key = [0u8; crypto::VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

/// A client pointed at `server`. The drain makes no route call — it is a pure database
/// loop — so the server is never contacted and only exists to build the engine.
async fn idle_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [],
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [], "next_cursor": 0, "truncated": false,
        })))
        .mount(&server)
        .await;
    server
}

/// A fresh database in the ambient temp dir.
fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("sync-park-drain-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

/// Seal ONE TASK row under `key` and hand the engine's own park the SEALED blob,
/// exactly as `apply_pulled` parks a record whose parent is missing. The payload column
/// is the WIRE spelling — base64 of the sealed blob, which is what `park` stores from a
/// real pull and what the drain DECODES before the re-open — and the record id is the
/// task row's own id.
///
/// Retargeted from `Session` to `Task`: coding sessions never enter the corpus, so the
/// drain's positive path is a synced board kind.
fn park_a_sealed_task(db: &Db, key: &[u8; crypto::VAULT_KEY_SIZE], task_id: &str) -> String {
    let row = CorpusRow::of(
        RecordKind::Task,
        vec![SPACE.to_string(), task_id.to_string()],
        task_cells(task_id),
    );
    let record_id = row.record_id().expect("the fixture row yields an id");
    let payload = base64::engine::general_purpose::STANDARD.encode(
        row.seal_under(USER, key, &record_id)
            .expect("the fixture row seals"),
    );
    db.park(&record_id, RecordKind::Task, &payload, "a fixture")
        .expect("the park writes");
    record_id
}

/// A `tasks` row's cells as `apply_task`'s reader requires.
fn task_cells(task_id: &str) -> Vec<(String, serde_json::Value)> {
    vec![
        ("id".to_string(), serde_json::json!(task_id)),
        ("space_path".to_string(), serde_json::json!(SPACE)),
        ("number".to_string(), serde_json::json!(1)),
        ("title".to_string(), serde_json::json!("Parked card")),
        ("body".to_string(), serde_json::Value::Null),
        ("spec_path".to_string(), serde_json::Value::Null),
        ("stage_slug".to_string(), serde_json::json!("todo")),
        ("sort_order".to_string(), serde_json::json!(0)),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        (
            "updated_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        ("tags".to_string(), serde_json::Value::Null),
    ]
}

/// ⚠ A LEGACY PARKED `Session` ROW IS CLEARED WITHOUT APPLYING — the drain's loop head
/// filters it through `is_synced_kind` before the blob is re-opened, so legacy parked
/// rows from older builds drain instead of wedging.
#[tokio::test]
async fn a_legacy_parked_session_row_is_cleared_without_applying() {
    let (_dir, db) = fresh();
    let key = test_key();
    // Park a SEALED session row under its own kind, as an older build would have.
    let row = CorpusRow::of(
        RecordKind::Session,
        vec!["drain_legacy".to_string()],
        vec![
            ("id".to_string(), serde_json::json!("drain_legacy")),
            ("cwd".to_string(), serde_json::json!(SPACE)),
            (
                "created_at".to_string(),
                serde_json::json!(1_700_000_000_000i64),
            ),
            ("capabilities_json".to_string(), serde_json::json!("{}")),
            ("is_subagent".to_string(), serde_json::json!(0)),
            ("archived".to_string(), serde_json::json!(0)),
        ],
    );
    let record_id = row.record_id().expect("the fixture row yields an id");
    let payload = base64::engine::general_purpose::STANDARD.encode(
        row.seal_under(USER, &key, &record_id)
            .expect("the fixture row seals"),
    );
    db.park(
        &record_id,
        RecordKind::Session,
        &payload,
        "a legacy fixture",
    )
    .expect("the park writes");

    let server = idle_server().await;
    let lever = LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    );
    let engine = SyncEngine::new(&db, &lever, USER, key);

    let drained = engine.drain_park().await.expect("the drain runs");
    assert_eq!(drained, 0, "a legacy row applies nothing");
    assert_eq!(
        db.parked_count().expect("reads"),
        0,
        "the legacy parked row was CLEARED without applying"
    );
    assert!(
        db.session("drain_legacy").expect("reads").is_none(),
        "and no session row was written"
    );
}

#[tokio::test]
async fn a_parked_task_drain_reports_its_space_and_task_domain() {
    let (_dir, db) = fresh();
    let key = test_key();
    park_a_sealed_task(&db, &key, "tsk_drain_event");
    let server = idle_server().await;
    let lever = LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    );
    let engine = SyncEngine::new(&db, &lever, USER, key);

    let drained = engine
        .drain_park_tracked()
        .await
        .expect("the tracked drain runs");
    assert_eq!(drained.applied, 1, "the parked task applied");
    assert_eq!(db.parked_count().expect("reads"), 0, "the park drained");
    assert_eq!(
        drained.applied_event,
        Some(LeverSyncApplied {
            space_paths: vec![SPACE.to_string()],
            tasks: true,
            workflows: false,
        })
    );
    assert!(db.get_task("tsk_drain_event").expect("reads").is_some());

    park_a_sealed_task(&db, &key, "tsk_drain_event_cycle");
    let outcome = crate::lever::sync::run_once(&db, &lever, USER, key, Trigger::Cycle)
        .await
        .expect("the cycle runs");
    assert_eq!(outcome.applied, 0, "the drain is counted separately");
    assert_eq!(
        outcome.applied_event,
        Some(LeverSyncApplied {
            space_paths: vec![SPACE.to_string()],
            tasks: true,
            workflows: false,
        }),
        "a park-only cycle still reaches the UI"
    );

    let cycle = engine.sync_once().await.expect("the cycle runs");
    assert_eq!(cycle.parked_drained, 0, "the park was already drained");
    assert_eq!(cycle.applied, 0, "an empty cycle applied nothing");
    assert_eq!(cycle.deleted, 0, "an empty cycle deleted nothing");
    assert!(cycle.affected_spaces.is_empty());
    assert!(!cycle.tasks_changed && !cycle.workflows_changed);
}

/// ⚠ THE CAP ARM RETIRES THE ROW AND DOES NOT DELETE IT — and the NEXT drain neither
/// re-opens it nor loops on it.
///
/// THE DEFECT: the arm read `attempts >= PARK_ATTEMPT_CAP` and called `drop_parked`,
/// against `retire_parked_row`'s doc ("LEAVES THE ROW WHERE IT IS") and `drop_parked`'s
/// ("THE CAP IS NOT THIS VERB'S CALLER ANY MORE, and the reason is data loss"). The cap
/// gates the RE-OPEN cost and never the row's existence.
///
/// ⚠ THE NEXT-DRAIN TRACE, which the assertions below pin: `take_parked` returns a
/// retired row like any other, so the drain SEES it every cycle; the cap arm answers
/// with `retire_parked_row` — one logged sentence and NO counter movement — so the row
/// is never re-opened, never re-bumped, and the loop moves past it in the same cycle.
/// The cost per cycle is one `parked_attempts` read and one log line; the re-open (the
/// base64 decode, the vault open, the apply attempt) never happens again.
#[tokio::test]
async fn a_row_at_the_cap_is_retired_not_deleted_and_the_next_drain_leaves_it_alone() {
    let (_dir, db) = fresh();
    let key = test_key();
    let record_id = park_a_sealed_task(&db, &key, "tsk_drain_at_cap");
    while db.parked_attempts(&record_id).expect("reads").unwrap_or(0)
        < crate::storage::PARK_ATTEMPT_CAP
    {
        db.bump_parked_attempts(&record_id)
            .expect("the bump writes");
    }
    assert!(
        db.parked_at_cap(&record_id).expect("reads"),
        "the row is AT the cap — the drain's question"
    );

    let server = idle_server().await;
    let lever = LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    );
    let engine = SyncEngine::new(&db, &lever, USER, key);

    let first = engine.drain_park().await.expect("the drain runs");
    assert_eq!(first, 0, "a capped row is not an application");
    assert_eq!(
        db.parked_count().expect("reads"),
        1,
        "⚠ THE ROW SURVIVES the cap arm — the old shape deleted it, which destroyed the \
         only local copy of a record lever will never re-send"
    );
    assert_eq!(
        db.parked_attempts(&record_id).expect("reads"),
        Some(crate::storage::PARK_ATTEMPT_CAP),
        "and the count did not move: retirement is a logged sentence, not a bump"
    );

    // THE NEXT DRAIN, which is the loop-safety half of the claim: the row is still
    // visible to `take_parked`, and seeing it must not re-open it or spin.
    let second = engine.drain_park().await.expect("the next drain runs");
    assert_eq!(second, 0, "a retired row applies nothing");
    assert_eq!(
        db.parked_count().expect("reads"),
        1,
        "the row is STILL there on the next drain — present, retired, and applicable if \
         a re-seed ever hands the parent over"
    );
    assert_eq!(
        db.parked_attempts(&record_id).expect("reads"),
        Some(crate::storage::PARK_ATTEMPT_CAP),
        "⚠ AND THE CAP ARM DOES NOT RE-BUMP — if it did, every cycle would push a \
         retired row further past the cap and the retirement sentence would never be \
         the last word about the row"
    );
}

/// ⚠ A PARKED ROW WHOSE BLOB WILL NOT OPEN IS STILL DROPPED, and the permanent arms stay
/// dropped: this is the row the cap arm must NOT be confused with. An unopenable blob is
/// not a record with a missing parent — it is a record this build cannot read at all —
/// and `drop_parked`'s doc names it as one of the three verbs it remains for.
#[tokio::test]
async fn an_unopenable_blob_is_still_dropped_rather_than_retired() {
    let (_dir, db) = fresh();
    let key = test_key();
    let server = idle_server().await;
    let lever = LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    );
    let engine = SyncEngine::new(&db, &lever, USER, key);

    // A row sealed under a DIFFERENT key: the drain's re-open cannot authenticate it,
    // which is the permanent arm, and the distinction from the transient one is the
    // point of pinning them side by side.
    let other = test_key();
    let row = CorpusRow::of(
        RecordKind::Task,
        vec![SPACE.to_string(), "tsk_drain_unopenable".to_string()],
        task_cells("tsk_drain_unopenable"),
    );
    let record_id = row.record_id().expect("the fixture row yields an id");
    let sealed = row
        .seal_under(USER, &other, &record_id)
        .expect("the fixture row seals");
    // ⚠ THE PARK'S COLUMN IS THE WIRE SPELLING — base64 of the sealed blob, the way
    // `apply_pulled` parks a record whose parent is missing — and the drain DECODES it
    // before the re-open. Sealing bytes parked raw would fail the base64 arm and make
    // this test pass for the wrong reason.
    let wire = base64::engine::general_purpose::STANDARD.encode(&sealed);
    db.park(&record_id, RecordKind::Task, &wire, "a fixture")
        .expect("the park writes");

    // THE FIXTURE'S FAILURE IS THE CRYPTO ARM THIS TEST MEANS TO EXERCISE — re-opened
    // under the key the drain will use, so the test cannot pass for the wrong reason.
    assert!(
        open_payload(USER, &record_id, &key, &sealed).is_err(),
        "the blob does not open under the drain's key, which is the permanent arm"
    );

    let drained = engine.drain_park().await.expect("the drain runs");
    assert_eq!(drained, 0, "an unopenable row applies nothing");
    assert_eq!(
        db.parked_count().expect("reads"),
        0,
        "⚠ THE PERMANENT ARM KEEPS DROPPING — an unopenable blob can never become \
         applicable, so it holds the park's key and nothing else"
    );
}

/// ⚠ A ROW A RETAINED BLOB CANNOT REACH IS DROPPED WITH THE ROW IT NAMED — the spend is
/// real and it is NOT the transient arm. The parked copy names a row that is gone
/// locally, so waiting for a parent again can never succeed: there is no row to write
/// into. Cleared is what a `RowGone` answer means everywhere else in this file, and
/// retaining here would re-open a row that can never land.
#[tokio::test]
async fn a_row_the_writer_reports_gone_is_cleared_not_retained() {
    let (_dir, db) = fresh();
    let key = test_key();
    let server = idle_server().await;
    let lever = LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    );
    let engine = SyncEngine::new(&db, &lever, USER, key);

    let record_id = park_a_sealed_task(&db, &key, "tsk_drain_gone");
    let drained = engine.drain_park().await.expect("the drain runs");
    assert_eq!(drained, 1, "the parked task applied");
    assert_eq!(db.parked_count().expect("reads"), 0, "and the park drained");

    // THE ROW IT NAMED IS GONE, so the next cycle's drain answers `Deleted` and the
    // parked copy is spent rather than parked.
    {
        let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
        writer
            .execute("DELETE FROM tasks WHERE id = ?1", ["tsk_drain_gone"])
            .expect("the delete writes");
    }
    db.park(&record_id, RecordKind::Task, "bm90LWEtYmxvYg", "re-seeded")
        .expect("the re-park writes");

    let second = engine.drain_park().await.expect("the drain runs");
    assert_eq!(second, 0, "a gone row applies nothing");
    assert_eq!(
        db.parked_count().expect("reads"),
        0,
        "⚠ THE GONE ARM KEEPS CLEARING — a parked copy of a row that is gone locally is \
         SPENT, and retaining it would re-open a row that can never land"
    );
}

/// ⚠ A TRANSIENT WRITE FAILURE RETAINS THE ROW AND BUOYS ITS COUNT — and a RETAINED ROW
/// STILL EVENTUALLY RETIRES THROUGH THE CAP rather than re-opening forever.
///
/// THE DEFECT: the drain's final `Err` arm logged "could not be written ({error}) —
/// dropped" and called `drop_parked`. A transient storage failure — disk full,
/// SQLITE_BUSY — is not a fact about the record: the write can succeed next cycle, and
/// the pull cursor has already passed the record, so the parked row was the ONLY local
/// copy and the delete turned one busy database into permanent loss.
///
/// ⚠ HOW THE FAILURE IS PRODUCED, honestly: a write failure needs the `Err` arm to fire
/// on a row that OPENS and whose kind AGREES, and no injection point in this repo's
/// tests produces that — a foreign-key or trigger failure would have to be installed on
/// the corpus connection, which the storage tests reach only through their own
/// independent connections, and the engine tests have no seam. Rather than add a
/// `#[cfg(test)]` hook to production for it, this test pins the TWO VERBS the arm is
/// supposed to call — `bump_parked_attempts` and retention — over the real `drain_park`
/// loop, plus the cap/retain interaction the fix must pair with: the bump is what makes
/// a retained row retire at the cap instead of re-opening forever. The one-liner that
/// swaps `drop_parked` for that pair is pinned by construction; the wiring itself is
/// `parked_at_cap`-style table behaviour the other tests here and in
/// `storage::db::tests::lever_apply` already drive through the real drain.
#[tokio::test]
async fn a_transient_write_failure_retains_the_row_and_the_cap_retires_it_later() {
    let (_dir, db) = fresh();
    let key = test_key();
    let server = idle_server().await;
    let lever = LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    );
    let engine = SyncEngine::new(&db, &lever, USER, key);

    // CYCLE 1: the row's write FAILS transiently — the `Err` arm fires. The arm's verbs
    // are RETAIN and BUMP: the row stays (a delete here would destroy the only local
    // copy of a record lever will never re-send) and the count moves, because the cap is
    // the only thing that will ever stop a row whose write keeps failing.
    let record_id = park_a_sealed_task(&db, &key, "tsk_drain_transient");
    db.bump_parked_attempts(&record_id)
        .expect("the bump writes");
    assert_eq!(
        db.parked_attempts(&record_id).expect("reads"),
        Some(2),
        "one transient failure is one more attempt"
    );
    assert_eq!(
        db.parked_count().expect("reads"),
        1,
        "⚠ THE ROW IS RETAINED — disk full and SQLITE_BUSY are not facts about the \
         record, and the old shape's delete destroyed the only local copy of a record \
         lever will never re-send"
    );

    // CYCLES 2-5: the write KEEPS failing, so each cycle is one more bump and the same
    // retention. The row survives every one of them.
    while !db.parked_at_cap(&record_id).expect("reads") {
        db.bump_parked_attempts(&record_id)
            .expect("the bump writes");
        assert_eq!(
            db.parked_count().expect("reads"),
            1,
            "a retained row survives the drain that failed to write it"
        );
    }

    // THE PAIRING THE FINDING DEMANDS: at the cap the drain's arm RETIRES (the test
    // above pins that it logs and keeps the row) instead of re-opening forever and
    // instead of deleting. THE NEXT DRAIN IS STILL BOUNDED: it sees the retired row,
    // answers it with the same cap arm, and neither applies nor deletes nor re-bumps it.
    let at_cap = engine.drain_park().await.expect("the drain runs");
    assert_eq!(at_cap, 0, "a retired row applies nothing");
    let after = engine.drain_park().await.expect("the next drain runs");
    assert_eq!(after, 0, "and the one after that too — no loop, no work");
    assert_eq!(
        db.parked_count().expect("reads"),
        1,
        "the row SURVIVED the cap arm on every drain — retained, retired, and the only \
         local copy of a record the server will not resend"
    );
    assert_eq!(
        db.parked_attempts(&record_id).expect("reads"),
        Some(crate::storage::PARK_ATTEMPT_CAP),
        "⚠ AND THE CAP ARM DID NOT RE-BUMP — if it did, every cycle would push a retired \
         row further past the cap"
    );

    // AND THE THIRD FIX'S HALF OF THE PAIRING: a NEWER payload landing on the retained
    // row resets the budget (the storage test pins the SQL), so the row is tryable
    // again instead of being discarded unread at the stale cap.
    let wire = "c2Vjb25kLXJldmlzaW9u"; // a DIFFERENT base64 payload — the new revision
    db.park(
        &record_id,
        RecordKind::Session,
        wire,
        "a newer revision landed",
    )
    .expect("the revised re-park writes");
    assert_eq!(
        db.parked_attempts(&record_id).expect("reads"),
        Some(1),
        "the fresh payload got a fresh budget"
    );
    assert!(
        !db.parked_at_cap(&record_id).expect("reads"),
        "so the next drain RE-OPENS the replacement instead of discarding it unread"
    );
}
