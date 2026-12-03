//! Mail credential sources: the `TokenSource` seam, the API-token fallback, and
//! the `SecretStore` backends (OS keyring with a `0600` file fallback).

use std::sync::Arc;

use async_trait::async_trait;

use super::error::MailError;

pub mod callback;
pub mod fastmail;
pub mod secret_store;

pub use callback::{OAuthCallbackResult, OAuthCallbackServer};
pub use fastmail::FastmailOAuthTokenSource;
pub use secret_store::{
    CompositeSecretStore, FileSecretStore, KeyringSecretStore, SecretStore, StoredCredential,
};

/// Supplies bearer tokens for provider HTTP calls.
#[async_trait]
pub trait TokenSource: Send + Sync {
    /// A currently-valid access token (refreshing proactively when needed).
    async fn access_token(&self) -> Result<String, MailError>;
    /// Force a refresh (called after a 401) given the token that was rejected,
    /// returning the new access token without double-rotating staggered 401s.
    async fn force_refresh(&self, rejected_token: &str) -> Result<String, MailError>;
    /// Revoke (best effort) and delete the stored credential.
    async fn revoke(&self) -> Result<(), MailError>;
}

/// A long-lived Fastmail API token (`fmu1-...`) read from the `SecretStore`.
pub struct StaticBearerToken {
    account_id: String,
    store: Arc<dyn SecretStore>,
}

impl StaticBearerToken {
    pub fn new(account_id: impl Into<String>, store: Arc<dyn SecretStore>) -> Self {
        Self {
            account_id: account_id.into(),
            store,
        }
    }
}

#[async_trait]
impl TokenSource for StaticBearerToken {
    async fn access_token(&self) -> Result<String, MailError> {
        self.store
            .get(&self.account_id)?
            .map(|c| c.access_token)
            .ok_or_else(|| MailError::AuthRequired("no stored API token".into()))
    }

    async fn force_refresh(&self, _rejected_token: &str) -> Result<String, MailError> {
        Err(MailError::AuthRequired(
            "API token rejected; enter a new token".into(),
        ))
    }

    async fn revoke(&self) -> Result<(), MailError> {
        self.store.delete(&self.account_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::types::AuthKind;

    #[tokio::test]
    async fn static_bearer_returns_token_and_refuses_refresh_and_revoke_deletes() {
        let dir = tempfile::TempDir::new().unwrap();
        let store: Arc<dyn SecretStore> =
            Arc::new(FileSecretStore::new(dir.path().join("email-auth.json")));
        store
            .set(
                "acc",
                &StoredCredential {
                    auth_kind: AuthKind::ApiToken,
                    access_token: "fmu1-abc".into(),
                    refresh_token: None,
                    expires_at_ms: None,
                    client_id: None,
                    token_endpoint: None,
                    revocation_endpoint: None,
                    resource: None,
                },
            )
            .unwrap();
        let src = StaticBearerToken::new("acc", store.clone());
        assert_eq!(src.access_token().await.unwrap(), "fmu1-abc");
        assert!(matches!(
            src.force_refresh("fmu1-abc").await,
            Err(MailError::AuthRequired(_))
        ));
        src.revoke().await.unwrap();
        assert!(store.get("acc").unwrap().is_none());
        assert!(matches!(
            src.access_token().await,
            Err(MailError::AuthRequired(_))
        ));
    }
}
