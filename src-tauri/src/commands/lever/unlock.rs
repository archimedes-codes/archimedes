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

use crate::agent::debuglog;
use crate::commands::lever::enrol::{
    commit_vault_key_operation, keyring, operation_token, take_vault_key, vault_keys,
    LeverLockResult, VaultKeyStore,
};
use crate::commands::lever::{LeverConfigDir, LeverCredentialDir};
use crate::lever::client::http::LeverClient;
use crate::lever::client::types::{LeverError, VaultRead};
use crate::lever::crypto::{VaultError, MIN_PASSWORD_RUNES};
use crate::lever::store::{self, LeverCredential};
use crate::lever::sync::{seal, SUPPORTED_KDF_VERSION};
use crate::lever::vault_keyring::{self, VaultKeyring};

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

impl VaultKeyStore {
    /// Atomically Lock one owner: invalidate restores, clear memory, delete the supplied
    /// credential's keyring entry, disable the preference, and advance the generation.
    /// Holding the owner gate through all of this excludes operation commits; a token
    /// captured before Lock is stale, while one captured afterward may establish a new
    /// explicit unlock/enrolment state.
    pub fn lock(
        &self,
        user_id: &str,
        credential: &store::LeverCredential,
        keyring: Option<Arc<dyn VaultKeyring>>,
        cleanup: impl FnOnce() -> bool,
    ) -> Result<LeverLockResult, String> {
        if user_id != credential.owner_hint {
            return Err("lever_lock: the owner and credential owner must match".into());
        }
        let gate = self.operation_gate(user_id);
        let _guard = gate
            .lock()
            .expect("vault key owner operation gate poisoned");
        let mut states = self.states_locked();
        Self::advance_owner(&mut states, user_id, true);
        self.keys_locked().remove(user_id);

        let mut keyring_removed = false;
        if let Some(kr) = keyring {
            keyring_removed = true;
            if let Err(error) = vault_keyring::delete_vault_key(kr.as_ref(), credential) {
                keyring_removed = false;
                debuglog::log(&format!(
                    "lever: vault keyring delete failed for owner {} — persistent keyring \
                     material may remain: {}",
                    user_id, error
                ));
            }
        }
        let preference_disabled = cleanup();
        let status = match (preference_disabled, keyring_removed) {
            (true, true) => "vault locked; memory cleared and rememberVaultKey disabled".to_string(),
            (true, false) => {
                "vault locked in memory and rememberVaultKey disabled; the OS keyring entry may remain"
                    .to_string()
            }
            (false, true) => {
                "vault locked in memory and the OS keyring entry removed; rememberVaultKey could not be disabled"
                    .to_string()
            }
            (false, false) => {
                "vault locked in memory; rememberVaultKey could not be disabled and the OS keyring entry may remain"
                    .to_string()
            }
        };
        Ok(LeverLockResult {
            keyring_removed,
            remember_disabled: preference_disabled,
            status,
        })
    }
}

pub fn lock_vault_key(
    config_dir: &Path,
    credential: &LeverCredential,
) -> Result<LeverLockResult, String> {
    let owner = &credential.owner_hint;
    let result = vault_keys().lock(owner, credential, keyring(), || {
        crate::config::load_mutate_write(config_dir, |settings| {
            settings.lever.remember_vault_key = false;
        })
        .is_ok()
    })?;
    debuglog::log(&format!(
        "lever: vault locked for owner {} — memory cleared, rememberDisabled={}, keyringRemoved={}",
        owner, result.remember_disabled, result.keyring_removed
    ));
    Ok(result)
}

/// The result of a lock attempt. No key material is returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverLockOutcome {
    /// The in-memory key was cleared. Persistent keyring and preference outcomes are
    /// reported separately by the other flags.
    pub locked: bool,
    /// Whether the OS keyring entry was confirmed removed. `false` means persistent
    /// keyring material may remain even though this process no longer holds the key.
    pub keyring_removed: bool,
    /// Whether the persisted `rememberVaultKey` preference was disabled. `false` means
    /// the preference may still allow a later restore even though memory was cleared.
    pub remember_disabled: bool,
    /// A UI-ready, secret-free status describing a partial lock.
    pub status: String,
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
    config: tauri::State<'_, Arc<LeverConfigDir>>,
    password: String,
) -> Result<LeverUnlockOutcome, LeverUnlockError> {
    let credential_dir = dir.0.clone();
    let config_dir = config.0.clone();
    unlock_with_dir(&credential_dir, &config_dir, &password).await
}

/// Lock the vault and report whether persistent keyring material was removed.
#[tauri::command]
pub async fn lever_lock(
    dir: tauri::State<'_, Arc<LeverCredentialDir>>,
    config: tauri::State<'_, Arc<LeverConfigDir>>,
) -> Result<LeverLockOutcome, String> {
    let credential_dir = dir.0.clone();
    let config_dir = config.0.clone();
    lock_with_dirs(&credential_dir, &config_dir).await
}

/// The testable body of [`lever_lock`].
pub(crate) async fn lock_with_dirs(
    credential_dir: &Path,
    config_dir: &Path,
) -> Result<LeverLockOutcome, String> {
    let credential_dir = credential_dir.to_path_buf();
    let config_dir = config_dir.to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        lock_with_dirs_blocking(&credential_dir, &config_dir)
    })
    .await
    .map_err(|error| format!("lever_lock: the lock task failed: {error}"))?
}

pub(crate) fn lock_with_dirs_blocking(
    credential_dir: &Path,
    config_dir: &Path,
) -> Result<LeverLockOutcome, String> {
    let Some(credential) = store::load(&store::credential_path_in(credential_dir)) else {
        return Err("lever_lock: this device is not paired, so there is no vault to lock".into());
    };
    if !crate::commands::lever::has_owner(&credential.owner_hint) {
        return Err("lever_lock: this device has no owner, so it cannot lock (re-pair it)".into());
    }
    let result = crate::commands::lever::enrol::lock_vault_key(config_dir, &credential)?;
    Ok(LeverLockOutcome {
        locked: true,
        keyring_removed: result.keyring_removed,
        remember_disabled: result.remember_disabled,
        status: result.status,
    })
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

/// The testable body of [`lever_unlock`]. The caller supplies the injected settings
/// directory; the synchronous KDF/keyring half runs on a blocking worker.
pub(crate) async fn unlock_with_dir(
    credential_dir: &Path,
    config_dir: &Path,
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

    let owner = credential.owner_hint.clone();
    // Capture the operation before the network request and blocking KDF work. Lock may
    // complete while either is in flight; the final commit then rejects this token.
    let generation = operation_token(&owner).ok_or_else(|| {
        LeverUnlockError::Unreachable(
            "the vault was locked while this unlock was starting; try again".into(),
        )
    })?;
    let remember = crate::commands::lever::enrol::remember_vault_key(config_dir);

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
    let password = password.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let key = seal::vault_unwrap(&owner, &salt, iterations, &password, &wrapped_key)
            .map_err(map_seal_error)?;
        if !commit_vault_key_operation(&owner, key, generation, &credential, remember) {
            return Err(LeverUnlockError::Unreachable(
                "the vault was locked or unlocked again while this unlock was in flight; try again"
                    .into(),
            ));
        }
        Ok(LeverUnlockOutcome { unlocked: true })
    })
    .await
    .map_err(|error| LeverUnlockError::Unreachable(format!("the unlock task failed: {error}")))?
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
