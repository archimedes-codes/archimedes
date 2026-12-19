//! The **workflow-V2 rules and the Ralph loop run** — the second subject child of
//! [`super::workflow_v2`], and ADR 0113's mirror rule applied to a split the test class's
//! own 1,000-code-line gate forced.
//!
//! ## WHY THIS CHILD EXISTS AND WHERE THE LINE FALLS
//!
//! [`super::workflow_v2`] is the child for the GRAPH: the two tables' rows, their CRUD
//! verbs, the lazy seed and the whole-graph replacement. This child is the two subjects
//! that hang off that graph rather than off its rows:
//!
//!  1. **the write-boundary RULES** — what a `Then` node may and may not connect to, what
//!     a Stage's `auto` flag has to carry onto the edges that leave it, and where a
//!     spliced edge's position comes from. Every one of these is a rule about what the
//!     graph is ALLOWED to say, checked at the write rather than at the read;
//!  2. **the loop RUN** — `workflow_loop_runs`' counters, its reservation, its
//!     attribution and its bounds.
//!
//! They are one child and not two because they fail together in practice: a rule that
//! lets a graph the runtime cannot execute is what makes a loop's counters meaningless,
//! and the reservation is what stops a bound from counting work twice.
//!
//! The fixture is [`super::support`]'s, for the reason the sibling `advise` children give:
//! more than one subject child reads it. `open_seeded_db` stayed in the parent because the
//! GRAPH cases there still call it directly.
//!
//! ## What is deliberately NOT mocked
//!
//! Every assertion drives a real `Db` through real SQL. The rules below are enforced in
//! Rust and the reservation is a row in a table, so a stub would assert the stub.

use rusqlite::params;

use crate::storage::db::workflow_v2::{
    ACTION_KIND_PULL_NEXT, ACTION_KIND_SEQUENCE, SESSION_MODE_NEW,
};

/// A fresh `Db` on a scratch file, with the default board seeded — the same fixture the
/// parent child's `open_seeded_db` builds, and the reason it lives in [`super::support`].
fn open_seeded_db() -> (tempfile::TempDir, crate::storage::Db, String) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = crate::storage::Db::open(&dir.path().join("test.db")).expect("open db");
    let space = "/tmp/workflows-v2-rules-test".to_string();
    db.get_board(&space).expect("seed default stages");
    (dir, db, space)
}

// ── The one-Stage / one-Pull-next rule, counted per SOURCE and not per port ─────
//
// Both halves are the same defect seen from two directions: `advise.rs` resolves a Then's
// outputs to one Stage and at most one Pull next, and the write boundary used to let a
// graph be drawn that the runtime could not execute. A Then wired to two Stages was
// reachable by reconnecting the SAME port (`e.source_port != source_port` meant the
// comparison could never be true), and a Then wired to two Pull next actions was reachable
// by any route at all — the first was silently skipped by `follow_up.is_none()` and so was
// the second.
#[test]
fn a_then_cannot_take_a_second_stage_or_a_second_pull_next() {
    let (_dir, db, space) = open_seeded_db();
    let then = db
        .create_workflow_action(&space, ACTION_KIND_SEQUENCE, Some("Then"), "{}", None)
        .expect("create then");
    let pull_a = db
        .create_workflow_action(&space, ACTION_KIND_PULL_NEXT, Some("Pull A"), "{}", None)
        .expect("create pull A");
    let pull_b = db
        .create_workflow_action(&space, ACTION_KIND_PULL_NEXT, Some("Pull B"), "{}", None)
        .expect("create pull B");
    db.upsert_workflow_edge(
        &space,
        None,
        "stage",
        "research",
        "out",
        "action",
        &then.id,
        true,
        None,
        SESSION_MODE_NEW,
        None,
    )
    .expect("research -> then");

    // THE FIRST Stage output lands, and the first Pull next lands with it. Both are the
    // chain a Then CAN own, and asserting them first is what makes the two refusals below
    // refusals about a SECOND thing rather than about an empty node.
    db.upsert_workflow_edge(
        &space,
        None,
        "action",
        &then.id,
        "1",
        "stage",
        "approved",
        true,
        None,
        SESSION_MODE_NEW,
        None,
    )
    .expect("then -> first stage");
    db.upsert_workflow_edge(
        &space,
        None,
        "action",
        &then.id,
        "2",
        "action",
        &pull_a.id,
        true,
        None,
        SESSION_MODE_NEW,
        None,
    )
    .expect("then -> first pull next");

    // A SECOND Stage output on a DIFFERENT port was always refused; kept as the baseline.
    let other_port = db.upsert_workflow_edge(
        &space,
        None,
        "action",
        &then.id,
        "3",
        "stage",
        "done",
        true,
        None,
        SESSION_MODE_NEW,
        None,
    );
    assert!(
        other_port.is_err(),
        "a second Stage output must be refused on any port"
    );

    // THE HOLE, and it is the same port: reconnecting port `1` to a second Stage passed
    // before, because the predicate compared `e.source_port != source_port` — which is
    // false for every edge the write is about, so `any()` could never fire. The canvas
    // permits the drag (it writes whatever port the drag started on), so this was a real
    // reachable graph shape and not a theoretical one.
    let same_port = db.upsert_workflow_edge(
        &space,
        None,
        "action",
        &then.id,
        "1",
        "stage",
        "done",
        true,
        None,
        SESSION_MODE_NEW,
        None,
    );
    let refusal = same_port.expect_err("the SAME port must not open a second Stage output");
    assert!(
        refusal.to_string().contains("at most one Stage"),
        "the refusal names the rule it enforced; got `{refusal}`"
    );

    // A SECOND Pull next, which nothing refused at all: `advise.rs` assigns `follow_up`
    // only while it is `None`, so the second one was drawn and silently skipped.
    let second_pull = db.upsert_workflow_edge(
        &space,
        None,
        "action",
        &then.id,
        "4",
        "action",
        &pull_b.id,
        true,
        None,
        SESSION_MODE_NEW,
        None,
    );
    let pull_refusal = second_pull.expect_err("a second Pull next output must be refused");
    assert!(
        pull_refusal.to_string().contains("at most one Pull next"),
        "the refusal names the rule it enforced; got `{pull_refusal}`"
    );

    // The graph is unchanged by all three refusals — a rejected write writes nothing.
    let edges = db.get_workflow_graph(&space).expect("graph").edges;
    let then_outs: Vec<_> = edges
        .iter()
        .filter(|e| e.source_kind == "action" && e.source_id == then.id)
        .collect();
    assert_eq!(
        then_outs.len(),
        2,
        "a Then holds exactly the two outputs the runtime can execute — got {then_outs:?}"
    );
}

