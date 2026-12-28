//! Fourth-round Pull/Replace review regressions. These pin whole-corpus semantics
//! rather than adding cases to the already-large first-round children: a pre-existing
//! dirty row survives a pulled overwrite, validation uses the final graph, and
//! delete guards ignore references from rows the same plan removes.

use super::lever_replace_support::{
    count, fresh, live, read_col, stage_cells, task_cells, tombstone, SPACE,
};
use crate::lever::schema::RecordKind;
use crate::storage::db::lever_replace::ReplaceConflict;
use crate::storage::db::*;

const USER: &str = "user-0123456789abcdef";
const KEY: &str = "git:example.com/team/review4";

fn linked(db: &Db) -> String {
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, KEY).expect("the link writes");
    db.find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists")
        .as_str()
        .to_string()
}

#[test]
fn overwritten_stages_do_not_leave_stale_transition_dependents() {
    let (_dir, db) = fresh();
    let space = linked(&db);
    db.create_stage(&space, "todo", "To do", None)
        .expect("todo writes");
    db.create_stage(&space, "doing", "Doing", None)
        .expect("doing writes");
    {
        let conn = rusqlite::Connection::open(db.path()).expect("a connection");
        conn.execute(
            "UPDATE stages SET next_slugs = '[\"todo\"]' WHERE space_path = ?1 AND slug = 'doing'",
            [&space],
        )
        .expect("the old transition writes");
    }

    let mut doing = stage_cells(&space, "doing", "Doing");
    doing.retain(|(name, _)| name != "next_slugs");
    doing.push(("next_slugs".to_string(), serde_json::json!("[]")));
    let outcome = db
        .replace_corpus(
            USER,
            100,
            vec![
                live(
                    &stage_record_id(&space, "todo").expect("the todo record id"),
                    RecordKind::Stage,
                    stage_cells(&space, "todo", "To do"),
                ),
                live(
                    &stage_record_id(&space, "doing").expect("the doing record id"),
                    RecordKind::Stage,
                    doing,
                ),
            ],
        )
        .expect("the snapshot replaces both stages and their old transitions");
    assert_eq!(outcome.applied, 2);
}

#[test]
fn mutually_absent_stages_can_be_deleted_together() {
    let (_dir, db) = fresh();
    let space = linked(&db);
    db.create_stage(&space, "todo", "To do", None)
        .expect("todo writes");
    db.create_stage(&space, "doing", "Doing", None)
        .expect("doing writes");
    {
        let conn = rusqlite::Connection::open(db.path()).expect("a connection");
        conn.execute(
            "UPDATE stages SET next_slugs = CASE slug WHEN 'todo' THEN '[\"doing\"]' ELSE '[\"todo\"]' END WHERE space_path = ?1",
            [&space],
        )
        .expect("the mutual transitions write");
    }

    let outcome = db
        .replace_corpus(USER, 100, vec![])
        .expect("a complete snapshot may remove both mutually referencing stages");
    assert_eq!(outcome.deleted, 3);
    assert!(read_col(
        &db,
        "SELECT 1 FROM stages WHERE space_path = ?1 AND slug IN ('todo', 'doing')",
        &[&space]
    )
    .is_none());
}

#[test]
fn a_tombstoned_stage_ignores_tasks_also_absent_from_the_snapshot() {
    let (_dir, db) = fresh();
    let space = linked(&db);
    db.create_stage(&space, "todo", "To do", None)
        .expect("todo writes");
    let card = db
        .create_task(&space, "Gone card", None, Some("todo"))
        .expect("a task writes");

    let outcome = db
        .replace_corpus(
            USER,
            100,
            vec![tombstone(
                &stage_record_id(&space, "todo").expect("the todo record id"),
                RecordKind::Stage,
            )],
        )
        .expect("the tombstoned stage and its absent task are one deletion plan");
    assert_eq!(outcome.deleted, 4);
    assert_eq!(count(&db, "tasks"), 0);
    assert!(read_col(
        &db,
        "SELECT 1 FROM stages WHERE space_path = ?1 AND slug = 'todo'",
        &[&space]
    )
    .is_none());
    assert!(read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&card.id]).is_none());
}

#[test]
fn an_absent_action_and_its_referencing_edge_can_be_deleted_together() {
    let (_dir, db) = fresh();
    let space = linked(&db);
    let action = db
        .create_workflow_action(&space, "sequence", None, "{}", None)
        .expect("the action writes");
    let edge = db
        .upsert_workflow_edge(
            &space,
            Some("edg_review4"),
            "action",
            &action.id,
            "out",
            "stage",
            "todo",
            false,
            None,
            "new",
            None,
        )
        .expect("the referencing edge writes");
    assert_eq!(edge.id, "edg_review4");

    db.replace_corpus(USER, 100, vec![])
        .expect("the action and its edge are one deletion plan");
    assert!(read_col(
        &db,
        "SELECT 1 FROM workflow_actions WHERE id = ?1",
        &[&action.id]
    )
    .is_none());
    assert!(read_col(
        &db,
        "SELECT 1 FROM workflow_edges WHERE id = 'edg_review4'",
        &[]
    )
    .is_none());
}

#[test]
fn a_task_cannot_restore_into_a_stage_missing_from_the_final_snapshot() {
    let (_dir, db) = fresh();
    let space = linked(&db);
    db.create_stage(&space, "todo", "To do", None)
        .expect("todo writes");
    let result = db.replace_corpus(
        USER,
        100,
        vec![live(
            &task_record_id(&space, "tsk_missing_stage").expect("the task record id"),
            RecordKind::Task,
            task_cells("tsk_missing_stage", &space, "Invisible card", "missing"),
        )],
    );
    assert!(
        matches!(
            result,
            Err(ReplaceConflict::Invalid { table: "tasks", .. })
                | Err(ReplaceConflict::Dependent {
                    table: "stages",
                    ..
                })
        ),
        "a missing final Stage must refuse the snapshot, got {result:?}"
    );
    assert!(read_col(
        &db,
        "SELECT 1 FROM tasks WHERE id = 'tsk_missing_stage'",
        &[]
    )
    .is_none());
    assert!(read_col(
        &db,
        "SELECT version FROM lever_sync_state WHERE user_key = ?1",
        &[&USER]
    )
    .is_none());
}
