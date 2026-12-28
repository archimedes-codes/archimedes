//! Snapshot identity and legacy-key regressions for the third-round review.

use base64::Engine as _;
use rand::Rng as _;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::lever::client::http::LeverClient;
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::schema::RecordKind;
use crate::lever::sync::snapshot::{fetch_and_stage_snapshot, snapshot_digest, SnapshotError};
use crate::storage::{session_record_id, Db};

const USER: &str = "user-0123456789abcdef";
const SNAPSHOT_ID: &str = "0123456789abcdef0123456789abcdef";
const TS: &str = "2026-12-14T09:30:00.123456Z";

fn test_key() -> [u8; VAULT_KEY_SIZE] {
    let mut key = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("sync-snapshot-review3-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

fn client(server: &MockServer) -> LeverClient {
    LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    )
}

fn sealed_with_id(
    key: &[u8; VAULT_KEY_SIZE],
    kind: RecordKind,
    record_id: String,
    row: serde_json::Value,
) -> (String, String) {
    let envelope = serde_json::json!({
        "v": 1,
        "kind": kind,
        "session_id": "",
        "row": row,
    });
    let plaintext = serde_json::to_vec(&envelope).expect("the envelope serialises");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &record_id);
    let payload =
        crate::lever::crypto::seal(key, &nonce, &aad, &plaintext).expect("the fixture seals");
    (
        record_id,
        base64::engine::general_purpose::STANDARD.encode(payload),
    )
}

async fn mount_snapshot(server: &MockServer, records: &[(String, String, i64)], base_version: i64) {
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
    let create = serde_json::json!({
        "snapshot_id": SNAPSHOT_ID,
        "base_version": base_version,
        "record_count": records.len() as i64,
        "digest": digest,
    });
    let page_records: Vec<serde_json::Value> = snapshot_records
        .iter()
        .map(|record| {
            serde_json::json!({
                "ordinal": record.ordinal,
                "record_id": record.record_id,
                "payload": record.payload,
                "version": record.version,
                "updated_at": record.updated_at,
            })
        })
        .collect();
    let page = serde_json::json!({
        "snapshot_id": SNAPSHOT_ID,
        "base_version": base_version,
        "record_count": records.len() as i64,
        "digest": digest,
        "records": page_records,
        "next_ordinal": records.len() as i64,
        "has_more": false,
    });
    Mock::given(method("POST"))
        .and(path("/v1/sync/snapshots"))
        .respond_with(ResponseTemplate::new(200).set_body_json(create))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/v1/sync/snapshots/{SNAPSHOT_ID}/records")))
        .respond_with(ResponseTemplate::new(200).set_body_json(page))
        .mount(server)
        .await;
}

fn expect_invalid(result: Result<crate::lever::sync::snapshot::StagedSnapshot, SnapshotError>) {
    match result {
        Err(SnapshotError::Invalid(_)) => {}
        Err(other) => panic!("expected SnapshotError::Invalid, got {other:?}"),
        Ok(_) => panic!("expected an invalid snapshot, got a staged snapshot"),
    }
}

#[tokio::test]
async fn a_mismatched_task_payload_is_invalid() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let record_id = crate::storage::task_record_id("/space/a", "tsk_a").expect("a Task id");
    let (record_id, payload) = sealed_with_id(
        &key,
        RecordKind::Task,
        record_id,
        serde_json::json!({
            "id": "tsk_b",
            "space_path": "/space/b",
            "title": "wrong row",
            "stage_slug": "todo",
            "created_at": 1,
            "updated_at": 1,
        }),
    );
    mount_snapshot(&server, &[(record_id, payload, 1)], 10).await;
    expect_invalid(fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await);
}

#[tokio::test]
async fn a_mismatched_stage_payload_is_invalid() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let record_id = crate::storage::stage_record_id("/space/a", "todo").expect("a Stage id");
    let (record_id, payload) = sealed_with_id(
        &key,
        RecordKind::Stage,
        record_id,
        serde_json::json!({
            "space_path": "/space/b",
            "slug": "todo",
            "label": "wrong row",
        }),
    );
    mount_snapshot(&server, &[(record_id, payload, 1)], 10).await;
    expect_invalid(fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await);
}

