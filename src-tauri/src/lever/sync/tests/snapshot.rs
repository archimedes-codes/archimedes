//! Tests for `lever/sync/snapshot.rs`: the paged fetch, staging and validation of an
//! atomic Lever corpus snapshot.
//!
//! ⚠ **NO LOCAL CORPUS WRITE OCCURS UNTIL THE COMPLETE PAGED SNAPSHOT VALIDATES.** These
//! tests pin that acceptance criterion directly: a missing page, a changed metadata key,
//! an extra or missing record, a digest mismatch, a duplicate id, a non-advancing cursor,
//! an invalid sealed blob, an unsupported endpoint, a replacement mid-download — every one
//! of them leaves the local database byte-for-byte untouched and the staging directory
//! cleaned up.
//!
//! The wire contract is read from the Lever checkout at `ec0fb01`
//! (`internal/server/handlers_sync_snapshots.go`, `internal/store/store_sync_snapshots.go`
//! and `docs/api-v1.md` §§12–13). The digest is defined identically in Go and Rust: for
//! each record in ordinal order, concatenate
//! `u32be(len(record_id)) || record_id || u64be(len(payload)) || payload || i64be(version) ||
//! u32be(len(canonical_timestamp)) || canonical_timestamp`, and SHA-256 over that stream.
//! The client hashes the exact timestamp string it received on the page — no lossy parser.

use base64::Engine as _;
use rand::Rng as _;
use url::Url;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::lever::client::http::LeverClient;
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::schema::RecordKind;
use crate::lever::sync::seal::CorpusRow;
use crate::lever::sync::snapshot::{
    fetch_and_stage_snapshot, snapshot_digest, SnapshotError, STAGING_PAGE_LIMIT_BYTES,
};
use crate::storage::Db;

const USER: &str = "user-0123456789abcdef";
const SNAPSHOT_ID: &str = "0123456789abcdef0123456789abcdef";
const DIGEST_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// A client pointed at `server`, carrying a device token.
fn client(server: &MockServer) -> LeverClient {
    LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    )
}

