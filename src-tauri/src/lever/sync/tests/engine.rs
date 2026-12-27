//! THE ENGINE'S INLINE TESTS — `seed` walks the three board tables and pushes every
//! row, in one batch, under the record ids ADR 0147 §2 fixes. Coding sessions are
//! excluded even when the fixture populates those tables.
//!
//! This file is attached to `engine.rs` by the `#[path]` below, the same shape the
//! unit's other subject test files use (`tests/dirty_push.rs`, `tests/park_drain.rs`,
//! `tests/tombstone.rs`): the engine's own `seed`/batch-boundary subject stays in one
//! file, and the file stays under its production baseline with its tests counted in.

use super::*;
use crate::types::SessionInfo;
use rand::Rng as _;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const USER: &str = "user-0123456789abcdef";

/// A key that is not the all-zero key, so a seal that ignored it would still fail
/// every open.
fn test_key() -> [u8; VAULT_KEY_SIZE] {
    let mut key = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

/// A client pointed at `server`, carrying a device token.
fn client(server: &MockServer) -> LeverClient {
    LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    )
}

/// Write one row into each of the three board tables, plus session/message rows
/// that must stay OUT of the corpus (coding sessions never sync).
fn seed_corpus(db: &Db) {
    // A CUSTOM SPACE, and not the repo's own path: `create_task` seeds a default
    // stage set for the Space it is given, so pointing the fixture at a real
    // checkout would read THAT Space's board and make the corpus a function of
    // whoever ran the test.
    let space = "/home/tester/Coding/lever-sync-fixture";
    for id in ["arch_seed", "arch_second"] {
        db.record_session(&SessionInfo {
            session_id: id.to_string(),
            cwd: space.into(),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("a session writes");
    }
    db.record_message("arch_seed", "agent-text", Some("k1"), "{}")
        .expect("a message writes");
    db.insert_native_message("arch_seed", 7, "assistant", "{}")
        .expect("a native message writes");
    let task = db
        .create_task(space, "First card", None, None)
        .expect("a task writes");
    db.write_artifact(&task.id, "plan", "# Plan")
        .expect("an artifact writes");
    // `create_task` SEEDS the default stage set, so `doing` is already there and a
    // second write of it is a `StageSlugTaken`. A custom slug is the fixture.
    db.create_stage(space, "triage", "Triage", None)
        .expect("a stage writes");
}

/// THE WIRE'S ACTUAL RECORD IDS ACROSS A MULTI-BATCH PUSH — the count claim, and the
/// one that decides whether the batch boundary costs a record.
///
/// ⚠ `push`'s doc comment and its code disagree, and this test exists because the
/// disagreement is only visible at the CALLER. `PushBatch::push` flushes the held
/// batch, then `self.batch.push(record.clone())` KEEPS the crossing record and
/// returns `Some((flushed, record))` — so the crossing record is ALREADY in the new
/// batch. Both of `seed`'s and `sync_once`'s call sites then call `batch.push(kept)` a
/// second time, so the crossing record is handed back a record the batcher still holds.
/// The batcher's own tests never exercise either caller — they assert `batch.len() == 1`
/// after a boundary and stop — so nothing reddened.
///
/// THE MEASUREMENT IS THE REQUEST BODY, per call site, because the two paths share the
/// batcher and a single combined count could not say which one duplicated. `seed` is
/// driven through a real corpus seeded with `seed_corpus` at a page bound of 2 — the
/// same fixture its sibling test uses, so its non-vacuity is the same figure that test
/// computes. `sync_once` is driven with an eight-record `dirty` list this test wrote,
/// which is the half whose claim can be exact: the input set is known, so "every
/// sealed id arrived exactly once" is an equality rather than a comparison against
/// whatever a walk happened to read.
///
/// ⚠ A BOUNDARY IS ONLY PROVEN IF ONE HAPPENED. Each half asserts its own POST count
/// against a single-request batch first: a corpus or a `dirty` list small enough to go
/// out in one request would make the whole test vacuous, and the first spelling of
/// this test reddened on an EMPTY corpus (`[]` sent ids, zero requests) rather than on
/// the duplication it was written to see.
#[tokio::test]
async fn a_multi_batch_push_sends_every_record_id_exactly_once() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [],
        })))
        .mount(&server)
        .await;
    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [], "next_cursor": 0, "truncated": false,
        })))
        .mount(&server)
        .await;

    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    seed_corpus(&db);
    let lever = client(&server);

    // ── `seed`'s call site ──────────────────────────────────────────────────
    let page = 2;
    // ONLY THE THREE BOARD TABLES: sessions/messages/native_messages are excluded.
    let expected = db.tasks_page_for_sync("", page).unwrap().len()
        + db.task_artifacts_page_for_sync("", "", page).unwrap().len()
        + db.stages_page_for_sync("", "", page).unwrap().len();
    let engine = SyncEngine::new(&db, &lever, USER, test_key()).with_page_rows(page);
    let pushed = engine.seed().await.expect("the seed pushes");
    let seed_ids = pushed_ids(&server.received_requests().await.expect("requests"));
    assert!(
        seed_ids.len() >= 2,
        "THE NON-VACUITY WITNESS for `seed`: the corpus really is big enough to cross \
         the byte bound, so at least two requests went out. {expected} rows are in the \
         corpus, {pushed} were sealed, {} ids went out.",
        seed_ids.len()
    );

    // ── `sync_once`'s call site ─────────────────────────────────────────────
    // Eight records under a budget ONE cannot reach, so every record after the first
    // crosses a boundary and there are seven of them to duplicate across.
    let dirty: Vec<SealedRecord> = (0..8)
        .map(|index| SealedRecord {
            record_id: format!(
                "message{d}arch_multi_batch{d}agent-text{d}k{index}",
                d = ids::RECORD_ID_DELIMITER
            ),
            payload: vec![index as u8 + 1; 64],
        })
        .collect();
    let dirty_ids: Vec<String> = dirty
        .iter()
        .map(|record| record.record_id.clone())
        .collect();
    let before = server.received_requests().await.expect("requests").len();
    let engine2 = SyncEngine::new(&db, &lever, USER, test_key()).with_page_rows(page);
    engine2
        .sync_once_with(&dirty)
        .await
        .expect("the cycle pushes");
    let cycle_ids = pushed_ids(&server.received_requests().await.expect("requests")[before..]);
    assert!(
        cycle_ids.len() >= 2,
        "THE NON-VACUITY WITNESS for `sync_once`: eight records under an unreachable \
         budget crossed the bound, so more than one request went out. {} ids went out.",
        cycle_ids.len()
    );

    assert_eq!(
        cycle_ids.len(),
        dirty.len(),
        "the wire carried EXACTLY the {} sealed records and nothing more — {} went out. \
         Sent: {cycle_ids:?}\nSealed: {dirty_ids:?}",
        dirty.len(),
        cycle_ids.len(),
    );
    let mut unique = cycle_ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(
        unique.len(),
        cycle_ids.len(),
        "no record_id went out TWICE: a boundary must neither cost a record nor send \
         one twice — {cycle_ids:?}"
    );
    assert_eq!(
        unique,
        {
            let mut want = dirty_ids.clone();
            want.sort();
            want
        },
        "every sealed id arrived exactly once, and the set is the sealed set"
    );
}