// ── `set_stage_auto` writes the EDGES, which is the half that reaches the runtime ──
//
// `advise.rs` reads `workflow_edges` whenever a stage HAS them and only falls back to
// `stages.auto` for one that has none, so writing the column alone moved a value the
// runtime never reads. The switch flipped, the mirror moved with it, and the card kept
// taking the transition it already had.
#[test]
fn set_stage_auto_carries_the_flag_onto_every_v2_edge_that_leaves_the_stage() {
    let (_dir, db, space) = open_seeded_db();
    db.upsert_workflow_edge(
        &space,
        None,
        "stage",
        "research",
        "out",
        "stage",
        "approved",
        false,
        None,
        SESSION_MODE_NEW,
        None,
    )
    .expect("research -> approved");
    db.upsert_workflow_edge(
        &space,
        None,
        "stage",
        "research",
        "out",
        "stage",
        "done",
        false,
        None,
        SESSION_MODE_NEW,
        None,
    )
    .expect("research -> done");
    db.set_stage_auto(&space, "research", true)
        .expect("set the column auto");

    let graph = db.get_workflow_graph(&space).expect("graph");
    let research: Vec<bool> = graph
        .edges
        .iter()
        .filter(|e| e.source_kind == "stage" && e.source_id == "research")
        .map(|e| e.auto)
        .collect();
    assert_eq!(
        research,
        vec![true, true],
        "every outgoing edge carries the flag the column now holds — the runtime reads \
         these, not `stages.auto`"
    );

    // AND BACK OFF, because a switch that only goes one way is not a switch.
    db.set_stage_auto(&space, "research", false)
        .expect("clear the column auto");
    let back: Vec<bool> = db
        .get_workflow_graph(&space)
        .expect("graph")
        .edges
        .iter()
        .filter(|e| e.source_kind == "stage" && e.source_id == "research")
        .map(|e| e.auto)
        .collect();
    assert_eq!(back, vec![false, false]);
}

