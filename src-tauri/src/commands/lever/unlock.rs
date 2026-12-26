//! Vault status and password-based unlock for an already-enrolled Lever account.
//!
//! The process copy lives in [`VaultKeyStore`], restored from the OS keyring when a
//! restart leaves it empty. A second device can instead unwrap the existing wrapped key
//! from Lever with the user's password. Neither the password nor the unwrapped key is
//! logged or returned over IPC.

use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use url::Url;

use crate::commands::lever::enrol::take_vault_key;
use crate::commands::lever::{persist_vault_key, put_vault_key, vault_keyring, LeverCredentialDir};
use crate::lever::client::http::LeverClient;
use crate::lever::client::types::{LeverError, VaultRead};
use crate::lever::crypto::{VaultError, MIN_PASSWORD_RUNES, VAULT_KEY_SIZE};
use crate::lever::store::{self, LeverCredential};
use crate::lever::sync::{seal, SUPPORTED_KDF_VERSION};

/// The persisted pairing and session-key state shown in Settings → Sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverStatus {
    pub paired: bool,
    pub base_url: Option<String>,
    /// `None` when Lever could not be reached; otherwise the server's enrolment flag.
    pub enrolled: Option<bool>,
    pub unlocked: bool,
}

/// The result of a successful unlock. The vault key itself is deliberately absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverUnlockOutcome {
    pub unlocked: bool,
}

/// The structured refusals returned by [`lever_unlock`].
#[derive(Debug, thiserror::Error)]
pub enum LeverUnlockError {
    #[error(
        "lever_unlock: the password is too short to unlock the vault (at least {} characters)",
        MIN_PASSWORD_RUNES
    )]
    BadPassword,
    #[error("lever_unlock: this device is not paired with a lever deployment, so pair it first")]
    NotPaired,
    #[error("lever_unlock: this device has no owner on the lever deployment, so it cannot unlock (re-pair it)")]
    Ownerless,
    #[error("lever_unlock: this account has not enrolled an encryption password")]
    NotEnrolled,
    #[error("lever_unlock: that password does not open the enrolled vault")]
    WrongPassword,
    #[error("lever_unlock: the enrolled vault uses an unsupported KDF version")]
    KdfUnsupported,
    #[error("lever_unlock: lever rejected this device's credential, so it must pair again")]
    Unauthenticated,
    #[error("lever_unlock: this device has no user on the lever deployment (403)")]
    Forbidden,
    #[error("lever_unlock: the vault request did not complete: {0}")]
    Unreachable(String),
}

impl LeverUnlockError {
    /// The wire discriminator used by the renderer's error union.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::BadPassword => "lever_bad_password",
            Self::NotPaired => "lever_not_paired",
            Self::Ownerless => "lever_ownerless",
            Self::NotEnrolled => "lever_not_enrolled",
            Self::WrongPassword => "lever_wrong_password",
            Self::KdfUnsupported => "lever_unlock_kdf_unsupported",
            Self::Unauthenticated => "lever_unauthenticated",
            Self::Forbidden => "lever_forbidden",
            Self::Unreachable(_) => "lever_unreachable",
        }
    }
}

impl From<LeverUnlockError> for tauri::ipc::InvokeError {
    fn from(err: LeverUnlockError) -> Self {
        let mut body = serde_json::Map::new();
        body.insert(
            "kind".into(),
            serde_json::Value::String(err.kind().to_string()),
        );
        body.insert("message".into(), serde_json::Value::String(err.to_string()));
        tauri::ipc::InvokeError(serde_json::Value::Object(body))
    }
}

/// Read pairing, enrolment and process-local unlock state.
///
/// Lever is queried best-effort: an offline deployment yields `enrolled: None`
/// rather than hiding the rest of the status.
#[tauri::command]
pub async fn lever_status(
    dir: tauri::State<'_, Arc<LeverCredentialDir>>,
) -> Result<LeverStatus, String> {
    let credential_dir = dir.0.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        crate::commands::lever::ensure_vault_key_for_dir(&credential_dir);
    })
    .await;
    Ok(status_with_dir(&dir.0).await)
}

