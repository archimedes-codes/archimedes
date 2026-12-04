//! Mail agent session records and blob LRU cache metadata queries.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::mail::db::{db_err, now_ms, MailDb};
use crate::mail::error::MailError;

/// Persisted mapping between a Mail thread and an agent session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailSessionRecord {
    pub session_id: String,
    pub account_id: String,
    pub thread_id: String,
    pub kind: String,
    pub created_at_ms: i64,
}

/// Locally cached attachment/inline blob metadata tracked for LRU eviction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailBlobRecord {
    pub account_id: String,
    pub blob_id: String,
    pub file_path: PathBuf,
    pub size_bytes: u64,
    pub last_accessed_ms: i64,
}

impl MailDb {
    pub fn record_mail_session(
        &self,
        session_id: &str,
        account_id: &str,
        thread_id: &str,
        kind: &str,
    ) -> Result<(), MailError> {
        if kind != "mail_sidecar" && kind != "space_handoff" {
            return Err(MailError::InvalidInput(format!(
                "invalid mail session kind `{kind}`"
            )));
        }
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO mail_sessions (session_id, account_id, thread_id, kind, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(session_id) DO UPDATE SET
                account_id = excluded.account_id,
                thread_id = excluded.thread_id,
                kind = excluded.kind",
            params![session_id, account_id, thread_id, kind, now_ms()],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn list_mail_sessions(
        &self,
        account_id: Option<&str>,
        thread_id: Option<&str>,
    ) -> Result<Vec<MailSessionRecord>, MailError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare(
                "SELECT session_id, account_id, thread_id, kind, created_at_ms
                 FROM mail_sessions
                 WHERE (?1 IS NULL OR account_id = ?1)
                   AND (?2 IS NULL OR thread_id = ?2)
                 ORDER BY created_at_ms DESC, session_id ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![account_id, thread_id], |row| {
                Ok(MailSessionRecord {
                    session_id: row.get(0)?,
                    account_id: row.get(1)?,
                    thread_id: row.get(2)?,
                    kind: row.get(3)?,
                    created_at_ms: row.get(4)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn mail_sidecar_session_ids(&self) -> Result<HashSet<String>, MailError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare("SELECT session_id FROM mail_sessions WHERE kind = 'mail_sidecar'")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(db_err)?
            .collect::<Result<HashSet<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn get_blob(
        &self,
        account_id: &str,
        blob_id: &str,
    ) -> Result<Option<MailBlobRecord>, MailError> {
        let conn = self.lock_conn();
        conn.query_row(
            "SELECT account_id, blob_id, file_path, size_bytes, last_accessed_ms
             FROM mail_blobs
             WHERE account_id = ?1 AND blob_id = ?2",
            params![account_id, blob_id],
            |row| {
                Ok(MailBlobRecord {
                    account_id: row.get(0)?,
                    blob_id: row.get(1)?,
                    file_path: PathBuf::from(row.get::<_, String>(2)?),
                    size_bytes: row.get::<_, i64>(3)?.max(0) as u64,
                    last_accessed_ms: row.get(4)?,
                })
            },
        )
        .optional()
        .map_err(db_err)
    }

    pub fn touch_blob(
        &self,
        account_id: &str,
        blob_id: &str,
        file_path: &Path,
        size_bytes: u64,
        accessed_at_ms: i64,
    ) -> Result<(), MailError> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO mail_blobs (account_id, blob_id, file_path, size_bytes, last_accessed_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(account_id, blob_id) DO UPDATE SET
                file_path = excluded.file_path,
                size_bytes = excluded.size_bytes,
                last_accessed_ms = excluded.last_accessed_ms",
            params![
                account_id,
                blob_id,
                file_path.to_string_lossy().as_ref(),
                size_bytes as i64,
                accessed_at_ms,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    /// Evicts least-recently-used blob entries until total tracked bytes are
    /// `<= max_bytes`, returning the evicted file paths for caller cleanup.
    pub fn evict_blobs_to_cap(&self, max_bytes: u64) -> Result<Vec<PathBuf>, MailError> {
        self.evict_blobs_to_cap_excluding(max_bytes, None)
    }

    /// Evicts least-recently-used blob entries until total tracked bytes are
    /// `<= max_bytes`, optionally exempting one `(account_id, blob_id)` entry
    /// (e.g. a freshly written blob) from immediate eviction.
    pub fn evict_blobs_to_cap_excluding(
        &self,
        max_bytes: u64,
        keep: Option<(&str, &str)>,
    ) -> Result<Vec<PathBuf>, MailError> {
        let mut conn = self.lock_conn();
        let tx = conn.transaction().map_err(db_err)?;
        let rows: Vec<(String, String, String, u64)> = {
            let mut stmt = tx
                .prepare(
                    "SELECT account_id, blob_id, file_path, size_bytes
                     FROM mail_blobs
                     ORDER BY last_accessed_ms ASC, account_id ASC, blob_id ASC",
                )
                .map_err(db_err)?;
            let mapped = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?.max(0) as u64,
                    ))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            mapped
        };

        let mut total: u64 = rows.iter().map(|r| r.3).sum();
        let mut evicted = Vec::new();

        for (account_id, blob_id, file_path, size_bytes) in rows {
            if total <= max_bytes {
                break;
            }
            if keep == Some((account_id.as_str(), blob_id.as_str())) {
                continue;
            }
            tx.execute(
                "DELETE FROM mail_blobs WHERE account_id = ?1 AND blob_id = ?2",
                params![account_id, blob_id],
            )
            .map_err(db_err)?;
            total = total.saturating_sub(size_bytes);
            evicted.push(PathBuf::from(file_path));
        }

        tx.commit().map_err(db_err)?;
        Ok(evicted)
    }
}
