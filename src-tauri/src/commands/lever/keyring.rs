//! The OS-keyring lifecycle for the process-local vault key.
//!
//! This module owns the OS-keyring seam: installing a keyring, saving/restoring
//! remembered keys, startup restore, and Lock's memory/keyring/preference cleanup.
//! The process-global vault-key store and enrolment transport remain in
//! [`super::enrol`].

use std::sync::{Arc, Mutex};

use super::enrol::{vault_keys, VaultKeyStore, VaultOperationToken};
use crate::agent::debuglog;
#[cfg(test)]
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::store;
use crate::lever::vault_keyring::{self, OsVaultKeyring, VaultKeyring};

// ── the OS keyring seam ──────────────────────────────────────────────────────

/// The OS credential store seam. The production installer runs at setup, while tests
/// replace this slot for one synchronous or asynchronous body and restore it afterward.
static KEYRING: Mutex<Option<Arc<dyn VaultKeyring>>> = Mutex::new(None);

/// Install the production [`OsVaultKeyring`]. Idempotent.
pub fn install_keyring() {
    set_keyring(Arc::new(OsVaultKeyring));
}

/// Install a keyring implementation into the slot.
pub fn set_keyring(keyring: Arc<dyn VaultKeyring>) {
    if let Ok(mut slot) = KEYRING.lock() {
        *slot = Some(keyring);
    }
}
/// The installed keyring, if one is installed.
pub fn keyring() -> Option<Arc<dyn VaultKeyring>> {
    KEYRING.lock().ok().and_then(|slot| slot.clone())
}

/// Install `keyring` for the duration of `body`, then restore the previous slot.
#[cfg(test)]
pub fn with_keyring<T>(keyring: Arc<dyn VaultKeyring>, body: impl FnOnce() -> T) -> T {
    let previous = {
        let mut slot = match KEYRING.lock() {
            Ok(slot) => slot,
            Err(poisoned) => poisoned.into_inner(),
        };
        let previous = slot.clone();
        *slot = Some(keyring);
        previous
    };
    let outcome = body();
    if let Ok(mut slot) = KEYRING.lock() {
        *slot = previous;
    }
    outcome
}

/// Read `rememberVaultKey` without creating a missing settings document.
pub(crate) fn remember_vault_key(config_dir: &std::path::Path) -> bool {
    if !config_dir.join("settings.json").exists() {
        return false;
    }
    crate::config::load_settings(config_dir)
        .lever
        .remember_vault_key
}

/// Install `keyring` for the duration of an async `body`, then restore the previous slot.
#[cfg(test)]
pub async fn with_keyring_async<T, F, Fut>(keyring: Arc<dyn VaultKeyring>, body: F) -> T
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = T>,
{
    with_keyring_slot_async(Some(keyring), body).await
}

/// Replace the keyring slot for an async body and restore the exact previous value.
#[cfg(test)]
pub async fn with_keyring_slot_async<T, F, Fut>(
    keyring: Option<Arc<dyn VaultKeyring>>,
    body: F,
) -> T
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = T>,
{
    let previous = {
        let mut slot = match KEYRING.lock() {
            Ok(slot) => slot,
            Err(poisoned) => poisoned.into_inner(),
        };
        let previous = slot.clone();
        *slot = keyring;
        previous
    };
    let outcome = body().await;
    if let Ok(mut slot) = KEYRING.lock() {
        *slot = previous;
    }
    outcome
}

/// Save `key` to the OS keyring for `credential`, if the keyring is installed and
/// `remember` is true. Failures are logged and never raised.
#[cfg(test)]
pub fn save_keyring_if_remembered(
    remember: bool,
    credential: &store::LeverCredential,
    key: &[u8; VAULT_KEY_SIZE],
) {
    if !remember {
        return;
    }
    let Some(kr) = keyring() else {
        return;
    };
    if let Err(error) = vault_keyring::save_vault_key(kr.as_ref(), credential, key) {
        debuglog::log(&format!(
            "lever: vault keyring save failed for owner {} — the in-memory key is retained: {}",
            credential.owner_hint, error
        ));
    }
}

/// Restore a remembered vault key into the process-global [`VaultKeyStore`].
///
/// The token is captured before the blocking keyring load. Insertion rechecks the
/// generation and restore permission atomically, so a Lock during the load cannot
/// be overwritten by the stale key.
pub fn restore_keyring_if_remembered(remember: bool, credential: &store::LeverCredential) {
    let token = vault_keys().operation_token();
    restore_keyring_if_remembered_at_token(remember, credential, token);
}

/// Restore using a token captured by the caller before any settings, credential or
/// keyring I/O.
pub fn restore_keyring_if_remembered_at_token(
    remember: bool,
    credential: &store::LeverCredential,
    token: VaultOperationToken,
) {
    if !remember {
        return;
    }
    let Some(kr) = keyring() else {
        return;
    };
    if !crate::commands::lever::has_owner(&credential.owner_hint) {
        return;
    }
    let store = vault_keys();
    if store.get(&credential.owner_hint).is_some() {
        return;
    }
    match vault_keyring::restore_vault_key(kr.as_ref(), credential) {
        Ok(Some(key)) => {
            if store.put_restored_at_token(&credential.owner_hint, key, token) {
                debuglog::log(&format!(
                    "lever: vault key restored from OS keyring for owner {}",
                    credential.owner_hint
                ));
            }
        }
        Ok(None) => {
            debuglog::log(&format!(
                "lever: no remembered vault key in OS keyring for owner {}",
                credential.owner_hint
            ));
        }
        Err(error) => {
            debuglog::log(&format!(
                "lever: vault keyring restore failed for owner {} — the vault stays locked: {}",
                credential.owner_hint, error
            ));
        }
    }
}

/// Restore a remembered key at startup. The operation token is captured before settings,
/// credential, or keyring I/O so a Lock during any of that work invalidates this restore.
pub fn restore_remembered_key_at_startup(
    config_dir: &std::path::Path,
    credential_dir: &std::path::Path,
) {
    let token = vault_keys().operation_token();
    let remember = crate::config::load_settings(config_dir)
        .lever
        .remember_vault_key;
    if !remember {
        return;
    }
    let Some(credential) = store::load(&store::credential_path_in(credential_dir)) else {
        return;
    };
    restore_keyring_if_remembered_at_token(remember, &credential, token);
}

/// Schedule startup restore without blocking Tauri's setup thread.
pub fn schedule_startup_restore(config_dir: &std::path::Path, credential_dir: &std::path::Path) {
    let config_dir = config_dir.to_path_buf();
    let credential_dir = credential_dir.to_path_buf();
    let _handle = tauri::async_runtime::spawn_blocking(move || {
        restore_remembered_key_at_startup(&config_dir, &credential_dir)
    });
}

/// The lock's secret-free result. Each flag describes what that part of the lock
/// actually accomplished; either can be false after a partial failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeverLockResult {
    pub keyring_removed: bool,
    pub remember_disabled: bool,
    pub status: String,
}

/// Lock the vault for `credential`: clear memory, disable `remember_vault_key`, and
/// delete that same credential's OS keyring entry.
pub fn lock_vault_key(
    config_dir: &std::path::Path,
    credential: &store::LeverCredential,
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

impl VaultKeyStore {
    /// Atomically Lock one owner and disable the preference.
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
        let _gate = self.cleanup_gate();
        self.clear_for_cleanup(user_id);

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
