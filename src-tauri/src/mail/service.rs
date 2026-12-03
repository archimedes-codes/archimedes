//! Provider-agnostic `MailService` facade shared by Tauri IPC commands and
//! Agent host tools.
//!
//! Every state change updates `mail.db`, pushes to the active [`MailProvider`],
//! and emits lightweight Tauri events via [`EventSink`]. Sync and outbox
//! delivery bodies live in the sibling [`crate::mail::sync`] module.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures_util::stream::BoxStream;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::agent::EventSink;
use crate::mail::auth::fastmail::{
    no_redirect_client, run_fastmail_oauth_flow, FASTMAIL_DISCOVERY_URL,
};
use crate::mail::auth::{
    CompositeSecretStore, FastmailOAuthTokenSource, FileSecretStore, KeyringSecretStore,
    SecretStore, StaticBearerToken, StoredCredential, TokenSource,
};
use crate::mail::db::MailDb;
use crate::mail::error::MailError;
use crate::mail::jmap::{JmapProvider, FASTMAIL_SESSION_URL};
use crate::mail::provider::{ChangeSignal, MailProvider};
use crate::mail::space_index::SpaceIndex;
use crate::mail::sync::{current_time_ms, ingest_raw_message};
use crate::mail::types::{
    AccountSyncStatus, AuthKind, DraftInput, MailAccount, MailIdentity, MailMessage, MailMutation,
    MailSettings, MailThreadDetail, MailThreadSummary, Mailbox, ProviderKind, SavedDraft,
    SmartCategory,
};
use crate::storage::Db;

pub const EVENT_SYNC_UPDATED: &str = "mail:sync-updated";
pub const EVENT_ACCOUNT_STATUS: &str = "mail:account-status";
pub const EVENT_OUTBOX_UPDATED: &str = "mail:outbox-updated";
pub const EVENT_DRAFT_READY: &str = "mail:draft-ready";

const OAUTH_FLOW_TIMEOUT: Duration = Duration::from_secs(300);
const BYTES_PER_MIB: u64 = 1024 * 1024;

/// Locally cached attachment returned by [`MailService::download_attachment`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedAttachment {
    pub file_path: PathBuf,
    pub bytes: Vec<u8>,
}

/// Core orchestrator owning `mail.db`, credential storage, attachment blob LRU
/// cache, the isolated `mail-workspace/` directory, active providers, and
/// background sync/outbox workers.
pub struct MailService {
    db: Arc<MailDb>,
    secret_store: Arc<dyn SecretStore>,
    blobs_dir: PathBuf,
    mail_workspace_dir: PathBuf,
    sink: Arc<dyn EventSink>,
    providers: tokio::sync::RwLock<HashMap<String, Arc<dyn MailProvider>>>,
    sync_cancel: CancellationToken,
    sync_tasks: tokio::sync::Mutex<Vec<JoinHandle<()>>>,
    outbox_notify: Arc<tokio::sync::Notify>,
    http: reqwest::Client,
    last_blob_access_ms: AtomicI64,
    space_index: OnceLock<Arc<SpaceIndex>>,
    #[cfg(test)]
    blob_cache_cap_override: Option<u64>,
}

impl MailService {
    /// Opens `<app_data_dir>/mail.db`, ensures `<app_data_dir>/mail-blobs/` and
    /// `<app_data_dir>/mail-workspace/` exist, and wires OS-keyring + `0600`
    /// file fallback credential storage.
    pub fn open(app_data_dir: &Path, sink: Arc<dyn EventSink>) -> Result<Self, MailError> {
        let db = Arc::new(MailDb::open(&app_data_dir.join("mail.db"))?);
        let blobs_dir = app_data_dir.join("mail-blobs");
        let mail_workspace_dir = app_data_dir.join("mail-workspace");
        std::fs::create_dir_all(&blobs_dir).map_err(|e| MailError::Io(e.to_string()))?;
        std::fs::create_dir_all(&mail_workspace_dir).map_err(|e| MailError::Io(e.to_string()))?;

        let secret_store: Arc<dyn SecretStore> = Arc::new(CompositeSecretStore::new(
            Arc::new(KeyringSecretStore),
            Arc::new(FileSecretStore::new(app_data_dir.join("email-auth.json"))),
        ));
        Ok(Self::with_components(
            db,
            secret_store,
            blobs_dir,
            mail_workspace_dir,
            sink,
            no_redirect_client()?,
        ))
    }

