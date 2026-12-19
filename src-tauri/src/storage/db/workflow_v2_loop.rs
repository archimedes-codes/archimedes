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
    })
}

const LOOP_SELECT: &str = "id, space_path, action_id, started_at, finished_at, \
    tasks_completed, consecutive_failures, total_steps, total_cost_usd, stop_reason";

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

impl Db {
    /// Evaluates loop bounds for a `pull_next` action, picks the top eligible
    /// Task in its source Stage, and opens/advances the Space's `workflow_loop_runs`
    /// record. Returns `pull: false` with a `stop_reason` when bounded or empty.
    pub fn step_workflow_loop(
        &self,
        space_path: &str,
        action_id: &str,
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
        let max_tasks = cfg.max_tasks.unwrap_or(DEFAULT_LOOP_MAX_TASKS);
        let max_failures = cfg
            .max_consecutive_failures
            .unwrap_or(DEFAULT_LOOP_MAX_FAILURES);
        let ceiling_usd = cfg.ceiling_usd;

        let now = now_ms();
        let existing: Option<WorkflowLoopRunRow> = guard
            .query_row(
                &format!(
                    "SELECT {LOOP_SELECT} FROM workflow_loop_runs \
                     WHERE space_path = ?1 AND finished_at IS NULL"
                ),
                params![space_path],
                loop_run_row_from,
            )
            .optional()?;

        let run = match existing {
            Some(r) => {
                let new_completed = r.tasks_completed + 1;
                let new_steps = r.total_steps + 1;
                let new_cost = match (r.total_cost_usd, cost_delta_usd) {
                    (Some(a), Some(b)) => Some(a + b),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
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
                      consecutive_failures, total_steps, total_cost_usd) \
                     VALUES (?1, ?2, ?3, ?4, 1, 0, 1, ?5)",
                    params![id, space_path, action_id, now, cost_delta_usd],
                )?;
                WorkflowLoopRunRow {
                    id,
                    space_path: space_path.to_string(),
                    action_id: action_id.to_string(),
                    started_at: now,
                    finished_at: None,
                    tasks_completed: 1,
                    consecutive_failures: 0,
                    total_steps: 1,
                    total_cost_usd: cost_delta_usd,
                    stop_reason: None,
                }
            }
        };

        let close_with = |reason: &str| -> Result<LoopStepVerdict, BoardError> {
            guard.execute(
                "UPDATE workflow_loop_runs SET finished_at = ?1, stop_reason = ?2 WHERE id = ?3",
                params![now_ms(), reason, run.id],
            )?;
            Ok(LoopStepVerdict {
                pull: false,
                task: None,
                target_stage: None,
                stop_reason: Some(reason.to_string()),
                loop_run: Some(WorkflowLoopRunRow {
                    finished_at: Some(now_ms()),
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
            Some(task) => Ok(LoopStepVerdict {
                pull: true,
                task: Some(task),
                target_stage: Some(target_stage),
                stop_reason: None,
                loop_run: Some(run),
            }),
            None => close_with("queue_empty"),
        }
    }

    pub fn record_workflow_loop_failure(
        &self,
        space_path: &str,
        max_consecutive_failures: Option<i64>,
    ) -> Result<Option<WorkflowLoopRunRow>, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let Some(run) = guard
            .query_row(
                &format!(
                    "SELECT {LOOP_SELECT} FROM workflow_loop_runs \
                     WHERE space_path = ?1 AND finished_at IS NULL"
                ),
                params![space_path],
                loop_run_row_from,
            )
            .optional()?
        else {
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

    pub fn close_workflow_loop(
        &self,
        space_path: &str,
        stop_reason: &str,
    ) -> Result<(), BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "UPDATE workflow_loop_runs SET finished_at = ?1, stop_reason = ?2 \
             WHERE space_path = ?3 AND finished_at IS NULL",
            params![now_ms(), stop_reason, space_path],
        )?;
        Ok(())
    }
}
