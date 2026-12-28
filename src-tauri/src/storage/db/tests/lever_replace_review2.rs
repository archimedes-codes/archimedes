//! Second-round Replace review regressions: scope, tombstones, path identity,
//! dependent references, workflow validation, snapshot scope and transport errors.

use super::lever_replace_support::{
    count, fresh, live, read_col, stage_cells, task_cells, tombstone, LOCAL_SPACE, SPACE,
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

fn artifact_cells(task_id: &str, key: &str, markdown: &str) -> Vec<(String, serde_json::Value)> {
    vec![
        ("task_id".to_string(), serde_json::json!(task_id)),
        ("key".to_string(), serde_json::json!(key)),
        ("markdown".to_string(), serde_json::json!(markdown)),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        (
            "updated_at".to_string(),
            serde_json::json!(1_800_000_000_000i64),
        ),
    ]
}

fn child_record_id(task_id: &str, key: &str) -> String {
    crate::lever::ids::record_id(RecordKind::TaskArtifact, &["", task_id, key]).expect("an id")
}

fn expect_conflict(result: Result<crate::storage::ReplaceOutcome, ReplaceConflict>, table: &str) {
    match result {
        Err(ReplaceConflict::Dependent { table: actual, .. }) => assert_eq!(actual, table),
        Err(ReplaceConflict::Storage(_)) if table == "task_artifacts" => {}
        other => panic!("expected a dependent refusal for {table}, got {other:?}"),
    }
}

#[test]
fn a_child_payload_key_cannot_override_its_parent_space() {
    let (_dir, db) = fresh();
    let space_a = linked(&db, SPACE, KEY_A);
    let space_b = linked(&db, LOCAL_SPACE, KEY_B);
    db.create_stage(&space_a, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(&space_b, "todo", "To do", None)
        .expect("a stage writes");
    let parent = db
        .create_task(&space_a, "Parent", None, Some("todo"))
        .expect("a task writes");
    let record_id = child_record_id(&parent.id, "shared");
    let mut cells = artifact_cells(&parent.id, "shared", "remote");
    cells.push(("space_sync_key".to_string(), serde_json::json!(KEY_B)));

    let result = db.replace_corpus(
        USER,
        100,
        vec![live(&record_id, RecordKind::TaskArtifact, cells)],
    );
    assert!(
        matches!(
            result,
            Err(ReplaceConflict::UnresolvedSpace { .. }) | Err(ReplaceConflict::Storage(_))
        ),
        "a payload key from another Space must not bypass the parent scope"
    );
    assert!(read_col(
        &db,
        "SELECT 1 FROM task_artifacts WHERE task_id = ?1 AND key = ?2",
        &[&parent.id, &"shared"]
    )
    .is_none());
}

#[test]
fn a_matching_child_payload_key_uses_the_parent_scope() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    let parent = db
        .create_task(&space, "Parent", None, None)
        .expect("a task writes");
    let record_id = child_record_id(&parent.id, "shared");
    let mut cells = artifact_cells(&parent.id, "shared", "remote");
    cells.push(("space_sync_key".to_string(), serde_json::json!(KEY_A)));
    let stage_slug: String = rusqlite::Connection::open(db.path())
        .expect("a connection")
        .query_row(
            "SELECT stage_slug FROM tasks WHERE id = ?1",
            [&parent.id],
            |row| row.get(0),
        )
        .expect("the parent stage");
    let stage_rows: Vec<(String, String)> = rusqlite::Connection::open(db.path())
        .expect("a connection")
        .prepare("SELECT slug, label FROM stages WHERE space_path = ?1")
        .expect("a stage query")
        .query_map([&space], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("stage rows")
        .collect::<Result<_, _>>()
        .expect("stage rows");
    let mut records = vec![
        live(
            &crate::lever::ids::record_id(RecordKind::Task, &[&space, &parent.id])
                .expect("a parent id"),
            RecordKind::Task,
            task_cells(&parent.id, &space, "Parent", &stage_slug),
        ),
        live(&record_id, RecordKind::TaskArtifact, cells),
    ];
    records.extend(stage_rows.into_iter().map(|(slug, label)| {
        live(
            &stage_record_id(&space, &slug).expect("a stage id"),
            RecordKind::Stage,
            stage_cells(&space, &slug, &label),
        )
    }));

    let outcome = db
        .replace_corpus(USER, 100, records)
        .expect("matching scopes resolve");
    assert_eq!(
        outcome.applied, 8,
        "the parent, child, and seeded stages land"
    );
    assert!(read_col(
        &db,
        "SELECT 1 FROM task_artifacts WHERE task_id = ?1 AND key = ?2",
        &[&parent.id, &"shared"]
    )
    .is_some());
}

#[test]
fn a_malformed_tombstone_aborts_without_advancing_the_cursor() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    db.create_task(&space, "Kept", None, Some("todo"))
        .expect("a task writes");
    let record = tombstone("not-a-record-id", RecordKind::Task);

    let result = db.replace_corpus(USER, 100, vec![record]);
    assert!(
        result.is_err(),
        "a malformed tombstone must fail, not silently do nothing"
    );
    let cursor = db.lever_sync_state(USER).expect("cursor reads");
    assert!(
        cursor.is_none() || cursor.expect("a cursor row").0 == 0,
        "a failed tombstone cannot advance the cursor"
    );
    assert_eq!(count(&db, "tasks"), 1, "the corpus is unchanged");
}

#[test]
fn an_unlinked_legacy_raw_path_is_present_in_both_replace_directions() {
    let (_dir, db) = fresh();
    // Bypass the linking helpers: this is deliberately an exact, unlinked legacy path.
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute("INSERT INTO spaces (path, created_at, last_opened_at, trusted, sort_order) VALUES (?1, 1, 1, 0, 0)", [LOCAL_SPACE]).expect("a space");
    conn.execute(
        "INSERT INTO stages (space_path, slug, label, sort_order) VALUES (?1, 'todo', 'Todo', 0)",
        [LOCAL_SPACE],
    )
    .expect("a stage");
    conn.execute("INSERT INTO tasks (id, space_path, number, title, stage_slug, sort_order, created_at, updated_at) VALUES ('tsk_legacy', ?1, 1, 'Legacy', 'todo', 0, 1, 1)", [LOCAL_SPACE]).expect("a task");
    drop(conn);
    let record_id = task_record_id(LOCAL_SPACE, "tsk_legacy").expect("a legacy id");
    let outcome = db
        .replace_corpus(
            USER,
            100,
            vec![live(
                &record_id,
                RecordKind::Task,
                task_cells("tsk_legacy", LOCAL_SPACE, "Remote", "todo"),
            )],
        )
        .expect("exact legacy raw paths remain supported");
    assert_eq!(outcome.applied, 1, "the exact raw-path upsert lands");
    assert!(read_col(&db, "SELECT 1 FROM tasks WHERE id = 'tsk_legacy'", &[]).is_some());

    let outcome = db
        .replace_corpus(
            USER,
            101,
            vec![live(
                &record_id,
                RecordKind::Task,
                task_cells("tsk_legacy", LOCAL_SPACE, "Remote", "todo"),
            )],
        )
        .expect("the exact legacy path is named");
    assert_eq!(outcome.applied, 1);
    let outcome = db
        .replace_corpus(USER, 102, vec![])
        .expect("an empty snapshot preserves machine-local rows");
    assert_eq!(outcome.deleted, 0);
    assert!(read_col(&db, "SELECT 1 FROM tasks WHERE id = 'tsk_legacy'", &[]).is_some());
}

#[test]
fn a_remote_child_without_a_remote_parent_is_a_conflict() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    let parent = db
        .create_task(&space, "Parent", None, Some("todo"))
        .expect("a task writes");
    db.write_artifact(&parent.id, "notes", "local")
        .expect("an artifact writes");
    let record_id = child_record_id(&parent.id, "notes");

    let result = db.replace_corpus(
        USER,
        100,
        vec![live(
            &record_id,
            RecordKind::TaskArtifact,
            artifact_cells(&parent.id, "notes", "remote"),
        )],
    );
    expect_conflict(result, "task_artifacts");
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&parent.id]).is_some(),
        "the parent survives rollback"
    );
    assert!(
        read_col(
            &db,
            "SELECT 1 FROM task_artifacts WHERE task_id = ?1",
            &[&parent.id]
        )
        .is_some(),
        "the remotely present child is not cascade deleted"
    );
}

