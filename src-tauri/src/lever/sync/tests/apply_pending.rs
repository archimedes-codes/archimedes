//! Pull pending-change regressions. A queue entry captured before the apply is an
//! unsent local version; neither a live remote row nor a remote tombstone may erase it.

use base64::Engine as _;
use rand::Rng as _;

use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::schema::RecordKind;
use crate::lever::sync::apply::apply_pulled_version_checked_protected;
use crate::lever::sync::seal::CorpusRow;
use crate::storage::{Db, LeverMarker};

const USER: &str = "user-0123456789abcdef";
const SPACE: &str = "/home/tester/Coding/lever-pull-pending";

fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("sync-pull-pending-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

fn key() -> [u8; VAULT_KEY_SIZE] {
    let mut key = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

fn stage_record(
    key: &[u8; VAULT_KEY_SIZE],
    label: &str,
    deleted: bool,
) -> crate::lever::client::types::PulledRecord {
    let cells = if deleted {
        vec![("deleted".to_string(), serde_json::json!(true))]
    } else {
        vec![
            ("space_path".to_string(), serde_json::json!(SPACE)),
            ("slug".to_string(), serde_json::json!("todo")),
            ("label".to_string(), serde_json::json!(label)),
            ("on_enter".to_string(), serde_json::Value::Null),
            ("on_enter_skill".to_string(), serde_json::Value::Null),
            ("next_slugs".to_string(), serde_json::Value::Null),
            ("next_outcomes".to_string(), serde_json::Value::Null),
            ("auto".to_string(), serde_json::json!(0)),
            ("prompt_prefix".to_string(), serde_json::Value::Null),
            ("position_x".to_string(), serde_json::Value::Null),
            ("position_y".to_string(), serde_json::Value::Null),
        ]
    };
    let row = CorpusRow::of(
        RecordKind::Stage,
        vec![SPACE.to_string(), "todo".to_string()],
        cells,
    );
    let record_id = row.record_id().expect("the stage record id");
    let payload = row
        .seal_under(USER, key, &record_id)
        .expect("the stage seals");
    crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(payload),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    }
}

#[test]
fn a_pending_local_edit_is_not_overwritten_or_acknowledged_by_pull() {
    let (_dir, db) = fresh();
    let key = key();
    db.create_stage(SPACE, "todo", "Local pending edit", None)
        .expect("the local stage writes");
    let record = stage_record(&key, "Remote row", false);

    let snapshot = db.take_dirty_snapshot().expect("the pre-pull queue reads");
    let outcome = apply_pulled_version_checked_protected(
        &db,
        USER,
        &key,
        std::slice::from_ref(&record),
        &snapshot,
    )
    .expect("pull applies");
    assert_eq!(outcome.applied, 0);
    assert_eq!(outcome.skipped, 1);
    let stages = db
        .stages_page_for_sync("", "", 10)
        .expect("the stages read");
    let cells = stages
        .iter()
        .find(|((space, slug), _)| space == SPACE && slug == "todo")
        .map(|(_, cells)| cells.clone())
        .expect("the local stage survives");
    assert_eq!(
        cells
            .iter()
            .find(|(name, _)| name == "label")
            .and_then(|(_, value)| value.as_str()),
        Some("Local pending edit")
    );
    assert!(db
        .take_dirty_snapshot()
        .expect("the queue reads")
        .iter()
        .any(|entry| entry.record_id == record.record_id));
}

#[test]
fn a_pending_portable_identity_is_protected_after_scope_resolution() {
    let (_dir, db) = fresh();
    let key = key();
    db.upsert_space(SPACE, false).expect("the space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/pull-pending")
        .expect("the link writes");
    let space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space exists");
    db.create_stage(&space, "todo", "Local pending edit", None)
        .expect("the local stage writes");
    let record = stage_record(&key, "Remote row", false);
    let portable_id = crate::lever::ids::record_id(
        RecordKind::Stage,
        &["", "git:example.com/team/pull-pending", "todo"],
    )
    .expect("the portable record id");
    let local_id = db
        .local_record_id_for_cells(
            RecordKind::Stage,
            &[
                ("space_path".to_string(), serde_json::json!(space)),
                ("slug".to_string(), serde_json::json!("todo")),
            ],
        )
        .expect("the local id reads")
        .expect("the local id exists");
    db.mark_dirty(&LeverMarker::of(&portable_id, RecordKind::Stage))
        .expect("the portable pending marker writes");
    let snapshot = db.take_dirty_snapshot().expect("the pre-pull queue reads");
    assert!(snapshot.iter().any(|entry| entry.record_id == portable_id));

    let outcome = apply_pulled_version_checked_protected(&db, USER, &key, &[record], &snapshot)
        .expect("pull applies");
    assert_eq!(outcome.applied, 0);
    let stages = db
        .stages_page_for_sync("", "", 10)
        .expect("the stages read");
    let cells = stages
        .iter()
        .find(|((stored, slug), _)| stored == &space && slug == "todo")
        .map(|(_, cells)| cells.clone())
        .expect("the local stage survives");
    assert_eq!(
        cells
            .iter()
            .find(|(name, _)| name == "label")
            .and_then(|(_, value)| value.as_str()),
        Some("Local pending edit")
    );
    assert_ne!(local_id, portable_id);
}

#[test]
fn a_pending_local_delete_survives_a_remote_live_row() {
    let (_dir, db) = fresh();
    let key = key();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("the local stage writes");
    let record = stage_record(&key, "Remote row", false);
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "UPDATE lever_dirty SET deleted = 1, revision = revision + 1 WHERE record_id = ?1",
        [&record.record_id],
    )
    .expect("the pending delete marker writes");
    drop(conn);

    let snapshot = db.take_dirty_snapshot().expect("the pre-pull queue reads");
    let outcome = apply_pulled_version_checked_protected(
        &db,
        USER,
        &key,
        std::slice::from_ref(&record),
        &snapshot,
    )
    .expect("pull applies");
    assert_eq!(outcome.applied, 0);
    assert!(db
        .take_dirty_snapshot()
        .expect("the queue reads")
        .iter()
        .any(|entry| entry.record_id == record.record_id && entry.deleted));
    let stages = db
        .stages_page_for_sync("", "", 10)
        .expect("the stages read");
    assert!(stages
        .iter()
        .any(|((space, slug), _)| space == SPACE && slug == "todo"));
}

#[test]
fn a_pending_local_delete_survives_a_remote_tombstone() {
    let (_dir, db) = fresh();
    let key = key();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("the local stage writes");
    let tombstone = stage_record(&key, "", true);
    db.mark_dirty(&LeverMarker::of(&tombstone.record_id, RecordKind::Stage))
        .expect("the pending marker writes");
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "UPDATE lever_dirty SET deleted = 1, revision = revision + 1 WHERE record_id = ?1",
        [&tombstone.record_id],
    )
    .expect("the pending delete marker writes");
    drop(conn);

    let snapshot = db.take_dirty_snapshot().expect("the pre-pull queue reads");
    let outcome = apply_pulled_version_checked_protected(
        &db,
        USER,
        &key,
        std::slice::from_ref(&tombstone),
        &snapshot,
    )
    .expect("pull applies");
    assert_eq!(outcome.deleted, 0);
    assert!(db
        .take_dirty_snapshot()
        .expect("the queue reads")
        .iter()
        .any(|entry| entry.record_id == tombstone.record_id && entry.deleted));
    let stages = db
        .stages_page_for_sync("", "", 10)
        .expect("the stages read");
    assert!(stages
        .iter()
        .any(|((space, slug), _)| space == SPACE && slug == "todo"));
}
