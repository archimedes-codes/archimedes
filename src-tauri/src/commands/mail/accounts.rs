//! Account, identity, sync, and settings IPC commands for Mail Mode.

use std::sync::Arc;

use tauri::State;
use tokio_util::sync::CancellationToken;

use crate::mail::error::MailError;
use crate::mail::sync::spawn_account_sync_worker;
use crate::mail::types::{MailAccount, MailIdentity, MailSettings};
use crate::mail::MailService;

pub(crate) fn mail_list_accounts_inner(
    service: &MailService,
) -> Result<Vec<MailAccount>, MailError> {
    service.list_accounts()
}

pub(crate) fn mail_list_identities_inner(
    service: &MailService,
    account_id: &str,
) -> Result<Vec<MailIdentity>, MailError> {
    service.list_identities(account_id)
}

pub(crate) async fn mail_connect_fastmail_oauth_inner(
    service: &MailService,
    cancel: CancellationToken,
) -> Result<MailAccount, MailError> {
    service.connect_fastmail_oauth(cancel).await
}

pub(crate) async fn mail_connect_api_token_inner(
    service: &MailService,
    token: String,
    session_url: Option<String>,
) -> Result<MailAccount, MailError> {
    service.connect_api_token(token, session_url).await
}

pub(crate) async fn mail_disconnect_account_inner(
    service: &MailService,
    account_id: &str,
) -> Result<(), MailError> {
    service.disconnect_account(account_id).await
}

pub(crate) async fn mail_sync_now_inner(
    service: &MailService,
    account_id: &str,
) -> Result<(), MailError> {
    service.sync_account_now(account_id).await
}

pub(crate) fn mail_get_settings_inner(service: &MailService) -> Result<MailSettings, MailError> {
    service.get_settings()
}

pub(crate) fn mail_save_settings_inner(
    service: &MailService,
    settings: &MailSettings,
) -> Result<(), MailError> {
    service.save_settings(settings)
}