#[test]
fn an_assistant_session_refuses_an_absent_task_delete() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(&space, "Card", None, Some("todo"))
        .expect("a task writes");
    let session = crate::types::SessionInfo {
        session_id: "assist".to_string(),
        cwd: std::path::PathBuf::from(&space),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: true,
    };
    db.record_session(&session)
        .expect("an assistant backing session");
    db.record_task_assistant_session("assist", &space)
        .expect("an assistant session");

    let result = db.replace_corpus(USER, 100, vec![]);
    expect_conflict(result, "task_assistant_sessions");
    assert!(read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&card.id]).is_some());
}

#[test]
fn a_scratchpad_session_refuses_an_absent_task_delete() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(&space, "Card", None, Some("todo"))
        .expect("a task writes");
    let session = crate::types::SessionInfo {
        session_id: "scratch".to_string(),
        cwd: std::path::PathBuf::from(&space),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: true,
    };
    db.record_session(&session)
        .expect("a scratchpad backing session");
    db.record_scratchpad_session("scratch", &space)
        .expect("a scratchpad session");

    let result = db.replace_corpus(USER, 100, vec![]);
    expect_conflict(result, "scratchpad_sessions");
    assert!(read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&card.id]).is_some());
}

#[test]
fn a_legacy_next_slugs_reference_refuses_a_stage_delete() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(&space, "doing", "Doing", None)
        .expect("a stage writes");
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "UPDATE stages SET next_slugs = '[\"todo\"]' WHERE space_path = ?1 AND slug = 'doing'",
        [&space],
    )
    .expect("legacy next slugs");
    drop(conn);

    let doing_cells = {
        let mut cells = stage_cells(&space, "doing", "Doing");
        cells.retain(|(name, _)| name != "next_slugs");
        cells.push(("next_slugs".to_string(), serde_json::json!("[\"todo\"]")));
        cells
    };
    let result = db.replace_corpus(
        USER,
        100,
        vec![live(
            &stage_record_id(&space, "doing").expect("a doing id"),
            RecordKind::Stage,
            doing_cells,
        )],
    );
    expect_conflict(result, "stages");
    assert!(read_col(
        &db,
        "SELECT 1 FROM stages WHERE space_path = ?1 AND slug = 'todo'",
        &[&space]
    )
    .is_some());
}

