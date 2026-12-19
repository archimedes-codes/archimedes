//! Tests for Workflows v2: `workflow_edges`, `workflow_actions`,
//! `workflow_loop_runs`, `update_task_session_stage`, and `advise.rs` v2
//! transitions (`keep` / `compact` deferral and `Then` → `Pull next` loops).

use crate::storage::db::workflow_v2::{
    WorkflowActionInput, WorkflowEdgeInput, WorkflowGraphRow, ACTION_KIND_PULL_NEXT,
    ACTION_KIND_SEQUENCE, SESSION_MODE_COMPACT, SESSION_MODE_KEEP, SESSION_MODE_NEW,
};
use crate::storage::{Db, StageRow};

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

// ── `replace_workflow_graph` ────────────────────────────────────────────────
//
// THE ONE graph verb that replaces a Space's whole edge + action set, so it is
// also the one that can DESTROY a graph: it deletes first and writes after, on
// caller-supplied rows. The two tests below pin the two halves of that —
// `round_trips…` that it writes what it is handed and re-syncs the mirror, and
// `refuses…` that a payload it will not accept leaves the old graph standing.

/// The graph both tests below seed with: two stages' worth of edges (one of them
/// auto, so the mirror carries `auto` too), one Then node, and four edges.
fn seed_graph_via_replace(db: &Db, space: &str) -> WorkflowGraphRow {
    db.replace_workflow_graph(space, &seed_actions(), &seed_edges())
        .expect("seed graph via replace")
}

fn seed_actions() -> Vec<WorkflowActionInput> {
    vec![WorkflowActionInput {
        id: Some("act_then".to_string()),
        kind: ACTION_KIND_SEQUENCE.to_string(),
        label: Some("Then".to_string()),
        config_json: "{}".to_string(),
        position_x: Some(120.0),
        position_y: Some(80.0),
    }]
}

fn seed_edges() -> Vec<WorkflowEdgeInput> {
    vec![
        edge("edg_done_then", "done", "action", "act_then", 0, true, None),
        edge(
            "edg_backlog_research",
            "backlog",
            "stage",
            "research",
            0,
            true,
            None,
        ),
        edge(
            "edg_research_approved",
            "research",
            "stage",
            "approved",
            1,
            false,
            Some("escalated"),
        ),
        edge(
            "edg_then_archive",
            "act_then",
            "stage",
            "archive",
            0,
            true,
            None,
        ),
    ]
}

/// ONE edge input, with the two fields that carry no information at every call site —
/// the `out` port and a `new` Session mode — filled in here rather than spelled at each
/// of them. `source_kind` is DERIVED and not passed: an id under `act_` names an Action
/// node and anything else names a Stage, which is the only distinction a graph has.
fn edge(
    id: &str,
    source_id: &str,
    target_kind: &str,
    target_id: &str,
    sort_order: i64,
    auto: bool,
    outcome: Option<&str>,
) -> WorkflowEdgeInput {
    WorkflowEdgeInput {
        id: Some(id.to_string()),
        source_kind: if source_id.starts_with("act_") {
            "action"
        } else {
            "stage"
        }
        .to_string(),
        source_id: source_id.to_string(),
        source_port: "out".to_string(),
        target_kind: target_kind.to_string(),
        target_id: target_id.to_string(),
        sort_order,
        auto,
        outcome: outcome.map(str::to_string),
        session_mode: SESSION_MODE_NEW.to_string(),
    }
}

/// The one column of a `StageRow` these tests read — `next_slugs` and its two
/// companions — off the board read, which is the surface that mirrors the graph.
fn stage(db: &Db, space: &str, slug: &str) -> StageRow {
    db.get_board(space)
        .expect("get board")
        .into_iter()
        .find(|row| row.stage.slug == slug)
        .unwrap_or_else(|| panic!("no stage `{slug}`"))
        .stage
}

