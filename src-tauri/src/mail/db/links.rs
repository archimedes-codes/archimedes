//! Space Links and Space Mail Rules queries.

use rusqlite::{params, Connection, OptionalExtension};

use crate::mail::db::rows::read_link_row;
use crate::mail::db::{db_err, link_source_to_str, link_state_to_str, MailDb};
use crate::mail::error::MailError;
use crate::mail::types::{MailSpaceLink, MailSpaceLinkState, SpaceMailRule};

impl MailDb {
    /// Inserts or updates a `Suggested` link for `(account_id, thread_id, space_path)`.
    /// NEVER overwrites an existing link whose state is `Confirmed` or `Dismissed`.
    /// Returns `true` if a row was inserted or updated, `false` if preserved.
    pub fn upsert_suggested_link(&self, link: &MailSpaceLink) -> Result<bool, MailError> {
        let conn = self.lock_conn();
        let changed = conn
            .execute(
                "INSERT INTO mail_space_links (
                    id, account_id, thread_id, space_path, task_id, state, source,
                    reason, confidence, updated_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, 'suggested', ?6, ?7, ?8, ?9)
                 ON CONFLICT(account_id, thread_id, space_path) DO UPDATE SET
                    task_id = excluded.task_id,
                    source = excluded.source,
                    reason = excluded.reason,
                    confidence = excluded.confidence,
                    updated_at_ms = excluded.updated_at_ms
                 WHERE mail_space_links.state NOT IN ('confirmed', 'dismissed')",
                params![
                    link.id,
                    link.account_id,
                    link.thread_id,
                    link.space_path,
                    link.task_id,
                    link_source_to_str(link.source),
                    link.reason,
                    f64::from(link.confidence),
                    link.updated_at_ms,
                ],
            )
            .map_err(db_err)?;
        Ok(changed > 0)
    }

    pub fn set_link_state(
        &self,
        link_id: &str,
        state: MailSpaceLinkState,
        updated_at_ms: i64,
    ) -> Result<bool, MailError> {
        let conn = self.lock_conn();
        let changed = conn
            .execute(
                "UPDATE mail_space_links
                 SET state = ?2, updated_at_ms = ?3
                 WHERE id = ?1",
                params![link_id, link_state_to_str(state), updated_at_ms],
            )
            .map_err(db_err)?;
        Ok(changed > 0)
    }

    pub fn get_link_by_id(&self, link_id: &str) -> Result<Option<MailSpaceLink>, MailError> {
        let conn = self.lock_conn();
        get_link_by_id_conn(&conn, link_id)
    }

    /// Reassigns an existing Space Link to `new_space_path` with the requested
    /// `state` inside a single transaction. If `new_space_path` differs from
    /// the original Space, the old link is marked `dismissed` (preventing
    /// Tier-1 heuristics from re-suggesting it) and a manual link for the new
    /// Space is upserted cleanly.
    pub fn reassign_link_space(
        &self,
        link_id: &str,
        new_space_path: &str,
        state: MailSpaceLinkState,
        updated_at_ms: i64,
    ) -> Result<Option<MailSpaceLink>, MailError> {
        let mut conn = self.lock_conn();
        let tx = conn.transaction().map_err(db_err)?;
        let Some(existing) = get_link_by_id_conn(&tx, link_id)? else {
            return Ok(None);
        };
        let state_str = link_state_to_str(state);

        if existing.space_path == new_space_path {
            tx.execute(
                "UPDATE mail_space_links
                 SET state = ?2, source = 'manual', updated_at_ms = ?3
                 WHERE id = ?1",
                params![link_id, state_str, updated_at_ms],
            )
            .map_err(db_err)?;
            let updated = get_link_by_id_conn(&tx, link_id)?;
            tx.commit().map_err(db_err)?;
            return Ok(updated);
        }

        tx.execute(
            "UPDATE mail_space_links
             SET state = 'dismissed', updated_at_ms = ?2
             WHERE id = ?1",
            params![link_id, updated_at_ms],
        )
        .map_err(db_err)?;

        let new_id = format!("lnk_{}", uuid::Uuid::new_v4().simple());
        tx.execute(
            "INSERT INTO mail_space_links (
                id, account_id, thread_id, space_path, task_id, state, source,
                reason, confidence, updated_at_ms
             ) VALUES (?1, ?2, ?3, ?4, NULL, ?5, 'manual', 'Linked manually', 1.0, ?6)
             ON CONFLICT(account_id, thread_id, space_path) DO UPDATE SET
                state = excluded.state,
                source = 'manual',
                reason = excluded.reason,
                confidence = excluded.confidence,
                updated_at_ms = excluded.updated_at_ms",
            params![
                new_id,
                existing.account_id,
                existing.thread_id,
                new_space_path,
                state_str,
                updated_at_ms,
            ],
        )
        .map_err(db_err)?;

        let row = tx
            .query_row(
                "SELECT id, account_id, thread_id, space_path, task_id, state, source,
                        reason, confidence, updated_at_ms
                 FROM mail_space_links
                 WHERE account_id = ?1 AND thread_id = ?2 AND space_path = ?3",
                params![existing.account_id, existing.thread_id, new_space_path],
                read_link_row,
            )
            .optional()
            .map_err(db_err)?
            .transpose()?;

        tx.commit().map_err(db_err)?;
        Ok(row)
    }

    /// Inserts or updates a `Confirmed` link created by an explicit user-taught
    /// `SpaceMailRule`. Never overrides an existing `Dismissed` link (so
    /// unlinking/dismissing a thread stays respected) and never downgrades an
    /// existing `Confirmed` manual link.
    pub fn upsert_rule_confirmed_link(&self, link: &MailSpaceLink) -> Result<bool, MailError> {
        let conn = self.lock_conn();
        let changed = conn
            .execute(
                "INSERT INTO mail_space_links (
                    id, account_id, thread_id, space_path, task_id, state, source,
                    reason, confidence, updated_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, 'confirmed', ?6, ?7, ?8, ?9)
                 ON CONFLICT(account_id, thread_id, space_path) DO UPDATE SET
                    task_id = COALESCE(excluded.task_id, mail_space_links.task_id),
                    state = 'confirmed',
                    source = excluded.source,
                    reason = excluded.reason,
                    confidence = excluded.confidence,
                    updated_at_ms = excluded.updated_at_ms
                 WHERE mail_space_links.state NOT IN ('confirmed', 'dismissed')",
                params![
                    link.id,
                    link.account_id,
                    link.thread_id,
                    link.space_path,
                    link.task_id,
                    link_source_to_str(link.source),
                    link.reason,
                    f64::from(link.confidence),
                    link.updated_at_ms,
                ],
            )
            .map_err(db_err)?;
        Ok(changed > 0)
    }

    pub fn upsert_confirmed_link(&self, link: &MailSpaceLink) -> Result<(), MailError> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO mail_space_links (
                id, account_id, thread_id, space_path, task_id, state, source,
                reason, confidence, updated_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, 'confirmed', ?6, ?7, ?8, ?9)
             ON CONFLICT(account_id, thread_id, space_path) DO UPDATE SET
                task_id = COALESCE(excluded.task_id, mail_space_links.task_id),
                state = 'confirmed',
                source = excluded.source,
                reason = excluded.reason,
                confidence = excluded.confidence,
                updated_at_ms = excluded.updated_at_ms",
            params![
                link.id,
                link.account_id,
                link.thread_id,
                link.space_path,
                link.task_id,
                link_source_to_str(link.source),
                link.reason,
                f64::from(link.confidence),
                link.updated_at_ms,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn list_links_for_thread(
        &self,
        account_id: &str,
        thread_id: &str,
    ) -> Result<Vec<MailSpaceLink>, MailError> {
        let conn = self.lock_conn();
        list_links_for_thread_conn(&conn, account_id, thread_id)
    }

    pub fn list_links_for_space(
        &self,
        space_path: &str,
        include_dismissed: bool,
    ) -> Result<Vec<MailSpaceLink>, MailError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare(
                "SELECT id, account_id, thread_id, space_path, task_id, state, source,
                        reason, confidence, updated_at_ms
                 FROM mail_space_links
                 WHERE space_path = ?1
                   AND (?2 = 1 OR state != 'dismissed')
                 ORDER BY updated_at_ms DESC, id ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(
                params![space_path, i64::from(include_dismissed)],
                read_link_row,
            )
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        rows.into_iter().collect()
    }

    pub fn list_links_for_task(&self, task_id: &str) -> Result<Vec<MailSpaceLink>, MailError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare(
                "SELECT id, account_id, thread_id, space_path, task_id, state, source,
                        reason, confidence, updated_at_ms
                 FROM mail_space_links
                 WHERE task_id = ?1 AND state != 'dismissed'
                 ORDER BY updated_at_ms DESC, id ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![task_id], read_link_row)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        rows.into_iter().collect()
    }

    pub fn list_space_rules(
        &self,
        space_path: Option<&str>,
    ) -> Result<Vec<SpaceMailRule>, MailError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare(
                "SELECT id, space_path, pattern_type, pattern, created_at_ms
                 FROM space_mail_rules
                 WHERE (?1 IS NULL OR space_path = ?1)
                 ORDER BY created_at_ms ASC, id ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![space_path], |row| {
                Ok(SpaceMailRule {
                    id: row.get(0)?,
                    space_path: row.get(1)?,
                    pattern_type: row.get(2)?,
                    pattern: row.get(3)?,
                    created_at_ms: row.get(4)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn save_space_rule(&self, rule: &SpaceMailRule) -> Result<(), MailError> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO space_mail_rules (id, space_path, pattern_type, pattern, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                space_path = excluded.space_path,
                pattern_type = excluded.pattern_type,
                pattern = excluded.pattern",
            params![
                rule.id,
                rule.space_path,
                rule.pattern_type,
                rule.pattern,
                rule.created_at_ms,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn delete_space_rule(&self, rule_id: &str) -> Result<bool, MailError> {
        let conn = self.lock_conn();
        let deleted = conn
            .execute(
                "DELETE FROM space_mail_rules WHERE id = ?1",
                params![rule_id],
            )
            .map_err(db_err)?;
        Ok(deleted > 0)
    }
}

pub(super) fn list_links_for_thread_conn(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
) -> Result<Vec<MailSpaceLink>, MailError> {
    let mut stmt = conn
        .prepare(
            "SELECT id, account_id, thread_id, space_path, task_id, state, source,
                    reason, confidence, updated_at_ms
             FROM mail_space_links
             WHERE account_id = ?1 AND thread_id = ?2
             ORDER BY updated_at_ms DESC, id ASC",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![account_id, thread_id], read_link_row)
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    rows.into_iter().collect()
}

fn get_link_by_id_conn(
    conn: &Connection,
    link_id: &str,
) -> Result<Option<MailSpaceLink>, MailError> {
    conn.query_row(
        "SELECT id, account_id, thread_id, space_path, task_id, state, source,
                reason, confidence, updated_at_ms
         FROM mail_space_links
         WHERE id = ?1",
        params![link_id],
        read_link_row,
    )
    .optional()
    .map_err(db_err)?
    .transpose()
}
