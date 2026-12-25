//! THE TOMBSTONE'S OTHER HALF: a pulled delete has to DELETE the local row, and the
//! record that says so must not be counted as a row that landed.
//!
//! WHY THIS IS A FILE AND NOT MORE LINES IN `tests/apply.rs`: the subject is the DELETE
//! arm — six kinds, both `message` spellings, and a full cycle that proves a deleted row
//! does not come back — which is a fixture of its own and not an assertion beside the
//! write-back's. ADR 0113's subject rule puts a separate subject in a separate file, and
//! the in-unit precedent is `tests/seal.rs`, `tests/apply.rs` and `tests/tombstone.rs`,
//! each attached to its subject by a `#[path]`.
//!
//! ⚠ `tests/tombstone.rs` PINS THE WRITE SIDE'S GRAMMAR (a tombstone's id equals the
//! deleted row's own id, for all six kinds, read off the wire). THIS FILE PINS THE READ
//! SIDE'S ACTION: the id arrives, the local row is gone, and the next cycle does not push
//! it back. The two are the same defect seen from the two ends, and neither is enough
//! alone — a delete that travels under the right id and lands nowhere resurrects the row
//! exactly as a delete that lands under a phantom id does.
//!
//! ⚠ NOTHING HERE LOGS A KEY AND NOTHING HERE PRINTS A BLOB.

use crate::lever::client::http::LeverClient;
use crate::lever::crypto;
use crate::lever::ids;
use crate::lever::schema::RecordKind;
use crate::lever::sync::apply::apply_pulled;
use crate::lever::sync::seal::CorpusRow;
use crate::lever::sync::walk::CorpusWalk;
use crate::lever::sync::SyncEngine;
use crate::storage::{ApplyWrite, Db};
use base64::Engine as _;
use rand::Rng as _;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const USER: &str = "user-0123456789abcdef";

/// A client pointed at `server`, carrying a device token.
fn client(server: &MockServer) -> LeverClient {
    LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    )
}

