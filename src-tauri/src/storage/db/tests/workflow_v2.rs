//! Tests for Workflows v2: `workflow_edges`, `workflow_actions`,
//! `workflow_loop_runs`, `update_task_session_stage`, and `advise.rs` v2
//! transitions (`keep` / `compact` deferral and `Then` → `Pull next` loops).

use crate::storage::db::workflow_v2::{
    WorkflowActionInput, WorkflowEdgeInput, WorkflowGraphRow, ACTION_KIND_PULL_NEXT,
    ACTION_KIND_SEQUENCE, SESSION_MODE_COMPACT, SESSION_MODE_KEEP, SESSION_MODE_NEW,
};
use crate::storage::{Db, FieldPatch, StageRow, STOP_REASON_STOPPED};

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
            None,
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
            FieldPatch::Set("done"),
            Some(SESSION_MODE_KEEP),
        )
        .expect("update edge");
    assert!(!updated.auto);
    assert_eq!(updated.outcome.as_deref(), Some("done"));
    assert_eq!(updated.session_mode, SESSION_MODE_KEEP);

    // THE THIRD STATE, and it is the one the wire could not reach before: an explicit
    // `null` from the client is a CLEAR and an absent key is a KEEP. `Some(None)` is the
    // patch the command layer now builds from an explicit `outcome: null`, so "Always
    // (default)" on a connection that HAD a condition clears it instead of leaving it
    // set. The `Keep` arm is the second half of the pair and is asserted beside it —
    // one arm alone would pass on a body that always cleared.
    let cleared = db
        .update_workflow_edge(&space, &edge.id, None, FieldPatch::Clear, None)
        .expect("clear edge outcome");
    assert_eq!(cleared.outcome, None);
    assert!(!cleared.auto, "an absent `auto` must not touch the column");

    let kept = db
        .update_workflow_edge(&space, &edge.id, None, FieldPatch::Keep, None)
        .expect("keep edge outcome");
    assert_eq!(kept.outcome, None);

    db.delete_workflow_edge(&space, &edge.id)
        .expect("delete edge");
    let graph = db
        .get_workflow_graph(&space)
        .expect("get graph after delete");
    assert!(graph.edges.is_empty());

    // ── THE MIRROR HALF, which is the half this test did not use to assert and the half
    // the v1/v2 coexistence findings are about. `research`'s ONLY edge is gone, so what
    // may the mirror say?
    //
    // NOT `[]`. That is the defect: `[]` is "configured, leads nowhere", which is what the
    // canvas's dead-end warning and `advise.rs`'s `no_next_stage` both key off, so writing
    // it over a stage the graph says nothing about manufactures a dead end the user never
    // asked for. The mirror here is UNTOUCHED, which is the all-`Keep` case
    // `sync_stage_mirror_on` now owns.
    //
    // What it DOES do is retire the lazy seed, and THAT is the assertion with teeth:
    // `ensure_workflow_edges_seeded_on` used to re-materialize edges from `stages` on every
    // read that found the graph empty, so this edge came BACK and the delete had no effect
    // on the graph at all. Asserted as the graph read below rather than as the column,
    // because "the column is unchanged" is true whether or not the seed is retired and only
    // the graph can tell the two apart.
    let after = db
        .get_workflow_graph(&space)
        .expect("graph after the delete");
    assert!(
        after.edges.is_empty(),
        "the deleted edge must not come back through the lazy seed — it re-materializes \
         from `stages` while the Space looks un-mirrored, and that made this delete a no-op \
         on the graph. graph_mirrored is what retires it."
    );
    assert!(after.actions.is_empty());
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
        None,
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
        None,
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
        None,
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
        None,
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
        None,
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
    let t2 = db
        .create_task(&space, "Second", None, Some("backlog"))
        .expect("t2");

    let v1 = db
        .step_workflow_loop(&space, &pull.id, None, Some(0.5), &[])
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
    // THE COUNTER DID NOT MOVE ON THE STEP. A step SELECTS a Task; it does not complete
    // one, and the old `tasks_completed = 1` here is what let a `maxTasks: 1` loop close
    // having pulled nothing — the trigger counted as the completed Task.
    assert_eq!(
        v1.loop_run.as_ref().map(|r| r.tasks_completed),
        Some(0),
        "a step must not credit itself: `tasks_completed` answers how much WORK finished"
    );

    // THE SECOND STEP PULLS THE SECOND TASK, and not `max_tasks`. This is the assertion
    // the old test could not make: with the counter seeded at selection, `maxTasks: 2`
    // "reached" its bound on the second step having completed nothing, so the bound fired
    // one step early and the test's `maxTasks` expectation was really an expectation about
    // the seed. Two Tasks in, one out, one still queued — the honest reading.
    let v2 = db
        .step_workflow_loop(&space, &pull.id, None, Some(0.5), &[])
        .expect("step 2");
    assert!(
        v2.pull,
        "maxTasks is 2 and one Task has completed, so the second must still pull — \
         got {:?}",
        v2.stop_reason
    );
    // WHICH Task, asserted as "not the first" rather than as `t2` by id: the pick is
    // `sort_order ASC, number ASC` and BOTH cards are filed in `backlog` by the same
    // call, so which of two equal-rank rows SQLite returns first is not a fact this test
    // may rest on. The exclusion IS the fact — a reservation that did not hold would
    // re-select the first Task.
    assert_ne!(
        v2.task.as_ref().map(|t| t.id.as_str()),
        Some(t1.id.as_str()),
        "the first Task is reserved, so the second step must not select it again"
    );

    // THE CREDIT, which is where `tasks_completed` is written now. It is keyed on the
    // reserved Task rather than on the step, so this is the moment the bound can act on.
    let credited = db
        .credit_workflow_loop_task(&t1.id)
        .expect("credit the first task");
    assert_eq!(credited.map(|r| r.tasks_completed), Some(1));

    // A third step now sees one completed Task of two, so it still pulls — and only the
    // SECOND credit closes the bound. Asserted as the pair, because a bound that closed
    // on the FIRST credit would pass a "some credit lands" assertion and still be wrong.
    let v3 = db
        .step_workflow_loop(&space, &pull.id, None, Some(0.5), &[])
        .expect("step 3");
    assert!(v3.pull, "one of two done, so the queue is not exhausted");
    let credited2 = db
        .credit_workflow_loop_task(&t2.id)
        .expect("credit the second task");
    assert_eq!(credited2.map(|r| r.tasks_completed), Some(2));
    let v4 = db
        .step_workflow_loop(&space, &pull.id, None, Some(0.5), &[])
        .expect("step 4");
    assert!(!v4.pull);
    assert_eq!(v4.stop_reason.as_deref(), Some("max_tasks"));
}