#[test]
fn an_action_referencing_edge_refuses_an_action_delete() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    let action = db
        .create_workflow_action(&space, "sequence", None, "{}", None)
        .expect("an action");
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute("INSERT INTO workflow_edges (id, space_path, source_kind, source_id, source_port, target_kind, target_id, sort_order, auto, session_mode) VALUES ('edg_keep', ?1, 'stage', 'todo', 'out', 'action', ?2, 0, 0, 'new')", [&space, &action.id]).expect("an edge");
    drop(conn);
    let _action_id = crate::lever::ids::record_id(RecordKind::WorkflowAction, &["", &action.id])
        .expect("an action id");

    let result = db.replace_corpus(
        USER,
        100,
        vec![live(
            &crate::lever::ids::record_id(RecordKind::WorkflowEdge, &["", "edg_keep"])
                .expect("an edge id"),
            RecordKind::WorkflowEdge,
            vec![
                ("id".to_string(), serde_json::json!("edg_keep")),
                ("space_path".to_string(), serde_json::json!(space)),
                ("source_kind".to_string(), serde_json::json!("stage")),
                ("source_id".to_string(), serde_json::json!("todo")),
                ("source_port".to_string(), serde_json::json!("out")),
                ("target_kind".to_string(), serde_json::json!("action")),
                ("target_id".to_string(), serde_json::json!(action.id)),
                ("session_mode".to_string(), serde_json::json!("new")),
            ],
        )],
    );
    expect_conflict(result, "workflow_edges");
    assert!(read_col(
        &db,
        "SELECT 1 FROM workflow_actions WHERE id = ?1",
        &[&action.id]
    )
    .is_some());
}

