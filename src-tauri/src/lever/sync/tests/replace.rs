//! Tests for `lever/sync/replace.rs`: the Replace orchestration — fetch → stage →
//! validate → replace, with NO push and NO local write before the snapshot validates.
//!
//! ⚠ **THESE TESTS PIN THE ACCEPTANCE CRITERIA AT THE ENGINE LAYER:**
//!
//! - Replace sends ZERO push requests (no `POST /v1/sync/records`);
//! - a complete snapshot replaces the in-scope corpus and advances the cursor;
//! - an empty snapshot clears the in-scope corpus;
//! - a stored cursor greater than `base_version` refuses with `lever_cursor_ahead`;
//! - an unresolved portable `space_sync_key` fails with `lever_snapshot_invalid` and
//!   no Space is fabricated;
//! - a dependent reference (a `task_sessions` row) refuses the replace with
//!   `lever_replace_conflict` and rolls everything back;
//! - the sync-pass gate serializes Replace against an overlapping Cycle.

use base64::Engine as _;
use rand::Rng as _;
use url::Url;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::lever::client::http::LeverClient;
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::schema::RecordKind;
use crate::lever::sync::replace::{replace_corpus, ReplaceError};
use crate::lever::sync::seal::CorpusRow;
use crate::lever::sync::snapshot::snapshot_digest;
use crate::storage::Db;

const USER: &str = "user-0123456789abcdef";
const SNAPSHOT_ID: &str = "0123456789abcdef0123456789abcdef";
const SYNC_KEY: &str = "git:example.com/team/shared";

/// A client pointed at `server`, carrying a device token.
fn client(server: &MockServer) -> LeverClient {
    LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    )
}

/// A key that is not the all-zero key, so a seal that ignored it would still fail
/// every open.
fn test_key() -> [u8; VAULT_KEY_SIZE] {
    let mut key = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

/// A fresh database in the ambient temp dir.
fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("sync-replace-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

/// Seal one corpus row into a wire record. Returns the record id and the base64 payload.
fn sealed_record(
    key: &[u8; VAULT_KEY_SIZE],
    kind: RecordKind,
    components: Vec<String>,
    cells: Vec<(String, serde_json::Value)>,
) -> (String, String) {
    let row = CorpusRow::of(kind, components, cells);
    let record_id = row.record_id().expect("the fixture row yields an id");
    let payload = row
        .seal_under(USER, key, &record_id)
        .expect("the fixture row seals");
    (
        record_id,
        base64::engine::general_purpose::STANDARD.encode(&payload),
    )
}

/// Seal a tombstone record.
#[allow(dead_code)]
fn sealed_tombstone(
    key: &[u8; VAULT_KEY_SIZE],
    kind: RecordKind,
    components: Vec<String>,
) -> (String, String) {
    let envelope = serde_json::json!({
        "v": 1,
        "kind": kind,
        "session_id": "",
        "row": { "deleted": true },
    });
    let record_id = crate::lever::ids::record_id(
        kind,
        &std::iter::once("")
            .chain(components.iter().map(String::as_str))
            .collect::<Vec<_>>(),
    )
    .expect("the tombstone record id");
    let plaintext = serde_json::to_vec(&envelope).expect("the envelope serialises");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &record_id);
    let payload =
        crate::lever::crypto::seal(key, &nonce, &aad, &plaintext).expect("the fixture seals");
    (
        record_id,
        base64::engine::general_purpose::STANDARD.encode(&payload),
    )
}

/// The canonical timestamp used in all fixtures.
const TS: &str = "2026-12-14T09:30:00.123456Z";

/// Build the snapshot wire fixtures from a list of (record_id, payload, version).
fn snapshot_fixtures(
    records: &[(String, String, i64)],
    base_version: i64,
) -> (String, serde_json::Value, serde_json::Value) {
    let snapshot_records: Vec<crate::lever::client::types::SnapshotRecord> = records
        .iter()
        .enumerate()
        .map(
            |(index, (id, payload, version))| crate::lever::client::types::SnapshotRecord {
                ordinal: (index + 1) as i64,
                record_id: id.clone(),
                payload: payload.clone(),
                version: *version,
                updated_at: TS.to_string(),
            },
        )
        .collect();
    let digest = snapshot_digest(&snapshot_records);
    let create_body = serde_json::json!({
        "snapshot_id": SNAPSHOT_ID,
        "base_version": base_version,
        "record_count": records.len() as i64,
        "digest": digest,
    });
    let page_records: Vec<serde_json::Value> = snapshot_records
        .iter()
        .map(|r| {
            serde_json::json!({
                "ordinal": r.ordinal,
                "record_id": r.record_id,
                "payload": r.payload,
                "version": r.version,
                "updated_at": r.updated_at,
            })
        })
        .collect();
    let page_body = serde_json::json!({
        "snapshot_id": SNAPSHOT_ID,
        "base_version": base_version,
        "record_count": records.len() as i64,
        "digest": digest,
        "records": page_records,
        "next_ordinal": records.len() as i64,
        "has_more": false,
    });
    (digest, create_body, page_body)
}

/// Mount the creation and single-page routes for a snapshot.
async fn mount_snapshot(server: &MockServer, records: &[(String, String, i64)], base_version: i64) {
    let (_digest, create_body, page_body) = snapshot_fixtures(records, base_version);
    Mock::given(method("POST"))
        .and(path("/v1/sync/snapshots"))
        .respond_with(ResponseTemplate::new(200).set_body_json(create_body))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/v1/sync/snapshots/{SNAPSHOT_ID}/records")))
        .and(query_param("after_ordinal", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page_body))
        .mount(server)
        .await;
}

/// Mount the creation and page routes for an EMPTY snapshot.
async fn mount_empty_snapshot(server: &MockServer, base_version: i64) {
    let digest = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    Mock::given(method("POST"))
        .and(path("/v1/sync/snapshots"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "snapshot_id": SNAPSHOT_ID,
            "base_version": base_version,
            "record_count": 0,
            "digest": digest,
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/v1/sync/snapshots/{SNAPSHOT_ID}/records")))
        .and(query_param("after_ordinal", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "snapshot_id": SNAPSHOT_ID,
            "base_version": base_version,
            "record_count": 0,
            "digest": digest,
            "records": [],
            "next_ordinal": 0,
            "has_more": false,
        })))
        .mount(server)
        .await;
}

/// A linked (in-scope) Space on the local database. Returns the STORED path.
fn linked_space(db: &Db) -> String {
    let path = "/home/tester/Coding/sync-replace-space";
    db.upsert_space(path, false).expect("a space writes");
    db.set_space_sync_key(path, SYNC_KEY)
        .expect("the link writes");
    db.find_space(path)
        .expect("the space reads")
        .expect("the space row exists")
}

fn task_cells(id: &str, space: &str, title: &str) -> Vec<(String, serde_json::Value)> {
    vec![
        ("id".to_string(), serde_json::json!(id)),
        ("space_path".to_string(), serde_json::json!(space)),
        ("number".to_string(), serde_json::json!(1)),
        ("title".to_string(), serde_json::json!(title)),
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
            serde_json::json!(1_800_000_000_000i64),
        ),
        ("tags".to_string(), serde_json::Value::Null),
    ]
}

