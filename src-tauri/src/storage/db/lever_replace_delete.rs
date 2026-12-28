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

use std::collections::HashSet;

use rusqlite::{params, OptionalExtension, Transaction};

use crate::lever::ids;
use crate::lever::schema::RecordKind;

use super::lever_replace::{LocalRowToDelete, ReplaceConflict, ReplaceRecord};
use super::lever_scope::{identity_of, stored_space_paths_match, ScopeResolution};
use super::DbError;

/// Delete one local row, GUARDED by every dependent reference.
pub(super) fn delete_guarded(
    tx: &Transaction<'_>,
    kind: RecordKind,
    row: &LocalRowToDelete,
    deleting: &HashSet<(RecordKind, String)>,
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
            guard_dependent_space(tx, "workflow_runs", row.space_path.as_str(), "", &[])?;
            guard_dependent(tx, "workflow_loop_task_picks", "task_id = ?1", &[task_id])?;
            guard_dependent_space(
                tx,
                "task_assistant_sessions",
                row.space_path.as_str(),
                "",
                &[],
            )?;
            guard_dependent_space(tx, "scratchpad_sessions", row.space_path.as_str(), "", &[])?;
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
            guard_dependent_space(tx, "workflow_loop_runs", row.space_path.as_str(), "", &[])?;
        }
        RecordKind::Stage => {
            // A Stage delete would orphan the cards' `stage_slug` column reference.
            let space_path = row.identity.split(d).next().unwrap_or("");
            let slug = row.identity.split(d).nth(1).unwrap_or("");
            let cards: i64 = {
                let mut stmt =
                    tx.prepare("SELECT space_path, id FROM tasks WHERE stage_slug = ?1")?;
                let cards = stmt
                    .query_map([slug], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                cards
                    .into_iter()
                    .filter(|(stored, id)| {
                        stored_space_paths_match(stored, space_path)
                            && !deleting.contains(&(RecordKind::Task, format!("{stored}{d}{id}")))
                    })
                    .count() as i64
            };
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
            let edges: i64 = {
                let mut stmt = tx.prepare(
                    "SELECT space_path, id FROM workflow_edges WHERE \
                     ((source_kind = 'stage' AND source_id = ?1) OR \
                      (target_kind = 'stage' AND target_id = ?1))",
                )?;
                let edges = stmt
                    .query_map([slug], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                edges
                    .into_iter()
                    .filter(|(stored, id)| {
                        stored_space_paths_match(stored, space_path)
                            && !deleting.contains(&(RecordKind::WorkflowEdge, id.clone()))
                    })
                    .count() as i64
            };
            if edges > 0 {
                return Err(ReplaceConflict::Dependent {
                    table: "workflow_edges",
                    count: edges,
                });
            }
            // Legacy Stage transitions are dependents too. Use the same lenient parser
            // as normal Stage deletion so malformed legacy cells remain unconfigured.
            let referrers: Vec<String> = {
                let mut stmt = tx.prepare(
                    "SELECT space_path, slug, next_slugs FROM stages \
                     WHERE slug != ?1 AND next_slugs IS NOT NULL",
                )?;
                let rows = stmt
                    .query_map(params![slug], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, Option<String>>(2)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                rows.into_iter()
                    .filter(|(stored, source, raw)| {
                        stored_space_paths_match(stored, space_path)
                            && !deleting
                                .contains(&(RecordKind::Stage, format!("{stored}{d}{source}")))
                            && super::stages::lenient_next_slugs(raw.clone())
                                .is_some_and(|next| next.iter().any(|next_slug| next_slug == slug))
                    })
                    .map(|(_, source, _)| source)
                    .collect()
            };
            if !referrers.is_empty() {
                return Err(ReplaceConflict::Dependent {
                    table: "stages",
                    count: referrers.len() as i64,
                });
            }
            // Workflow runs and loop runs also retain the Space scope; a Stage delete
            // must not leave either non-synced table pointing at a vanished Space stage.
            guard_dependent_space(tx, "workflow_runs", space_path, "", &[])?;
            guard_dependent_space(tx, "workflow_loop_runs", space_path, "", &[])?;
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
            let edges: i64 = {
                let mut stmt = tx.prepare(
                    "SELECT id FROM workflow_edges WHERE \
                     ((source_kind = 'action' AND source_id = ?1) OR \
                      (target_kind = 'action' AND target_id = ?1))",
                )?;
                let ids = stmt
                    .query_map([action_id], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                ids.into_iter()
                    .filter(|id| !deleting.contains(&(RecordKind::WorkflowEdge, id.clone())))
                    .count() as i64
            };
            if edges > 0 {
                return Err(ReplaceConflict::Dependent {
                    table: "workflow_edges",
                    count: edges,
                });
            }
            guard_dependent_space(tx, "workflow_loop_runs", row.space_path.as_str(), "", &[])?;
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

/// Count Space-scoped dependents without assuming two path spellings are the same
/// stored key. The actual DELETE predicate remains exact; only this guard is aware of
/// legacy raw and canonical spellings.
fn guard_dependent_space(
    tx: &Transaction<'_>,
    table: &'static str,
    space_path: &str,
    extra_sql: &str,
    values: &[&str],
) -> Result<(), ReplaceConflict> {
    let sql = if extra_sql.is_empty() {
        format!("SELECT space_path FROM {table}")
    } else {
        format!("SELECT space_path FROM {table} WHERE {extra_sql}")
    };
    let bound: Vec<&dyn rusqlite::ToSql> = values
        .iter()
        .map(|value| value as &dyn rusqlite::ToSql)
        .collect();
    let paths: Vec<String> = {
        let mut stmt = tx.prepare(&sql)?;
        let rows = stmt
            .query_map(bound.as_slice(), |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        rows
    };
    let count = paths
        .into_iter()
        .filter(|stored| stored_space_paths_match(stored, space_path))
        .count() as i64;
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
    resolution: &ScopeResolution,
    deleting: &HashSet<(RecordKind, String)>,
) -> Result<bool, ReplaceConflict> {
    let parts = match ids::split_record_id(&record.record_id) {
        Ok(parts) => parts,
        Err(_) => {
            return Err(ReplaceConflict::Storage(DbError::Sqlite(
                rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(
                    "a tombstone record id is malformed",
                ))),
            )))
        }
    };
    if parts.kind != record.kind {
        return Err(ReplaceConflict::Storage(DbError::Sqlite(
            rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(
                "a tombstone record id does not match its declared kind",
            ))),
        )));
    }
    let (local_path, identity) = match resolution {
        ScopeResolution::InScope { path, cells } => {
            let identity = identity_of(record.kind, cells)
                .or_else(|| tombstone_identity(record.kind, &parts, path).ok());
            match identity {
                Some(identity) => (path.clone(), identity),
                None => {
                    return Err(ReplaceConflict::Storage(DbError::Sqlite(
                        rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(
                            "a tombstone record id does not name a local row",
                        ))),
                    )))
                }
            }
        }
        ScopeResolution::MachineLocal => return Ok(false),
        ScopeResolution::Unresolved | ScopeResolution::LegacySkipped => return Ok(false),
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
    delete_guarded(tx, record.kind, &row, deleting)?;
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