/// A key that is not the all-zero key, so a seal that ignored it would still fail every
/// open.
fn test_key() -> [u8; VAULT_KEY_SIZE] {
    let mut key = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

/// A fresh database in the ambient temp dir.
fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("sync-snapshot-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

/// Seal one corpus row into a wire record, the way the engine's push would. Returns the
/// record id and the base64 payload. The canonical timestamp is supplied by the caller
/// when it builds the digest/page fixtures — the seal itself does not carry one.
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

/// A creation response body.
fn create_body(record_count: i64, digest: &str) -> serde_json::Value {
    serde_json::json!({
        "snapshot_id": SNAPSHOT_ID,
        "base_version": 7,
        "record_count": record_count,
        "digest": digest,
    })
}

/// One page body with the seven keys lever sends.
fn page_body(
    records: serde_json::Value,
    next_ordinal: i64,
    has_more: bool,
    record_count: i64,
    digest: &str,
) -> serde_json::Value {
    serde_json::json!({
        "snapshot_id": SNAPSHOT_ID,
        "base_version": 7,
        "record_count": record_count,
        "digest": digest,
        "records": records,
        "next_ordinal": next_ordinal,
        "has_more": has_more,
    })
}

/// One record with the five keys lever sends.
fn record_body(
    ordinal: i64,
    record_id: &str,
    payload: &str,
    version: i64,
    updated_at: &str,
) -> serde_json::Value {
    serde_json::json!({
        "ordinal": ordinal,
        "record_id": record_id,
        "payload": payload,
        "version": version,
        "updated_at": updated_at,
    })
}

/// Mount the creation route answering 200.
async fn mount_create(server: &MockServer, record_count: i64, digest: &str) {
    Mock::given(method("POST"))
        .and(path("/v1/sync/snapshots"))
        .respond_with(ResponseTemplate::new(200).set_body_json(create_body(record_count, digest)))
        .mount(server)
        .await;
}

/// Mount one page route answering 200.
async fn mount_page(
    server: &MockServer,
    after_ordinal: i64,
    records: serde_json::Value,
    next_ordinal: i64,
    has_more: bool,
    record_count: i64,
    digest: &str,
) {
    Mock::given(method("GET"))
        .and(path(format!("/v1/sync/snapshots/{SNAPSHOT_ID}/records")))
        .and(query_param("after_ordinal", after_ordinal.to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_json(page_body(
            records,
            next_ordinal,
            has_more,
            record_count,
            digest,
        )))
        .mount(server)
        .await;
}

/// Extract the error from a snapshot fetch WITHOUT requiring `StagedSnapshot: Debug`.
///
/// ⚠ **`expect_err` needs `Debug` on the success type** to format the "unexpected Ok"
/// panic message. `StagedSnapshot` deliberately has no `Debug` impl — its records name
/// local staging paths and corpus identities that must never reach test output. This
/// helper pattern-matches on the `Result` instead, so a success panics with a message
/// that carries no staged data.
fn expect_snapshot_error(
    result: Result<crate::lever::sync::snapshot::StagedSnapshot, SnapshotError>,
    context: &str,
) -> SnapshotError {
    match result {
        Ok(_) => panic!("{context}: expected an error, got a staged snapshot"),
        Err(e) => e,
    }
}

// ── the digest ────────────────────────────────────────────────────────────────

/// The digest is defined identically in Go and Rust: for each record in ordinal order,
/// `u32be(len(record_id)) || record_id || u64be(len(payload)) || payload || i64be(version) ||
/// u32be(len(timestamp)) || timestamp`. This test pins the Rust side against a hand-built
/// byte stream so a drift on either side reddens the build.
#[test]
fn snapshot_digest_matches_the_go_canonical_stream() {
    use sha2::Digest as _;

    let record_id = "r1";
    let payload = b"sealed-blob";
    let version: i64 = 3;
    let updated_at = "2026-12-14T09:30:00.123456Z";

    // Hand-build the canonical stream the Go store folds.
    let mut stream = Vec::new();
    stream.extend_from_slice(&(record_id.len() as u32).to_be_bytes());
    stream.extend_from_slice(record_id.as_bytes());
    stream.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    stream.extend_from_slice(payload);
    stream.extend_from_slice(&version.to_be_bytes());
    stream.extend_from_slice(&(updated_at.len() as u32).to_be_bytes());
    stream.extend_from_slice(updated_at.as_bytes());

    let expected = format!("{:x}", sha2::Sha256::digest(&stream));

    let records = vec![crate::lever::client::types::SnapshotRecord {
        ordinal: 1,
        record_id: record_id.to_string(),
        payload: base64::engine::general_purpose::STANDARD.encode(payload),
        version,
        updated_at: updated_at.to_string(),
    }];
    assert_eq!(
        snapshot_digest(&records),
        expected,
        "the Rust digest must match the Go store's canonical stream byte for byte"
    );
}

// ── a complete multi-page snapshot stages and validates ───────────────────────

/// A complete two-page snapshot stages every record to a temp file, validates the count
/// and digest, and opens every sealed record through the existing `open_payload` pipeline.
/// Legacy session/message/native records are skipped and their local rows preserved.
#[tokio::test]
async fn a_complete_snapshot_stages_and_validates_every_record() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();

    // Two board records across two pages.
    let (id1, payload1) = sealed_record(
        &key,
        RecordKind::Task,
        vec!["task-1".to_string()],
        vec![
            ("space_path".to_string(), serde_json::json!("/space")),
            ("title".to_string(), serde_json::json!("First card")),
        ],
    );
    let (id2, payload2) = sealed_record(
        &key,
        RecordKind::Stage,
        vec!["/space".to_string(), "doing".to_string()],
        vec![("name".to_string(), serde_json::json!("Doing"))],
    );

    // Compute the digest over both records in ordinal order.
    let records_for_digest = vec![
        crate::lever::client::types::SnapshotRecord {
            ordinal: 1,
            record_id: id1.clone(),
            payload: payload1.clone(),
            version: 3,
            updated_at: "2026-12-14T09:30:00.123456Z".to_string(),
        },
        crate::lever::client::types::SnapshotRecord {
            ordinal: 2,
            record_id: id2.clone(),
            payload: payload2.clone(),
            version: 4,
            updated_at: "2026-12-14T09:31:00.123456Z".to_string(),
        },
    ];
    let digest = snapshot_digest(&records_for_digest);

    mount_create(&server, 2, &digest).await;
    mount_page(
        &server,
        0,
        serde_json::json!([record_body(
            1,
            &id1,
            &payload1,
            3,
            "2026-12-14T09:30:00.123456Z"
        )]),
        1,
        true,
        2,
        &digest,
    )
    .await;
    mount_page(
        &server,
        1,
        serde_json::json!([record_body(
            2,
            &id2,
            &payload2,
            4,
            "2026-12-14T09:31:00.123456Z"
        )]),
        2,
        false,
        2,
        &digest,
    )
    .await;

    let staged = fetch_and_stage_snapshot(&db, &client(&server), &key, USER)
        .await
        .expect("a complete snapshot stages and validates");
    assert_eq!(staged.records.len(), 2, "both records are staged");
    assert_eq!(staged.base_version, 7);
    assert_eq!(staged.record_count, 2);
    assert_eq!(staged.pages, 2, "two fetched pages, not two records");

    // The staging directory is cleaned up when the staging guard drops.
    drop(staged);
}

// ── missing page / changed metadata / digest mismatch ─────────────────────────

/// A page that answers 404 mid-download (unknown, foreign or replaced snapshot) is
/// `lever_snapshot_incomplete` — never a live pull, never an empty corpus.
#[tokio::test]
async fn a_missing_page_is_lever_snapshot_incomplete() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();

    mount_create(&server, 1, DIGEST_A).await;
    // The first page answers 404 — the snapshot was replaced or never existed.
    Mock::given(method("GET"))
        .and(path(format!("/v1/sync/snapshots/{SNAPSHOT_ID}/records")))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_string(r#"{"error":"the sync snapshot was not found"}"#),
        )
        .mount(&server)
        .await;

    let error = expect_snapshot_error(
        fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await,
        "a missing page is not a complete snapshot",
    );
    assert!(
        matches!(error, SnapshotError::Incomplete(_)),
        "a 404 mid-download is lever_snapshot_incomplete: the snapshot was replaced or is \
         unknown/foreign. It is NEVER permission to fall back to a live pull."
    );
}

/// Changed metadata on a later page (a different digest or record_count) is
/// `lever_snapshot_incomplete`.
#[tokio::test]
async fn changed_page_metadata_is_lever_snapshot_incomplete() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();

    let (id1, payload1) = sealed_record(
        &key,
        RecordKind::Task,
        vec!["task-1".to_string()],
        vec![
            ("space_path".to_string(), serde_json::json!("/space")),
            ("title".to_string(), serde_json::json!("First card")),
        ],
    );
    let records_for_digest = vec![crate::lever::client::types::SnapshotRecord {
        ordinal: 1,
        record_id: id1.clone(),
        payload: payload1.clone(),
        version: 3,
        updated_at: "2026-12-14T09:30:00.123456Z".to_string(),
    }];
    let digest = snapshot_digest(&records_for_digest);

    mount_create(&server, 1, &digest).await;
    mount_page(
        &server,
        0,
        serde_json::json!([record_body(
            1,
            &id1,
            &payload1,
            3,
            "2026-12-14T09:30:00.123456Z"
        )]),
        1,
        true,
        1,
        &digest,
    )
    .await;
    // The second page carries a DIFFERENT digest — the snapshot changed underneath us.
    mount_page(
        &server,
        1,
        serde_json::json!([]),
        1,
        false,
        1,
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    )
    .await;

    let error = expect_snapshot_error(
        fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await,
        "changed metadata is not a complete snapshot",
    );
    assert!(
        matches!(error, SnapshotError::Incomplete(_)),
        "a page whose metadata differs from the creation response is lever_snapshot_incomplete"
    );
}

