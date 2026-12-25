//! The Workflows v2 SYNC subject of `db`: the paged read-alls, the direct point
//! reads, the pull writers and the dirty-mark helpers for `workflow_actions` and
//! `workflow_edges`.
//!
//! WHY THIS IS ITS OWN SIBLING (ADR 0113's subject rule, and the size ratchet):
//! [`super::workflow_v2`] is baselined at its 776-code-line gate with zero
//! headroom, and [`super::mod`](super) at 835. The graph's CRUD verbs stay in
//! `workflow_v2` and call the dirty-mark helpers declared HERE; the sync SQL —
//! the two keyset-paged read-alls, the two point reads the dirty-push path uses
//! instead of a 2,000-row scan, and the two pull writers — lives here.
//!
//! WHY THE POINT READS EXIST: a dirty marker for a `workflow_action` /
//! `workflow_edge` carries the row's globally unique id and nothing else, and the
//! id's place in the keyset ordering is not derivable from it. Reading the row
//! through a keyset page would either miss it or scan up to
//! `LEVER_SYNC_PAGE_ROWS` rows to find it — so the push path reads by PRIMARY KEY
//! directly (`workflow_action_cells_for_sync` / `workflow_edge_cells_for_sync`).

use rusqlite::{params, Connection, OptionalExtension, Row};

use super::lever_dirty::{
    syncable_workflow_action_record_id, syncable_workflow_edge_record_id, LeverMarker,
};
use super::lever_sync::{cell, clamp_page_rows, SyncRow};
use super::workflow_v2::{
    WorkflowActionRow, WorkflowEdgeRow, ACTION_KIND_PULL_NEXT, ACTION_KIND_SEQUENCE,
    SESSION_MODE_COMPACT, SESSION_MODE_KEEP, SESSION_MODE_NEW,
};
use super::workflow_v2_mirror::sync_stage_mirrors_for_replacement_on;
use super::{ApplyWrite, BoardError, Db, DbError};

use crate::lever::schema::RecordKind;

/// The `workflow_actions` table's SEVEN columns IN DDL ORDER — the raw twin of the
/// row the graph verbs return.
pub(super) const WORKFLOW_ACTION_RAW_COLUMNS: [&str; 7] = [
    "id",
    "space_path",
    "kind",
    "label",
    "config_json",
    "position_x",
    "position_y",
];

/// The `workflow_edges` table's ELEVEN columns IN DDL ORDER.
pub(super) const WORKFLOW_EDGE_RAW_COLUMNS: [&str; 11] = [
    "id",
    "space_path",
    "source_kind",
    "source_id",
    "source_port",
    "target_kind",
    "target_id",
    "sort_order",
    "auto",
    "outcome",
    "session_mode",
];

/// The column list the graph verbs' row reads use — the same eleven names as
/// [`WORKFLOW_EDGE_RAW_COLUMNS`], spelled as one SQL fragment.
pub(super) const EDGE_SELECT: &str = "id, space_path, source_kind, source_id, source_port, \
    target_kind, target_id, sort_order, auto, outcome, session_mode";

/// The column list the graph verbs' action reads use.
pub(super) const ACTION_SELECT: &str =
    "id, space_path, kind, label, config_json, position_x, position_y";

