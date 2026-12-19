//! Tests for the **Ralph loop run's COST COUNTER** — what the loop's USD ceiling is
//! judged against when a step arrives carrying a card identity, and how ADR 0082's
//! `NULL` ≠ `0` discipline survives that read.
//!
//! ## WHY THIS CHILD EXISTS
//!
//! Every other workflow test child calls `step_workflow_loop` with
//! `origin_task_id: None`, which is why a read that could not execute shipped green:
//! `SELECT cost_usd FROM tasks WHERE …` named a column `tasks` has never had, `.ok()`
//! swallowed the prepare failure, and `card_cost` was `None` on EVERY call. A bound
//! nobody exercises is a bound nobody notices is inert, so the path this child pins is
//! the one all its siblings left unexercised — the card's own spend, folded from the
//! Sessions linked to it, and the two ways that fold can be wrong (a figure that never
//! arrives, and a phantom `$0.00` where no figure exists).
//!
//! Both children of `workflow_v2` keep their own subjects; this is the third, named for
//! it rather than folded into either, and `docs/agents/file-size.md`'s rule is what makes
//! the child-by-subject the answer here rather than a threshold edit.
//!
//! ## What is deliberately NOT mocked
//!
//! Every assertion drives a real `Db` through real SQL: the figure is a fold over two
//! real tables, so a stub would assert the stub. Nothing here hand-writes a row the
//! application could not have written — the one raw read is a CONTROL assertion (the sum
//! over the whole link table, which proves the card-scoped figure below is a scoping fact
//! rather than an absent row), and it is spelled out at its call site.

use crate::storage::db::workflow_v2::ACTION_KIND_PULL_NEXT;
use uuid::Uuid;

/// A fresh `Db` on a scratch file with the default board seeded — the same fixture the
/// two sibling children open with.
///
/// The Space path is DERIVED FROM A UUID rather than being a constant, and that is not
/// tidiness: `step_workflow_loop` looks its run up by `space_path` ALONE, so two tests
/// running in parallel under one hardcoded path read each other's open run and refuse with
/// `action_mismatch` — a flake that reads like a product defect. Every `Db` here is a
/// fresh file in a fresh scratch dir, so a fresh path per fixture is what the fixture's
/// own isolation was already implying.
fn open_seeded_db() -> (tempfile::TempDir, crate::storage::Db, String) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = crate::storage::Db::open(&dir.path().join("test.db")).expect("open db");
    let space = format!("/tmp/workflow-loop-cost/{}", Uuid::new_v4());
    db.get_board(&space).expect("seed default stages");
    (dir, db, space)
}

