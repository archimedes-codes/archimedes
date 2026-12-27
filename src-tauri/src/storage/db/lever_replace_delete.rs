//! The REPLACE transaction's DELETE guards: dependent-reference checks and the
//! guarded delete of one local row.
//!
//! WHY THIS IS A SEPARATE SUBJECT MODULE. `db/lever_replace.rs` owns the transaction
//! orchestration (cursor check, scope resolution, upsert dispatch, dirty/parked/cursor
//! reconciliation). This sibling owns the DELETE side: the dependent-reference guards
//! that refuse a delete which would orphan a non-synced row, and the guarded delete
//! itself. ADR 0113's subject split: the transaction decides WHAT happens, this file
//! decides HOW a delete is made safe.
//!
//! ⚠ **BEFORE DELETING ANY TASK/SPACE-SCOPED ROW, QUERY EVERY DEPENDENT REFERENCE
//! EXPLICITLY.** The non-synced dependents are:
//!
//! - `task_sessions.task_id`;
//! - `workflow_runs.space_path` / `task_id`;
//! - `workflow_loop_runs.space_path` / `action_id`;
//! - `workflow_loop_task_picks.loop_run_id` / `task_id`;
//! - `space_sync_links.space_path`;
//! - Stage-referencing `workflow_edges` (`target_kind = 'stage'` / `source_kind =
//!   'stage'`).
//!
//! A delete that would orphan any of these aborts the whole transaction with
//! `lever_replace_conflict` and leaves the corpus unchanged. Synced child rows
//! (`task_artifacts.task_id`, `remote_task_sessions.task_id`) are replaced/deleted in
//! dependency order with their parent — they are NOT non-synced dependents.
//!
//! ⚠ **NEVER DELETE `spaces` OR `space_sync_links`.** A SpaceConfig record updates
//! policy fields only; an absent config resets the policy fields. Links are preserved.
//!
//! ⚠ **THE CONNECTION MUTEX IS NOT REENTRANT.** Every function takes the
//! `&Transaction` the caller's guard already holds; none takes `self.conn`.

use rusqlite::{params, OptionalExtension, Transaction};

use crate::lever::ids;
use crate::lever::schema::RecordKind;

use super::lever_replace::{LocalRowToDelete, ReplaceConflict, ReplaceRecord};
use super::DbError;

