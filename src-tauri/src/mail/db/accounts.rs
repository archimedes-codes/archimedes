//! Accounts, identities, sync state, and settings queries.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::mail::db::rows::read_account_row;
use crate::mail::db::{auth_kind_to_str, db_err, now_ms, provider_to_str, status_to_str, MailDb};
use crate::mail::error::MailError;
use crate::mail::types::{
    AccountSyncStatus, EmailAddress, MailAccount, MailIdentity, MailSettings,
};

const SETTINGS_KEY: &str = "mail_settings";

/// Persisted incremental sync tokens for an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailSyncState {
    pub account_id: String,
    pub mailbox_state: String,
    pub thread_state: String,
    pub email_state: String,
    pub updated_at_ms: i64,
}

impl MailDb {
    pub fn upsert_account(&self, account: &MailAccount) -> Result<(), MailError> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO mail_accounts (
                id, provider, auth_kind, email, display_name, jmap_account_id,
                status, last_error, last_synced_at, credential_backend, created_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                provider = excluded.provider,
                auth_kind = excluded.auth_kind,
                email = excluded.email,
                display_name = excluded.display_name,
                jmap_account_id = excluded.jmap_account_id,
                status = excluded.status,
                last_error = excluded.last_error,
                last_synced_at = excluded.last_synced_at,
                credential_backend = excluded.credential_backend",
            params![
                account.id,
                provider_to_str(account.provider),
                auth_kind_to_str(account.auth_kind),
                account.email,
                account.display_name,
                account.jmap_account_id,
                status_to_str(account.status),
                account.last_error,
                account.last_synced_at,
                account.credential_backend,
                now_ms(),
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn get_account(&self, account_id: &str) -> Result<Option<MailAccount>, MailError> {
        let conn = self.lock_conn();
        let row = conn
            .query_row(
                "SELECT id, provider, auth_kind, email, display_name, jmap_account_id,
                        status, last_error, last_synced_at, credential_backend
                 FROM mail_accounts WHERE id = ?1",
                params![account_id],
                read_account_row,
            )
            .optional()
            .map_err(db_err)?;
        row.transpose()
    }

    pub fn set_account_session_url(
        &self,
        account_id: &str,
        session_url: &str,
    ) -> Result<(), MailError> {
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE mail_accounts SET session_url = ?2 WHERE id = ?1",
            params![account_id, session_url],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn get_account_session_url(&self, account_id: &str) -> Result<Option<String>, MailError> {
        let conn = self.lock_conn();
        let raw: Option<Option<String>> = conn
            .query_row(
                "SELECT session_url FROM mail_accounts WHERE id = ?1",
                params![account_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(raw.flatten().filter(|u| !u.trim().is_empty()))
    }

    pub fn list_accounts(&self) -> Result<Vec<MailAccount>, MailError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare(
                "SELECT id, provider, auth_kind, email, display_name, jmap_account_id,
                        status, last_error, last_synced_at, credential_backend
                 FROM mail_accounts
                 ORDER BY created_at_ms ASC, id ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], read_account_row)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        rows.into_iter().collect()
    }

    pub fn update_account_status(
        &self,
        account_id: &str,
        status: AccountSyncStatus,
        last_error: Option<&str>,
        last_synced_at: Option<i64>,
    ) -> Result<(), MailError> {
        let conn = self.lock_conn();
        let changed = conn
            .execute(
                "UPDATE mail_accounts
                 SET status = ?2,
                     last_error = ?3,
                     last_synced_at = COALESCE(?4, last_synced_at)
                 WHERE id = ?1",
                params![
                    account_id,
                    status_to_str(status),
                    last_error,
                    last_synced_at
                ],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Err(MailError::NotFound(format!(
                "mail account `{account_id}` not found"
            )));
        }
        Ok(())
    }

    pub fn delete_account(&self, account_id: &str) -> Result<bool, MailError> {
        let mut conn = self.lock_conn();
        let tx = conn.transaction().map_err(db_err)?;
        tx.execute(
            "DELETE FROM mail_messages_fts WHERE account_id = ?1",
            params![account_id],
        )
        .map_err(db_err)?;
        let deleted = tx
            .execute(
                "DELETE FROM mail_accounts WHERE id = ?1",
                params![account_id],
            )
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(deleted > 0)
    }

    pub fn replace_identities(
        &self,
        account_id: &str,
        identities: &[MailIdentity],
    ) -> Result<(), MailError> {
        let mut conn = self.lock_conn();
        let tx = conn.transaction().map_err(db_err)?;
        tx.execute(
            "DELETE FROM mail_identities WHERE account_id = ?1",
            params![account_id],
        )
        .map_err(db_err)?;
        for identity in identities {
            let reply_to_json = serde_json::to_string(&identity.reply_to).map_err(db_err)?;
            tx.execute(
                "INSERT INTO mail_identities (
                    id, account_id, name, email, reply_to, text_signature, html_signature, may_delete
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    identity.id,
                    account_id,
                    identity.name,
                    identity.email,
                    reply_to_json,
                    identity.text_signature,
                    identity.html_signature,
                    i64::from(identity.may_delete),
                ],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn list_identities(&self, account_id: &str) -> Result<Vec<MailIdentity>, MailError> {
        let conn = self.lock_conn();
        let mut stmt = conn
            .prepare(
                "SELECT id, account_id, name, email, reply_to, text_signature, html_signature, may_delete
                 FROM mail_identities
                 WHERE account_id = ?1
                 ORDER BY email ASC, id ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![account_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;

        rows.into_iter()
            .map(
                |(id, acc_id, name, email, reply_to_json, text_sig, html_sig, may_del)| {
                    let reply_to: Vec<EmailAddress> =
                        serde_json::from_str(&reply_to_json).map_err(db_err)?;
                    Ok(MailIdentity {
                        id,
                        account_id: acc_id,
                        name,
                        email,
                        reply_to,
                        text_signature: text_sig,
                        html_signature: html_sig,
                        may_delete: may_del != 0,
                    })
                },
            )
            .collect()
    }

    pub fn get_sync_state(&self, account_id: &str) -> Result<Option<MailSyncState>, MailError> {
        let conn = self.lock_conn();
        conn.query_row(
            "SELECT account_id, mailbox_state, thread_state, email_state, updated_at_ms
             FROM mail_sync_state WHERE account_id = ?1",
            params![account_id],
            |row| {
                Ok(MailSyncState {
                    account_id: row.get(0)?,
                    mailbox_state: row.get(1)?,
                    thread_state: row.get(2)?,
                    email_state: row.get(3)?,
                    updated_at_ms: row.get(4)?,
                })
            },
        )
        .optional()
        .map_err(db_err)
    }

    pub fn set_sync_state(&self, state: &MailSyncState) -> Result<(), MailError> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO mail_sync_state (
                account_id, mailbox_state, thread_state, email_state, updated_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(account_id) DO UPDATE SET
                mailbox_state = excluded.mailbox_state,
                thread_state = excluded.thread_state,
                email_state = excluded.email_state,
                updated_at_ms = excluded.updated_at_ms",
            params![
                state.account_id,
                state.mailbox_state,
                state.thread_state,
                state.email_state,
                state.updated_at_ms,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn get_settings(&self) -> Result<MailSettings, MailError> {
        let conn = self.lock_conn();
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM mail_settings WHERE key = ?1",
                params![SETTINGS_KEY],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)?;
        match raw {
            Some(json) => serde_json::from_str(&json).map_err(db_err),
            None => Ok(MailSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &MailSettings) -> Result<(), MailError> {
        let json = serde_json::to_string(settings).map_err(db_err)?;
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO mail_settings (key, value_json) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            params![SETTINGS_KEY, json],
        )
        .map_err(db_err)?;
        Ok(())
    }
}
