//! Vault status and password-based unlock for an already-enrolled Lever account.
//!
//! The enrolment command stores the random vault key in the process-local
//! [`VaultKeyStore`]. A restart or a second device has no key until this module
//! reads the wrapped key from Lever and unwraps it with the user's password.
//! Neither the password nor the unwrapped key is logged or returned over IPC.

use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use url::Url;

use crate::commands::lever::enrol::{save_keyring_if_remembered, take_vault_key};
use crate::commands::lever::{put_vault_key, LeverCredentialDir};
use crate::lever::client::http::LeverClient;
use crate::lever::client::types::{LeverError, VaultRead};
use crate::lever::crypto::{VaultError, MIN_PASSWORD_RUNES};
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

/// The result of a successful lock. No key material is returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverLockOutcome {
    pub locked: bool,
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
    Ok(status_with_dir(&dir.0).await)
}

/// Unlock an enrolled vault and store the recovered key for this process.
#[tauri::command]
pub async fn lever_unlock(
    dir: tauri::State<'_, Arc<LeverCredentialDir>>,
    password: String,
) -> Result<LeverUnlockOutcome, LeverUnlockError> {
    unlock_with_dir(&dir.0, &password).await
}

/// Lock the vault: remove the key from process memory AND the OS keyring, and
/// disable `rememberVaultKey` so the next boot does not silently restore it.
#[tauri::command]
pub async fn lever_lock(
    dir: tauri::State<'_, Arc<LeverCredentialDir>>,
) -> Result<LeverLockOutcome, String> {
    lock_with_dirs(&dir.0).await
}

/// The testable body of [`lever_lock`].
pub(crate) async fn lock_with_dirs(credential_dir: &Path) -> Result<LeverLockOutcome, String> {
    let Some(credential) = store::load(&store::credential_path_in(credential_dir)) else {
        return Err("lever_lock: this device is not paired, so there is no vault to lock".into());
    };
    if !crate::commands::lever::has_owner(&credential.owner_hint) {
        return Err("lever_lock: this device has no owner, so it cannot lock (re-pair it)".into());
    }
    // The settings document lives in `dirs::config_dir()/archimedes`, which is
    // DIFFERENT from the credential dir (`dirs::data_dir()/archimedes`) on Linux.
    // Resolve it here — this is a user-initiated command, not a startup path, so
    // the "resolve once in setup()" rule does not apply.
    let config_dir = dirs::config_dir()
        .map(|p| p.join("archimedes"))
        .ok_or("could not resolve the platform config dir")?;
    crate::commands::lever::enrol::lock_vault_key(
        &config_dir,
        credential_dir,
        &credential.owner_hint,
    )?;
    Ok(LeverLockOutcome { locked: true })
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
pub(crate) async fn unlock_with_dir(
    credential_dir: &Path,
    password: &str,
) -> Result<LeverUnlockOutcome, LeverUnlockError> {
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
    // If `rememberVaultKey` is enabled, save the recovered key to the OS keyring.
    // A keyring write failure is logged and never raised — the in-memory key is
    // the source of truth for this process.
    //
    // The settings live in `dirs::config_dir()/archimedes/settings.json`, which is
    // DIFFERENT from the credential dir on Linux. This is a user-initiated command
    // path, not a startup hot path, so resolving the config dir at the point of
    // use is acceptable.
    let remember = dirs::config_dir()
        .map(|p| p.join("archimedes"))
        .map(|dir| crate::config::load_settings(&dir).lever.remember_vault_key)
        .unwrap_or(false);
    save_keyring_if_remembered(remember, &credential, &key);
    Ok(LeverUnlockOutcome { unlocked: true })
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