#[tokio::test]
async fn a_mismatched_artifact_payload_is_invalid() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let record_id = crate::storage::artifact_record_id("tsk_a", "notes").expect("an artifact id");
    let (record_id, payload) = sealed_with_id(
        &key,
        RecordKind::TaskArtifact,
        record_id,
        serde_json::json!({
            "task_id": "tsk_b",
            "key": "notes",
            "markdown": "wrong parent",
            "created_at": 1,
            "updated_at": 1,
        }),
    );
    mount_snapshot(&server, &[(record_id, payload, 1)], 10).await;
    expect_invalid(fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await);
}

#[tokio::test]
async fn a_mismatched_workflow_payload_is_invalid() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let record_id = crate::storage::workflow_action_record_id("act_a").expect("an action id");
    let (record_id, payload) = sealed_with_id(
        &key,
        RecordKind::WorkflowAction,
        record_id,
        serde_json::json!({
            "id": "act_b",
            "space_path": "/space/a",
            "kind": "sequence",
            "config_json": "{}",
        }),
    );
    mount_snapshot(&server, &[(record_id, payload, 1)], 10).await;
    expect_invalid(fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await);
}

#[tokio::test]
async fn a_portable_key_allows_a_senders_legacy_space_path() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let local = db.path().parent().expect("a scratch parent").join("space");
    std::fs::create_dir_all(&local).expect("the linked folder exists");
    db.upsert_space(local.to_string_lossy().as_ref(), false)
        .expect("the linked space writes");
    let sync_key = "git:example.com/team/linked";
    db.set_space_sync_key(local.to_string_lossy().as_ref(), sync_key)
        .expect("the link writes");
    let record_id = crate::lever::ids::record_id(RecordKind::Stage, &["", sync_key, "todo"])
        .expect("a portable Stage id");
    let (record_id, payload) = sealed_with_id(
        &key,
        RecordKind::Stage,
        record_id,
        serde_json::json!({
            "space_path": "/sender/local/path",
            "space_sync_key": sync_key,
            "slug": "todo",
            "label": "Remote Stage",
        }),
    );
    mount_snapshot(&server, &[(record_id, payload, 1)], 10).await;
    fetch_and_stage_snapshot(&db, &client(&server), &key, USER)
        .await
        .expect("the authoritative portable key wins over the sender path");
}

#[tokio::test]
async fn a_non_object_supported_row_is_invalid() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let record_id = crate::storage::task_record_id("/space/a", "tsk_a").expect("a Task id");
    let (record_id, payload) =
        sealed_with_id(&key, RecordKind::Task, record_id, serde_json::Value::Null);
    mount_snapshot(&server, &[(record_id, payload, 1)], 10).await;
    expect_invalid(fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await);
}

#[tokio::test]
async fn a_legacy_record_with_an_unresolved_key_is_preserved() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();
    let session = crate::types::SessionInfo {
        session_id: "arch_legacy_review3".to_string(),
        cwd: "/home/tester/Coding/legacy-review3".into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    };
    db.record_session(&session)
        .expect("the legacy session writes");
    let record_id = session_record_id(&session.session_id).expect("a session id");
    let (record_id, payload) = sealed_with_id(
        &key,
        RecordKind::Session,
        record_id,
        serde_json::json!({
            "id": session.session_id,
            "space_sync_key": "git:example.com/team/unresolved",
        }),
    );
    mount_snapshot(&server, &[(record_id, payload, 1)], 10).await;
    let staged = fetch_and_stage_snapshot(&db, &client(&server), &key, USER)
        .await
        .expect("legacy records do not contribute portable keys");
    assert_eq!(staged.records.len(), 1);
    assert!(db
        .session(&session.session_id)
        .expect("the session reads")
        .is_some());
}
