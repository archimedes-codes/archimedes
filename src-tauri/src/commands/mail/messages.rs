//! Mailbox, thread, search, mutation, draft, outbox, and attachment IPC commands.

use std::sync::Arc;

use tauri::State;

use crate::mail::error::MailError;
use crate::mail::service::DownloadedAttachment;
use crate::mail::types::{
    DraftInput, MailMutation, MailThreadDetail, MailThreadSummary, Mailbox, OutboxEntry,
    SavedDraft, SmartCategory,
};
use crate::mail::MailService;

const DEFAULT_THREAD_LIMIT: u32 = 50;
const MAX_THREAD_LIMIT: u32 = 500;

pub(crate) fn mail_list_mailboxes_inner(
    service: &MailService,
    account_id: &str,
) -> Result<Vec<Mailbox>, MailError> {
    service.list_mailboxes(account_id)
}

pub(crate) fn mail_list_threads_inner(
    service: &MailService,
    account_id: &str,
    mailbox_id: Option<&str>,
    smart_category: Option<SmartCategory>,
    linked_only: Option<bool>,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<Vec<MailThreadSummary>, MailError> {
    let clamped_limit = limit
        .unwrap_or(DEFAULT_THREAD_LIMIT)
        .clamp(1, MAX_THREAD_LIMIT);
    service.list_threads(
        account_id,
        mailbox_id,
        smart_category,
        linked_only.unwrap_or(false),
        clamped_limit,
        offset.unwrap_or(0),
    )
}

pub(crate) fn mail_get_thread_inner(
    service: &MailService,
    account_id: &str,
    thread_id: &str,
) -> Result<Option<MailThreadDetail>, MailError> {
    service.get_thread(account_id, thread_id)
}

/// `mail_search`'s testable core.
///
/// The blocking `mail.db` FTS read is off the async worker INSIDE
/// [`MailService::search`] rather than in a wrapper here, so the `search_mail`
/// host tool gets the same offload from the same place — the read is the
/// service's, and a per-caller `spawn_blocking` would be two owners of one
/// decision.
pub(crate) async fn mail_search_inner(
    service: &MailService,
    account_id: &str,
    query: &str,
    mailbox_id: Option<&str>,
    remote: Option<bool>,
    limit: Option<u32>,
) -> Result<Vec<MailThreadSummary>, MailError> {
    let clamped_limit = limit
        .unwrap_or(DEFAULT_THREAD_LIMIT)
        .clamp(1, MAX_THREAD_LIMIT);
    service
        .search(
            account_id,
            query,
            mailbox_id,
            false,
            remote.unwrap_or(false),
            clamped_limit,
        )
        .await
}

pub(crate) async fn mail_mutate_messages_inner(
    service: &MailService,
    account_id: &str,
    email_ids: &[String],
    mutation: MailMutation,
) -> Result<(), MailError> {
    service
        .mutate_messages(account_id, email_ids, mutation)
        .await
}

pub(crate) async fn mail_save_draft_inner(
    service: &MailService,
    draft: &DraftInput,
) -> Result<SavedDraft, MailError> {
    service.save_draft(draft, false).await
}

pub(crate) async fn mail_delete_draft_inner(
    service: &MailService,
    account_id: &str,
    draft_email_id: &str,
) -> Result<(), MailError> {
    service.delete_draft(account_id, draft_email_id).await
}

pub(crate) fn mail_queue_send_inner(
    service: &MailService,
    account_id: &str,
    draft_email_id: &str,
    identity_id: &str,
    subject: &str,
    to_summary: &str,
) -> Result<OutboxEntry, MailError> {
    service.queue_send(account_id, draft_email_id, identity_id, subject, to_summary)
}

pub(crate) fn mail_cancel_send_inner(
    service: &MailService,
    outbox_id: &str,
) -> Result<bool, MailError> {
    service.cancel_send(outbox_id)
}

pub(crate) fn mail_list_outbox_inner(
    service: &MailService,
    account_id: Option<&str>,
) -> Result<Vec<OutboxEntry>, MailError> {
    service.list_active_outbox(account_id)
}

pub(crate) async fn mail_download_attachment_inner(
    service: &MailService,
    account_id: &str,
    blob_id: &str,
    name: &str,
) -> Result<DownloadedAttachment, MailError> {
    service.download_attachment(account_id, blob_id, name).await
}

#[tauri::command]
pub async fn mail_list_mailboxes(
    service: State<'_, Arc<MailService>>,
    account_id: String,
) -> Result<Vec<Mailbox>, MailError> {
    let svc = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mail_list_mailboxes_inner(&svc, &account_id))
        .await
        .map_err(|e| MailError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn mail_list_threads(
    service: State<'_, Arc<MailService>>,
    account_id: String,
    mailbox_id: Option<String>,
    smart_category: Option<SmartCategory>,
    linked_only: Option<bool>,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<Vec<MailThreadSummary>, MailError> {
    let svc = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        mail_list_threads_inner(
            &svc,
            &account_id,
            mailbox_id.as_deref(),
            smart_category,
            linked_only,
            limit,
            offset,
        )
    })
    .await
    .map_err(|e| MailError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn mail_get_thread(
    service: State<'_, Arc<MailService>>,
    account_id: String,
    thread_id: String,
) -> Result<Option<MailThreadDetail>, MailError> {
    let svc = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        mail_get_thread_inner(&svc, &account_id, &thread_id)
    })
    .await
    .map_err(|e| MailError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn mail_search(
    service: State<'_, Arc<MailService>>,
    account_id: String,
    query: String,
    mailbox_id: Option<String>,
    remote: Option<bool>,
    limit: Option<u32>,
) -> Result<Vec<MailThreadSummary>, MailError> {
    mail_search_inner(
        service.inner(),
        &account_id,
        &query,
        mailbox_id.as_deref(),
        remote,
        limit,
    )
    .await
}

#[tauri::command]
pub async fn mail_mutate_messages(
    service: State<'_, Arc<MailService>>,
    account_id: String,
    email_ids: Vec<String>,
    mutation: MailMutation,
) -> Result<(), MailError> {
    mail_mutate_messages_inner(service.inner(), &account_id, &email_ids, mutation).await
}

#[tauri::command]
pub async fn mail_save_draft(
    service: State<'_, Arc<MailService>>,
    draft: DraftInput,
) -> Result<SavedDraft, MailError> {
    mail_save_draft_inner(service.inner(), &draft).await
}

/// Destroy a server draft — the DELETE behind the composer's "Discard".
///
/// No `spawn_blocking` here, matching `mail_save_draft` and
/// `mail_mutate_messages` rather than `mail_queue_send`: this call is a JMAP
/// round-trip and nothing else. It performs no blocking `mail.db` work, because a
/// draft was never stored locally — wrapping it would move an `await` point onto
/// the blocking pool for no benefit. The commands in this file that DO use
/// `spawn_blocking` are the ones that read or write SQLite synchronously.
#[tauri::command]
pub async fn mail_delete_draft(
    service: State<'_, Arc<MailService>>,
    account_id: String,
    draft_email_id: String,
) -> Result<(), MailError> {
    mail_delete_draft_inner(service.inner(), &account_id, &draft_email_id).await
}

#[tauri::command]
pub async fn mail_queue_send(
    service: State<'_, Arc<MailService>>,
    account_id: String,
    draft_email_id: String,
    identity_id: String,
    subject: String,
    to_summary: String,
) -> Result<OutboxEntry, MailError> {
    let svc = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        mail_queue_send_inner(
            &svc,
            &account_id,
            &draft_email_id,
            &identity_id,
            &subject,
            &to_summary,
        )
    })
    .await
    .map_err(|e| MailError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn mail_cancel_send(
    service: State<'_, Arc<MailService>>,
    outbox_id: String,
) -> Result<bool, MailError> {
    let svc = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mail_cancel_send_inner(&svc, &outbox_id))
        .await
        .map_err(|e| MailError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn mail_list_outbox(
    service: State<'_, Arc<MailService>>,
    account_id: Option<String>,
) -> Result<Vec<OutboxEntry>, MailError> {
    let svc = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        mail_list_outbox_inner(&svc, account_id.as_deref())
    })
    .await
    .map_err(|e| MailError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn mail_download_attachment(
    service: State<'_, Arc<MailService>>,
    account_id: String,
    blob_id: String,
    name: String,
) -> Result<DownloadedAttachment, MailError> {
    mail_download_attachment_inner(service.inner(), &account_id, &blob_id, &name).await
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use futures_util::stream::BoxStream;
    use serde_json::Value;
    use tempfile::TempDir;
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::agent::EventSink;
    use crate::mail::auth::FileSecretStore;
    use crate::mail::db::MailDb;
    use crate::mail::provider::{ChangeSignal, MailProvider, SyncChangesOutcome, SyncDelta};
    use crate::mail::types::{
        AccountSyncStatus, AuthKind, DiscoveredAccount, EmailAddress, MailAccount, MailMessage,
        ProviderCapabilities, ProviderKind, RawMailMessage, SearchHit,
    };

    struct NoopSink;
    impl EventSink for NoopSink {
        fn emit(&self, _event: &str, _payload: Value) {}
    }

    struct StubProvider {
        mutations: Mutex<Vec<(Vec<String>, MailMutation)>>,
        deleted: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl MailProvider for StubProvider {
        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities {
                server_threads: true,
                delta_sync: true,
                push_events: false,
                search_snippets: false,
                identities: true,
                can_submit: true,
                batch_mutations: true,
            }
        }
        async fn discover(&self) -> Result<DiscoveredAccount, MailError> {
            unimplemented!()
        }
        async fn sync_mailboxes(&self) -> Result<(String, Vec<Mailbox>), MailError> {
            unimplemented!()
        }
        async fn bootstrap_sync(&self, _s: i64, _m: u32) -> Result<SyncDelta, MailError> {
            unimplemented!()
        }
        async fn sync_changes(
            &self,
            _m: &str,
            _t: &str,
            _e: &str,
        ) -> Result<SyncChangesOutcome, MailError> {
            unimplemented!()
        }
        async fn fetch_thread(&self, _tid: &str) -> Result<Vec<RawMailMessage>, MailError> {
            Ok(vec![])
        }
        async fn fetch_emails(&self, _ids: &[String]) -> Result<Vec<RawMailMessage>, MailError> {
            Ok(vec![])
        }
        async fn search(
            &self,
            _q: &str,
            _mb: Option<&str>,
            _l: u32,
        ) -> Result<Vec<SearchHit>, MailError> {
            Ok(vec![])
        }
        async fn apply_mutations(
            &self,
            email_ids: &[String],
            mutation: &MailMutation,
        ) -> Result<(), MailError> {
            self.mutations
                .lock()
                .unwrap()
                .push((email_ids.to_vec(), mutation.clone()));
            Ok(())
        }
        async fn save_draft(&self, draft: &DraftInput) -> Result<SavedDraft, MailError> {
            Ok(SavedDraft {
                draft_email_id: draft.draft_id.clone().unwrap_or_else(|| "draft_new".into()),
                thread_id: draft.thread_id.clone().unwrap_or_else(|| "t_new".into()),
            })
        }
        async fn delete_draft(&self, email_id: &str) -> Result<(), MailError> {
            self.deleted.lock().unwrap().push(email_id.to_string());
            Ok(())
        }
        async fn submit_draft(&self, _d: &str, _i: &str) -> Result<String, MailError> {
            Ok("sub_1".into())
        }
        async fn upload_blob(&self, _m: &str, _b: Vec<u8>) -> Result<String, MailError> {
            Ok("blob_1".into())
        }
        async fn download_blob(&self, _b: &str, _n: &str) -> Result<Vec<u8>, MailError> {
            Ok(b"hello-attachment".to_vec())
        }
        async fn subscribe_changes(
            &self,
            _c: CancellationToken,
        ) -> Result<Option<BoxStream<'static, ChangeSignal>>, MailError> {
            Ok(None)
        }
    }

    async fn seeded_service() -> (TempDir, Arc<MailService>, Arc<StubProvider>) {
        let dir = TempDir::new().expect("tempdir");
        let db = Arc::new(MailDb::open(&dir.path().join("mail.db")).expect("mail db"));
        let store = Arc::new(FileSecretStore::new(dir.path().join("auth.json")));
        let blobs = dir.path().join("mail-blobs");
        let ws = dir.path().join("mail-workspace");
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::create_dir_all(&ws).unwrap();
        let svc = Arc::new(MailService::with_components(
            db,
            store,
            blobs,
            ws,
            Arc::new(NoopSink),
            reqwest::Client::new(),
        ));
        svc.db()
            .upsert_account(&MailAccount {
                id: "acc_1".into(),
                provider: ProviderKind::FastmailJmap,
                auth_kind: AuthKind::ApiToken,
                email: "alice@fastmail.com".into(),
                display_name: Some("Alice".into()),
                jmap_account_id: Some("u1".into()),
                status: AccountSyncStatus::Idle,
                last_error: None,
                last_synced_at: None,
                credential_backend: "file".into(),
            })
            .unwrap();
        svc.db()
            .replace_mailboxes(
                "acc_1",
                &[Mailbox {
                    id: "mb_inbox".into(),
                    account_id: "acc_1".into(),
                    name: "Inbox".into(),
                    parent_id: None,
                    role: Some("inbox".into()),
                    sort_order: 0,
                    total_emails: 1,
                    unread_emails: 1,
                    total_threads: 1,
                    unread_threads: 1,
                }],
            )
            .unwrap();
        svc.db()
            .upsert_messages_and_rebuild_threads(
                "acc_1",
                &[MailMessage {
                    id: "m1".into(),
                    account_id: "acc_1".into(),
                    thread_id: "t1".into(),
                    mailbox_ids: vec!["mb_inbox".into()],
                    from: vec![EmailAddress {
                        name: Some("Bob".into()),
                        email: "bob@example.com".into(),
                    }],
                    to: vec![],
                    cc: vec![],
                    bcc: vec![],
                    reply_to: vec![],
                    subject: "Release checklist".into(),
                    received_at: 1_700_000_000_000,
                    sent_at: None,
                    preview: "Everything is green".into(),
                    text_body: Some("Everything is green for shipping".into()),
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

        let provider = Arc::new(StubProvider {
            mutations: Mutex::new(vec![]),
            deleted: Mutex::new(vec![]),
        });
        svc.register_provider("acc_1", provider.clone()).await;
        (dir, svc, provider)
    }

    #[tokio::test]
    async fn messages_inner_commands_cover_read_search_mutate_draft_outbox_and_attachment() {
        let (_dir, svc, provider) = seeded_service().await;

        let mailboxes = mail_list_mailboxes_inner(&svc, "acc_1").unwrap();
        assert_eq!(mailboxes.len(), 1);
        assert_eq!(mailboxes[0].id, "mb_inbox");

        let threads = mail_list_threads_inner(
            &svc,
            "acc_1",
            Some("mb_inbox"),
            Some(SmartCategory::People),
            Some(false),
            Some(20),
            Some(0),
        )
        .unwrap();
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].id, "t1");

        let detail = mail_get_thread_inner(&svc, "acc_1", "t1")
            .unwrap()
            .expect("thread exists");
        assert_eq!(detail.messages.len(), 1);

        let hits = mail_search_inner(&svc, "acc_1", "shipping", None, Some(false), Some(10))
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "t1");

        mail_mutate_messages_inner(
            &svc,
            "acc_1",
            &["m1".to_string()],
            MailMutation::MarkSeen { seen: true },
        )
        .await
        .unwrap();
        assert_eq!(provider.mutations.lock().unwrap().len(), 1);
        assert!(
            mail_get_thread_inner(&svc, "acc_1", "t1")
                .unwrap()
                .unwrap()
                .messages[0]
                .is_seen
        );

        let saved = mail_save_draft_inner(
            &svc,
            &DraftInput {
                draft_id: None,
                account_id: "acc_1".into(),
                identity_id: Some("id_1".into()),
                in_reply_to: None,
                references: vec![],
                thread_id: Some("t1".into()),
                to: vec![EmailAddress {
                    name: None,
                    email: "bob@example.com".into(),
                }],
                cc: vec![],
                bcc: vec![],
                subject: "Re: Release checklist".into(),
                text_body: "Ship it!".into(),
                html_body: None,
                attachment_blob_ids: vec![],
            },
        )
        .await
        .unwrap();
        assert_eq!(saved.draft_email_id, "draft_new");

        let entry = mail_queue_send_inner(
            &svc,
            "acc_1",
            &saved.draft_email_id,
            "id_1",
            "Re: Release checklist",
            "bob@example.com",
        )
        .unwrap();
        assert_eq!(
            mail_list_outbox_inner(&svc, Some("acc_1")).unwrap().len(),
            1
        );
        assert!(mail_cancel_send_inner(&svc, &entry.id).unwrap());
        assert!(mail_list_outbox_inner(&svc, Some("acc_1"))
            .unwrap()
            .is_empty());

        let downloaded = mail_download_attachment_inner(&svc, "acc_1", "blob_1", "notes.txt")
            .await
            .unwrap();
        assert_eq!(downloaded.bytes, b"hello-attachment");
        assert!(downloaded.file_path.exists());
    }

    /// The Discard path, end to end below the `#[tauri::command]` wrapper: the
    /// draft id the renderer holds is the one handed to the provider, and the
    /// account is what selects WHICH provider gets it. Destroy is irreversible, so
    /// a command that quietly deleted a different id — or an id for an account the
    /// caller did not name — would be unrecoverable.
    #[tokio::test]
    async fn delete_draft_inner_destroys_the_named_draft_on_the_named_account() {
        let (_dir, svc, provider) = seeded_service().await;

        mail_delete_draft_inner(&svc, "acc_1", "draft_9")
            .await
            .unwrap();
        assert_eq!(provider.deleted.lock().unwrap().as_slice(), ["draft_9"]);

        // An account with no provider behind it is an error, not a silent success:
        // "discarded" must never be reported for a draft nobody destroyed.
        assert!(matches!(
            mail_delete_draft_inner(&svc, "acc_missing", "draft_9").await,
            Err(MailError::NotFound(_))
        ));
        assert_eq!(
            provider.deleted.lock().unwrap().len(),
            1,
            "the failed call must not have destroyed anything"
        );
    }
}
