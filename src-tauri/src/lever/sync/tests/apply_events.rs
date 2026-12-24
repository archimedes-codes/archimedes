//! The `lever-sync-applied` payload's tests.
//!
//! These cases are attached to `apply.rs` by `#[path]` so the event's subject stays
//! separate from the write-back tests and the latter remains below the test-file gate.

use base64::Engine as _;
use rand::Rng as _;

use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::schema::RecordKind;
use crate::lever::sync::apply::{apply_pulled, apply_pulled_version_checked};
use crate::lever::sync::events::{LeverSyncApplied, SyncEventSink};
use crate::lever::sync::seal::CorpusRow;
use crate::storage::Db;
use std::sync::Mutex;

const USER: &str = "user-0123456789abcdef";
const SPACE: &str = "/home/tester/Coding/lever-apply-events-fixture";

#[derive(Default)]
struct RecordingSink {
    events: Mutex<Vec<LeverSyncApplied>>,
}

impl SyncEventSink for RecordingSink {
    fn emit_applied(&self, payload: LeverSyncApplied) {
        self.events
            .lock()
            .expect("the recording sink lock")
            .push(payload);
    }
}

fn test_key() -> [u8; VAULT_KEY_SIZE] {
    let mut key = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("sync-apply-events-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

fn sealed(
    key: &[u8; VAULT_KEY_SIZE],
    kind: RecordKind,
    components: Vec<String>,
    cells: Vec<(String, serde_json::Value)>,
) -> crate::lever::client::types::PulledRecord {
    let row = CorpusRow::of(kind, components, cells);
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

#[test]
fn applied_event_payload_uses_camel_case_and_tracks_each_domain() {
    let event = LeverSyncApplied {
        space_paths: vec![SPACE.to_string()],
        tasks: true,
        workflows: true,
    };
    assert_eq!(
        serde_json::to_value(event).expect("the event serialises"),
        serde_json::json!({
            "spacePaths": [SPACE],
            "tasks": true,
            "workflows": true,
        })
    );
}

#[test]
fn a_pulled_stage_reports_its_space_and_both_domains() {
    let (_dir, db) = fresh();
    let key = test_key();
    let stage_cells = vec![
        ("space_path".to_string(), serde_json::json!(SPACE)),
        ("slug".to_string(), serde_json::json!("pulled")),
        ("label".to_string(), serde_json::json!("Pulled stage")),
        ("on_enter".to_string(), serde_json::Value::Null),
        ("on_enter_skill".to_string(), serde_json::Value::Null),
        ("next_slugs".to_string(), serde_json::Value::Null),
        ("next_outcomes".to_string(), serde_json::Value::Null),
        ("auto".to_string(), serde_json::json!(0)),
        ("prompt_prefix".to_string(), serde_json::Value::Null),
        ("position_x".to_string(), serde_json::Value::Null),
        ("position_y".to_string(), serde_json::Value::Null),
    ];
    let record = sealed(
        &key,
        RecordKind::Stage,
        vec![SPACE.to_string(), "pulled".to_string()],
        stage_cells,
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
    assert_eq!(outcome.applied, 1);
    assert_eq!(outcome.affected_spaces, vec![SPACE.to_string()]);
    assert!(outcome.tasks_changed);
    assert!(outcome.workflows_changed);
    assert_eq!(
        outcome.applied_event().expect("a write emits an event"),
        LeverSyncApplied {
            space_paths: vec![SPACE.to_string()],
            tasks: true,
            workflows: true,
        }
    );
}

#[test]
fn pull_acknowledgement_preserves_a_newer_local_delete() {
    let (_dir, db) = fresh();
    let key = test_key();
    let stage_cells = vec![
        ("space_path".to_string(), serde_json::json!(SPACE)),
        ("slug".to_string(), serde_json::json!("pulled")),
        ("label".to_string(), serde_json::json!("Pulled stage")),
        ("on_enter".to_string(), serde_json::Value::Null),
        ("on_enter_skill".to_string(), serde_json::Value::Null),
        ("next_slugs".to_string(), serde_json::Value::Null),
        ("next_outcomes".to_string(), serde_json::Value::Null),
        ("auto".to_string(), serde_json::json!(0)),
        ("prompt_prefix".to_string(), serde_json::Value::Null),
        ("position_x".to_string(), serde_json::Value::Null),
        ("position_y".to_string(), serde_json::Value::Null),
    ];
    let record = sealed(
        &key,
        RecordKind::Stage,
        vec![SPACE.to_string(), "pulled".to_string()],
        stage_cells,
    );
    db.create_stage(SPACE, "pulled", "Local stage", None)
        .expect("the local stage writes");
    let snapshot = db.take_dirty_snapshot().expect("the snapshot reads");
    assert!(
        !snapshot.is_empty(),
        "the fixture starts with a local marker"
    );

    let mut conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    let tx = conn.transaction().expect("a transaction for the marker");
    Db::mark_tombstone_many_on(
        &tx,
        &[crate::storage::LeverMarker::of(
            &record.record_id,
            RecordKind::Stage,
        )],
    )
    .expect("a newer local delete writes during the pull");
    tx.commit().expect("the marker commits");

    apply_pulled_version_checked(&db, USER, &key, std::slice::from_ref(&record), &snapshot)
        .expect("the pulled record applies");
    let active = db.take_dirty_snapshot().expect("the queue reads");
    assert!(
        active
            .iter()
            .any(|entry| entry.record_id == record.record_id && entry.deleted),
        "the newer tombstone survives acknowledgement of the older snapshot: {active:?}"
    );
}

#[test]
fn a_pulled_task_artifact_resolves_its_parent_space() {
    let (_dir, db) = fresh();
    let key = test_key();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(SPACE, "Local card", None, Some("todo"))
        .expect("a task writes");
    let artifact_cells = vec![
        ("task_id".to_string(), serde_json::json!(card.id)),
        ("key".to_string(), serde_json::json!("plan")),
        ("markdown".to_string(), serde_json::json!("# Plan")),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        (
            "updated_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
    ];
    let record = sealed(
        &key,
        RecordKind::TaskArtifact,
        vec!["".to_string(), card.id, "plan".to_string()],
        artifact_cells,
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
    assert_eq!(outcome.applied, 1);
    assert_eq!(outcome.affected_spaces, vec![SPACE.to_string()]);
    assert!(outcome.tasks_changed);
    assert!(!outcome.workflows_changed);
}

#[test]
fn an_empty_apply_emits_no_event() {
    let (_dir, db) = fresh();
    let outcome = apply_pulled(&db, USER, &test_key(), &[]).expect("the apply runs");
    assert!(outcome.applied_event().is_none());
}

#[test]
fn a_tombstone_reports_the_deleted_space_and_domains() {
    let (_dir, db) = fresh();
    let key = test_key();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let record_id = crate::storage::stage_record_id(SPACE, "todo").expect("the stage id");
    let envelope = serde_json::json!({
        "v": crate::lever::schema::PAYLOAD_SCHEMA_VERSION,
        "kind": "stage",
        "session_id": "",
        "row": { "deleted": true },
    });
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &record_id);
    let blob = crate::lever::crypto::seal(&key, &nonce, &aad, envelope.to_string().as_bytes())
        .expect("the fixture seals");
    let record = crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    };
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
    assert_eq!(outcome.deleted, 1);
    assert_eq!(outcome.affected_spaces, vec![SPACE.to_string()]);
    assert!(outcome.tasks_changed);
    assert!(outcome.workflows_changed);
}

#[test]
fn a_pulled_workflow_action_reports_its_row_space_and_only_the_workflows_domain() {
    let (_dir, db) = fresh();
    let key = test_key();
    let cells = vec![
        ("id".to_string(), serde_json::json!("act_pulled_event")),
        ("space_path".to_string(), serde_json::json!(SPACE)),
        ("kind".to_string(), serde_json::json!("sequence")),
        ("label".to_string(), serde_json::json!("Pulled action")),
        ("config_json".to_string(), serde_json::json!("{}")),
        ("position_x".to_string(), serde_json::Value::Null),
        ("position_y".to_string(), serde_json::Value::Null),
    ];
    let record = sealed(
        &key,
        RecordKind::WorkflowAction,
        vec!["act_pulled_event".to_string()],
        cells,
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
    assert_eq!(outcome.applied, 1);
    assert_eq!(outcome.affected_spaces, vec![SPACE.to_string()]);
    assert!(!outcome.tasks_changed);
    assert!(outcome.workflows_changed);
    assert_eq!(
        outcome
            .applied_event()
            .expect("a workflow write emits an event"),
        LeverSyncApplied {
            space_paths: vec![SPACE.to_string()],
            tasks: false,
            workflows: true,
        }
    );
}

#[test]
fn a_pulled_workflow_edge_reports_its_row_space_and_only_the_workflows_domain() {
    let (_dir, db) = fresh();
    let key = test_key();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let cells = vec![
        ("id".to_string(), serde_json::json!("edg_pulled_event")),
        ("space_path".to_string(), serde_json::json!(SPACE)),
        ("source_kind".to_string(), serde_json::json!("stage")),
        ("source_id".to_string(), serde_json::json!("todo")),
        ("source_port".to_string(), serde_json::json!("out")),
        ("target_kind".to_string(), serde_json::json!("stage")),
        ("target_id".to_string(), serde_json::json!("done")),
        ("sort_order".to_string(), serde_json::json!(0)),
        ("auto".to_string(), serde_json::json!(false)),
        ("outcome".to_string(), serde_json::Value::Null),
        ("session_mode".to_string(), serde_json::json!("new")),
    ];
    let record = sealed(
        &key,
        RecordKind::WorkflowEdge,
        vec!["edg_pulled_event".to_string()],
        cells,
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
    assert_eq!(outcome.applied, 1);
    assert_eq!(outcome.affected_spaces, vec![SPACE.to_string()]);
    assert!(!outcome.tasks_changed);
    assert!(outcome.workflows_changed);
    assert_eq!(
        outcome
            .applied_event()
            .expect("a workflow write emits an event"),
        LeverSyncApplied {
            space_paths: vec![SPACE.to_string()],
            tasks: false,
            workflows: true,
        }
    );
}

#[test]
fn workflow_tombstones_keep_the_deleted_row_space_and_only_the_workflows_domain() {
    for (kind, id, table) in [
        (
            RecordKind::WorkflowAction,
            "act_deleted_event",
            "workflow_actions",
        ),
        (
            RecordKind::WorkflowEdge,
            "edg_deleted_event",
            "workflow_edges",
        ),
    ] {
        let (_dir, db) = fresh();
        let key = test_key();
        let record_id = match kind {
            RecordKind::WorkflowAction => {
                crate::storage::workflow_action_record_id(id).expect("the action id builds")
            }
            RecordKind::WorkflowEdge => {
                crate::storage::workflow_edge_record_id(id).expect("the edge id builds")
            }
            _ => unreachable!(),
        };
        {
            let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
            if table == "workflow_actions" {
                conn.execute(
                    "INSERT INTO workflow_actions
                     (id, space_path, kind, label, config_json, position_x, position_y)
                     VALUES (?1, ?2, 'sequence', 'Deleted action', '{}', NULL, NULL)",
                    rusqlite::params![id, SPACE],
                )
                .expect("the action fixture writes");
            } else {
                db.create_stage(SPACE, "todo", "To do", None)
                    .expect("a stage writes");
                conn.execute(
                    "INSERT INTO workflow_edges
                     (id, space_path, source_kind, source_id, source_port, target_kind,
                      target_id, sort_order, auto, outcome, session_mode)
                     VALUES (?1, ?2, 'stage', 'todo', 'out', 'stage', 'done', 0, 0, NULL, 'new')",
                    rusqlite::params![id, SPACE],
                )
                .expect("the edge fixture writes");
            }
        }
        let envelope = serde_json::json!({
            "v": crate::lever::schema::PAYLOAD_SCHEMA_VERSION,
            "kind": kind,
            "session_id": "",
            "row": { "deleted": true },
        });
        let nonce = crate::lever::sync::fresh_nonce();
        let aad = crate::lever::crypto::build_record_aad(USER, &record_id);
        let blob = crate::lever::crypto::seal(&key, &nonce, &aad, envelope.to_string().as_bytes())
            .expect("the fixture seals");
        let record = crate::lever::client::types::PulledRecord {
            record_id,
            payload: base64::engine::general_purpose::STANDARD.encode(blob),
            version: 1,
            updated_at: "2026-12-16T00:00:00Z".to_string(),
        };
        let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
        assert_eq!(outcome.deleted, 1, "{kind:?} tombstone deletes its row");
        assert_eq!(
            outcome.affected_spaces,
            vec![SPACE.to_string()],
            "{kind:?} tombstone must retain the deleted row's space_path"
        );
        assert!(
            !outcome.tasks_changed,
            "{kind:?} is not a tasks-domain change"
        );
        assert!(
            outcome.workflows_changed,
            "{kind:?} is a workflows-domain change"
        );
        assert_eq!(
            outcome.applied_event().expect("a delete emits an event"),
            LeverSyncApplied {
                space_paths: vec![SPACE.to_string()],
                tasks: false,
                workflows: true,
            },
            "{kind:?} tombstone event payload"
        );
    }
}

#[test]
fn the_sink_receives_the_applied_payload_and_empty_cycles_do_not_emit() {
    let sink = RecordingSink::default();
    let event = LeverSyncApplied {
        space_paths: vec![SPACE.to_string()],
        tasks: true,
        workflows: false,
    };
    sink.emit_applied(event.clone());
    assert_eq!(
        sink.events
            .lock()
            .expect("the recording sink lock")
            .as_slice(),
        &[event]
    );

    let (_dir, db) = fresh();
    let outcome = apply_pulled(&db, USER, &test_key(), &[]).expect("the apply runs");
    assert!(outcome.applied_event().is_none());
    assert_eq!(
        sink.events.lock().expect("the recording sink lock").len(),
        1
    );
}