/// A `pull_next` action with `ceiling_usd` set — the bound these tests are about.
fn pull_with_ceiling(db: &crate::storage::Db, space: &str, ceiling_usd: f64) -> String {
    db.create_workflow_action(
        space,
        ACTION_KIND_PULL_NEXT,
        Some("Ralph loop"),
        &format!(r#"{{"sourceStageSlug":"backlog","targetStageSlug":"research","ceilingUsd":{ceiling_usd}}}"#),
        None,
    )
    .expect("create pull_next")
    .id
}

/// A card filed in `backlog`, the Stage a `pull_next` reads.
fn backlog_card(db: &crate::storage::Db, space: &str, title: &str) -> String {
    db.create_task(space, title, None, Some("backlog"))
        .expect("create_task")
        .id
}

/// A recorded Session linked to `task_id`, carrying `cost` when there is one.
///
/// `None` is ADR 0082's "never reported": `record_session_cost` is a SNAPSHOT write, so
/// skipping it leaves `sessions.cost_usd` `NULL` rather than writing a zero.
fn linked_session(db: &crate::storage::Db, session_id: &str, task_id: &str, cost: Option<f64>) {
    let mut info = super::support::title_session(session_id);
    info.cwd = std::path::PathBuf::from("/tmp/loop-cost");
    db.record_session(&info).expect("record_session");
    if let Some(total) = cost {
        db.record_session_cost(session_id, total)
            .expect("record_session_cost");
    }
    db.link_session(task_id, session_id, None)
        .expect("link_session");
}

/// The `workflow_loop_runs.total_cost_usd` the row actually holds, read back through raw
/// SQL rather than through the verdict — the counter is a row fact, and a verdict that
/// reported a figure the write never made would pass an assertion built on it alone.
fn run_cost(db: &crate::storage::Db, action_id: &str) -> Option<f64> {
    db.conn
        .lock()
        .expect("db mutex poisoned")
        .query_row(
            "SELECT total_cost_usd FROM workflow_loop_runs WHERE action_id = ?1",
            rusqlite::params![action_id],
            |row| row.get::<_, Option<f64>>(0),
        )
        .expect(
            "the loop run row exists — a test that reads this before any step ran is \
                 reading a row no step has written",
        )
}

/// THE PULL'S OWN ELIGIBILITY, pinned next to the cost pins because it decides whether a
/// cost figure can be read off a step at all: a card that is IN the source Stage is
/// selectable by the step that runs the loop, and the pick is by `sort_order ASC, number
/// ASC`. Every card `create_task` files in one Stage lands at the same `sort_order` with a
/// strictly increasing `number`, so the queue comes back INSERTION ORDER — which is the
/// fact these tests need in order to say WHICH card a step pulled.
///
/// (A step does not exclude the card it was handed: `origin_task_id` names the card whose
/// turn is stepping, and nothing in the selection predicates it out. That is worth a pin
/// of its own here rather than an assumption in four other tests.)
#[test]
fn a_step_selects_cards_in_the_source_stage_in_insertion_order() {
    let (_dir, db, space) = open_seeded_db();
    let pull = pull_with_ceiling(&db, &space, 100.0);
    let stepping = backlog_card(&db, &space, "the card whose turn is stepping");
    // A second card behind it, so the queue has more than one candidate and the
    // first-is-pulled fact below is not an accident of an empty queue.
    backlog_card(&db, &space, "a queued card");
    // A card in a LATER Stage is not in the source Stage's queue at all.
    let elsewhere = db
        .create_task(&space, "a card already in research", None, Some("research"))
        .expect("create_task")
        .id;

    let verdict = db
        .step_workflow_loop(&space, &pull, Some(&stepping), None, &[])
        .expect("step");

    let picked = verdict.task.expect("the step pulls a card");
    assert_ne!(
        picked.id, elsewhere,
        "a card outside the source Stage is not a candidate"
    );
    assert_eq!(
        picked.stage_slug, "backlog",
        "and what came back is a card from the Stage the action reads"
    );
    // The stepping card was filed FIRST, so it is first in the queue — a step that
    // excluded it would have pulled `queued` instead, which is the shape the four cost
    // tests below depend on not happening.
    assert_eq!(
        picked.id, stepping,
        "the card whose turn is stepping is still in the source Stage, so it is still \
         first in the queue — a step does not exclude the card it was handed"
    );
}

/// THE CUMULATIVE FIGURE THE CEILING IS JUDGED AGAINST. A step carrying a card identity
/// charges the loop the card's WHOLE spend — the sum over its linked Sessions — and the
/// caller's per-turn delta is the run's seed when there is no card figure to seed with.
///
/// This is the pin that was missing. The read it covers selected `tasks.cost_usd`, a
/// column that does not exist, so `.ok().flatten()` made `card_cost` `None` forever and
/// every figure below arrived as the bare delta. The loop therefore passed its ceiling
/// having recorded one turn's spend out of a task-run that had spent several dollars.
#[test]
fn a_step_carrying_a_card_charges_the_loops_counter_with_that_cards_whole_spend() {
    let (_dir, db, space) = open_seeded_db();
    let pull = pull_with_ceiling(&db, &space, 100.0);
    let card = backlog_card(&db, &space, "the card whose turn is stepping");
    // Two turns already recorded against the card: a research Session and an
    // implementation Session. Together they are the task-run's accumulated spend.
    linked_session(&db, "sess-research", &card, Some(3.00));
    linked_session(&db, "sess-impl", &card, Some(1.25));
    // A second card in the queue, so the step has two candidates rather than one.
    backlog_card(&db, &space, "a card queued behind it");

    let verdict = db
        .step_workflow_loop(&space, &pull, Some(&card), Some(0.50), &[])
        .expect("step");

    assert!(
        verdict.pull,
        "the ceiling is 100 and 4.75 is nowhere near it — got {:?}",
        verdict.stop_reason
    );
    // WHICH card was pulled is a fact this fixture CAN state, because `create_task` hands
    // out a strictly increasing `number` inside one Stage while every card lands at the
    // same `sort_order` — so the pick (`sort_order ASC, number ASC`) is insertion order
    // (pinned by `a_step_selects_cards_in_the_source_stage_in_insertion_order` below).
    let pulled = verdict.task.expect("the step pulls a card");
    assert_eq!(
        pulled.id, card,
        "the stepping card was filed first, so it is first in the queue — a step does not \
         exclude the card it was handed"
    );
    assert_eq!(pulled.stage_slug, "backlog", "and it is a queued card");
    // THE FIGURE, and it is the card's fold ALONE — `4.25`, not `4.75`. A NEW run seeds at
    // `card_cost.or(cost_delta_usd)`, so the caller's delta is NOT stacked on the card's
    // figure: `sessions.cost_usd` is a SNAPSHOT of each Session's whole spend, so the fold
    // already contains the turn this step's delta describes and adding it would count that
    // turn twice. The delta is not lost, it is the fallback — and the next assertion is
    // the arm where it is added rather than fallen back on.
    assert_eq!(
        verdict.loop_run.as_ref().and_then(|run| run.total_cost_usd),
        Some(4.25),
        "3.00 + 1.25 of card spend, with the 0.50 delta as the `or` fallback rather than \
         an addition onto a figure that already holds that turn"
    );
    assert_eq!(
        run_cost(&db, &pull),
        Some(4.25),
        "and the counter is a ROW fact, not just a figure in the verdict"
    );

    // THE DELTA'S OWN ARM, reached the way the CLAIM path reaches it: a step with NO card
    // identity. The row carries the 4.25 forward and ADDS this turn's 0.30, which is the
    // `acc + delta` arm of the same match — the one place the caller's figure is added
    // rather than used as the seed.
    let continued = db
        .step_workflow_loop(&space, &pull, None, Some(0.30), &[])
        .expect("a step with no card identity");
    assert_eq!(
        continued
            .loop_run
            .as_ref()
            .and_then(|run| run.total_cost_usd),
        Some(4.55),
        "4.25 carried forward plus the 0.30 delta"
    );
}

/// ADR 0082's `NULL` ≠ `0`, at the loop's bound: a card that NEVER reported money
/// contributes nothing (`None`), a card that reported a real zero contributes `Some(0.0)`.
///
/// The two arms are one pin because the failure has two faces. A fold that seeded its
/// accumulator at `0.0` would turn "never reported" into a phantom `$0.00` on a card that
/// has spent nothing measurable — harmless against a real ceiling but fatal against the
/// discipline the comment on the read insists on. A fold that collapsed the two would
/// make a reported `$0.00` indistinguishable from no figure at all.
#[test]
fn a_card_that_never_reported_contributes_no_figure_and_a_reported_zero_is_some_zero() {
    // EACH ARM GETS ITS OWN Space, and the reason is a refusal `step_workflow_loop` owns
    // rather than a fixture convenience: the run lookup is Space-scoped, so a step under a
    // different `pull_next` action in the SAME Space reads the open run and refuses with
    // `action_mismatch` instead of advancing it. A loop belongs to the action that opened
    // it, so two arms sharing a Space would have to share a run — and arm 2 needs a run it
    // opens itself.
    let (_dir, db, blank_space) = open_seeded_db();
    let (_zero_dir, zero_db, zero_space) = open_seeded_db();

    // ── arm 1: a card whose Sessions reported NOTHING ─────────────────────────
    let unmeasured = pull_with_ceiling(&db, &blank_space, 100.0);
    let blank_card = backlog_card(&db, &blank_space, "never reported");
    linked_session(&db, "sess-blank-a", &blank_card, None);
    linked_session(&db, "sess-blank-b", &blank_card, None);

    let verdict = db
        .step_workflow_loop(&blank_space, &unmeasured, Some(&blank_card), None, &[])
        .expect("step with no figure anywhere");
    let fresh = verdict
        .loop_run
        .as_ref()
        .expect("a step that pulls carries the run it opened");
    assert!(
        fresh.total_cost_usd.is_none(),
        "two Sessions that never reported a figure sum to NULL, not to a free $0.00 — \
         a ceiling must not be judged against a phantom zero"
    );
    assert_eq!(
        run_cost(&db, &unmeasured),
        None,
        "and `None` is written as `NULL`, not as `0.0`"
    );

    // ── arm 2: a card whose ONE Session reported a real zero ──────────────────
    //
    // A CONTINUATION ON ITS OWN RUN, because a NEW run opens at
    // `card_cost.or(cost_delta_usd)` and `Some(0.0).or(..)` IS `Some(0.0)` — but so is a
    // run that opened before this card reported anything, and the figure a ceiling is
    // judged against is the ACCUMULATED one. So step 1 establishes a run with no figure at
    // all (arm 1's shape) and step 2 — the one carrying the reported zero — is where
    // `Some(0.0)` has to land.
    //
    // THE CONTROL IS THE UNLINKED SESSION, and it is what makes the assertion below a
    // pinning statement rather than a restatement: this Space holds a Session that reported
    // the same `0.0` and is linked to NO card, so a fold that walked the `sessions` table
    // instead of the card's links would read `Some(99.00)` here. `Option<f64>` has no
    // `PartialEq`, so presence is asserted first and the value second —
    // `assert_eq!(opt.map(|x| x.is_some()), Some(true))` would compare `Option<bool>` and
    // answer FALSE for the wrong reason whenever the run row were absent for another cause.
    let measured = pull_with_ceiling(&zero_db, &zero_space, 100.0);
    let unlinked = backlog_card(&zero_db, &zero_space, "linked to nothing");
    linked_session(&zero_db, "sess-unlinked-zero", &unlinked, Some(99.00));
    let zero_card = backlog_card(&zero_db, &zero_space, "reported a real zero");
    // Step 1 OPENS the run with no figure at all, which is arm 1's shape and the state this
    // arm reads from. The `pull` assertion is what makes that state real rather than
    // assumed: a step that did not pull would have closed the run it had just opened, and
    // the continuation below would then be reading a row that no longer exists.
    let opened = zero_db
        .step_workflow_loop(&zero_space, &measured, None, None, &[])
        .expect("step 1 opens the run with no figure");
    assert!(
        opened.pull,
        "the run must still be OPEN for the continuation below — got {:?}",
        opened.stop_reason
    );
    let run_id = opened
        .loop_run
        .as_ref()
        .expect("a step that pulls carries its run")
        .id
        .clone();

    linked_session(&zero_db, "sess-zero", &zero_card, Some(0.0));
    let verdict = zero_db
        .step_workflow_loop(&zero_space, &measured, Some(&zero_card), None, &[])
        .expect("step with a reported zero");
    let run = verdict.loop_run.expect("the step carries its run");
    assert_eq!(
        run.id, run_id,
        "the SAME run is being advanced, so the figure below lands on the row step 1 \
         opened rather than on a second one"
    );
    assert!(
        run.total_cost_usd.is_some(),
        "a figure a model call actually reported is a FIGURE: the run carries `Some(_)` \
         where the step above carried `None`, and that is the whole distinction"
    );
    assert_eq!(
        run.total_cost_usd,
        Some(0.0),
        "and the figure is the card's OWN `0.0` — not the 99.00 a Session linked to no \
         card reported, which is the fold this pin exists to keep honest"
    );
    assert_eq!(
        run_cost(&zero_db, &measured),
        Some(0.0),
        "and the row holds `0.0` rather than `NULL` — a ceiling may now be judged against \
         it, where the step above had nothing to judge"
    );
}

/// The counter ACCUMULATES over the loop, which is what makes the ceiling a bound over
/// the LOOP rather than over one step: `workflow_loop_runs.total_cost_usd` is the running
/// total, so each step's figure is ADDED to the row's and not written over it.
#[test]
fn the_loop_counter_accumulates_rather_than_being_rewritten_each_step() {
    let (_dir, db, space) = open_seeded_db();
    let pull = pull_with_ceiling(&db, &space, 100.0);
    let stepping = backlog_card(&db, &space, "the card whose turns are stepping");
    linked_session(&db, "sess-one", &stepping, Some(2.00));
    backlog_card(&db, &space, "the card each step pulls");

    // THE FRESH RUN'S SEED. A NEW run opens at `card_cost.or(cost_delta_usd)` — the card's
    // figure OR the caller's delta, NOT their sum — so the row reads `2.00` and not `2.10`.
    // Asserted because it is the one place the two figures do not add, and a reader who
    // "fixed" the seed into a sum would change what a loop's first step records.
    let one = db
        .step_workflow_loop(&space, &pull, Some(&stepping), Some(0.10), &[])
        .expect("step 1");
    assert_eq!(
        one.loop_run.as_ref().and_then(|run| run.total_cost_usd),
        Some(2.00),
        "a fresh run opens at the card's 2.00 — `or`, not `+` — so this turn's 0.10 delta \
         is not stacked on top of a figure that already includes the task-run"
    );

    // THE SECOND STEP. The card's fold is still 2.00 — no new Session reported in
    // between — so the row reads `4.20` (`2.00 + 2.00 + 0.20`), NOT `2.20` (the newest
    // figure written over the accumulator) and NOT `6.20` (the first figure counted twice
    // and then added again). Both wrong readings are the shape a cumulative bound cannot
    // survive: the first under-counts a loop that has plainly spent four dollars, the
    // second closes one at half its ceiling.
    let two = db
        .step_workflow_loop(&space, &pull, Some(&stepping), Some(0.20), &[])
        .expect("step 2");

    assert_eq!(
        run_cost(&db, &pull),
        Some(4.20),
        "2.00 carried forward from the row, plus this step's 2.00 of card spend and \
         0.20 of delta"
    );
    assert_eq!(
        two.loop_run.as_ref().and_then(|run| run.total_cost_usd),
        Some(4.20),
        "and the verdict reports the row's figure rather than one of its own"
    );
    assert_eq!(
        two.loop_run.as_ref().map(|run| run.total_steps),
        Some(2),
        "two steps were taken, so the counter moved twice and not once on a refusal"
    );
    assert!(
        two.pull,
        "the ceiling is 100 and 4.20 is nowhere near it — got {:?}",
        two.stop_reason
    );
}

/// A Session linked to a card in ANOTHER Space is not this card's spend, and the reason is
/// structural rather than a filter: `task_id` is `tasks`' PRIMARY KEY, so a link row names
/// exactly one card and that card's Space is already decided by it. The board reads a
/// card's links the same way (`board.rs`: `ts.task_id IN (SELECT id FROM tasks WHERE
/// space_path = ?1)`, then a per-card fold), and this read matches it — so a second
/// `space_path` predicate here would add no safety and would only make the two readers
/// disagree.
///
/// What IS worth pinning is the half of that claim a test can reach: two cards, two
/// Spaces, two Sessions with real reported figures, and each card's fold answers for ITS
/// OWN links only. The cross-Space case is the same statement with the ids exchanged, so
/// one card is enough to show the fold does not walk the link table.
#[test]
fn a_cards_fold_answers_for_its_own_links_and_no_ones_elses() {
    let (_dir, db, space) = open_seeded_db();
    let pull = pull_with_ceiling(&db, &space, 100.0);
    let mine = backlog_card(&db, &space, "mine");
    let other_space = "/tmp/loop-cost-other-space".to_string();
    let theirs = db
        .create_task(&other_space, "theirs", None, Some("backlog"))
        .expect("create_task in the other Space")
        .id;
    linked_session(&db, "sess-mine", &mine, Some(1.00));
    linked_session(&db, "sess-theirs", &theirs, Some(99.00));

    // The control that gives the assertion below its teeth: the OTHER card's link really
    // exists and really carries 99.00, so a fold that walked the link table instead of the
    // card's links would read 100.00 here.
    let whole_table: Option<f64> = db
        .conn
        .lock()
        .expect("db mutex poisoned")
        .query_row(
            "SELECT SUM(s.cost_usd) FROM task_sessions ts \
             JOIN sessions s ON s.id = ts.session_id",
            [],
            |row| row.get(0),
        )
        .expect("the whole-table sum reads");
    assert_eq!(
        whole_table,
        Some(100.00),
        "both links are present, so the figure below is a scoping fact and not an \
         absent row"
    );

    let verdict = db
        .step_workflow_loop(&space, &pull, Some(&mine), None, &[])
        .expect("step");
    assert_eq!(
        verdict.loop_run.as_ref().and_then(|run| run.total_cost_usd),
        Some(1.00),
        "the other Space's 99.00 hangs off a different `task_id`, and `task_id` is the \
         card's primary key — so it is not this card's spend"
    );
}