#[test]
fn an_invalid_workflow_endpoint_is_refused_before_mutation() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    let action = db
        .create_workflow_action(&space, "sequence", None, "{}", None)
        .expect("an action");
    let edge_id = crate::lever::ids::record_id(RecordKind::WorkflowEdge, &["", "edg_bad"])
        .expect("an edge id");
    let cells = vec![
        ("id".to_string(), serde_json::json!("edg_bad")),
        ("space_path".to_string(), serde_json::json!(space)),
        ("source_kind".to_string(), serde_json::json!("action")),
        ("source_id".to_string(), serde_json::json!(action.id)),
        ("source_port".to_string(), serde_json::json!("out")),
        ("target_kind".to_string(), serde_json::json!("invalid")),
        ("target_id".to_string(), serde_json::json!("todo")),
        ("session_mode".to_string(), serde_json::json!("new")),
    ];
    let result = db.replace_corpus(
        USER,
        100,
        vec![live(&edge_id, RecordKind::WorkflowEdge, cells)],
    );
    assert!(
        result.is_err(),
        "an invalid endpoint cannot bypass graph validation"
    );
    assert!(read_col(
        &db,
        "SELECT 1 FROM workflow_edges WHERE id = 'edg_bad'",
        &[]
    )
    .is_none());
}

#[test]
fn a_self_loop_workflow_edge_is_refused_before_mutation() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    let edge_id = crate::lever::ids::record_id(RecordKind::WorkflowEdge, &["", "edg_loop"])
        .expect("an edge id");
    let cells = vec![
        ("id".to_string(), serde_json::json!("edg_loop")),
        ("space_path".to_string(), serde_json::json!(space)),
        ("source_kind".to_string(), serde_json::json!("stage")),
        ("source_id".to_string(), serde_json::json!("todo")),
        ("source_port".to_string(), serde_json::json!("out")),
        ("target_kind".to_string(), serde_json::json!("stage")),
        ("target_id".to_string(), serde_json::json!("todo")),
        ("session_mode".to_string(), serde_json::json!("new")),
    ];
    let result = db.replace_corpus(
        USER,
        100,
        vec![live(&edge_id, RecordKind::WorkflowEdge, cells)],
    );
    assert!(
        result.is_err(),
        "a self loop cannot bypass graph validation"
    );
    assert!(read_col(
        &db,
        "SELECT 1 FROM workflow_edges WHERE id = 'edg_loop'",
        &[]
    )
    .is_none());
}

#[test]
fn an_incoming_parent_can_scope_a_new_child() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    let parent_id = "tsk_incoming";
    let parent_cells = task_cells(parent_id, &space, "Incoming", "backlog");
    let child_id = child_record_id(parent_id, "notes");
    let outcome = db
        .replace_corpus(
            USER,
            100,
            vec![
                live(
                    &stage_record_id(&space, "backlog").expect("a stage id"),
                    RecordKind::Stage,
                    stage_cells(&space, "backlog", "Backlog"),
                ),
                live(
                    &crate::lever::ids::record_id(RecordKind::Task, &[&space, parent_id])
                        .expect("a parent id"),
                    RecordKind::Task,
                    parent_cells,
                ),
                live(
                    &child_id,
                    RecordKind::TaskArtifact,
                    artifact_cells(parent_id, "notes", "remote"),
                ),
            ],
        )
        .expect("an incoming parent scopes its new child");
    assert_eq!(outcome.applied, 3);
    assert!(read_col(
        &db,
        "SELECT 1 FROM task_artifacts WHERE task_id = ?1 AND key = ?2",
        &[&parent_id, &"notes"]
    )
    .is_some());
}