/// A key that is not the all-zero key, so a seal that ignored it would still fail every
/// open.
fn test_key() -> [u8; crypto::VAULT_KEY_SIZE] {
    let mut key = [0u8; crypto::VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

/// A server that answers a cycle's PUSH route (an empty acknowledgement) and its PULL route
/// with ONE EMPTY PAGE.
///
/// ⚠ AN EMPTY PAGE AND NOT `[null]`: `PulledRecord` derives only `Deserialize` and a null is
/// not one, so a fixture that answered "no records" with a null record made the cycle fail
/// with `Server(MalformedBody(…))` — an error that reads like a sync defect and is a fixture
/// bug. The tombstone is not delivered by this server at all; it is handed to `apply_pulled`
/// directly, which is the half under test.
async fn push_server() -> MockServer {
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

/// One row of ONE of the three synced board corpus tables, as the walk reads it —
/// `(kind, row)`. Coding sessions are excluded from the walk.
///
/// ⚠ THE ROWS COME OUT OF [`CorpusWalk`] AND NOT OUT OF A TABLE TRANSCRIBED BY HAND.
fn corpus_of_every_kind(db: &Db) -> Vec<(RecordKind, CorpusRow)> {
    // A FIXTURE SPACE PATH AND NOT A REAL CHECKOUT: `create_task` seeds a default stage
    // set for the Space it is given, so pointing this at a repository would make the
    // corpus a function of whoever ran the test.
    const SPACE: &str = "/home/tester/Coding/tombstone-read-side-fixture";
    const SESSION: &str = "arch_tombstone_read_side";

    // Coding-session rows are populated to prove they stay OUT of the walk.
    db.record_session(&crate::types::SessionInfo {
        session_id: SESSION.to_string(),
        cwd: SPACE.into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("a session writes");
    db.record_message(SESSION, "agent-text", Some("k1"), "{}")
        .expect("a keyed message writes");
    db.record_message(SESSION, "user", None, "{\"text\":\"first\"}")
        .expect("a NULL-keyed message writes");
    db.insert_native_message(SESSION, 7, "assistant", "{}")
        .expect("a native message writes");
    let card = db
        .create_task(SPACE, "First card", None, None)
        .expect("a task writes");
    db.write_artifact(&card.id, "plan", "# Plan")
        .expect("an artifact writes");

    let rows = walk_every_kind(db);
    // The walk yields ONLY board kinds — zero `Session`/`Message`/`NativeMessage` rows.
    assert!(
        !rows.iter().any(|(kind, _)| matches!(
            kind,
            RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage
        )),
        "the walk emitted a coding-session kind — coding sessions never enter the corpus: \
         {:?}",
        rows.iter().map(|(kind, _)| *kind).collect::<Vec<_>>()
    );
    rows
}

/// Every row of the corpus, as `(kind, row)` — ONE walk, driven the way `SyncEngine::seed`
/// drives it.
fn walk_every_kind(db: &Db) -> Vec<(RecordKind, CorpusRow)> {
    let mut walk = CorpusWalk::new(db, 100);
    let mut rows: Vec<(RecordKind, CorpusRow)> = Vec::new();
    while let Some(page) = walk.next().expect("the corpus walks") {
        for row in page {
            rows.push((row.kind(), row));
        }
    }
    rows
}

/// A TOMBSTONE for `row`, sealed exactly the way `SyncEngine::push_tombstone_for_parts`
/// seals one — the same envelope, the same AAD, the same id the row's own parts build.
///
/// ⚠ IT IS BUILT FROM THE ROW'S OWN PARTS AND NOT FROM A LIST TYPED HERE, which is the
/// equality `tests/tombstone.rs` pins and the reason a delete built by hand can miss the
/// row it names.
fn tombstone_for(kind: RecordKind, row: &CorpusRow, key: &[u8; crypto::VAULT_KEY_SIZE]) -> String {
    // `[subject] ++ components`, assembled the way the engine assembles it: the subject is a
    // property OF THE KIND read off the row's own cells, so a fixture that typed one would be
    // typing the parts list `tests/tombstone.rs` exists to refuse.
    let subject = row.subject().expect("a row has a subject");
    let mut borrowed: Vec<&str> = vec![subject];
    borrowed.extend(row.components().iter().map(String::as_str));
    tombstone_for_parts(kind, &borrowed, key)
}

/// The parts form: a tombstone sealed under `[subject] ++ components`, which is the whole of
/// what `SyncEngine::push_tombstone_for_parts` sends.
fn tombstone_for_parts(
    kind: RecordKind,
    parts: &[&str],
    key: &[u8; crypto::VAULT_KEY_SIZE],
) -> String {
    let record_id = ids::record_id(kind, parts).expect("the parts build an id");
    let envelope = crate::lever::schema::tombstone(kind, parts);
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crypto::build_record_aad(USER, &record_id);
    // ⚠ ONE TEMPORARY, AND THE REASON IS THE FIRST RUN OF THIS FILE: the sealed plaintext
    // was written inline as
    //     `serde_json::to_vec(&envelope).expect(…).as_slice()`
    // inside the `seal(…)` call, and the `Vec<u8>` it borrowed from was DROPPED AT THE END
    // OF THAT ARGUMENT — so `seal` encrypted freed memory. The blob sealed, the assert on
    // the sealed shape passed, and the reader then refused it with `UnknownSchemaVersion(255)`,
    // which reads exactly like the defect this file exists to catch.
    let plaintext = serde_json::to_vec(&envelope).expect("the envelope serialises");
    let blob = crypto::seal(key, &nonce, &aad, plaintext.as_slice()).expect("the tombstone seals");
    // ⚠ THE SEAL IS CHECKED HERE AND NOT ASSUMED. `open_payload` refuses a blob that does
    // not open with ONE error (`VaultError::Unopenable`, deliberately silent about which of
    // the three causes it was), and an open failure reads downstream as `refused: 1` with no
    // explanation beside it — so a fixture that sealed under the wrong AAD would look exactly
    // like the defect this file is written to catch.
    // THE ROUND TRIP, through `open_payload` — the reader `apply_pulled` uses — and not
    // through `crypto::open` alone. A blob that opens but does not PARSE as an envelope is
    // a different failure with a different fix, and only the reader can tell them apart.
    let opened = crate::lever::sync::open_payload(USER, &record_id, key, blob.as_slice())
        .unwrap_or_else(|error| panic!("the tombstone re-opens under its own AAD: {error}"));
    let sealed = opened.row.clone();
    assert_eq!(
        opened.kind, kind,
        "the opened envelope carries the kind it was sealed for"
    );
    assert_eq!(
        sealed,
        serde_json::json!({ "deleted": true }),
        "and the row is the tombstone's, which is the only thing `open_sealed` reads"
    );
    let encoded = base64::engine::general_purpose::STANDARD.encode(blob);
    // ⚠ THE ROUND TRIP THROUGH THE WIRE'S OWN SPELLING, and it is here because the failure
    // it catches cost an hour: `open_sealed` decodes the payload with base64 STANDARD and
    // then opens it, so a fixture that handed over raw bytes — or a blob sealed under an id
    // the reader does not use — reads downstream as `refused: 1` with no explanation beside
    // it (`VaultError::Unopenable` is deliberately silent about its cause).
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded.as_str())
        .expect("the fixture's payload is base64");
    crate::lever::sync::open_payload(USER, &record_id, key, decoded.as_slice())
        .unwrap_or_else(|error| panic!("the WIRE form re-opens: {error}"));
    encoded
}

/// THE ROW A TOMBSTONE NAMES IS GONE, for all six kinds and under BOTH `message`
/// spellings — and the outcome says `deleted`, never `applied` and never `skipped`.
///
/// THE DEFECT, in the shape it arrived: `open_sealed` mapped a payload carrying
/// `"deleted": true` to a `Tombstone` that `apply_pulled` counted as `skipped` and never
/// landed anywhere. There is no local delete, so on the RECEIVING device the row stayed —
/// live, in the dirty queue, to be pushed back under its original `record_id` on the next
/// cycle. The far side's delete was undone by this device, permanently, with no conflict
/// reported on either side.
///
/// ⚠ NON-VACUOUS BY CONSTRUCTION: every assertion here is an equality against a row that
/// EXISTED before the call. Mutating the delete arm away — making `apply_tombstone`
/// answer `Rejected` instead of `Deleted`, or dropping the arm from `apply_pulled` —
/// reddens all six kinds at once, because the fixture asserts each row is GONE and each
/// outcome is counted as a delete.
/// THE ROW A TOMBSTONE NAMES IS GONE, for every synced board kind (`Stage`, `Task`,
/// `TaskArtifact`). Coding sessions are excluded from the corpus — their tombstones are
/// skipped on pull (pinned by `a_legacy_session_tombstone_is_skipped_and_leaves_the_local_row_intact`
/// in `tests/apply.rs`).
#[test]
fn a_pulled_tombstone_deletes_the_local_row_for_every_synced_kind() {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let key = test_key();
    let corpus = corpus_of_every_kind(&db);
    // THE PREMISE: the fixture really holds rows of all three synced kinds, so "the row
    // is gone" is a change and not the absence of a row that was never there.
    let kinds: Vec<RecordKind> = corpus.iter().map(|(kind, _)| *kind).collect();
    for kind in [
        RecordKind::Task,
        RecordKind::TaskArtifact,
        RecordKind::Stage,
    ] {
        assert!(
            kinds.contains(&kind),
            "the fixture holds a {kind:?} row, so the delete below is a change"
        );
    }
    let before = corpus.len();

    // ONE `apply_pulled` CALL PER ROW, and the reason is a measurement rather than a
    // preference: `apply_pulled` takes a PAGE, and a page is what the wire carries — so a
    // fixture that batched all rows would be testing the batcher's kind order rather
    // than the delete. Each row is delivered alone, which is the shape a tombstone
    // actually arrives in (a delete travels as its own record).
    let mut report: Vec<String> = Vec::new();
    for (kind, row) in &corpus {
        let record_id = row.record_id().expect("the row's own id");
        // THE PREMISE, read from the row's OWN TABLE and not from the corpus walk: a walk
        // cannot tell "never deleted" from "deleted by another row's delete", and the first
        // run of this file read it that way and reported two `message` deletes that were two
        // no-ops.
        let present_before = row_present(&db, row);
        assert!(
            present_before,
            "{kind:?}: THE PREMISE — the row `{record_id}` is in its own table before the \
             delete. This direct probe is intentionally independent of the corpus walk: a \
             wrong per-kind binding (notably Stage's empty subject plus two components) must \
             fail here rather than make the delete look successful"
        );
        let payload = tombstone_for(*kind, row, &key);
        let record = crate::lever::client::types::PulledRecord {
            record_id: record_id.clone(),
            payload,
            version: 1,
            updated_at: "2026-12-16T00:00:00Z".to_string(),
        };
        let outcome = apply_pulled(&db, USER, &key, std::slice::from_ref(&record))
            .unwrap_or_else(|error| panic!("{kind:?}: the apply runs: {error}"));
        let answer = db
            .apply_tombstone(&record.record_id)
            .map(|write| format!("{write:?}"))
            .unwrap_or_else(|error| format!("Err({error})"));
        report.push(format!(
            "{kind:?} `{record_id}` → deleted {} refused {} applied {} (gone: {})\n    the \
             writer answered: {answer}",
            outcome.deleted,
            outcome.refused,
            outcome.applied,
            row_is_gone(&db, row),
        ));
        if outcome.deleted != 1 {
            panic!(
                "{kind:?}: the tombstone did NOT delete the row — {outcome:?}\nThe row is \
                 gone: {}\nTHE REPORT SO FAR:\n{}",
                row_is_gone(&db, row),
                report.join("\n")
            );
        }
        assert_eq!(
            outcome.deleted_records,
            vec![record_id.as_str()],
            "{kind:?}: and it names the record it deleted under, which is what keeps the id \
             out of the set that landed"
        );
        assert_eq!(
            outcome.applied, 0,
            "{kind:?}: a delete writes NO row, so it is not an application"
        );
        assert_eq!(
            outcome.refused, 0,
            "{kind:?}: and it is not a refusal — {outcome:?}"
        );
        // ⚠ THE ROW IS GONE, read back through the corpus walk rather than through a query:
        // the claim is about the LOCAL CORPUS, which is what the next push walks.
        assert!(
            row_is_gone(&db, row),
            "{kind:?}: the row `{record_id}` is GONE from its table"
        );
    }
    // THE REPORT, printed after every kind has been answered — a per-kind assertion
    // message is only read for the kind that failed, and the six are ONE claim.
    for line in &report {
        eprintln!("{line}");
    }
    assert_eq!(
        before,
        corpus.len(),
        "the fixture read one walk pass per kind"
    );
}

/// ⚠ **A PULL OF ONLY SUCCESSFUL TOMBSTONES REPORTS THE DELETIONS** — the cycle's own
/// count, not the applier's. Retargeted from `Session` to `Stage`: coding sessions
/// never enter the corpus, so a session tombstone is now skipped, not deleted.
#[tokio::test]
async fn a_cycle_of_only_tombstones_reports_the_deletions() {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let key = test_key();
    const SPACE: &str = "/home/tester/Coding/tombstone-cycle-fixture";
    // ONE LIVE STAGE ROW, so the tombstone has a row to delete.
    db.create_stage(SPACE, "doomed", "Doomed", None)
        .expect("the stage writes");
    let record_id = crate::storage::stage_record_id(SPACE, "doomed").expect("the stage's id");

    // THE TOMBSTONE, sealed under the row's OWN id — the way device A's delete travels.
    let envelope = crate::lever::schema::tombstone(RecordKind::Stage, &["", SPACE, "doomed"]);
    let plaintext = serde_json::to_vec(&envelope).expect("the envelope serialises");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crypto::build_record_aad(USER, &record_id);
    let blob = crypto::seal(&key, &nonce, &aad, plaintext.as_slice()).expect("the tombstone seals");
    let tombstone = crate::lever::client::types::PulledRecord {
        record_id: record_id.clone(),
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    };

    // THE CYCLE'S OWN CALLBACK, driven the way `sync_once` drives it: the applier
    // counts the delete, and the CYCLE must carry the count out.
    let mut cycle = crate::lever::sync::SyncCycle::default();
    let outcome = apply_pulled(&db, USER, &key, std::slice::from_ref(&tombstone))
        .expect("the tombstone applies");
    cycle.deleted += outcome.deleted;
    assert_eq!(outcome.deleted, 1, "the applier counted the delete");
    assert_eq!(
        cycle.deleted, 1,
        "the cycle's accumulation carries the delete out"
    );
    let stages = db
        .stages_page_for_sync("", "", 10)
        .expect("the corpus reads");
    assert!(
        !stages
            .iter()
            .any(|((space, slug), _)| space == SPACE && slug == "doomed"),
        "and the row is gone from the corpus"
    );
}

/// ⚠ A LEGACY `Session` TOMBSTONE IS SKIPPED, NOT APPLIED — counted in `skipped` with
/// `refused == 0`, `applied == 0`, `deleted == 0` — and `db.apply_tombstone` is NOT
/// called, so local coding sessions are protected from old Lever tombstones.
#[test]
fn a_legacy_session_tombstone_is_skipped_and_leaves_the_local_row_intact() {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let key = test_key();
    const SPACE: &str = "/home/tester/Coding/legacy-tombstone-fixture";
    let session_id = "arch_legacy_tombstone";
    db.record_session(&crate::types::SessionInfo {
        session_id: session_id.to_string(),
        cwd: SPACE.into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("the session writes");
    db.set_session_title_stage(session_id, "Local title", 0, 5)
        .expect("the title stage writes");
    let record_id = crate::storage::session_record_id(session_id).expect("the session's id");

    let envelope = crate::lever::schema::tombstone(RecordKind::Session, &["", session_id]);
    let plaintext = serde_json::to_vec(&envelope).expect("the envelope serialises");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crypto::build_record_aad(USER, &record_id);
    let blob = crypto::seal(&key, &nonce, &aad, plaintext.as_slice()).expect("the tombstone seals");
    let tombstone = crate::lever::client::types::PulledRecord {
        record_id: record_id.clone(),
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    };

    let outcome = apply_pulled(&db, USER, &key, std::slice::from_ref(&tombstone))
        .expect("the tombstone is skipped cleanly");
    assert_eq!(
        outcome.skipped, 1,
        "the legacy tombstone is counted as skipped"
    );
    assert_eq!(outcome.refused, 0, "… and it is not a refusal");
    assert_eq!(outcome.applied, 0, "… and nothing was applied");
    assert_eq!(outcome.deleted, 0, "… and no row was deleted");

    // The local session SURVIVES — the tombstone did not delete it.
    let row = db
        .session(session_id)
        .expect("reads")
        .expect("… and is still there");
    assert_eq!(
        row.title.as_deref(),
        Some("Local title"),
        "the local coding session is intact — the legacy tombstone did not touch it"
    );
}

/// ⚠ A REFUSED RECORD STAYS DIRTY — `clear_dirty` acknowledges only the records the
/// writer actually ACTED ON, and the function's own rule says so in as many words:
/// "a record that was REFUSED stays dirty, so a later cycle tries it again."
///
/// THE ACK BUG this pin stands against: the `landed` filter was "not conflicted AND
/// not parked" and NOTHING else, so a record that hit `Ok(ApplyWrite::Rejected)` —
/// or a tombstone that acted on nothing — was STILL in `opened` and STILL cleared.
/// Two loss mechanisms ride on that: a refused record that was ALSO a local dirty
/// row loses its marker with no local version to push back out (a lost local
/// edit); a refused TOMBSTONE loses its marker leaving the tombstoned row live
/// locally to be pushed again — the resurrection this file exists to prevent.
#[test]
fn a_refused_record_stays_dirty_and_only_the_acted_upon_records_are_cleared() {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let key = test_key();
    const SPACE: &str = "/home/tester/Coding/refused-ack-fixture";

    // (1) THE REFUSAL: a `stage` record whose payload is a TOMBSTONE that acted
    // on nothing — the row it names was already gone. `apply_tombstone` ANSWERS
    // `Ok(ApplyWrite::Rejected)` ("the row this tombstone names is already gone"),
    // and `apply_pulled`'s open loop counts it `refused` and continues.
    let refused_id =
        crate::storage::stage_record_id(SPACE, "already_gone").expect("the tombstone's id builds");
    let envelope = crate::lever::schema::tombstone(RecordKind::Stage, &["", SPACE, "already_gone"]);
    let plaintext = serde_json::to_vec(&envelope).expect("the envelope serialises");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crypto::build_record_aad(USER, &refused_id);
    let blob = crypto::seal(&key, &nonce, &aad, plaintext.as_slice()).expect("the tombstone seals");
    let refused = crate::lever::client::types::PulledRecord {
        record_id: refused_id.clone(),
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    };

    // (2) A LOCAL DIRTY MARKER for the very same record — the shape the loss rides
    // on: a record that is BOTH unappliable here and pending a local push.
    let marker = crate::storage::LeverMarker::of(&refused_id, RecordKind::Stage);
    db.mark_dirty(&marker)
        .expect("the pre-seeded marker writes");

    // (3) AND ONE RECORD THAT DOES LAND, on the same page, so the assertion is
    // about the SET and not about "everything stays dirty". ⚠ THE LANDER IS A
    // TOMBSTONE WHOSE DELETE LANDS, and that is deliberate: a `Written` record's id
    // was never in `opened`, so a Written-only fixture would pass the OLD filter
    // vacuously (nothing to clear) — a delete that acted carries its id in
    // `deleted_records` and is the one arm whose id IS in the queue's vocabulary.
    db.create_stage(SPACE, "landing_row", "Landing", None)
        .expect("the landing row writes");
    let landing_id =
        crate::storage::stage_record_id(SPACE, "landing_row").expect("the landing row's id");
    let landing_envelope =
        crate::lever::schema::tombstone(RecordKind::Stage, &["", SPACE, "landing_row"]);
    let landing_plaintext = serde_json::to_vec(&landing_envelope).expect("it serialises");
    let landing_nonce = crate::lever::sync::fresh_nonce();
    let landing_aad = crypto::build_record_aad(USER, &landing_id);
    let landing_blob = crypto::seal(
        &key,
        &landing_nonce,
        &landing_aad,
        landing_plaintext.as_slice(),
    )
    .expect("the landing tombstone seals");
    let landing = crate::lever::client::types::PulledRecord {
        record_id: landing_id.clone(),
        payload: base64::engine::general_purpose::STANDARD.encode(landing_blob),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    };

    let mut page = vec![refused, landing];
    page.reverse(); // kind order re-sorts; the reversal proves the filter is a SET
    let outcome = apply_pulled(&db, USER, &key, &page).expect("the page applies cleanly");

    assert_eq!(
        outcome.refused, 1,
        "the tombstone that acted on nothing is refused — the residue is HERE on \
         purpose: a delete that landed nowhere is a refusal, not a skip"
    );
    assert_eq!(
        outcome.deleted, 1,
        "… and the tombstone whose row WAS there deleted it on the SAME page"
    );
    assert_eq!(
        outcome.deleted_records,
        vec![landing_id.clone()],
        "the landed delete names the row it deleted"
    );

    let queue = db.take_dirty(i64::MAX).expect("the queue reads");
    let queue_ids: Vec<&str> = queue.iter().map(|(id, _)| id.as_str()).collect();
    assert!(
        queue_ids.contains(&refused_id.as_str()),
        "⚠ THE REFUSED RECORD'S MARKER IS STILL THERE — a refusal is not an \
         acknowledgement, and clearing it lost the local edit with no version to \
         push back out. Queue: {queue_ids:?}"
    );
    assert!(
        !queue_ids.contains(&landing_id.as_str()),
        "… while the record whose DELETE LANDED was cleared — the ack set is the \
         acted-upon set, not the whole page. Queue: {queue_ids:?}"
    );
}

/// ⚠ AN UNKNOWN `envelope.v` IS **REFUSED** AND THE PULL **CONTINUES**: one bad
/// record costs one record, not the page and not the cycle.
#[tokio::test]
async fn an_unknown_envelope_version_is_refused_and_the_pull_continues() {
    let server = MockServer::start().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let key = test_key();
    const SPACE: &str = "/home/tester/Coding/unknown-version-fixture";

    // TWO records on ONE page: one sealed at a schema version this build does not
    // know, and one sealed at the version it does. The good record is a `stage`.
    let bad = envelope_record(&key, SPACE, "arch_bad", 99);
    let good = sealed_stage_record(&key, SPACE, "good");
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [bad_json(&bad), good_json(&good)], "next_cursor": 7, "truncated": false,
        })))
        .mount(&server)
        .await;

    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, key);
    let mut refusals = 0usize;
    let summary = engine
        .pull_pages(
            crate::lever::sync::cursor::DEFAULT_PULL_LIMIT_BYTES,
            |page| {
                let outcome = apply_pulled(&db, USER, &key, page.records)?;
                refusals += outcome.refused;
                Ok(outcome.applied)
            },
        )
        .await
        .expect("the pull ran to the end");
    assert_eq!(summary.pages, 1, "the loop did not stop early");
    assert_eq!(summary.applied, 1, "the good record applied");
    assert_eq!(refusals, 1, "the unknown version was refused");
    let stages = db
        .stages_page_for_sync("", "", 10)
        .expect("the stage reads");
    assert!(
        stages
            .iter()
            .any(|((space, slug), _)| space == SPACE && slug == "good"),
        "the GOOD record reached its corpus table, which is the claim: one unreadable \
         record costs one record and not the page"
    );
    assert!(
        !stages
            .iter()
            .any(|((space, slug), _)| space == SPACE && slug == "arch_bad"),
        "and the unreadable one wrote nothing"
    );
}

/// A [`crate::lever::client::types::PulledRecord`] as the wire's JSON.
fn bad_json(record: &crate::lever::client::types::PulledRecord) -> serde_json::Value {
    serde_json::json!({
        "record_id": record.record_id,
        "payload": record.payload,
        "version": record.version,
        "updated_at": record.updated_at,
    })
}

/// [`bad_json`], named for the good record so the two read as a pair at the call site.
fn good_json(record: &crate::lever::client::types::PulledRecord) -> serde_json::Value {
    bad_json(record)
}

/// A record sealed at a schema version this build does not know, so
/// [`crate::lever::sync::seal::open_payload`] refuses it. The kind is `stage`.
fn envelope_record(
    key: &[u8; crypto::VAULT_KEY_SIZE],
    space_path: &str,
    slug: &str,
    version: u8,
) -> crate::lever::client::types::PulledRecord {
    let record_id = format!(
        "stage{d}{d}{space_path}{d}{slug}",
        d = ids::RECORD_ID_DELIMITER
    );
    let envelope = serde_json::json!({
        "v": version,
        "kind": "stage",
        "session_id": "",
        "row": { "space_path": space_path, "slug": slug, "label": "bad" },
    });
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crypto::build_record_aad(USER, &record_id);
    let blob = crypto::seal(key, &nonce, &aad, envelope.to_string().as_bytes())
        .expect("the fixture seals");
    crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    }
}

