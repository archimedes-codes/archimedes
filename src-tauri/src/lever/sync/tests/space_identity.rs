//! Cross-PC Space identity at the sync boundary.

use base64::Engine as _;
use rand::Rng as _;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::lever::client::http::LeverClient;
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::ids;
use crate::lever::schema::RecordKind;
use crate::lever::sync::apply::apply_pulled;
use crate::lever::sync::engine::SyncEngine;
use crate::lever::sync::seal::CorpusRow;
use crate::storage::Db;

const USER: &str = "user-0123456789abcdef";
const SYNC_KEY: &str = "git:example.com/team/shared";

fn test_key() -> [u8; VAULT_KEY_SIZE] {
    let mut key = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("sync-space-remap-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

fn client(server: &MockServer) -> LeverClient {
    LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    )
}

async fn sync_server(records: serde_json::Value) -> MockServer {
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
            "records": records, "next_cursor": 1, "truncated": false,
        })))
        .mount(&server)
        .await;
    server
}

fn sealed(
    key: &[u8; VAULT_KEY_SIZE],
    kind: RecordKind,
    components: Vec<String>,
    cells: Vec<(String, serde_json::Value)>,
) -> crate::lever::client::types::PulledRecord {
    let row = CorpusRow::of(kind, components, cells);
    let record_id = row.record_id().expect("the fixture row yields an id");
    sealed_with_id(key, kind, record_id, row.cells().to_vec())
}

fn sealed_with_id(
    key: &[u8; VAULT_KEY_SIZE],
    kind: RecordKind,
    record_id: String,
    cells: Vec<(String, serde_json::Value)>,
) -> crate::lever::client::types::PulledRecord {
    let envelope = serde_json::json!({
        "v": 1,
        "kind": kind,
        "session_id": "",
        "row": cells
            .into_iter()
            .collect::<serde_json::Map<String, serde_json::Value>>(),
    });
    let plaintext = serde_json::to_vec(&envelope).expect("the fixture envelope serialises");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &record_id);
    let payload =
        crate::lever::crypto::seal(key, &nonce, &aad, &plaintext).expect("the fixture seals");
    crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(payload),
        version: 1,
        updated_at: "2026-12-24T00:00:00Z".to_string(),
    }
}

fn canonical_path(path: &std::path::Path) -> String {
    std::fs::canonicalize(path)
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| path.to_string_lossy().into_owned())
}

fn linked_space(db: &Db, path: &std::path::Path) -> String {
    let path = path.to_string_lossy().into_owned();
    db.upsert_space(&path, false).expect("receiver Space");
    db.set_space_sync_key(&path, SYNC_KEY)
        .expect("link receiver");
    // Return the STORED canonical key (what `spaces.path` holds after
    // `upsert_space`'s `space_key` canonicalization), not the raw input.
    // Callers that feed this to APIs keyed by the stored path (stages, tasks,
    // remote links, reorder) must use the canonical form on every platform.
    std::fs::canonicalize(&path)
        .map(|c| c.display().to_string())
        .unwrap_or(path)
}

fn portable_cells(space_path: &str) -> Vec<(String, serde_json::Value)> {
    portable_cells_with_key(space_path, SYNC_KEY)
}

fn portable_cells_with_key(space_path: &str, sync_key: &str) -> Vec<(String, serde_json::Value)> {
    vec![
        ("space_path".to_string(), serde_json::json!(space_path)),
        ("space_sync_key".to_string(), serde_json::json!(sync_key)),
        ("slug".to_string(), serde_json::json!("todo")),
        ("label".to_string(), serde_json::json!("To do")),
    ]
}

