//! Workflows v2 persistence: edge-level transition rules (`workflow_edges`),
//! non-column Action nodes (`workflow_actions`), cross-task Ralph loop runs
//! (`workflow_loop_runs`), and mutable Session-stage tracking for `keep` /
//! `compact` handoffs.
//!
//! The loop run's MACHINERY is its own sibling, [`workflow_v2_loop`]: the three
//! verbs, the two bound defaults, the row type and its mapper live there. What
//! stays here is the graph the loop hangs off, the `workflow_loop_runs` TABLE DDL
//! (schema is created in ONE place — `WORKFLOW_V2_SCHEMA` below), and the graph
//! read that carries a Space's open run by calling that sibling.

// WHY THIS FILE PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule):
// every `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
// `rusqlite::Connection` — a single, shared resource a panic mid-transaction
// can leave genuinely unusable — so these sites panic rather than recover.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::rows::{stage_row_from, STAGE_COLUMNS};
use super::stages::seed_default_stages;
use super::workflow_v2_mirror::{
    ensure_workflow_edges_seeded_on, sync_stage_mirror_on, sync_stage_mirrors_for_replacement_on,
    sync_stages_pointing_at_action_on,
};
use super::workflow_v2_sync::{
    mark_workflow_action_dirty_in, mark_workflow_action_tombstone_in, mark_workflow_edge_dirty_in,
    mark_workflow_edge_tombstone_in,
};
use super::{BoardError, Db, FieldPatch, StageRow};

// THE STAGE-MIRROR SUBJECT IS ITS OWN SIBLING — [`workflow_v2_mirror`], ADR 0113's
// split on a SUBJECT rather than on a table, the same move that put the loop run in
// [`workflow_v2_loop`]. What stays here is the graph: the two tables' rows, their
// CRUD verbs and the whole-graph replacement. The mirror's two functions are
// RE-EXPORTED as private `use` lines rather than renamed, so every existing call site
// inside `impl Db` below keeps resolving to the same spelling and no reader has to
// learn a new name to follow a write.

// THE LOOP-RUN SUBJECT LIVES IN ITS OWN SIBLING — [`workflow_v2_loop`], ADR 0113's
// split on a subject boundary rather than on a table. The three rows below are
// RE-EXPORTED here and not renamed, so every existing spelling keeps resolving: the
// two-hop widening in `storage/mod.rs` (`pub use db::workflow_v2::{…}`) is what makes
// `crate::storage::WorkflowLoopRunRow` lib API, and `commands/workflow_v2.rs` and
// `tests/workflow_v2.rs` import through this path too.
pub use super::workflow_v2_loop::{
    LoopStepVerdict, PullNextConfig, WorkflowLoopRunRow, STOP_REASON_STOPPED,
};

pub const SESSION_MODE_NEW: &str = "new";
pub const SESSION_MODE_KEEP: &str = "keep";
pub const SESSION_MODE_COMPACT: &str = "compact";

pub const ACTION_KIND_SEQUENCE: &str = "sequence";
pub const ACTION_KIND_PULL_NEXT: &str = "pull_next";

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
    stop_reason TEXT,
    stopped_by_user INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_workflow_loop_runs_open
    ON workflow_loop_runs(space_path) WHERE finished_at IS NULL;

-- ONE ROW PER TASK A LOOP PULLED, written in the same statement batch as the run's
-- counters so it cannot commit separately from them. It exists for two reasons and
-- neither is bookkeeping for its own sake:
--
--  1. FAILURE ATTRIBUTION. `record_workflow_loop_failure` is called from a settle that
--     knows its Space and its task, and the Space's single open row used to be the only
--     thing it could check — so an UNRELATED cancelled card in the same Space charged,
--     and at the limit stopped, a loop that had never seen that card. The task id is the
--     identity `workflow_runs` already carries, and this table is what lets a failure be
--     matched to the loop that actually selected it.
--  2. THE RESERVATION. A pull verdict is returned BEFORE the caller moves the card, so
--     two steps inside that window could both select the same Task and both advance the
--     counters. Writing the pick AT SELECTION holds the Task between the decision and
--     the action, and a second step's candidate loop skips it.
CREATE TABLE IF NOT EXISTS workflow_loop_task_picks (
    loop_run_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    picked_at INTEGER NOT NULL,
    released INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (loop_run_id, task_id)
);

