//! The standalone remote Task-session link table and its Lever sync verbs.
//!
//! A remote coding Session deliberately has no local `sessions` row: transcripts stay
//! machine-local. The link therefore lives beside `task_sessions`, with NO foreign key
//! to either `sessions` or `spaces`. Its Space identity is the parent Task's portable
//! identity, resolved through `tasks`, never through a second path column.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use archimedes_codes_harness::clock::now_ms;

use super::lever_dirty::LeverMarker;
use super::lever_sync::SyncRow;
use super::{ApplyWrite, BoardError, Db, DbError};
use crate::lever::schema::RecordKind;

/// One Task-to-remote-device Session link.
///
/// `status` is the small lifecycle vocabulary the Target publishes: `running`,
/// `settled`, `closed`, or `stalled`. It is metadata only; no transcript crosses Lever.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTaskSessionRow {
    pub task_id: String,
    pub device_id: String,
    pub device_name: String,
    pub session_id: String,
    pub stage_slug: Option<String>,
    pub status: String,
    pub updated_at: i64,
}

/// All seven columns, in DDL order. The first three are the composite key and page cursor.
pub(super) type RemoteTaskSessionSyncRow = SyncRow<(String, String, String)>;

pub(super) const REMOTE_TASK_SESSION_RAW_COLUMNS: [&str; 7] = [
    "task_id",
    "device_id",
    "device_name",
    "session_id",
    "stage_slug",
    "status",
    "updated_at",
];

pub(super) fn init_schema(conn: &rusqlite::Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS remote_task_sessions (
             task_id TEXT NOT NULL,
             device_id TEXT NOT NULL,
             device_name TEXT NOT NULL,
             session_id TEXT NOT NULL,
             stage_slug TEXT,
             status TEXT NOT NULL,
             updated_at INTEGER NOT NULL,
             PRIMARY KEY (task_id, device_id, session_id)
         );
         CREATE INDEX IF NOT EXISTS idx_remote_task_sessions_task
             ON remote_task_sessions(task_id);",
    )?;
    Ok(())
}

