//! Shared Lever scope and identity conversion used by Replace and snapshot staging.
//!
//! Storage predicates use a bare identity key (the row's key columns joined with the
//! record-id delimiter). Dirty and parked markers store the full ADR 0147 record id.
//! Keep those representations explicit: a full record id cannot be used for the
//! storage predicates, and a bare identity cannot be used for queue reconciliation.

use rusqlite::{params, Connection, OptionalExtension};

use crate::lever::ids;
use crate::lever::schema::RecordKind;

/// One cell of text, by column name.
pub(super) fn cell_text<'c>(
    cells: &'c [(String, serde_json::Value)],
    name: &str,
) -> Option<&'c str> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_str())
}

/// Whether a scope string looks like a legacy local path (absolute or Windows).
pub(super) fn looks_like_local_path(scope: &str) -> bool {
    scope.starts_with('/') || scope.starts_with("\\\\") || scope.contains(":\\") || scope == "C:"
}

/// The record-id scope for a kind: `Task`'s subject, `Stage`/`SpaceConfig`'s first
/// component. Every other kind has no scope in its record id.
pub(super) fn record_id_scope(kind: RecordKind, record_id: &str) -> Option<String> {
    let parts = ids::split_record_id(record_id).ok()?;
    match kind {
        RecordKind::Task => Some(parts.subject),
        RecordKind::Stage | RecordKind::SpaceConfig => parts.components.first().cloned(),
        _ => None,
    }
}

/// How one record's portable Space scope resolves against the local links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ScopeResolution {
    InScope {
        path: String,
        cells: Vec<(String, serde_json::Value)>,
    },
    MachineLocal,
    Unresolved,
    LegacySkipped,
}

/// Resolve one remote record's Space scope against the local links.
///
/// `snapshot_parent_scope` is the local Space resolved from a live parent Task in
/// THIS snapshot. It takes precedence over a local parent row: a parent that is
/// about to be replaced must not leave a child scoped to a stale path. With no
/// incoming parent, the existing local-parent behavior is retained so children of
/// machine-local parents remain preserved.
///
/// Live child records use their parent Task's Space. Tombstones can have no row
/// cells, so their parent id and scope come from the record id and the resolved
/// scope. An explicit portable key is authoritative: an unresolved key is never
/// silently treated as a machine-local row.
pub(super) fn resolve_scope(
    conn: &Connection,
    kind: RecordKind,
    record_id: &str,
    cells: &[(String, serde_json::Value)],
    deleted: bool,
    snapshot_parent_scope: Option<&str>,
) -> Result<ScopeResolution, rusqlite::Error> {
    let resolution =
        resolve_scope_inner(conn, kind, record_id, cells, deleted, snapshot_parent_scope)?;
    normalize_stored_space(conn, kind, record_id, resolution)
}

