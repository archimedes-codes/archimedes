//! THE DIRTY ROW'S JOURNEY — the two halves of one claim, and both are about PERMANENT
//! DATA LOSS rather than about a wrong number.
//!
//! 1. **A DIRTY ROW IS FOUND WHEREVER IT SITS IN ITS TABLE.** `sync_once` reads a row
//!    back by its PRIMARY KEY through the same six read-alls the corpus walk pages on,
//!    and those read-alls are keyset reads: `WHERE <key> > ?1 … ORDER BY <key> ASC
//!    LIMIT ?2`. TWO mistakes compounded, and this file pins both:
//!
//!    * **THE PAGE STARTED AFTER THE ROW.** A caller that passed the row's OWN key as the
//!      read's `after` value asked for the rows that sort AFTER it, and a one-row page
//!      answered with a NEIGHBOUR that a post-filter then rejected — so the row the marker
//!      named could never be found, the row was dropped from the durable queue, and the
//!      local edit was lost.
//!    * **THE KEY WAS READ OFF THE WRONG PART OF THE MARKER.** A marker's subject is not
//!      always the row's key: a `session` marker is `["", id]`, a `stage` marker is
//!      `["", space_path, slug]` and a `task_artifact` marker is `["", task_id, key]`, so
//!      for those three the SUBJECT is the EMPTY STRING and the key is in the COMPONENTS.
//!      Raising the page bound would not have fixed any of them.
//!
//!    Every kind below is pinned, because the defect was silent for four of the six and a
//!    fixture whose row happens to be first in its table hides all of it.
//! 2. **A ROW THAT CANNOT BE SEALED IS NEVER CLEARED.** `lever_dirty` has no re-entry
//!    path but a cycle's push, and lever has no delete verb and no GC — so a marker
//!    cleared for a row that was merely NOT PUSHABLE is an edit that is gone forever,
//!    with no server-side repair either. Only a row whose local row is GONE is spent,
//!    and the two answers are now distinguishable ([`SealOutcome`]).
//!
//! ⚠ THE FIXTURE'S ROWS ARE NOT FIRST IN THEIR TABLES' ORDERING, and that is the whole
//! point: a fixture whose row is first answers `WHERE id > <the empty key>` and hides
//! the defect completely. Each case below measures the table first and refuses to run if
//! the row it is about is not where it has to be.
//!
//! ⚠ NOTHING HERE LOGS OR PRINTS A KEY, A BLOB OR A PASSWORD: the vault key is a random
//! fixture array, and what is asserted about a payload is that it opened under its own
//! AAD.

use rand::Rng as _;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::lever::client::http::LeverClient;
use crate::lever::crypto;
use crate::lever::ids;
use crate::lever::schema::RecordKind;
use crate::lever::sync::dirty_cells::validated_tombstone_parts;
use crate::lever::sync::engine::{SyncCycle, SyncEngine};
// ⚠ THE MARKER'S OWN BUILDERS, reached through `storage`'s re-export rather than through
// `storage::db`, which is a private module — and through the re-export rather than spelled
// per file, because the marker a test writes has to be the marker the writers write.
use crate::storage::Db;
use crate::storage::{
    artifact_record_id, native_message_record_id, session_record_id, stage_record_id,
    task_record_id, LeverMarker,
};
use crate::types::SessionInfo;

const USER: &str = "user-0123456789abcdef";
/// A fixture Space path. NOT a real checkout: `create_task` seeds a default stage set
/// for the Space it is given, so pointing a fixture at a repository would make the corpus
/// a function of whoever ran the test.
const SPACE: &str = "/home/tester/Coding/dirty-row-fixture";

/// A key that is not the all-zero key, so a seal that ignored it would still fail every
/// open. Spelled per file rather than imported, because an inline test module is private
/// to its own file and this one is a sibling subject.
fn test_key() -> [u8; crypto::VAULT_KEY_SIZE] {
    let mut key = [0u8; crypto::VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

/// A client pointed at `server`, carrying a device token shaped like lever's.
fn client(server: &MockServer) -> LeverClient {
    LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    )
}

/// A server that answers BOTH routes: every push with an empty result, every pull with
/// one empty, caught-up page.
async fn sync_server() -> MockServer {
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

/// Every `record_id` in every POST body, in arrival order — the wire as lever sees it.
fn pushed_ids(requests: &[wiremock::Request]) -> Vec<String> {
    requests
        .iter()
        .filter(|request| request.method.as_str() == "POST")
        .flat_map(|request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).expect("json");
            body.as_array()
                .expect("an array")
                .iter()
                .map(|record| record["record_id"].as_str().expect("an id").to_string())
                .collect::<Vec<String>>()
        })
        .collect()
}

/// One Session row, the smallest `SessionInfo` `record_session` accepts.
fn session_info(id: &str) -> SessionInfo {
    SessionInfo {
        session_id: id.to_string(),
        cwd: SPACE.into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    }
}

/// Mark `record` dirty through the ORDINARY producer path — [`LeverMarker`] and
/// `mark_dirty` — rather than by inserting into `lever_dirty` by hand.
fn mark(db: &Db, record: &str, kind: RecordKind) {
    let marker = LeverMarker::of(record, kind);
    db.mark_dirty(&marker)
        .expect("the marker writes, which is the ordinary local-write path");
}