// ── The splice's position, which decides which edge the advice resolves ─────────
//
// A replacement edge gets a fresh id, so `upsert_workflow_edge` cannot match it to the row
// it replaces and appends at `MAX(sort_order) + 1` — while `advise.rs` picks
// `v2_edges[0]` for an unnamed outcome. Inserting X into `A → B` beside an existing
// `A → C` therefore made advice choose C.
#[test]
fn an_explicit_sort_order_keeps_a_spliced_edge_in_the_slot_it_replaced() {
    let (_dir, db, space) = open_seeded_db();
    let first = db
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
            SESSION_MODE_NEW,
            None,
        )
        .expect("first edge");
    let second = db
        .upsert_workflow_edge(
            &space,
            None,
            "stage",
            "research",
            "out",
            "stage",
            "done",
            true,
            None,
            SESSION_MODE_NEW,
            None,
        )
        .expect("second edge");

    // An ORDINARY append takes the default, and the default is the tail. Asserted because
    // it is the case the explicit position must not disturb.
    let appended = db
        .upsert_workflow_edge(
            &space,
            None,
            "stage",
            "research",
            "out",
            "stage",
            "review",
            true,
            None,
            SESSION_MODE_NEW,
            None,
        )
        .expect("appended edge");
    assert_eq!(appended.sort_order, second.sort_order + 1);

    // THE SPLICE: a new id carrying the REPLACED edge's position lands there, not at the
    // tail. Without the parameter this asserts `second.sort_order + 1` and the advice's
    // head rule picks `approved` — a different connection than the one being split.
    let spliced = db
        .upsert_workflow_edge(
            &space,
            None,
            "stage",
            "research",
            "out",
            "stage",
            "qa",
            true,
            None,
            SESSION_MODE_NEW,
            Some(first.sort_order),
        )
        .expect("spliced edge");
    assert_eq!(
        spliced.sort_order, first.sort_order,
        "a splice takes the position of the edge it replaces"
    );

    // And the head of the source's list is the SPLICE, which is the fact the advice
    // reads — `edges_from_source_on`'s ORDER BY is the same one `advise.rs` resolves
    // through, so asserting the head asserts the resolution and not merely the column.
    // THE RESOLUTION, asserted as a SET MEMBERSHIP and not as "the first row".
    // `edges_from_source_on` orders by `CAST(source_port AS INTEGER), sort_order, id`, so
    // two edges sharing a position are broken by their UUIDs and the winner is not a fact
    // this test may rest on — an earlier draft asserted the head and was FLAKY for exactly
    // that reason, which is the same class of mistake as asserting which of two
    // equal-`sort_order` cards a pick returns.
    //
    // What IS a fact, and what the finding is about, is that the splice lands IN THE
    // REPLACED EDGE'S SLOT: before the fix it took `MAX(sort_order) + 1` and sat strictly
    // AFTER every edge the source already had, so the advice's head rule resolved one of
    // them and never the splice.
    let rows: Vec<(String, i64)> = db
        .conn
        .lock()
        .expect("db mutex poisoned")
        .prepare(
            "SELECT id, sort_order FROM workflow_edges \
             WHERE space_path = ?1 AND source_kind = 'stage' AND source_id = 'research'",
        )
        .expect("prepare")
        .query_map(params![space], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .expect("query")
        .collect::<Result<Vec<_>, _>>()
        .expect("rows");
    let splice_order = rows
        .iter()
        .find(|(id, _)| *id == spliced.id)
        .map(|(_, order)| *order)
        .expect("the splice is in the table");
    assert_eq!(
        splice_order, first.sort_order,
        "the splice took the position of the edge it replaced"
    );
    assert_eq!(
        splice_order,
        rows.iter().map(|(_, o)| *o).min().expect("rows"),
        "and it is at the HEAD of the source's list, which is what `advise.rs` picks for \
         an unnamed outcome — the appended position it used to take sat strictly after \
         every edge the source already had"
    );
}

// ── The reservation: a Task a loop selected is held until its work settles ────────
//
// Selection happens under the mutex but the MOVE happens later, in `launchTaskSession`,
// after the caller has read its catalogs — so two steps inside that window could both pick
// the same Task and both advance the counters for one piece of work.
#[test]
fn a_selected_task_is_reserved_until_it_settles_and_release_gives_it_back() {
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
    let t1 = db
        .create_task(&space, "First", None, Some("backlog"))
        .expect("t1");
    let t2 = db
        .create_task(&space, "Second", None, Some("backlog"))
        .expect("t2");

    let v1 = db
        .step_workflow_loop(&space, &pull.id, None, None, &[])
        .expect("step 1");
    assert!(v1.pull);
    let picked = v1.task.clone().expect("a pull carries a task");
    let run_id = v1
        .loop_run
        .as_ref()
        .expect("a step carries its run")
        .id
        .clone();

    // THE SECOND STEP SKIPS IT, even though the queue still has work. This is the whole
    // reservation: without the pick row written at selection the second step re-selected
    // `t1` and both steps advanced the counters for one card.
    let v2 = db
        .step_workflow_loop(&space, &pull.id, None, None, &[])
        .expect("step 2");
    assert!(v2.pull, "the queue is not empty");
    assert_ne!(
        v2.task.as_ref().map(|t| t.id.as_str()),
        Some(picked.id.as_str()),
        "the reserved Task must not be selectable twice"
    );
    assert_eq!(
        v2.task.as_ref().map(|t| t.id.as_str()),
        Some(t2.id.as_str()),
        "and the only other queued Task is the one that gets pulled"
    );

    // THE CREDIT SPENDS THE RESERVATION, which is what makes the Task eligible again once
    // its work is done.
    db.credit_workflow_loop_task(&picked.id).expect("credit");
    // The RELEASE half of the reservation: a pick that is given back makes the Task
    // eligible again, which is what stops a launch that resolved without starting work
    // from costing the card for the life of the app.
    db.release_workflow_loop_pick(&run_id, &t2.id)
        .expect("release the second pick");
    let v3 = db
        .step_workflow_loop(&space, &pull.id, None, None, &[])
        .expect("step 3");
    assert!(v3.pull, "one Task remains eligible after the release");
    assert_eq!(
        v3.task.as_ref().map(|t| t.id.as_str()),
        Some(t1.id.as_str()),
        "the credited Task is eligible again"
    );
}