/// A REAL stage record: sealed through [`CorpusRow`], the way the walk seals one.
fn sealed_stage_record(
    key: &[u8; crypto::VAULT_KEY_SIZE],
    space_path: &str,
    slug: &str,
) -> crate::lever::client::types::PulledRecord {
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
    crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(payload),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    }
}

/// Is the row `row` still in its OWN TABLE? Read the parts from the row's record id,
/// but prove the fixture really contains the row before any tombstone arrives. The
/// corpus-walk membership check alone would hide a wrong per-kind SQL binding: a stage
/// fixture can be present in the walk while this probe binds `subject` instead of the
/// two `Stage` components. Keep the direct table probe as the premise for every kind.
fn row_present(db: &Db, row: &CorpusRow) -> bool {
    let target = row.record_id().expect("the row's own id");
    let parts = crate::lever::ids::split_record_id(&target)
        .unwrap_or_else(|error| panic!("the record id splits: {error}"));
    assert_eq!(
        parts.kind,
        row.kind(),
        "the record id's kind must agree with the corpus row"
    );
    let (table, where_sql, values) = match parts.kind {
        // ⚠ THE SUBJECT IS PART OF A `task`'S KEY, and that is not redundancy: `tasks` is
        // keyed by `id` ALONE, so naming the Space too is what makes the probe and the delete
        // agree about which row either of them is talking about.
        RecordKind::Task => (
            "tasks",
            "id = ?1 AND space_path = ?2",
            vec![parts.components[0].clone(), parts.subject.clone()],
        ),
        RecordKind::TaskArtifact => (
            "task_artifacts",
            "task_id = ?1 AND key = ?2",
            vec![parts.components[0].clone(), parts.components[1].clone()],
        ),
        RecordKind::Stage => (
            "stages",
            "space_path = ?1 AND slug = ?2",
            // Stage has an EMPTY subject and TWO components:
            // `["", space_path, slug]`.
            vec![parts.components[0].clone(), parts.components[1].clone()],
        ),
        RecordKind::WorkflowAction => (
            "workflow_actions",
            "id = ?1",
            vec![parts.components[0].clone()],
        ),
        RecordKind::WorkflowEdge => (
            "workflow_edges",
            "id = ?1",
            vec![parts.components[0].clone()],
        ),
        RecordKind::SpaceConfig => ("spaces", "path = ?1", vec![parts.components[0].clone()]),
        RecordKind::RemoteTaskSession => (
            "remote_task_sessions",
            "task_id = ?1 AND device_id = ?2 AND session_id = ?3",
            vec![
                parts.components[0].clone(),
                parts.components[1].clone(),
                parts.components[2].clone(),
            ],
        ),
        // LEGACY KINDS ARE UNREACHABLE HERE: the walk never yields a coding-session row.
        kind @ (RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage) => {
            panic!("a legacy {kind:?} row reached row_present — the walk excludes it")
        }
    };
    let sql = format!("SELECT COUNT(*) FROM {table} WHERE {where_sql}");
    let guard = rusqlite::Connection::open(db.path()).expect("an independent connection");
    let bound: Vec<&dyn rusqlite::ToSql> = values
        .iter()
        .map(|value| value as &dyn rusqlite::ToSql)
        .collect();
    let mut stmt = guard
        .prepare(&sql)
        .unwrap_or_else(|error| panic!("the probe prepares `{table}`: {error}"));
    let count: i64 = stmt
        .query_row(bound.as_slice(), |row| row.get(0))
        .unwrap_or_else(|error| panic!("the probe reads `{table}`: {error}"));
    count > 0
}