/// Mark a row as a local delete through the same durable queue used by the writers.
fn mark_tombstone(db: &Db, record: &str, kind: RecordKind) {
    let marker = LeverMarker::of(record, kind);
    let mut conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    let tx = conn.transaction().expect("a transaction for the marker");
    Db::mark_tombstone_many_on(&tx, &[marker]).expect("the tombstone marker writes");
    tx.commit().expect("the tombstone marker commits");
}

/// ⚠ A DIRTY TOMBSTONE MUST BE ADDRESSABLE BEFORE IT GOES ON THE WIRE.
///
/// `lever_dirty` is durable local state, so a row can outlive a correct writer or be
/// written by an older build. The push arm must not turn its split parts into a
/// different record id, or send an id lever cannot address. Invalid rows stay in the
/// queue and are counted as failed; a valid tombstone behind them still pushes.
#[tokio::test]
async fn invalid_dirty_tombstones_stay_dirty_without_blocking_valid_tombstones() {
    let server = sync_server().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    drain_queue(&db);

    let wrong_kind = format!("task{d}{d}tsk_wrong_kind", d = ids::RECORD_ID_DELIMITER);
    let wrong_stage_key = format!(
        "stage{d}{d}only-one-component",
        d = ids::RECORD_ID_DELIMITER
    );
    let overlong = format!(
        "stage{d}{d}{}{d}too-long",
        "x".repeat(ids::RECORD_ID_MAX_BYTES),
        d = ids::RECORD_ID_DELIMITER
    );
    assert!(overlong.len() > ids::RECORD_ID_MAX_BYTES);
    for (record, kind) in [
        (wrong_kind.clone(), RecordKind::Stage),
        (wrong_stage_key.clone(), RecordKind::Stage),
        (overlong.clone(), RecordKind::Stage),
    ] {
        mark_tombstone(&db, &record, kind);
    }

    let valid = stage_record_id(SPACE, "valid-tombstone").expect("a valid stage id builds");
    mark_tombstone(&db, &valid, RecordKind::Stage);

    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, test_key());
    let cycle = engine.sync_once().await.expect("the cycle runs");
    let sent = pushed_ids(&server.received_requests().await.expect("requests"));
    assert_eq!(
        sent,
        vec![valid.clone()],
        "only the valid tombstone may be pushed; bad queue rows must not reach the wire"
    );
    assert_eq!(cycle.pushed, 1);
    assert_eq!(cycle.failed, 3);
    assert_eq!(cycle.gone, 0);

    let held = db.take_dirty_entries(10).expect("the queue reads");
    let held_ids: Vec<&str> = held.iter().map(|entry| entry.record_id.as_str()).collect();
    for bad in [&wrong_kind, &wrong_stage_key, &overlong] {
        assert!(
            held_ids.contains(&bad.as_str()),
            "invalid tombstone `{bad}` must remain dirty: {held_ids:?}"
        );
    }
    assert!(
        !held_ids.contains(&valid.as_str()),
        "the valid tombstone is acknowledged after it is sent"
    );
}

/// ⚠ THE CANONICAL ID CHECK IS ALSO A UNIT PIN: a parsed id with the wrong kind or key
/// shape cannot be accepted merely because `split_record_id` returned `Ok`.
#[test]
fn dirty_tombstone_identity_validation_rejects_wrong_kind_and_key_shapes() {
    let valid = stage_record_id(SPACE, "doing").expect("a stage id builds");
    assert!(validated_tombstone_parts(&valid, RecordKind::Stage).is_ok());

    let wrong_kind = format!("task{d}{d}tsk_one", d = ids::RECORD_ID_DELIMITER);
    assert!(validated_tombstone_parts(&wrong_kind, RecordKind::Stage).is_err());

    let missing_component = format!(
        "stage{d}{d}only-one-component",
        d = ids::RECORD_ID_DELIMITER
    );
    assert!(validated_tombstone_parts(&missing_component, RecordKind::Stage).is_err());

    let overlong = format!(
        "stage{d}{d}{}{d}too-long",
        "x".repeat(ids::RECORD_ID_MAX_BYTES),
        d = ids::RECORD_ID_DELIMITER
    );
    assert!(validated_tombstone_parts(&overlong, RecordKind::Stage).is_err());
}