/// Delete one local row, GUARDED by every dependent reference.
pub(super) fn delete_guarded(
    tx: &Transaction<'_>,
    kind: RecordKind,
    row: &LocalRowToDelete,
) -> Result<(), ReplaceConflict> {
    let d = ids::RECORD_ID_DELIMITER;
    match kind {
        RecordKind::Task => {
            // The task id is the SECOND identity part (space_path ␁ id).
            let task_id = row.identity.split(d).nth(1).unwrap_or("");
            // Every NON-SYNCED dependent that references this Task by id: a delete
            // that would orphan any of them aborts the whole transaction.
            guard_dependent(tx, "task_sessions", "task_id = ?1", &[task_id])?;
            guard_dependent(tx, "workflow_runs", "task_id = ?1", &[task_id])?;
            guard_dependent(
                tx,
                "workflow_runs",
                "space_path = ?1",
                &[row.space_path.as_str()],
            )?;
            guard_dependent(tx, "workflow_loop_task_picks", "task_id = ?1", &[task_id])?;
            // The synced children are deleted in dependency order with the parent.
            tx.execute(
                "DELETE FROM remote_task_sessions WHERE task_id = ?1",
                params![task_id],
            )?;
            tx.execute(
                "DELETE FROM task_artifacts WHERE task_id = ?1",
                params![task_id],
            )?;
            // A loop run in this Space is a non-synced dependent even when its
            // action_id does not name this Task directly.
            guard_dependent(
                tx,
                "workflow_loop_runs",
                "space_path = ?1",
                &[row.space_path.as_str()],
            )?;
        }
        RecordKind::Stage => {
            // A Stage delete would orphan the cards' `stage_slug` column reference.
            let space_path = row.identity.split(d).next().unwrap_or("");
            let slug = row.identity.split(d).nth(1).unwrap_or("");
            let cards: i64 = tx.query_row(
                "SELECT COUNT(*) FROM tasks WHERE space_path = ?1 AND stage_slug = ?2",
                params![space_path, slug],
                |row| row.get(0),
            )?;
            if cards > 0 {
                return Err(ReplaceConflict::Dependent {
                    table: "tasks",
                    count: cards,
                });
            }
            // Stage-referencing workflow edges: an edge whose source or target is this
            // Stage would be orphaned. Synced edges are replaced in their own pass, but
            // an edge that is remotely PRESENT and still references this Stage is a real
            // conflict.
            let edges: i64 = tx.query_row(
                "SELECT COUNT(*) FROM workflow_edges WHERE space_path = ?1 AND \
                 ((source_kind = 'stage' AND source_id = ?2) OR \
                  (target_kind = 'stage' AND target_id = ?2))",
                params![space_path, slug],
                |row| row.get(0),
            )?;
            if edges > 0 {
                return Err(ReplaceConflict::Dependent {
                    table: "workflow_edges",
                    count: edges,
                });
            }
            // Workflow runs and loop runs also retain the Space scope; a Stage delete
            // must not leave either non-synced table pointing at a vanished Space stage.
            guard_dependent(tx, "workflow_runs", "space_path = ?1", &[space_path])?;
            guard_dependent(tx, "workflow_loop_runs", "space_path = ?1", &[space_path])?;
        }
        RecordKind::SpaceConfig => {
            // `spaces` rows are NEVER deleted by Replace — a SpaceConfig record updates
            // policy fields only. An absent config resets the policy fields instead.
            // `space_sync_links.space_path` references the Space, but Replace never
            // deletes a `spaces` row and never deletes a link, so no guard fires here.
            tx.execute(
                "UPDATE spaces SET board_strict = 0, auto_max_steps = NULL, \
                 auto_ceiling_usd = NULL WHERE path = ?1",
                params![row.identity],
            )?;
            return Ok(());
        }
        RecordKind::WorkflowAction => {
            let action_id = row.identity.as_str();
            guard_dependent(tx, "workflow_loop_runs", "action_id = ?1", &[action_id])?;
            guard_dependent(
                tx,
                "workflow_loop_runs",
                "space_path = ?1",
                &[row.space_path.as_str()],
            )?;
        }
        RecordKind::WorkflowEdge | RecordKind::TaskArtifact | RecordKind::RemoteTaskSession => {
            // No non-synced dependents: the stage mirrors are recomputed after the
            // graph replacement; the synced children are deleted with their parent.
        }
        _ => {}
    }
    let sql = format!("DELETE FROM {} WHERE {}", row.table, row.where_sql);
    let bound: Vec<&dyn rusqlite::ToSql> = row
        .values
        .iter()
        .map(|value| value as &dyn rusqlite::ToSql)
        .collect();
    tx.execute(&sql, bound.as_slice())?;
    Ok(())
}

/// Query one dependent reference explicitly. A non-zero count aborts with
/// `lever_replace_conflict`.
fn guard_dependent(
    tx: &Transaction<'_>,
    table: &'static str,
    where_sql: &str,
    values: &[&str],
) -> Result<(), ReplaceConflict> {
    let sql = format!("SELECT COUNT(*) FROM {table} WHERE {where_sql}");
    let bound: Vec<&dyn rusqlite::ToSql> = values
        .iter()
        .map(|value| value as &dyn rusqlite::ToSql)
        .collect();
    let count: i64 = tx.query_row(&sql, bound.as_slice(), |row| row.get(0))?;
    if count > 0 {
        return Err(ReplaceConflict::Dependent { table, count });
    }
    Ok(())
}

