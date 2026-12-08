//! Shared fixtures for the `mail::tests` test tree — ADR 0113's one non-mirror
//! child, and the same admission rule `storage/db/tests/support.rs` states: **an
//! item lives here because MORE THAN ONE subject child reads it**, counting
//! CONSUMERS (children), not call sites.
//!
//! Every item below has TWO consuming children:
//!
//!   * [`seed_mail_account_and_thread`] — one account plus one thread. Read by
//!     [`super::reads`] (the two Tier-1 matching children) and by
//!     [`super::service`] (ingest, thread open, the taught-rule and the
//!     canonicalize/spylink precedence guards);
//!   * [`seed_space_with_task`] — a registered Space with a task ladder. Read by
//!     [`super::reads`]' snapshot child and by [`super::service`];
//!   * [`NoopSink`] — the `EventSink` every `MailService` in this tree is built
//!     with, because the assertions read the database and the returned values and
//!     nothing listens on the event sink. Consumed by [`super::service`] directly
//!     and by [`super::reads`] through its `seed_mail_account_and_thread` calls;
//!   * [`StubSyncProvider`] — the canned `MailProvider` a delta sync drives.
//!
//! `StubSyncProvider` is here for having two CONSUMING children (`service`'s two
//! async tests both drive it), which is this file's rule; its `capabilities()`
//! table names the features the fake answers to, and it answers the rest with
//! `Protocol("unused")` rather than inventing behaviour.

use async_trait::async_trait;
use futures_util::stream::BoxStream;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::agent::EventSink;
use crate::mail::db::MailDb;
use crate::mail::error::MailError;
use crate::mail::provider::{ChangeSignal, MailProvider, SyncChangesOutcome, SyncDelta};
use crate::mail::types::{
    AccountSyncStatus, AuthKind, DiscoveredAccount, DraftInput, EmailAddress, MailAccount,
    MailMessage, MailMutation, MailThreadDetail, Mailbox, ProviderCapabilities, ProviderKind,
    RawMailMessage, SavedDraft, SearchHit, SmartCategory,
};
use crate::storage::{Db, MoveAuthor};
use std::path::Path;

/// The `EventSink` a `MailService` test needs: it emits nothing, because the
/// assertions read the database and the returned values, not the event log.
pub(super) struct NoopSink;
impl EventSink for NoopSink {
    fn emit(&self, _event: &str, _payload: Value) {}
}

pub(super) struct StubSyncProvider {
    pub(super) delta: SyncDelta,
}

#[async_trait]
impl MailProvider for StubSyncProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            server_threads: true,
            delta_sync: true,
            push_events: false,
            search_snippets: true,
            identities: true,
            can_submit: true,
            batch_mutations: true,
        }
    }

    async fn discover(&self) -> Result<DiscoveredAccount, MailError> {
        Err(MailError::Protocol("unused".into()))
    }

    async fn sync_mailboxes(&self) -> Result<(String, Vec<Mailbox>), MailError> {
        Ok(("m0".into(), Vec::new()))
    }

    async fn bootstrap_sync(
        &self,
        _since_ms: i64,
        _max_threads: u32,
    ) -> Result<SyncDelta, MailError> {
        Ok(self.delta.clone())
    }

    async fn sync_changes(
        &self,
        _mailbox_state: &str,
        _thread_state: &str,
        _email_state: &str,
    ) -> Result<SyncChangesOutcome, MailError> {
        Ok(SyncChangesOutcome::Delta(self.delta.clone()))
    }

    async fn fetch_thread(&self, _thread_id: &str) -> Result<Vec<RawMailMessage>, MailError> {
        Ok(Vec::new())
    }

    async fn fetch_emails(&self, _ids: &[String]) -> Result<Vec<RawMailMessage>, MailError> {
        Ok(Vec::new())
    }

    async fn search(
        &self,
        _query: &str,
        _mailbox_id: Option<&str>,
        _limit: u32,
    ) -> Result<Vec<SearchHit>, MailError> {
        Ok(Vec::new())
    }

    async fn apply_mutations(
        &self,
        _email_ids: &[String],
        _mutation: &MailMutation,
    ) -> Result<(), MailError> {
        Ok(())
    }

    async fn save_draft(&self, _draft: &DraftInput) -> Result<SavedDraft, MailError> {
        Err(MailError::Protocol("unused".into()))
    }

    async fn delete_draft(&self, _email_id: &str) -> Result<(), MailError> {
        Err(MailError::Protocol("unused".into()))
    }

    async fn submit_draft(
        &self,
        _draft_email_id: &str,
        _identity_id: &str,
    ) -> Result<String, MailError> {
        Err(MailError::Protocol("unused".into()))
    }

    async fn upload_blob(&self, _mime_type: &str, _bytes: Vec<u8>) -> Result<String, MailError> {
        Err(MailError::Protocol("unused".into()))
    }

    async fn download_blob(&self, _blob_id: &str, _name: &str) -> Result<Vec<u8>, MailError> {
        Err(MailError::Protocol("unused".into()))
    }

    async fn subscribe_changes(
        &self,
        _cancel: CancellationToken,
    ) -> Result<Option<BoxStream<'static, ChangeSignal>>, MailError> {
        Ok(None)
    }
}