/// ⚠ **THE PREMISE EVERY CASE BELOW RESTS ON: the row it is about is NOT FIRST in its
/// table's ordering.**
///
/// `session`, `message`, `native_message` and `task` are keyed reads over a table with
/// PREDECESSORS, so a caller that used the row's own key as the read's `after` value got a
/// neighbour back and never the row. A fixture with one row per table proves nothing at
/// all — it is the fixture that let the defect ship. So each premise is MEASURED against
/// the same reader the engine reads through, and a fixture that quietly stops having a
/// predecessor reddens HERE rather than making the case below vacuous.
fn fixture(db: &Db) -> FixtureIds {
    // (1) TWO SESSIONS AND THE **SECOND** ONE IS THE DIRTY ONE.
    db.record_session(&session_info("arch_dirty_first"))
        .expect("the first session writes");
    db.record_session(&session_info("arch_dirty_second"))
        .expect("the second session writes");
    let sessions = db
        .sessions_page_for_sync(None, 100)
        .expect("the session read-all pages");
    assert_eq!(
        sessions.len(),
        2,
        "the premise: `sessions` holds BOTH rows, so the dirty one is not first"
    );
    assert_eq!(
        sessions[0].0, "arch_dirty_first",
        "and the first row in the table's own ordering is NOT the one the marker names"
    );

    // (2) TWO MESSAGES UNDER ONE SESSION, and the second is keyed — so its record id's
    // subject is a session id rather than the empty string the `message` marker would
    // otherwise be given.
    //
    // ⚠ THE FIXTURE'S ROWS ARE MARKED DIRTY BY THE PRODUCERS THAT MADE THEM
    // (`record_message` and `record_session` both write a marker), and the test CLEARS the
    // queue before it drives anything: the claim is about the SIX MARKERS THIS TEST NAMES,
    // and a fixture whose rows arrived dirty on their own would leave the cycle pushing
    // rows nobody asserted about — which is how a count stops being a witness.
    db.record_message("arch_dirty_second", "agent-text", Some("k1"), "{}")
        .expect("the first message writes");
    db.record_message(
        "arch_dirty_second",
        "agent-text",
        Some("k2"),
        "{\"text\":\"second\"}",
    )
    .expect("the second message writes");
    let messages = db
        .messages_page_for_sync(0, 100)
        .expect("the message read-all pages");
    assert_eq!(messages.len(), 2, "the premise: `messages` holds both rows");
    assert!(
        messages[1].0 > messages[0].0,
        "and the keyed row the marker names is the LATER of the two"
    );

    // (3) A NATIVE MESSAGE AT SEQ 7 — `native_messages` is the one kind whose `after`
    // value a marker cannot derive, so its predecessor is named by hand.
    db.insert_native_message("arch_dirty_second", 7, "assistant", "{}")
        .expect("the native message writes");

    // (4) TWO CARDS IN ONE SPACE, and the SECOND card is the dirty one. A card's id is a
    // `tsk_<uuid>`, so which of the two sorts first is not knowable in advance — which is
    // exactly why the premise is measured and not assumed.
    let first = db
        .create_task(SPACE, "First card", None, None)
        .expect("the first card writes");
    let second = db
        .create_task(SPACE, "Second card", None, None)
        .expect("the second card writes");
    let tasks = db
        .tasks_page_for_sync("", 100)
        .expect("the task read-all pages");
    assert_eq!(tasks.len(), 2, "the premise: `tasks` holds both cards");
    let (earlier, later) = if tasks[0].0 == first.id {
        (first.id.clone(), second.id.clone())
    } else {
        (second.id.clone(), first.id.clone())
    };

    // (5) AND A STAGE THE CARD'S OWN SEED DOES NOT PROVIDE, whose slug sorts LAST in the
    // fixture's Space — the default set is backlog, research, approved, doing, done, plus
    // an `archive` fixture column, and `triage` is after all of them.
    db.create_stage(SPACE, "triage", "Triage", None)
        .expect("the stage writes");
    let stages = db
        .stages_page_for_sync("", "", 100)
        .expect("the stage read-all pages");
    assert!(
        stages
            .last()
            .is_some_and(|((space, slug), _)| space == SPACE && slug == "triage"),
        "the premise: `triage` sorts AFTER the seeded stage set, so it is not first in its \
         table — the ordering this case drives is {stages:?}"
    );

    FixtureIds {
        session: "arch_dirty_second".to_string(),
        task_earlier: earlier,
        task_later: later,
        task_id: second.id.clone(),
    }
}

/// The fixture's identifiers, as one value rather than a tuple. `session` is kept for
/// the fixture's own premise measurements even though no marker names it any more.
#[derive(Clone)]
struct FixtureIds {
    #[allow(dead_code)]
    session: String,
    task_earlier: String,
    task_later: String,
    task_id: String,
}

/// The THREE BOARD MARKERS, each built by the producer that would have built it, and each
/// naming a row that is NOT FIRST in its own table's ordering — the fixture both cycle
/// cases share.
///
/// Coding sessions (`Session`, `Message`, `NativeMessage`) are NOT marked here: they
/// never enter the corpus, and `sync_once` clears any legacy rows for them without
/// pushing (pinned by `legacy_dirty_rows_are_cleared_without_pushing` below).
fn mark_board_rows_past_the_head_of_their_tables(db: &Db, ids: &FixtureIds) -> Vec<String> {
    let mut wanted: Vec<String> = Vec::with_capacity(3);
    let mut push = |record: String, kind: RecordKind| {
        mark(db, &record, kind);
        wanted.push(record);
    };
    // (1) `task`: subject is the SPACE and the id is a `tsk_<uuid>`, whose position in the
    // table's ordering is not knowable in advance — the measurement in [`fixture`] is what
    // says this one has a predecessor.
    let record = task_record_id(SPACE, &ids.task_later).expect("a task id yields a record id");
    push(record, RecordKind::Task);
    // (2) `task_artifact`: an artifact row on the later card, marked by `(task_id, key)`.
    db.write_artifact(&ids.task_id, "notes", "# Notes")
        .expect("the artifact writes");
    let record =
        artifact_record_id(&ids.task_id, "notes").expect("an artifact id yields a record id");
    push(record, RecordKind::TaskArtifact);
    // (3) `stage`: `triage`, the slug that sorts LAST in this Space.
    let record = stage_record_id(SPACE, "triage").expect("a stage id yields a record id");
    push(record, RecordKind::Stage);

    // ⚠ THE PREMISE, as figures rather than as prose: the row the markers name is past the
    // head of its table's ordering, so a read that started AT the marker's key could not
    // answer it by accident.
    assert!(
        ids.task_later > ids.task_earlier,
        "the `task` premise: the marked card is the LATER of the two in the table's own \
         ordering"
    );
    wanted
}

