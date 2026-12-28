//! Third-round Replace path-equivalence regressions.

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

fn raw_and_canonical(db: &Db) -> (String, String) {
    let canonical_path = db.path().parent().expect("a scratch parent").join("space");
    std::fs::create_dir_all(&canonical_path).expect("the raw folder exists");
    let raw = format!("{}/./", canonical_path.display());
    let canonical = std::fs::canonicalize(&canonical_path)
        .expect("a canonical path")
        .to_string_lossy()
        .to_string();
    assert_ne!(raw, canonical);
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "INSERT INTO spaces (path, created_at, last_opened_at, trusted, sort_order) VALUES (?1, 1, 1, 0, 0)",
        [&raw],
    )
    .expect("the legacy raw space writes");
    drop(conn);
    (raw, canonical)
}

#[test]
fn a_raw_task_referencing_a_canonical_stage_refuses_and_rolls_back() {
    let (_dir, db) = fresh();
    let (raw, canonical) = raw_and_canonical(&db);
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "INSERT INTO space_sync_links (space_path, sync_key, updated_at) VALUES (?1, ?2, 1)",
        rusqlite::params![raw, KEY_A],
    )
    .expect("the raw link writes");
    conn.execute(
        "INSERT INTO stages (space_path, slug, label, sort_order) VALUES (?1, 'todo', 'To do', 0)",
        [&canonical],
    )
    .expect("the canonical Stage writes");
    conn.execute(
        "INSERT INTO tasks (id, space_path, number, title, stage_slug, sort_order, created_at, updated_at) VALUES ('tsk_raw_guard', ?1, 1, 'Raw card', 'todo', 0, 1, 1)",
        [&raw],
    )
    .expect("the raw Task writes");
    drop(conn);

    let result = db.replace_corpus(
        USER,
        100,
        vec![live(
            &task_record_id(&raw, "tsk_raw_guard").expect("a raw Task id"),
            RecordKind::Task,
            task_cells("tsk_raw_guard", &raw, "Raw card", "todo"),
        )],
    );
    match result {
        Err(ReplaceConflict::Dependent { table, count }) => {
            assert_eq!(table, "tasks");
            assert_eq!(count, 1);
        }
        other => panic!("expected a dependent refusal, got {other:?}"),
    }
    assert!(read_col(
        &db,
        "SELECT 1 FROM stages WHERE space_path = ?1 AND slug = 'todo'",
        &[&canonical]
    )
    .is_some());
    assert!(read_col(&db, "SELECT 1 FROM tasks WHERE id = 'tsk_raw_guard'", &[]).is_some());
}

#[test]
fn raw_stage_and_canonical_edge_share_one_workflow_graph() {
    let (_dir, db) = fresh();
    let (raw, canonical) = raw_and_canonical(&db);
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "INSERT INTO space_sync_links (space_path, sync_key, updated_at) VALUES (?1, ?2, 1)",
        rusqlite::params![canonical, KEY_A],
    )
    .expect("the canonical link writes");
    conn.execute(
        "INSERT INTO stages (space_path, slug, label, sort_order) VALUES (?1, 'todo', 'To do', 0), (?1, 'done', 'Done', 0)",
        [&raw],
    )
    .expect("the raw Stages write");
    drop(conn);
    let outcome = db.replace_corpus(
        USER,
        100,
        vec![
            live(
                &stage_record_id(&canonical, "todo").expect("a Stage id"),
                RecordKind::Stage,
                stage_cells(&canonical, "todo", "Remote Stage"),
            ),
            live(
                &stage_record_id(&canonical, "done").expect("a destination Stage id"),
                RecordKind::Stage,
                stage_cells(&canonical, "done", "Done"),
            ),
            live(
                &crate::lever::ids::record_id(RecordKind::WorkflowEdge, &["", "edg_raw_stage"])
                    .expect("an edge id"),
                RecordKind::WorkflowEdge,
                vec![
                    ("id".to_string(), serde_json::json!("edg_raw_stage")),
                    ("space_path".to_string(), serde_json::json!(canonical)),
                    ("source_kind".to_string(), serde_json::json!("stage")),
                    ("source_id".to_string(), serde_json::json!("todo")),
                    ("source_port".to_string(), serde_json::json!("out")),
                    ("target_kind".to_string(), serde_json::json!("stage")),
                    ("target_id".to_string(), serde_json::json!("done")),
                    ("session_mode".to_string(), serde_json::json!("new")),
                ],
            ),
        ],
    );
    assert!(
        outcome.is_ok(),
        "raw and canonical paths must share one graph: {outcome:?}"
    );
}

