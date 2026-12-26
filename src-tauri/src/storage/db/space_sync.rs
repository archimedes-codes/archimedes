//! Portable Space identity for Lever sync.
//!
//! Local boards keep their canonical `spaces.path`; this separate table carries
//! the portable identity used on the wire. It deliberately has no foreign key to
//! `spaces`: opening a database must not gain a board-table relationship that
//! the schema invariants in `tests/open.rs` prohibit.
//!
//! WHY THIS FILE PANICS ON A POISONED MUTEX: every lock below guards `Db`'s one
//! shared `rusqlite::Connection`, so a panic can leave that connection unusable.

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use archimedes_codes_harness::clock::now_ms;

use super::{ApplyWrite, BoardError, Db, DbError};
use crate::lever::ids::RecordIdParts;
use crate::lever::schema::RecordKind;
use crate::lever::sync::seal::CorpusRow;

type SpaceConfigSyncRow = (String, Vec<(String, serde_json::Value)>);

impl Db {
    /// Convert one local corpus row to its portable wire form. Explicit links are
    /// authoritative; real directories may have been linked automatically when the
    /// Space was opened. Synthetic and unlinked paths retain their legacy raw form.
    pub(crate) fn portable_corpus_row(&self, row: &CorpusRow) -> Result<CorpusRow, DbError> {
        if matches!(
            row.kind(),
            RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage
        ) {
            return Ok(row.clone());
        }

        let explicit_key = row.cell_text("space_sync_key").map(str::to_string);
        let raw_space = match row.kind() {
            RecordKind::Task => row.cell_text("space_path").map(str::to_string),
            RecordKind::Stage | RecordKind::SpaceConfig => row
                .components()
                .first()
                .cloned()
                .or_else(|| row.cell_text("space_path").map(str::to_string)),
            RecordKind::WorkflowAction | RecordKind::WorkflowEdge => {
                row.cell_text("space_path").map(str::to_string)
            }
            RecordKind::TaskArtifact | RecordKind::RemoteTaskSession => {
                row.cell_text("task_id").and_then(|id| {
                    self.conn
                        .lock()
                        .expect("db mutex poisoned")
                        .query_row("SELECT space_path FROM tasks WHERE id = ?1", [id], |r| {
                            r.get::<_, String>(0)
                        })
                        .ok()
                })
            }
            RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage => None,
        };
        let sync_key = match explicit_key {
            // An explicit payload key is authoritative. Normalize both local and
            // already-portable rows to it; never turn a portable key back into a
            // local path while sealing.
            Some(key) => key,
            None => {
                let Some(scope) = raw_space else {
                    return Ok(row.clone());
                };
                if let Some(key) = self.space_sync_key_for(&scope)? {
                    key
                } else if self.local_space_path_for_sync_key(&scope)?.is_some() {
                    // The record-ID scope is already portable even when the
                    // payload did not repeat the key.
                    scope
                } else {
                    // Unlinked raw paths and unresolved portable scopes retain
                    // their legacy shape. The apply path can park the latter.
                    return Ok(row.clone());
                }
            }
        };

        let mut cells = row.cells().to_vec();
        let mut components = row.components().to_vec();
        match row.kind() {
            RecordKind::Task => {
                remove_cell(&mut cells, "space_path");
                set_cell(&mut cells, "space_sync_key", sync_key.clone());
                if components.is_empty() {
                    components.push(task_id_from_cells(&cells).unwrap_or_default());
                }
            }
            RecordKind::Stage => {
                if components.is_empty() {
                    components.push(sync_key.clone());
                } else {
                    components[0] = sync_key.clone();
                }
                remove_cell(&mut cells, "space_path");
                set_cell(&mut cells, "space_sync_key", sync_key.clone());
            }
            RecordKind::WorkflowAction | RecordKind::WorkflowEdge => {
                remove_cell(&mut cells, "space_path");
                set_cell(&mut cells, "space_sync_key", sync_key.clone());
            }
            RecordKind::TaskArtifact | RecordKind::RemoteTaskSession => {
                set_cell(&mut cells, "space_sync_key", sync_key.clone());
            }
            RecordKind::SpaceConfig => {
                if components.is_empty() {
                    components.push(sync_key.clone());
                } else {
                    components[0] = sync_key.clone();
                }
                remove_cell(&mut cells, "space_path");
                set_cell(&mut cells, "space_sync_key", sync_key);
            }
            _ => {}
        }
        Ok(CorpusRow::of(row.kind(), components, cells))
    }