/// Empty the queue, so a cycle drives the markers a test NAMES and nothing the fixture's
/// own producers left behind.
fn drain_queue(db: &Db) {
    let held = db.take_dirty(1_000).expect("the queue reads");
    let ids: Vec<&str> = held.iter().map(|(record, _)| record.as_str()).collect();
    db.clear_dirty(&ids).expect("the fixture's markers clear");
    assert!(
        db.take_dirty(1_000).expect("the queue reads").is_empty(),
        "the queue is empty, so every row a cycle pushes is a row this test named"
    );
}

/// ⚠ **A DIRTY ROW THAT SITS PAST THE HEAD OF ITS TABLE IS FOUND AND PUSHED — for the
/// three board kinds**, and the witness is THE WIRE rather than the cycle's own count.
///
/// THE COUNT IS NOT THE CLAIM, and this test says so out loud because the count is exactly
/// what let the defect ship: `cycle.pushed` counted rows the engine SEALED OR DROPPED
/// alike, so a cycle that pushed nothing at all still reported a push for every row it had
/// dropped. The ids read off `server.received_requests()` are the only honest witness, and
/// they are compared for EQUALITY against the markers' own ids.
#[tokio::test]
async fn a_dirty_row_that_is_not_first_in_its_table_is_still_found_and_pushed() {
    let server = sync_server().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let fixture_ids = fixture(&db);
    // ⚠ THE FIXTURE'S OWN PRODUCERS ALREADY MARKED THEIR ROWS, so the queue is emptied
    // first and the cycle drives exactly the markers this test names.
    drain_queue(&db);
    let wanted = mark_board_rows_past_the_head_of_their_tables(&db, &fixture_ids);

    let lever = client(&server);
    let key = test_key();
    let engine = SyncEngine::new(&db, &lever, USER, key);
    let cycle: SyncCycle = engine.sync_once().await.expect("the cycle ran");
    let sent = pushed_ids(&server.received_requests().await.expect("requests"));
    assert_eq!(
        sent.len(),
        wanted.len(),
        "⚠ THE WIRE CARRIED EXACTLY THE MARKED BOARD ROWS, no more and no fewer. The \
         cycle's own counts are NOT the witness here: `pushed: {}` counts what the engine \
         decided, and a row it could not find is no longer on the queue, so a count alone \
         cannot say whether anything was SENT. Sent {sent:?} wanted {wanted:?}",
        cycle.pushed
    );
    let mut sent_sorted = sent.clone();
    sent_sorted.sort();
    let mut wanted_sorted = wanted.clone();
    wanted_sorted.sort();
    assert_eq!(
        sent_sorted, wanted_sorted,
        "every marked row went out under its OWN id — a row the read could not find \
         is an edit that never leaves this device, and lever has no other route to it"
    );
    assert_eq!(
        cycle.pushed,
        wanted.len(),
        "`pushed` is the number of records the cycle SENT: {}",
        cycle.pushed
    );
    let queue = db.take_dirty(10).expect("the queue reads");
    assert!(
        queue.is_empty(),
        "the rows were ACKNOWLEDGED, so none goes out twice: {queue:?}"
    );
}

/// ⚠ PRE-INSERTED LEGACY `Session`/`Message`/`NativeMessage` `lever_dirty` ROWS ARE
/// CLEARED WITHOUT PUSHING — they are never sealed, never sent, and the queue drains
/// instead of wedging on rows from an older build.
#[tokio::test]
async fn legacy_dirty_rows_are_cleared_without_pushing() {
    let server = sync_server().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    db.record_session(&session_info("arch_legacy_dirty"))
        .expect("the session writes");
    db.record_message("arch_legacy_dirty", "agent-text", Some("k1"), "{}")
        .expect("the message writes");
    db.insert_native_message("arch_legacy_dirty", 7, "assistant", "{}")
        .expect("the native message writes");

    // PRE-INSERT legacy markers as an older build would have left them.
    let session_id =
        session_record_id("arch_legacy_dirty").expect("a session id yields a record id");
    let message_id = ids::record_id(
        RecordKind::Message,
        &["arch_legacy_dirty", "agent-text", "k1"],
    )
    .expect("the keyed message's id builds");
    let native_id = native_message_record_id("arch_legacy_dirty", 7).expect("a native message id");
    for (record, kind) in [
        (session_id.clone(), RecordKind::Session),
        (message_id.clone(), RecordKind::Message),
        (native_id.clone(), RecordKind::NativeMessage),
    ] {
        mark(&db, &record, kind);
    }
    assert_eq!(
        db.take_dirty(10).expect("the queue reads").len(),
        3,
        "the premise: three legacy rows are on the queue"
    );

    let lever = client(&server);
    let key = test_key();
    let engine = SyncEngine::new(&db, &lever, USER, key);
    let cycle: SyncCycle = engine.sync_once().await.expect("the cycle ran");
    let sent = pushed_ids(&server.received_requests().await.expect("requests"));
    assert!(
        sent.is_empty(),
        "no legacy coding-session row was pushed — the wire carried {sent:?}"
    );
    assert_eq!(cycle.pushed, 0, "nothing was pushed");
    let queue = db.take_dirty(10).expect("the queue reads");
    assert!(
        queue.is_empty(),
        "the legacy rows were CLEARED without pushing, so the queue drains: {queue:?}"
    );
}