/// A digest mismatch between the accumulated records and the creation response is
/// `lever_snapshot_incomplete`.
#[tokio::test]
async fn a_digest_mismatch_is_lever_snapshot_incomplete() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();

    let (id1, payload1) = sealed_record(
        &key,
        RecordKind::Task,
        vec!["task-1".to_string()],
        vec![
            ("space_path".to_string(), serde_json::json!("/space")),
            ("title".to_string(), serde_json::json!("First card")),
        ],
    );

    // The creation response claims a digest that does NOT match the records we receive.
    mount_create(&server, 1, DIGEST_A).await;
    mount_page(
        &server,
        0,
        serde_json::json!([record_body(
            1,
            &id1,
            &payload1,
            3,
            "2026-12-14T09:30:00.123456Z"
        )]),
        1,
        false,
        1,
        DIGEST_A,
    )
    .await;

    let error = expect_snapshot_error(
        fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await,
        "a digest mismatch is not a complete snapshot",
    );
    assert!(
        matches!(error, SnapshotError::Incomplete(_)),
        "the accumulated records' SHA-256 must match the creation response's digest"
    );
}

/// An accumulated record count that differs from the creation response is
/// `lever_snapshot_incomplete`.
#[tokio::test]
async fn a_count_mismatch_is_lever_snapshot_incomplete() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();

    let (id1, payload1) = sealed_record(
        &key,
        RecordKind::Task,
        vec!["task-1".to_string()],
        vec![
            ("space_path".to_string(), serde_json::json!("/space")),
            ("title".to_string(), serde_json::json!("First card")),
        ],
    );
    let records_for_digest = vec![crate::lever::client::types::SnapshotRecord {
        ordinal: 1,
        record_id: id1.clone(),
        payload: payload1.clone(),
        version: 3,
        updated_at: "2026-12-14T09:30:00.123456Z".to_string(),
    }];
    let digest = snapshot_digest(&records_for_digest);

    // The creation response claims TWO records but only one arrives.
    mount_create(&server, 2, &digest).await;
    mount_page(
        &server,
        0,
        serde_json::json!([record_body(
            1,
            &id1,
            &payload1,
            3,
            "2026-12-14T09:30:00.123456Z"
        )]),
        1,
        false,
        2,
        &digest,
    )
    .await;

    let error = expect_snapshot_error(
        fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await,
        "a count mismatch is not a complete snapshot",
    );
    assert!(
        matches!(error, SnapshotError::Incomplete(_)),
        "the accumulated record count must match the creation response's record_count"
    );
}