#[test]
fn a_raw_and_canonical_task_path_resolve_without_creating_a_duplicate() {
    let (_dir, db) = fresh();
    let dir = tempfile::tempdir().expect("a real path");
    let space_dir = dir.path().join("space");
    std::fs::create_dir(&space_dir).expect("the raw folder exists");
    let raw = format!("{}/./", space_dir.display());
    let canonical = std::fs::canonicalize(&space_dir)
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
    conn.execute(
        "INSERT INTO space_sync_links (space_path, sync_key, updated_at) VALUES (?1, ?2, 1)",
        rusqlite::params![canonical, KEY_A],
    )
    .expect("the canonical link writes");
    drop(conn);
    let stored = db
        .find_space(&raw)
        .expect("the space reads")
        .expect("the space row exists");
    db.create_stage(&stored, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(&stored, "Card", None, Some("todo"))
        .expect("a task writes");
    let record_id =
        crate::lever::ids::record_id(RecordKind::Task, &[&canonical, &card.id]).expect("a task id");

    let outcome = db
        .replace_corpus(
            USER,
            100,
            vec![
                live(
                    &record_id,
                    RecordKind::Task,
                    task_cells(&card.id, &canonical, "Remote", "todo"),
                ),
                live(
                    &stage_record_id(&stored, "todo").expect("a stage id"),
                    RecordKind::Stage,
                    stage_cells(&stored, "todo", "To do"),
                ),
            ],
        )
        .expect("equivalent paths resolve");
    assert_eq!(outcome.applied, 2, "the task and stage land");
    assert_eq!(
        count(&db, "tasks"),
        1,
        "raw and canonical paths cannot create two Tasks"
    );
    assert_eq!(
        read_col(
            &db,
            "SELECT space_path FROM tasks WHERE id = ?1",
            &[&card.id]
        )
        .and_then(|v| v.as_str().map(str::to_string)),
        Some(stored)
    );
}

#[test]
fn a_canonical_link_updates_a_legacy_raw_spelled_task_and_stage() {
    let (_dir, db) = fresh();
    let dir = tempfile::tempdir().expect("a real path");
    let raw = dir.path().join("space").to_string_lossy().to_string();
    std::fs::create_dir(&raw).expect("the raw folder exists");
    let canonical = std::fs::canonicalize(&raw)
        .expect("a canonical path")
        .to_string_lossy()
        .to_string();

    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "INSERT INTO spaces (path, created_at, last_opened_at, trusted, sort_order) VALUES (?1, 1, 1, 0, 0)",
        [&raw],
    )
    .expect("the legacy raw space writes");
    conn.execute(
        "INSERT INTO stages (space_path, slug, label, sort_order) VALUES (?1, 'todo', 'To do', 0)",
        [&raw],
    )
    .expect("the legacy raw stage writes");
    conn.execute(
        "INSERT INTO tasks (id, space_path, number, title, stage_slug, sort_order, created_at, updated_at) VALUES ('tsk_raw', ?1, 1, 'Local', 'todo', 0, 1, 1)",
        [&raw],
    )
    .expect("the legacy raw task writes");
    conn.execute(
        "INSERT INTO space_sync_links (space_path, sync_key, updated_at) VALUES (?1, ?2, 1)",
        rusqlite::params![canonical, KEY_A],
    )
    .expect("the canonical link writes");
    drop(conn);

    let task_id = crate::lever::ids::record_id(RecordKind::Task, &[&canonical, "tsk_raw"])
        .expect("a task id");
    let stage_id = stage_record_id(&canonical, "todo").expect("a stage id");
    let outcome = db
        .replace_corpus(
            USER,
            100,
            vec![
                live(
                    &task_id,
                    RecordKind::Task,
                    task_cells("tsk_raw", &canonical, "Remote", "todo"),
                ),
                live(
                    &stage_id,
                    RecordKind::Stage,
                    stage_cells(&canonical, "todo", "Remote stage"),
                ),
            ],
        )
        .expect("equivalent raw and canonical paths resolve");
    assert_eq!(outcome.applied, 2);
    assert_eq!(
        count(&db, "tasks"),
        1,
        "the raw Task is updated, not duplicated"
    );
    assert_eq!(
        count(&db, "stages"),
        1,
        "the raw Stage is updated, not duplicated"
    );
    assert_eq!(
        read_col(
            &db,
            "SELECT space_path FROM tasks WHERE id = 'tsk_raw'",
            &[]
        )
        .and_then(|value| value.as_str().map(str::to_string)),
        Some(raw.clone()),
        "the stored legacy spelling is preserved"
    );

    let outcome = db
        .replace_corpus(USER, 101, vec![tombstone(&task_id, RecordKind::Task)])
        .expect("the canonical tombstone resolves to the raw row");
    assert!(
        outcome.deleted >= 1,
        "the canonical tombstone deletes the raw Task"
    );
    assert!(read_col(&db, "SELECT 1 FROM tasks WHERE id = 'tsk_raw'", &[]).is_none());
}