/// ⚠ **A ROW WHOSE RECORD ID IS OVER LEVER'S BOUND CANNOT BE SEALED, and a marker that
/// names it STAYS ON THE QUEUE — while a marker whose row is GONE is cleared.**
///
/// THE TWO ARMS ARE ONE CLAIM AND BOTH ARE ABOUT PERMANENT LOSS. `lever_dirty` has no
/// re-entry path but a cycle's push, and lever has no delete verb and no GC — so a marker
/// cleared for a row that was merely NOT PUSHABLE is an edit that is gone forever, with no
/// server-side repair either. Only a marker whose local row is GONE is spent.
///
/// THE UNPUSHABLE ARM IS A PRODUCER STATE THIS TREE REALLY HAS, and the reason is worth
/// reading before this fixture is "simplified": a `space_path` is an ABSOLUTE PATH, so a
/// deep one plus a key is ordinary data against `RECORD_ID_MAX_BYTES`. `lever_row_id`
/// refuses such an id. ⚠ THE WRITERS NO LONGER ANSWER THAT REFUSAL WITH AN ERROR — an
/// over-bound row SAVES and simply is not marked (`syncable_*_record_id` in
/// `db/lever_dirty.rs`, logged as saved-but-unsynced), so a marker for one of these rows
/// can only arrive from a build that DID mark it, which is the state a real queue holds
/// after an upgrade. **THE HOLE THIS CASE PINS IS EXACTLY THAT** — a marker in the queue
/// naming an unsealable row — and the engine's answer for it must be "keep it", not "it
/// is gone". (`LeverMarker::parked` is not that door either: its key is a record id, so
/// two unaddressable rows would UPSERT onto the one empty-keyed row.)
#[tokio::test]
async fn a_row_that_cannot_be_sealed_stays_dirty_and_a_row_that_is_gone_is_cleared() {
    let server = sync_server().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");

    // (1) ⚠ THE UNPUSHABLE MARKER, and the reason is a record id over the bound: a
    // `stage` in a Space whose path is over `RECORD_ID_MAX_BYTES`. The row's cells are
    // readable and the read-all finds it; what cannot be built is the id, and the id IS the
    // AAD's second half — so nothing can seal it. A failure with NOTHING to do with the
    // row's absence, which is the whole distinction this case is about.
    let deep = format!("/{}", "deep".repeat(80));
    db.upsert_space(&deep, true).expect("the deep space writes");
    // ⚠ THE PRODUCER'S OWN ANSWER IS THE PREMISE, measured rather than assumed: the
    // write SUCCEEDS (the row saves — an over-bound id is a push-side fact, not a local
    // failure) and marks NOTHING, so no marker from this writer can name the row and the
    // hand-written one below stands for the upgrade-state queue this case is about.
    db.create_stage(&deep, "triage", "Triage", None)
        .expect("an over-bound stage saves locally — the bound is a push-side fact");
    assert!(
        db.take_dirty(1_000).expect("the queue reads").is_empty(),
        "… and marks nothing: the queue holds no marker this writer could have left"
    );
    // —  TWO COMPONENTS AND AN EMPTY SUBJECT, because a `stage` record id is
    // `stage ␁ <EMPTY subject> ␁ <space_path> ␁ <slug>` (ADR 0147 §2).
    let unpushable = format!("stage{d}{d}{deep}{d}triage", d = ids::RECORD_ID_DELIMITER);
    // —  **AND THE PREMISE IS PROVED BY THE ID'S OWN BUILDER** rather than by a
    // hand-assembled string that might not be the one a marker would carry: `stage_record_id`
    // is the producer `stages.rs`'s marker calls, and it refuses this path.
    assert!(
        stage_record_id(&deep, "triage").is_err(),
        "the producer refuses this Space's stage id, so the row really is unpushable: the path \
         is {} bytes and the bound is {}",
        deep.len(),
        ids::RECORD_ID_MAX_BYTES
    );
    assert!(
        unpushable.len() > ids::RECORD_ID_MAX_BYTES,
        "the fixture's premise: the id really is over lever's {}-byte bound ({} bytes)",
        ids::RECORD_ID_MAX_BYTES,
        unpushable.len()
    );
    // ⚠ AND THE PREMISE THAT MATTERS: the row's cells ARE readable through the read-all the
    // engine reads through, so the failure is a SEAL failure and not an absent row. The page
    // is drained rather than read once, because a 405-byte space path sorts AFTER
    // `/home/...` and the row is therefore at the END of the table's ordering.
    let deep_stages: Vec<String> = {
        let mut after = (String::new(), String::new());
        let mut found = Vec::new();
        loop {
            let page = db
                .stages_page_for_sync(&after.0, &after.1, 10)
                .expect("the stage read-all pages");
            for ((space, slug), _) in &page {
                if space == &deep {
                    found.push(slug.clone());
                }
            }
            let short = page.len() < 10;
            if let Some(((space, slug), _)) = page.last() {
                after = (space.clone(), slug.clone());
            }
            if short {
                break;
            }
        }
        found
    };
    assert!(
        deep_stages.iter().any(|slug| slug == "triage"),
        "the premise: the unpushable row's cells are readable, so its failure is a SEAL \
         failure and not an absent row — the deep Space's stages are {deep_stages:?}"
    );
    mark(&db, &unpushable, RecordKind::Stage);

    // (2) ⚠ THE GONE MARKER: a `stage` whose local row no longer exists. The marker is
    // written by hand, because a delete that clears a marker is the producer this case is
    // about and no writer in this tree does that yet.
    let gone = stage_record_id("/home/tester/Coding/a-space-that-is-not-there", "absent")
        .expect("the gone row's id builds");
    drain_queue(&db);
    mark(&db, &unpushable, RecordKind::Stage);
    mark(&db, &gone, RecordKind::Stage);

    // ⚠ THE PREMISE OF THE RETAINED-HEAD SHAPE, as figures: TWO MORE MARKERS ARE STAMPED
    // AFTER the unpushable one's, so the unpushable marker is the queue's OLDEST
    // `marked_at`. `marked_at` is stamped in the insert's own transaction, so the
    // ordering is not knowable from wall-clock here — it is MEASURED below and the test
    // aborts rather than passing vacuously if the stamps did not separate.
    let room = "/home/tester/Coding/retained-head-fixture";
    for slug in ["b-slug", "c-slug"] {
        db.create_stage(room, slug, slug, None)
            .expect("a filler row writes, and marks itself dirty");
    }
    // ⚠ THE FILLERS' OWN MARKERS ARE DROPPED AND THE THREE MARKED ROWS RE-MARKED, because
    // `create_stage` is a producer and marks its own row — the same hygiene `drain_queue`
    // gives the six-row case above, so the cycle drives exactly the rows this test names
    // and the queue's shape (one retained head, two droppable behind it) is the test's
    // own.
    drain_queue(&db);
    mark(&db, &unpushable, RecordKind::Stage);
    mark(&db, &gone, RecordKind::Stage);
    for slug in ["b-slug", "c-slug"] {
        let record = stage_record_id(room, slug).expect("a filler row's id builds");
        mark(&db, &record, RecordKind::Stage);
    }
    // THE PREMISE, MEASURED: the unpushable marker is the queue's OLDEST row, so a
    // second pass that re-reads the head lands on a RETAINED marker — and a retained
    // head is what starved the cycle before the fix.
    let head = db.take_dirty(1_000).expect("the queue reads");
    assert_eq!(
        head.first().map(|(record, _)| record.as_str()),
        Some(unpushable.as_str()),
        "⚠ THE PREMISE: the unpushable marker must be the queue's OLDEST `marked_at` row, \
         or a re-read of the head would not land on a RETAINED marker and this case would \
         be measuring the wrong shape"
    );

    let lever = client(&server);
    let key = test_key();
    let engine = SyncEngine::new(&db, &lever, USER, key);
    let cycle: SyncCycle = engine.sync_once().await.expect("the cycle ran");

    // ⚠ THE UNPUSHABLE ROW IS STILL ON THE QUEUE. This is the assertion the old code
    // failed: it pushed the id into `landed`, cleared it and counted it as pushed, so the
    // row left the durable queue with no record ever sent and no way back.
    let held = db.take_dirty(1_000).expect("the queue reads");
    let held_ids: Vec<&str> = held.iter().map(|(record, _)| record.as_str()).collect();
    assert!(
        held_ids.iter().any(|held| *held == unpushable),
        "⚠ THE UNPUSHABLE ROW STAYS DIRTY, so its edit is not lost: the queue holds {held_ids:?} and the unpushable marker is {unpushable:?}"
    );
    assert_eq!(
        cycle.pushed, 2,
        "the two FILLER stages were SENT — the unpushable row and the gone row were not, and \
         a row that was never sent is not a push"
    );
    assert_eq!(
        cycle.failed, 1,
        "counted as FAILED and neither as gone nor as pushed, so a row that keeps failing is visible rather than silent"
    );

    // ⚠ THE GONE ROW IS CLEARED, and it is counted DISTINCTLY from both `pushed` and
    // `failed`: its edit is spent, because the row it named no longer exists.
    assert!(
        !held_ids.iter().any(|held| *held == gone),
        "the gone row was acknowledged, so it does not come back every cycle: {held_ids:?}"
    );
    assert_eq!(
        cycle.gone, 1,
        "counted as gone and not as pushed, so a cycle that drops rows shows it"
    );

    // ⚠ AND THE UNPUSHABLE ROW IS RETRIED, which is the other half of "never let a
    // failure clear a row": a second cycle reaches it again rather than having moved on.
    let again: SyncCycle = engine.sync_once().await.expect("the second cycle ran");
    assert_eq!(
        again.pushed, 0,
        "and it is retried, not retired — the fillers already landed"
    );
    assert_eq!(
        again.failed, 1,
        "and counted failed again, so the count is per cycle"
    );
    assert!(
        db.take_dirty(1_000)
            .expect("the queue reads")
            .iter()
            .any(|(record, _)| *record == unpushable),
        "the row is still there on the second cycle too"
    );
    let posts = server.received_requests().await.expect("requests");
    let post_ids = posts
        .iter()
        .filter(|request| request.method.as_str() == "POST")
        .flat_map(|request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).expect("json");
            body.as_array()
                .expect("an array")
                .iter()
                .map(|record| record["record_id"].as_str().expect("an id").to_string())
                .collect::<Vec<String>>()
        })
        .collect::<Vec<String>>();
    assert!(
        !post_ids.iter().any(|id| id == &unpushable),
        "and no request was ever made for a row that could not be sealed — the wire carried \
         {post_ids:?} and the unpushable id is not among it"
    );

    // ⚠ **AND THE CYCLE REACHED THE PULL** — the claim this case adds to the two above.
    // The old second pass asked `take_dirty` for `limit = 0`, which clamps to 1 and
    // re-read the queue's head; the head was this test's unpushable marker, so
    // `dirty.len() == 1` against `limit = 0` never broke the loop and the cycle spent
    // itself re-reading one retained row — a GET count of ZERO, because the pull sits
    // AFTER the loop. One retained head must not be able to starve the pull forever.
    let pulls = server
        .received_requests()
        .await
        .expect("requests")
        .iter()
        .filter(|request| request.method.as_str() == "GET")
        .count();
    assert!(
        pulls > 0,
        "⚠ THE CYCLE MUST REACH THE PULL EVEN WITH A RETAINED QUEUE HEAD: the cycle counted \
         `failed: {}`, the unpushable row is still on the queue, and the server saw {pulls} \
         pull request(s) — a zero here is the old `limit = 0` second pass re-reading the one \
         retained marker it could not drop",
        cycle.failed
    );
}

