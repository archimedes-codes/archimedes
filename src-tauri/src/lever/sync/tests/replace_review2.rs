//! Second-round Replace snapshot regressions: record-id scopes and transport errors.

use base64::Engine as _;
use rand::Rng as _;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::lever::client::http::LeverClient;
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::schema::RecordKind;
use crate::lever::sync::replace::{replace_corpus, ReplaceError};
use crate::lever::sync::seal::CorpusRow;
use crate::lever::sync::snapshot::{fetch_and_stage_snapshot, snapshot_digest, SnapshotError};
use crate::storage::Db;

const USER: &str = "user-0123456789abcdef";
const SNAPSHOT_ID: &str = "0123456789abcdef0123456789abcdef";
const TS: &str = "2026-12-14T09:30:00.123456Z";

fn key() -> [u8; VAULT_KEY_SIZE] {
    let mut key = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("sync-replace-review2-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

fn client(server: &MockServer) -> LeverClient {
    LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    )
}

fn sealed(
    key: &[u8; VAULT_KEY_SIZE],
    kind: RecordKind,
    components: Vec<String>,
    cells: Vec<(String, serde_json::Value)>,
) -> (String, String) {
    let row = CorpusRow::of(kind, components, cells);
    let record_id = row.record_id().expect("a record id");
    let payload = row.seal_under(USER, key, &record_id).expect("a sealed row");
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

#[tokio::test]
async fn a_record_id_only_unresolved_scope_fails_snapshot_validation() {
    let server = MockServer::start().await;
    let key = key();
    let (_dir, db) = fresh();
    let (record_id, payload) = sealed(
        &key,
        RecordKind::Task,
        vec!["tsk_missing".to_string()],
        vec![
            (
                "space_path".to_string(),
                serde_json::json!("git:example.com/team/missing"),
            ),
            ("id".to_string(), serde_json::json!("tsk_missing")),
            ("title".to_string(), serde_json::json!("Missing")),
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
    mount_snapshot(&server, &[(record_id, payload, 1)], 10).await;

    let result = fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await;
    assert!(
        matches!(result, Err(SnapshotError::Invalid(_))),
        "record-id-only unresolved scopes must fail preflight"
    );
}

#[tokio::test]
async fn a_record_id_only_linked_scope_stages_successfully() {
    let server = MockServer::start().await;
    let key = key();
    let (_dir, db) = fresh();
    let path = "/home/tester/Coding/sync-replace-review2";
    db.upsert_space(path, false).expect("a space writes");
    db.set_space_sync_key(path, "git:example.com/team/linked")
        .expect("a link writes");
    let (record_id, payload) = sealed(
        &key,
        RecordKind::Task,
        vec!["tsk_linked".to_string()],
        vec![
            (
                "space_path".to_string(),
                serde_json::json!("git:example.com/team/linked"),
            ),
            ("id".to_string(), serde_json::json!("tsk_linked")),
            ("title".to_string(), serde_json::json!("Linked")),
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
    mount_snapshot(&server, &[(record_id, payload, 1)], 10).await;

    let staged = fetch_and_stage_snapshot(&db, &client(&server), &key, USER)
        .await
        .expect("a linked record-id scope stages");
    assert_eq!(staged.records.len(), 1);
}

#[tokio::test]
async fn a_transport_failure_is_not_snapshot_incomplete() {
    let server = MockServer::start().await;
    let key = key();
    let (_dir, db) = fresh();
    Mock::given(method("POST"))
        .and(path("/v1/sync/snapshots"))
        .respond_with(ResponseTemplate::new(500).set_body_string("transport failure"))
        .mount(&server)
        .await;

    let result = replace_corpus(&db, &client(&server), USER, key).await;
    assert!(
        !matches!(result, Err(ReplaceError::SnapshotIncomplete(_))),
        "transport failures must not be reported as incomplete snapshots"
    );
}