fn resolve_scope_inner(
    conn: &Connection,
    kind: RecordKind,
    record_id: &str,
    cells: &[(String, serde_json::Value)],
    deleted: bool,
    snapshot_parent_scope: Option<&str>,
) -> Result<ScopeResolution, rusqlite::Error> {
    if matches!(
        kind,
        RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage
    ) {
        return Ok(ScopeResolution::LegacySkipped);
    }

    if matches!(
        kind,
        RecordKind::TaskArtifact | RecordKind::RemoteTaskSession
    ) {
        let task_id = cell_text(cells, "task_id").map(str::to_string).or_else(|| {
            ids::split_record_id(record_id)
                .ok()
                .and_then(|parts| parts.components.first().cloned())
        });
        let Some(task_id) = task_id else {
            return Ok(if deleted {
                ScopeResolution::MachineLocal
            } else {
                ScopeResolution::Unresolved
            });
        };
        let local_parent_path: Option<String> = conn
            .query_row(
                "SELECT space_path FROM tasks WHERE id = ?1",
                params![task_id],
                |row| row.get(0),
            )
            .optional()?;
        let parent_path = snapshot_parent_scope
            .map(str::to_string)
            .or(local_parent_path);
        let Some(space_path) = parent_path else {
            // A stale tombstone for an orphaned child is a no-op. A live child with
            // no parent is inconsistent and must not be written into the corpus.
            return Ok(if deleted {
                ScopeResolution::MachineLocal
            } else {
                ScopeResolution::Unresolved
            });
        };
        if let Some(key) = cell_text(cells, "space_sync_key") {
            let linked: Option<String> = conn
                .query_row(
                    "SELECT space_path FROM space_sync_links WHERE sync_key = ?1",
                    params![key],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(linked_path) = linked else {
                return Ok(ScopeResolution::Unresolved);
            };
            if !super::seams::space_paths_match(&linked_path, &space_path) {
                return Ok(ScopeResolution::Unresolved);
            }
        }
        return if let Some(local_path) = linked_space_path(conn, &space_path)? {
            let mut remapped = cells.to_vec();
            remap_space_path(&mut remapped, &local_path);
            remapped.retain(|(name, _)| name != "space_sync_key");
            Ok(ScopeResolution::InScope {
                path: local_path,
                cells: remapped,
            })
        } else {
            Ok(ScopeResolution::MachineLocal)
        };
    }

    let payload_key = cell_text(cells, "space_sync_key");
    let parsed = ids::split_record_id(record_id);
    if parsed.is_err() || parsed.as_ref().is_ok_and(|parts| parts.kind != kind) {
        return Ok(ScopeResolution::Unresolved);
    }
    let id_scope = record_id_scope(kind, record_id);
    let sync_key = payload_key.map(str::to_string).or(id_scope);
    if let Some(sync_key) = sync_key {
        return resolve_portable_scope(conn, &sync_key, payload_key.is_some(), cells);
    }

    let raw_path = cell_text(cells, "space_path").map(str::to_string);
    match raw_path {
        Some(path) => {
            if let Some(local_path) = linked_space_path(conn, &path)? {
                let mut remapped = cells.to_vec();
                remap_space_path(&mut remapped, &local_path);
                Ok(ScopeResolution::InScope {
                    path: local_path,
                    cells: remapped,
                })
            } else {
                Ok(ScopeResolution::MachineLocal)
            }
        }
        None if deleted => {
            // Workflow tombstones have no scope in their id. Find the row before
            // deleting it; an already-absent row is simply a no-op.
            let table = match kind {
                RecordKind::WorkflowAction => "workflow_actions",
                RecordKind::WorkflowEdge => "workflow_edges",
                _ => return Ok(ScopeResolution::MachineLocal),
            };
            let id = ids::split_record_id(record_id)
                .ok()
                .and_then(|parts| parts.components.first().cloned());
            let Some(id) = id else {
                return Ok(ScopeResolution::MachineLocal);
            };
            let path: Option<String> = conn
                .query_row(
                    &format!("SELECT space_path FROM {table} WHERE id = ?1"),
                    params![id],
                    |row| row.get(0),
                )
                .optional()?;
            match path {
                Some(path) => {
                    if let Some(local_path) = linked_space_path(conn, &path)? {
                        let mut remapped = cells.to_vec();
                        remap_space_path(&mut remapped, &local_path);
                        Ok(ScopeResolution::InScope {
                            path: local_path,
                            cells: remapped,
                        })
                    } else {
                        Ok(ScopeResolution::MachineLocal)
                    }
                }
                _ => Ok(ScopeResolution::MachineLocal),
            }
        }
        None => Ok(ScopeResolution::InScope {
            path: String::new(),
            cells: cells.to_vec(),
        }),
    }
}

fn normalize_stored_space(
    conn: &Connection,
    kind: RecordKind,
    record_id: &str,
    resolution: ScopeResolution,
) -> Result<ScopeResolution, rusqlite::Error> {
    let ScopeResolution::InScope { path, mut cells } = resolution else {
        return Ok(resolution);
    };
    let Some(stored_path) = stored_remote_space_path(conn, kind, record_id, &cells, &path)? else {
        return Ok(ScopeResolution::InScope { path, cells });
    };
    remap_space_path(&mut cells, &stored_path);
    Ok(ScopeResolution::InScope {
        path: stored_path,
        cells,
    })
}

fn stored_remote_space_path(
    conn: &Connection,
    kind: RecordKind,
    record_id: &str,
    cells: &[(String, serde_json::Value)],
    path: &str,
) -> Result<Option<String>, rusqlite::Error> {
    let key = |name: &str| cell_text(cells, name);
    let parts = ids::split_record_id(record_id).ok();
    match kind {
        RecordKind::Task => {
            let id = key("id").or_else(|| {
                parts
                    .as_ref()
                    .and_then(|parts| parts.components.first().map(String::as_str))
            });
            let Some(id) = id else {
                return Ok(None);
            };
            let stored: Option<String> = conn
                .query_row("SELECT space_path FROM tasks WHERE id = ?1", [id], |row| {
                    row.get(0)
                })
                .optional()?;
            Ok(stored.filter(|stored| super::seams::space_paths_match(stored, path)))
        }
        RecordKind::Stage => {
            let slug = key("slug").or_else(|| {
                parts
                    .as_ref()
                    .and_then(|parts| parts.components.get(1).map(String::as_str))
            });
            let Some(slug) = slug else {
                return Ok(None);
            };
            match resolve_stage_space_path(conn, path, slug)? {
                StageSpaceLookup::Exact(stored) | StageSpaceLookup::Equivalent(stored) => {
                    Ok(Some(stored))
                }
                StageSpaceLookup::Missing => Ok(None),
                StageSpaceLookup::Ambiguous => {
                    Err(rusqlite::Error::ToSqlConversionFailure(Box::new(
                        std::io::Error::other("multiple equivalent Stage identities are ambiguous"),
                    )))
                }
            }
        }
        RecordKind::SpaceConfig => {
            // Prefer the row's actual stored spelling. A linked canonical path may
            // name a legacy raw-spelled `spaces` row; returning the link spelling
            // here would make the policy UPDATE miss that row.
            let exact: Option<String> = conn
                .query_row("SELECT path FROM spaces WHERE path = ?1", [path], |row| {
                    row.get(0)
                })
                .optional()?;
            if exact.is_some() {
                return Ok(exact);
            }
            let canonical = super::seams::space_key(path);
            if let Some(canonical) = canonical.as_deref().filter(|candidate| *candidate != path) {
                let linked: Option<String> = conn
                    .query_row(
                        "SELECT path FROM spaces WHERE path = ?1",
                        [canonical],
                        |row| row.get(0),
                    )
                    .optional()?;
                if linked.is_some() {
                    return Ok(linked);
                }
            }
            let mut stmt = conn.prepare("SELECT path FROM spaces")?;
            let paths = stmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            drop(stmt);
            let mut matches = paths
                .into_iter()
                .filter(|stored| super::seams::space_paths_match(stored, path));
            let first = matches.next();
            if matches.next().is_some() {
                return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(
                    std::io::Error::other("multiple equivalent Space rows are ambiguous"),
                )));
            }
            Ok(first)
        }
        RecordKind::WorkflowAction | RecordKind::WorkflowEdge => {
            // Workflow ids are globally unique, but their `space_path` is still a
            // stored key spelling. Resolve an existing row before remapping so a
            // canonical link updates a legacy raw-spelled action or edge in place.
            let id = key("id").or_else(|| {
                parts
                    .as_ref()
                    .and_then(|parts| parts.components.first().map(String::as_str))
            });
            let Some(id) = id else {
                return Ok(None);
            };
            let table = match kind {
                RecordKind::WorkflowAction => "workflow_actions",
                RecordKind::WorkflowEdge => "workflow_edges",
                _ => unreachable!(),
            };
            let stored: Option<String> = conn
                .query_row(
                    &format!("SELECT space_path FROM {table} WHERE id = ?1"),
                    [id],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(stored.filter(|stored| super::seams::space_paths_match(stored, path)))
        }
        _ => Ok(None),
    }
}