#[test]
fn a_pulled_sync_key_remaps_the_space_and_parks_until_linked() {
    let (dir, receiver) = fresh();
    let sender_path = dir.path().join("sender-checkout");
    let receiver_path = dir.path().join("receiver-checkout");
    std::fs::create_dir_all(&sender_path).expect("sender folder");
    std::fs::create_dir_all(&receiver_path).expect("receiver folder");
    let sender_path = sender_path.to_string_lossy().into_owned();
    let receiver_path = linked_space(&receiver, &receiver_path);

    let key = test_key();
    let record = sealed(
        &key,
        RecordKind::Stage,
        vec![SYNC_KEY.to_string(), "todo".to_string()],
        portable_cells(&sender_path),
    );

    let outcome =
        apply_pulled(&receiver, USER, &key, std::slice::from_ref(&record)).expect("apply");
    assert_eq!(outcome.applied, 1);
    assert!(receiver
        .list_stages(&receiver_path)
        .expect("stages")
        .iter()
        .any(|stage| stage.slug == "todo"));

    let (_other_dir, unlinked) = fresh();
    let outcome = apply_pulled(&unlinked, USER, &key, &[record]).expect("park");
    assert_eq!(outcome.applied, 0);
    assert_eq!(outcome.skipped, 1);
    assert!(unlinked
        .list_spaces()
        .expect("spaces")
        .iter()
        .all(|space| space.path != sender_path));
}

#[test]
fn custom_keys_remap_without_prefix_guessing() {
    let (dir, db) = fresh();
    let local = dir.path().join("custom-key-remap");
    std::fs::create_dir_all(&local).expect("local checkout");
    let local = canonical_path(&local);
    db.upsert_space(&local, false).expect("space row");
    db.set_space_sync_key(&local, "team/custom-key")
        .expect("explicit custom link");

    let key = test_key();
    let record = sealed(
        &key,
        RecordKind::Stage,
        vec!["team/custom-key".to_string(), "todo".to_string()],
        portable_cells_with_key("C:\\Users\\alice\\remote", "team/custom-key"),
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("custom apply");
    assert_eq!(outcome.applied, 1);
    assert!(db
        .list_stages(&local)
        .expect("stages")
        .iter()
        .any(|s| s.slug == "todo"));
}

#[test]
fn record_id_only_portable_rows_remap_when_the_payload_omits_the_key() {
    let (dir, db) = fresh();
    let local = dir.path().join("record-id-only");
    std::fs::create_dir_all(&local).expect("local checkout");
    let local = canonical_path(&local);
    db.upsert_space(&local, false).expect("space row");
    db.set_space_sync_key(&local, "record-id-only-key")
        .expect("explicit link");

    let key = test_key();
    let stage_record = sealed(
        &key,
        RecordKind::Stage,
        vec!["record-id-only-key".to_string(), "todo".to_string()],
        vec![
            ("slug".to_string(), serde_json::json!("todo")),
            ("label".to_string(), serde_json::json!("To do")),
        ],
    );
    assert_eq!(
        apply_pulled(&db, USER, &key, &[stage_record])
            .expect("stage apply")
            .applied,
        1
    );
    assert_eq!(db.list_stages(&local).expect("stages").len(), 1);

    let task_record = sealed_with_id(
        &key,
        RecordKind::Task,
        ids::record_id(
            RecordKind::Task,
            &["record-id-only-key", "tsk_record_id_only"],
        )
        .expect("record id"),
        vec![
            ("id".to_string(), serde_json::json!("tsk_record_id_only")),
            ("title".to_string(), serde_json::json!("Portable card")),
            ("stage_slug".to_string(), serde_json::json!("todo")),
            (
                "created_at".to_string(),
                serde_json::json!(1_700_000_000_000i64),
            ),
            (
                "updated_at".to_string(),
                serde_json::json!(1_700_000_000_000i64),
            ),
        ],
    );
    assert_eq!(
        apply_pulled(&db, USER, &key, &[task_record])
            .expect("task apply")
            .applied,
        1
    );
    assert_eq!(
        db.get_task("tsk_record_id_only")
            .expect("task")
            .expect("local task")
            .space_path,
        local
    );
}

#[test]
fn unlinked_record_id_only_rows_park_without_guessing_a_path() {
    let (_dir, db) = fresh();
    let key = test_key();
    let record = sealed(
        &key,
        RecordKind::Stage,
        vec!["unlinked-record-id-key".to_string(), "todo".to_string()],
        vec![
            ("slug".to_string(), serde_json::json!("todo")),
            ("label".to_string(), serde_json::json!("To do")),
        ],
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("unlinked apply");
    assert_eq!(outcome.skipped, 1);
    assert_eq!(db.parked_count().expect("park count"), 1);
}

#[test]
fn legacy_raw_space_rows_keep_their_existing_apply_behavior() {
    let (_dir, db) = fresh();
    let key = test_key();
    let space = "/home/tester/Coding/legacy-raw-space";
    let record = sealed(
        &key,
        RecordKind::Stage,
        vec![space.to_string(), "todo".to_string()],
        vec![
            ("space_path".to_string(), serde_json::json!(space)),
            ("slug".to_string(), serde_json::json!("todo")),
            ("label".to_string(), serde_json::json!("To do")),
        ],
    );

    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("legacy apply");
    assert_eq!(outcome.applied, 1);
    assert_eq!(db.list_stages(space).expect("stages").len(), 1);
}

#[tokio::test]
async fn dirty_push_uses_the_same_portable_ids_as_a_seed() {
    let server = sync_server(serde_json::json!([])).await;
    let (dir, db) = fresh();
    let space = dir.path().join("dirty-checkout");
    std::fs::create_dir_all(&space).expect("checkout");
    let space = linked_space(&db, &space);
    db.create_stage(&space, "todo", "To do", None)
        .expect("stage");
    let key = test_key();
    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, key);

    let mut walk = crate::lever::sync::walk::CorpusWalk::new(&db, 100);
    let seed_row = loop {
        let page = walk.next().expect("walk").expect("seed rows");
        if let Some(row) = page
            .iter()
            .find(|row| row.kind() == RecordKind::Stage && row.cell_text("slug") == Some("todo"))
        {
            break row.clone();
        }
    };
    let seeded = engine.seal_row(&seed_row).expect("seed seal");
    engine.sync_once().await.expect("dirty cycle");
    let requests = server.received_requests().await.expect("requests");
    let pushed: Vec<String> = requests
        .iter()
        .filter(|request| request.method.as_str() == "POST")
        .flat_map(|request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).expect("json");
            body.as_array()
                .expect("array")
                .iter()
                .map(|record| record["record_id"].as_str().expect("id").to_string())
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        pushed.contains(&seeded.record_id),
        "dirty push used the seed ID: {pushed:?}"
    );
    assert!(db.take_dirty_entries(100).expect("queue").is_empty());
}

