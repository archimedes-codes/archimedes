//! Tests for Workflows v2: `workflow_edges`, `workflow_actions`,
//! `workflow_loop_runs`, `update_task_session_stage`, and `advise.rs` v2
//! transitions (`keep` / `compact` deferral and `Then` → `Pull next` loops).

use crate::storage::db::workflow_v2::{
    ACTION_KIND_PULL_NEXT, ACTION_KIND_SEQUENCE, SESSION_MODE_COMPACT, SESSION_MODE_KEEP,
    SESSION_MODE_NEW,
};
use crate::storage::Db;

fn open_seeded_db() -> (tempfile::TempDir, Db, String) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Db::open(&dir.path().join("test.db")).expect("open db");
    let space = "/tmp/workflows-v2-test".to_string();
    db.get_board(&space).expect("seed default stages");
    (dir, db, space)
}

fn create_linked_session(db: &Db, _space: &str, task_id: &str, session_id: &str, stage: &str) {
    super::support::linked(db, session_id, task_id, stage);
}

#[test]
fn edge_rules_round_trip_and_sync_stage_mirror() {
    let (_dir, db, space) = open_seeded_db();
    let edge = db
        .upsert_workflow_edge(
            &space,
            None,
            "stage",
            "research",
            "out",
            "stage",
            "approved",
            true,
            None,
            SESSION_MODE_COMPACT,
        )
        .expect("upsert edge");
    assert_eq!(edge.session_mode, SESSION_MODE_COMPACT);
    assert!(edge.auto);

    let graph = db.get_workflow_graph(&space).expect("get graph");
    assert_eq!(graph.edges.len(), 1);
    assert_eq!(graph.edges[0].id, edge.id);

    let updated = db
        .update_workflow_edge(
            &space,
            &edge.id,
            Some(false),
            Some(Some("done")),
            Some(SESSION_MODE_KEEP),
        )
        .expect("update edge");
    assert!(!updated.auto);
    assert_eq!(updated.outcome.as_deref(), Some("done"));
    assert_eq!(updated.session_mode, SESSION_MODE_KEEP);

    db.delete_workflow_edge(&space, &edge.id)
        .expect("delete edge");
    let graph = db
        .get_workflow_graph(&space)
        .expect("get graph after delete");
    assert!(graph.edges.is_empty());
}

#[test]
fn keep_and_compact_edges_defer_on_claim_and_step_once_on_settle() {
    let (_dir, db, space) = open_seeded_db();
    db.upsert_workflow_edge(
        &space,
        None,
        "stage",
        "research",
        "out",
        "stage",
        "approved",
        true,
        None,
        SESSION_MODE_COMPACT,
    )
    .expect("upsert compact edge");

    let task = db
        .create_task(&space, "Test compact handoff", None, Some("research"))
        .expect("create task");
    create_linked_session(&db, &space, &task.id, "sess-1", "research");
    db.set_session_ready("sess-1", Some(true), None)
        .expect("mark ready");

    // Mid-turn claim defers without stepping the run.
    let claim_advice = db
        .workflow_advance_advice_for_claim("sess-1", None)
        .expect("claim advice");
    assert!(claim_advice.advance);
    assert!(claim_advice.deferred);
    assert_eq!(claim_advice.session_mode, SESSION_MODE_COMPACT);
    assert_eq!(
        claim_advice.destination.as_ref().map(|d| d.slug.as_str()),
        Some("approved")
    );

    // Settle steps once and instructs execution.
    let settle_advice = db
        .workflow_advance_advice("sess-1", None, Some(0.25))
        .expect("settle advice");
    assert!(settle_advice.advance);
    assert!(!settle_advice.deferred);
    assert_eq!(settle_advice.session_mode, SESSION_MODE_COMPACT);

    // Updating the session's stage clears ready and moves its anchor.
    db.update_task_session_stage(&task.id, "sess-1", "approved")
        .expect("update task session stage");
    let after = db
        .workflow_advance_advice("sess-1", None, None)
        .expect("after stage update");
    assert!(!after.advance);
    assert_eq!(after.reason, "unclaimed");
}