// ── Failure attribution: a card that never joined the loop cannot charge it ───────
#[test]
fn a_failure_is_charged_only_to_the_loop_that_selected_the_task() {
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
    let t1 = db
        .create_task(&space, "First", None, Some("backlog"))
        .expect("t1");
    let stranger = db
        .create_task(&space, "An unrelated card", None, Some("backlog"))
        .expect("stranger");

    let v1 = db
        .step_workflow_loop(&space, &pull.id, None, None, &[])
        .expect("step 1");
    assert!(v1.pull);

    // A failure reported for a task the loop never selected is DECLINED, and the row is
    // untouched. This is the case that let an unrelated cancelled card in the same Space
    // increment another loop's counter and, at the limit, stop it.
    let declined = db
        .record_workflow_loop_failure(&space, None, Some(&pull.id), Some(&stranger.id))
        .expect("report for a stranger");
    assert!(
        declined.is_none(),
        "a task this loop did not select cannot be charged"
    );
    let unchanged = db.get_workflow_graph(&space).expect("graph").active_loop;
    assert_eq!(unchanged.map(|r| r.consecutive_failures), Some(0));

    // The SAME report against the task the loop DID select is charged.
    let charged = db
        .record_workflow_loop_failure(&space, None, Some(&pull.id), Some(&t1.id))
        .expect("report for the pulled task");
    assert_eq!(charged.map(|r| r.consecutive_failures), Some(1));

    // AND A REPORT FOR A DIFFERENT ACTION IS DECLINED TOO — the identity check is the
    // action as well as the task, so a second Pull next node in the Space cannot charge
    // this one's run.
    let other = db
        .create_workflow_action(
            &space,
            ACTION_KIND_PULL_NEXT,
            Some("Another loop"),
            r#"{"sourceStageSlug":"backlog","targetStageSlug":"research"}"#,
            None,
        )
        .expect("create the second pull_next");
    let wrong_action = db
        .record_workflow_loop_failure(&space, None, Some(&other.id), Some(&t1.id))
        .expect("report under the wrong action");
    assert!(
        wrong_action.is_none(),
        "another action cannot charge this run"
    );
}

// ── The step's action must own the run it is advancing ──────────────────────────
#[test]
fn a_step_from_a_different_action_does_not_advance_another_actions_run() {
    let (_dir, db, space) = open_seeded_db();
    let pull_a = db
        .create_workflow_action(
            &space,
            ACTION_KIND_PULL_NEXT,
            Some("Loop A"),
            r#"{"sourceStageSlug":"backlog","targetStageSlug":"research","maxTasks":5}"#,
            None,
        )
        .expect("create A");
    let pull_b = db
        .create_workflow_action(
            &space,
            ACTION_KIND_PULL_NEXT,
            Some("Loop B"),
            r#"{"sourceStageSlug":"backlog","targetStageSlug":"done","maxTasks":1}"#,
            None,
        )
        .expect("create B");
    db.create_task(&space, "First", None, Some("backlog"))
        .expect("task");

    let v1 = db
        .step_workflow_loop(&space, &pull_a.id, None, None, &[])
        .expect("step A");
    assert!(v1.pull);

    // B steps in the same Space. It used to load B's bounds and source Stage and then
    // WRITE A's row — so B's `maxTasks: 1` closed A's loop with B's number.
    let v2 = db
        .step_workflow_loop(&space, &pull_b.id, None, None, &[])
        .expect("step B");
    assert!(!v2.pull, "B must not pull on A's run");
    let reason = v2.stop_reason.clone().expect("a refusal names why");
    assert!(
        reason.starts_with("action_mismatch"),
        "the refusal says the run belongs to another action; got `{reason}`"
    );
    assert!(
        reason.contains(&pull_a.id),
        "and it names the run's owner rather than leaving the caller to guess; got `{reason}`"
    );

    // A's own run is still open and still A's.
    let graph = db.get_workflow_graph(&space).expect("graph");
    let open = graph.active_loop.expect("A's run is still open");
    assert_eq!(open.action_id, pull_a.id);
    assert_eq!(open.total_steps, 1, "B's step did not advance A's counters");
}
