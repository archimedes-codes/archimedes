//! Crash-safe SQLite Outbox queries powering Undo Send.

use rusqlite::{params, OptionalExtension};

use crate::mail::db::rows::read_outbox_row;
use crate::mail::db::{db_err, outbox_status_to_str, MailDb};
use crate::mail::error::MailError;
use crate::mail::types::OutboxEntry;

impl MailDb {
    pub fn enqueue_outbox(&self, entry: &OutboxEntry) -> Result<(), MailError> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO mail_outbox (
                id, account_id, draft_email_id, identity_id, subject, to_summary,
                send_at_ms, status, attempts, last_error, created_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                entry.id,
                entry.account_id,
                entry.draft_email_id,
                entry.identity_id,
                entry.subject,
                entry.to_summary,
                entry.send_at_ms,
                outbox_status_to_str(entry.status),
                entry.attempts,
                entry.last_error,
                entry.created_at_ms,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    /// Atomically transitions a `Queued` outbox entry to `Cancelled`. Returns
    /// `true` iff the entry was still `Queued` and is now cancelled.
    pub fn cancel_outbox(&self, id: &str) -> Result<bool, MailError> {
        let conn = self.lock_conn();
        let changed = conn
            .execute(
                "UPDATE mail_outbox
                 SET status = 'cancelled'
                 WHERE id = ?1 AND status = 'queued'",
                params![id],
            )
            .map_err(db_err)?;
        Ok(changed > 0)
    }

    pub fn due_outbox_entries(&self, now_ms: i64) -> Result<Vec<OutboxEntry>, MailError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare(
                "SELECT id, account_id, draft_email_id, identity_id, subject, to_summary,
                        send_at_ms, status, attempts, last_error, created_at_ms
                 FROM mail_outbox
                 WHERE status = 'queued' AND send_at_ms <= ?1
                 ORDER BY send_at_ms ASC, created_at_ms ASC, id ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![now_ms], read_outbox_row)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        rows.into_iter().collect()
    }

    /// Atomically claims a `Queued` entry for sending (`Queued -> Sending`,
    /// incrementing `attempts`). Returns `false` if already cancelled or claimed.
    pub fn mark_outbox_sending(&self, id: &str) -> Result<bool, MailError> {
        let conn = self.lock_conn();
        let changed = conn
            .execute(
                "UPDATE mail_outbox
                 SET status = 'sending', attempts = attempts + 1
                 WHERE id = ?1 AND status = 'queued'",
                params![id],
            )
            .map_err(db_err)?;
        Ok(changed > 0)
    }

    pub fn mark_outbox_sent(&self, id: &str) -> Result<(), MailError> {
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE mail_outbox SET status = 'sent', last_error = NULL WHERE id = ?1",
            params![id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn mark_outbox_failed(&self, id: &str, error: &str) -> Result<(), MailError> {
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE mail_outbox SET status = 'failed', last_error = ?2 WHERE id = ?1",
            params![id, error],
        )
        .map_err(db_err)?;
        Ok(())
    }

    /// Re-queues a `Sending` entry after a transient failure with a deferred
    /// `send_at_ms` backoff deadline.
    pub fn requeue_outbox_with_backoff(
        &self,
        id: &str,
        next_send_at_ms: i64,
        error: &str,
    ) -> Result<(), MailError> {
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE mail_outbox
             SET status = 'queued', send_at_ms = ?2, last_error = ?3
             WHERE id = ?1 AND status = 'sending'",
            params![id, next_send_at_ms, error],
        )
        .map_err(db_err)?;
        Ok(())
    }

    /// Recovers outbox rows stranded in `sending` across a crash/restart by
    /// marking them `failed` (never auto-resubmitting ambiguous sends).
    pub fn recover_stuck_sending_outbox(&self) -> Result<Vec<OutboxEntry>, MailError> {
        const MSG: &str = "interrupted while sending; check Sent before retrying";
        let mut conn = self.lock_conn();
        let tx = conn.transaction().map_err(db_err)?;
        let stuck_ids: Vec<String> = {
            let mut stmt = tx
                .prepare("SELECT id FROM mail_outbox WHERE status = 'sending'")
                .map_err(db_err)?;
            let mapped = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            mapped
        };
        if stuck_ids.is_empty() {
            return Ok(Vec::new());
        }
        tx.execute(
            "UPDATE mail_outbox SET status = 'failed', last_error = ?1 WHERE status = 'sending'",
            params![MSG],
        )
        .map_err(db_err)?;
        let mut recovered = Vec::with_capacity(stuck_ids.len());
        for id in &stuck_ids {
            let row = tx
                .query_row(
                    "SELECT id, account_id, draft_email_id, identity_id, subject, to_summary,
                            send_at_ms, status, attempts, last_error, created_at_ms
                     FROM mail_outbox WHERE id = ?1",
                    params![id],
                    read_outbox_row,
                )
                .optional()
                .map_err(db_err)?;
            if let Some(entry) = row.transpose()? {
                recovered.push(entry);
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(recovered)
    }

    pub fn list_active_outbox(
        &self,
        account_id: Option<&str>,
    ) -> Result<Vec<OutboxEntry>, MailError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare(
                "SELECT id, account_id, draft_email_id, identity_id, subject, to_summary,
                        send_at_ms, status, attempts, last_error, created_at_ms
                 FROM mail_outbox
                 WHERE status IN ('queued', 'sending', 'failed')
                   AND (?1 IS NULL OR account_id = ?1)
                 ORDER BY created_at_ms DESC, id ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![account_id], read_outbox_row)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        rows.into_iter().collect()
    }

    pub fn get_outbox_entry(&self, id: &str) -> Result<Option<OutboxEntry>, MailError> {
        let conn = self.lock_conn();
        let row = conn
            .query_row(
                "SELECT id, account_id, draft_email_id, identity_id, subject, to_summary,
                        send_at_ms, status, attempts, last_error, created_at_ms
                 FROM mail_outbox WHERE id = ?1",
                params![id],
                read_outbox_row,
            )
            .optional()
            .map_err(db_err)?;
        row.transpose()
    }
}