/// Unlock an enrolled vault and store the recovered key for this process.
#[tauri::command]
pub async fn lever_unlock(
    dir: tauri::State<'_, Arc<LeverCredentialDir>>,
    password: String,
) -> Result<LeverUnlockOutcome, LeverUnlockError> {
    let (outcome, credential, key) = unlock_with_dir_and_credential(&dir.0, &password).await?;
    let _ = tauri::async_runtime::spawn_blocking(move || {
        persist_vault_key(vault_keyring().as_ref(), &credential, &key);
    })
    .await;
    Ok(outcome)
}

/// The testable body of [`lever_status`].
pub(crate) async fn status_with_dir(credential_dir: &Path) -> LeverStatus {
    let Some(credential) = store::load(&store::credential_path_in(credential_dir)) else {
        return LeverStatus {
            paired: false,
            base_url: None,
            enrolled: None,
            unlocked: false,
        };
    };

    let unlocked = take_vault_key(&credential.owner_hint).is_some();
    let enrolled = match client_for(&credential) {
        Ok(client) => match client.get_vault().await {
            Ok(read) => Some(read.has_vault_key),
            Err(_) => None,
        },
        Err(_) => None,
    };

    LeverStatus {
        paired: true,
        base_url: Some(credential.base_url),
        enrolled,
        unlocked,
    }
}

/// The testable body of [`lever_unlock`].
#[cfg(test)]
pub(crate) async fn unlock_with_dir(
    credential_dir: &Path,
    password: &str,
) -> Result<LeverUnlockOutcome, LeverUnlockError> {
    let (outcome, _credential, _key) =
        unlock_with_dir_and_credential(credential_dir, password).await?;
    Ok(outcome)
}

async fn unlock_with_dir_and_credential(
    credential_dir: &Path,
    password: &str,
) -> Result<(LeverUnlockOutcome, LeverCredential, [u8; VAULT_KEY_SIZE]), LeverUnlockError> {
    if password.chars().count() < MIN_PASSWORD_RUNES {
        return Err(LeverUnlockError::BadPassword);
    }

    let credential = store::load(&store::credential_path_in(credential_dir))
        .ok_or(LeverUnlockError::NotPaired)?;
    if !crate::commands::lever::has_owner(&credential.owner_hint) {
        return Err(LeverUnlockError::Ownerless);
    }

    let client = client_for(&credential)?;
    let read = client.get_vault_key().await.map_err(map_remote)?;
    if !read.has_vault_key || read.wrapped_key.is_none() {
        return Err(LeverUnlockError::NotEnrolled);
    }
    if read.kdf_version != SUPPORTED_KDF_VERSION {
        return Err(LeverUnlockError::KdfUnsupported);
    }

    let vault_read = VaultRead {
        kdf_params: read.kdf_params,
        kdf_version: read.kdf_version,
        kdf_salt: read.kdf_salt,
        has_vault_key: true,
    };
    let (salt, iterations) = seal::vault_unwrap_inputs(&vault_read).map_err(map_seal_error)?;
    let wrapped_key = read.wrapped_key.expect("checked above");
    let key = seal::vault_unwrap(
        &credential.owner_hint,
        &salt,
        iterations,
        password,
        &wrapped_key,
    )
    .map_err(map_seal_error)?;

    put_vault_key(&credential.owner_hint, key);
    Ok((LeverUnlockOutcome { unlocked: true }, credential, key))
}

fn client_for(credential: &LeverCredential) -> Result<LeverClient, LeverUnlockError> {
    let url = Url::parse(&credential.base_url)
        .map_err(|error| LeverUnlockError::Unreachable(error.to_string()))?;
    Ok(LeverClient::new(url, credential.token.clone()))
}

fn map_remote(error: LeverError) -> LeverUnlockError {
    match error {
        LeverError::Unauthenticated { .. } => LeverUnlockError::Unauthenticated,
        LeverError::Forbidden { .. } => LeverUnlockError::Forbidden,
        other => LeverUnlockError::Unreachable(other.to_string()),
    }
}

fn map_seal_error(error: seal::SealError) -> LeverUnlockError {
    match error {
        seal::SealError::Crypto(VaultError::ShortPassword) => LeverUnlockError::BadPassword,
        seal::SealError::Crypto(VaultError::Unopenable) => LeverUnlockError::WrongPassword,
        seal::SealError::UnknownSchemaVersion(_) => LeverUnlockError::KdfUnsupported,
        other => LeverUnlockError::Unreachable(other.to_string()),
    }
}