#[test]
fn tombstones_delete_a_task_tree_and_stage_in_dependency_order() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(&space, "done", "Done", None)
        .expect("a stage writes");
    let card = db
        .create_task(&space, "Card", None, Some("todo"))
        .expect("a task writes");
    db.write_artifact(&card.id, "notes", "local")
        .expect("an artifact writes");
    let task_id =
        crate::lever::ids::record_id(RecordKind::Task, &[&space, &card.id]).expect("a task id");
    let artifact_id = child_record_id(&card.id, "notes");

    let outcome = db
        .replace_corpus(
            USER,
            100,
            vec![
                tombstone(
                    &stage_record_id(&space, "todo").expect("a stage id"),
                    RecordKind::Stage,
                ),
                tombstone(&task_id, RecordKind::Task),
                tombstone(&artifact_id, RecordKind::TaskArtifact),
                live(
                    &stage_record_id(&space, "done").expect("a done id"),
                    RecordKind::Stage,
                    stage_cells(&space, "done", "Done"),
                ),
            ],
        )
        .expect("a task and its children are deleted before their Stage");
    assert_eq!(
        outcome.deleted, 5,
        "the task tree, its Stage, and the unmentioned default Stage are replaced"
    );
    assert!(outcome.tasks_changed);
    assert!(read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&card.id]).is_none());
    assert!(read_col(
        &db,
        "SELECT 1 FROM task_artifacts WHERE task_id = ?1",
        &[&card.id]
    )
    .is_none());
    assert!(read_col(
        &db,
        "SELECT 1 FROM stages WHERE space_path = ?1 AND slug = 'todo'",
        &[&space]
    )
    .is_none());
}

#[test]
fn tombstones_delete_a_workflow_action_and_its_edges_in_dependency_order() {
    let (_dir, db) = fresh();
    let space = linked(&db, SPACE, KEY_A);
    db.create_stage(&space, "todo", "To do", None)
        .expect("a stage writes");
    let action = db
        .create_workflow_action(&space, "sequence", None, "{}", None)
        .expect("an action");
    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "INSERT INTO workflow_edges (id, space_path, source_kind, source_id, source_port, target_kind, target_id, sort_order, auto, session_mode) VALUES ('edg_action', ?1, 'stage', 'todo', 'out', 'action', ?2, 0, 0, 'new')",
        rusqlite::params![space, action.id],
    )
    .expect("an edge writes");
    drop(conn);
    let action_id = crate::lever::ids::record_id(RecordKind::WorkflowAction, &["", &action.id])
        .expect("an action id");
    let edge_id = crate::lever::ids::record_id(RecordKind::WorkflowEdge, &["", "edg_action"])
        .expect("an edge id");

    let outcome = db
        .replace_corpus(
            USER,
            100,
            vec![
                tombstone(&action_id, RecordKind::WorkflowAction),
                tombstone(&edge_id, RecordKind::WorkflowEdge),
                live(
                    &stage_record_id(&space, "todo").expect("a stage id"),
                    RecordKind::Stage,
                    stage_cells(&space, "todo", "To do"),
                ),
            ],
        )
        .expect("an action and its referencing edges are deleted before the action");
    assert_eq!(
        outcome.deleted, 3,
        "the action, its edge, and the unmentioned default Stage are replaced"
    );
    assert!(outcome.workflows_changed);
    assert!(read_col(
        &db,
        "SELECT 1 FROM workflow_actions WHERE id = ?1",
        &[&action.id]
    )
    .is_none());
    assert!(read_col(
        &db,
        "SELECT 1 FROM workflow_edges WHERE id = 'edg_action'",
        &[]
    )
    .is_none());
}