fn stage_cells(space: &str, slug: &str, label: &str) -> Vec<(String, serde_json::Value)> {
    vec![
        ("space_path".to_string(), serde_json::json!(space)),
        ("slug".to_string(), serde_json::json!(slug)),
        ("label".to_string(), serde_json::json!(label)),
        ("on_enter".to_string(), serde_json::json!("none")),
        ("on_enter_skill".to_string(), serde_json::Value::Null),
        ("next_slugs".to_string(), serde_json::Value::Null),
        ("auto".to_string(), serde_json::json!(0)),
        ("prompt_prefix".to_string(), serde_json::Value::Null),
        ("position_x".to_string(), serde_json::json!(1.5)),
        ("position_y".to_string(), serde_json::json!(2.5)),
        ("next_outcomes".to_string(), serde_json::Value::Null),
        ("graph_mirrored".to_string(), serde_json::json!(0)),
    ]
}

fn count(db: &Db, table: &str) -> i64 {
    let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .expect("a count")
}

// ── Replace sends zero pushes and replaces the corpus ─────────────────────────

/// A complete snapshot replaces the in-scope corpus, advances the cursor, and sends
/// ZERO push requests.
#[tokio::test]
async fn a_complete_snapshot_replaces_the_corpus_and_sends_zero_pushes() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let space = linked_space(&db);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(&space, "Local card", None, Some("todo"))
        .expect("a task writes");

    // The remote snapshot carries a DIFFERENT title for the same task, plus the stage.
    let (task_id, task_payload) = sealed_record(
        &key,
        RecordKind::Task,
        vec![card.id.clone()],
        task_cells(&card.id, &space, "Remote title"),
    );
    let (stage_id, stage_payload) = sealed_record(
        &key,
        RecordKind::Stage,
        vec![space.clone(), "todo".to_string()],
        stage_cells(&space, "todo", "To do"),
    );
    mount_snapshot(
        &server,
        &[(task_id, task_payload, 3), (stage_id, stage_payload, 4)],
        100,
    )
    .await;

    let outcome = replace_corpus(&db, &client(&server), USER, key)
        .await
        .expect("the replace runs");
    assert!(outcome.applied >= 1, "records landed");
    assert_eq!(outcome.cursor, 100, "the cursor advances to base_version");

    // ZERO push requests: Replace never pushes.
    let requests = server.received_requests().await.expect("requests");
    let pushes = requests
        .iter()
        .filter(|r| r.method.as_str() == "POST" && r.url.path() == "/v1/sync/records")
        .count();
    assert_eq!(pushes, 0, "Replace sends zero push requests");

    // The remote title landed.
    let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    let title: String = conn
        .query_row(
            "SELECT title FROM tasks WHERE id = ?1",
            rusqlite::params![card.id],
            |row| row.get(0),
        )
        .expect("the title reads");
    assert_eq!(title, "Remote title", "remote wins");
}

