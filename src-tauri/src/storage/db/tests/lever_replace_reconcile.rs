//! Replace dirty/parked identity-reconciliation subject: local, portable, and tombstone
//! spellings must be recognized, while unrelated and machine-local queue entries remain
//! untouched.

use super::lever_replace_support::{
    fresh, live, read_col, stage_cells, task_cells, tombstone, LOCAL_SPACE, SPACE,
};
use crate::lever::schema::RecordKind;
use crate::storage::db::*;

/// A live portable record with a RAW LOCAL dirty marker is reconciled. The old code
/// only matched the wire record id, missing the raw local spelling the local writers
/// mark under.
#[test]
fn a_raw_local_dirty_marker_is_reconciled_for_a_portable_record() {
    let (_dir, db) = fresh();
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/shared")
        .expect("the link writes");
    let stored_space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists");
    let space = stored_space.as_str();
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(space, "Dirty card", None, Some("todo"))
        .expect("a task writes");

    // The local write marked the task dirty under the RAW LOCAL record id
    // (space_path ␁ task_id). The remote snapshot carries the SAME task with a
    // PORTABLE record id (sync_key ␁ task_id). The old reconciliation only matched
    // the wire id and missed the raw local marker.
    let raw_local_id = task_record_id(space, &card.id).expect("the raw local record id");
    let portable_id =
        crate::lever::ids::record_id(RecordKind::Task, &["git:example.com/team/shared", &card.id])
            .expect("the portable record id");

    let dirty_before = db.take_dirty_snapshot().expect("the queue reads");
    assert!(
        dirty_before.iter().any(|e| e.record_id == raw_local_id),
        "the local write marked the task dirty under the raw local id"
    );

    let stage_id = stage_record_id(space, "todo").expect("the stage record id");
    let outcome = db
        .replace_corpus(
            "user-0123456789abcdef",
            100,
            vec![
                live(
                    &portable_id,
                    RecordKind::Task,
                    task_cells(&card.id, "git:example.com/team/shared", "Remote", "todo"),
                ),
                live(
                    &stage_id,
                    RecordKind::Stage,
                    stage_cells(space, "todo", "To do"),
                ),
            ],
        )
        .expect("the replacement runs");
    assert_eq!(outcome.applied, 2, "both the task and the stage landed");

    let dirty_after = db.take_dirty_snapshot().expect("the queue reads");
    assert!(
        !dirty_after.iter().any(|e| e.record_id == raw_local_id),
        "the raw local dirty marker is discarded for the in-scope record"
    );
}

/// A remote tombstone with a dirty tombstone marker is reconciled. The old code only
/// built in-scope ids from live records, missing tombstone identities.
#[test]
fn a_tombstone_with_a_dirty_marker_is_reconciled() {
    let (_dir, db) = fresh();
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/shared")
        .expect("the link writes");
    let stored_space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists");
    let space = stored_space.as_str();
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(space, "Tombstoned card", None, Some("todo"))
        .expect("a task writes");

    let record_id = task_record_id(space, &card.id).expect("the record id");
    // The local write marked the task dirty. The remote snapshot carries a TOMBSTONE
    // for the same record. The tombstone deletes the row and its dirty marker.
    let dirty_before = db.take_dirty_snapshot().expect("the queue reads");
    assert!(
        dirty_before.iter().any(|e| e.record_id == record_id),
        "the local write marked the task dirty"
    );

    let outcome = db
        .replace_corpus(
            "user-0123456789abcdef",
            100,
            vec![tombstone(&record_id, RecordKind::Task)],
        )
        .expect("the replacement runs");
    assert!(outcome.deleted >= 1, "the tombstone deleted the row");
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&card.id]).is_none(),
        "the tombstoned row is gone"
    );
    let dirty_after = db.take_dirty_snapshot().expect("the queue reads");
    assert!(
        !dirty_after.iter().any(|e| e.record_id == record_id),
        "the dirty tombstone marker is discarded"
    );
}

/// Parked children deleted with their parent are reconciled. The old code built
/// in-scope ids only from live remote records, missing parked children whose parent
/// was deleted.
#[test]
fn parked_children_deleted_with_parent_are_reconciled() {
    let (_dir, db) = fresh();
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/shared")
        .expect("the link writes");
    let stored_space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists");
    let space = stored_space.as_str();
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(space, "Parked card", None, Some("todo"))
        .expect("a task writes");
    db.write_artifact(&card.id, "notes", "notes")
        .expect("an artifact writes");

    // Park an artifact record (simulating a record that could not be applied).
    let artifact_id = artifact_record_id(&card.id, "notes").expect("the artifact record id");
    db.park_with_sync_key(
        &artifact_id,
        RecordKind::TaskArtifact,
        "c29tZS1wYXlsb2Fk",
        "test park",
        Some("git:example.com/team/shared"),
    )
    .expect("the park writes");
    let parked_before = db.take_parked().expect("the park reads");
    assert!(
        parked_before.iter().any(|e| e.0 == artifact_id),
        "the artifact is parked"
    );

    // An empty snapshot: the parent Task is absent and deleted, and its parked child
    // must be reconciled too.
    let _outcome = db
        .replace_corpus("user-0123456789abcdef", 100, vec![])
        .expect("the replacement runs");

    let parked_after = db.take_parked().expect("the park reads");
    assert!(
        !parked_after.iter().any(|e| e.0 == artifact_id),
        "the parked child is discarded when its parent is deleted"
    );
}

/// Unrelated and machine-local dirty/parked entries are PRESERVED. The reconciliation
/// must not touch entries for records outside the in-scope corpus.
#[test]
fn unrelated_and_machine_local_entries_are_preserved() {
    let (_dir, db) = fresh();
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/shared")
        .expect("the link writes");
    let stored_space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists");
    let space = stored_space.as_str();
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    let scoped_card = db
        .create_task(space, "Scoped card", None, Some("todo"))
        .expect("a scoped task writes");

    // A machine-local Space with its own dirty entry.
    db.upsert_space(LOCAL_SPACE, false)
        .expect("a local space writes");
    db.create_stage(LOCAL_SPACE, "local", "Local", None)
        .expect("a local stage writes");
    let local_card = db
        .create_task(LOCAL_SPACE, "Local card", None, Some("local"))
        .expect("a local task writes");
    let local_id = task_record_id(LOCAL_SPACE, &local_card.id).expect("the local record id");

    let dirty_before = db.take_dirty_snapshot().expect("the queue reads");
    let local_dirty = dirty_before
        .iter()
        .find(|e| e.record_id == local_id)
        .expect("the local task is dirty");

    // An empty snapshot for the linked Space only.
    let _outcome = db
        .replace_corpus("user-0123456789abcdef", 100, vec![])
        .expect("the replacement runs");

    let dirty_after = db.take_dirty_snapshot().expect("the queue reads");
    assert!(
        dirty_after.iter().any(|e| e.record_id == local_id),
        "the machine-local dirty entry is preserved"
    );
    // The scoped card's dirty entry is discarded (it was in-scope and absent).
    let scoped_id = task_record_id(space, &scoped_card.id).expect("the scoped record id");
    assert!(
        !dirty_after.iter().any(|e| e.record_id == scoped_id),
        "the in-scope dirty entry is discarded"
    );
    let _ = local_dirty;
}