fn resolve_portable_scope(
    conn: &Connection,
    sync_key: &str,
    explicit_payload_key: bool,
    cells: &[(String, serde_json::Value)],
) -> Result<ScopeResolution, rusqlite::Error> {
    let local_path: Option<String> = conn
        .query_row(
            "SELECT space_path FROM space_sync_links WHERE sync_key = ?1",
            params![sync_key],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(local_path) = local_path {
        let mut remapped = cells.to_vec();
        remap_space_path(&mut remapped, &local_path);
        remapped.retain(|(name, _)| name != "space_sync_key");
        return Ok(ScopeResolution::InScope {
            path: local_path,
            cells: remapped,
        });
    }
    // A legacy record id may carry a raw path even when the link was stored under
    // its canonical spelling. Resolve that spelling before treating an unlinked
    // path as machine-local.
    if !explicit_payload_key && looks_like_local_path(sync_key) {
        if let Some(local_path) = linked_space_path(conn, sync_key)? {
            let mut remapped = cells.to_vec();
            remap_space_path(&mut remapped, &local_path);
            return Ok(ScopeResolution::InScope {
                path: local_path,
                cells: remapped,
            });
        }
        let mut remapped = cells.to_vec();
        remap_space_path(&mut remapped, sync_key);
        return Ok(ScopeResolution::InScope {
            path: sync_key.to_string(),
            cells: remapped,
        });
    }
    Ok(ScopeResolution::Unresolved)
}

/// Resolve a Stage's stored Space using the full `(space_path, slug)` key. Exact
/// matches win; otherwise exactly one path-equivalent row may remain.
pub(super) fn resolve_stage_space_path(
    conn: &Connection,
    space_path: &str,
    slug: &str,
) -> Result<StageSpaceLookup, rusqlite::Error> {
    let exact: Option<String> = conn
        .query_row(
            "SELECT space_path FROM stages WHERE space_path = ?1 AND slug = ?2",
            params![space_path, slug],
            |row| row.get(0),
        )
        .optional()?;
    if exact.is_some() {
        return Ok(StageSpaceLookup::Exact(space_path.to_string()));
    }
    let mut stmt = conn.prepare("SELECT space_path FROM stages WHERE slug = ?1")?;
    let paths = stmt
        .query_map([slug], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let matches: Vec<String> = paths
        .into_iter()
        .filter(|stored| stored_space_paths_match(stored, space_path))
        .collect();
    match matches.len() {
        0 => Ok(StageSpaceLookup::Missing),
        1 => Ok(StageSpaceLookup::Equivalent(
            matches.into_iter().next().unwrap(),
        )),
        _ => Ok(StageSpaceLookup::Ambiguous),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StageSpaceLookup {
    Exact(String),
    Equivalent(String),
    Missing,
    Ambiguous,
}

/// Whether a local path is a linked (in-scope) Space.
pub(super) fn is_linked_space(conn: &Connection, path: &str) -> Result<bool, rusqlite::Error> {
    Ok(linked_space_path(conn, path)?.is_some())
}

/// Whether two stored Space paths identify the same local folder.
///
/// Exact equality is the legacy raw-path contract. A filesystem comparison is used
/// only when both spellings can be canonicalized, so a missing folder never becomes
/// equivalent to a different path by accident.
pub(super) fn stored_space_paths_match(left: &str, right: &str) -> bool {
    super::seams::space_paths_match(left, right)
}

/// Resolve a raw or canonical spelling to the stored path of a linked Space.
///
/// Exact link rows win. The filesystem comparison is the fallback for legacy rows
/// whose path was stored before canonicalization; it never treats an unlinked
/// machine-local Space as synced.
pub(super) fn linked_space_path(
    conn: &Connection,
    path: &str,
) -> Result<Option<String>, rusqlite::Error> {
    let linked: Option<String> = conn
        .query_row(
            "SELECT space_path FROM space_sync_links WHERE space_path = ?1",
            params![path],
            |row| row.get(0),
        )
        .optional()?;
    if linked.is_some() {
        return Ok(linked);
    }
    let canonical = super::seams::space_key(path);
    if canonical
        .as_deref()
        .is_some_and(|candidate| candidate != path)
    {
        let linked: Option<String> = conn
            .query_row(
                "SELECT space_path FROM space_sync_links WHERE space_path = ?1",
                params![canonical],
                |row| row.get(0),
            )
            .optional()?;
        if linked.is_some() {
            return Ok(linked);
        }
    }
    let mut stmt = conn.prepare("SELECT space_path FROM space_sync_links")?;
    let paths = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut matches = paths
        .into_iter()
        .filter(|candidate| super::seams::space_paths_match(candidate, path));
    let first = matches.next();
    if matches.next().is_some() {
        return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(
            std::io::Error::other("multiple equivalent Space links are ambiguous"),
        )));
    }
    Ok(first)
}

/// Remap a `space_path` cell (and add one when absent) to the local path.
pub(super) fn remap_space_path(cells: &mut Vec<(String, serde_json::Value)>, local_path: &str) {
    let mut found = false;
    for (name, value) in cells.iter_mut() {
        if name == "space_path" {
            *value = serde_json::Value::String(local_path.to_string());
            found = true;
        }
    }
    if !found {
        cells.push((
            "space_path".to_string(),
            serde_json::Value::String(local_path.to_string()),
        ));
    }
}

/// The bare local row identity used by the replacement's storage predicates.
pub(super) fn local_identity(
    kind: RecordKind,
    cells: &[(String, serde_json::Value)],
) -> Option<String> {
    let text = |name: &str| cell_text(cells, name).map(str::to_string);
    let d = ids::RECORD_ID_DELIMITER.to_string();
    match kind {
        RecordKind::Task => Some(format!("{}{d}{}", text("space_path")?, text("id")?)),
        RecordKind::Stage => Some(format!("{}{d}{}", text("space_path")?, text("slug")?)),
        RecordKind::SpaceConfig => Some(text("space_path")?),
        RecordKind::WorkflowAction | RecordKind::WorkflowEdge => Some(text("id")?),
        RecordKind::TaskArtifact => Some(format!("{}{d}{}", text("task_id")?, text("key")?)),
        RecordKind::RemoteTaskSession => Some(format!(
            "{}{d}{}{d}{}",
            text("task_id")?,
            text("device_id")?,
            text("session_id")?
        )),
        _ => None,
    }
}

/// The bare identity key a remote record names after remapping to the local Space.
pub(super) fn identity_of(
    kind: RecordKind,
    cells: &[(String, serde_json::Value)],
) -> Option<String> {
    local_identity(kind, cells)
}