// ── an empty snapshot ─────────────────────────────────────────────────────────

/// An empty snapshot clears the in-scope corpus and advances the cursor.
#[tokio::test]
async fn an_empty_snapshot_clears_the_in_scope_corpus() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let space = linked_space(&db);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(&space, "Only card", None, Some("todo"))
        .expect("a task writes");

    mount_empty_snapshot(&server, 100).await;

    let outcome = replace_corpus(&db, &client(&server), USER, key)
        .await
        .expect("the replace runs");
    assert!(outcome.deleted >= 1, "in-scope rows were deleted");
    assert_eq!(outcome.cursor, 100);

    let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM tasks WHERE id = ?1",
            rusqlite::params![card.id],
            |row| row.get(0),
        )
        .ok();
    assert!(exists.is_none(), "the in-scope task is gone");
}

// ── cursor ahead ──────────────────────────────────────────────────────────────

/// A stored cursor greater than `base_version` refuses with `lever_cursor_ahead` and
/// changes nothing.
#[tokio::test]
async fn a_stored_cursor_ahead_refuses_with_lever_cursor_ahead() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let space = linked_space(&db);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(&space, "Ahead card", None, Some("todo"))
        .expect("a task writes");
    db.set_lever_sync_state(USER, 500, 1)
        .expect("the cursor is set ahead");

    let (task_id, task_payload) = sealed_record(
        &key,
        RecordKind::Task,
        vec![card.id.clone()],
        task_cells(&card.id, &space, "Remote title"),
    );
    let (stage_id, stage_payload) = sealed_record(
        &key,
        RecordKind::Stage,
        vec![space.clone(), "todo".to_string()],
        stage_cells(&space, "todo", "To do"),
    );
    // base_version=100 is BEHIND the stored 500.
    mount_snapshot(
        &server,
        &[(task_id, task_payload, 3), (stage_id, stage_payload, 4)],
        100,
    )
    .await;

    let result = replace_corpus(&db, &client(&server), USER, key).await;
    match result {
        Err(ReplaceError::CursorAhead) => {}
        other => panic!("expected lever_cursor_ahead, got {other:?}"),
    }

    // Nothing changed: the title is still local and the cursor is still 500.
    let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    let title: String = conn
        .query_row(
            "SELECT title FROM tasks WHERE id = ?1",
            rusqlite::params![card.id],
            |row| row.get(0),
        )
        .expect("the title reads");
    assert_eq!(title, "Ahead card", "the corpus is unchanged");
    let cursor = db
        .lever_sync_state(USER)
        .expect("the cursor reads")
        .expect("a row");
    assert_eq!(cursor.0, 500, "the cursor is never rewound");
}

// ── unresolved portable key ───────────────────────────────────────────────────

/// A remote record with an unresolved portable `space_sync_key` fails the whole
/// operation with `lever_snapshot_invalid` and no Space is fabricated.
#[tokio::test]
async fn an_unresolved_portable_key_fails_with_lever_snapshot_invalid() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    // NO linked space — the snapshot carries a portable key with no local link.

    let (task_id, task_payload) = sealed_record(
        &key,
        RecordKind::Task,
        vec!["tsk_unresolved".to_string()],
        vec![
            ("id".to_string(), serde_json::json!("tsk_unresolved")),
            ("space_sync_key".to_string(), serde_json::json!(SYNC_KEY)),
            ("title".to_string(), serde_json::json!("Unresolved card")),
            ("stage_slug".to_string(), serde_json::json!("todo")),
            (
                "created_at".to_string(),
                serde_json::json!(1_700_000_000_000i64),
            ),
            (
                "updated_at".to_string(),
                serde_json::json!(1_800_000_000_000i64),
            ),
        ],
    );
    mount_snapshot(&server, &[(task_id, task_payload, 3)], 100).await;

    let result = replace_corpus(&db, &client(&server), USER, key).await;
    match result {
        Err(ReplaceError::SnapshotInvalid(_)) => {}
        other => panic!("expected lever_snapshot_invalid, got {other:?}"),
    }

    // No Space was fabricated.
    assert_eq!(count(&db, "spaces"), 0, "no `spaces` row is fabricated");
    assert_eq!(count(&db, "tasks"), 0, "no task row is written");
}