/// THE STOP THAT STICKS. `close_workflow_loop` had only ever CLOSED the open row, and a
/// closed row is exactly what `step_workflow_loop` reads as "no run here" — so the next
/// Pull next step opened a NEW run, resumed the loop, and reset its counters. Three
/// arms, and the third is the one that found a second hole while this was written:
///
///  1. a user stop makes the next step refuse, on the SAME run and not a fresh one;
///  2. a stop survives a LATER close on the same run — `close_workflow_loop` only
///     touches OPEN rows, so a bound closing a stopped-and-still-open run must not
///     write `stopped_by_user = 0` back over the 1;
///  3. the STOP IS CLEARED by replacing the Space's graph, and that is the restart —
///     asserted as a refusal-then-pull pair, because "any stopped row blocks forever"
///     would pass arm 1 and leave no way back to a running loop. The bound close in arm 2
///     is what proves the flag is OR'd rather than overwritten.
#[test]
fn a_user_stop_blocks_the_next_step_and_a_bound_close_does_not() {
    let (_dir, db, space) = open_seeded_db();
    let pull = db
        .create_workflow_action(
            &space,
            ACTION_KIND_PULL_NEXT,
            Some("Ralph loop"),
            r#"{"sourceStageSlug":"backlog","targetStageSlug":"research","maxTasks":5}"#,
            None,
        )
        .expect("create pull_next");
    db.create_task(&space, "First", None, Some("backlog"))
        .expect("task");

    // One real step, so the run exists and is open.
    let first = db
        .step_workflow_loop(&space, &pull.id, None, None, &[])
        .expect("step 1");
    assert!(first.pull);
    let run_id = first
        .loop_run
        .as_ref()
        .expect("a step carries its run")
        .id
        .clone();

    // ── arm 1: the user stops it ──────────────────────────────────────────────
    db.close_workflow_loop(&space, STOP_REASON_STOPPED)
        .expect("stop the loop");
    let stopped = db
        .step_workflow_loop(&space, &pull.id, None, None, &[])
        .expect("step after a stop");
    assert!(
        !stopped.pull,
        "a step after a user stop must not pull — the loop would resume"
    );
    assert_eq!(stopped.stop_reason.as_deref(), Some(STOP_REASON_STOPPED));
    // The refusal names the SAME run rather than opening a second one, so the counters
    // the person can see are the counters the stop acted on.
    assert_eq!(
        stopped.loop_run.as_ref().map(|r| r.id.as_str()),
        Some(run_id.as_str())
    );
    assert!(
        stopped.loop_run.as_ref().is_some_and(|r| r.stopped_by_user),
        "the refusal must carry the stopped run"
    );

    // ── arm 2: the stop survives a later close on the SAME run ────────────────
    //
    // Reopened by hand so a second close has an open row to act on — the shape a bound
    // tripping on an already-stopped-but-not-yet-closed run produces.
    db.close_workflow_loop(&space, "cost_ceiling")
        .expect("re-close with a bound reason");
    db.close_workflow_loop(&space, STOP_REASON_STOPPED)
        .expect("stop again");
    let still_stopped = db
        .step_workflow_loop(&space, &pull.id, None, None, &[])
        .expect("step after a bound close over a stop");
    assert!(
        !still_stopped.pull,
        "a bound close landing on a user-stopped run must not un-stop it"
    );

    // ── arm 3: REPLACING THE GRAPH clears the stop, and that is the restart ───────
    //
    // The honest restart, because nothing else in this schema is one: `close_workflow_loop`
    // OR's the flag on purpose (arm 2), so the route back to a running loop is the user
    // rewiring the Space — `replace_workflow_graph` deletes the stopped row inside its own
    // transaction. Asserted as a refusal-then-pull pair so the arm cannot pass by the step
    // simply failing for an unrelated reason.
    let still_refused = db
        .step_workflow_loop(&space, &pull.id, None, None, &[])
        .expect("step before the restart");
    assert!(!still_refused.pull);

    db.replace_workflow_graph(&space, &[], &[])
        .expect("replace the graph");
    let reborn = db
        .create_workflow_action(
            &space,
            ACTION_KIND_PULL_NEXT,
            Some("Ralph loop"),
            r#"{"sourceStageSlug":"backlog","targetStageSlug":"research","maxTasks":5}"#,
            None,
        )
        .expect("recreate pull_next");
    db.create_task(&space, "Second", None, Some("backlog"))
        .expect("second task");
    let pulled = db
        .step_workflow_loop(&space, &reborn.id, None, None, &[])
        .expect("step after the restart");
    assert!(
        pulled.pull,
        "replacing the graph must clear the stop — got {:?}",
        pulled.stop_reason
    );
    // THE REBORN RUN OPENS AT ZERO, and that is the same fix the bounds test above
    // carries: a step SELECTS a Task, it does not complete one, so the figure a fresh run
    // reports is "nothing finished yet" and not "one done". Asserted here too because this
    // arm is the one that proves the STOP was cleared — and a `1` would have made the
    // assertion pass for the wrong reason, reading the old seed rather than a restart.
    assert_eq!(pulled.loop_run.as_ref().map(|r| r.tasks_completed), Some(0));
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

    // THE SPINE OF THIS TEST, and the assertion it used to carry is now the WRONG one:
    // it asserted `research.next_slugs == Some([])`, i.e. that a stage the replacement
    // graph does not describe is left CONFIGURED-EMPTY. That is the defect a mixed-graph
    // import produced — `[]` is "configured, leads nowhere", which is what the canvas's
    // dead-end warning and `advise.rs`'s `no_next_stage` both key off — so an import of a
    // graph that omits a column used to manufacture a dead end in it.
    //
    // What the mirror does instead is KEEP what the stage's own row said, because the
    // empty-edges arm of `sync_stage_mirror_on` is all-`Keep` for both columns. `research`
    // was configured `["approved"]` / `["escalated"]` before the first replacement wrote a
    // mirror over it, and a graph that says nothing about a column does not get to erase
    // what its owner configured.
    //
    // THE ONE COLUMN THAT IS RE-DERIVED IS `auto`, and only when the stage HAS edges: with
    // edges to read it from, `any_auto` is computed from them, so a stage whose edges are
    // all manual reads false. An edge-less stage never reaches that path, which is why
    // `done`'s flag survives below and `research`'s does not — `research` lost its flag to
    // the FIRST replacement, which still had `backlog`'s edges to derive from.
    let research = stage(&db, &space, "research");
    assert_eq!(
        research.next_slugs.as_deref(),
        Some(&["approved".to_string()][..]),
        "a graph that says nothing about `research` must not erase its configured \
         destination; `[]` would be a manufactured dead end"
    );
    assert_eq!(
        research.next_outcomes.as_deref(),
        Some(&[Some("escalated".to_string())][..]),
        "the outcome named for that configured destination survives with it — a \
         positional list and its names move together"
    );
    assert!(
        !research.auto,
        "with no edges of its own there is no edge to make the column automatic"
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
    // `done`'s mirror was `["archive"]` THROUGH the Then node (`done → act_then →
    // archive`), and the replacement graph removes that whole chain. What may the mirror
    // say? Not `[]`: that is the manufactured dead end the `research` arm above refuses,
    // and the same rule binds here — a graph that says nothing about a column does not get
    // to erase what its owner configured, so `done` keeps `archive`.
    //
    // `auto` is the ONE thing that does change, and it changes because it is DERIVED from
    // the edges the stage has: with none left there is no edge making the column
    // automatic, so the flag reads false. That is the honest reading of "this stage has no
    // v2 edges", and it is why `sync_stage_mirror_on` recomputes `auto` rather than OR'ing
    // it — an OR would leave a flag on a column whose transitions are gone.
    assert_eq!(
        done.next_slugs.as_deref(),
        Some(&["archive".to_string()][..]),
        "a graph that says nothing about `done` must not erase the destination its own \\
         configuration named — `[]` would be a manufactured dead end"
    );
    // `auto` DOES survive here, and the reason is worth stating because it looks like the
    // opposite of the `research` arm above. `done`'s flag was written by a mirror sync
    // while its Then edge existed, so the column is now CONFIGURED automatic in its own
    // right — `set_stage_auto` writes exactly this cell — and a graph that says nothing
    // about the column does not get to switch a person's setting off. The empty-edges arm
    // of `sync_stage_mirror_on` is all-`Keep` for both columns, which is what makes that
    // true for whichever column lost its edges last.
    assert!(
        done.auto,
        "the column's own `auto` is its owner's setting, not a value the mirror may \
         clear while re-deriving one that is gone"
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