/// Map one raw `workflow_edges` row to its typed row — the same mapper the graph
/// verbs in [`super::workflow_v2`] use, moved here to offset that file's
/// dirty-mark additions against its size baseline.
pub(super) fn edge_row_from(row: &Row<'_>) -> rusqlite::Result<WorkflowEdgeRow> {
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

/// Map one raw `workflow_actions` row to its typed row.
pub(super) fn action_row_from(row: &Row<'_>) -> rusqlite::Result<WorkflowActionRow> {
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

/// Validate a `session_mode` spelling — the graph verbs' write boundary.
pub(super) fn validate_session_mode(mode: &str) -> Result<&str, BoardError> {
    match mode {
        SESSION_MODE_NEW | SESSION_MODE_KEEP | SESSION_MODE_COMPACT => Ok(mode),
        other => Err(BoardError::InvalidWorkflow(format!(
            "invalid session_mode `{other}`: expected `new`, `keep`, or `compact`"
        ))),
    }
}

/// Validate an edge endpoint kind (`stage` or `action`).
pub(super) fn validate_endpoint_kind(kind: &str) -> Result<&str, BoardError> {
    match kind {
        "stage" | "action" => Ok(kind),
        other => Err(BoardError::InvalidWorkflow(format!(
            "invalid endpoint kind `{other}`: expected `stage` or `action`"
        ))),
    }
}

/// Validate an action kind (`sequence` or `pull_next`).
pub(super) fn validate_action_kind(kind: &str) -> Result<&str, BoardError> {
    match kind {
        ACTION_KIND_SEQUENCE | ACTION_KIND_PULL_NEXT => Ok(kind),
        other => Err(BoardError::InvalidWorkflow(format!(
            "invalid action kind `{other}`: expected `sequence` or `pull_next`"
        ))),
    }
}

/// Refuses a caller-supplied id repeated in one replace payload, BEFORE anything is
/// written. `id` is the PRIMARY KEY on both graph tables and `replace_workflow_graph`
/// takes it verbatim, so a repeat is the one failure a caller can produce on purpose —
/// and the sentence names the id, which a `UNIQUE constraint failed` from the second
/// INSERT does not.
pub(super) fn reject_duplicate_ids<'a>(
    ids: impl Iterator<Item = &'a str>,
    table: &str,
) -> Result<(), BoardError> {
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(BoardError::InvalidWorkflow(format!(
                "duplicate {table} id `{id}` in one replace payload — every id must be \
                 unique, or left unset so one is generated"
            )));
        }
    }
    Ok(())
}

/// One cell of a pulled record, as required TEXT — a refusal when the column is
/// absent or is not a string.
fn required_text(cells: &[(String, serde_json::Value)], name: &str) -> Result<String, ApplyWrite> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_str().map(str::to_string))
        .ok_or_else(|| {
            ApplyWrite::Rejected(format!(
                "the pulled record carries no usable `{name}` text cell, so the row's key or \
                 its scoping column cannot be named"
            ))
        })
}

/// One cell of a pulled record, as optional TEXT — `None` for a NULL, a missing
/// column or a non-text value.
fn optional_text(cells: &[(String, serde_json::Value)], name: &str) -> Option<String> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_str().map(str::to_string))
}

/// One cell of a pulled record, as an integer — a refusal when the column is
/// absent, NULL or not a number.
fn required_integer(cells: &[(String, serde_json::Value)], name: &str) -> Result<i64, ApplyWrite> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_i64())
        .ok_or_else(|| {
            ApplyWrite::Rejected(format!(
                "the pulled record carries no usable `{name}` integer cell"
            ))
        })
}

/// One cell of a pulled record, as an optional integer.
fn optional_integer(cells: &[(String, serde_json::Value)], name: &str) -> Option<i64> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_i64())
}

/// One cell of a pulled record, as an optional REAL.
fn optional_f64(cells: &[(String, serde_json::Value)], name: &str) -> Option<f64> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_f64())
}