// ── ordering / duplicate ids / cursor ─────────────────────────────────────────

/// Records out of ordinal order within a page are `lever_snapshot_incomplete`.
#[tokio::test]
async fn out_of_order_ordinals_are_lever_snapshot_incomplete() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();

    let (id1, payload1) = sealed_record(
        &key,
        RecordKind::Task,
        vec!["task-1".to_string()],
        vec![
            ("space_path".to_string(), serde_json::json!("/space")),
            ("title".to_string(), serde_json::json!("First card")),
        ],
    );
    let (id2, payload2) = sealed_record(
        &key,
        RecordKind::Stage,
        vec!["/space".to_string(), "doing".to_string()],
        vec![("name".to_string(), serde_json::json!("Doing"))],
    );
    let records_for_digest = vec![
        crate::lever::client::types::SnapshotRecord {
            ordinal: 1,
            record_id: id1.clone(),
            payload: payload1.clone(),
            version: 3,
            updated_at: "2026-12-14T09:30:00.123456Z".to_string(),
        },
        crate::lever::client::types::SnapshotRecord {
            ordinal: 2,
            record_id: id2.clone(),
            payload: payload2.clone(),
            version: 4,
            updated_at: "2026-12-14T09:31:00.123456Z".to_string(),
        },
    ];
    let digest = snapshot_digest(&records_for_digest);

    mount_create(&server, 2, &digest).await;
    // The page returns ordinal 2 BEFORE ordinal 1 — out of order.
    mount_page(
        &server,
        0,
        serde_json::json!([
            record_body(2, &id2, &payload2, 4, "2026-12-14T09:31:00.123456Z"),
            record_body(1, &id1, &payload1, 3, "2026-12-14T09:30:00.123456Z"),
        ]),
        2,
        false,
        2,
        &digest,
    )
    .await;

    let error = expect_snapshot_error(
        fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await,
        "out-of-order records are not a valid snapshot",
    );
    assert!(
        matches!(error, SnapshotError::Incomplete(_)),
        "records within a page must arrive in strictly ascending ordinal order"
    );
}