/// Delete the local row a remote TOMBSTONE names, through the same dependent guards.
/// Returns `true` when a row was actually deleted.
pub(super) fn delete_tombstoned(
    tx: &Transaction<'_>,
    record: &ReplaceRecord,
) -> Result<bool, ReplaceConflict> {
    let parts = match ids::split_record_id(&record.record_id) {
        Ok(parts) => parts,
        Err(_) => return Ok(false),
    };
    // Resolve the record id's scope to the local path (the same grammar the upsert
    // path uses).
    let scope = match record.kind {
        RecordKind::Task => Some(parts.subject.clone()),
        RecordKind::Stage | RecordKind::SpaceConfig => parts.components.first().cloned(),
        _ => None,
    };
    let local_path = match scope {
        Some(scope) => {
            let linked: Option<String> = tx
                .query_row(
                    "SELECT space_path FROM space_sync_links WHERE sync_key = ?1",
                    params![scope],
                    |row| row.get(0),
                )
                .optional()?;
            match linked {
                Some(path) => path,
                None if looks_like_local_path(&scope) => scope,
                // Unresolved — the pre-flight already refused the operation.
                None => return Ok(false),
            }
        }
        None => String::new(),
    };
    // Build the local identity key the tombstone's record id names.
    let identity = match tombstone_identity(record.kind, &parts, &local_path) {
        Ok(identity) => identity,
        Err(_) => return Ok(false),
    };
    let (where_sql, values) = match delete_predicate(record.kind, &identity) {
        Ok(predicate) => predicate,
        Err(_) => return Ok(false),
    };
    let table = match record.kind {
        RecordKind::Task => "tasks",
        RecordKind::Stage => "stages",
        RecordKind::WorkflowAction => "workflow_actions",
        RecordKind::WorkflowEdge => "workflow_edges",
        RecordKind::TaskArtifact => "task_artifacts",
        RecordKind::RemoteTaskSession => "remote_task_sessions",
        RecordKind::SpaceConfig => {
            // A SpaceConfig tombstone resets the policy fields — it never deletes a
            // `spaces` row.
            if !local_path.is_empty() {
                tx.execute(
                    "UPDATE spaces SET board_strict = 0, auto_max_steps = NULL, \
                     auto_ceiling_usd = NULL WHERE path = ?1",
                    params![local_path],
                )?;
                return Ok(true);
            }
            return Ok(false);
        }
        _ => return Ok(false),
    };
    // The row must exist for the delete to land; a tombstone for an already-gone row
    // is a no-op, not an error.
    let exists: Option<i64> = {
        let sql = format!("SELECT 1 FROM {table} WHERE {where_sql}");
        let bound: Vec<&dyn rusqlite::ToSql> = values
            .iter()
            .map(|value| value as &dyn rusqlite::ToSql)
            .collect();
        tx.query_row(&sql, bound.as_slice(), |row| row.get(0))
            .optional()?
    };
    if exists.is_none() {
        return Ok(false);
    }
    // Capture the row's Space BEFORE the delete (unscoped kinds carry no path in
    // their record id).
    let space_path = if !local_path.is_empty() {
        local_path.clone()
    } else {
        match record.kind {
            RecordKind::WorkflowAction | RecordKind::WorkflowEdge => {
                let sql = format!("SELECT space_path FROM {table} WHERE {where_sql}");
                let bound: Vec<&dyn rusqlite::ToSql> = values
                    .iter()
                    .map(|value| value as &dyn rusqlite::ToSql)
                    .collect();
                tx.query_row(&sql, bound.as_slice(), |row| row.get(0))
                    .optional()?
                    .unwrap_or_default()
            }
            RecordKind::TaskArtifact | RecordKind::RemoteTaskSession => {
                let task_id = values.first().cloned().unwrap_or_default();
                tx.query_row(
                    "SELECT space_path FROM tasks WHERE id = ?1",
                    params![task_id],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or_default()
            }
            _ => String::new(),
        }
    };
    let row = LocalRowToDelete {
        identity,
        space_path,
        table,
        where_sql,
        values,
    };
    delete_guarded(tx, record.kind, &row)?;
    Ok(true)
}

/// Build the local identity key a tombstone's record id names.
fn tombstone_identity(
    kind: RecordKind,
    parts: &ids::RecordIdParts,
    local_path: &str,
) -> Result<String, ReplaceConflict> {
    let d = ids::RECORD_ID_DELIMITER;
    let err = || {
        ReplaceConflict::Storage(DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(
            Box::new(std::io::Error::other(
                "a tombstone record id does not name a local row".to_string(),
            )),
        )))
    };
    match kind {
        RecordKind::Task => {
            let id = parts.components.first().ok_or_else(err)?;
            Ok(format!("{}{d}{}", local_path, id))
        }
        RecordKind::Stage => {
            let slug = parts.components.get(1).ok_or_else(err)?;
            Ok(format!("{}{d}{}", local_path, slug))
        }
        RecordKind::WorkflowAction | RecordKind::WorkflowEdge => {
            let id = parts.components.first().ok_or_else(err)?;
            Ok(id.clone())
        }
        RecordKind::TaskArtifact => {
            let task_id = parts.components.first().ok_or_else(err)?;
            let key = parts.components.get(1).ok_or_else(err)?;
            Ok(format!("{}{d}{}", task_id, key))
        }
        RecordKind::RemoteTaskSession => {
            let task_id = parts.components.first().ok_or_else(err)?;
            let device_id = parts.components.get(1).ok_or_else(err)?;
            let session_id = parts.components.get(2).ok_or_else(err)?;
            Ok(format!("{}{d}{}{d}{}", task_id, device_id, session_id))
        }
        _ => Err(err()),
    }
}

