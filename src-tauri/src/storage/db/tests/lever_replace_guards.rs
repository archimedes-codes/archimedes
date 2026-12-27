//! Replace dependent-reference subject: every non-synced dependent must refuse a delete
//! which would orphan it, and the whole transaction must roll back. This includes
//! Space-scoped workflow runs, loop runs and picks, Stage-referencing workflow edges,
//! and preservation of Space and sync-link rows.

use super::lever_replace_support::{count, fresh, live, read_col, stage_cells, task_cells, SPACE};
use crate::lever::schema::RecordKind;
use crate::storage::db::lever_replace::ReplaceConflict;
use crate::storage::db::*;

/// A delete that would orphan a `task_sessions` row aborts the whole transaction with
/// `lever_replace_conflict` and leaves the corpus unchanged.
#[test]
fn a_task_sessions_dependent_refuses_the_delete_and_rolls_back() {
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
        .create_task(space, "Linked card", None, Some("todo"))
        .expect("a task writes");
    let session = crate::types::SessionInfo {
        session_id: "replace-session-1".to_string(),
        cwd: std::path::PathBuf::from(space),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    };
    db.record_session(&session).expect("a session writes");
    db.link_session(&card.id, &session.session_id, None)
        .expect("the link writes");

    // The snapshot is EMPTY for this Space — the task is absent remotely, so the
    // replace would delete it. The dependent `task_sessions` row must refuse.
    let result = db.replace_corpus("user-0123456789abcdef", 100, vec![]);
    match result {
        Err(ReplaceConflict::Dependent { table, .. }) => {
            assert_eq!(table, "task_sessions");
        }
        other => panic!("expected a dependent refusal, got {other:?}"),
    }
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&card.id]).is_some(),
        "the task survives — the transaction rolled back"
    );
    assert_eq!(count(&db, "task_sessions"), 1, "the dependent row survives");
}

/// A delete that would orphan a `workflow_runs` row aborts with
/// `lever_replace_conflict`.
#[test]
fn a_workflow_run_dependent_refuses_the_delete() {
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
        .create_task(space, "Run card", None, Some("todo"))
        .expect("a task writes");
    db.workflow_run_step(space, &card.id, None)
        .expect("a run opens");

    let result = db.replace_corpus("user-0123456789abcdef", 100, vec![]);
    match result {
        Err(ReplaceConflict::Dependent { table, .. }) => {
            assert!(
                table == "workflow_runs" || table == "task_sessions",
                "a non-synced dependent refuses — got {table}"
            );
        }
        other => panic!("expected a dependent refusal, got {other:?}"),
    }
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&card.id]).is_some(),
        "the task survives — the transaction rolled back"
    );
}

/// A `workflow_runs.space_path` dependent (a run in the Space, not on a specific
/// Task) refuses a Stage delete. The old matrix missed the space_path column.
#[test]
fn a_workflow_run_space_dependent_refuses_a_stage_delete() {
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
    db.create_stage(space, "doing", "Doing", None)
        .expect("a second stage writes");
    let card = db
        .create_task(space, "Run card", None, Some("todo"))
        .expect("a task writes");
    db.workflow_run_step(space, &card.id, None)
        .expect("a run opens");

    // The snapshot carries the task but NOT the "doing" stage — the stage is absent
    // and would be deleted. The workflow_runs row in this Space must refuse.
    let task_id = task_record_id(space, &card.id).expect("the task record id");
    let todo_id = stage_record_id(space, "todo").expect("the todo stage record id");
    let result = db.replace_corpus(
        "user-0123456789abcdef",
        100,
        vec![
            live(
                &task_id,
                RecordKind::Task,
                task_cells(&card.id, space, "Kept", "todo"),
            ),
            live(
                &todo_id,
                RecordKind::Stage,
                stage_cells(space, "todo", "To do"),
            ),
        ],
    );
    match result {
        Err(ReplaceConflict::Dependent { table, .. }) => {
            assert!(
                table == "workflow_runs" || table == "task_sessions",
                "a non-synced dependent refuses — got {table}"
            );
        }
        other => panic!("expected a dependent refusal, got {other:?}"),
    }
    assert!(
        read_col(
            &db,
            "SELECT 1 FROM stages WHERE space_path = ?1 AND slug = ?2",
            &[&space, &"doing"],
        )
        .is_some(),
        "the stage survives — the transaction rolled back"
    );
}