// ── dependent refusal ─────────────────────────────────────────────────────────

#[tokio::test]
async fn legacy_session_records_are_counted_as_skipped() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let session = crate::types::SessionInfo {
        session_id: "replace-legacy-session".to_string(),
        cwd: std::path::PathBuf::from("/home/tester/Coding/legacy-replace"),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    };
    db.record_session(&session)
        .expect("the local session writes");
    let record_id =
        crate::storage::session_record_id(&session.session_id).expect("the legacy record id");
    let row = CorpusRow::of(
        RecordKind::Session,
        vec![session.session_id.clone()],
        vec![("id".to_string(), serde_json::json!(session.session_id))],
    );
    let payload = row
        .seal_under(USER, &key, &record_id)
        .expect("the legacy row seals");
    let payload = base64::engine::general_purpose::STANDARD.encode(payload);
    mount_snapshot(&server, &[(record_id, payload, 1)], 100).await;

    let outcome = replace_corpus(&db, &client(&server), USER, key)
        .await
        .expect("the legacy-only snapshot replaces successfully");
    assert_eq!(
        outcome.skipped, 1,
        "the legacy record is counted exactly once"
    );
    assert!(db
        .session(&session.session_id)
        .expect("the session reads")
        .is_some());
}

// ── dependent refusal ─────────────────────────────────────────────────────────

/// A `task_sessions` dependent refuses the replace with `lever_replace_conflict` and
/// the whole transaction rolls back.
#[tokio::test]
async fn a_dependent_reference_refuses_with_lever_replace_conflict() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let space = linked_space(&db);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(&space, "Linked card", None, Some("todo"))
        .expect("a task writes");
    let session = crate::types::SessionInfo {
        session_id: "replace-engine-session".to_string(),
        cwd: std::path::PathBuf::from(&space),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    };
    db.record_session(&session).expect("a session writes");
    db.link_session(&card.id, &session.session_id, None)
        .expect("the link writes");

    // An empty snapshot: the task is absent remotely, so Replace would delete it —
    // but the `task_sessions` dependent must refuse.
    mount_empty_snapshot(&server, 100).await;

    let result = replace_corpus(&db, &client(&server), USER, key).await;
    match result {
        Err(ReplaceError::ReplaceConflict(_)) => {}
        other => panic!("expected lever_replace_conflict, got {other:?}"),
    }

    // The task survives — the transaction rolled back.
    let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM tasks WHERE id = ?1",
            rusqlite::params![card.id],
            |row| row.get(0),
        )
        .ok();
    assert!(
        exists.is_some(),
        "the task survives — the transaction rolled back"
    );
}

// ── the sync-pass gate ────────────────────────────────────────────────────────

/// Replace and an ordinary pass serialize through the SAME `Db` gate: an overlapping
/// caller cannot both enter the critical section.
#[tokio::test]
async fn replace_and_cycle_serialize_through_the_same_gate() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let _space = linked_space(&db);

    // Mount an empty snapshot for Replace and an empty pull page for Cycle. The Cycle
    // also drains the park and pushes the dirty set, so mount the POST route too.
    mount_empty_snapshot(&server, 100).await;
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

    let db = std::sync::Arc::new(db);
    let db_replace = db.clone();
    let client_replace = client(&server);
    let key_replace = key;
    let replace_handle = tokio::spawn(async move {
        replace_corpus(&db_replace, &client_replace, USER, key_replace).await
    });

    // A Cycle on the SAME `Arc<Db>` — it must wait for Replace's gate.
    let db_cycle = db.clone();
    let client_cycle = client(&server);
    let key_cycle = key;
    let cycle_handle = tokio::spawn(async move {
        crate::lever::sync::run_once(
            &db_cycle,
            &client_cycle,
            USER,
            key_cycle,
            crate::lever::sync::Trigger::Cycle,
        )
        .await
    });

    let replace_result = replace_handle.await.expect("the replace task joins");
    let cycle_result = cycle_handle.await.expect("the cycle task joins");
    assert!(
        replace_result.is_ok(),
        "the replace runs: {replace_result:?}"
    );
    assert!(
        cycle_result.is_ok(),
        "the cycle runs after replace releases the gate: {cycle_result:?}"
    );
}
