//! Dirty/parked marker identity reconciliation for corpus replacement.
//!
//! Storage predicates use a bare identity key; queue markers store full ADR 0147
//! record ids. This sibling derives every local and portable spelling for one row,
//! including aliases introduced by raw/canonical paths and sync links.

use rusqlite::{params, Connection, OptionalExtension};

use crate::lever::ids;
use crate::lever::schema::RecordKind;

use super::lever_scope::{
    cell_text, identity_of, looks_like_local_path, record_id_scope, stored_space_paths_match,
};

/// Convert a bare storage identity into the full ADR 0147 record id stored by the
/// dirty/parked writers.
pub(super) fn local_record_id_for_identity(kind: RecordKind, identity: &str) -> Option<String> {
    let d = ids::RECORD_ID_DELIMITER;
    let parts: Vec<&str> = identity.split(d).collect();
    match kind {
        RecordKind::Task if parts.len() == 2 => ids::record_id(kind, &[parts[0], parts[1]]).ok(),
        RecordKind::Stage if parts.len() == 2 => {
            ids::record_id(kind, &["", parts[0], parts[1]]).ok()
        }
        RecordKind::SpaceConfig if parts.len() == 1 => ids::record_id(kind, &["", parts[0]]).ok(),
        RecordKind::WorkflowAction | RecordKind::WorkflowEdge if parts.len() == 1 => {
            ids::record_id(kind, &["", parts[0]]).ok()
        }
        RecordKind::TaskArtifact if parts.len() == 2 => {
            ids::record_id(kind, &["", parts[0], parts[1]]).ok()
        }
        RecordKind::RemoteTaskSession if parts.len() == 3 => {
            ids::record_id(kind, &["", parts[0], parts[1], parts[2]]).ok()
        }
        _ => None,
    }
}

/// Full local and portable spellings for a local row that is about to be deleted.
pub(super) fn identity_marker_spellings(
    conn: &Connection,
    kind: RecordKind,
    identity: &str,
    space_path: &str,
) -> Vec<String> {
    let Some(local_id) = local_record_id_for_identity(kind, identity) else {
        return Vec::new();
    };
    let mut spellings = vec![local_id.clone()];
    for sync_key in sync_keys_for_space(conn, space_path) {
        if let Some(portable_id) = portable_id_from_local_id(kind, &local_id, &sync_key) {
            spellings.push(portable_id);
        }
    }
    spellings
}

/// Every spelling a dirty/parked marker may carry for one resolved remote record.
pub(super) fn marker_spellings(
    conn: &Connection,
    kind: RecordKind,
    record_id: &str,
    cells: &[(String, serde_json::Value)],
    scope: Option<&str>,
) -> Vec<String> {
    let mut spellings = vec![record_id.to_string()];
    let identity = identity_of(kind, cells)
        .or_else(|| identity_from_record_id(conn, kind, record_id, cells, scope));
    if let Some(identity) = identity {
        if let Some(local_id) = local_record_id_for_identity(kind, &identity) {
            spellings.push(local_id.clone());
            let space_path = match kind {
                RecordKind::Task | RecordKind::Stage => identity
                    .split_once(ids::RECORD_ID_DELIMITER)
                    .map(|(path, _)| path),
                _ => None,
            };
            if let Some(space_path) = space_path {
                for sync_key in sync_keys_for_space(conn, space_path) {
                    if let Some(portable_id) = portable_id_from_local_id(kind, &local_id, &sync_key)
                    {
                        spellings.push(portable_id);
                    }
                }
            }
        }
    }
    if let Some(sync_key) = portable_scope(conn, kind, record_id, cells, scope) {
        if let Some(portable_id) = portable_record_id(kind, &sync_key, cells, record_id) {
            spellings.push(portable_id);
        }
    }
    spellings
}

fn identity_from_record_id(
    conn: &Connection,
    kind: RecordKind,
    record_id: &str,
    cells: &[(String, serde_json::Value)],
    scope: Option<&str>,
) -> Option<String> {
    let parts = ids::split_record_id(record_id).ok()?;
    let d = ids::RECORD_ID_DELIMITER.to_string();
    let path = scope.map(str::to_string).or_else(|| {
        record_id_scope(kind, record_id).and_then(|scope| local_path_for_scope(conn, &scope))
    });
    match kind {
        RecordKind::Task => {
            let id = cell_text(cells, "id")
                .map(str::to_string)
                .or_else(|| parts.components.first().cloned())?;
            Some(format!("{}{d}{id}", path?))
        }
        RecordKind::Stage => {
            let slug = cell_text(cells, "slug")
                .map(str::to_string)
                .or_else(|| parts.components.get(1).cloned())?;
            Some(format!("{}{d}{slug}", path?))
        }
        RecordKind::SpaceConfig => path,
        RecordKind::WorkflowAction | RecordKind::WorkflowEdge => parts.components.first().cloned(),
        RecordKind::TaskArtifact => {
            let task_id = cell_text(cells, "task_id")
                .map(str::to_string)
                .or_else(|| parts.components.first().cloned())?;
            let key = cell_text(cells, "key")
                .map(str::to_string)
                .or_else(|| parts.components.get(1).cloned())?;
            Some(format!("{task_id}{d}{key}"))
        }
        RecordKind::RemoteTaskSession => {
            let task_id = cell_text(cells, "task_id")
                .map(str::to_string)
                .or_else(|| parts.components.first().cloned())?;
            let device_id = cell_text(cells, "device_id")
                .map(str::to_string)
                .or_else(|| parts.components.get(1).cloned())?;
            let session_id = cell_text(cells, "session_id")
                .map(str::to_string)
                .or_else(|| parts.components.get(2).cloned())?;
            Some(format!("{task_id}{d}{device_id}{d}{session_id}"))
        }
        _ => None,
    }
}

