//! Workflows v2 persistence: edge-level transition rules (`workflow_edges`),
//! non-column Action nodes (`workflow_actions`), cross-task Ralph loop runs
//! (`workflow_loop_runs`), and mutable Session-stage tracking for `keep` /
//! `compact` handoffs.

// WHY THIS FILE PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule):
// every `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
// `rusqlite::Connection` — a single, shared resource a panic mid-transaction
// can leave genuinely unusable — so these sites panic rather than recover.

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::rows::{stage_row_from, task_row_from, STAGE_COLUMNS, TASK_COLUMNS};
use super::stages::seed_default_stages;
use super::{BoardError, Db, StageRow, TaskRow};

pub const SESSION_MODE_NEW: &str = "new";
pub const SESSION_MODE_KEEP: &str = "keep";
pub const SESSION_MODE_COMPACT: &str = "compact";

pub const ACTION_KIND_SEQUENCE: &str = "sequence";
pub const ACTION_KIND_PULL_NEXT: &str = "pull_next";

pub const DEFAULT_LOOP_MAX_TASKS: i64 = 10;
pub const DEFAULT_LOOP_MAX_FAILURES: i64 = 2;

pub(super) const WORKFLOW_V2_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS workflow_edges (
    id TEXT PRIMARY KEY,
    space_path TEXT NOT NULL,
    source_kind TEXT NOT NULL,
    source_id TEXT NOT NULL,
    source_port TEXT NOT NULL DEFAULT 'out',
    target_kind TEXT NOT NULL,
    target_id TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    auto INTEGER NOT NULL DEFAULT 0,
    outcome TEXT,
    session_mode TEXT NOT NULL DEFAULT 'new'
);
CREATE INDEX IF NOT EXISTS idx_workflow_edges_space ON workflow_edges(space_path);

CREATE TABLE IF NOT EXISTS workflow_actions (
    id TEXT PRIMARY KEY,
    space_path TEXT NOT NULL,
    kind TEXT NOT NULL,
    label TEXT,
    config_json TEXT NOT NULL DEFAULT '{}',
    position_x REAL,
    position_y REAL
);
CREATE INDEX IF NOT EXISTS idx_workflow_actions_space ON workflow_actions(space_path);