    /// The board-policy projection. Linked Spaces use their portable key and
    /// omit the local path; unlinked Spaces retain the legacy raw-path form.
    pub fn space_config_cells_for_sync(
        &self,
        space_path: &str,
    ) -> Result<Vec<(String, serde_json::Value)>, DbError> {
        let key = self.space_sync_key_for(space_path)?;
        let local_path =
            super::seams::space_key(space_path).unwrap_or_else(|| space_path.to_string());
        let guard = self.conn.lock().expect("db mutex poisoned");
        let row = guard.query_row(
            "SELECT board_strict, auto_max_steps, auto_ceiling_usd FROM spaces WHERE path = ?1",
            [local_path],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<f64>>(2)?,
                ))
            },
        );
        match row {
            Ok((strict, steps, ceiling)) => {
                let identity = match key {
                    Some(key) => ("space_sync_key", serde_json::json!(key)),
                    None => ("space_path", serde_json::json!(space_path)),
                };
                Ok(vec![
                    (identity.0.to_string(), identity.1),
                    ("board_strict".to_string(), serde_json::json!(strict)),
                    ("auto_max_steps".to_string(), serde_json::json!(steps)),
                    ("auto_ceiling_usd".to_string(), serde_json::json!(ceiling)),
                ])
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(vec![]),
            Err(error) => Err(error.into()),
        }
    }

    pub fn space_configs_page_for_sync(
        &self,
        after_path: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SpaceConfigSyncRow>, DbError> {
        let page = super::lever_sync::clamp_page_rows(limit);
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(
            "SELECT s.path, l.sync_key, s.board_strict, s.auto_max_steps, s.auto_ceiling_usd
             FROM spaces AS s LEFT JOIN space_sync_links AS l ON l.space_path = s.path
             WHERE s.path > COALESCE(?1, '')
             ORDER BY s.path ASC LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![after_path.unwrap_or(""), page], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, Option<f64>>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .map(|(path, key, strict, steps, ceiling)| {
                let identity = match key {
                    Some(key) => ("space_sync_key", serde_json::json!(key)),
                    None => ("space_path", serde_json::json!(path)),
                };
                (
                    path,
                    vec![
                        (identity.0.to_string(), identity.1),
                        ("board_strict".to_string(), serde_json::json!(strict)),
                        ("auto_max_steps".to_string(), serde_json::json!(steps)),
                        ("auto_ceiling_usd".to_string(), serde_json::json!(ceiling)),
                    ],
                )
            })
            .collect())
    }

    /// Apply only the three portable policy fields. Unlinked portable rows park;
    /// legacy raw rows retain their exact-local-path behavior. A linked Space
    /// with no `spaces` row is a no-op, not a fabricated local Space.
    pub fn apply_space_config(
        &self,
        cells: &[(String, serde_json::Value)],
    ) -> Result<ApplyWrite, DbError> {
        let sync_key = cell_text(cells, "space_sync_key");
        let local = match sync_key {
            Some(key) => self.local_space_path_for_sync_key(&key)?,
            None => cell_text(cells, "space_path"),
        };
        let Some(local) = local else {
            return Ok(ApplyWrite::Parked);
        };
        let strict = cell_i64(cells, "board_strict");
        let steps = cell_i64(cells, "auto_max_steps");
        let ceiling = cell_f64(cells, "auto_ceiling_usd");
        let has_steps = cells.iter().any(|(name, _)| name == "auto_max_steps");
        let has_ceiling = cells.iter().any(|(name, _)| name == "auto_ceiling_usd");
        let guard = self.conn.lock().expect("db mutex poisoned");
        let updated = guard.execute(
            "UPDATE spaces SET board_strict = COALESCE(?2, board_strict),
             auto_max_steps = CASE WHEN ?3 THEN auto_max_steps ELSE ?4 END,
             auto_ceiling_usd = CASE WHEN ?5 THEN auto_ceiling_usd ELSE ?6 END
             WHERE path = ?1",
            rusqlite::params![local, strict, !has_steps, steps, !has_ceiling, ceiling],
        )?;
        if updated == 0 {
            return Ok(ApplyWrite::Rejected(
                "the Space config named no local `spaces` row".to_string(),
            ));
        }
        Ok(ApplyWrite::Written { updated: true })
    }

    /// Resolve a marker's scope to the local path used by corpus readers.
    ///
    /// Explicit dirty-marker metadata is authoritative. Older markers have no
    /// metadata, so their id scope is resolved by reverse link first and then
    /// treated as a raw path. Unlinked custom keys stay unresolved.
    pub fn local_record_parts_for_push(
        &self,
        kind: RecordKind,
        parts: &RecordIdParts,
        space_path: Option<&str>,
    ) -> Result<RecordIdParts, DbError> {
        let mut local = parts.clone();
        let scoped = match kind {
            RecordKind::Task => Some(parts.subject.as_str()),
            RecordKind::Stage | RecordKind::SpaceConfig => {
                parts.components.first().map(String::as_str)
            }
            _ => None,
        };
        let Some(scope) = scoped else {
            return Ok(local);
        };
        if scope.is_empty()
            || (matches!(kind, RecordKind::Stage | RecordKind::SpaceConfig)
                && parts.components.is_empty())
        {
            return Ok(local);
        }
        // A live Task or Stage row is the authority for its stored key when the
        // marker has no explicit Space metadata. A canonical marker (or a
        // portable key) may name a legacy raw-spelled row; read that row before
        // the portable conversion instead of rewriting its primary key.
        let linked_scope = if space_path.is_none() {
            self.local_space_path_for_sync_key(scope)?
        } else {
            None
        };
        let stored_scope = if space_path.is_none() {
            match kind {
                RecordKind::Task => self.stored_task_space(&local)?,
                RecordKind::Stage => {
                    self.stored_stage_space(&local, linked_scope.as_deref().unwrap_or(scope))?
                }
                _ => None,
            }
        } else {
            None
        };
        let local_path = if let Some(path) = space_path {
            path.to_string()
        } else if let Some(path) = stored_scope {
            path
        } else if let Some(path) = linked_scope {
            path
        } else if self.space_sync_key_for(scope)?.is_some() {
            // The row is gone (a tombstone) or is a legacy detached fixture.
            // Preserve the exact scope rather than inventing a new local key;
            // an unlinked custom key still cannot become a path.
            scope.to_string()
        } else if self.local_space_exists(scope)? {
            scope.to_string()
        } else if looks_like_legacy_space_path(scope) {
            // Legacy raw-path markers predate space_sync_links and are allowed
            // to name detached board fixtures. This fallback is only for the
            // legacy path grammar; an unlinked custom key never becomes a path.
            scope.to_string()
        } else {
            return Err(invalid_key(format!(
                "the Space sync key `{scope}` is not linked locally"
            )));
        };
        match kind {
            RecordKind::Task => local.subject = local_path,
            RecordKind::Stage | RecordKind::SpaceConfig => {
                local.components[0] = local_path;
            }
            _ => {}
        }
        Ok(local)
    }

    /// The stored Space key for a Task named by a dirty marker. Task ids are
    /// global, so the row—not the marker's path spelling—is authoritative.
    fn stored_task_space(&self, parts: &RecordIdParts) -> Result<Option<String>, DbError> {
        let Some(id) = parts.components.first() else {
            return Ok(None);
        };
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard
            .query_row("SELECT space_path FROM tasks WHERE id = ?1", [id], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .map_err(Into::into)
    }

    /// The stored Space key for a Stage named by a dirty marker. A canonical
    /// marker can name a legacy raw-spelled Stage row, so resolve the row before
    /// the portable conversion. Exact rows win; an equivalent canonical/raw
    /// spelling is the fallback, never a different Space.
    fn stored_stage_space(
        &self,
        parts: &RecordIdParts,
        fallback: &str,
    ) -> Result<Option<String>, DbError> {
        let (Some(space), Some(slug)) = (parts.components.first(), parts.components.get(1)) else {
            return Ok(None);
        };
        let guard = self.conn.lock().expect("db mutex poisoned");
        if let Some(stored) = guard
            .query_row(
                "SELECT space_path FROM stages WHERE space_path = ?1 AND slug = ?2",
                params![space, slug],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            return Ok(Some(stored));
        }
        let mut stmt = guard.prepare("SELECT space_path FROM stages WHERE slug = ?1")?;
        let mut stored = stmt
            .query_map([slug], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        stored.sort();
        if let Some(exact) = stored.iter().find(|stored| *stored == fallback) {
            return Ok(Some(exact.clone()));
        }
        Ok(stored
            .into_iter()
            .find(|stored| super::seams::space_paths_match(stored, fallback)))
    }

    fn local_space_exists(&self, space_path: &str) -> Result<bool, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let found = guard
            .query_row("SELECT 1 FROM spaces WHERE path = ?1", [space_path], |_| {
                Ok(())
            })
            .optional()?
            .is_some();
        Ok(found)
    }

    /// Resolve a scope without guessing that an arbitrary string is a local path.
    /// Explicit links are authoritative. Legacy raw paths retain their old behavior;
    /// an unlinked custom key has no local identity and stays unresolved.
    fn local_path_for_scope(&self, scope: &str) -> Result<Option<String>, DbError> {
        if let Some(path) = self.local_space_path_for_sync_key(scope)? {
            return Ok(Some(path));
        }
        if self.space_sync_key_for(scope)?.is_some() || self.local_space_exists(scope)? {
            return Ok(Some(scope.to_string()));
        }
        if looks_like_legacy_space_path(scope) {
            return Ok(Some(scope.to_string()));
        }
        Ok(None)
    }

    pub fn portable_tombstone_parts(
        &self,
        kind: RecordKind,
        parts: &crate::lever::ids::RecordIdParts,
        sync_key: Option<&str>,
    ) -> Result<crate::lever::ids::RecordIdParts, DbError> {
        let mut wire = parts.clone();
        let scoped = match kind {
            RecordKind::Task => Some(parts.subject.as_str()),
            RecordKind::Stage | RecordKind::SpaceConfig => {
                parts.components.first().map(String::as_str)
            }
            _ => None,
        };
        let Some(scope) = scoped else {
            return Ok(wire);
        };
        let Some(key) = sync_key
            .map(str::to_string)
            .or_else(|| self.space_sync_key_for(scope).ok().flatten())
        else {
            return Ok(wire);
        };
        match kind {
            RecordKind::Task => wire.subject = key,
            RecordKind::Stage | RecordKind::SpaceConfig => {
                if wire.components.is_empty() {
                    return Err(invalid_key("the record id has no Space scope".to_string()));
                }
                wire.components[0] = key;
            }
            _ => {}
        }
        Ok(wire)
    }

    /// Whether a scope uses the portable key grammar rather than a legacy local path.
    pub fn local_record_id_for_cells(
        &self,
        kind: RecordKind,
        cells: &[(String, serde_json::Value)],
    ) -> Result<Option<String>, DbError> {
        let text = |name: &str| cell_text(cells, name);
        let built = match kind {
            RecordKind::Task => match (text("space_path"), text("id")) {
                (Some(space), Some(id)) => {
                    crate::lever::ids::record_id(kind, &[space.as_str(), id.as_str()])
                }
                _ => return Ok(None),
            },
            RecordKind::Stage => match (text("space_path"), text("slug")) {
                (Some(space), Some(slug)) => {
                    crate::lever::ids::record_id(kind, &["", space.as_str(), slug.as_str()])
                }
                _ => return Ok(None),
            },
            RecordKind::SpaceConfig => match text("space_path") {
                Some(space) => crate::lever::ids::record_id(kind, &["", space.as_str()]),
                None => return Ok(None),
            },
            RecordKind::WorkflowAction | RecordKind::WorkflowEdge => match text("id") {
                Some(id) => crate::lever::ids::record_id(kind, &["", id.as_str()]),
                None => return Ok(None),
            },
            RecordKind::TaskArtifact => match (text("task_id"), text("key")) {
                (Some(task), Some(key)) => {
                    crate::lever::ids::record_id(kind, &["", task.as_str(), key.as_str()])
                }
                _ => return Ok(None),
            },
            RecordKind::RemoteTaskSession => {
                match (text("task_id"), text("device_id"), text("session_id")) {
                    (Some(task), Some(device), Some(session)) => crate::lever::ids::record_id(
                        kind,
                        &["", task.as_str(), device.as_str(), session.as_str()],
                    ),
                    _ => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        built.map(Some).map_err(|error| {
            DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
        })
    }

    /// Mark the local version of a pulled conflict under its raw local ID.
    pub fn mark_local_row_dirty(
        &self,
        kind: RecordKind,
        cells: &[(String, serde_json::Value)],
    ) -> Result<(), DbError> {
        let record = self.local_record_id_for_cells(kind, cells)?;
        if let Some(record) = record {
            let space_path = match kind {
                RecordKind::TaskArtifact | RecordKind::RemoteTaskSession => {
                    cell_text(cells, "task_id").and_then(|task| {
                        self.conn
                            .lock()
                            .expect("db mutex poisoned")
                            .query_row(
                                "SELECT space_path FROM tasks WHERE id = ?1",
                                [task],
                                |row| row.get::<_, String>(0),
                            )
                            .ok()
                    })
                }
                RecordKind::WorkflowAction | RecordKind::WorkflowEdge => {
                    cell_text(cells, "space_path")
                }
                _ => None,
            };
            let marker = match space_path.as_deref() {
                Some(path) => super::lever_dirty::LeverMarker::in_space(&record, kind, path),
                None => super::lever_dirty::LeverMarker::of(&record, kind),
            };
            self.mark_dirty(&marker).map_err(|error| match error {
                BoardError::Sqlite(error) => DbError::Sqlite(error),
                other => DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(other))),
            })?;
        }
        Ok(())
    }

    /// Resolve a tombstone to the local raw-path record id. The record id's
    /// Task/Stage/SpaceConfig scope is authoritative; only unscoped workflow and
    /// artifact ids use the payload's `space_sync_key`.
    pub fn local_tombstone_id_with_cells(
        &self,
        kind: RecordKind,
        record_id: &str,
        cells: Option<&[(String, serde_json::Value)]>,
    ) -> Result<Option<String>, DbError> {
        let parts = crate::lever::ids::split_record_id(record_id).map_err(|error| {
            DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
        })?;
        let payload_key = cells.and_then(|cells| cell_text(cells, "space_sync_key"));
        let scoped = match kind {
            RecordKind::Task => Some(parts.subject.as_str()),
            RecordKind::Stage | RecordKind::SpaceConfig => {
                parts.components.first().map(String::as_str)
            }
            _ => None,
        };
        let key = match (scoped, payload_key.as_deref()) {
            (Some(scope), _) => scope,
            (None, Some(key)) => key,
            (None, None) => return Ok(Some(record_id.to_string())),
        };
        let local = match self.local_path_for_scope(key)? {
            Some(local) => local,
            None => return Ok(None),
        };
        let mut local_parts = parts;
        match kind {
            RecordKind::Task => local_parts.subject = local,
            RecordKind::Stage | RecordKind::SpaceConfig => {
                if local_parts.components.is_empty() {
                    return Ok(None);
                }
                local_parts.components[0] = local;
            }
            _ => {}
        }
        let mut borrowed = vec![local_parts.subject.as_str()];
        borrowed.extend(local_parts.components.iter().map(String::as_str));
        crate::lever::ids::record_id(kind, &borrowed)
            .map(Some)
            .map_err(|error| {
                DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
            })
    }

    /// Resolve a record-id-only tombstone without payload context.
    pub fn local_tombstone_id(
        &self,
        kind: RecordKind,
        record_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.local_tombstone_id_with_cells(kind, record_id, None)
    }

    /// The portable scope named by a Task/Stage/SpaceConfig tombstone, if any.
    pub fn tombstone_sync_key(
        &self,
        kind: RecordKind,
        record_id: &str,
    ) -> Result<Option<String>, DbError> {
        let Ok(parts) = crate::lever::ids::split_record_id(record_id) else {
            return Ok(None);
        };
        let scope = match kind {
            RecordKind::Task => Some(parts.subject.as_str()),
            RecordKind::Stage | RecordKind::SpaceConfig => {
                parts.components.first().map(String::as_str)
            }
            _ => None,
        };
        match scope {
            Some(scope) => {
                if self.local_space_path_for_sync_key(scope)?.is_some() {
                    return Ok(None);
                }
                Ok(self.space_sync_key_for(scope)?)
            }
            _ => Ok(None),
        }
    }
}

fn looks_like_legacy_space_path(scope: &str) -> bool {
    scope.starts_with('/') || scope.starts_with("\\\\") || scope.contains(":\\") || scope == "C:"
}

fn task_id_from_cells(cells: &[(String, serde_json::Value)]) -> Option<String> {
    cell_text(cells, "id")
}

fn set_cell(cells: &mut Vec<(String, serde_json::Value)>, name: &str, value: String) {
    if let Some((_, current)) = cells.iter_mut().find(|(key, _)| key == name) {
        *current = serde_json::Value::String(value);
    } else {
        cells.push((name.to_string(), serde_json::Value::String(value)));
    }
}

fn remove_cell(cells: &mut Vec<(String, serde_json::Value)>, name: &str) {
    cells.retain(|(key, _)| key != name);
}

fn cell_text(cells: &[(String, serde_json::Value)], name: &str) -> Option<String> {
    cells
        .iter()
        .find(|(key, _)| key == name)
        .and_then(|(_, value)| value.as_str().map(str::to_string))
}

fn cell_i64(cells: &[(String, serde_json::Value)], name: &str) -> Option<i64> {
    cells
        .iter()
        .find(|(key, _)| key == name)
        .and_then(|(_, value)| value.as_i64())
}

fn cell_f64(cells: &[(String, serde_json::Value)], name: &str) -> Option<f64> {
    cells
        .iter()
        .find(|(key, _)| key == name)
        .and_then(|(_, value)| value.as_f64())
}

pub(super) fn init_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS space_sync_links (
             space_path TEXT PRIMARY KEY,
             sync_key TEXT NOT NULL UNIQUE,
             git_remote TEXT,
             is_worktree INTEGER NOT NULL DEFAULT 0,
             updated_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_space_sync_links_key ON space_sync_links(sync_key);",
    )?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceSyncLink {
    pub space_path: String,
    pub sync_key: String,
    pub git_remote: Option<String>,
    pub is_worktree: bool,
    pub updated_at: i64,
}

/// A caller-supplied portable key must be short and cannot contain the record-ID
/// delimiter. The 128-byte cap is deliberately below the 256-byte record-ID cap.
pub const MAX_SYNC_KEY_BYTES: usize = 128;

impl Db {
    pub fn space_sync_key_for(&self, space_path: &str) -> Result<Option<String>, DbError> {
        let space_path =
            super::seams::space_key(space_path).unwrap_or_else(|| space_path.to_string());
        let guard = self.conn.lock().expect("db mutex poisoned");
        let found = guard
            .query_row(
                "SELECT sync_key FROM space_sync_links WHERE space_path = ?1",
                params![space_path],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(found)
    }

    pub fn local_space_path_for_sync_key(&self, sync_key: &str) -> Result<Option<String>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let found = guard
            .query_row(
                "SELECT space_path FROM space_sync_links WHERE sync_key = ?1",
                params![sync_key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(found)
    }

    pub fn list_space_sync_links(&self) -> Result<Vec<SpaceSyncLink>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(
            "SELECT space_path, sync_key, git_remote, is_worktree, updated_at
             FROM space_sync_links ORDER BY space_path",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(SpaceSyncLink {
                    space_path: row.get(0)?,
                    sync_key: row.get(1)?,
                    git_remote: row.get(2)?,
                    is_worktree: row.get::<_, i64>(3)? != 0,
                    updated_at: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Return an existing link or derive and persist one.
    ///
    /// Git inspection happens before taking the connection lock. The derived
    /// deterministic key is claimed only if no other local Space already holds
    /// it; a second local clone receives a unique opaque key instead.
    ///
    /// A FRESH link (one that was just derived and persisted, not an existing
    /// link returned early) re-marks every pre-existing board row of the Space
    /// and resets retry counters for records parked under the new key — the
    /// same reconciliation [`Self::set_space_sync_key`] performs. Without it,
    /// rows written before the automatic link existed would never reach the
    /// wire, and parked records scoped to the derived key would stay exhausted.
    pub fn ensure_space_sync_key(&self, space_path: &str) -> Result<String, DbError> {
        let space_path =
            super::seams::space_key(space_path).unwrap_or_else(|| space_path.to_string());
        if let Some(key) = self.space_sync_key_for(&space_path)? {
            return Ok(key);
        }
        let (derived, remote, is_worktree) =
            crate::commands::git::derive_space_sync_key_in(Path::new(&space_path));
        let key = if derived.starts_with("git:")
            && self
                .local_space_path_for_sync_key(&derived)?
                .is_some_and(|claimed| claimed != space_path)
        {
            format!("spc_{}", uuid::Uuid::new_v4())
        } else {
            derived
        };
        self.upsert_link(&space_path, &key, remote.as_deref(), is_worktree)?;
        self.reset_parked_attempts(&key)?;
        self.remark_space_rows(&space_path)?;
        Ok(key)
    }

    /// Set or replace a Space's portable key.
    ///
    /// A key already claimed by another local Space is refused. Linking also
    /// resets retry counters for records parked under that key so they can drain
    /// on the next sync cycle.
    pub fn set_space_sync_key(
        &self,
        space_path: &str,
        new_sync_key: &str,
    ) -> Result<SpaceSyncLink, DbError> {
        let space_path =
            super::seams::space_key(space_path).unwrap_or_else(|| space_path.to_string());
        validate_sync_key(new_sync_key)?;
        if let Some(claimed) = self.local_space_path_for_sync_key(new_sync_key)? {
            if claimed != space_path {
                return Err(invalid_key(format!(
                    "the sync key is already linked to local Space `{claimed}`"
                )));
            }
        }
        let (remote, is_worktree) = {
            let guard = self.conn.lock().expect("db mutex poisoned");
            let existing = guard
                .query_row(
                    "SELECT git_remote, is_worktree FROM space_sync_links WHERE space_path = ?1",
                    params![space_path],
                    |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, i64>(1)? != 0)),
                )
                .optional()?;
            match existing {
                Some(existing) => existing,
                None => {
                    let (_, remote, is_worktree) =
                        crate::commands::git::derive_space_sync_key_in(Path::new(&space_path));
                    (remote, is_worktree)
                }
            }
        };
        self.upsert_link(&space_path, new_sync_key, remote.as_deref(), is_worktree)?;
        self.reset_parked_attempts(new_sync_key)?;
        self.remark_space_rows(&space_path)?;
        self.get_link(&space_path)
    }

    fn get_link(&self, space_path: &str) -> Result<SpaceSyncLink, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard
            .query_row(
                "SELECT space_path, sync_key, git_remote, is_worktree, updated_at
                 FROM space_sync_links WHERE space_path = ?1",
                params![space_path],
                |row| {
                    Ok(SpaceSyncLink {
                        space_path: row.get(0)?,
                        sync_key: row.get(1)?,
                        git_remote: row.get(2)?,
                        is_worktree: row.get::<_, i64>(3)? != 0,
                        updated_at: row.get(4)?,
                    })
                },
            )
            .map_err(DbError::from)
    }

    fn upsert_link(
        &self,
        space_path: &str,
        sync_key: &str,
        git_remote: Option<&str>,
        is_worktree: bool,
    ) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "INSERT INTO space_sync_links
               (space_path, sync_key, git_remote, is_worktree, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(space_path) DO UPDATE SET
               sync_key = excluded.sync_key,
               git_remote = excluded.git_remote,
               is_worktree = excluded.is_worktree,
               updated_at = excluded.updated_at",
            params![
                space_path,
                sync_key,
                git_remote,
                i64::from(is_worktree),
                now_ms()
            ],
        )?;
        Ok(())
    }

    fn remark_space_rows(&self, space_path: &str) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        Self::remark_space_rows_on(&guard, space_path)
    }

    fn reset_parked_attempts(&self, sync_key: &str) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare("SELECT record_id, kind, space_sync_key FROM lever_parked")?;
        let parked = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (record_id, spelled, stored_key) in parked {
            let kind: RecordKind = serde_json::from_str(&spelled)
                .map_err(|_| DbError::Sqlite(rusqlite::Error::InvalidQuery))?;
            let scope = stored_key.or_else(|| parked_record_scope(&record_id, kind));
            if scope.as_deref() == Some(sync_key) {
                guard.execute(
                    "UPDATE lever_parked SET attempts = 0 WHERE record_id = ?1",
                    [record_id],
                )?;
            }
        }
        Ok(())
    }
}

fn parked_record_scope(record_id: &str, kind: RecordKind) -> Option<String> {
    let parts = crate::lever::ids::split_record_id(record_id).ok()?;
    match kind {
        RecordKind::Task => Some(parts.subject),
        RecordKind::Stage | RecordKind::SpaceConfig => parts.components.first().cloned(),
        _ => None,
    }
}

fn validate_sync_key(key: &str) -> Result<(), DbError> {
    if key.is_empty() || key.len() > MAX_SYNC_KEY_BYTES || key.contains('\u{1}') {
        return Err(invalid_key(
            "a sync key must be non-empty, at most 128 UTF-8 bytes, and contain no SOH delimiter"
                .to_string(),
        ));
    }
    Ok(())
}

fn invalid_key(message: String) -> DbError {
    DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(
        std::io::Error::other(message),
    )))
}