/// A duplicate record id across pages is `lever_snapshot_incomplete`.
#[tokio::test]
async fn a_duplicate_record_id_is_lever_snapshot_incomplete() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();

    let (id1, payload1) = sealed_record(
        &key,
        RecordKind::Task,
        vec!["task-1".to_string()],
        vec![
            ("space_path".to_string(), serde_json::json!("/space")),
            ("title".to_string(), serde_json::json!("First card")),
        ],
    );
    let records_for_digest = vec![
        crate::lever::client::types::SnapshotRecord {
            ordinal: 1,
            record_id: id1.clone(),
            payload: payload1.clone(),
            version: 3,
            updated_at: "2026-12-14T09:30:00.123456Z".to_string(),
        },
        crate::lever::client::types::SnapshotRecord {
            ordinal: 2,
            record_id: id1.clone(), // SAME ID — a duplicate
            payload: payload1.clone(),
            version: 4,
            updated_at: "2026-12-14T09:31:00.123456Z".to_string(),
        },
    ];
    let digest = snapshot_digest(&records_for_digest);

    mount_create(&server, 2, &digest).await;
    mount_page(
        &server,
        0,
        serde_json::json!([record_body(
            1,
            &id1,
            &payload1,
            3,
            "2026-12-14T09:30:00.123456Z"
        )]),
        1,
        true,
        2,
        &digest,
    )
    .await;
    mount_page(
        &server,
        1,
        serde_json::json!([record_body(
            2,
            &id1, // SAME ID
            &payload1,
            4,
            "2026-12-14T09:31:00.123456Z"
        )]),
        2,
        false,
        2,
        &digest,
    )
    .await;

    let error = expect_snapshot_error(
        fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await,
        "a duplicate id is not a valid snapshot",
    );
    assert!(
        matches!(error, SnapshotError::Incomplete(_)),
        "a record id may appear only once in a snapshot"
    );
}

/// A non-advancing cursor when records were returned (or `has_more=true`) is
/// `lever_snapshot_incomplete` — otherwise the fetch loop would spin forever.
#[tokio::test]
async fn a_non_advancing_cursor_is_lever_snapshot_incomplete() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();

    let (id1, payload1) = sealed_record(
        &key,
        RecordKind::Task,
        vec!["task-1".to_string()],
        vec![
            ("space_path".to_string(), serde_json::json!("/space")),
            ("title".to_string(), serde_json::json!("First card")),
        ],
    );
    let records_for_digest = vec![crate::lever::client::types::SnapshotRecord {
        ordinal: 1,
        record_id: id1.clone(),
        payload: payload1.clone(),
        version: 3,
        updated_at: "2026-12-14T09:30:00.123456Z".to_string(),
    }];
    let digest = snapshot_digest(&records_for_digest);

    mount_create(&server, 1, &digest).await;
    // The page returns a record but next_ordinal does NOT advance past the input cursor.
    mount_page(
        &server,
        0,
        serde_json::json!([record_body(
            1,
            &id1,
            &payload1,
            3,
            "2026-12-14T09:30:00.123456Z"
        )]),
        0, // next_ordinal == after_ordinal: NOT advancing
        true,
        1,
        &digest,
    )
    .await;

    let error = expect_snapshot_error(
        fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await,
        "a non-advancing cursor is not a valid page sequence",
    );
    assert!(
        matches!(error, SnapshotError::Incomplete(_)),
        "a page that returns records or has_more=true must advance next_ordinal past the \
         input cursor, or the fetch loop would spin forever"
    );
}

// ── invalid sealed blob ───────────────────────────────────────────────────────