pub(super) fn seed_mail_account_and_thread(
    mail_db: &MailDb,
    thread_id: &str,
    from_email: &str,
    subject: &str,
    body: &str,
) -> MailThreadDetail {
    mail_db
        .upsert_account(&MailAccount {
            id: "acc_1".into(),
            provider: ProviderKind::FastmailJmap,
            auth_kind: AuthKind::ApiToken,
            email: "dev@example.com".into(),
            display_name: Some("Dev".into()),
            jmap_account_id: Some("u1".into()),
            status: AccountSyncStatus::Idle,
            last_error: None,
            last_synced_at: None,
            credential_backend: "file".into(),
        })
        .unwrap();
    mail_db
        .upsert_messages_and_rebuild_threads(
            "acc_1",
            &[MailMessage {
                id: format!("msg_{thread_id}"),
                account_id: "acc_1".into(),
                thread_id: thread_id.into(),
                mailbox_ids: vec!["mb_inbox".into()],
                from: vec![EmailAddress {
                    name: Some("Sender".into()),
                    email: from_email.into(),
                }],
                to: vec![EmailAddress {
                    name: None,
                    email: "dev@example.com".into(),
                }],
                cc: vec![],
                bcc: vec![],
                reply_to: vec![],
                subject: subject.into(),
                received_at: 1_700_000_000_000,
                sent_at: None,
                preview: body.chars().take(120).collect(),
                text_body: Some(body.into()),
                html_body_sanitized: None,
                has_remote_images: false,
                is_seen: false,
                is_flagged: false,
                is_draft: false,
                smart_category: SmartCategory::People,
                auth_results: None,
                list_unsubscribe: None,
                message_id: None,
                in_reply_to: vec![],
                references: vec![],
                attachments: vec![],
            }],
        )
        .unwrap();
    mail_db.get_thread("acc_1", thread_id).unwrap().unwrap()
}

/// Registers `dir` as a Space and builds a Task ladder in it, returning the
/// Space's stored path and the ladder's last Task.
///
/// `task_number_target` is the point of the second argument: Tasks are numbered
/// per Space, and a caller that wants task `#42` to EXIST has to create 42 of them
/// and archive the first 41, because Tier-1's repo+number rule matches the number
/// against ACTIVE tasks only. That is why the ladder is here rather than inline in
/// the one test that needs a high number — both subject children seed Spaces
/// through it.
pub(super) fn seed_space_with_task(
    db: &Db,
    dir: &Path,
    git_config: Option<&str>,
    task_title: &str,
    task_number_target: i64,
) -> (String, crate::storage::TaskRow) {
    std::fs::create_dir_all(dir).unwrap();
    if let Some(cfg) = git_config {
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git").join("config"), cfg).unwrap();
    }
    let canonical = std::fs::canonicalize(dir).unwrap();
    let space_path = canonical.to_string_lossy().to_string();
    db.upsert_space(&space_path, false).unwrap();

    let mut last_task = None;
    for i in 1..=task_number_target {
        let title = if i == task_number_target {
            task_title.to_string()
        } else {
            format!("Placeholder item {i}")
        };
        let task = db
            .create_task(&space_path, &title, None, Some("backlog"))
            .unwrap();
        if i < task_number_target {
            db.move_task(&space_path, &task.id, "archive", MoveAuthor::Person)
                .unwrap();
        }
        last_task = Some(task);
    }
    (space_path, last_task.unwrap())
}