#[test]
fn an_unlinked_legacy_raw_row_cannot_complete_a_linked_workflow_edge() {
    let (_dir, db) = fresh();
    let (raw, canonical) = raw_and_canonical(&db);
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "INSERT INTO space_sync_links (space_path, sync_key, updated_at) VALUES (?1, ?2, 1)",
        rusqlite::params![canonical, KEY_A],
    )
    .expect("the canonical link writes");
    conn.execute(
        "INSERT INTO stages (space_path, slug, label, sort_order) VALUES (?1, 'todo', 'To do', 0)",
        [&raw],
    )
    .expect("the unlinked raw Stage writes");
    drop(conn);
    let result = db.replace_corpus(
        USER,
        100,
        vec![live(
            &crate::lever::ids::record_id(RecordKind::WorkflowEdge, &["", "edg_unlinked"])
                .expect("an edge id"),
            RecordKind::WorkflowEdge,
            vec![
                ("id".to_string(), serde_json::json!("edg_unlinked")),
                ("space_path".to_string(), serde_json::json!(canonical)),
                ("source_kind".to_string(), serde_json::json!("stage")),
                ("source_id".to_string(), serde_json::json!("todo")),
                ("source_port".to_string(), serde_json::json!("out")),
                ("target_kind".to_string(), serde_json::json!("stage")),
                ("target_id".to_string(), serde_json::json!("missing")),
                ("session_mode".to_string(), serde_json::json!("new")),
            ],
        )],
    );
    assert!(
        matches!(
            result,
            Err(ReplaceConflict::Invalid { .. }) | Err(ReplaceConflict::Dependent { .. })
        ),
        "an unlinked raw row must not become a linked graph endpoint: {result:?}"
    );
}

#[test]
fn an_empty_snapshot_reconciles_a_portable_parked_marker_for_a_raw_row() {
    let (_dir, db) = fresh();
    let (raw, canonical) = raw_and_canonical(&db);
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "INSERT INTO stages (space_path, slug, label, sort_order) VALUES (?1, 'todo', 'To do', 0)",
        [&raw],
    )
    .expect("the raw Stage writes");
    conn.execute(
        "INSERT INTO space_sync_links (space_path, sync_key, updated_at) VALUES (?1, ?2, 1)",
        rusqlite::params![canonical, KEY_A],
    )
    .expect("the canonical link writes");
    drop(conn);
    let portable = crate::lever::ids::record_id(RecordKind::Stage, &["", KEY_A, "todo"])
        .expect("a portable Stage id");
    db.park_with_sync_key(
        &portable,
        RecordKind::Stage,
        "cGF5bG9hZA==",
        "portable marker",
        Some(KEY_A),
    )
    .expect("the parked marker writes");
    let outcome = db
        .replace_corpus(USER, 100, vec![])
        .expect("the empty replacement runs");
    assert!(outcome.deleted >= 1);
    assert!(!db
        .take_parked()
        .expect("the park reads")
        .iter()
        .any(|row| row.0 == portable));
}

#[test]
fn multiple_equivalent_links_are_refused_as_ambiguous() {
    let (_dir, db) = fresh();
    let dir = db.path().parent().expect("a scratch parent").join("space");
    std::fs::create_dir_all(&dir).expect("the equivalent folder exists");
    let canonical = std::fs::canonicalize(&dir)
        .expect("a canonical path")
        .to_string_lossy()
        .to_string();
    let parent = dir.parent().expect("a parent directory");
    let name = dir.file_name().expect("a directory name").to_string_lossy();
    let raw = format!("{}/./", dir.display());
    let third = format!("{}/{}/../{}", parent.display(), name, name);
    assert_ne!(raw, canonical);
    assert_ne!(third, canonical);
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "INSERT INTO space_sync_links (space_path, sync_key, updated_at) VALUES (?1, ?2, 1), (?3, ?4, 1)",
        rusqlite::params![raw, KEY_A, third, KEY_B],
    )
    .expect("two equivalent links write");
    drop(conn);
    let unlinked = format!("{}/./{}", dir.display(), ".");
    assert_ne!(unlinked, raw);
    assert_ne!(unlinked, third);
    assert_ne!(unlinked, canonical);
    let result = db.replace_corpus(
        USER,
        100,
        vec![live(
            &stage_record_id(&unlinked, "todo").expect("a Stage id"),
            RecordKind::Stage,
            stage_cells(&unlinked, "todo", "Ambiguous"),
        )],
    );
    assert!(
        matches!(
            result,
            Err(ReplaceConflict::Storage(_)) | Err(ReplaceConflict::UnresolvedSpace { .. })
        ),
        "equivalent links must not select an arbitrary Space: {result:?}"
    );
}

#[test]
fn duplicate_stage_slugs_do_not_select_another_spaces_identity() {
    let (_dir, db) = fresh();
    let first = linked(&db, SPACE, KEY_A);
    let second = linked(&db, &format!("{LOCAL_SPACE}/second"), KEY_B);
    db.create_stage(&first, "shared", "First", None)
        .expect("first Stage");
    db.create_stage(&second, "shared", "Second", None)
        .expect("second Stage");

    let record_id = stage_record_id(&second, "shared").expect("a Stage id");
    let outcome = db
        .replace_corpus(
            USER,
            100,
            vec![
                live(
                    &stage_record_id(&first, "shared").expect("first Stage id"),
                    RecordKind::Stage,
                    stage_cells(&first, "shared", "First"),
                ),
                live(
                    &record_id,
                    RecordKind::Stage,
                    stage_cells(&second, "shared", "Remote second"),
                ),
            ],
        )
        .expect("the exact composite key selects the second Space");
    assert_eq!(outcome.applied, 2);
    assert_eq!(
        read_col(
            &db,
            "SELECT label FROM stages WHERE space_path = ?1 AND slug = 'shared'",
            &[&second]
        )
        .and_then(|value| value.as_str().map(str::to_string)),
        Some("Remote second".to_string())
    );
    assert_eq!(
        read_col(
            &db,
            "SELECT label FROM stages WHERE space_path = ?1 AND slug = 'shared'",
            &[&first]
        )
        .and_then(|value| value.as_str().map(str::to_string)),
        Some("First".to_string())
    );
}