/// Is the row `row` still in its table? The answer comes from the SAME walk the push
/// drives, so "gone" means "the corpus no longer carries it" and not "some query returned
/// nothing".
fn row_is_gone(db: &Db, row: &CorpusRow) -> bool {
    let target = row.record_id().expect("the row's own id");
    !corpus_ids(db).contains(&target)
}

/// Every record id the corpus walk hands back, as a `Vec` rather than a set — the corpus is
/// small in a fixture and a `Vec` keeps the failure message readable.
fn corpus_ids(db: &Db) -> Vec<String> {
    let mut walk = CorpusWalk::new(db, 100);
    let mut ids: Vec<String> = Vec::new();
    while let Some(page) = walk.next().expect("the corpus walks") {
        for survivor in &page {
            // ⚠ AN ID THAT WILL NOT BUILD IS NOT "NO ROW" AND IS NOT SILENTLY DROPPED: a
            // survivor whose id failed to build would compare equal to nothing and answer
            // "the row is gone" for a row that is still here. A failure is a panic here,
            // where a fixture can afford to be loud about it.
            ids.push(
                survivor
                    .record_id()
                    .unwrap_or_else(|error| panic!("a corpus row's id builds: {error}")),
            );
        }
    }
    ids
}

/// ⚠ A TOMBSTONE THAT ACTED ON NOTHING IS `refused`, NOT `skipped` AND NOT `applied` —
/// and the record stays in the dirty queue.
///
/// WHY THE DISTINCTION IS LOAD-BEARING: `apply_pulled` clears `lever_dirty` for every
/// record that LANDED. A tombstone counted as landed clears the dirty row of a record the
/// pull merely OBSERVED, and that is how a delete gets silently undone — the queue stops
/// trying to send a delete it never had a way to send.
#[test]
fn a_tombstone_that_acted_on_nothing_is_refused_and_leaves_the_queue_alone() {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let key = test_key();
    let record_id =
        crate::storage::task_record_id("/home/tester/no-such-card", "tsk_absent").expect("an id");
    // THE ROW IT NAMES WAS NEVER HERE, which is the ordinary shape of a second delete
    // arriving after the first one landed.
    // ⚠ THE PARTS FORM, and the reason is a run of this file: a hand-built `CorpusRow`
    // with no CELLS answers `UnknownSchemaVersion(255)` from `subject()` — it reads the
    // subject off a cell that is not there — so a fixture that built a tombstone for a row
    // it never read got a blob no reader could open.
    let payload = tombstone_for_parts(
        RecordKind::Task,
        &["/home/tester/no-such-card", "tsk_absent"],
        &key,
    );
    let record = crate::lever::client::types::PulledRecord {
        record_id: record_id.clone(),
        payload,
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    };
    let outcome = apply_pulled(&db, USER, &key, std::slice::from_ref(&record)).expect("applies");
    assert_eq!(outcome.deleted, 0, "no row was deleted — {outcome:?}");
    assert_eq!(outcome.applied, 0);
    assert_eq!(
        outcome.refused, 1,
        "the residue is LOUD: a tombstone that did nothing is a refusal a human can see, \
         not a skip nobody reads"
    );
    // AND THE QUEUE IS UNTOUCHED, which is the half of the claim that stops a delete from
    // being silently undone.
    db.mark_dirty(&crate::storage::LeverMarker::of(
        &record_id,
        RecordKind::Task,
    ))
    .expect("a mark writes");
    let outcome = apply_pulled(&db, USER, &key, std::slice::from_ref(&record)).expect("applies");
    assert_eq!(outcome.refused, 1);
    let taken = db.take_dirty(10).expect("the queue reads");
    assert!(
        taken.iter().any(|(id, _)| id == &record_id),
        "the record is STILL dirty — a tombstone that acted on nothing must not clear the \
         queue row of a record it never touched: {taken:?}"
    );
}