/// A `workflow_loop_runs.action_id` dependent refuses a WorkflowAction delete.
#[test]
fn a_workflow_loop_run_dependent_refuses_an_action_delete() {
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

    // Create a pull_next action, a source Stage and a destination Stage, and step a
    // loop on it. The step must actually open a run: a config without a source Stage
    // closes with `no_target_stage` before inserting one.
    let action = db
        .create_workflow_action(
            space,
            "pull_next",
            Some("Pull next"),
            r#"{"sourceStageSlug":"todo","targetStageSlug":"doing","maxTasks":5}"#,
            None,
        )
        .expect("an action writes");
    db.create_stage(space, "doing", "Doing", None)
        .expect("a destination stage writes");
    let card = db
        .create_task(space, "Loop card", None, Some("todo"))
        .expect("a task writes");
    db.step_workflow_loop(space, &action.id, Some(&card.id), None, &[])
        .expect("the loop step writes");
    let loop_runs: i64 = count(&db, "workflow_loop_runs");
    assert_eq!(loop_runs, 1, "the loop step opens a dependent run");

    // The snapshot is empty for the action — it would be deleted. The loop run
    // referencing it must refuse.
    let result = db.replace_corpus("user-0123456789abcdef", 100, vec![]);
    match result {
        Err(ReplaceConflict::Dependent { table, .. }) => {
            assert!(
                table == "workflow_loop_runs"
                    || table == "workflow_loop_task_picks"
                    || table == "workflow_runs"
                    || table == "task_sessions",
                "a non-synced dependent refuses — got {table}"
            );
        }
        other => panic!("expected a dependent refusal, got {other:?}"),
    }
}

/// A Stage-referencing WorkflowEdge refuses a Stage delete. The old matrix missed
/// edges that reference a Stage as source or target.
#[test]
fn a_stage_referencing_edge_refuses_a_stage_delete() {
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
    db.create_stage(space, "doing", "Doing", None)
        .expect("a second stage writes");

    // Create an action and an edge from the action to the "doing" Stage.
    let action = db
        .create_workflow_action(space, "sequence", Some("Then"), "{}", None)
        .expect("an action writes");
    let _edge = db
        .upsert_workflow_edge(
            space, None, "action", &action.id, "out", "stage", "doing", false, None, "new", None,
        )
        .expect("an edge writes");

    // The snapshot carries the action and the "todo" stage but NOT the "doing"
    // stage — the stage is absent and would be deleted. The edge referencing it
    // must refuse.
    let action_id = crate::lever::ids::record_id(RecordKind::WorkflowAction, &["", &action.id])
        .expect("the action record id");
    let todo_id = stage_record_id(space, "todo").expect("the todo stage record id");
    let action_cells = vec![
        ("id".to_string(), serde_json::json!(action.id)),
        ("space_path".to_string(), serde_json::json!(space)),
        ("kind".to_string(), serde_json::json!("sequence")),
        ("label".to_string(), serde_json::json!("Then")),
        ("config_json".to_string(), serde_json::json!("{}")),
    ];
    // Keep the edge in the snapshot: it is still present remotely and therefore
    // must refuse deletion of the Stage it references. Omitting it would let the
    // edge delete pass remove the edge before the Stage guard is reached.
    let edge_id = crate::lever::ids::record_id(RecordKind::WorkflowEdge, &["", _edge.id.as_str()])
        .expect("the edge record id");
    let edge_cells = vec![
        ("id".to_string(), serde_json::json!(_edge.id)),
        ("space_path".to_string(), serde_json::json!(space)),
        ("source_kind".to_string(), serde_json::json!("action")),
        ("source_id".to_string(), serde_json::json!(action.id)),
        ("source_port".to_string(), serde_json::json!("out")),
        ("target_kind".to_string(), serde_json::json!("stage")),
        ("target_id".to_string(), serde_json::json!("doing")),
        ("session_mode".to_string(), serde_json::json!("new")),
    ];
    let result = db.replace_corpus(
        "user-0123456789abcdef",
        100,
        vec![
            live(&action_id, RecordKind::WorkflowAction, action_cells),
            live(&edge_id, RecordKind::WorkflowEdge, edge_cells),
            live(
                &todo_id,
                RecordKind::Stage,
                stage_cells(space, "todo", "To do"),
            ),
        ],
    );
    match result {
        Err(ReplaceConflict::Dependent { table, .. }) => {
            assert!(
                table == "workflow_edges" || table == "tasks",
                "a dependent refuses — got {table}"
            );
        }
        other => panic!("expected a dependent refusal, got {other:?}"),
    }
    assert!(
        read_col(
            &db,
            "SELECT 1 FROM stages WHERE space_path = ?1 AND slug = ?2",
            &[&space, &"doing"],
        )
        .is_some(),
        "the stage survives — the transaction rolled back"
    );
}

/// A `space_sync_links.space_path` dependent: Replace never deletes `spaces` rows,
/// so a linked Space's link is always preserved. This pins the invariant.
#[test]
fn a_space_sync_link_is_never_deleted_by_replace() {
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
        .create_task(space, "Card", None, Some("todo"))
        .expect("a task writes");

    // An empty snapshot deletes the in-scope task and stage.
    let _outcome = db
        .replace_corpus("user-0123456789abcdef", 100, vec![])
        .expect("the replacement runs");

    assert_eq!(
        count(&db, "space_sync_links"),
        1,
        "the space_sync_links row is never deleted"
    );
    assert_eq!(count(&db, "spaces"), 1, "the spaces row is never deleted");
    let _ = card;
}