CREATE TABLE IF NOT EXISTS workflow_loop_runs (
    id TEXT PRIMARY KEY,
    space_path TEXT NOT NULL,
    action_id TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    finished_at INTEGER,
    tasks_completed INTEGER NOT NULL DEFAULT 0,
    consecutive_failures INTEGER NOT NULL DEFAULT 0,
    total_steps INTEGER NOT NULL DEFAULT 0,
    total_cost_usd REAL,
    stop_reason TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_workflow_loop_runs_open
    ON workflow_loop_runs(space_path) WHERE finished_at IS NULL;
"#;

pub(super) fn init_schema(conn: &Connection) -> Result<(), super::DbError> {
    conn.execute_batch(WORKFLOW_V2_SCHEMA)?;
    let has_tags: i64 = conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('tasks') WHERE name = 'tags'",
        [],
        |row| row.get(0),
    )?;
    if has_tags == 0 {
        conn.execute_batch("ALTER TABLE tasks ADD COLUMN tags TEXT")?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowEdgeRow {
    pub id: String,
    pub space_path: String,
    pub source_kind: String,
    pub source_id: String,
    pub source_port: String,
    pub target_kind: String,
    pub target_id: String,
    pub sort_order: i64,
    pub auto: bool,
    pub outcome: Option<String>,
    pub session_mode: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowActionRow {
    pub id: String,
    pub space_path: String,
    pub kind: String,
    pub label: Option<String>,
    pub config_json: String,
    pub position_x: Option<f64>,
    pub position_y: Option<f64>,
}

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
pub struct WorkflowGraphRow {
    pub edges: Vec<WorkflowEdgeRow>,
    pub actions: Vec<WorkflowActionRow>,
    pub active_loop: Option<WorkflowLoopRunRow>,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowActionInput {
    pub id: Option<String>,
    pub kind: String,
    pub label: Option<String>,
    pub config_json: String,
    pub position_x: Option<f64>,
    pub position_y: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowEdgeInput {
    pub id: Option<String>,
    pub source_kind: String,
    pub source_id: String,
    pub source_port: String,
    pub target_kind: String,
    pub target_id: String,
    pub sort_order: i64,
    pub auto: bool,
    pub outcome: Option<String>,
    pub session_mode: String,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn validate_session_mode(mode: &str) -> Result<&str, BoardError> {
    match mode {
        SESSION_MODE_NEW | SESSION_MODE_KEEP | SESSION_MODE_COMPACT => Ok(mode),
        other => Err(BoardError::InvalidWorkflow(format!(
            "invalid session_mode `{other}`: expected `new`, `keep`, or `compact`"
        ))),
    }
}

fn validate_endpoint_kind(kind: &str) -> Result<&str, BoardError> {
    match kind {
        "stage" | "action" => Ok(kind),
        other => Err(BoardError::InvalidWorkflow(format!(
            "invalid endpoint kind `{other}`: expected `stage` or `action`"
        ))),
    }
}

fn validate_action_kind(kind: &str) -> Result<&str, BoardError> {
    match kind {
        ACTION_KIND_SEQUENCE | ACTION_KIND_PULL_NEXT => Ok(kind),
        other => Err(BoardError::InvalidWorkflow(format!(
            "invalid action kind `{other}`: expected `sequence` or `pull_next`"
        ))),
    }
}

fn edge_row_from(row: &Row<'_>) -> rusqlite::Result<WorkflowEdgeRow> {
    Ok(WorkflowEdgeRow {
        id: row.get(0)?,
        space_path: row.get(1)?,
        source_kind: row.get(2)?,
        source_id: row.get(3)?,
        source_port: row.get(4)?,
        target_kind: row.get(5)?,
        target_id: row.get(6)?,
        sort_order: row.get(7)?,
        auto: row.get::<_, i64>(8)? != 0,
        outcome: row.get(9)?,
        session_mode: row.get(10)?,
    })
}

fn action_row_from(row: &Row<'_>) -> rusqlite::Result<WorkflowActionRow> {
    Ok(WorkflowActionRow {
        id: row.get(0)?,
        space_path: row.get(1)?,
        kind: row.get(2)?,
        label: row.get(3)?,
        config_json: row.get(4)?,
        position_x: row.get(5)?,
        position_y: row.get(6)?,
    })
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

const EDGE_SELECT: &str = "id, space_path, source_kind, source_id, source_port, \
    target_kind, target_id, sort_order, auto, outcome, session_mode";
const ACTION_SELECT: &str = "id, space_path, kind, label, config_json, position_x, position_y";
const LOOP_SELECT: &str = "id, space_path, action_id, started_at, finished_at, \
    tasks_completed, consecutive_failures, total_steps, total_cost_usd, stop_reason";

/// Lazy migration: if a Space has zero `workflow_edges` rows and zero `workflow_actions`
/// rows, materialize edges from any configured `stages.next_slugs` / `next_outcomes` /
/// `auto` / destination `on_enter`. Unconfigured Stages (`next_slugs IS NULL`) stay
/// implicit until the user edits them.
pub(super) fn ensure_workflow_edges_seeded_on(
    conn: &Connection,
    space_path: &str,
) -> Result<(), BoardError> {
    let existing_edges: i64 = conn.query_row(
        "SELECT COUNT(*) FROM workflow_edges WHERE space_path = ?1",
        params![space_path],
        |r| r.get(0),
    )?;
    let existing_actions: i64 = conn.query_row(
        "SELECT COUNT(*) FROM workflow_actions WHERE space_path = ?1",
        params![space_path],
        |r| r.get(0),
    )?;
    if existing_edges > 0 || existing_actions > 0 {
        return Ok(());
    }

    let stages = load_stages_on(conn, space_path)?;
    let has_explicit = stages
        .iter()
        .any(|s| s.next_slugs.as_ref().is_some_and(|v| !v.is_empty()));
    if !has_explicit {
        return Ok(());
    }

    for stage in &stages {
        let Some(nexts) = &stage.next_slugs else {
            continue;
        };
        for (idx, dest_slug) in nexts.iter().enumerate() {
            let outcome = stage
                .next_outcomes
                .as_ref()
                .and_then(|o| o.get(idx))
                .and_then(|v| v.clone());
            let dest_compact = stages
                .iter()
                .find(|s| s.slug == *dest_slug)
                .is_some_and(|s| s.on_enter == "compact");
            let session_mode = if dest_compact {
                SESSION_MODE_COMPACT
            } else {
                SESSION_MODE_NEW
            };
            let id = format!("edg_{}", Uuid::new_v4());
            conn.execute(
                "INSERT INTO workflow_edges \
                 (id, space_path, source_kind, source_id, source_port, target_kind, target_id, \
                  sort_order, auto, outcome, session_mode) \
                 VALUES (?1, ?2, 'stage', ?3, 'out', 'stage', ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    space_path,
                    stage.slug,
                    dest_slug,
                    idx as i64,
                    i64::from(stage.auto),
                    outcome,
                    session_mode,
                ],
            )?;
        }
    }
    Ok(())
}

pub(super) fn load_stages_on(
    conn: &Connection,
    space_path: &str,
) -> Result<Vec<StageRow>, BoardError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {} FROM stages WHERE space_path = ?1 ORDER BY sort_order ASC, slug ASC",
        STAGE_COLUMNS.join(", ")
    ))?;
    let rows = stmt
        .query_map(params![space_path], stage_row_from)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(super) fn edges_from_source_on(
    conn: &Connection,
    space_path: &str,
    source_kind: &str,
    source_id: &str,
) -> Result<Vec<WorkflowEdgeRow>, BoardError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {EDGE_SELECT} FROM workflow_edges \
         WHERE space_path = ?1 AND source_kind = ?2 AND source_id = ?3 \
         ORDER BY CAST(source_port AS INTEGER) ASC, sort_order ASC, id ASC"
    ))?;
    let rows = stmt
        .query_map(params![space_path, source_kind, source_id], edge_row_from)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(super) fn action_by_id_on(
    conn: &Connection,
    space_path: &str,
    action_id: &str,
) -> Result<Option<WorkflowActionRow>, BoardError> {
    conn.query_row(
        &format!(
            "SELECT {ACTION_SELECT} FROM workflow_actions \
             WHERE space_path = ?1 AND id = ?2"
        ),
        params![space_path, action_id],
        action_row_from,
    )
    .optional()
    .map_err(BoardError::from)
}

/// Syncs `stages.next_slugs`, `stages.next_outcomes`, and `stages.auto` from
/// `workflow_edges` for one stage so existing board reads, Strict-workflow drag
/// checks, and Task card launch buttons stay in lockstep with v2 edges.
fn sync_stage_mirror_on(
    conn: &Connection,
    space_path: &str,
    stage_slug: &str,
) -> Result<(), BoardError> {
    let edges = edges_from_source_on(conn, space_path, "stage", stage_slug)?;
    let mut next_slugs: Vec<String> = Vec::new();
    let mut next_outcomes: Vec<Option<String>> = Vec::new();
    let mut any_auto = false;
    for edge in &edges {
        if edge.auto {
            any_auto = true;
        }
        if edge.target_kind == "stage" {
            next_slugs.push(edge.target_id.clone());
            next_outcomes.push(edge.outcome.clone());
        } else if edge.target_kind == "action" {
            // If this stage points to a `sequence` action whose first stage port moves
            // the card (e.g. Done -> Then -> 1: Archive), mirror that destination slug
            // so Strict-workflow drags and card primary-next-step stay consistent.
            if let Some(action) = action_by_id_on(conn, space_path, &edge.target_id)? {
                if action.kind == ACTION_KIND_SEQUENCE {
                    let sub_edges = edges_from_source_on(conn, space_path, "action", &action.id)?;
                    if let Some(first_stage) =
                        sub_edges.into_iter().find(|e| e.target_kind == "stage")
                    {
                        next_slugs.push(first_stage.target_id);
                        next_outcomes.push(edge.outcome.clone());
                    }
                }
            }
        }
    }
    let slugs_json = serde_json::to_string(&next_slugs).unwrap_or_else(|_| "[]".to_string());
    let outcomes_json = if next_outcomes.iter().any(Option::is_some) {
        Some(serde_json::to_string(&next_outcomes).unwrap_or_else(|_| "[]".to_string()))
    } else {
        None
    };
    conn.execute(
        "UPDATE stages SET next_slugs = ?1, next_outcomes = ?2, auto = ?3 \
         WHERE space_path = ?4 AND slug = ?5",
        params![
            slugs_json,
            outcomes_json,
            i64::from(any_auto),
            space_path,
            stage_slug
        ],
    )?;
    Ok(())
}

impl Db {
    pub fn get_workflow_graph(&self, space_path: &str) -> Result<WorkflowGraphRow, BoardError> {
        let mut guard = self.conn.lock().expect("db mutex poisoned");
        seed_default_stages(&mut guard, space_path)?;
        ensure_workflow_edges_seeded_on(&guard, space_path)?;

        let edges = {
            let mut stmt = guard.prepare(&format!(
                "SELECT {EDGE_SELECT} FROM workflow_edges WHERE space_path = ?1 \
                 ORDER BY source_kind ASC, source_id ASC, CAST(source_port AS INTEGER) ASC, sort_order ASC, id ASC"
            ))?;
            let rows = stmt
                .query_map(params![space_path], edge_row_from)?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let actions = {
            let mut stmt = guard.prepare(&format!(
                "SELECT {ACTION_SELECT} FROM workflow_actions WHERE space_path = ?1 \
                 ORDER BY rowid ASC"
            ))?;
            let rows = stmt
                .query_map(params![space_path], action_row_from)?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let active_loop = guard
            .query_row(
                &format!(
                    "SELECT {LOOP_SELECT} FROM workflow_loop_runs \
                     WHERE space_path = ?1 AND finished_at IS NULL"
                ),
                params![space_path],
                loop_run_row_from,
            )
            .optional()?;

        Ok(WorkflowGraphRow {
            edges,
            actions,
            active_loop,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_workflow_edge(
        &self,
        space_path: &str,
        id: Option<&str>,
        source_kind: &str,
        source_id: &str,
        source_port: &str,
        target_kind: &str,
        target_id: &str,
        auto: bool,
        outcome: Option<&str>,
        session_mode: &str,
    ) -> Result<WorkflowEdgeRow, BoardError> {
        validate_endpoint_kind(source_kind)?;
        validate_endpoint_kind(target_kind)?;
        validate_session_mode(session_mode)?;
        if source_kind == target_kind && source_id == target_id {
            return Err(BoardError::SelfLoop {
                slug: source_id.to_string(),
            });
        }

        let guard = self.conn.lock().expect("db mutex poisoned");
        ensure_workflow_edges_seeded_on(&guard, space_path)?;

        // For a `sequence` (Then) node, at most one output may target a Stage
        // (a Task can only move to one Stage).
        if source_kind == "action" && target_kind == "stage" {
            if let Some(action) = action_by_id_on(&guard, space_path, source_id)? {
                if action.kind == ACTION_KIND_SEQUENCE {
                    let existing = edges_from_source_on(&guard, space_path, "action", source_id)?;
                    let other_stage_target = existing.iter().any(|e| {
                        e.target_kind == "stage"
                            && id.is_none_or(|eid| e.id != eid)
                            && e.source_port != source_port
                    });
                    if other_stage_target {
                        return Err(BoardError::InvalidWorkflow(
                            "A Then (Sequence) node can move the current Task to at most one Stage; connect additional outputs to Action nodes instead."
                                .to_string(),
                        ));
                    }
                }
            }
        }

        let edge_id = id
            .map(str::to_string)
            .unwrap_or_else(|| format!("edg_{}", Uuid::new_v4()));
        let trimmed_outcome = outcome
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let existing_order: Option<i64> = guard
            .query_row(
                "SELECT sort_order FROM workflow_edges WHERE id = ?1 AND space_path = ?2",
                params![edge_id, space_path],
                |r| r.get(0),
            )
            .optional()?;

        let sort_order = match existing_order {
            Some(o) => o,
            None => {
                let max_order: Option<i64> = guard.query_row(
                    "SELECT MAX(sort_order) FROM workflow_edges \
                     WHERE space_path = ?1 AND source_kind = ?2 AND source_id = ?3",
                    params![space_path, source_kind, source_id],
                    |r| r.get(0),
                )?;
                max_order.map_or(0, |m| m + 1)
            }
        };

        guard.execute(
            "INSERT INTO workflow_edges \
             (id, space_path, source_kind, source_id, source_port, target_kind, target_id, \
              sort_order, auto, outcome, session_mode) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
             ON CONFLICT(id) DO UPDATE SET \
               source_kind = excluded.source_kind, \
               source_id = excluded.source_id, \
               source_port = excluded.source_port, \
               target_kind = excluded.target_kind, \
               target_id = excluded.target_id, \
               auto = excluded.auto, \
               outcome = excluded.outcome, \
               session_mode = excluded.session_mode",
            params![
                edge_id,
                space_path,
                source_kind,
                source_id,
                source_port,
                target_kind,
                target_id,
                sort_order,
                i64::from(auto),
                trimmed_outcome,
                session_mode,
            ],
        )?;

        if source_kind == "stage" {
            sync_stage_mirror_on(&guard, space_path, source_id)?;
        }

        let row = guard.query_row(
            &format!("SELECT {EDGE_SELECT} FROM workflow_edges WHERE id = ?1"),
            params![edge_id],
            edge_row_from,
        )?;
        Ok(row)
    }

    pub fn update_workflow_edge(
        &self,
        space_path: &str,
        edge_id: &str,
        auto: Option<bool>,
        outcome: Option<Option<&str>>,
        session_mode: Option<&str>,
    ) -> Result<WorkflowEdgeRow, BoardError> {
        if let Some(m) = session_mode {
            validate_session_mode(m)?;
        }
        let guard = self.conn.lock().expect("db mutex poisoned");
        let current = guard
            .query_row(
                &format!(
                    "SELECT {EDGE_SELECT} FROM workflow_edges WHERE space_path = ?1 AND id = ?2"
                ),
                params![space_path, edge_id],
                edge_row_from,
            )
            .optional()?
            .ok_or_else(|| BoardError::InvalidWorkflow(format!("edge `{edge_id}` not found")))?;

        let new_auto = auto.unwrap_or(current.auto);
        let new_outcome = match outcome {
            Some(inner) => inner
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            None => current.outcome.clone(),
        };
        let new_mode = session_mode
            .map(str::to_string)
            .unwrap_or(current.session_mode.clone());

        guard.execute(
            "UPDATE workflow_edges SET auto = ?1, outcome = ?2, session_mode = ?3 \
             WHERE space_path = ?4 AND id = ?5",
            params![
                i64::from(new_auto),
                new_outcome,
                new_mode,
                space_path,
                edge_id
            ],
        )?;

        if current.source_kind == "stage" {
            sync_stage_mirror_on(&guard, space_path, &current.source_id)?;
        }

        let row = guard.query_row(
            &format!("SELECT {EDGE_SELECT} FROM workflow_edges WHERE id = ?1"),
            params![edge_id],
            edge_row_from,
        )?;
        Ok(row)
    }

    pub fn delete_workflow_edge(&self, space_path: &str, edge_id: &str) -> Result<(), BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let source: Option<(String, String)> = guard
            .query_row(
                "SELECT source_kind, source_id FROM workflow_edges \
                 WHERE space_path = ?1 AND id = ?2",
                params![space_path, edge_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        guard.execute(
            "DELETE FROM workflow_edges WHERE space_path = ?1 AND id = ?2",
            params![space_path, edge_id],
        )?;
        if let Some((kind, src_id)) = source {
            if kind == "stage" {
                sync_stage_mirror_on(&guard, space_path, &src_id)?;
            }
        }
        Ok(())
    }

    pub fn create_workflow_action(
        &self,
        space_path: &str,
        kind: &str,
        label: Option<&str>,
        config_json: &str,
        position: Option<(f64, f64)>,
    ) -> Result<WorkflowActionRow, BoardError> {
        validate_action_kind(kind)?;
        let id = format!("act_{}", Uuid::new_v4());
        let (px, py) = match position {
            Some((x, y)) => (Some(x), Some(y)),
            None => (None, None),
        };
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "INSERT INTO workflow_actions \
             (id, space_path, kind, label, config_json, position_x, position_y) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, space_path, kind, label, config_json, px, py],
        )?;
        let row = guard.query_row(
            &format!("SELECT {ACTION_SELECT} FROM workflow_actions WHERE id = ?1"),
            params![id],
            action_row_from,
        )?;
        Ok(row)
    }

    pub fn update_workflow_action(
        &self,
        space_path: &str,
        action_id: &str,
        label: Option<Option<&str>>,
        config_json: Option<&str>,
    ) -> Result<WorkflowActionRow, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let current = action_by_id_on(&guard, space_path, action_id)?.ok_or_else(|| {
            BoardError::InvalidWorkflow(format!("action `{action_id}` not found"))
        })?;
        let new_label = match label {
            Some(inner) => inner
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            None => current.label,
        };
        let new_config = config_json
            .map(str::to_string)
            .unwrap_or(current.config_json);
        guard.execute(
            "UPDATE workflow_actions SET label = ?1, config_json = ?2 \
             WHERE space_path = ?3 AND id = ?4",
            params![new_label, new_config, space_path, action_id],
        )?;
        let row = guard.query_row(
            &format!("SELECT {ACTION_SELECT} FROM workflow_actions WHERE id = ?1"),
            params![action_id],
            action_row_from,
        )?;
        Ok(row)
    }

    pub fn delete_workflow_action(
        &self,
        space_path: &str,
        action_id: &str,
    ) -> Result<(), BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        // Collect stages whose outgoing edges point at this action so we can re-sync.
        let affected_stages: Vec<String> = {
            let mut stmt = guard.prepare(
                "SELECT DISTINCT source_id FROM workflow_edges \
                 WHERE space_path = ?1 AND source_kind = 'stage' \
                 AND target_kind = 'action' AND target_id = ?2",
            )?;
            let rows = stmt
                .query_map(params![space_path, action_id], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        guard.execute(
            "DELETE FROM workflow_edges WHERE space_path = ?1 \
             AND ((source_kind = 'action' AND source_id = ?2) \
                  OR (target_kind = 'action' AND target_id = ?2))",
            params![space_path, action_id],
        )?;
        guard.execute(
            "DELETE FROM workflow_actions WHERE space_path = ?1 AND id = ?2",
            params![space_path, action_id],
        )?;
        for slug in affected_stages {
            sync_stage_mirror_on(&guard, space_path, &slug)?;
        }
        Ok(())
    }

    pub fn set_workflow_action_position(
        &self,
        space_path: &str,
        action_id: &str,
        position: Option<(f64, f64)>,
    ) -> Result<(), BoardError> {
        let (px, py) = match position {
            Some((x, y)) => (Some(x), Some(y)),
            None => (None, None),
        };
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "UPDATE workflow_actions SET position_x = ?1, position_y = ?2 \
             WHERE space_path = ?3 AND id = ?4",
            params![px, py, space_path, action_id],
        )?;
        Ok(())
    }

    /// Updates a Session's current Stage on a Task when a `keep` or `compact`
    /// transition reuses that Session across Stages, and clears the previous
    /// Stage's ready claim so the Session starts clean in its new Stage.
    pub fn update_task_session_stage(
        &self,
        task_id: &str,
        session_id: &str,
        stage_slug: &str,
    ) -> Result<(), BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let updated = guard.execute(
            "UPDATE task_sessions SET stage_slug = ?3 WHERE task_id = ?1 AND session_id = ?2",
            params![task_id, session_id, stage_slug],
        )?;
        if updated == 0 {
            guard.execute(
                "INSERT INTO task_sessions (task_id, session_id, stage_slug) VALUES (?1, ?2, ?3)",
                params![task_id, session_id, stage_slug],
            )?;
        }
        guard.execute(
            "UPDATE sessions SET ready = NULL, advance_outcome = NULL WHERE id = ?1",
            params![session_id],
        )?;
        Ok(())
    }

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

    pub fn replace_workflow_graph(
        &self,
        space_path: &str,
        actions: &[WorkflowActionInput],
        edges: &[WorkflowEdgeInput],
    ) -> Result<WorkflowGraphRow, BoardError> {
        for a in actions {
            validate_action_kind(&a.kind)?;
        }
        for e in edges {
            validate_endpoint_kind(&e.source_kind)?;
            validate_endpoint_kind(&e.target_kind)?;
            validate_session_mode(&e.session_mode)?;
        }

        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "DELETE FROM workflow_edges WHERE space_path = ?1",
            params![space_path],
        )?;
        guard.execute(
            "DELETE FROM workflow_actions WHERE space_path = ?1",
            params![space_path],
        )?;

        for a in actions {
            let id =
                a.id.clone()
                    .unwrap_or_else(|| format!("act_{}", Uuid::new_v4()));
            guard.execute(
                "INSERT INTO workflow_actions \
                 (id, space_path, kind, label, config_json, position_x, position_y) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    space_path,
                    a.kind,
                    a.label,
                    a.config_json,
                    a.position_x,
                    a.position_y
                ],
            )?;
        }

        for e in edges {
            let id =
                e.id.clone()
                    .unwrap_or_else(|| format!("edg_{}", Uuid::new_v4()));
            guard.execute(
                "INSERT INTO workflow_edges \
                 (id, space_path, source_kind, source_id, source_port, target_kind, target_id, \
                  sort_order, auto, outcome, session_mode) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    id,
                    space_path,
                    e.source_kind,
                    e.source_id,
                    e.source_port,
                    e.target_kind,
                    e.target_id,
                    e.sort_order,
                    i64::from(e.auto),
                    e.outcome,
                    e.session_mode
                ],
            )?;
        }

        let stages = load_stages_on(&guard, space_path)?;
        for s in &stages {
            sync_stage_mirror_on(&guard, space_path, &s.slug)?;
        }

        drop(guard);
        self.get_workflow_graph(space_path)
    }
}