/// Every `record_id` in every request body, in arrival order — the wire as lever
/// would see it.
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

/// `seed` walks the three board tables, seals every row, and pushes it in ONE batch
/// because the fixture is tiny — under the record ids ADR 0147 §2 fixes. Coding
/// sessions/messages are excluded even though `seed_corpus` populates them.
#[tokio::test]
async fn seed_pushes_only_board_kinds_and_zero_session_rows() {
    let server = MockServer::start().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    seed_corpus(&db);

    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [],
        })))
        .mount(&server)
        .await;

    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, test_key()).with_page_rows(2);
    // THE FIGURE IS SUMMED OVER **THE SAME PAGE BOUND THE WALK USES**, and that is
    // not a detail: the readers clamp their limit, so a probe that asked for 100 and
    // a walk that pages at 2 would count different corpora.
    let page = engine.page_rows();
    // ⚠ `stages` IS PAGED, NOT READ IN ONE GO, and the probe has to say so. The
    // fixture's Space carries `create_task`'s FIVE default stages plus the custom
    // `triage` = SIX rows, and the bound is 2, so the stage table takes three pages.
    let stage_rows = {
        let mut after = (String::new(), String::new());
        let mut total = 0usize;
        loop {
            let rows = db
                .stages_page_for_sync(&after.0, &after.1, page)
                .expect("the stage reader pages");
            total += rows.len();
            let short = rows.len() < page as usize;
            if let Some(((space_path, slug), _)) = rows.last() {
                after = (space_path.clone(), slug.clone());
            }
            if short {
                break;
            }
        }
        total
    };
    // ONLY THE THREE BOARD TABLES: sessions/messages/native_messages are excluded.
    let expected = db.tasks_page_for_sync("", page).unwrap().len()
        + db.task_artifacts_page_for_sync("", "", page).unwrap().len()
        + stage_rows;
    assert!(
        expected >= 3,
        "the fixture has at least one row in each of the three board tables: {expected}"
    );
    assert!(
        stage_rows
            > db.stages_page_for_sync("", "", page)
                .expect("the stage reader pages")
                .len(),
        "THE PREMISE for the drain above: the stage table really is MORE THAN ONE PAGE \
         at this bound, so a first-page figure and a whole-table figure differ — and \
         the walk has to return the second"
    );
    let pushed = engine.seed().await.expect("the seed pushes");
    assert_eq!(
        pushed, expected,
        "every row of the three board tables, counted by the readers at the walk's own bound"
    );
    let received = server.received_requests().await.expect("requests");
    assert_eq!(received.len(), 1, "one batch, because the corpus is tiny");
    let body: serde_json::Value = serde_json::from_slice(&received[0].body).expect("json");
    let ids: Vec<String> = body
        .as_array()
        .expect("an array")
        .iter()
        .map(|record| record["record_id"].as_str().expect("an id").to_string())
        .collect();
    // ZERO session/message/native_message rows on the wire, even though the fixture
    // populated those tables.
    assert!(
        !ids.iter().any(|id| id.starts_with("session")),
        "no `session` record is pushed — coding sessions never enter the corpus: {ids:?}"
    );
    assert!(
        !ids.iter().any(|id| id.starts_with("message")),
        "no `message` record is pushed: {ids:?}"
    );
    assert!(
        !ids.iter().any(|id| id.starts_with("native_message")),
        "no `native_message` record is pushed: {ids:?}"
    );
    assert!(
        ids.iter().any(|id| id.starts_with("task_artifact")),
        "and the artifact's is the composite-key form: {ids:?}"
    );
    assert!(
        ids.iter().any(|id| id.starts_with("stage")),
        "and a stage row is present: {ids:?}"
    );
    // The corpus is pushed and NOTHING is pulled, so no cursor exists to speak of.
    assert_eq!(
        db.lever_sync_state(USER).expect("reads"),
        None,
        "a seed does not advance the PULL's cursor"
    );
}