#[tokio::test]
async fn seed_and_dirty_push_use_the_same_portable_ids_and_payloads() {
    let server = sync_server(serde_json::json!([])).await;
    let (dir, db) = fresh();
    let space = dir.path().join("checkout");
    std::fs::create_dir_all(&space).expect("checkout");
    let space = linked_space(&db, &space);
    db.create_stage(&space, "todo", "To do", None)
        .expect("stage");
    let task = db
        .create_task(&space, "Portable card", None, Some("todo"))
        .expect("task");
    db.write_artifact(&task.id, "plan", "# Plan")
        .expect("artifact");
    let key = test_key();
    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, key);

    let seeded_row = {
        let mut found = None;
        let mut walk = crate::lever::sync::walk::CorpusWalk::new(&db, 100);
        while let Some(page) = walk.next().expect("walk") {
            if let Some(row) = page.iter().find(|row| {
                row.kind() == RecordKind::Stage && row.cell_text("slug") == Some("todo")
            }) {
                found = Some(row.clone());
                break;
            }
        }
        found.expect("the todo stage is in the corpus walk")
    };
    let seeded = engine.seal_row(&seeded_row).expect("seed seal");
    let dirty = db
        .take_dirty_entries(100)
        .expect("dirty queue")
        .into_iter()
        .find(|entry| entry.kind == RecordKind::Stage)
        .expect("stage marker");
    let parts = ids::split_record_id(&dirty.record_id).expect("dirty id");
    let cells = crate::lever::sync::dirty_cells::cells_for(&db, 100, dirty.kind, &parts)
        .expect("dirty cells")
        .expect("stage row");
    let dirty_row = CorpusRow::of(dirty.kind, parts.components.clone(), cells);
    let dirty_sealed = engine.seal_row(&dirty_row).expect("dirty seal");

    assert_eq!(seeded.record_id, dirty_sealed.record_id);
    let seed_blob = seeded.payload.clone();
    let dirty_blob = dirty_sealed.payload.clone();
    let seed_open = crate::lever::sync::open_payload(USER, &seeded.record_id, &key, &seed_blob)
        .expect("seed opens");
    let dirty_open =
        crate::lever::sync::open_payload(USER, &dirty_sealed.record_id, &key, &dirty_blob)
            .expect("dirty opens");
    assert_eq!(seed_open.row, dirty_open.row);
    let row = seed_open.row.as_object().expect("row object");
    assert_eq!(
        row.get("space_sync_key").and_then(|v| v.as_str()),
        Some(SYNC_KEY)
    );
    assert_ne!(
        row.get("space_path").and_then(|v| v.as_str()),
        Some(space.as_str()),
        "the local checkout path must not leak into the sealed row"
    );
    assert!(seeded.record_id.contains(SYNC_KEY));
    assert!(!seeded.record_id.contains(&space));
}