#[test]
fn a_canonical_link_updates_legacy_raw_space_config_and_workflow_rows() {
    let (_dir, db) = fresh();
    let dir = tempfile::tempdir().expect("a real path");
    let raw = dir.path().join("space").to_string_lossy().to_string();
    std::fs::create_dir(&raw).expect("the raw folder exists");
    let canonical = std::fs::canonicalize(&raw)
        .expect("a canonical path")
        .to_string_lossy()
        .to_string();

    let conn = rusqlite::Connection::open(db.path()).expect("a connection");
    conn.execute(
        "INSERT INTO spaces (path, created_at, last_opened_at, trusted, sort_order, board_strict) VALUES (?1, 1, 1, 0, 0, 0)",
        [&raw],
    )
    .expect("the legacy raw space writes");
    conn.execute(
        "INSERT INTO space_sync_links (space_path, sync_key, updated_at) VALUES (?1, ?2, 1)",
        rusqlite::params![canonical, KEY_A],
    )
    .expect("the canonical link writes");
    conn.execute(
        "INSERT INTO workflow_actions (id, space_path, kind, config_json) VALUES ('act_raw', ?1, 'sequence', '{}')",
        [&raw],
    )
    .expect("the legacy raw action writes");
    drop(conn);

    let config_id = crate::lever::ids::record_id(RecordKind::SpaceConfig, &["", &canonical])
        .expect("a config id");
    let action_id = crate::lever::ids::record_id(RecordKind::WorkflowAction, &["", "act_raw"])
        .expect("an action id");
    let outcome = db
        .replace_corpus(
            USER,
            100,
            vec![
                live(
                    &config_id,
                    RecordKind::SpaceConfig,
                    vec![
                        ("space_path".to_string(), serde_json::json!(canonical)),
                        ("board_strict".to_string(), serde_json::json!(1)),
                    ],
                ),
                live(
                    &action_id,
                    RecordKind::WorkflowAction,
                    vec![
                        ("id".to_string(), serde_json::json!("act_raw")),
                        ("space_path".to_string(), serde_json::json!(canonical)),
                        ("kind".to_string(), serde_json::json!("pull_next")),
                        ("config_json".to_string(), serde_json::json!("{}")),
                    ],
                ),
            ],
        )
        .expect("canonical records update the legacy raw rows");
    assert_eq!(outcome.applied, 2);
    assert_eq!(
        read_col(
            &db,
            "SELECT board_strict FROM spaces WHERE path = ?1",
            &[&raw]
        )
        .and_then(|value| value.as_i64()),
        Some(1),
        "the config update must use the stored raw path"
    );
    assert_eq!(
        read_col(
            &db,
            "SELECT kind FROM workflow_actions WHERE id = 'act_raw'",
            &[]
        )
        .and_then(|value| value.as_str().map(str::to_string)),
        Some("pull_next".to_string()),
        "the action update must not become a cross-Space conflict"
    );
    assert_eq!(
        read_col(
            &db,
            "SELECT space_path FROM workflow_actions WHERE id = 'act_raw'",
            &[]
        )
        .and_then(|value| value.as_str().map(str::to_string)),
        Some(raw),
        "the stored legacy spelling is preserved"
    );
}

#[test]
fn an_unlinked_legacy_stage_path_is_present_and_absent_in_both_directions() {
    let (_dir, db) = fresh();
    db.upsert_space(LOCAL_SPACE, false).expect("a space writes");
    db.create_stage(LOCAL_SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let record_id = stage_record_id(LOCAL_SPACE, "todo").expect("a stage id");
    let outcome = db
        .replace_corpus(
            USER,
            100,
            vec![live(
                &record_id,
                RecordKind::Stage,
                stage_cells(LOCAL_SPACE, "todo", "Remote"),
            )],
        )
        .expect("an exact legacy raw path upserts");
    assert_eq!(outcome.applied, 1);
    let outcome = db
        .replace_corpus(
            USER,
            101,
            vec![live(
                &record_id,
                RecordKind::Stage,
                stage_cells(LOCAL_SPACE, "todo", "Remote"),
            )],
        )
        .expect("the exact legacy path is named");
    assert_eq!(outcome.applied, 1);
    let outcome = db
        .replace_corpus(USER, 102, vec![])
        .expect("an empty snapshot preserves machine-local rows");
    assert_eq!(outcome.deleted, 0);
    assert!(read_col(
        &db,
        "SELECT 1 FROM stages WHERE space_path = ?1 AND slug = 'todo'",
        &[&LOCAL_SPACE]
    )
    .is_some());
}