/// THE ROUND-TRIP PIN for a verb that had none: a graph written by this verb comes
/// back whole from the read it is the write side of, AND the write re-syncs the stage
/// mirror it owns. The mirror half is the one a caller feels — `next_slugs` is what
/// Strict-workflow drags, board reads and the card's launch button all read, so edges
/// that landed without it would leave a Space whose graph and whose columns disagree.
#[test]
fn replace_workflow_graph_round_trips_and_rewrites_the_mirror() {
    let (_dir, db, space) = open_seeded_db();
    let seeded = seed_graph_via_replace(&db, &space);
    assert_eq!(seeded.actions.len(), 1);
    assert_eq!(seeded.edges.len(), 4);

    let read_back = db
        .get_workflow_graph(&space)
        .expect("get graph after replace");
    assert_eq!(read_back, seeded, "the read is the write");

    let research = stage(&db, &space, "research");
    assert_eq!(
        research.next_slugs.as_deref(),
        Some(&["approved".to_string()][..]),
        "`research`'s one outgoing edge is its mirror"
    );
    assert_eq!(
        research.next_outcomes.as_deref(),
        Some(&[Some("escalated".to_string())][..])
    );
    assert!(
        !research.auto,
        "its one edge is manual, so the column is not flagged automatic"
    );

    let done = stage(&db, &space, "done");
    assert_eq!(
        done.next_slugs.as_deref(),
        Some(&["archive".to_string()][..]),
        "a `sequence` target mirrors the stage that sub-node leads to"
    );
    assert!(done.auto, "an auto edge flags the stage it leaves");

    // NOW replace it with a DIFFERENT valid graph, so the mirror is proven to be
    // REWRITTEN and not merely written once. `research` loses its only edge and
    // `backlog` gains two, which is the pair a stale mirror would get wrong: one column
    // left pointing at a stage the new graph no longer reaches, and one still reading
    // `NULL` = unconfigured.
    let replaced = db
        .replace_workflow_graph(
            &space,
            &[],
            &[
                edge(
                    "edg_backlog_research",
                    "backlog",
                    "stage",
                    "research",
                    0,
                    true,
                    None,
                ),
                edge(
                    "edg_backlog_archive",
                    "backlog",
                    "stage",
                    "archive",
                    1,
                    false,
                    Some("shelved"),
                ),
            ],
        )
        .expect("replace with a second graph");
    assert_eq!(
        db.get_workflow_graph(&space)
            .expect("get graph after replace"),
        replaced,
        "the read is the write again"
    );

    let research = stage(&db, &space, "research");
    assert_eq!(
        research.next_slugs.as_deref(),
        Some(&[][..]),
        "`research` has no outgoing edge in the new graph, so its mirror is EMPTY — \
         configured and leading nowhere, not the stage it was before"
    );
    assert!(
        research.next_outcomes.is_none(),
        "and no outcome survives an edge that is gone"
    );
    assert!(
        !research.auto,
        "nor does an `auto` flag outlive the edge that set it"
    );

    let backlog = stage(&db, &space, "backlog");
    assert_eq!(
        backlog.next_slugs.as_deref(),
        Some(&["research".to_string(), "archive".to_string()][..]),
        "`backlog` gains the two edges it did not have before"
    );
    assert_eq!(
        backlog.next_outcomes.as_deref(),
        Some(&[None, Some("shelved".to_string())][..]),
        "one outcome per edge, in edge order, `null` for the unlabelled one"
    );

    let done = stage(&db, &space, "done");
    assert_eq!(
        done.next_slugs.as_deref(),
        Some(&[][..]),
        "the rewrite syncs EVERY stage, so `done`'s mirror is reset to configured and \
         EMPTY by the edges that are gone — not left naming `archive`"
    );
    assert!(
        !done.auto,
        "and its `auto` flag went with the edge that set it"
    );
}