#[tokio::test]
async fn a_portable_dirty_marker_reads_the_local_row_and_pushes_portably() {
    let server = sync_server(serde_json::json!([])).await;
    let (dir, db) = fresh();
    let space = dir.path().join("portable-marker");
    std::fs::create_dir_all(&space).expect("checkout");
    let space = linked_space(&db, &space);
    let stage = db
        .create_stage(&space, "todo", "To do", None)
        .expect("stage");
    let raw = crate::storage::stage_record_id(&space, "todo").expect("raw marker");
    let portable = ids::record_id(RecordKind::Stage, &["", SYNC_KEY, "todo"]).expect("portable");
    assert_ne!(raw, portable);
    db.mark_dirty(&crate::storage::LeverMarker::of(
        &portable,
        RecordKind::Stage,
    ))
    .expect("portable marker");
    let key = test_key();
    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, key);
    let mut walk = crate::lever::sync::walk::CorpusWalk::new(&db, 100);
    let seeded = loop {
        let page = walk.next().expect("walk").expect("rows");
        if let Some(row) = page
            .iter()
            .find(|row| row.kind() == RecordKind::Stage && row.cell_text("slug") == Some("todo"))
        {
            break engine.seal_row(row).expect("seed seal");
        }
    };
    engine.sync_once().await.expect("cycle");
    let requests = server.received_requests().await.expect("requests");
    let ids_on_wire: Vec<String> = requests
        .iter()
        .filter(|request| request.method.as_str() == "POST")
        .flat_map(|request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).expect("json");
            body.as_array()
                .expect("array")
                .iter()
                .map(|record| record["record_id"].as_str().expect("id").to_string())
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(ids_on_wire.contains(&seeded.record_id));
    assert_eq!(db.take_dirty_entries(100).expect("queue").len(), 0);
    assert_eq!(stage.slug, "todo");
}

#[tokio::test]
async fn parked_rows_remap_and_drain_after_linking() {
    let (dir, db) = fresh();
    let key = test_key();
    let record = sealed(
        &key,
        RecordKind::Stage,
        vec![SYNC_KEY.to_string(), "todo".to_string()],
        portable_cells("C:\\Users\\alice\\lever"),
    );
    let outcome =
        apply_pulled(&db, USER, &key, std::slice::from_ref(&record)).expect("unlinked pull");
    assert_eq!(outcome.skipped, 1);
    assert_eq!(db.parked_count().expect("park count"), 1);

    let server = sync_server(serde_json::json!([])).await;
    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, key);
    // The first drain must not retire an unlinked-Space row at the parent cap.
    for _ in 0..6 {
        let _ = engine.drain_park().await.expect("unlinked drain");
    }
    assert_eq!(db.parked_count().expect("still parked"), 1);

    let space = dir.path().join("parked-checkout");
    std::fs::create_dir_all(&space).expect("checkout");
    let space = linked_space(&db, &space);
    assert_eq!(
        db.parked_attempts(&record.record_id).expect("attempts"),
        Some(0)
    );
    assert_eq!(engine.drain_park().await.expect("linked drain"), 1);
    assert!(db
        .list_stages(&space)
        .expect("stages")
        .iter()
        .any(|s| s.slug == "todo"));
}