impl Db {
    /// Write one link and mark its portable Lever record dirty under the same lock.
    /// A link must name an existing parent Task; its Space is derived from that Task.
    pub fn upsert_remote_task_session(&self, row: &RemoteTaskSessionRow) -> Result<(), BoardError> {
        let record = remote_task_session_record_id(row)?;
        let space_path = self
            .get_task(&row.task_id)
            .map_err(|error| {
                BoardError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
            })?
            .ok_or_else(|| {
                BoardError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(
                    std::io::Error::other(format!(
                        "remote Task session parent `{}` is missing",
                        row.task_id
                    )),
                )))
            })?
            .space_path;
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "INSERT INTO remote_task_sessions
               (task_id, device_id, device_name, session_id, stage_slug, status, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(task_id, device_id, session_id) DO UPDATE SET
               device_name = excluded.device_name,
               stage_slug = excluded.stage_slug,
               status = excluded.status,
               updated_at = excluded.updated_at",
            params![
                row.task_id,
                row.device_id,
                row.device_name,
                row.session_id,
                row.stage_slug,
                row.status,
                row.updated_at,
            ],
        )?;
        let marker = LeverMarker::in_space(&record, RecordKind::RemoteTaskSession, &space_path);
        Db::mark_dirty_in(&guard, &marker)
    }

    /// Every remote link whose parent Task belongs to `space_path`.
    ///
    /// The parent Task is the link table's only Space identity. Board rows may
    /// legitimately retain a raw spelling (a `..` component or symlink) while the
    /// caller supplies the canonical Space key, so filter in Rust through the
    /// same canonical-aware comparison used by dispatch rather than relying on
    /// one exact SQL string. A genuinely different Space never matches.
    pub fn list_remote_task_sessions_for_space(
        &self,
        space_path: &str,
    ) -> Result<Vec<RemoteTaskSessionRow>, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(
            "SELECT r.task_id, r.device_id, r.device_name, r.session_id,
                    r.stage_slug, r.status, r.updated_at, t.space_path
             FROM remote_task_sessions AS r
             JOIN tasks AS t ON t.id = r.task_id
             ORDER BY r.updated_at DESC, r.task_id, r.device_id, r.session_id",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((remote_task_session_from_row(row)?, row.get::<_, String>(7)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|(_, stored_space)| super::seams::space_paths_match(stored_space, space_path))
            .map(|(row, _)| row)
            .collect();
        Ok(rows)
    }

    /// One bounded Lever corpus page, keyed on the table's composite primary key.
    pub fn remote_task_sessions_page_for_sync(
        &self,
        after_task_id: &str,
        after_device_id: &str,
        after_session_id: &str,
        limit: i64,
    ) -> Result<Vec<RemoteTaskSessionSyncRow>, DbError> {
        let page = super::lever_sync::clamp_page_rows(limit);
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&format!(
            "SELECT {} FROM remote_task_sessions
             WHERE task_id > ?1
                OR (task_id = ?1 AND device_id > ?2)
                OR (task_id = ?1 AND device_id = ?2 AND session_id > ?3)
             ORDER BY task_id, device_id, session_id
             LIMIT ?4",
            REMOTE_TASK_SESSION_RAW_COLUMNS.join(", ")
        ))?;
        let rows = stmt
            .query_and_then(
                params![after_task_id, after_device_id, after_session_id, page],
                |row| {
                    let key = (
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(3)?,
                    );
                    let mut cells = Vec::with_capacity(REMOTE_TASK_SESSION_RAW_COLUMNS.len());
                    for (index, name) in REMOTE_TASK_SESSION_RAW_COLUMNS.iter().enumerate() {
                        cells.push(((*name).to_string(), super::lever_sync::cell(row, index)?));
                    }
                    Ok::<
                        ((String, String, String), Vec<(String, serde_json::Value)>),
                        rusqlite::Error,
                    >((key, cells))
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Read one dirty remote-link row directly by its composite key.
    pub fn remote_task_session_cells_for_sync(
        &self,
        task_id: &str,
        device_id: &str,
        session_id: &str,
    ) -> Result<Option<Vec<(String, serde_json::Value)>>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&format!(
            "SELECT {} FROM remote_task_sessions
             WHERE task_id = ?1 AND device_id = ?2 AND session_id = ?3",
            REMOTE_TASK_SESSION_RAW_COLUMNS.join(", ")
        ))?;
        let found = stmt
            .query_row(params![task_id, device_id, session_id], |row| {
                let mut cells = Vec::with_capacity(REMOTE_TASK_SESSION_RAW_COLUMNS.len());
                for (index, name) in REMOTE_TASK_SESSION_RAW_COLUMNS.iter().enumerate() {
                    cells.push(((*name).to_string(), super::lever_sync::cell(row, index)?));
                }
                Ok(cells)
            })
            .optional()?;
        Ok(found)
    }

    /// Land one pulled link using the same `updated_at` conflict rule as Tasks.
    pub fn apply_remote_task_session(
        &self,
        cells: &[(String, serde_json::Value)],
        pulled_updated_at: i64,
    ) -> Result<ApplyWrite, DbError> {
        let task_id = required_text(cells, "task_id")?;
        let device_id = required_text(cells, "device_id")?;
        let device_name = required_text(cells, "device_name")?;
        let session_id = required_text(cells, "session_id")?;
        let stage_slug = optional_text(cells, "stage_slug");
        let status = required_text(cells, "status")?;
        let updated_at = required_i64(cells, "updated_at")?;
        let record = remote_task_session_record_id(&RemoteTaskSessionRow {
            task_id: task_id.clone(),
            device_id: device_id.clone(),
            device_name: device_name.clone(),
            session_id: session_id.clone(),
            stage_slug: stage_slug.clone(),
            status: status.clone(),
            updated_at,
        })
        .map_err(|error| {
            DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
        })?;
        let guard = self.conn.lock().expect("db mutex poisoned");
        let parent_exists: Option<i64> = guard
            .query_row(
                "SELECT 1 FROM tasks WHERE id = ?1",
                params![task_id],
                |row| row.get(0),
            )
            .optional()?;
        if parent_exists.is_none() {
            return Ok(ApplyWrite::Parked);
        }
        let local = guard
            .query_row(
                "SELECT updated_at FROM remote_task_sessions
                 WHERE task_id = ?1 AND device_id = ?2 AND session_id = ?3",
                params![task_id, device_id, session_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        let had_local = local.is_some();
        if let Some(local_updated_at) = local {
            if pulled_updated_at < local_updated_at {
                return Ok(ApplyWrite::Conflict {
                    record_id: record,
                    local_updated_at,
                });
            }
        }
        guard.execute(
            "INSERT INTO remote_task_sessions
               (task_id, device_id, device_name, session_id, stage_slug, status, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(task_id, device_id, session_id) DO UPDATE SET
               device_name = excluded.device_name,
               stage_slug = excluded.stage_slug,
               status = excluded.status,
               updated_at = excluded.updated_at",
            params![
                task_id,
                device_id,
                device_name,
                session_id,
                stage_slug,
                status,
                updated_at
            ],
        )?;
        Ok(ApplyWrite::Written { updated: had_local })
    }

    /// Delete one remote link through its own composite key.
    pub fn delete_remote_task_session(
        &self,
        task_id: &str,
        device_id: &str,
        session_id: &str,
    ) -> Result<bool, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let tx = guard.unchecked_transaction()?;
        let deleted = tx.execute(
            "DELETE FROM remote_task_sessions
             WHERE task_id = ?1 AND device_id = ?2 AND session_id = ?3",
            params![task_id, device_id, session_id],
        )?;
        if deleted > 0 {
            let space_path: Option<String> = tx
                .query_row(
                    "SELECT space_path FROM tasks WHERE id = ?1",
                    params![task_id],
                    |row| row.get(0),
                )
                .optional()?;
            let record = crate::lever::ids::record_id(
                RecordKind::RemoteTaskSession,
                &["", task_id, device_id, session_id],
            )
            .map_err(|error| {
                DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
            })?;
            let marker = match space_path.as_deref() {
                Some(space) => LeverMarker::in_space(&record, RecordKind::RemoteTaskSession, space),
                None => LeverMarker::of(&record, RecordKind::RemoteTaskSession),
            };
            Db::mark_tombstone_in(&tx, &marker).map_err(|error| match error {
                BoardError::Sqlite(error) => DbError::Sqlite(error),
                other => DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(other))),
            })?;
        }
        tx.commit()?;
        Ok(deleted > 0)
    }

    /// Read the remote links owned by one Target device and session.
    pub fn list_remote_task_sessions_for_device_session(
        &self,
        device_id: &str,
        session_id: &str,
    ) -> Result<Vec<RemoteTaskSessionRow>, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(
            "SELECT task_id, device_id, device_name, session_id, stage_slug, status, updated_at
             FROM remote_task_sessions WHERE device_id = ?1 AND session_id = ?2",
        )?;
        let rows = stmt
            .query_map(params![device_id, session_id], remote_task_session_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Stamp one locally-owned remote link's lifecycle status.
    pub fn update_remote_task_session_status(
        &self,
        task_id: &str,
        device_id: &str,
        session_id: &str,
        status: &str,
    ) -> Result<bool, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let changed = guard.execute(
            "UPDATE remote_task_sessions
             SET status = ?4, updated_at = ?5
             WHERE task_id = ?1 AND device_id = ?2 AND session_id = ?3",
            params![task_id, device_id, session_id, status, now_ms()],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        let record = crate::lever::ids::record_id(
            RecordKind::RemoteTaskSession,
            &["", task_id, device_id, session_id],
        )
        .map_err(|error| {
            BoardError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
        })?;
        let space_path: Option<String> = guard
            .query_row(
                "SELECT space_path FROM tasks WHERE id = ?1",
                params![task_id],
                |row| row.get(0),
            )
            .optional()?;
        let marker = match space_path.as_deref() {
            Some(space) => LeverMarker::in_space(&record, RecordKind::RemoteTaskSession, space),
            None => LeverMarker::of(&record, RecordKind::RemoteTaskSession),
        };
        Db::mark_dirty_in(&guard, &marker)?;
        Ok(true)
    }

    /// Stamp every remote link for one Target Session's lifecycle event.
    ///
    /// Remote Sessions intentionally have no local `sessions` row, so this is
    /// the only durable lifecycle record available to the board. A missing row
    /// is a no-op.
    pub fn update_remote_task_session_status_by_session(
        &self,
        session_id: &str,
        status: &str,
    ) -> Result<bool, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let changed = guard.execute(
            "UPDATE remote_task_sessions
             SET status = ?2, updated_at = ?3
             WHERE session_id = ?1",
            params![session_id, status, now_ms()],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        let mut rows = guard.prepare(
            "SELECT task_id, device_id, session_id, space_path
             FROM remote_task_sessions
             JOIN tasks ON tasks.id = remote_task_sessions.task_id
             WHERE session_id = ?1",
        )?;
        let markers = rows
            .query_map([session_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (task_id, device_id, session_id, space_path) in markers {
            let record = crate::lever::ids::record_id(
                RecordKind::RemoteTaskSession,
                &["", &task_id, &device_id, &session_id],
            )
            .map_err(|error| {
                BoardError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
            })?;
            Db::mark_dirty_in(
                &guard,
                &LeverMarker::in_space(&record, RecordKind::RemoteTaskSession, &space_path),
            )?;
        }
        Ok(true)
    }

    /// Resolve a pulled link's parent Task to this machine's Space, parking when unlinked.
    pub fn local_remote_task_session_cells(
        &self,
        cells: &[(String, serde_json::Value)],
    ) -> Result<Option<Vec<(String, serde_json::Value)>>, DbError> {
        let task_id = cells
            .iter()
            .find(|(name, _)| name == "task_id")
            .and_then(|(_, value)| value.as_str());
        let Some(task_id) = task_id else {
            return Ok(Some(cells.to_vec()));
        };
        let Some(task) = self.get_task(task_id).map_err(|error| {
            DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
        })?
        else {
            return Ok(None);
        };
        let sync_key = self.space_sync_key_for(&task.space_path)?;
        let Some(sync_key) = sync_key else {
            return Ok(None);
        };
        let mut remapped: Vec<_> = cells
            .iter()
            .filter(|(name, _)| name != "space_sync_key")
            .cloned()
            .collect();
        remapped.push(("space_sync_key".to_string(), serde_json::json!(sync_key)));
        Ok(Some(remapped))
    }
}

fn remote_task_session_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RemoteTaskSessionRow> {
    Ok(RemoteTaskSessionRow {
        task_id: row.get(0)?,
        device_id: row.get(1)?,
        device_name: row.get(2)?,
        session_id: row.get(3)?,
        stage_slug: row.get(4)?,
        status: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

fn remote_task_session_record_id(row: &RemoteTaskSessionRow) -> Result<String, BoardError> {
    crate::lever::ids::record_id(
        RecordKind::RemoteTaskSession,
        &["", &row.task_id, &row.device_id, &row.session_id],
    )
    .map_err(|error| BoardError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(error))))
}

fn required_text(cells: &[(String, serde_json::Value)], name: &str) -> Result<String, DbError> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_str().map(str::to_string))
        .ok_or_else(|| missing_cell(name))
}

fn optional_text(cells: &[(String, serde_json::Value)], name: &str) -> Option<String> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_str().map(str::to_string))
}

fn required_i64(cells: &[(String, serde_json::Value)], name: &str) -> Result<i64, DbError> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_i64())
        .ok_or_else(|| missing_cell(name))
}

fn missing_cell(name: &str) -> DbError {
    DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(
        std::io::Error::other(format!("the pulled record carries no usable `{name}` cell")),
    )))
}