#[test]
fn sequence_action_resolves_archive_destination_and_pull_next_follow_up() {
    let (_dir, db, space) = open_seeded_db();
    let seq = db
        .create_workflow_action(&space, ACTION_KIND_SEQUENCE, Some("Then"), "{}", None)
        .expect("create sequence action");
    let pull = db
        .create_workflow_action(
            &space,
            ACTION_KIND_PULL_NEXT,
            Some("Pull backlog"),
            r#"{"sourceStageSlug":"backlog","targetStageSlug":"research","maxTasks":3}"#,
            None,
        )
        .expect("create pull_next action");

    // Done -> Then (auto)
    db.upsert_workflow_edge(
        &space,
        None,
        "stage",
        "done",
        "out",
        "action",
        &seq.id,
        true,
        None,
        SESSION_MODE_NEW,
    )
    .expect("wire done -> then");
    // Then port 1 -> Archive
    db.upsert_workflow_edge(
        &space,
        None,
        "action",
        &seq.id,
        "1",
        "stage",
        "archive",
        true,
        None,
        SESSION_MODE_NEW,
    )
    .expect("wire port 1 -> archive");
    // Then port 2 -> Pull next
    db.upsert_workflow_edge(
        &space,
        None,
        "action",
        &seq.id,
        "2",
        "action",
        &pull.id,
        true,
        None,
        SESSION_MODE_NEW,
    )
    .expect("wire port 2 -> pull_next");

    // Connecting a second stage target on port 2 must be refused.
    let err = db.upsert_workflow_edge(
        &space,
        None,
        "action",
        &seq.id,
        "2",
        "stage",
        "research",
        true,
        None,
        SESSION_MODE_NEW,
    );
    assert!(err.is_err());

    let task_a = db
        .create_task(&space, "Task A", None, Some("done"))
        .expect("task A");
    create_linked_session(&db, &space, &task_a.id, "sess-a", "done");
    db.set_session_ready("sess-a", Some(true), None)
        .expect("mark done");

    let advice = db
        .workflow_advance_advice("sess-a", None, Some(0.10))
        .expect("advice");
    assert!(advice.advance);
    assert!(advice.starts_nothing);
    assert_eq!(
        advice.destination.as_ref().map(|d| d.slug.as_str()),
        Some("archive")
    );
    assert_eq!(
        advice.follow_up_action_id.as_deref(),
        Some(pull.id.as_str())
    );
}

#[test]
fn step_workflow_loop_pulls_in_order_and_respects_bounds() {
    let (_dir, db, space) = open_seeded_db();
    let pull = db
        .create_workflow_action(
            &space,
            ACTION_KIND_PULL_NEXT,
            Some("Ralph loop"),
            r#"{"sourceStageSlug":"backlog","targetStageSlug":"research","maxTasks":2}"#,
            None,
        )
        .expect("create pull_next");

    let t1 = db
        .create_task(&space, "First", None, Some("backlog"))
        .expect("t1");
    let _t2 = db
        .create_task(&space, "Second", None, Some("backlog"))
        .expect("t2");

    let v1 = db
        .step_workflow_loop(&space, &pull.id, Some(0.5), &[])
        .expect("step 1");
    assert!(v1.pull);
    assert_eq!(
        v1.task.as_ref().map(|t| t.id.as_str()),
        Some(t1.id.as_str())
    );
    assert_eq!(
        v1.target_stage.as_ref().map(|s| s.slug.as_str()),
        Some("research")
    );

    // Second step hits maxTasks = 2 (tasks_completed becomes 2 >= 2) and closes loop.
    let v2 = db
        .step_workflow_loop(&space, &pull.id, Some(0.5), &[])
        .expect("step 2");
    assert!(!v2.pull);
    assert_eq!(v2.stop_reason.as_deref(), Some("max_tasks"));
}