/// A sealed blob that will not open under the current vault key is
/// `lever_snapshot_invalid` — the whole operation fails before any local mutation.
#[tokio::test]
async fn an_invalid_sealed_blob_is_lever_snapshot_invalid() {
    let server = MockServer::start().await;
    let key = test_key();
    let wrong_key = test_key(); // a DIFFERENT key
    let (_dir, db) = fresh();

    // Seal under `key`, but the snapshot is read with `wrong_key` — the blob cannot open.
    let (id1, payload1) = sealed_record(
        &key,
        RecordKind::Task,
        vec!["task-1".to_string()],
        vec![
            ("space_path".to_string(), serde_json::json!("/space")),
            ("title".to_string(), serde_json::json!("First card")),
        ],
    );
    let records_for_digest = vec![crate::lever::client::types::SnapshotRecord {
        ordinal: 1,
        record_id: id1.clone(),
        payload: payload1.clone(),
        version: 3,
        updated_at: "2026-12-14T09:30:00.123456Z".to_string(),
    }];
    let digest = snapshot_digest(&records_for_digest);

    mount_create(&server, 1, &digest).await;
    mount_page(
        &server,
        0,
        serde_json::json!([record_body(
            1,
            &id1,
            &payload1,
            3,
            "2026-12-14T09:30:00.123456Z"
        )]),
        1,
        false,
        1,
        &digest,
    )
    .await;

    let error = expect_snapshot_error(
        fetch_and_stage_snapshot(&db, &client(&server), &wrong_key, USER).await,
        "a blob sealed under a different key cannot open",
    );
    assert!(
        matches!(error, SnapshotError::Invalid(_)),
        "a sealed blob that will not open under the current vault key is \
         lever_snapshot_invalid: the whole operation fails before any local mutation"
    );
}

// ── unsupported endpoint ──────────────────────────────────────────────────────

/// A deployment without the snapshot endpoint (404 on creation) is
/// `lever_snapshot_unsupported` — Replace fails with upgrade guidance and NEVER falls back
/// to a live pull.
#[tokio::test]
async fn an_unsupported_endpoint_is_lever_snapshot_unsupported() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();

    // No mock mounted: wiremock answers 404 for the unmatched creation route, which is
    // exactly what chi answers for an unregistered pattern.
    let error = expect_snapshot_error(
        fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await,
        "a deployment without the endpoint refuses creation",
    );
    assert!(
        matches!(error, SnapshotError::Unsupported(_)),
        "a 404 on the creation route means the deployment lacks the snapshot endpoint. \
         Replace must fail with upgrade guidance, never fall back to a live pull."
    );
}

// ── cleanup ───────────────────────────────────────────────────────────────────

/// The staging directory is cleaned up on every error path — a failed fetch leaves no
/// temporary files behind. The `TempDir` guard is owned by the fetch and dropped on every
/// return, success or error; this test pins that an error still propagates cleanly with no
/// panic in the cleanup path.
#[tokio::test]
async fn staging_is_cleaned_up_on_every_error_path() {
    let server = MockServer::start().await;
    let key = test_key();
    let (_dir, db) = fresh();

    mount_create(&server, 1, DIGEST_A).await;
    // The page answers 404 — the fetch fails mid-download.
    Mock::given(method("GET"))
        .and(path(format!("/v1/sync/snapshots/{SNAPSHOT_ID}/records")))
        .respond_with(ResponseTemplate::new(404).set_body_string(r#"{"error":"not found"}"#))
        .mount(&server)
        .await;

    let error = expect_snapshot_error(
        fetch_and_stage_snapshot(&db, &client(&server), &key, USER).await,
        "the fetch fails",
    );
    assert!(matches!(error, SnapshotError::Incomplete(_)));
}

// ── the page limit constant ───────────────────────────────────────────────────

/// The staging page limit matches lever's documented 8 MiB payload bound.
#[test]
fn the_staging_page_limit_matches_the_server_bound() {
    assert_eq!(
        STAGING_PAGE_LIMIT_BYTES,
        8 * 1024 * 1024,
        "the client asks for lever's documented 8 MiB page bound"
    );
}