    /// Constructs a `MailService` from explicit dependencies (used by `open`
    /// and unit tests with `FileSecretStore` + `FakeMailProvider`).
    pub fn with_components(
        db: Arc<MailDb>,
        secret_store: Arc<dyn SecretStore>,
        blobs_dir: PathBuf,
        mail_workspace_dir: PathBuf,
        sink: Arc<dyn EventSink>,
        http: reqwest::Client,
    ) -> Self {
        Self {
            db,
            secret_store,
            blobs_dir,
            mail_workspace_dir,
            sink,
            providers: tokio::sync::RwLock::new(HashMap::new()),
            sync_cancel: CancellationToken::new(),
            sync_tasks: tokio::sync::Mutex::new(Vec::new()),
            outbox_notify: Arc::new(tokio::sync::Notify::new()),
            http,
            last_blob_access_ms: AtomicI64::new(0),
            space_index: OnceLock::new(),
            #[cfg(test)]
            blob_cache_cap_override: None,
        }
    }

    /// Attaches the read-only Archimedes `Db` handle for Space matching and
    /// Tier-2 Space context host tools.
    pub fn with_archimedes_db(self, db: Arc<Db>) -> Self {
        let _ = self.space_index.set(Arc::new(SpaceIndex::new(db)));
        self
    }

    pub fn space_index(&self) -> Option<&Arc<SpaceIndex>> {
        self.space_index.get()
    }

    #[cfg(test)]
    pub fn with_blob_cache_cap_bytes(mut self, max_bytes: u64) -> Self {
        self.blob_cache_cap_override = Some(max_bytes);
        self
    }

    /// Injects a pre-built `MailProvider` for `account_id`.
    pub async fn register_provider(
        &self,
        account_id: impl Into<String>,
        provider: Arc<dyn MailProvider>,
    ) {
        self.providers
            .write()
            .await
            .insert(account_id.into(), provider);
    }

    pub fn db(&self) -> &Arc<MailDb> {
        &self.db
    }

    pub fn mail_workspace_dir(&self) -> &Path {
        &self.mail_workspace_dir
    }

    pub fn sink(&self) -> &Arc<dyn EventSink> {
        &self.sink
    }

    pub(crate) fn sync_cancel(&self) -> CancellationToken {
        self.sync_cancel.clone()
    }

    pub(crate) fn outbox_notify(&self) -> Arc<tokio::sync::Notify> {
        self.outbox_notify.clone()
    }

    pub(crate) fn track_task(
        self: &Arc<Self>,
        handle: &tokio::runtime::Handle,
        task: JoinHandle<()>,
    ) {
        if let Ok(mut guard) = self.sync_tasks.try_lock() {
            guard.push(task);
        } else {
            let svc = self.clone();
            handle.spawn(async move {
                svc.sync_tasks.lock().await.push(task);
            });
        }
    }

