//! Third-round Replace identity regressions.

use super::lever_replace_support::{
    fresh, live, read_col, stage_cells, task_cells, LOCAL_SPACE, SPACE,
};
use crate::lever::schema::RecordKind;
use crate::storage::db::lever_replace::ReplaceConflict;
use crate::storage::db::*;

const USER: &str = "user-0123456789abcdef";
const KEY_A: &str = "git:example.com/team/a";
const KEY_B: &str = "git:example.com/team/b";

fn linked(db: &Db, path: &str, key: &str) -> String {
    db.upsert_space(path, false).expect("a space writes");
    db.set_space_sync_key(path, key).expect("the link writes");
    db.find_space(path)
        .expect("the space reads")
        .expect("the space row exists")
}

#[test]
fn a_mismatched_task_identity_is_refused_before_mutation() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    let other = linked(&db, LOCAL_SPACE, KEY_B);
    let record_id = task_record_id(&space, "tsk_identity").expect("a Task id");
    let result = db.replace_corpus(
        USER,
        100,
        vec![live(
            &record_id,
            RecordKind::Task,
            task_cells("tsk_identity", &other, "Wrong scope", "todo"),
        )],
    );
    assert!(matches!(
        result,
        Err(ReplaceConflict::Invalid { table: "tasks", .. })
    ));
    assert!(read_col(&db, "SELECT 1 FROM tasks WHERE id = 'tsk_identity'", &[]).is_none());
}

#[test]
fn a_mismatched_stage_identity_is_refused_before_mutation() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    let other = linked(&db, LOCAL_SPACE, KEY_B);
    let record_id = stage_record_id(&space, "todo").expect("a Stage id");
    let result = db.replace_corpus(
        USER,
        100,
        vec![live(
            &record_id,
            RecordKind::Stage,
            stage_cells(&other, "todo", "Wrong scope"),
        )],
    );
    assert!(matches!(
        result,
        Err(ReplaceConflict::Invalid {
            table: "stages",
            ..
        })
    ));
}

#[test]
fn distinct_portable_keys_do_not_become_aliases_through_one_local_folder() {
    let (_dir, db) = fresh();
    let dir = db.path().parent().expect("a scratch parent").join("space");
    std::fs::create_dir_all(&dir).expect("the linked folder exists");
    let canonical = std::fs::canonicalize(&dir)
        .expect("a canonical path")
        .to_string_lossy()
        .to_string();
    let raw = format!("{}/./", dir.display());
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "INSERT INTO space_sync_links (space_path, sync_key, updated_at) VALUES (?1, ?2, 1), (?3, ?4, 1)",
        rusqlite::params![raw, KEY_A, canonical, KEY_B],
    )
    .expect("two portable keys write");
    drop(conn);
    let mut cells = stage_cells(&canonical, "todo", "Wrong portable identity");
    cells.push(("space_sync_key".to_string(), serde_json::json!(KEY_B)));
    let result = db.replace_corpus(
        USER,
        100,
        vec![live(
            &stage_record_id(KEY_A, "todo").expect("a portable Stage id"),
            RecordKind::Stage,
            cells,
        )],
    );
    assert!(matches!(
        result,
        Err(ReplaceConflict::Invalid {
            table: "stages",
            ..
        })
    ));
}

#[test]
fn a_mismatched_artifact_identity_is_refused_before_mutation() {
    let (_dir, db) = fresh();
    let record_id = artifact_record_id("tsk_parent", "notes").expect("an artifact id");
    let cells = vec![
        ("task_id".to_string(), serde_json::json!("tsk_other")),
        ("key".to_string(), serde_json::json!("notes")),
        ("markdown".to_string(), serde_json::json!("wrong parent")),
        ("created_at".to_string(), serde_json::json!(1)),
        ("updated_at".to_string(), serde_json::json!(1)),
    ];
    let result = db.replace_corpus(
        USER,
        100,
        vec![live(&record_id, RecordKind::TaskArtifact, cells)],
    );
    assert!(matches!(
        result,
        Err(ReplaceConflict::Invalid {
            table: "task_artifacts",
            ..
        }) | Err(ReplaceConflict::Dependent {
            table: "task_artifacts",
            ..
        })
    ));
}

#[test]
fn a_mismatched_workflow_identity_is_refused_before_mutation() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    let record_id = workflow_action_record_id("act_identity").expect("an action id");
    let cells = vec![
        ("id".to_string(), serde_json::json!("act_other")),
        ("space_path".to_string(), serde_json::json!(space)),
        ("kind".to_string(), serde_json::json!("sequence")),
        ("config_json".to_string(), serde_json::json!("{}")),
    ];
    let result = db.replace_corpus(
        USER,
        100,
        vec![live(&record_id, RecordKind::WorkflowAction, cells)],
    );
    assert!(matches!(
        result,
        Err(ReplaceConflict::Invalid {
            table: "workflow_actions",
            ..
        })
    ));
}