/// The DELETE predicate for one local row, from its identity key.
pub(super) fn delete_predicate(
    kind: RecordKind,
    identity: &str,
) -> Result<(String, Vec<String>), ReplaceConflict> {
    let d = ids::RECORD_ID_DELIMITER;
    let parts: Vec<&str> = identity.split(d).collect();
    let named = |index: usize| -> Result<String, ReplaceConflict> {
        parts.get(index).map(|p| p.to_string()).ok_or_else(|| {
            ReplaceConflict::Storage(DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(
                Box::new(std::io::Error::other(
                    "a local row identity is missing a key part".to_string(),
                )),
            )))
        })
    };
    let (where_sql, values) = match kind {
        RecordKind::SpaceConfig => ("path = ?1".to_string(), vec![named(0)?]),
        RecordKind::Stage => (
            "space_path = ?1 AND slug = ?2".to_string(),
            vec![named(0)?, named(1)?],
        ),
        RecordKind::WorkflowAction | RecordKind::WorkflowEdge => {
            ("id = ?1".to_string(), vec![named(0)?])
        }
        // The Task identity is `space_path ␁ id` — the id is the SECOND part.
        RecordKind::Task => ("id = ?1".to_string(), vec![named(1)?]),
        RecordKind::TaskArtifact => (
            "task_id = ?1 AND key = ?2".to_string(),
            vec![named(0)?, named(1)?],
        ),
        RecordKind::RemoteTaskSession => (
            "task_id = ?1 AND device_id = ?2 AND session_id = ?3".to_string(),
            vec![named(0)?, named(1)?, named(2)?],
        ),
        _ => {
            return Err(ReplaceConflict::Storage(DbError::Sqlite(
                rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(
                    "unsupported kind for a replacement delete".to_string(),
                ))),
            )))
        }
    };
    Ok((where_sql, values))
}

/// Whether a scope string looks like a legacy local path (absolute or Windows).
fn looks_like_local_path(scope: &str) -> bool {
    scope.starts_with('/') || scope.starts_with("\\\\") || scope.contains(":\\") || scope == "C:"
}