#[tokio::test]
async fn missing_parent_parks_the_payload_identity_and_waits_after_relink() {
    let (dir, db) = fresh();
    let space = dir.path().join("missing-parent-checkout");
    std::fs::create_dir_all(&space).expect("checkout");
    let space = linked_space(&db, &space);
    let key = test_key();
    let record_id = ids::record_id(RecordKind::TaskArtifact, &["", "missing-task", "plan"])
        .expect("artifact id");
    let record = sealed_with_id(
        &key,
        RecordKind::TaskArtifact,
        record_id.clone(),
        vec![
            ("task_id".to_string(), serde_json::json!("missing-task")),
            ("key".to_string(), serde_json::json!("plan")),
            ("markdown".to_string(), serde_json::json!("# Plan")),
            ("created_at".to_string(), serde_json::json!(1)),
            ("updated_at".to_string(), serde_json::json!(1)),
            ("space_sync_key".to_string(), serde_json::json!(SYNC_KEY)),
        ],
    );

    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("missing parent parks");
    assert_eq!(outcome.skipped, 1);
    assert_eq!(
        db.parked_sync_key(&record_id).expect("parked metadata"),
        Some(SYNC_KEY.to_string()),
        "the payload identity survives local remapping"
    );

    db.set_space_sync_key(&space, "different-key")
        .expect("move the local link away from the parked identity");
    let server = sync_server(serde_json::json!([])).await;
    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, key);
    for _ in 0..6 {
        engine.drain_park().await.expect("unlinked drain");
    }
    assert_eq!(
        db.parked_attempts(&record_id).expect("attempts"),
        Some(1),
        "an unlinked portable record waits without spending retries"
    );
}

#[test]
fn payload_only_artifact_tombstone_deletes_on_a_differently_linked_receiver() {
    let (dir, sender) = fresh();
    let local = dir.path().join("sender-artifact");
    std::fs::create_dir_all(&local).expect("sender checkout");
    let local = canonical_path(&local);
    sender.upsert_space(&local, false).expect("sender Space");
    sender
        .set_space_sync_key(&local, "team/artifact-shared")
        .expect("sender link");
    sender
        .create_stage(&local, "todo", "To do", None)
        .expect("stage");
    let task = sender
        .create_task(&local, "Card", None, Some("todo"))
        .expect("task");
    sender
        .write_artifact(&task.id, "plan", "# Plan")
        .expect("artifact");

    let (_other_dir, receiver) = fresh();
    let remote = dir.path().join("receiver-artifact");
    std::fs::create_dir_all(&remote).expect("receiver checkout");
    let remote = canonical_path(&remote);
    receiver
        .upsert_space(&remote, false)
        .expect("receiver Space");
    receiver
        .set_space_sync_key(&remote, "team/artifact-shared")
        .expect("receiver link");
    receiver
        .create_stage(&remote, "todo", "To do", None)
        .expect("stage");
    let remote_task = receiver
        .create_task(&remote, "Card", None, Some("todo"))
        .expect("remote task");
    {
        let conn = rusqlite::Connection::open(receiver.path()).expect("receiver connection");
        conn.execute(
            "UPDATE tasks SET id = ?1 WHERE id = ?2",
            rusqlite::params![task.id, remote_task.id],
        )
        .expect("give both DBs the same task identity");
    }
    receiver
        .write_artifact(&task.id, "plan", "# Plan")
        .expect("remote artifact");

    let key = test_key();
    let record_id = crate::storage::artifact_record_id(&task.id, "plan").expect("artifact id");
    let envelope = serde_json::json!({
        "v": 1,
        "kind": "task_artifact",
        "session_id": "",
        "row": { "deleted": true, "space_sync_key": "team/artifact-shared" },
    });
    let plaintext = serde_json::to_vec(&envelope).expect("envelope");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &record_id);
    let blob = crate::lever::crypto::seal(&key, &nonce, &aad, &plaintext).expect("seal");
    let record = crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-24T00:00:00Z".to_string(),
    };
    let outcome = apply_pulled(&receiver, USER, &key, &[record]).expect("cross-PC delete");
    assert_eq!(outcome.deleted, 1);
    assert!(receiver
        .get_artifact(&task.id, "plan")
        .expect("artifact lookup")
        .is_none());
}