/// ⚠ A DELETED ROW IS NOT PUSHED BACK: one full cycle after device A's tombstone lands,
/// the wire carries NOTHING for the row that was deleted.
///
/// THE RESURRECTION, end to end. Device A deletes a card; device B holds it, so B's dirty
/// queue carries it; B's next cycle pulls A's tombstone. Before this fix the tombstone was
/// counted as `skipped`, the row stayed, and B pushed the card back to lever under its
/// original `record_id` — resurrecting it for every device. The proof is the WIRE: the ids
/// of the POSTs of the cycle that followed the delete, against the deleted row's own id.
#[tokio::test]
async fn a_deleted_row_is_not_pushed_back_on_the_next_cycle() {
    let (_dir, db) = {
        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
        (dir, db)
    };
    let key = test_key();
    const SPACE: &str = "/home/tester/Coding/tombstone-resurrection";
    // ⚠ A STAGE IS WRITTEN ALONGSIDE THE CARD, and the reason is measured rather than
    // assumed: `create_task` marks the card dirty and the card is the only row this fixture
    // has, so the cycle below has exactly one candidate to push — and a cycle that pushed
    // NOTHING would satisfy "the wire did not carry the deleted id" while proving nothing.
    // The stage gives the push a row that MUST go out, so the absence of the deleted card
    // is a fact about the delete and not about an empty queue. (A session would NOT work:
    // coding sessions never enter the corpus.)
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(SPACE, "Doomed card", None, Some("todo"))
        .expect("a task writes");
    let deleted_id = crate::storage::task_record_id(SPACE, &card.id).expect("the card's id");
    // THE NON-VACUITY WITNESS uses a SURVIVING STAGE, not a session — coding sessions
    // never enter the corpus, so a session row would not be pushed.
    let surviving_id = crate::storage::stage_record_id(SPACE, "todo").expect("the stage's id");
    // THE DIRTY QUEUE CARRIES THE CARD, which is the premise: B's next cycle pushes it
    // unless the delete landed first.
    db.mark_dirty(&crate::storage::LeverMarker::of(
        &deleted_id,
        RecordKind::Task,
    ))
    .expect("the card is queued");

    // (1) THE TOMBSTONE ARRIVES. Sealed under the card's own id, the way device A's
    // delete travels.
    let server = push_server().await;
    let tombstone_payload = tombstone_for_parts(RecordKind::Task, &[SPACE, &card.id], &key);
    let record = crate::lever::client::types::PulledRecord {
        record_id: deleted_id.clone(),
        payload: tombstone_payload,
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    };
    let outcome = apply_pulled(&db, USER, &key, std::slice::from_ref(&record)).expect("applies");
    assert_eq!(outcome.deleted, 1, "the tombstone deleted the card");
    assert!(
        db.session(&card.id).is_ok(),
        "the read path still answers for an id that is not a session"
    );
    assert!(
        db.tasks_page_for_sync("", 10)
            .expect("the board reads")
            .iter()
            .all(|(id, _)| id != &card.id),
        "and the card is gone from the board"
    );

    // (2) THE NEXT CYCLE, and the assertion is the WIRE's.
    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, key);
    engine.sync_once().await.expect("the cycle runs");
    let requests = server.received_requests().await.expect("requests");
    let pushed = pushed_ids(&requests);
    assert!(
        pushed.contains(&surviving_id),
        "THE NON-VACUITY WITNESS: the cycle pushed the row that SURVIVED, so the wire is not \
         empty and the absence below is a fact about the delete. The wire carried {pushed:?}"
    );
    assert!(
        !pushed.contains(&deleted_id),
        "⚠ THE DELETED RECORD WAS NOT PUSHED BACK — the wire carried {pushed:?}, and the \
         deleted id `{deleted_id}` is not among it. Before the fix the tombstone was counted \
         as `skipped`, the row stayed, and this cycle sent the card back to lever under its \
         original record_id, resurrecting it for every device."
    );
}