-- `released` is how a pick gives the Task back: a launch that resolves without starting
-- work must not leave the Task permanently ineligible for every later loop.
CREATE INDEX IF NOT EXISTS idx_workflow_loop_task_picks_open
    ON workflow_loop_task_picks(loop_run_id) WHERE released = 0;

-- Lazy column, added by `init_schema`'s `pragma_table_info` guard below rather than
-- here: `CREATE TABLE IF NOT EXISTS` does not re-run on an existing database, so a
-- column declared only in the DDL never reaches a database this version opened first.
-- `stopped_by_user` is what makes "Stop loop" STICK: closing the open row is not
-- enough, because the next Pull next step finds no open row and opens a new one.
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
    // THE SAME LAZY-COLUMN GUARD for `workflow_loop_runs.stopped_by_user`, which the
    // DDL above cannot deliver to a database that already exists (`CREATE TABLE IF NOT
    // EXISTS` is a no-op on one).
    let has_stopped: i64 = conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('workflow_loop_runs') \
         WHERE name = 'stopped_by_user'",
        [],
        |row| row.get(0),
    )?;
    if has_stopped == 0 {
        conn.execute_batch(
            "ALTER TABLE workflow_loop_runs ADD COLUMN stopped_by_user INTEGER NOT NULL DEFAULT 0",
        )?;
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
pub struct WorkflowGraphRow {
    pub edges: Vec<WorkflowEdgeRow>,
    pub actions: Vec<WorkflowActionRow>,
    pub active_loop: Option<WorkflowLoopRunRow>,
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

// `pub(super)` — not private — because the loop-run sibling reads this one helper.
pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// THE VALIDATORS AND THE ROW MAPPERS LIVE IN [`super::workflow_v2_sync`], the
// Workflows v2 SYNC sibling: `workflow_v2.rs` is baselined at its 776-code-line
// gate with zero headroom, and the dirty-mark calls this file adds had to be
// offset by moving helpers out. They are RE-EXPORTED here so every existing call
// site inside `impl Db` keeps resolving to the same spelling.
pub(super) use super::workflow_v2_sync::{
    action_row_from, edge_row_from, reject_duplicate_ids, validate_action_kind,
    validate_endpoint_kind, validate_session_mode, ACTION_SELECT, EDGE_SELECT,
};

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
        // The loop row is the LOOP subject's; the graph read carries the Space's
        // currently-open run, so this one site borrows the sibling's read half.
        let active_loop = super::workflow_v2_loop::open_loop_run_on(&guard, space_path)?;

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
        sort_order: Option<i64>,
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
        // (a Task can only move to one Stage), and at most one may target a Pull next.
        //
        // BOTH counts are over the source's WHOLE edge set and NOT per port. The
        // `e.source_port != source_port` guard this used to carry looked like a
        // refinement and was the hole: connecting port `1` to one Stage and then the
        // SAME port to a second Stage compared every existing edge against a port it
        // could never differ from, so the second write passed and the canvas permits it
        // (`WorkflowsCanvas.tsx`'s drag writes whatever port the drag started on). The
        // rule is about what a Then can DO — one destination, one follow-up — and a port
        // is not a second Then.
        //
        // The Pull-next half closes the other reachable skip. `advise.rs` assigns
        // `follow_up` only while it is `None`, so a Then wired to two Pull next actions
        // ran the first and silently dropped the second; refusing the second at the write
        // boundary is the honest answer for a graph shape the runtime cannot execute, and
        // it is the same answer `Then → Then` already gets six lines below.
        if source_kind == "action"
            && action_by_id_on(&guard, space_path, source_id)?
                .is_some_and(|a| a.kind == ACTION_KIND_SEQUENCE)
        {
            let existing = edges_from_source_on(&guard, space_path, "action", source_id)?;
            let others: Vec<&WorkflowEdgeRow> = existing
                .iter()
                .filter(|e| id.is_none_or(|eid| e.id != eid))
                .collect();
            if target_kind == "stage" && others.iter().any(|e| e.target_kind == "stage") {
                return Err(BoardError::InvalidWorkflow(
                    "A Then (Sequence) node can move the current Task to at most one Stage; connect additional outputs to Action nodes instead."
                        .to_string(),
                ));
            }
            if target_kind == "action" {
                let target_is_pull = action_by_id_on(&guard, space_path, target_id)?
                    .is_some_and(|a| a.kind == ACTION_KIND_PULL_NEXT);
                let mut already_has_pull = false;
                for e in &others {
                    if e.target_kind != "action" {
                        continue;
                    }
                    if action_by_id_on(&guard, space_path, &e.target_id)?
                        .is_some_and(|a| a.kind == ACTION_KIND_PULL_NEXT)
                    {
                        already_has_pull = true;
                        break;
                    }
                }
                if target_is_pull && already_has_pull {
                    return Err(BoardError::InvalidWorkflow(
                        "A Then (Sequence) node can follow at most one Pull next action — the advance runtime resolves a Then to one Stage and one Pull next, so a second one would be drawn and silently skipped."
                            .to_string(),
                    ));
                }
            }
        }

        // A `Then` node whose output is ANOTHER `Then` node is refused, and the reason is
        // that the runtime does not follow it. `advise.rs` resolves a Then's outputs to
        // exactly one Stage destination and at most one `pull_next` follow-up, so a
        // Then → Then edge is a connection the canvas DRAWS and the advice SILENTLY
        // DROPS: the card looks wired to a second action and no step ever reaches it. A
        // refused write with a sentence is the honest answer to a graph shape that cannot
        // execute — the alternative is the "reports success for a call that did something
        // else" class ADR 0079 rejects.
        //
        // The chain a Then CAN own is `Then → {Stage, Pull next}`, which is what
        // `sync_stage_mirror_on`'s mirror and `advise.rs`'s resolution both assume.
        if source_kind == "action" && target_kind == "action" {
            if let Some(action) = action_by_id_on(&guard, space_path, source_id)? {
                if action.kind == ACTION_KIND_SEQUENCE {
                    if let Some(target) = action_by_id_on(&guard, space_path, target_id)? {
                        if target.kind == ACTION_KIND_SEQUENCE {
                            return Err(BoardError::InvalidWorkflow(
                                "A Then (Sequence) node cannot connect to another Then node — the advance runtime resolves a Then to one Stage and at most one Pull next, so a Then → Then step would never run."
                                    .to_string(),
                            ));
                        }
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

        // THREE cases and not two. An existing row keeps its own position; a NEW row
        // that names one (`sort_order`, the SPLICE case) takes the position it was given,
        // because the row it replaces is about to be deleted and its slot is the only
        // reason the advice resolved this connection rather than a sibling's; and a NEW
        // row that names none is appended. Without the middle case a splice lands after
        // the source's remaining edges and `advise.rs`'s head-is-the-default rule picks a
        // different connection than the one the person split.
        let sort_order = match (existing_order, sort_order) {
            (Some(o), _) => o,
            (None, Some(wanted)) => wanted,
            (None, None) => {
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
            sync_stage_mirror_on(&guard, space_path, source_id, true)?;
        }
        // RULE 2 OF `sync_stage_mirror_on`: an edge landing ON an action moves the mirror
        // of every stage that points at it, because the stage's destination is resolved
        // THROUGH the action.
        if target_kind == "action" {
            sync_stages_pointing_at_action_on(&guard, space_path, target_id, true)?;
        }

        // THE SYNC MARKER, under the same guard as the write: a local edge write has
        // to reach the dirty queue so a second device receives it. An over-bound id
        // is not a local failure — the row SAVED.
        mark_workflow_edge_dirty_in(&guard, &edge_id, space_path)?;

        let row = guard.query_row(
            &format!("SELECT {EDGE_SELECT} FROM workflow_edges WHERE id = ?1"),
            params![edge_id],
            edge_row_from,
        )?;
        Ok(row)
    }

    /// Updates an edge's rule fields.
    ///
    /// `outcome` is a [`FieldPatch`] AND NOT AN `Option<Option<&str>>`, and the reason
    /// is the one `commands/tasks.rs::patch_field` documents for the board: Tauri
    /// deserializes an ABSENT key and an explicit `null` into the SAME `None`, so an
    /// `Option<Option<_>>` parameter cannot express the third state below this point.
    /// "Always (default)" on an edge sends `outcome: null`, which arrived as outer
    /// `None`, which the old body read as KEEP — so clearing a condition was impossible
    /// and the panel's own button silently did nothing. [`FieldPatch::Keep`] is now
    /// reachable only from an absent key, and [`FieldPatch::Clear`] from an explicit one.
    pub fn update_workflow_edge(
        &self,
        space_path: &str,
        edge_id: &str,
        auto: Option<bool>,
        outcome: FieldPatch<'_>,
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
        // `Set("")` is a CLEAR and not an empty-string outcome: the wire's only spelling
        // of "no condition" is an empty or null value, and the panel sends `""` from its
        // own "Always (default)" chip. Storing `Some("")` would keep the column
        // non-null while making every `outcome` comparison miss, which is the same
        // defect one column over.
        let new_outcome = match &outcome {
            FieldPatch::Set(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }
            FieldPatch::Clear => None,
            FieldPatch::Keep => current.outcome.clone(),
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
            sync_stage_mirror_on(&guard, space_path, &current.source_id, true)?;
        }

        // THE SYNC MARKER, under the same guard as the write.
        mark_workflow_edge_dirty_in(&guard, edge_id, space_path)?;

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
        // THE TARGET TOO, and not only the source: removing an edge that landed ON an
        // action changes what the stages pointing at that action mirror (the destination
        // is resolved THROUGH the action), so the delete has to re-sync them as well.
        let target_action: Option<String> = guard
            .query_row(
                "SELECT target_id FROM workflow_edges \
                 WHERE space_path = ?1 AND id = ?2 AND target_kind = 'action'",
                params![space_path, edge_id],
                |r| r.get(0),
            )
            .optional()?;
        let deleted_edges = guard.execute(
            "DELETE FROM workflow_edges WHERE space_path = ?1 AND id = ?2",
            params![space_path, edge_id],
        )?;
        // A no-op delete must not publish a global tombstone for another Space's row.
        if deleted_edges > 0 {
            mark_workflow_edge_tombstone_in(&guard, edge_id, space_path)?;
        }
        if let Some((kind, src_id)) = source {
            if kind == "stage" {
                sync_stage_mirror_on(&guard, space_path, &src_id, true)?;
            }
        }
        if let Some(action_id) = target_action {
            sync_stages_pointing_at_action_on(&guard, space_path, &action_id, true)?;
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
        // THE SYNC MARKER, under the same guard as the write.
        mark_workflow_action_dirty_in(&guard, &id, space_path)?;
        Ok(row)
    }

    /// Updates an action's label and config.
    ///
    /// `label` is a [`FieldPatch`] for exactly the reason [`Self::update_workflow_edge`]'s
    /// `outcome` is: an `Option<Option<&str>>` cannot see the difference between an
    /// absent key and an explicit `null`, so a blanking label arrived as KEEP.
    pub fn update_workflow_action(
        &self,
        space_path: &str,
        action_id: &str,
        label: FieldPatch<'_>,
        config_json: Option<&str>,
    ) -> Result<WorkflowActionRow, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let current = action_by_id_on(&guard, space_path, action_id)?.ok_or_else(|| {
            BoardError::InvalidWorkflow(format!("action `{action_id}` not found"))
        })?;
        let new_label = match &label {
            FieldPatch::Set(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }
            FieldPatch::Clear => None,
            FieldPatch::Keep => current.label,
        };
        let new_config = config_json
            .map(str::to_string)
            .unwrap_or(current.config_json);
        guard.execute(
            "UPDATE workflow_actions SET label = ?1, config_json = ?2 \
             WHERE space_path = ?3 AND id = ?4",
            params![new_label, new_config, space_path, action_id],
        )?;
        // THE SYNC MARKER, under the same guard as the write.
        mark_workflow_action_dirty_in(&guard, action_id, space_path)?;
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
        let mut guard = self.conn.lock().expect("db mutex poisoned");
        let tx = guard.transaction()?;
        // The action delete is the ownership check and the first write. A wrong-
        // Space delete returns before any cascade or tombstone; a successful delete
        // keeps the action, edge cascade, tombstones, and mirror updates in one
        // transaction so a marker failure cannot leave a half-deleted graph.
        let deleted_actions = tx.execute(
            "DELETE FROM workflow_actions WHERE space_path = ?1 AND id = ?2",
            params![space_path, action_id],
        )?;
        if deleted_actions == 0 {
            return Ok(());
        }
        // Collect stages whose outgoing edges point at this action so we can re-sync.
        let affected_stages: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT DISTINCT source_id FROM workflow_edges \
                 WHERE space_path = ?1 AND source_kind = 'stage' \
                 AND target_kind = 'action' AND target_id = ?2",
            )?;
            let rows = stmt
                .query_map(params![space_path, action_id], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        // THE CASCADE'S EDGE IDS come from DELETE ... RETURNING, not from a
        // pre-delete SELECT: only rows this statement actually removed are
        // tombstoned. The predicates remain scoped to the supplied Space.
        let cascade_edges: Vec<String> = {
            let mut stmt = tx.prepare(
                "DELETE FROM workflow_edges WHERE space_path = ?1 \
                 AND ((source_kind = 'action' AND source_id = ?2) \
                      OR (target_kind = 'action' AND target_id = ?2)) \
                 RETURNING id",
            )?;
            let rows = stmt
                .query_map(params![space_path, action_id], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        // THE TOMBSTONE MARKERS, under the same transaction: the action AND every edge
        // the cascade removed are deleted records, and each needs its own ADR 0150
        // tombstone on the next cycle. A no-op delete returned above publishes nothing.
        mark_workflow_action_tombstone_in(&tx, action_id, space_path)?;
        for edge_id in &cascade_edges {
            mark_workflow_edge_tombstone_in(&tx, edge_id, space_path)?;
        }
        for slug in affected_stages {
            sync_stage_mirror_on(&tx, space_path, &slug, true)?;
        }
        tx.commit()?;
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
        // THE SYNC MARKER, under the same guard as the write: a canvas drag of an
        // action node syncs alongside a stage drag (`set_stage_position`).
        mark_workflow_action_dirty_in(&guard, action_id, space_path)?;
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

    /// Replaces a Space's whole edge + action set with `actions` / `edges`.
    ///
    /// THE DELETES AND THE INSERTS ARE ONE TRANSACTION, and that is the whole
    /// method's shape rather than a detail: this verb deletes a Space's graph BEFORE
    /// it has written anything, so a payload that fails part-way through the insert
    /// loops would leave the Space with zero edges and zero actions — the graph GONE,
    /// not merely un-updated. `board.rs::reorder_tasks` states the same rule for the
    /// same reason: a rejection inside the transaction is what makes the call atomic.
    ///
    /// Caller-supplied DUPLICATE ids are refused before the loop for a second reason.
    /// `id` is the PRIMARY KEY and is taken verbatim, so a repeated id is the failure
    /// mode a caller can actually produce, and it used to surface as a bare
    /// `UNIQUE constraint failed` from the SECOND insert — after the deletes. Refusing
    /// it here makes the common case a clean refusal that names the id, with nothing
    /// rolled back; the transaction is what covers every OTHER mid-loop failure.
    ///
    /// The transaction half has NO test, and that is MEASURED rather than assumed: this
    /// schema carries no CHECK constraint and no range rule (`mod.rs`'s `gate` comments
    /// argue that per column), the two `NOT NULL` columns a payload can reach accept the
    /// empty string, and a REAL column stores a NaN — so no payload the wire can spell
    /// drives an INSERT between the deletes and the commit to fail. A `NOT NULL`, a
    /// foreign key or a CHECK added above this method is what a rollback test would need,
    /// and that test would have to add the rule first.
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
        reject_duplicate_ids(actions.iter().filter_map(|a| a.id.as_deref()), "action")?;
        reject_duplicate_ids(edges.iter().filter_map(|e| e.id.as_deref()), "edge")?;

        let mut guard = self.conn.lock().expect("db mutex poisoned");
        let tx = guard.transaction()?;
        // THE PRIOR IDS, read BEFORE the deletes erase the evidence: every existing
        // edge/action id for this Space is a record the far side may hold, and any id
        // NOT present in the replacement set is a deleted record that needs its own
        // ADR 0150 tombstone. Ids present in the replacement are re-marked live
        // (`deleted = 0`) by the insert loops below, which clears any stale tombstone
        // mark the upsert would otherwise leave behind.
        let prior_action_ids: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id FROM workflow_actions WHERE space_path = ?1")?;
            let rows = stmt
                .query_map(params![space_path], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let prior_edge_ids: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id FROM workflow_edges WHERE space_path = ?1")?;
            let rows = stmt
                .query_map(params![space_path], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let replacement_action_ids: std::collections::HashSet<String> =
            actions.iter().filter_map(|a| a.id.clone()).collect();
        let replacement_edge_ids: std::collections::HashSet<String> =
            edges.iter().filter_map(|e| e.id.clone()).collect();
        tx.execute(
            "DELETE FROM workflow_edges WHERE space_path = ?1",
            params![space_path],
        )?;
        tx.execute(
            "DELETE FROM workflow_actions WHERE space_path = ?1",
            params![space_path],
        )?;
        // THE TOMBSTONE MARKERS for every PRIOR id NOT present in the replacement
        // set, inside the same transaction as the deletes: each is a deleted record
        // the far side may hold, and without its tombstone the next push from that
        // side resurrects it. Ids present in the replacement are re-marked live
        // (`deleted = 0`) by the insert loops below, so a retained id never carries
        // a stale tombstone mark.
        for id in &prior_action_ids {
            if !replacement_action_ids.contains(id) {
                mark_workflow_action_tombstone_in(&tx, id, space_path)?;
            }
        }
        for id in &prior_edge_ids {
            if !replacement_edge_ids.contains(id) {
                mark_workflow_edge_tombstone_in(&tx, id, space_path)?;
            }
        }
        // THE STOP IS CLEARED HERE AND ONLY HERE. A user who rewires the Space's graph is
        // starting over, and a `stopped_by_user` row that outlived the graph it stopped
        // would be a loop nobody can restart from the canvas: `step_workflow_loop` reads
        // that row before it reads the graph, so the refusal would survive the very edit
        // meant to undo it. Closing a loop is NOT a restart (`close_workflow_loop`
        // documents the OR); replacing the graph is.
        tx.execute(
            "DELETE FROM workflow_loop_runs WHERE space_path = ?1 AND stopped_by_user = 1",
            params![space_path],
        )?;

        for a in actions {
            let id =
                a.id.clone()
                    .unwrap_or_else(|| format!("act_{}", Uuid::new_v4()));
            tx.execute(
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
            // EVERY INSERTED ACTION IS A LOCAL WRITE AND GOES ON THE DIRTY QUEUE,
            // inside the same transaction — a half-marked replacement would leave a
            // second device with a graph it never saw whole.
            mark_workflow_action_dirty_in(&tx, &id, space_path)?;
        }

        for e in edges {
            let id =
                e.id.clone()
                    .unwrap_or_else(|| format!("edg_{}", Uuid::new_v4()));
            tx.execute(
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
            // EVERY INSERTED EDGE IS A LOCAL WRITE AND GOES ON THE DIRTY QUEUE, in
            // the same transaction as the inserts it belongs to.
            mark_workflow_edge_dirty_in(&tx, &id, space_path)?;
        }

        sync_stage_mirrors_for_replacement_on(&tx, space_path, true)?;

        // COMMITTED BEFORE the guard is dropped, and the drop is not optional: the
        // mutex is not reentrant, so `get_workflow_graph` below acquires it again. An
        // uncommitted `tx` also rolls back on drop, which would answer the caller with
        // a graph it never wrote.
        tx.commit()?;
        drop(guard);
        self.get_workflow_graph(space_path)
    }
}