#[tokio::test]
async fn replacing_a_link_leaves_old_key_parked_rows_waiting_without_retrying() {
    let (_dir, db) = fresh();
    let record_id =
        ids::record_id(RecordKind::Stage, &["", "team/old-key", "todo"]).expect("old portable id");
    db.park_with_sync_key(
        &record_id,
        RecordKind::Stage,
        "cGF5bG9hZA==",
        "unlinked",
        Some("team/old-key"),
    )
    .expect("park old key");
    db.bump_parked_attempts(&record_id).expect("bump");
    db.set_space_sync_key("/tmp/space-replaced", "team/new-key")
        .expect("replace link");
    let server = sync_server(serde_json::json!([])).await;
    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, test_key());
    engine.drain_park().await.expect("old key drain");
    assert_eq!(
        db.parked_attempts(&record_id).expect("attempts"),
        Some(2),
        "an unlinked old key waits without spending another retry"
    );
    assert_eq!(db.parked_count().expect("still parked"), 1);
}

#[test]
fn a_pulled_remote_task_link_remaps_through_its_parent_task() {
    let (dir, db) = fresh();
    let local = dir.path().join("remote-link-checkout");
    std::fs::create_dir_all(&local).expect("checkout");
    let local = linked_space(&db, &local);
    db.create_stage(&local, "todo", "To do", None)
        .expect("stage");
    let task = db
        .create_task(&local, "Remote card", None, Some("todo"))
        .expect("task");
    let key = test_key();
    let record_id = ids::record_id(
        RecordKind::RemoteTaskSession,
        &["", &task.id, "device-b", "arch_remote"],
    )
    .expect("remote link id");
    let envelope = serde_json::json!({
        "v": 1,
        "kind": "remote_task_session",
        "session_id": "",
        "row": {
            "task_id": task.id,
            "device_id": "device-b",
            "device_name": "PC B",
            "session_id": "arch_remote",
            "stage_slug": "todo",
            "status": "running",
            "updated_at": 1_700_000_000_000i64
        }
    });
    let plaintext = serde_json::to_vec(&envelope).expect("envelope");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &record_id);
    let blob = crate::lever::crypto::seal(&key, &nonce, &aad, &plaintext).expect("seal");
    let record = crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-24T00:00:00Z".to_string(),
    };

    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("remote link apply");
    assert_eq!(outcome.applied, 1);
    let rows = db
        .list_remote_task_sessions_for_space(&local)
        .expect("remote links");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].task_id, task.id);
    assert_eq!(rows[0].device_id, "device-b");
    assert_eq!(rows[0].session_id, "arch_remote");
}