/// One cell of a pulled record, as the TEXT its column stores (a JSON string lands
/// as its own text, every other JSON value as its `to_string()`).
fn raw_text(cells: &[(String, serde_json::Value)], name: &str) -> Option<String> {
    let value = cells
        .iter()
        .find(|(column, _)| column == name)
        .map(|(_, v)| v)?;
    match value {
        serde_json::Value::Null => None,
        serde_json::Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

/// Read every raw column of one row, by column index, as `(name, value)` pairs —
/// the shape the paged read-alls and the point reads share.
fn raw_cells(
    row: &rusqlite::Row<'_>,
    columns: &[&str],
) -> rusqlite::Result<Vec<(String, serde_json::Value)>> {
    let mut cells: Vec<(String, serde_json::Value)> = Vec::with_capacity(columns.len());
    for (index, name) in columns.iter().enumerate() {
        let value = cell(row, index)?;
        cells.push(((*name).to_string(), value));
    }
    Ok(cells)
}

impl Db {
    /// The next page of `workflow_actions` for the corpus walk, keyset-paged on the
    /// globally unique `id` primary key: `id > ?1 ORDER BY id ASC LIMIT ?2`, clamped
    /// by [`clamp_page_rows`]. NO `space_path` filter — a Space the server has never
    /// seen still has to sync, and the id is globally unique so the keyset needs no
    /// scoping column.
    pub fn workflow_actions_page_for_sync(
        &self,
        after_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SyncRow<String>>, DbError> {
        let page = clamp_page_rows(limit);
        let sql = format!(
            "SELECT {} FROM workflow_actions WHERE id > ?1 ORDER BY id ASC LIMIT ?2",
            WORKFLOW_ACTION_RAW_COLUMNS.join(", ")
        );
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&sql)?;
        let rows = stmt.query_and_then(params![after_id.unwrap_or(""), page], |row| {
            let id = row.get::<_, String>(0)?;
            Ok((id, raw_cells(row, &WORKFLOW_ACTION_RAW_COLUMNS)?))
        })?;
        rows.collect()
    }

    /// The next page of `workflow_edges` for the corpus walk, keyset-paged on `id`.
    pub fn workflow_edges_page_for_sync(
        &self,
        after_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SyncRow<String>>, DbError> {
        let page = clamp_page_rows(limit);
        let sql = format!(
            "SELECT {} FROM workflow_edges WHERE id > ?1 ORDER BY id ASC LIMIT ?2",
            WORKFLOW_EDGE_RAW_COLUMNS.join(", ")
        );
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&sql)?;
        let rows = stmt.query_and_then(params![after_id.unwrap_or(""), page], |row| {
            let id = row.get::<_, String>(0)?;
            Ok((id, raw_cells(row, &WORKFLOW_EDGE_RAW_COLUMNS)?))
        })?;
        rows.collect()
    }

    /// One `workflow_actions` row's cells, read DIRECTLY by its primary key.
    ///
    /// ⚠ THIS IS NOT A KEYSET PAGE: a dirty marker for a `workflow_action` carries
    /// the row's globally unique id and nothing else, and the id's place in the
    /// keyset ordering is not derivable from it. Reading through a page would either
    /// miss the row or scan up to `LEVER_SYNC_PAGE_ROWS` rows to find it — so the
    /// dirty-push path reads by PRIMARY KEY and answers `Ok(None)` when the row is
    /// gone.
    pub fn workflow_action_cells_for_sync(
        &self,
        id: &str,
    ) -> Result<Option<Vec<(String, serde_json::Value)>>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&format!(
            "SELECT {} FROM workflow_actions WHERE id = ?1",
            WORKFLOW_ACTION_RAW_COLUMNS.join(", ")
        ))?;
        let cells = stmt
            .query_row(params![id], |row| {
                raw_cells(row, &WORKFLOW_ACTION_RAW_COLUMNS)
            })
            .optional()?;
        Ok(cells)
    }

    /// One `workflow_edges` row's cells, read DIRECTLY by its primary key.
    pub fn workflow_edge_cells_for_sync(
        &self,
        id: &str,
    ) -> Result<Option<Vec<(String, serde_json::Value)>>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&format!(
            "SELECT {} FROM workflow_edges WHERE id = ?1",
            WORKFLOW_EDGE_RAW_COLUMNS.join(", ")
        ))?;
        let cells = stmt
            .query_row(params![id], |row| {
                raw_cells(row, &WORKFLOW_EDGE_RAW_COLUMNS)
            })
            .optional()?;
        Ok(cells)
    }

    /// Land one pulled `workflow_action` row.
    ///
    /// THE CROSS-SPACE GUARD MATCHES `apply_task`: a row with the same globally
    /// unique `id` already exists locally under a DIFFERENT `space_path` — the two
    /// Spaces are the same graph identity on two machines, and silently moving the
    /// row would leave one Space's graph pointing at another's rows. Refused, not
    /// parked: parking would retry forever on a decision only a human can make.
    ///
    /// `space_path` IS WRITTEN ON THE INSERT AND OMITTED FROM THE UPDATE'S SET LIST,
    /// for the same reason `apply_task` omits it: the guard above is only reached
    /// when the local row and the pulled record agree on the Space, so the column is
    /// a no-op on the update arm and leaving it out makes the refusal a fact about
    /// the statement rather than a check somebody has to remember to run.
    pub fn apply_workflow_action(
        &self,
        cells: &[(String, serde_json::Value)],
    ) -> Result<ApplyWrite, DbError> {
        let id = match required_text(cells, "id") {
            Ok(id) => id,
            Err(rejected) => return Ok(rejected),
        };
        let space_path = match required_text(cells, "space_path") {
            Ok(space) => space,
            Err(rejected) => return Ok(rejected),
        };
        let kind = match required_text(cells, "kind") {
            Ok(kind) => kind,
            Err(rejected) => return Ok(rejected),
        };
        let config_json = match required_text(cells, "config_json") {
            Ok(config) => config,
            Err(rejected) => return Ok(rejected),
        };
        let label = optional_text(cells, "label");
        let position_x = optional_f64(cells, "position_x");
        let position_y = optional_f64(cells, "position_y");
        let guard = self.conn.lock().expect("db mutex poisoned");
        let local_space: Option<String> = guard
            .query_row(
                "SELECT space_path FROM workflow_actions WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(local_space) = &local_space {
            if local_space != &space_path {
                return Ok(ApplyWrite::Rejected(format!(
                    "the workflow action already exists in `{local_space}` and the pulled record \
                     says `{space_path}` — a cross-Space collision on a globally unique id is \
                     refused rather than moved into another Space's graph"
                )));
            }
        }
        guard.execute(
            "INSERT INTO workflow_actions \
             (id, space_path, kind, label, config_json, position_x, position_y) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT(id) DO UPDATE SET \
               kind = excluded.kind, \
               label = excluded.label, \
               config_json = excluded.config_json, \
               position_x = excluded.position_x, \
               position_y = excluded.position_y",
            params![
                id,
                space_path,
                kind,
                label,
                config_json,
                position_x,
                position_y
            ],
        )?;
        Ok(ApplyWrite::Written {
            updated: local_space.is_some(),
        })
    }

    /// Land one pulled `workflow_edge` row, with the same cross-Space guard and the
    /// same insert/written split as [`Self::apply_workflow_action`].
    pub fn apply_workflow_edge(
        &self,
        cells: &[(String, serde_json::Value)],
    ) -> Result<ApplyWrite, DbError> {
        let id = match required_text(cells, "id") {
            Ok(id) => id,
            Err(rejected) => return Ok(rejected),
        };
        let space_path = match required_text(cells, "space_path") {
            Ok(space) => space,
            Err(rejected) => return Ok(rejected),
        };
        let source_kind = match required_text(cells, "source_kind") {
            Ok(kind) => kind,
            Err(rejected) => return Ok(rejected),
        };
        let source_id = match required_text(cells, "source_id") {
            Ok(id) => id,
            Err(rejected) => return Ok(rejected),
        };
        let source_port = match required_text(cells, "source_port") {
            Ok(port) => port,
            Err(rejected) => return Ok(rejected),
        };
        let target_kind = match required_text(cells, "target_kind") {
            Ok(kind) => kind,
            Err(rejected) => return Ok(rejected),
        };
        let target_id = match required_text(cells, "target_id") {
            Ok(id) => id,
            Err(rejected) => return Ok(rejected),
        };
        let session_mode = match required_text(cells, "session_mode") {
            Ok(mode) => mode,
            Err(rejected) => return Ok(rejected),
        };
        let sort_order = match required_integer(cells, "sort_order") {
            Ok(order) => order,
            Err(rejected) => return Ok(rejected),
        };
        let auto = optional_integer(cells, "auto").unwrap_or(0);
        let outcome = raw_text(cells, "outcome");
        let guard = self.conn.lock().expect("db mutex poisoned");
        let local_space: Option<String> = guard
            .query_row(
                "SELECT space_path FROM workflow_edges WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(local_space) = &local_space {
            if local_space != &space_path {
                return Ok(ApplyWrite::Rejected(format!(
                    "the workflow edge already exists in `{local_space}` and the pulled record \
                     says `{space_path}` — a cross-Space collision on a globally unique id is \
                     refused rather than moved into another Space's graph"
                )));
            }
        }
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
               sort_order = excluded.sort_order, \
               auto = excluded.auto, \
               outcome = excluded.outcome, \
               session_mode = excluded.session_mode",
            params![
                id,
                space_path,
                source_kind,
                source_id,
                source_port,
                target_kind,
                target_id,
                sort_order,
                auto,
                outcome,
                session_mode,
            ],
        )?;
        Ok(ApplyWrite::Written {
            updated: local_space.is_some(),
        })
    }

    /// Re-sync a Space's stage mirrors after pulled workflow rows land, WITHOUT
    /// re-marking `stages` dirty.
    ///
    /// ⚠ THE `mark_dirty = false` ARM IS THE WHOLE POINT: a pull that wrote
    /// `workflow_edges`/`workflow_actions` has already been acknowledged into the
    /// dirty queue's cleared set, and re-marking the mirrored `stages` rows would
    /// push the SAME graph back out under the stage ids — a second device would
    /// receive its own pulled records echoed back. The mirrors are recomputed so the
    /// local `stages` columns match the pulled graph, and only the workflow rows
    /// themselves are left to the queue.
    pub fn resync_stage_mirrors_for_space(&self, space_path: &str) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let tx = guard.unchecked_transaction()?;
        let result = sync_stage_mirrors_for_replacement_on(&tx, space_path, false);
        match result {
            Ok(()) => {
                tx.commit()?;
                Ok(())
            }
            Err(error) => Err(DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(
                Box::new(error),
            ))),
        }
    }
}