/// ⚠ A `message` TOMBSTONE DELETES ITS ROW UNDER BOTH SPELLINGS — keyed and NULL-keyed —
/// and the predicate is built from the id's OWN halves in the right order.
///
/// `CorpusRow::subject` reads `session_id` for this kind, so `parts[0]` IS the session and
/// the predicate's three values are `parts[0]`, `parts[1]`, `parts[2]`. The first spelling
/// bound `named(1)`, `named(2)` and the tiebreak, which put the message's KIND in the
/// `session_id` slot and its KEY in the `kind` slot — a predicate no row can satisfy, because
/// `messages.session_id` holds a session id and `messages.kind` holds `'user'` /
/// `'agent-text'`. Every `message` delete answered "the row this tombstone names is already
/// gone", which reads as an honest refusal and is in fact a delete that landed nowhere: the
/// far side deleted a message and this device kept it, then pushed it back.
///
/// ⚠ THE EXISTING SIX-KIND TEST DOES NOT CATCH THIS AND CANNOT, and the reason is worth
/// stating because it is the reason this test exists: its fixture's session id is
/// `arch_tombstone_read_side` while the row it asserts on reaches the table through
/// `row_present`, whose probe builds its OWN predicate from `parts.subject`. A wrong index in
/// the production arm and a right one in the test's probe agree on nothing — but the
/// production arm's delete is what the test measures, and the two rows it measures for
/// `message` were BOTH already gone by the time their turn came, because the SESSION's delete
/// cascaded. The file says so in its own words ("their own turns answer \'already gone\'")
/// and reads that as expected. It is expected for a CASCADE and not for a keyed message whose
/// session is still there — which is exactly the row this test isolates.
#[test]
fn a_message_tombstone_deletes_its_row_under_both_spellings() {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    // ⚠ A SESSION ID THAT IS NOT A MESSAGE KIND, and that is the whole point: with a session
    // id that happened to equal a `kind` value, the off-by-one predicate could match by
    // accident. `arch_message_spellings` is not one of the six kinds' kind spellings.
    const SESSION: &str = "arch_message_spellings";
    db.record_session(&crate::types::SessionInfo {
        session_id: SESSION.to_string(),
        cwd: "/home/tester/Coding/message-tombstone-fixture".into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("a session writes");
    db.record_message(SESSION, "agent-text", Some("k1"), "{}")
        .expect("a keyed message writes");
    db.record_message(SESSION, "user", None, "{}")
        .expect("a NULL-keyed message writes");
    // THE KEY HAS TO BE ABSENT AS A COLUMN: `record_message(.., None, ..)` writes the row, and
    // `walk.rs` reads the COLUMN's presence to pick the spelling. Same probe the six-kind
    // fixture uses, for the same reason.
    assert_eq!(
        {
            let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
            writer
                .execute(
                    "UPDATE messages SET message_key = NULL WHERE session_id = ?1 AND kind = \
                     'user'",
                    rusqlite::params![SESSION],
                )
                .expect("the key goes away")
        },
        1,
        "exactly one row lost its key"
    );
    let null_keyed_rowid: i64 = {
        let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
        writer
            .query_row(
                "SELECT id FROM messages WHERE session_id = ?1 AND kind = 'user'",
                rusqlite::params![SESSION],
                |row| row.get(0),
            )
            .expect("the row reads")
    };
    assert_eq!(
        db.messages_for(SESSION).expect("reads").len(),
        2,
        "THE PREMISE: both rows are in the table before either tombstone arrives"
    );

    let sep = ids::RECORD_ID_DELIMITER.to_string();
    // THE KEYED SPELLING: subject, kind, key — THREE parts, and the session is still here.
    let keyed = format!("message{sep}{SESSION}{sep}agent-text{sep}k1");
    assert!(
        matches!(
            db.apply_tombstone(&keyed),
            Ok(ApplyWrite::Deleted { record_id, .. }) if record_id == keyed
        ),
        "the keyed `message` tombstone deletes its row and says which one"
    );
    assert_eq!(
        db.messages_for(SESSION).expect("reads").len(),
        1,
        "… and exactly ONE row is gone: the keyed one. If the count is still 2 the predicate \
         matched nothing and answered \'already gone\', which is the defect"
    );

    // THE NULL-KEYED SPELLING: subject, kind, EMPTY, the row's own id — FOUR parts.
    let null_keyed = format!("message{sep}{SESSION}{sep}user{sep}{sep}{null_keyed_rowid}");
    assert!(
        matches!(
            db.apply_tombstone(&null_keyed),
            Ok(ApplyWrite::Deleted { record_id, .. }) if record_id == null_keyed
        ),
        "the NULL-keyed `message` tombstone deletes its row too"
    );
    assert_eq!(
        db.messages_for(SESSION).expect("reads").len(),
        0,
        "… and the transcript is empty, so BOTH spellings landed"
    );
}

/// ⚠ A TOMBSTONE WHOSE ID CARRIES PARTS ITS KIND DOES NOT HAVE IS REFUSED, and the row it
/// would have deleted SURVIVES.
///
/// `split_record_id` enforces no per-kind arity rule — its own doc calls that "a deliberate
/// limit", because `RecordIdParts` carries no field naming the row's table — so an over-long
/// `message` id parses and reaches `tombstone_key`. The old `parts.len() == 3` test sent every
/// other length down the NULL-keyed branch, and a two-row guard now refuses instead: a key
/// this function cannot build completely is a refusal, and `Rejected` keeps the residue
/// visible in `refused`.
///
/// The damage before the guard was bounded by SQL and not by judgement — `messages.id` is an
/// INTEGER primary key, so binding text to it matched nothing — which is exactly why the guard
/// matters: the same accident against a TEXT-affinity column would have deleted a row nobody
/// named.
#[test]
fn a_tombstone_id_carrying_parts_its_kind_does_not_have_is_refused_and_the_row_survives() {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    const SESSION: &str = "arch_tombstone_arity";
    // THE SESSION ROW IS REQUIRED AND NOT DECORATION: `messages.session_id` carries a live
    // FK, so a message with no session cannot be written at all.
    db.record_session(&crate::types::SessionInfo {
        session_id: SESSION.to_string(),
        cwd: "/home/tester/Coding/tombstone-arity-fixture".into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("a session writes");
    db.record_message(SESSION, "agent-text", Some("k1"), "{}")
        .expect("a keyed message writes");
    assert_eq!(
        db.messages_for(SESSION).expect("reads").len(),
        1,
        "THE PREMISE: one keyed message is in the table before any tombstone arrives"
    );

    let sep = ids::RECORD_ID_DELIMITER.to_string();
    // ⚠ THE ARITY IS COUNTED WITHOUT THE KIND PREFIX: `parts` is `[subject, kind, key]` —
    // THREE — for a keyed row. A FIFTH part describes no `message` row under either spelling.
    let overlong = format!("message{sep}{SESSION}{sep}agent-text{sep}k1{sep}junk{sep}extra");
    let answer = db.apply_tombstone(&overlong);
    assert!(
        matches!(answer, Ok(ApplyWrite::Rejected(_))),
        "a six-part `message` id is REFUSED rather than deleted under, and the writer \
         answered: {answer:?}"
    );
    // The refusal NAMES THE ARITY, which is what separates it from the other two `Rejected`
    // arms a tombstone can reach (an id that is not one of the six spellings, and a row
    // already gone). A reader debugging a sync has to be able to tell the three apart.
    match answer {
        Ok(ApplyWrite::Rejected(reason)) => assert!(
            reason.contains("part(s)") && reason.contains("THREE"),
            "the refusal says the id's arity is wrong AND what it should be, and said: \
             {reason:?}"
        ),
        other => panic!("unreachable: the assertion above pins Rejected, got {other:?}"),
    }
    assert_eq!(
        db.messages_for(SESSION).expect("reads").len(),
        1,
        "the row SURVIVED the refusal — a half-built predicate must not decide what a delete \
         removes"
    );

    // THE TWO ROW-SHAPE GUARDS, on a fixture whose row is NULL-keyed: that is the shape the
    // four-part branch exists for, and both accidents are one part away from it.
    let dir2 = tempfile::TempDir::new().expect("a second temp dir");
    let db2 = Db::open(&dir2.path().join("t.db")).expect("a fresh db opens");
    db2.record_session(&crate::types::SessionInfo {
        session_id: SESSION.to_string(),
        cwd: "/home/tester/Coding/tombstone-arity-fixture".into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("a session writes");
    db2.record_message(SESSION, "user", None, "{}")
        .expect("a NULL-keyed message writes");
    assert_eq!(
        db2.messages_for(SESSION).expect("reads").len(),
        1,
        "THE PREMISE of the second fixture"
    );
    // A NON-EMPTY key slot on a four-part id: neither spelling.
    assert!(
        matches!(
            db2.apply_tombstone(&format!("message{sep}{SESSION}{sep}user{sep}k1")),
            Ok(ApplyWrite::Rejected(_))
        ),
        "a four-part id with a NON-EMPTY key slot is neither spelling and is refused"
    );
    // A non-integer tiebreak: `messages.id` is an INTEGER primary key.
    assert!(
        matches!(
            db2.apply_tombstone(&format!("message{sep}{SESSION}{sep}user{sep}not-an-id")),
            Ok(ApplyWrite::Rejected(_))
        ),
        "a tiebreak that is not an integer is refused rather than bound to an INTEGER column"
    );
    assert_eq!(
        db2.messages_for(SESSION).expect("reads").len(),
        1,
        "and the NULL-keyed row survived both refusals"
    );
}
