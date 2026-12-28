//! Record-id and payload identity validation for corpus replacement.
//!
//! A sealed record is authenticated by its record id, but its payload must still
//! name the same row. Scope aliases are resolved through this database's sync
//! links: a portable key and its linked raw/canonical path are equivalent, while
//! two different Spaces are not.

use rusqlite::{params, Connection, OptionalExtension};

use crate::lever::ids;
use crate::lever::schema::RecordKind;
use crate::lever::sync::seal::SealError;

use super::lever_replace::{ReplaceConflict, ReplaceRecord};
use super::lever_scope::{cell_text, looks_like_local_path, stored_space_paths_match};

/// Validate the record-id/payload identity before Replace resolves or mutates a row.
pub(super) fn validate_replace_record_identity(
    conn: &Connection,
    record: &ReplaceRecord,
) -> Result<(), ReplaceConflict> {
    if matches!(
        record.kind,
        RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage
    ) {
        return Ok(());
    }
    validate_record_identity(
        conn,
        record.kind,
        &record.record_id,
        &record.cells,
        record.deleted,
    )
    .map_err(|_| invalid_identity(record.kind))
}

fn validate_record_identity(
    conn: &Connection,
    kind: RecordKind,
    record_id: &str,
    cells: &[(String, serde_json::Value)],
    deleted: bool,
) -> Result<(), SealError> {
    let parts =
        ids::split_record_id(record_id).map_err(|_| SealError::UnknownSchemaVersion(u8::MAX))?;
    if parts.kind != kind {
        return Err(SealError::UnknownSchemaVersion(u8::MAX));
    }
    let invalid = || SealError::UnknownSchemaVersion(u8::MAX);
    let mismatch = |column: &str, expected: &str| {
        cell_text(cells, column).is_some_and(|actual| actual != expected)
    };
    match kind {
        RecordKind::Task => {
            if parts.components.len() != 1
                || parts.subject.is_empty()
                || mismatch("id", &parts.components[0])
            {
                return Err(invalid());
            }
            validate_scope(conn, kind, &parts, cells)?;
        }
        RecordKind::Stage => {
            if parts.components.len() != 2
                || !parts.subject.is_empty()
                || mismatch("slug", &parts.components[1])
            {
                return Err(invalid());
            }
            validate_scope(conn, kind, &parts, cells)?;
        }
        RecordKind::SpaceConfig => {
            if parts.components.len() != 1 || !parts.subject.is_empty() {
                return Err(invalid());
            }
            validate_scope(conn, kind, &parts, cells)?;
        }
        RecordKind::TaskArtifact | RecordKind::RemoteTaskSession => {
            let expected = if kind == RecordKind::TaskArtifact {
                2
            } else {
                3
            };
            if parts.components.len() != expected || !parts.subject.is_empty() {
                return Err(invalid());
            }
            let columns: &[&str] = if kind == RecordKind::TaskArtifact {
                &["task_id", "key"]
            } else {
                &["task_id", "device_id", "session_id"]
            };
            for (column, expected) in columns.iter().zip(parts.components.iter()) {
                if mismatch(column, expected) {
                    return Err(invalid());
                }
            }
        }
        RecordKind::WorkflowAction | RecordKind::WorkflowEdge => {
            if parts.components.len() != 1
                || !parts.subject.is_empty()
                || mismatch("id", &parts.components[0])
            {
                return Err(invalid());
            }
        }
        _ => return Err(invalid()),
    }
    if deleted
        && cells
            .iter()
            .any(|(name, _)| name != "deleted" && name != "space_sync_key")
    {
        // A tombstone may carry portable identity metadata, but it must not carry a
        // different row's key cells.
        return Err(invalid());
    }
    Ok(())
}

fn validate_scope(
    conn: &Connection,
    kind: RecordKind,
    parts: &ids::RecordIdParts,
    cells: &[(String, serde_json::Value)],
) -> Result<(), SealError> {
    let invalid = || SealError::UnknownSchemaVersion(u8::MAX);
    let text = |name: &str| cell_text(cells, name);
    let id_scope = match kind {
        RecordKind::Task => Some(parts.subject.as_str()),
        RecordKind::Stage | RecordKind::SpaceConfig => parts.components.first().map(String::as_str),
        _ => None,
    };
    let Some(id_scope) = id_scope else {
        return Ok(());
    };
    if let Some(key) = text("space_sync_key") {
        if key != id_scope && !scopes_match(conn, key, id_scope) {
            return Err(invalid());
        }
        // A portable row may retain the sender's local `space_path`. The explicit
        // sync key is authoritative; the sender path is remapped during scope
        // resolution and is not a second local identity to compare.
        return Ok(());
    }
    if let Some(path) = text("space_path") {
        if path != id_scope && !scopes_match(conn, path, id_scope) {
            return Err(invalid());
        }
    }
    Ok(())
}

fn scopes_match(conn: &Connection, left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    let left_is_path = looks_like_local_path(left);
    let right_is_path = looks_like_local_path(right);
    if !left_is_path && !right_is_path {
        // Distinct portable keys remain distinct wire identities even if a legacy
        // database happens to link them to the same local folder.
        return false;
    }
    if left_is_path && right_is_path {
        return stored_space_paths_match(left, right);
    }
    let (key, path) = if left_is_path {
        (right, left)
    } else {
        (left, right)
    };
    let Some(key_path) = local_space_path_for_scope(conn, key) else {
        return false;
    };
    stored_space_paths_match(&key_path, path)
}

fn local_space_path_for_scope(conn: &Connection, scope: &str) -> Option<String> {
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

fn invalid_identity(kind: RecordKind) -> ReplaceConflict {
    let table = match kind {
        RecordKind::Task => "tasks",
        RecordKind::Stage => "stages",
        RecordKind::WorkflowAction => "workflow_actions",
        RecordKind::WorkflowEdge => "workflow_edges",
        RecordKind::TaskArtifact => "task_artifacts",
        RecordKind::RemoteTaskSession => "remote_task_sessions",
        RecordKind::SpaceConfig => "spaces",
        _ => "records",
    };
    ReplaceConflict::Invalid { table, count: 1 }
}