/// THE DUPLICATE-ID PIN — what this test PROVES, and what it does NOT.
///
/// PROVES: a payload carrying a repeated id is REFUSED and leaves the Space's whole
/// graph standing. That id collision is the one a caller can actually produce (`id` is
/// the PRIMARY KEY and it is taken verbatim), and it used to land AFTER the two deletes
/// had committed, so the refusal arrived with the Space already empty.
///
/// DOES NOT PROVE the atomicity of the write path. The deletes and inserts now share one
/// transaction, and the borrow checker enforces that (`drop(guard)` inside a live
/// `Transaction` is E0505), but NO test drives a failure between them. That is measured,
/// not assumed: with the two DELETEs moved back OUTSIDE the transaction this test still
/// passes, because the refusal it triggers comes from `reject_duplicate_ids` — which runs
/// BEFORE any statement. And there is currently no reachable mid-loop failure to build one
/// from: the "invalid" value this payload carries (an empty `source_id`) is ACCEPTED by
/// SQLite, measured — the table has no CHECK/FK constraint to refuse it, so the insert
/// loop has nothing that can fail on caller input once duplicate ids are rejected up
/// front. A real rollback test needs a constraint first (a `NOT NULL`/CHECK on an
/// endpoint, or an FK), which is a schema change and belongs on its own card.
#[test]
fn replace_workflow_graph_refuses_a_duplicate_id_and_writes_nothing() {
    let (_dir, db, space) = open_seeded_db();
    let before = seed_graph_via_replace(&db, &space);
    let before_research = stage(&db, &space, "research");

    let mut edges = vec![
        edge("edg_done_then", "done", "action", "act_then", 0, true, None),
        edge(
            "edg_backlog_research",
            "backlog",
            "stage",
            "research",
            0,
            true,
            None,
        ),
    ];
    // THE DUPLICATE, arriving LAST so the inserts before it HAVE landed:
    // `edg_done_then` is already in the list above and `id` is the PRIMARY KEY.
    let mut duplicate = edge(
        "edg_research_approved",
        "research",
        "stage",
        "approved",
        1,
        false,
        None,
    );
    duplicate.id = Some("edg_done_then".to_string());
    edges.push(duplicate);
    // AN INVALID VALUE that no pre-insert check rejects: an empty `source_id`, which
    // every validator here accepts and only SQLite's column refuses.
    let mut broken = edge("edg_later", "doing", "stage", "archive", 2, false, None);
    broken.source_id = String::new();
    edges.push(broken);
    // The action the seeded graph had, plus a SECOND one repeating its id: the
    // duplicate half of the finding on the ACTION table, which the edge payload above
    // cannot reach.
    let mut actions = seed_actions();
    let mut repeat = actions[0].clone();
    repeat.kind = ACTION_KIND_PULL_NEXT.to_string();
    repeat.label = Some("Pull backlog".to_string());
    actions.push(repeat);

    let refusal = match db.replace_workflow_graph(&space, &actions, &edges) {
        Ok(graph) => panic!(
            "a payload carrying an INVALID value and a DUPLICATE id is refused outright \
             rather than half-written; it returned {graph:?}"
        ),
        Err(err) => err,
    };

    // THE PIN, ahead of anything cosmetic about the error: the graph this call was meant
    // to REPLACE is still the whole graph.
    let after = db.get_workflow_graph(&space).expect("get graph");
    assert_eq!(
        after, before,
        "REFUSAL WRITES NOTHING: a bad payload costs a refusal and not a Space's edges \
         and actions — got {after:?}"
    );
    assert_eq!(
        stage(&db, &space, "research").next_slugs,
        before_research.next_slugs,
        "and the stage mirror still names what it named before"
    );

    // And the refusal NAMES what it rejected, so the caller can act on it. A bare
    // `UNIQUE constraint failed` is the sqlite code this verb used to answer with AFTER
    // it had already committed the deletes.
    let text = refusal.to_string();
    assert!(
        text.contains("act_then") || text.contains("edg_done_then"),
        "the refusal names the colliding id rather than leaving the caller to guess \
         which of its rows collided; got `{text}`"
    );
}