    pub(crate) async fn subscribe_account_changes(
        &self,
        account_id: &str,
        cancel: CancellationToken,
    ) -> Result<Option<BoxStream<'static, ChangeSignal>>, MailError> {
        self.provider_for(account_id)
            .await?
            .subscribe_changes(cancel)
            .await
    }

    /// Runs Fastmail OAuth2 PKCE, stores the credential, discovers the account
    /// and identities, caches the `JmapProvider`, and emits `mail:account-status`.
    pub async fn connect_fastmail_oauth(
        &self,
        cancel: CancellationToken,
    ) -> Result<MailAccount, MailError> {
        let cred = run_fastmail_oauth_flow(
            &self.http,
            FASTMAIL_DISCOVERY_URL,
            |url| {
                let _ = crate::open::open(url, None);
            },
            cancel,
            OAUTH_FLOW_TIMEOUT,
        )
        .await?;

        let account_id = format!("mail_{}", uuid::Uuid::new_v4().simple());
        self.secret_store.set(&account_id, &cred)?;
        let tokens: Arc<dyn TokenSource> = Arc::new(FastmailOAuthTokenSource::new(
            account_id.clone(),
            self.secret_store.clone(),
            self.http.clone(),
        ));
        self.finalize_jmap_connection(account_id, AuthKind::OAuth, tokens, FASTMAIL_SESSION_URL)
            .await
    }

    /// Validates a Fastmail API token, stores the credential, discovers the
    /// account and identities, and emits `mail:account-status`.
    pub async fn connect_api_token(
        &self,
        token: String,
        session_url: Option<String>,
    ) -> Result<MailAccount, MailError> {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return Err(MailError::InvalidInput(
                "API token must not be empty".into(),
            ));
        }

        let account_id = format!("mail_{}", uuid::Uuid::new_v4().simple());
        self.secret_store.set(
            &account_id,
            &StoredCredential {
                auth_kind: AuthKind::ApiToken,
                access_token: trimmed.to_string(),
                refresh_token: None,
                expires_at_ms: None,
                client_id: None,
                token_endpoint: None,
                revocation_endpoint: None,
            },
        )?;

        let tokens: Arc<dyn TokenSource> = Arc::new(StaticBearerToken::new(
            account_id.clone(),
            self.secret_store.clone(),
        ));
        let url = session_url
            .as_deref()
            .filter(|u| !u.trim().is_empty())
            .unwrap_or(FASTMAIL_SESSION_URL);
        self.finalize_jmap_connection(account_id, AuthKind::ApiToken, tokens, url)
            .await
    }

    async fn finalize_jmap_connection(
        &self,
        account_id: String,
        auth_kind: AuthKind,
        tokens: Arc<dyn TokenSource>,
        session_url: &str,
    ) -> Result<MailAccount, MailError> {
        let provider =
            match JmapProvider::connect(account_id.clone(), self.http.clone(), tokens, session_url)
                .await
            {
                Ok(p) => Arc::new(p),
                Err(err) => {
                    let _ = self.secret_store.delete(&account_id);
                    return Err(err);
                }
            };

        let discovered = match provider.discover().await {
            Ok(d) => d,
            Err(err) => {
                let _ = self.secret_store.delete(&account_id);
                return Err(err);
            }
        };

        let account = MailAccount {
            id: account_id.clone(),
            provider: ProviderKind::FastmailJmap,
            auth_kind,
            email: discovered.email,
            display_name: discovered.display_name,
            jmap_account_id: Some(discovered.jmap_account_id),
            status: AccountSyncStatus::Idle,
            last_error: None,
            last_synced_at: None,
            credential_backend: self.secret_store.backend_name().to_string(),
        };
        self.db.upsert_account(&account)?;
        self.db
            .replace_identities(&account.id, &discovered.identities)?;
        self.providers
            .write()
            .await
            .insert(account.id.clone(), provider);
        self.emit_account_status(&account);
        Ok(account)
    }

    /// Best-effort revokes tokens, drops the cached provider, deletes the
    /// account from `mail.db`, and emits `mail:account-status`.
    pub async fn disconnect_account(&self, account_id: &str) -> Result<(), MailError> {
        match self.db.get_account(account_id)?.map(|a| a.auth_kind) {
            Some(AuthKind::OAuth) => {
                let src = FastmailOAuthTokenSource::new(
                    account_id,
                    self.secret_store.clone(),
                    self.http.clone(),
                );
                let _ = src.revoke().await;
            }
            _ => {
                let src = StaticBearerToken::new(account_id, self.secret_store.clone());
                let _ = src.revoke().await;
            }
        }
        let _ = self.secret_store.delete(account_id);
        self.providers.write().await.remove(account_id);
        self.db.delete_account(account_id)?;
        self.sink.emit(
            EVENT_ACCOUNT_STATUS,
            json!({ "accountId": account_id, "disconnected": true }),
        );
        Ok(())
    }

    pub fn list_accounts(&self) -> Result<Vec<MailAccount>, MailError> {
        self.db.list_accounts()
    }

    pub fn list_identities(&self, account_id: &str) -> Result<Vec<MailIdentity>, MailError> {
        self.db.list_identities(account_id)
    }

    pub fn list_mailboxes(&self, account_id: &str) -> Result<Vec<Mailbox>, MailError> {
        self.db.list_mailboxes(account_id)
    }

    pub fn list_threads(
        &self,
        account_id: &str,
        mailbox_id: Option<&str>,
        smart_category: Option<SmartCategory>,
        linked_only: bool,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<MailThreadSummary>, MailError> {
        self.db.list_threads(
            account_id,
            mailbox_id,
            smart_category,
            linked_only,
            limit,
            offset,
        )
    }

    pub fn get_thread(
        &self,
        account_id: &str,
        thread_id: &str,
    ) -> Result<Option<MailThreadDetail>, MailError> {
        let Some(mut detail) = self.db.get_thread(account_id, thread_id)? else {
            return Ok(None);
        };
        if let Some(index) = self.space_index.get() {
            detail.summary.space_links = index.match_thread_tier1(&self.db, &detail)?;
        }
        Ok(Some(detail))
    }

    /// Searches local FTS5 first and optionally augments with remote JMAP
    /// search when `remote` is `true`, deduplicating results by `thread_id`.
    pub async fn search(
        &self,
        account_id: &str,
        query: &str,
        mailbox_id: Option<&str>,
        remote: bool,
        limit: u32,
    ) -> Result<Vec<MailThreadSummary>, MailError> {
        let mut results = self.db.search_fts(account_id, query, limit)?;
        if let Some(mb_id) = mailbox_id {
            results.retain(|t| t.mailbox_ids.iter().any(|id| id == mb_id));
        }
        if !remote || results.len() >= limit as usize {
            return Ok(results);
        }

        let mut seen: HashSet<String> = results.iter().map(|t| t.id.clone()).collect();
        let provider = self.provider_for(account_id).await?;
        for hit in provider.search(query, mailbox_id, limit).await? {
            if results.len() >= limit as usize {
                break;
            }
            if !seen.insert(hit.thread_id.clone()) {
                continue;
            }
            if let Some(detail) = self.db.get_thread(account_id, &hit.thread_id)? {
                results.push(detail.summary);
                continue;
            }
            let raw_msgs = provider.fetch_thread(&hit.thread_id).await?;
            let list_ids: Vec<String> = raw_msgs
                .iter()
                .filter_map(|raw| raw.list_id.clone())
                .collect();
            let ingested: Vec<MailMessage> = raw_msgs
                .into_iter()
                .map(|raw| ingest_raw_message(account_id, raw))
                .collect();
            if !ingested.is_empty() {
                self.db
                    .upsert_messages_and_rebuild_threads(account_id, &ingested)?;
                if let Some(mut detail) = self.db.get_thread(account_id, &hit.thread_id)? {
                    if let Some(index) = self.space_index.get() {
                        let list_id_refs: Vec<&str> = list_ids.iter().map(String::as_str).collect();
                        detail.summary.space_links = index.match_thread_tier1_with_list_ids(
                            &self.db,
                            &detail,
                            &list_id_refs,
                        )?;
                    }
                    results.push(detail.summary);
                }
            }
        }
        Ok(results)
    }

    /// Applies `mutation` to `email_ids` on the provider, reflects the change
    /// in `mail.db`, and emits `mail:sync-updated`.
    pub async fn mutate_messages(
        &self,
        account_id: &str,
        email_ids: &[String],
        mutation: MailMutation,
    ) -> Result<(), MailError> {
        if email_ids.is_empty() {
            return Ok(());
        }
        self.provider_for(account_id)
            .await?
            .apply_mutations(email_ids, &mutation)
            .await?;

        let mailboxes = self.db.list_mailboxes(account_id)?;
        let mut messages = self.db.get_messages_by_ids(account_id, email_ids)?;
        for msg in &mut messages {
            apply_mutation_locally(msg, &mutation, &mailboxes);
        }
        if !messages.is_empty() {
            self.db
                .upsert_messages_and_rebuild_threads(account_id, &messages)?;
        }
        self.sink.emit(
            EVENT_SYNC_UPDATED,
            json!({
                "accountId": account_id,
                "mutatedIds": email_ids,
                "syncedAt": current_time_ms(),
            }),
        );
        Ok(())
    }

    /// Saves a draft on the provider and emits `mail:draft-ready`.
    pub async fn save_draft(&self, draft: &DraftInput) -> Result<SavedDraft, MailError> {
        let saved = self
            .provider_for(&draft.account_id)
            .await?
            .save_draft(draft)
            .await?;
        self.sink.emit(
            EVENT_DRAFT_READY,
            json!({
                "accountId": draft.account_id,
                "draftEmailId": saved.draft_email_id,
                "threadId": saved.thread_id,
                "subject": draft.subject,
                "to": draft.to,
                "cc": draft.cc,
                "bcc": draft.bcc,
                "textBody": draft.text_body,
                "htmlBody": draft.html_body,
                "identityId": draft.identity_id,
            }),
        );
        Ok(saved)
    }

    /// Serves an attachment from the `mail-blobs/` LRU cache or downloads it,
    /// persisting to disk and evicting least-recently-used files above cap.
    pub async fn download_attachment(
        &self,
        account_id: &str,
        blob_id: &str,
        name: &str,
    ) -> Result<DownloadedAttachment, MailError> {
        if let Some(record) = self.db.get_blob(account_id, blob_id)? {
            if let Ok(bytes) = tokio::fs::read(&record.file_path).await {
                let ts = self.next_blob_access_ms();
                self.db.touch_blob(
                    account_id,
                    blob_id,
                    &record.file_path,
                    bytes.len() as u64,
                    ts,
                )?;
                return Ok(DownloadedAttachment {
                    file_path: record.file_path,
                    bytes,
                });
            }
        }

        let bytes = self
            .provider_for(account_id)
            .await?
            .download_blob(blob_id, name)
            .await?;
        let account_dir = self.blobs_dir.join(sanitize_path_segment(account_id));
        tokio::fs::create_dir_all(&account_dir)
            .await
            .map_err(|e| MailError::Io(e.to_string()))?;
        let file_path = account_dir.join(format!("{}.blob", sanitize_path_segment(blob_id)));
        tokio::fs::write(&file_path, &bytes)
            .await
            .map_err(|e| MailError::Io(e.to_string()))?;

        let ts = self.next_blob_access_ms();
        self.db
            .touch_blob(account_id, blob_id, &file_path, bytes.len() as u64, ts)?;
        for evicted in self.db.evict_blobs_to_cap(self.blob_cache_cap_bytes()?)? {
            let _ = tokio::fs::remove_file(&evicted).await;
        }
        Ok(DownloadedAttachment { file_path, bytes })
    }

    pub fn get_settings(&self) -> Result<MailSettings, MailError> {
        self.db.get_settings()
    }

    pub fn save_settings(&self, settings: &MailSettings) -> Result<(), MailError> {
        self.db.save_settings(settings)
    }

    pub fn mail_sidecar_session_ids(&self) -> Result<HashSet<String>, MailError> {
        self.db.mail_sidecar_session_ids()
    }

    /// Cancels all background sync/outbox workers and awaits their clean exit.
    pub async fn shutdown(&self) {
        self.sync_cancel.cancel();
        self.outbox_notify.notify_waiters();
        let tasks = std::mem::take(&mut *self.sync_tasks.lock().await);
        for task in tasks {
            let _ = task.await;
        }
    }

    pub(crate) async fn provider_for(
        &self,
        account_id: &str,
    ) -> Result<Arc<dyn MailProvider>, MailError> {
        if let Some(existing) = self.providers.read().await.get(account_id).cloned() {
            return Ok(existing);
        }
        let account = self
            .db
            .get_account(account_id)?
            .ok_or_else(|| MailError::NotFound(format!("mail account `{account_id}` not found")))?;

        let tokens: Arc<dyn TokenSource> = match account.auth_kind {
            AuthKind::OAuth => Arc::new(FastmailOAuthTokenSource::new(
                account.id.clone(),
                self.secret_store.clone(),
                self.http.clone(),
            )),
            AuthKind::ApiToken => Arc::new(StaticBearerToken::new(
                account.id.clone(),
                self.secret_store.clone(),
            )),
        };
        let provider: Arc<dyn MailProvider> = Arc::new(
            JmapProvider::connect(
                account.id.clone(),
                self.http.clone(),
                tokens,
                FASTMAIL_SESSION_URL,
            )
            .await?,
        );
        self.providers
            .write()
            .await
            .insert(account.id, provider.clone());
        Ok(provider)
    }

    pub(crate) fn emit_account_status(&self, account: &MailAccount) {
        self.sink.emit(
            EVENT_ACCOUNT_STATUS,
            json!({
                "accountId": account.id,
                "status": account.status,
                "lastError": account.last_error,
                "lastSyncedAt": account.last_synced_at,
                "account": account,
            }),
        );
    }

    fn blob_cache_cap_bytes(&self) -> Result<u64, MailError> {
        #[cfg(test)]
        if let Some(cap) = self.blob_cache_cap_override {
            return Ok(cap);
        }
        Ok(u64::from(self.db.get_settings()?.blob_cache_mb) * BYTES_PER_MIB)
    }

    fn next_blob_access_ms(&self) -> i64 {
        let now = current_time_ms();
        self.last_blob_access_ms
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |prev| {
                Some(now.max(prev.saturating_add(1)))
            })
            .map(|prev| now.max(prev.saturating_add(1)))
            .unwrap_or(now)
    }
}

fn apply_mutation_locally(msg: &mut MailMessage, mutation: &MailMutation, mailboxes: &[Mailbox]) {
    let role_id = |role: &str| {
        mailboxes
            .iter()
            .find(|mb| mb.role.as_deref() == Some(role))
            .map(|mb| mb.id.clone())
    };
    match mutation {
        MailMutation::MarkSeen { seen } => msg.is_seen = *seen,
        MailMutation::SetFlagged { flagged } => msg.is_flagged = *flagged,
        MailMutation::MoveToMailbox { mailbox_id } => msg.mailbox_ids = vec![mailbox_id.clone()],
        MailMutation::Archive => {
            if let Some(archive_id) = role_id("archive") {
                msg.mailbox_ids = vec![archive_id];
            } else if let Some(inbox_id) = role_id("inbox") {
                msg.mailbox_ids.retain(|id| id != &inbox_id);
            }
        }
        MailMutation::Trash => {
            if let Some(trash_id) = role_id("trash") {
                msg.mailbox_ids = vec![trash_id];
            } else {
                msg.mailbox_ids.clear();
            }
        }
    }
}

fn sanitize_path_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "_".to_string()
    } else {
        cleaned
    }
}