fn local_path_for_scope(conn: &Connection, scope: &str) -> Option<String> {
    if looks_like_local_path(scope) {
        return Some(scope.to_string());
    }
    conn.query_row(
        "SELECT space_path FROM space_sync_links WHERE sync_key = ?1",
        params![scope],
        |row| row.get(0),
    )
    .optional()
    .ok()
    .flatten()
}

fn sync_keys_for_space(conn: &Connection, space_path: &str) -> Vec<String> {
    let exact: Option<String> = conn
        .query_row(
            "SELECT sync_key FROM space_sync_links WHERE space_path = ?1",
            params![space_path],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    if let Some(exact) = exact {
        return vec![exact];
    }
    let canonical = super::seams::space_key(space_path);
    if let Some(canonical) = canonical
        .as_deref()
        .filter(|candidate| *candidate != space_path)
    {
        let linked: Option<String> = conn
            .query_row(
                "SELECT sync_key FROM space_sync_links WHERE space_path = ?1",
                params![canonical],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten();
        if let Some(linked) = linked {
            return vec![linked];
        }
    }
    let Ok(mut stmt) = conn.prepare("SELECT space_path, sync_key FROM space_sync_links") else {
        return Vec::new();
    };
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .ok()
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>().ok());
    drop(stmt);
    let Some(rows) = rows else {
        return Vec::new();
    };
    let mut matches: Vec<String> = rows
        .into_iter()
        .filter(|(stored, _)| stored_space_paths_match(stored, space_path))
        .map(|(_, key)| key)
        .collect();
    matches.sort();
    matches.dedup();
    if matches.len() <= 1 {
        matches
    } else {
        Vec::new()
    }
}

fn sync_key_for_space(conn: &Connection, space_path: &str) -> Option<String> {
    sync_keys_for_space(conn, space_path).into_iter().next()
}

fn portable_scope(
    conn: &Connection,
    kind: RecordKind,
    record_id: &str,
    cells: &[(String, serde_json::Value)],
    scope: Option<&str>,
) -> Option<String> {
    if let Some(key) = cell_text(cells, "space_sync_key") {
        return Some(key.to_string());
    }
    if let Some(scope) = scope {
        return if looks_like_local_path(scope) {
            sync_key_for_space(conn, scope)
        } else {
            Some(scope.to_string())
        };
    }
    if let Some(scope) = record_id_scope(kind, record_id) {
        return if looks_like_local_path(&scope) {
            sync_key_for_space(conn, &scope)
        } else {
            Some(scope)
        };
    }
    if matches!(
        kind,
        RecordKind::TaskArtifact | RecordKind::RemoteTaskSession
    ) {
        let task_id = cell_text(cells, "task_id")?;
        let space_path: String = conn
            .query_row(
                "SELECT space_path FROM tasks WHERE id = ?1",
                params![task_id],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten()?;
        return sync_key_for_space(conn, &space_path);
    }
    None
}

fn portable_id_from_local_id(kind: RecordKind, local_id: &str, sync_key: &str) -> Option<String> {
    let parts = ids::split_record_id(local_id).ok()?;
    match kind {
        RecordKind::Task => {
            let id = parts.components.first()?;
            ids::record_id(kind, &[sync_key, id]).ok()
        }
        RecordKind::Stage => {
            let slug = parts.components.get(1)?;
            ids::record_id(kind, &["", sync_key, slug]).ok()
        }
        RecordKind::SpaceConfig => ids::record_id(kind, &["", sync_key]).ok(),
        _ => Some(local_id.to_string()),
    }
}

fn portable_record_id(
    kind: RecordKind,
    scope: &str,
    cells: &[(String, serde_json::Value)],
    record_id: &str,
) -> Option<String> {
    let parts = ids::split_record_id(record_id).ok()?;
    match kind {
        RecordKind::Task => {
            let id =
                cell_text(cells, "id").or_else(|| parts.components.first().map(String::as_str))?;
            ids::record_id(kind, &[scope, id]).ok()
        }
        RecordKind::Stage => {
            let slug =
                cell_text(cells, "slug").or_else(|| parts.components.get(1).map(String::as_str))?;
            ids::record_id(kind, &["", scope, slug]).ok()
        }
        RecordKind::SpaceConfig => ids::record_id(kind, &["", scope]).ok(),
        RecordKind::WorkflowAction | RecordKind::WorkflowEdge => {
            let id =
                cell_text(cells, "id").or_else(|| parts.components.first().map(String::as_str))?;
            ids::record_id(kind, &["", id]).ok()
        }
        RecordKind::TaskArtifact => {
            let task_id = cell_text(cells, "task_id")
                .or_else(|| parts.components.first().map(String::as_str))?;
            let key =
                cell_text(cells, "key").or_else(|| parts.components.get(1).map(String::as_str))?;
            ids::record_id(kind, &["", task_id, key]).ok()
        }
        RecordKind::RemoteTaskSession => {
            let task_id = cell_text(cells, "task_id")
                .or_else(|| parts.components.first().map(String::as_str))?;
            let device_id = cell_text(cells, "device_id")
                .or_else(|| parts.components.get(1).map(String::as_str))?;
            let session_id = cell_text(cells, "session_id")
                .or_else(|| parts.components.get(2).map(String::as_str))?;
            ids::record_id(kind, &["", task_id, device_id, session_id]).ok()
        }
        _ => None,
    }
}
