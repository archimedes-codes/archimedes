//! The **workflow-V2 loop-run** subject of `db`: the cross-task Ralph loop that a
//! `pull_next` Action node drives — the `workflow_loop_runs` record, its row type,
//! and the three verbs that open, advance, and close ONE loop.
//!
//! WHY THIS SUBJECT EXISTS AT ALL. A `pull_next` Action is a loop over the Tasks
//! already in a Stage: each step spends a bounded amount of money on ONE Session,
//! then pulls the next eligible Task, until a bound says stop. A bound nobody can
//! read is not a bound, so all three bounds (max Tasks, max consecutive failures,
//! a USD ceiling) are judged HERE, in Rust, against a row the database owns — the
//! TypeScript runtime that launches the Sessions cannot enforce them.
//!
//! WHY ITS OWN FILE (ADR 0113, as AGENTS.md states the rule): `storage/db/` splits
//! by SUBJECT, not by table — and one file was carrying TWO subjects, the loop run
//! and the edge/action graph it hangs off. The graph stays in [`super::workflow_v2`];
//! the loop is the other subject, so it gets the sibling named after it. The
//! `workflow_loop_runs` TABLE DDL stays with the graph's schema, because schema is
//! created in ONE place and a second `CREATE TABLE` for a table already declared in
//! `WORKFLOW_V2_SCHEMA` is a second source of truth for its shape.
//!
//! WHY THIS FILE STILL PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule):
//! every `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
//! `rusqlite::Connection` — a single, shared resource a panic mid-transaction can
//! leave genuinely unusable — so these sites panic rather than recover. A split by
//! subject does not widen that resource to per-key state, so no site here changed
//! its behaviour.
//!
//! WHY THE ROW TYPE IS RE-EXPORTED RATHER THAN RENAMED PATH: the two-hop widening
//! in `storage/mod.rs` (`pub use db::workflow_v2::{…}`) is what makes
//! `crate::storage::WorkflowLoopRunRow` nameable, and [`super::workflow_v2`] carries
//! that `pub use` so every existing spelling resolves unchanged.

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::rows::{task_row_from, TASK_COLUMNS};
use super::workflow_v2::{
    action_by_id_on, edges_from_source_on, load_stages_on, now_ms, ACTION_KIND_PULL_NEXT,
};
use super::{BoardError, Db, StageRow, TaskRow};

pub const DEFAULT_LOOP_MAX_TASKS: i64 = 10;
pub const DEFAULT_LOOP_MAX_FAILURES: i64 = 2;