/// ⚠ **THE `native_message` SEQ-0 HOLE, pinned from the side of the fix rather than
/// from the side of a guess.**
///
/// `native_messages` is the one kind whose read-all cannot be asked for a row whose `seq`
/// is zero: its keyset is `(session_id > ?1) OR (session_id = ?1 AND seq > ?2)`, its marker
/// carries the row's own `seq`, and the predecessor a caller can derive from that is
/// `seq - 1` — at seq 0 that is `-1`, and the session disjunct is what the row has to
/// satisfy to be seen at all. So the answer for this kind is not "compute a predecessor" but
/// "start from the head of the subject and match the row inside the page".
///
/// THE MEASUREMENT IS THE ONE THAT MAKES THAT SPELLING NECESSARY: the seq-0 row is
/// reachable from an empty keyset, it is NOT reachable from its own seq, and a read that
/// starts after it answers empty.
#[test]
fn a_native_message_at_seq_zero_is_reachable_only_from_a_keyset_before_it() {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    db.record_session(&session_info("arch_seq_zero"))
        .expect("the session writes");
    db.insert_native_message("arch_seq_zero", 0, "assistant", "{\"role\":\"assistant\"}")
        .expect("the seq-0 native message writes");

    let found = |after_seq: i64| {
        db.native_messages_page_for_sync("arch_seq_zero", after_seq, 10)
            .expect("the read-all pages")
            .into_iter()
            .filter(|((session, seq), _)| session == "arch_seq_zero" && *seq == 0)
            .count()
    };
    assert_eq!(
        found(-1),
        1,
        "the row is reachable from the keyset `seq > -1`, which is what a seq-0 row's \
         predecessor spells as"
    );
    assert_eq!(
        found(0),
        0,
        "⚠ AND IT IS NOT REACHABLE FROM ITS OWN SEQ, which is the shape the old code \
         built: `seq > 0` excludes the row `seq = 0`, so the page answered with a neighbour \
         and the post-filter rejected it"
    );
    assert!(
        db.native_messages_page_for_sync("arch_seq_zero", 1, 10)
            .expect("the read-all pages")
            .is_empty(),
        "and from seq 1 the table is exhausted — which is what the seq-0 row looks \
         like to a read that starts AFTER it"
    );
}