#[test]
fn a_pulled_remote_task_tombstone_deletes_the_local_link() {
    let (dir, db) = fresh();
    let local = dir.path().join("remote-tombstone-checkout");
    std::fs::create_dir_all(&local).expect("checkout");
    let local = linked_space(&db, &local);
    db.create_stage(&local, "todo", "To do", None)
        .expect("stage");
    let task = db
        .create_task(&local, "Remote card", None, Some("todo"))
        .expect("task");
    db.upsert_remote_task_session(&crate::storage::RemoteTaskSessionRow {
        task_id: task.id.clone(),
        device_id: "device-b".to_string(),
        device_name: "PC B".to_string(),
        session_id: "arch_remote".to_string(),
        stage_slug: Some("todo".to_string()),
        status: "running".to_string(),
        updated_at: 10,
    })
    .expect("remote link");
    let key = test_key();
    let record_id = ids::record_id(
        RecordKind::RemoteTaskSession,
        &["", &task.id, "device-b", "arch_remote"],
    )
    .expect("remote link id");
    let envelope = crate::lever::schema::tombstone(
        RecordKind::RemoteTaskSession,
        &["", &task.id, "device-b", "arch_remote"],
    );
    let plaintext = serde_json::to_vec(&envelope).expect("envelope");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &record_id);
    let blob = crate::lever::crypto::seal(&key, &nonce, &aad, &plaintext).expect("seal");
    let record = crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-24T00:00:00Z".to_string(),
    };

    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("remote tombstone apply");
    assert_eq!(outcome.deleted, 1);
    assert_eq!(outcome.applied, 0);
    assert_eq!(outcome.affected_spaces, vec![local.clone()]);
    assert!(db
        .list_remote_task_sessions_for_space(&local)
        .expect("remote links")
        .is_empty());
}

#[test]
fn payload_only_tombstones_delete_once_and_acknowledge_the_local_marker() {
    let (dir, db) = fresh();
    let local = dir.path().join("payload-tombstone-space");
    std::fs::create_dir_all(&local).expect("local checkout");
    let local = canonical_path(&local);
    db.upsert_space(&local, false).expect("space row");
    db.set_space_sync_key(&local, "custom-payload-tombstone")
        .expect("explicit link");
    db.create_stage(&local, "todo", "To do", None)
        .expect("stage");
    let task = db
        .create_task(&local, "Card", None, Some("todo"))
        .expect("task");
    db.write_artifact(&task.id, "plan", "# Plan")
        .expect("artifact");
    let artifact_id = crate::storage::artifact_record_id(&task.id, "plan").expect("artifact id");
    db.mark_dirty(&crate::storage::LeverMarker::in_space(
        &artifact_id,
        RecordKind::TaskArtifact,
        &local,
    ))
    .expect("local dirty marker");

    let wire_id = artifact_id.clone();
    let key = test_key();
    let envelope = serde_json::json!({
        "v": 1,
        "kind": "task_artifact",
        "session_id": "",
        "row": { "deleted": true, "space_sync_key": "custom-payload-tombstone" },
    });
    let plaintext = serde_json::to_vec(&envelope).expect("envelope");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &wire_id);
    let blob = crate::lever::crypto::seal(&key, &nonce, &aad, &plaintext).expect("seal");
    let record = crate::lever::client::types::PulledRecord {
        record_id: wire_id,
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-24T00:00:00Z".to_string(),
    };
    let outcome =
        apply_pulled(&db, USER, &key, std::slice::from_ref(&record)).expect("payload tombstone");
    assert_eq!(outcome.deleted, 1);
    assert_eq!(outcome.deleted_records, vec![artifact_id.clone()]);
    let remaining = db.take_dirty_entries(100).expect("queue");
    assert!(
        !remaining.iter().any(|entry| entry.record_id == artifact_id),
        "the deleted artifact marker was acknowledged: {remaining:?}"
    );

    let replay = apply_pulled(&db, USER, &key, &[record]).expect("replay");
    assert_eq!(replay.deleted, 0);
}