#[tauri::command]
pub async fn mail_list_accounts(
    service: State<'_, Arc<MailService>>,
) -> Result<Vec<MailAccount>, MailError> {
    let svc = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mail_list_accounts_inner(&svc))
        .await
        .map_err(|e| MailError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn mail_list_identities(
    service: State<'_, Arc<MailService>>,
    account_id: String,
) -> Result<Vec<MailIdentity>, MailError> {
    let svc = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mail_list_identities_inner(&svc, &account_id))
        .await
        .map_err(|e| MailError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn mail_connect_fastmail_oauth(
    service: State<'_, Arc<MailService>>,
) -> Result<MailAccount, MailError> {
    let svc = service.inner().clone();
    let cancel = svc.sync_cancel().child_token();
    let account = mail_connect_fastmail_oauth_inner(&svc, cancel).await?;
    if !svc.sync_cancel().is_cancelled() {
        let handle = tokio::runtime::Handle::try_current()
            .unwrap_or_else(|_| tauri::async_runtime::handle().inner().clone());
        spawn_account_sync_worker(svc, account.id.clone(), &handle);
    }
    Ok(account)
}

#[tauri::command]
pub async fn mail_connect_api_token(
    service: State<'_, Arc<MailService>>,
    token: String,
    session_url: Option<String>,
) -> Result<MailAccount, MailError> {
    let svc = service.inner().clone();
    let account = mail_connect_api_token_inner(&svc, token, session_url).await?;
    if !svc.sync_cancel().is_cancelled() {
        let handle = tokio::runtime::Handle::try_current()
            .unwrap_or_else(|_| tauri::async_runtime::handle().inner().clone());
        spawn_account_sync_worker(svc, account.id.clone(), &handle);
    }
    Ok(account)
}

#[tauri::command]
pub async fn mail_disconnect_account(
    service: State<'_, Arc<MailService>>,
    account_id: String,
) -> Result<(), MailError> {
    mail_disconnect_account_inner(service.inner(), &account_id).await
}

#[tauri::command]
pub async fn mail_sync_now(
    service: State<'_, Arc<MailService>>,
    account_id: String,
) -> Result<(), MailError> {
    mail_sync_now_inner(service.inner(), &account_id).await
}

#[tauri::command]
pub async fn mail_get_settings(
    service: State<'_, Arc<MailService>>,
) -> Result<MailSettings, MailError> {
    let svc = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mail_get_settings_inner(&svc))
        .await
        .map_err(|e| MailError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn mail_save_settings(
    service: State<'_, Arc<MailService>>,
    settings: MailSettings,
) -> Result<(), MailError> {
    let svc = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mail_save_settings_inner(&svc, &settings))
        .await
        .map_err(|e| MailError::Io(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::Value;
    use tempfile::TempDir;
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::agent::EventSink;
    use crate::mail::auth::FileSecretStore;
    use crate::mail::db::MailDb;
    use crate::mail::types::{AccountSyncStatus, AuthKind, ProviderKind};

    struct NoopSink;
    impl EventSink for NoopSink {
        fn emit(&self, _event: &str, _payload: Value) {}
    }

    fn test_service() -> (TempDir, Arc<MailService>) {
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
        (dir, svc)
    }

    fn sample_account(id: &str) -> MailAccount {
        MailAccount {
            id: id.into(),
            provider: ProviderKind::FastmailJmap,
            auth_kind: AuthKind::ApiToken,
            email: "alice@fastmail.com".into(),
            display_name: Some("Alice".into()),
            jmap_account_id: Some("u1".into()),
            status: AccountSyncStatus::Idle,
            last_error: None,
            last_synced_at: None,
            credential_backend: "file".into(),
        }
    }

    #[test]
    fn settings_and_accounts_and_identities_inner_roundtrip() {
        let (_dir, svc) = test_service();

        assert!(mail_list_accounts_inner(&svc).unwrap().is_empty());
        assert_eq!(
            mail_get_settings_inner(&svc).unwrap(),
            MailSettings::default()
        );

        let updated = MailSettings {
            undo_send_secs: 14,
            sync_days: 30,
            ..MailSettings::default()
        };
        mail_save_settings_inner(&svc, &updated).unwrap();
        assert_eq!(mail_get_settings_inner(&svc).unwrap(), updated);

        svc.db().upsert_account(&sample_account("acc_1")).unwrap();
        svc.db()
            .replace_identities(
                "acc_1",
                &[MailIdentity {
                    id: "id_1".into(),
                    account_id: "acc_1".into(),
                    name: "Alice".into(),
                    email: "alice@fastmail.com".into(),
                    reply_to: vec![],
                    text_signature: String::new(),
                    html_signature: String::new(),
                    may_delete: false,
                }],
            )
            .unwrap();

        let accounts = mail_list_accounts_inner(&svc).unwrap();
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].id, "acc_1");

        let identities = mail_list_identities_inner(&svc, "acc_1").unwrap();
        assert_eq!(identities.len(), 1);
        assert_eq!(identities[0].id, "id_1");
    }

    #[tokio::test]
    async fn connect_validation_disconnect_and_sync_errors_inner() {
        let (_dir, svc) = test_service();

        let err = mail_connect_api_token_inner(&svc, "   ".into(), None)
            .await
            .expect_err("empty api token rejected");
        assert_eq!(err.kind(), "invalid_input");

        let sync_err = mail_sync_now_inner(&svc, "nonexistent")
            .await
            .expect_err("missing account rejected");
        assert_eq!(sync_err.kind(), "not_found");

        let cancel = CancellationToken::new();
        cancel.cancel();
        // CANCELLED, and NOT `Cancelled | Network(_)`. The two-way spelling this
        // replaces accepted either, which is what let the real defect hide: with the
        // cancel gate absent from `run_fastmail_oauth_flow`, this call reached the
        // PRODUCTION opener and opened a browser tab on a live Fastmail authorize URL.
        // `Network` caught that on a runner with no internet, so the test read as
        // passing while a machine WITH one opened the tab. An assertion that accepts
        // both outcomes cannot tell "cancelled" from "went to the network and failed".
        //
        // (The gate now lives in the flow, so this call makes no request at all and
        // the `Network` arm would be unreachable — MEASURED: ~0.01 s, versus seconds
        // with the gate deleted.)
        let oauth_err = mail_connect_fastmail_oauth_inner(&svc, cancel)
            .await
            .expect_err("cancelled oauth token fails");
        assert!(
            matches!(oauth_err, MailError::Cancelled),
            "a cancelled token must fail AS cancelled and make no network call, got {oauth_err:?}"
        );

        svc.db().upsert_account(&sample_account("acc_del")).unwrap();
        mail_disconnect_account_inner(&svc, "acc_del")
            .await
            .unwrap();
        assert!(mail_list_accounts_inner(&svc).unwrap().is_empty());
    }
}