/// ⚠ **A FULL FIRST PAGE WHOSE HEAD CANNOT BE SEALED MUST NOT SPIN THE CYCLE — the pull
/// still runs, and the cycle ENDS.**
///
/// THE MECHANISM, which needs a FULL page to appear. `take_dirty` clamps its limit into
/// `[1, LEVER_SYNC_PAGE_ROWS]`, so the old second pass — `limit = 0` after a FULL first
/// page — asked for ONE row and got the queue's oldest marker back. With that marker
/// RETAINED (a `SealFailed` row is never added to `landed`), `dirty.len() == 1` against
/// `limit = 0` never broke the loop, and the dirty loop — which contains NO await point
/// except a push it never reaches — spun forever with the pull, which sits AFTER it,
/// never reached. With a SHORT first page the second pass never runs at all, so the
/// fixture below seeds a queue one row PAST `PUSH_DIRTY_PAGE_ROWS` (2,000) and makes the
/// OLDEST row the unsealable one.
///
/// THE WITNESS IS A WATCHDOG, because the defect is an infinite loop with no await point
/// inside it: there is no value to assert on, only the absence of completion. The cycle
/// is handed to a timeout; if it does not finish in time the case fails, and the GET
/// count proves the pull ran when it does.
///
/// ⚠ THE RUNTIME IS THE MULTI-THREAD ONE AND THAT IS LOAD-BEARING: a spin with no await
/// point BLOCKS its worker, so a `current_thread` runtime would never poll the timeout
/// and the case would hang instead of failing. On a multi-thread runtime the timer
/// thread fires and the watchdog's message is the failure.
#[tokio::test]
async fn a_full_page_with_a_retained_head_still_reaches_the_pull() {
    let server = sync_server().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");

    // (1) TWO THOUSAND AND ONE MARKERS. The head names a row that EXISTS but whose id is
    // over lever's bound, so every pass RETAINS it — that retention is the whole point.
    //
    // ⚠ THE ROW IS INSERTED BY HAND and not by `create_stage`, because `create_stage`
    // builds its own marker and refuses a Space whose record id will not build; the
    // state this case drives is a queue row from a build that did mark it, which is the
    // same producer state the case above documents.
    //
    // ⚠ THE FILLERS' IDS ARE MALFORMED ON PURPOSE. The claim under test is the LOOP
    // SHAPE, and a malformed id fails the seal at `split_record_id` without a single
    // corpus read, so 2,000 fillers seal-or-fail in milliseconds rather than driving
    // 2,000 keyset read-alls. A malformed id reads as `RowGone` (its edit is spent), so
    // every filler is CLEARED on the first pass and the queue is left holding exactly
    // the retained head.
    let deep = format!("/{}", "deep".repeat(80));
    let unpushable = format!("stage{d}{d}{deep}{d}triage", d = ids::RECORD_ID_DELIMITER);
    db.upsert_space(&deep, true).expect("the deep space writes");
    {
        let guard = rusqlite::Connection::open(dir.path().join("t.db"))
            .expect("an independent connection to seed the row");
        guard
            .execute(
                "INSERT INTO stages (space_path, slug, label, sort_order, on_enter_skill)
                 VALUES (?1, ?2, ?3, 0, NULL)",
                rusqlite::params![deep, "triage", "Triage"],
            )
            .expect("the unsealable row inserts");
    }
    mark(&db, &unpushable, RecordKind::Stage);
    for index in 0..1_999 {
        // FILLERS USE A SYNCED KIND (`task`) WITH MALFORMED IDS, so they still go
        // through `seal_row_for_push` and fail as `RowGone` (cleared and counted
        // `gone`). Legacy coding-session kinds would be filtered by `is_synced_kind`
        // and cleared silently, which would change the counts this test pins.
        let filler = format!("task{d}{d}filler-{index:04}", d = ids::RECORD_ID_DELIMITER);
        mark(&db, &filler, RecordKind::Task);
    }
    let queued = db.take_dirty(2_000).expect("the queue reads");
    assert_eq!(
        queued.len(),
        2_000,
        "the premise: the queue holds a FULL page plus one — read as ONE page because \
         `take_dirty` clamps its own limit to the page bound, so the 2,001st row is past \
         this read and the loop's own second page is what re-reads the head"
    );

    // (2) THE CYCLE, UNDER A WATCHDOG. The server answers the pull with one empty caught-up
    // page, so a cycle that reaches the pull FINISHES; a cycle that spins in the dirty
    // loop never does.
    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, test_key());
    let cycle = tokio::time::timeout(std::time::Duration::from_secs(15), engine.sync_once())
        .await
        .expect(
            "⚠ THE CYCLE MUST END: a full page whose head is a RETAINED marker spun the dirty \
             loop forever — `take_dirty` clamps the old `limit = 0` second pass to ONE row, \
             the retained head answered it, `1 < 0` never broke the loop, and the pull after \
             the loop was never reached",
        )
        .expect("the cycle ran");

    // (3) THE WITNESS THE OLD SHAPE COULD NEVER PRODUCE: the pull RAN.
    let pulls = server
        .received_requests()
        .await
        .expect("requests")
        .iter()
        .filter(|request| request.method.as_str() == "GET")
        .count();
    assert!(
        pulls > 0,
        "the cycle REACHED THE PULL with a retained head on the queue: {pulls} pull \
         request(s) were made"
    );

    // (4) AND THE HEAD IS STILL THERE — the fix ends the spin, it does not drop the row.
    let held = db.take_dirty(2_000).expect("the queue reads");
    assert_eq!(
        held.len(),
        1,
        "the queue holds the retained head and NOTHING else — every filler was cleared as \
         gone, and the head was kept: {held:?}"
    );
    assert_eq!(
        held[0].0, unpushable,
        "the retained row is the unsealable one"
    );
    assert_eq!(cycle.failed, 1, "counted failed: {cycle:?}");
    assert_eq!(cycle.gone, 1_999, "every filler counted gone: {cycle:?}");
    assert_eq!(cycle.pushed, 0, "and NOTHING was pushed: {cycle:?}");
}
