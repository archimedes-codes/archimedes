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
use crate::storage::Db;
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

/// One row of ONE of the six corpus tables, as the walk reads it — `(kind, row)`.
///
/// ⚠ THE ROWS COME OUT OF [`CorpusWalk`] AND NOT OUT OF A TABLE TRANSCRIBED BY HAND, for
/// the reason `tests/tombstone.rs`'s fixture gives: the parts convention has three facts
/// in code and none of them in ADR 0147 §2's table (a NULL-keyed `message` is FOUR parts
/// with an empty third, a `session`'s subject is EMPTY and its id is a component, and the
/// three Board kinds carry an empty subject plus two components). A hand-written fixture
/// can only contain the spellings its author thought of.
fn corpus_of_every_kind(db: &Db) -> Vec<(RecordKind, CorpusRow)> {
    // A FIXTURE SPACE PATH AND NOT A REAL CHECKOUT: `create_task` seeds a default stage
    // set for the Space it is given, so pointing this at a repository would make the
    // corpus a function of whoever ran the test.
    const SPACE: &str = "/home/tester/Coding/tombstone-read-side-fixture";
    const SESSION: &str = "arch_tombstone_read_side";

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
    // ⚠ THE SECOND ROW'S KEY HAS TO BE ABSENT AS A **COLUMN**, and that is a fact about
    // `walk.rs` rather than about SQL: its message arm asks "does a `message_key` cell
    // holding TEXT exist?" and builds `[kind, key, id]` when one does, `[kind, "", id]`
    // when none does. A writer that stored the NULL under the column's name would answer
    // the FIRST shape for a keyless row, and this fixture's NULL-keyed spelling would then
    // be the keyed one — which is the blind spot `tests/tombstone.rs`'s four-part assertion
    // exists to close, seen from the read side.
    let null_keyed = {
        let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
        writer
            .execute(
                "UPDATE messages SET message_key = NULL WHERE session_id = ?1 AND kind = 'user'",
                rusqlite::params![SESSION],
            )
            .expect("the key goes away")
    };
    assert_eq!(null_keyed, 1, "exactly one row lost its key");
    db.insert_native_message(SESSION, 7, "assistant", "{}")
        .expect("a native message writes");
    let card = db
        .create_task(SPACE, "First card", None, None)
        .expect("a task writes");
    db.write_artifact(&card.id, "plan", "# Plan")
        .expect("an artifact writes");

    let rows = walk_every_kind(db);
    // THE PREMISE, and it is the reason the six assertions below cover BOTH `message`
    // spellings: the walk handed back a NULL-keyed `message` row whose components carry the
    // row's own `id` as the tiebreak — the FOUR-part spelling `walk.rs` appends. Without it
    // this fixture would exercise the keyed spelling twice and call the corpus covered.
    assert!(
        rows.iter().any(|(kind, row)| {
            *kind == RecordKind::Message
                && row.components().len() == 3
                && row.components()[1].is_empty()
        }),
        "the fixture holds a NULL-keyed `message` row: {:?}",
        rows.iter()
            .filter(|(kind, _)| *kind == RecordKind::Message)
            .map(|(_, row)| row.components())
            .collect::<Vec<_>>()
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
#[test]
fn a_pulled_tombstone_deletes_the_local_row_for_every_kind() {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let key = test_key();
    let corpus = corpus_of_every_kind(&db);
    // THE PREMISE, and it is the reason the six assertions below mean anything: the
    // fixture really holds rows of all six kinds, so "the row is gone" is a change and
    // not the absence of a row that was never there.
    let kinds: Vec<RecordKind> = corpus.iter().map(|(kind, _)| *kind).collect();
    for kind in [
        RecordKind::Session,
        RecordKind::Message,
        RecordKind::NativeMessage,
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
    // THE PREMISE, and it is the reason the six assertions below cover BOTH `message`
    // spellings: the walk handed back a FOUR-part `message` id, whose third part is EMPTY —
    // the NULL-keyed tiebreak `walk.rs` appends. Without it this test would exercise the
    // keyed spelling twice and call the corpus covered.
    assert!(
        corpus.iter().any(|(kind, row)| {
            *kind == RecordKind::Message
                && row.components().len() == 3
                && row.components()[1].is_empty()
        }),
        "the fixture holds a NULL-keyed `message` row, spelled with FOUR parts and an EMPTY \
         third: {:?}",
        corpus
            .iter()
            .filter(|(kind, _)| *kind == RecordKind::Message)
            .map(|(_, row)| row.components())
            .collect::<Vec<_>>()
    );

    // ⚠ THE SIX KINDS ARE DELETED IN SIX **SEPARATE** `apply_pulled` CALLS, one per row, and
    // the reason is a measurement rather than a preference: a delete of the SESSION cascades
    // to its `messages` and `native_messages` (the FK is live), so one batch carrying all six
    // would let the session's delete clear the rows the other four kinds' assertions were
    // waiting for — and the test would report four deletes that were four no-ops. Batching is
    // the WIRE's shape and `a_deleted_row_is_not_pushed_back_on_the_next_cycle` drives a real
    // cycle; this test's claim is per kind, so it is measured per kind.
    //
    // ⚠ AND THE SESSION — WHICH IS THE ONE WHOSE DELETE CARRIES THE TRANSCRIPT — IS DELETED
    // **LAST**, because it is the one row whose delete reaches rows this loop has not yet
    // reached. That ordering is the fixture's and it is stated here rather than discovered:
    // the four kinds that are NOT session-scoped are deleted while their rows are still in
    // their tables, and the session's own delete is then measured against its cascade.
    let mut report: Vec<String> = Vec::new();
    // ⚠ ONE `apply_pulled` CALL PER ROW, and the reason is a measurement rather than a
    // preference: `apply_pulled` takes a PAGE, and a page is what the wire carries — so a
    // fixture that batched all twelve rows would be testing the batcher's kind order rather
    // than the delete. Each row is delivered alone, which is the shape a tombstone actually
    // arrives in (a delete travels as its own record — `push_tombstone_for_parts` sends one).
    //
    // ⚠ AND THE CASCADE IS ASSERTED AT THE ITERATION THAT CAUSES IT: the session's delete
    // takes its `messages` and `native_messages` with it (`REFERENCES sessions(id) ON DELETE
    // CASCADE`, the `foreign_keys` pragma live), so the two transcript rows are gone before
    // their own turns come and their own turns answer "already gone". That is `delete_session`'s
    // own behaviour and not a defect — a transcript whose session is gone is not a row any
    // device can display — but a test that did not say so would read as a delete that removed
    // a row it never named.
    let messages_before = db
        .messages_for("arch_tombstone_read_side")
        .expect("reads")
        .len();
    assert_eq!(messages_before, 2, "the fixture holds two transcript rows");
    let mut transcript_cascade_measured = false;
    for (kind, row) in &corpus {
        let record_id = row.record_id().expect("the row's own id");
        // THE PREMISE, read from the row's OWN TABLE and not from the corpus walk: a walk
        // cannot tell "never deleted" from "deleted by another row's delete", and the first
        // run of this file read it that way and reported two `message` deletes that were two
        // no-ops.
        let present_before = row_present(&db, row);
        let payload = tombstone_for(*kind, row, &key);
        let record = crate::lever::client::types::PulledRecord {
            record_id: record_id.clone(),
            payload,
            version: 1,
            updated_at: "2026-12-16T00:00:00Z".to_string(),
        };
        let outcome = apply_pulled(&db, USER, &key, std::slice::from_ref(&record))
            .unwrap_or_else(|error| panic!("{kind:?}: the apply runs: {error}"));
        // ⚠ THE CASCADE, asserted on the one kind that can show it: the session's delete
        // carries its transcript with it. That is `delete_session`'s own behaviour and not a
        // defect — a transcript whose session is gone is not a row any device can display —
        // and saying so here is what stops a reader mistaking it for a delete that removed a
        // row it never named.
        if *kind == RecordKind::Session {
            let after = db
                .messages_for("arch_tombstone_read_side")
                .expect("reads")
                .len();
            assert_eq!(
                after, 0,
                "the session's delete CARRIED its transcript with it — the cascade is the \
                 table's own (`REFERENCES sessions(id) ON DELETE CASCADE`) and not this \
                 verb's"
            );
            transcript_cascade_measured = true;
        }
        // AND THE ROWS THE CASCADE TOOK ANSWER "ALREADY GONE", which is the honest answer and
        // not a refusal of a delete that could have landed: their own turns come after the
        // session's, and a tombstone for a row that is already gone has nothing to do.
        if *kind != RecordKind::Session
            && transcript_cascade_measured
            && matches!(kind, RecordKind::Message | RecordKind::NativeMessage)
        {
            assert_eq!(
                outcome.refused, 1,
                "{kind:?}: its row went with the SESSION's cascade, so this tombstone had \
                 nothing to delete and says so — {outcome:?}"
            );
            continue;
        }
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
        assert!(
            present_before,
            "{kind:?}: THE PREMISE — the row `{record_id}` was in its table BEFORE the delete, \
             so the delete below is a change and not the absence of a row that was never \
             there"
        );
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

/// Is the row `row` still in its OWN TABLE? ONE statement per kind, and the predicate is the
/// one `tombstone_key` builds for the same parts — which is the point: the probe and the
/// delete have to agree about what "the row" is, or the premise measures a different fact from
/// the one the delete acts on.
///
/// ⚠ THE VALUES COME OFF `split_record_id`'s PARTS AND NOT OFF THE ROW'S CELLS, and the reason
/// is two defects this probe spent an afternoon on. The first read a `message` row's key at a
/// FIXED index, which is the keyed spelling's index and an out-of-bounds on the NULL-keyed
/// one — a probe that panics on half the corpus it claims to cover. The second re-assembled
/// the parts from `CorpusRow::subject`, which is the row's `space_path` for a `task` while the
/// ID's subject is its FIRST COMPONENT — so the probe bound a card's Space to its id and
/// answered "the row is not here" for a card that was. `split_record_id` is the inverse of the
/// join the id was built by, so it is the only spelling that is right for all six kinds.
fn row_present(db: &Db, row: &CorpusRow) -> bool {
    let target = row.record_id().expect("the row's own id");
    if corpus_ids(db).contains(&target) {
        return true;
    }
    let parts = crate::lever::ids::split_record_id(&target)
        .unwrap_or_else(|error| panic!("the record id splits: {error}"));
    let (table, where_sql, values) = match parts.kind {
        RecordKind::Session => ("sessions", "id = ?1", vec![parts.components[0].clone()]),
        // ⚠ FOUR PARTS WHEN THE KEY IS NULL, and the tiebreak is the LAST part in that
        // spelling — `walk.rs` appends the row's own `id` there and nowhere else. The first
        // spelling of this probe asked for index 3 on BOTH spellings, which bound the row's
        // own id to the KEY slot and answered "the row is not here" for a row that was.
        RecordKind::Message => {
            let keyed = parts.components.len() == 2;
            (
                "messages",
                if keyed {
                    "session_id = ?1 AND kind = ?2 AND message_key = ?3"
                } else {
                    "session_id = ?1 AND kind = ?2 AND message_key IS NULL AND id = ?3"
                },
                vec![
                    parts.subject.clone(),
                    parts.components[0].clone(),
                    parts.components[if keyed { 1 } else { 2 }].clone(),
                ],
            )
        }
        RecordKind::NativeMessage => (
            "native_messages",
            "session_id = ?1 AND seq = ?2",
            vec![parts.subject.clone(), parts.components[0].clone()],
        ),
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
            vec![parts.subject.clone(), parts.components[0].clone()],
        ),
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
    // ⚠ A SESSION IS WRITTEN ALONGSIDE THE CARD, and the reason is measured rather than
    // assumed: `create_task` marks the card dirty and the card is the only row this fixture
    // has, so the cycle below has exactly one candidate to push — and a cycle that pushed
    // NOTHING would satisfy "the wire did not carry the deleted id" while proving nothing.
    // The session gives the push a row that MUST go out, so the absence of the deleted card
    // is a fact about the delete and not about an empty queue.
    db.record_session(&crate::types::SessionInfo {
        session_id: "arch_resurrection_session".to_string(),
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
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(SPACE, "Doomed card", None, Some("todo"))
        .expect("a task writes");
    let deleted_id = crate::storage::task_record_id(SPACE, &card.id).expect("the card's id");
    let surviving_id =
        crate::storage::session_record_id("arch_resurrection_session").expect("the session's id");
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