/// Mark one locally-written `workflow_actions` row dirty, under the connection the
/// caller already holds (the mutex is not reentrant — a marker that took a second
/// lock would deadlock rather than double-write).
///
/// An over-bound id is NOT a local failure: the row SAVED and the queue gets no
/// marker for it (see [`syncable_workflow_action_record_id`]'s doc).
pub(super) fn mark_workflow_action_dirty_in(
    conn: &Connection,
    id: &str,
    space_path: &str,
) -> Result<(), BoardError> {
    if let Some(record) = syncable_workflow_action_record_id(id) {
        Db::mark_dirty_in(
            conn,
            &LeverMarker::in_space(&record, RecordKind::WorkflowAction, space_path),
        )?;
    }
    Ok(())
}

/// Mark one locally-written `workflow_edges` row dirty, under the caller's
/// connection.
pub(super) fn mark_workflow_edge_dirty_in(
    conn: &Connection,
    id: &str,
    space_path: &str,
) -> Result<(), BoardError> {
    if let Some(record) = syncable_workflow_edge_record_id(id) {
        Db::mark_dirty_in(
            conn,
            &LeverMarker::in_space(&record, RecordKind::WorkflowEdge, space_path),
        )?;
    }
    Ok(())
}

/// Mark one locally-DELETED `workflow_actions` row as a tombstone, under the
/// caller's connection. The row is GONE, so the engine pushes an ADR 0150 tombstone
/// under the row's own record id on the next cycle.
pub(super) fn mark_workflow_action_tombstone_in(
    conn: &Connection,
    id: &str,
    space_path: &str,
) -> Result<(), BoardError> {
    if let Some(record) = syncable_workflow_action_record_id(id) {
        Db::mark_tombstone_in(
            conn,
            &LeverMarker::in_space(&record, RecordKind::WorkflowAction, space_path),
        )?;
    }
    Ok(())
}

/// Mark one locally-DELETED `workflow_edges` row as a tombstone, under the
/// caller's connection.
pub(super) fn mark_workflow_edge_tombstone_in(
    conn: &Connection,
    id: &str,
    space_path: &str,
) -> Result<(), BoardError> {
    if let Some(record) = syncable_workflow_edge_record_id(id) {
        Db::mark_tombstone_in(
            conn,
            &LeverMarker::in_space(&record, RecordKind::WorkflowEdge, space_path),
        )?;
    }
    Ok(())
}