#[test]
fn portable_tombstones_resolve_the_local_space_and_legacy_ids_still_delete() {
    let (dir, db) = fresh();
    let space = dir.path().join("tombstone-checkout");
    std::fs::create_dir_all(&space).expect("checkout");
    let space = linked_space(&db, &space);
    db.create_stage(&space, "todo", "To do", None)
        .expect("stage");
    let key = test_key();
    let record_id = ids::record_id(RecordKind::Stage, &["", SYNC_KEY, "todo"]).expect("id");
    let envelope = crate::lever::schema::tombstone(RecordKind::Stage, &["", SYNC_KEY, "todo"]);
    let plaintext = serde_json::to_vec(&envelope).expect("envelope");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &record_id);
    let blob = crate::lever::crypto::seal(&key, &nonce, &aad, &plaintext).expect("seal");
    let record = crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-24T00:00:00Z".to_string(),
    };
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("tombstone apply");
    assert_eq!(outcome.deleted, 1);
    assert!(db.list_stages(&space).expect("stages").is_empty());

    let legacy = "/home/tester/Coding/legacy-tombstone-space";
    db.create_stage(legacy, "old", "Old", None)
        .expect("legacy stage");
    let legacy_id = ids::record_id(RecordKind::Stage, &["", legacy, "old"]).expect("legacy id");
    let envelope = crate::lever::schema::tombstone(RecordKind::Stage, &["", legacy, "old"]);
    let plaintext = serde_json::to_vec(&envelope).expect("legacy envelope");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &legacy_id);
    let blob = crate::lever::crypto::seal(&key, &nonce, &aad, &plaintext).expect("legacy seal");
    let record = crate::lever::client::types::PulledRecord {
        record_id: legacy_id,
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-24T00:00:00Z".to_string(),
    };
    assert_eq!(
        apply_pulled(&db, USER, &key, &[record])
            .expect("legacy delete")
            .deleted,
        1
    );
    assert!(db.list_stages(legacy).expect("legacy stages").is_empty());
}

#[tokio::test]
async fn a_parked_tombstone_delete_is_counted_and_emits_a_cycle_refresh() {
    let (dir, db) = fresh();
    let space = dir.path().join("parked-tombstone-checkout");
    std::fs::create_dir_all(&space).expect("checkout");
    let space = linked_space(&db, &space);
    db.create_stage(&space, "todo", "To do", None)
        .expect("stage");
    let local_id = ids::record_id(RecordKind::Stage, &["", &space, "todo"]).expect("local id");
    {
        let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
        let tx = conn.unchecked_transaction().expect("transaction");
        Db::mark_tombstone_many_on(
            &tx,
            &[crate::storage::LeverMarker::in_space(
                &local_id,
                RecordKind::Stage,
                &space,
            )],
        )
        .expect("local tombstone marker");
        tx.commit().expect("commit marker");
    }

    let key = test_key();
    let wire_id = ids::record_id(RecordKind::Stage, &["", SYNC_KEY, "todo"]).expect("wire id");
    let envelope = crate::lever::schema::tombstone(RecordKind::Stage, &["", SYNC_KEY, "todo"]);
    let mut envelope: crate::lever::schema::PayloadEnvelope =
        serde_json::from_slice(&serde_json::to_vec(&envelope).expect("envelope"))
            .expect("typed envelope");
    envelope.row = serde_json::json!({ "deleted": true, "space_sync_key": SYNC_KEY });
    let plaintext = serde_json::to_vec(&envelope).expect("envelope");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &wire_id);
    let blob = crate::lever::crypto::seal(&key, &nonce, &aad, &plaintext).expect("seal");
    let payload = base64::engine::general_purpose::STANDARD.encode(blob);
    db.park(&wire_id, RecordKind::Stage, &payload, "tombstone fixture")
        .expect("park tombstone");

    let server = sync_server(serde_json::json!([])).await;
    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, key);
    let cycle = engine.sync_once().await.expect("the cycle runs");

    assert_eq!(cycle.deleted, 1, "a parked delete is not an applied write");
    assert_eq!(cycle.parked_drained, 0);
    assert!(db.list_stages(&space).expect("stages").is_empty());
    assert_eq!(db.parked_count().expect("park count"), 0);
    assert_eq!(cycle.affected_spaces, vec![space]);
    assert!(cycle.tasks_changed && cycle.workflows_changed);
}