/// The `stop_reason` a step returns when the Space's last run was stopped BY A PERSON.
///
/// THE RESTART IS `replace_workflow_graph`, which deletes a `stopped_by_user` row: a
/// stop has no other route back, and that is deliberate — see `close_workflow_loop`.
///
/// Its own spelling because it is the one refusal that is not a bound: `max_tasks`,
/// `cost_ceiling` and `consecutive_failures` all say the loop ran out of room, and this
/// says the loop was told to stop. `stopSentenceFor` in `store/workflowV2Runtime.ts`
/// names it in the transcript, so the two spellings have to stay in step.
pub const STOP_REASON_STOPPED: &str = "stopped";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowLoopRunRow {
    pub id: String,
    pub space_path: String,
    pub action_id: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub tasks_completed: i64,
    pub consecutive_failures: i64,
    pub total_steps: i64,
    pub total_cost_usd: Option<f64>,
    pub stop_reason: Option<String>,
    /// A person pressed **Stop loop** on this run.
    ///
    /// `finished_at IS NULL` alone does NOT say "still running" for a STOPPED run: the
    /// stop closes the row, and a closed row is what `step_workflow_loop` reads as "no
    /// run here, open one" — so without this flag the next Pull next step after a stop
    /// silently started a NEW loop and reset its counters. The flag is what makes the
    /// stop stick until the user starts a loop of their own.
    pub stopped_by_user: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullNextConfig {
    pub source_stage_slug: String,
    pub target_stage_slug: Option<String>,
    pub tag_filter: Option<String>,
    pub max_tasks: Option<i64>,
    pub ceiling_usd: Option<f64>,
    pub max_consecutive_failures: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopStepVerdict {
    pub pull: bool,
    pub task: Option<TaskRow>,
    pub target_stage: Option<StageRow>,
    pub stop_reason: Option<String>,
    pub loop_run: Option<WorkflowLoopRunRow>,
}

fn loop_run_row_from(row: &Row<'_>) -> rusqlite::Result<WorkflowLoopRunRow> {
    Ok(WorkflowLoopRunRow {
        id: row.get(0)?,
        space_path: row.get(1)?,
        action_id: row.get(2)?,
        started_at: row.get(3)?,
        finished_at: row.get(4)?,
        tasks_completed: row.get(5)?,
        consecutive_failures: row.get(6)?,
        total_steps: row.get(7)?,
        total_cost_usd: row.get(8)?,
        stop_reason: row.get(9)?,
        stopped_by_user: row.get::<_, i64>(10)? != 0,
    })
}

const LOOP_SELECT: &str = "id, space_path, action_id, started_at, finished_at, \
    tasks_completed, consecutive_failures, total_steps, total_cost_usd, stop_reason, \
    stopped_by_user";

/// The Space's ONE open (`finished_at IS NULL`) loop run, if it has one.
///
/// `pub(super)` rather than private for exactly one caller: the GRAPH read in
/// [`super::workflow_v2`] carries the active loop inside `WorkflowGraphRow`, and
/// that read belongs to the graph subject. The row type, its projection and its
/// mapper are the loop's, so the query travels here and the graph borrows it —
/// one spelling of `LOOP_SELECT`, never two.
pub(super) fn open_loop_run_on(
    conn: &Connection,
    space_path: &str,
) -> Result<Option<WorkflowLoopRunRow>, BoardError> {
    let row = conn
        .query_row(
            &format!(
                "SELECT {LOOP_SELECT} FROM workflow_loop_runs \
                 WHERE space_path = ?1 AND finished_at IS NULL"
            ),
            params![space_path],
            loop_run_row_from,
        )
        .optional()?;
    Ok(row)
}

/// [`Db::credit_workflow_loop_task`]'s body on a connection the CALLER already
/// holds, for the one caller that is inside its own lock:
/// [`super::workflow_runs::Db::workflow_run_close`] takes `self.conn` to close the
/// Task's run and cannot call the public verb from there — the mutex is not
/// reentrant (ADR 0119 §2), so a second `lock()` from the same thread deadlocks
/// rather than reads.
pub(super) fn credit_workflow_loop_task_on(
    conn: &Connection,
    task_id: &str,
) -> Result<Option<WorkflowLoopRunRow>, BoardError> {
    let pick: Option<(String,)> = conn
        .query_row(
            "SELECT loop_run_id FROM workflow_loop_task_picks \
             WHERE task_id = ?1 AND released = 0",
            params![task_id],
            |r| Ok((r.get(0)?,)),
        )
        .optional()?;
    let Some((loop_run_id,)) = pick else {
        return Ok(None);
    };
    let updated = conn.execute(
        "UPDATE workflow_loop_runs SET tasks_completed = tasks_completed + 1 \
         WHERE id = ?1 AND finished_at IS NULL",
        params![loop_run_id],
    )?;
    if updated == 0 {
        // The run closed between the selection and the settle. Nothing to credit, and
        // a closed row is not one to reopen.
        return Ok(None);
    }
    // The pick is SPENT: the work happened, so the reservation has no further job and
    // a second settle for the same Task must not credit it twice.
    conn.execute(
        "DELETE FROM workflow_loop_task_picks WHERE task_id = ?1",
        params![task_id],
    )?;
    conn.query_row(
        &format!("SELECT {LOOP_SELECT} FROM workflow_loop_runs WHERE id = ?1"),
        params![loop_run_id],
        loop_run_row_from,
    )
    .optional()
    .map_err(BoardError::from)
}

/// The card's cumulative spend, folded from the Sessions LINKED to it — the same
/// figure the board renders as a card's cost, read here as a bound.
///
/// WHY A FOLD AND NOT A COLUMN. The read that stood here selected
/// `tasks.cost_usd`, a column `tasks` has never had: `SCHEMA`'s `CREATE TABLE
/// IF NOT EXISTS tasks` ends at `tags`, and the only `cost_usd` migration in the
/// tree is the probe-gated one on `sessions` (`db/mod.rs`, the gate that carries
/// ADR 0082's `NULL` ≠ `0` no-default rule). The statement therefore failed to
/// prepare, `.ok().flatten()` swallowed it, and `card_cost` was `None` on every
/// call — the loop's ceiling silently saw only the settle path's per-turn delta,
/// which is the exact defect the note at the call site says this read exists to
/// remove.
///
/// WHAT A CARD'S COST IS, then, is whatever the board already answers: the sum of
/// `sessions.cost_usd` over the card's `task_sessions` links. This reuses that
/// DEFINITION rather than inventing a second one, and it matches
/// `Db::get_board`'s cost fold (`db/board.rs`) on all three of its shapes:
///
///   - **`NULL` is not `0`.** SQLite's `SUM` is `NULL` over zero rows AND `NULL`
///     over all-`NULL` inputs, so both arrive as `None` here and neither becomes
///     a phantom `$0.00`: a card that has never reported money contributes
///     nothing to the bound. That is the discipline `workflow_run_step` documents
///     for `workflow_runs.cost_usd` and ADR 0082 states for `sessions.cost_usd`,
///     and a reported `0.0` stays `Some(0.0)` — distinguishable from a `None`.
///   - **SCOPED BY `task_id` ALONE, exactly as the board scopes it.** The scoping
///     question is "whose card is this" and only `task_id` answers it — the same
///     answer `board.rs` gives for the same question, and the same answer
///     `record_workflow_loop_failure`'s attribution gives below. `task_id` is
///     `tasks`' PRIMARY KEY, so it already names ONE card in ONE Space; a second
///     `space_path` predicate here would add no safety and would only let this
///     read disagree with the board's about a `task_id` no caller can be handed.
///   - **THE COST FOLD IS NOT STAGE-SCOPED, and that is matched deliberately.**
///     `get_board` scopes its READINESS fold to the card's current Stage but not
///     its cost fold, and a spend is a spend wherever it was incurred: a link
///     left behind by a `research` Session still bought the work the card now
///     carries, so the ceiling must see it.
///
/// The `JOIN` rather than a left join is what `get_board` uses too, and it is
/// sound because `task_sessions.session_id` carries `ON DELETE CASCADE`: a link to
/// a missing Session cannot exist, so no row can contribute a phantom cost.
///
/// WHAT THIS DOES NOT CLAIM: it is a SECOND READER of the same definition, not a
/// shared one. `board.rs` folds in Rust over rows it has already selected (its own
/// comment: "done here rather than in SQL because the rule must stay visible and
/// pinned to the type that carries it"), and this read folds in SQL because a
/// bound wants one number and not a payload. The two agree on `NULL`-ness by
/// construction — `SUM` over nullable inputs IS the fold `board.rs` writes by
/// hand — and the pins in `tests/workflow_v2_loop.rs` hold this side to it.
fn card_cost_on(conn: &Connection, task_id: &str) -> Result<Option<f64>, BoardError> {
    conn.query_row(
        "SELECT SUM(s.cost_usd) FROM task_sessions ts \
         JOIN sessions s ON s.id = ts.session_id WHERE ts.task_id = ?1",
        params![task_id],
        |row| row.get::<_, Option<f64>>(0),
    )
    .map_err(BoardError::from)
}

impl Db {
    /// Evaluates loop bounds for a `pull_next` action, picks the top eligible
    /// Task in its source Stage, and opens/advances the Space's `workflow_loop_runs`
    /// record. Returns `pull: false` with a `stop_reason` when bounded or empty.
    /// `cost_delta_usd` is the SETTLE path's own figure and is optional. The CLAIM path
    /// passes none, and that is not a gap: the card's own accumulated spend is read
    /// below and transferred exactly once, which is what makes the loop's ceiling a
    /// cumulative bound over the whole task-run rather than over one Session's turns.
    pub fn step_workflow_loop(
        &self,
        space_path: &str,
        action_id: &str,
        origin_task_id: Option<&str>,
        cost_delta_usd: Option<f64>,
        running_session_ids: &[String],
    ) -> Result<LoopStepVerdict, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let Some(action) = action_by_id_on(&guard, space_path, action_id)? else {
            return Ok(LoopStepVerdict {
                pull: false,
                task: None,
                target_stage: None,
                stop_reason: Some("action_missing".to_string()),
                loop_run: None,
            });
        };
        if action.kind != ACTION_KIND_PULL_NEXT {
            return Err(BoardError::InvalidWorkflow(format!(
                "action `{action_id}` is `{}` rather than `pull_next`",
                action.kind
            )));
        }

        let cfg: PullNextConfig = serde_json::from_str(&action.config_json).map_err(|e| {
            BoardError::InvalidWorkflow(format!("invalid pull_next config JSON: {e}"))
        })?;
        // THE CARD'S OWN SPEND, folded from the Sessions linked to it.
        //
        // WHY THE CEILING NEEDS THIS AND NOT ONLY THE CALLER'S FIGURE: a Ralph loop's
        // ceiling is a cumulative bound over the LOOP, and the loop's turns do not all
        // belong to one Session — a `keep` / `compact` handoff continues one Session, a
        // `new` handoff starts a fresh one per column. The settle path's per-turn delta
        // therefore reaches the counter for only SOME of its turns, and the earlier
        // research or implementation turns never arrive, so the loop can pass its ceiling
        // while recording almost nothing. The card's linked Sessions ARE the record of
        // those turns, which is why the figure is their fold and not a column on `tasks`
        // (`tasks` has never had one — see [`card_cost_on`]).
        //
        // `Some(_)` is ADDITIVE and `None` is "no figure", the same `NULL` ≠ `0`
        // discipline `workflow_run_step` documents for `workflow_runs.cost_usd` — a card
        // that has never reported money contributes nothing rather than a free $0.
        //
        // THE READ IS PROPAGATED AND NOT SWALLOWED, and that is part of the fix rather
        // than a style point: the statement that stood here could not even prepare, and
        // `.ok().flatten()` turned that into `None` — a bound that silently never saw
        // the work. A read that fails is an error the caller must see.
        let card_cost = match origin_task_id {
            Some(task_id) => card_cost_on(&guard, task_id)?,
            None => None,
        };

        let max_tasks = cfg.max_tasks.unwrap_or(DEFAULT_LOOP_MAX_TASKS);
        let max_failures = cfg
            .max_consecutive_failures
            .unwrap_or(DEFAULT_LOOP_MAX_FAILURES);
        let ceiling_usd = cfg.ceiling_usd;

        let now = now_ms();
        // THE STOP IS READ BEFORE ANYTHING IS WRITTEN, and the read is the ONE open row
        // whether or not it is finished: a user stop CLOSES its row (that is what "stop
        // loop" has always done) and leaves `stopped_by_user = 1`, so the row is still
        // the record of what this loop did and the flag is what says a follow-up must
        // not continue it.
        //
        // THE READ IS BY `started_at` AND NOT BY "the newest finished one": a user stop
        // has to keep blocking through any run that closes AFTER it, because a later
        // close is exactly what a bound writes when the loop it is closing was already
        // stopped. Reading only the newest closed row would let the second close un-stop
        // the loop — the defect this flag exists to remove, reintroduced one row later.
        let existing: Option<WorkflowLoopRunRow> = guard
            .query_row(
                &format!(
                    "SELECT {LOOP_SELECT} FROM workflow_loop_runs \
                     WHERE space_path = ?1 AND finished_at IS NULL \
                     UNION ALL \
                     SELECT {LOOP_SELECT} FROM workflow_loop_runs \
                     WHERE space_path = ?1 AND stopped_by_user = 1 \
                     ORDER BY started_at DESC LIMIT 1"
                ),
                params![space_path],
                loop_run_row_from,
            )
            .optional()?;

        // THE REFUSAL — ACTION OWNERSHIP. The run lookup above filters on `space_path`
        // ALONE, so a step arriving for a DIFFERENT Pull next action in the same Space
        // loaded the new action's bounds and source Stage and then wrote the OLD action's
        // row: B could close A's loop with B's `max_tasks`, and A's counters could be
        // advanced by a step that was never about A. A loop belongs to the action that
        // opened it, so a mismatch is refused with the same typed shape the stop refusal
        // below uses rather than being quietly resolved one way or the other.
        //
        // `action_mismatch` is a NEW spelling and it is deliberate: `stopSentenceFor`'s
        // `default` arm already renders an unknown reason as `Ralph loop stopped (X).`,
        // so a reason this side has never seen is a true sentence and not a crash.
        if let Some(run_owner) = existing.as_ref().filter(|r| r.action_id != action_id) {
            return Ok(LoopStepVerdict {
                pull: false,
                task: None,
                target_stage: None,
                stop_reason: Some(format!("action_mismatch:{}", run_owner.action_id)),
                loop_run: existing,
            });
        }

        // THE REFUSAL. A step that arrives while the Space's most recent run was stopped
        // BY A PERSON does not open a new run and does not pull: the counters would reset
        // and the loop would resume after the user asked it to stop. `stopped` is the
        // spelling `stopSentenceFor` names in the transcript.
        if existing.as_ref().is_some_and(|r| r.stopped_by_user) {
            return Ok(LoopStepVerdict {
                pull: false,
                task: None,
                target_stage: None,
                stop_reason: Some(STOP_REASON_STOPPED.to_string()),
                loop_run: existing,
            });
        }

        let run = match existing {
            Some(r) => {
                // `tasks_completed` IS **NOT** INCREMENTED HERE, and that is the fix
                // rather than an omission. A step does not complete a Task: it SELECTS
                // one and hands it to a caller that may never start it. Counting the step
                // made the counter answer "how many times has this loop been asked" while
                // the bound read it as "how much work has this loop done" — so a
                // `maxTasks: 1` loop closed with `tasks_completed = 1` having pulled
                // NOTHING, and the trigger itself was the completed Task.
                //
                // The credit lands in [`Db::credit_workflow_loop_task`] instead, at the
                // one moment the work is real: when the pulled Task's own run settles.
                // `total_steps` still counts every step, because a step bound and a Task
                // bound are different questions and only the second one was wrong.
                let new_completed = r.tasks_completed;
                let new_steps = r.total_steps + 1;
                // The card's figure lands ONCE, here, and the settle delta adds to it.
                let new_cost = match (r.total_cost_usd, card_cost, cost_delta_usd) {
                    (acc, Some(card), Some(delta)) => Some(acc.unwrap_or(0.0) + card + delta),
                    (acc, Some(card), None) => Some(acc.unwrap_or(0.0) + card),
                    (acc, None, Some(delta)) => Some(acc.unwrap_or(0.0) + delta),
                    (acc, None, None) => acc,
                };
                guard.execute(
                    "UPDATE workflow_loop_runs \
                     SET tasks_completed = ?1, total_steps = ?2, total_cost_usd = ?3, \
                         consecutive_failures = 0 \
                     WHERE id = ?4",
                    params![new_completed, new_steps, new_cost, r.id],
                )?;
                WorkflowLoopRunRow {
                    tasks_completed: new_completed,
                    total_steps: new_steps,
                    total_cost_usd: new_cost,
                    consecutive_failures: 0,
                    ..r
                }
            }
            None => {
                let id = format!("loop_{}", Uuid::new_v4());
                guard.execute(
                    "INSERT INTO workflow_loop_runs \
                     (id, space_path, action_id, started_at, tasks_completed, \
                      consecutive_failures, total_steps, total_cost_usd, stopped_by_user) \
                     VALUES (?1, ?2, ?3, ?4, 0, 0, 1, ?5, 0)",
                    params![id, space_path, action_id, now, card_cost.or(cost_delta_usd)],
                )?;
                WorkflowLoopRunRow {
                    id,
                    space_path: space_path.to_string(),
                    action_id: action_id.to_string(),
                    started_at: now,
                    finished_at: None,
                    // `0`, matching the INSERT above: one step was taken and no Task has
                    // been completed. See the continuation arm for why.
                    tasks_completed: 0,
                    consecutive_failures: 0,
                    total_steps: 1,
                    total_cost_usd: card_cost.or(cost_delta_usd),
                    stop_reason: None,
                    stopped_by_user: false,
                }
            }
        };

        // ONE SAMPLE, and `record_workflow_loop_failure`'s bound arm (:452-455 at the
        // time this was written) is the in-repo precedent for the shape. Sampling
        // `now_ms()` twice meant the verdict could report a finish LATER than the one
        // the row holds — the caller sees a closing time no read of the database can
        // reproduce, and a loop's `finished_at - started_at` is the only duration this
        // schema keeps.
        let close_with = |reason: &str| -> Result<LoopStepVerdict, BoardError> {
            let closed_at = now_ms();
            guard.execute(
                "UPDATE workflow_loop_runs SET finished_at = ?1, stop_reason = ?2 WHERE id = ?3",
                params![closed_at, reason, run.id],
            )?;
            Ok(LoopStepVerdict {
                pull: false,
                task: None,
                target_stage: None,
                stop_reason: Some(reason.to_string()),
                loop_run: Some(WorkflowLoopRunRow {
                    finished_at: Some(closed_at),
                    stop_reason: Some(reason.to_string()),
                    ..run.clone()
                }),
            })
        };

        if run.tasks_completed >= max_tasks {
            return close_with("max_tasks");
        }
        if run.consecutive_failures >= max_failures {
            return close_with("consecutive_failures");
        }
        if let (Some(spent), Some(limit)) = (run.total_cost_usd, ceiling_usd) {
            if spent >= limit {
                return close_with("cost_ceiling");
            }
        }

        // Resolve destination Stage for the pulled Task: explicit `target_stage_slug`,
        // else source Stage's primary outgoing Stage edge, else `sort_order + 1`.
        let stages = load_stages_on(&guard, space_path)?;
        let target_slug = if let Some(explicit) = &cfg.target_stage_slug {
            Some(explicit.clone())
        } else {
            let src_edges =
                edges_from_source_on(&guard, space_path, "stage", &cfg.source_stage_slug)?;
            if let Some(first_stage) = src_edges.into_iter().find(|e| e.target_kind == "stage") {
                Some(first_stage.target_id)
            } else {
                stages
                    .iter()
                    .find(|s| s.slug == cfg.source_stage_slug)
                    .and_then(|src| {
                        stages
                            .iter()
                            .find(|s| s.sort_order == src.sort_order + 1)
                            .map(|s| s.slug.clone())
                    })
            }
        };
        let Some(target_stage) = target_slug
            .as_deref()
            .and_then(|slug| stages.iter().find(|s| s.slug == slug).cloned())
        else {
            return close_with("no_target_stage");
        };

        // Select top eligible Task in `source_stage_slug` ordered by `sort_order ASC, number ASC`.
        let candidates = {
            let mut stmt = guard.prepare(&format!(
                "SELECT {} FROM tasks WHERE space_path = ?1 AND stage_slug = ?2 \
                 ORDER BY sort_order ASC, number ASC",
                TASK_COLUMNS.join(", ")
            ))?;
            let rows = stmt
                .query_map(params![space_path, cfg.source_stage_slug], task_row_from)?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };

        let tag_filter = cfg
            .tag_filter
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let mut picked: Option<TaskRow> = None;
        for task in candidates {
            if let Some(wanted_tag) = tag_filter {
                let has_tag = task.tags.split(',').any(|t| t == wanted_tag);
                if !has_tag {
                    continue;
                }
            }
            let has_open_run: i64 = guard.query_row(
                "SELECT COUNT(*) FROM workflow_runs WHERE task_id = ?1 AND finished_at IS NULL",
                params![task.id],
                |r| r.get(0),
            )?;
            if has_open_run > 0 {
                continue;
            }
            // THE RESERVATION, and it is the same predicate the caller applies to
            // Sessions below: a Task some open loop has already SELECTED and not yet
            // settled is not eligible. The mutex serializes selection, but the MOVE
            // happens later — in `launchTaskSession`, after the caller has read its
            // catalogs — so without a row written HERE two steps inside that window could
            // both pick this Task and both advance the counters for one piece of work.
            //
            // `loop_run_id <> ?2` and NOT an equality on this run's own id, which is what
            // this first said and what made the guard inert: a run steps once per pull and
            // only ever holds ONE pick, so "reserved by somebody else" could never be true
            // and the second step re-selected the same card. The pick is SPENT by
            // [`Db::credit_workflow_loop_task`] when the Task's work settles, so this
            // predicate now means "selected and still unfinished", which is the whole
            // intent.
            let reserved: i64 = guard.query_row(
                "SELECT COUNT(*) FROM workflow_loop_task_picks \
                 WHERE task_id = ?1 AND released = 0",
                params![task.id],
                |r| r.get(0),
            )?;
            if reserved > 0 {
                continue;
            }
            if !running_session_ids.is_empty() {
                let linked_sessions: Vec<String> = {
                    let mut stmt =
                        guard.prepare("SELECT session_id FROM task_sessions WHERE task_id = ?1")?;
                    let rows = stmt
                        .query_map(params![task.id], |r| r.get(0))?
                        .collect::<Result<Vec<_>, _>>()?;
                    rows
                };
                if linked_sessions
                    .iter()
                    .any(|sid| running_session_ids.contains(sid))
                {
                    continue;
                }
            }
            picked = Some(task);
            break;
        }

        match picked {
            Some(task) => {
                // THE PICK IS WRITTEN BEFORE THE VERDICT LEAVES, and "before" is the
                // whole point: this is the last moment inside the mutex that can hold the
                // Task. `INSERT OR IGNORE` rather than a plain insert because a re-step of
                // the same run onto a Task it already holds is legal and must not fail.
                guard.execute(
                    "INSERT OR IGNORE INTO workflow_loop_task_picks \
                     (loop_run_id, task_id, picked_at, released) VALUES (?1, ?2, ?3, 0)",
                    params![run.id, task.id, now],
                )?;
                Ok(LoopStepVerdict {
                    pull: true,
                    task: Some(task),
                    target_stage: Some(target_stage),
                    stop_reason: None,
                    loop_run: Some(run),
                })
            }
            None => close_with("queue_empty"),
        }
    }

    /// THE IDENTITY IS THE DATABASE'S AND NOT THE CALLER'S CACHE.
    ///
    /// `reportLoopFailureIfActive` used to return early when `graphBySpace[spacePath]`
    /// had no `activeLoop`, which is exactly the state while the canvas's
    /// fire-and-forget `load` is in flight — or after one that failed. A pulled Task
    /// that failed in that window was never recorded, so a loop could burn its whole
    /// allowance of failures without the counter ever moving and without its
    /// consecutive-failures bound ever tripping. The row is the authority: this verb
    /// now runs unconditionally and DECLINES in SQL when there is no open run.
    ///
    /// `loop_action_id` and `origin_task_id` are the attribution half. `workflow_runs`
    /// is keyed on the task, so a failure whose task is not the one this run's loop
    /// selected cannot be charged to it — which is what stopped an UNRELATED cancelled
    /// card in the same Space from incrementing another loop's counter and, at the
    /// limit, stopping a loop that had done nothing wrong. Both are optional: `None`
    /// means "the caller has no identity to offer", and the Space-scoped read is the
    /// best available answer rather than no answer.
    pub fn record_workflow_loop_failure(
        &self,
        space_path: &str,
        max_consecutive_failures: Option<i64>,
        loop_action_id: Option<&str>,
        origin_task_id: Option<&str>,
    ) -> Result<Option<WorkflowLoopRunRow>, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let open: Option<WorkflowLoopRunRow> = guard
            .query_row(
                &format!(
                    "SELECT {LOOP_SELECT} FROM workflow_loop_runs \
                     WHERE space_path = ?1 AND finished_at IS NULL"
                ),
                params![space_path],
                loop_run_row_from,
            )
            .optional()?;
        // THE REFUSAL, in Rust rather than in the `WHERE` so the sentence can name why.
        // A run whose action is not the one being reported, or whose loop did not select
        // this task, is somebody else's business.
        let owned = open.filter(|run| {
            if let Some(wanted_action) = loop_action_id {
                if run.action_id != wanted_action {
                    return false;
                }
            }
            if let Some(task_id) = origin_task_id {
                let selected: Option<String> = guard
                    .query_row(
                        "SELECT task_id FROM workflow_loop_task_picks \
                         WHERE loop_run_id = ?1 AND task_id = ?2",
                        params![run.id, task_id],
                        |r| r.get(0),
                    )
                    .ok();
                return selected.is_some();
            }
            true
        });
        let Some(run) = owned else {
            return Ok(None);
        };
        let failures = run.consecutive_failures + 1;
        let limit = max_consecutive_failures.unwrap_or(DEFAULT_LOOP_MAX_FAILURES);
        if failures >= limit {
            let now = now_ms();
            guard.execute(
                "UPDATE workflow_loop_runs \
                 SET consecutive_failures = ?1, finished_at = ?2, stop_reason = 'consecutive_failures' \
                 WHERE id = ?3",
                params![failures, now, run.id],
            )?;
            Ok(Some(WorkflowLoopRunRow {
                consecutive_failures: failures,
                finished_at: Some(now),
                stop_reason: Some("consecutive_failures".to_string()),
                ..run
            }))
        } else {
            guard.execute(
                "UPDATE workflow_loop_runs SET consecutive_failures = ?1 WHERE id = ?2",
                params![failures, run.id],
            )?;
            Ok(Some(WorkflowLoopRunRow {
                consecutive_failures: failures,
                ..run
            }))
        }
    }

    /// Credit ONE completed Task to the loop that selected it — by SESSION, which is what
    /// the composer's settle has in hand. See [`Self::workflow_loop_run_for_session`] for
    /// why the join is here and not in TypeScript.
    pub fn credit_workflow_loop_task_for_session(
        &self,
        session_id: &str,
    ) -> Result<Option<WorkflowLoopRunRow>, BoardError> {
        let run = self.workflow_loop_run_for_session(session_id)?;
        let Some(run) = run else {
            return Ok(None);
        };
        let guard = self.conn.lock().expect("db mutex poisoned");
        let task_id: Option<String> = guard
            .query_row(
                "SELECT task_id FROM workflow_loop_task_picks \
                 WHERE loop_run_id = ?1 AND released = 0",
                params![run.id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(task_id) = task_id else {
            return Ok(None);
        };
        credit_workflow_loop_task_on(&guard, &task_id)
    }

    /// Credit ONE completed Task to the loop that selected it.
    ///
    /// WHY THE CREDIT IS NOT INSIDE [`Self::step_workflow_loop`]. A step selects a Task
    /// and returns; whether that Task ever ran is a question about a Session this verb
    /// does not own and cannot see. Seeding the counter at selection is what made
    /// `maxTasks: 1` close with nothing pulled — the trigger counted as the completed
    /// Task — so the increment moved to the one moment the work is real: the pulled
    /// Task's own `workflow_runs` row settling.
    ///
    /// The `released = 0` predicate ties the credit to the RESERVATION rather than to a
    /// task id that happens to match: a pick that was released (the launch resolved
    /// without starting work) has no work to credit, and crediting it would put the
    /// counter one step ahead of the truth by a different route.
    pub fn credit_workflow_loop_task(
        &self,
        task_id: &str,
    ) -> Result<Option<WorkflowLoopRunRow>, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        credit_workflow_loop_task_on(&guard, task_id)
    }

    /// Which LOOP RUN a SESSION's card is reserved under, or `None`.
    ///
    /// WHY THE COMPOSER NEEDS IT. A Ralph loop's pulled Task runs in its own Session, and
    /// that Session's turn settling is the one moment the system knows its work is over —
    /// but the composer never calls `advanceWorkflowChainOnSettle`, so the loop's
    /// `tasks_completed` counter never moved for a queue pull and a `maxTasks` bound could
    /// not be reached from one. The composer knows a SESSION id and the pick table is keyed
    /// on a TASK, and this read is the join between them — done HERE rather than in
    /// TypeScript because `task_sessions` is a `storage` table and the frontend has no
    /// read of it that does not go through a whole board slice.
    ///
    /// `released = 0` on purpose: a released pick is a Task no loop is holding, so a
    /// settle after one has nothing to credit.
    pub fn workflow_loop_run_for_session(
        &self,
        session_id: &str,
    ) -> Result<Option<WorkflowLoopRunRow>, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let run_id: Option<String> = guard
            .query_row(
                "SELECT p.loop_run_id FROM workflow_loop_task_picks p \
                 JOIN task_sessions ts ON ts.task_id = p.task_id \
                 WHERE ts.session_id = ?1 AND p.released = 0",
                params![session_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(run_id) = run_id else {
            return Ok(None);
        };
        guard
            .query_row(
                &format!("SELECT {LOOP_SELECT} FROM workflow_loop_runs WHERE id = ?1"),
                params![run_id],
                loop_run_row_from,
            )
            .optional()
            .map_err(BoardError::from)
    }

    /// Give back a Task a loop selected but never started.
    ///
    /// THE OTHER HALF OF THE RESERVATION. A pull that resolves without starting work —
    /// another launch holding the card's guard, a refused move, an Archive destination
    /// that intentionally starts nothing — leaves the pick row behind, and an
    /// un-released row makes the Task ineligible for every LATER loop in the Space
    /// because the candidate filter above only skips reserved-by-another-OPEN-run rows
    /// on the `released = 0` predicate. A reservation that can only be taken is a leak.
    ///
    /// `DELETE` rather than flipping `released`: the row's job is to hold the Task while
    /// a decision is in flight, and once the decision is over there is nothing left to
    /// keep. `released` stays in the schema because it is the column the index reads and
    /// because a future "who reserved this" read wants the history — but this verb does
    /// not need it.
    pub fn release_workflow_loop_pick(
        &self,
        loop_run_id: &str,
        task_id: &str,
    ) -> Result<(), BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "DELETE FROM workflow_loop_task_picks \
             WHERE loop_run_id = ?1 AND task_id = ?2",
            params![loop_run_id, task_id],
        )?;
        Ok(())
    }

    /// Close a Space's open loop run.
    ///
    /// A reason of [`STOP_REASON_STOPPED`] ALSO sets `stopped_by_user`, and that is the
    /// difference between a stop that holds and a stop that does not: the row is closed
    /// either way, but only the flag makes [`Self::step_workflow_loop`] refuse to open a
    /// fresh run on the next Pull next step. Every other reason — `max_tasks`,
    /// `cost_ceiling`, a bound tripping mid-chain — leaves the flag alone, so a bound that
    /// stops a loop does not also forbid the next one.
    ///
    /// THE FLAG IS OR'D AND NOT OVERWRITTEN, because a second close can land on a run the
    /// user already stopped: this verb only touches OPEN rows, so a bound closing a
    /// stopped-and-still-open run would otherwise write `0` over the `1` and un-stop the
    /// loop — the defect the column exists to remove, arriving through the one verb that
    /// was already here.
    ///
    /// WHAT CLEARS IT IS `replace_workflow_graph`, NOT this verb: a user who rewires the
    /// Space's graph is starting over, and a stop that outlived the graph it stopped would
    /// be a loop nobody can restart from the canvas.
    pub fn close_workflow_loop(
        &self,
        space_path: &str,
        stop_reason: &str,
    ) -> Result<(), BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let stopped_by_user = i64::from(stop_reason == STOP_REASON_STOPPED);
        guard.execute(
            "UPDATE workflow_loop_runs SET finished_at = ?1, stop_reason = ?2, \
             stopped_by_user = MAX(stopped_by_user, ?3) \
             WHERE space_path = ?4 AND finished_at IS NULL",
            params![now_ms(), stop_reason, stopped_by_user, space_path],
        )?;
        // THE FLAG IS OR'D, NOT OVERWRITTEN, and the reason is a second close landing on
        // a run the user already stopped: `close_workflow_loop` only ever touches OPEN
        // rows, so a bound that closes a stopped-and-still-open run would otherwise write
        // `stopped_by_user = 0` over the 1 and un-stop the loop — the exact defect this
        // column exists to remove, arriving through the one verb that was already here.
        Ok(())
    }
}
