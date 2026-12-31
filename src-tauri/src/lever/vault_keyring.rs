//! OS-keyring persistence for Lever's random vault key `WK`.
//!
//! THE ONE SECRET THIS MODULE HOLDS IS THE 32-BYTE RANDOM VAULT KEY — never the
//! encryption password, never a cleartext copy in SQLite or the device JSON. The
//! wrap procedure that consumes `WK` is settled in
//! `docs/decisions/0149-the-lever-vault-wrap-seals-a-random-key-under-a-password-derived-key.md`;
//! local OS-keyring persistence and its native D-Bus transport requirement are settled in
//! `docs/decisions/0151-the-lever-vault-key-is-persisted-in-the-os-credential-store.md`;
//! THIS module only decides where the local copy lives and under what account name.
//!
//! Calls are synchronous and must run on a blocking thread. The storage is the OS
//! credential store: Linux goes through the Secret Service
//! (`dbus-secret-service` via `keyring`'s `sync-secret-service` feature), macOS
//! through the native Keychain (`security-framework`), Windows through the native
//! Windows Credential Manager (`windows-sys`). The Linux Secret Service protocol
//! implementation is Rust, but its synchronous D-Bus transport uses native
//! `libdbus`; the `vendored` feature builds that library from the crate sources so
//! Linux builds do not require a system `libdbus-1` development package. No D-Bus
//! daemon, keychain or credential manager is needed to TEST this module: every
//! behaviour is exercised against the in-memory and failing test doubles below.
//!
//! Account identity is STABLE ACROSS TOKEN ROTATION: it is derived from the
//! normalized Lever base URL plus the owner, hashed, and never from the token or
//! the pairing timestamp — a re-pair that rotates the token must find the same
//! entry, or the vault key appears lost.

#[cfg(test)]
use std::collections::HashMap;
#[cfg(test)]
use std::sync::Mutex;

use base64::Engine as _;
use sha2::{Digest, Sha256};

use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::store::LeverCredential;

/// The keyring service name. Versioned (`v1`) so a future layout change can
/// coexist with entries this build wrote.
const SERVICE: &str = "archimedes-lever-vault-v1";

/// Why a vault-key keyring operation failed. Every variant carries NO secret
/// material: the keyring crate's error `Display` never prints secret bytes, and
/// this enum's messages are built from the error's `Display` only — never from
/// the key itself. There is deliberately NO `Debug`/`Display` implementation
/// anywhere in this module that can print key bytes: keys travel as
/// `&[u8; VAULT_KEY_SIZE]` and are never formatted.
#[derive(Debug, thiserror::Error)]
pub enum VaultKeyringError {
    /// The OS credential store could not be reached at all (no D-Bus secret
    /// service, a locked keychain, a missing credential manager).
    #[error("the OS keyring is unavailable: {0}")]
    Unavailable(String),
    /// An entry EXISTS but does not hold exactly 32 bytes — a malformed or
    /// foreign value. Refused, never truncated or padded.
    #[error("the OS keyring contains an invalid vault key")]
    Invalid,
    /// The store rejected a write.
    #[error("the OS keyring rejected the vault key: {0}")]
    WriteFailed(String),
}

/// The testable seam over the OS credential store. Synchronous save/load/delete;
/// production uses [`OsVaultKeyring`], tests use the in-memory and failing
/// doubles. Implementations must never log or format key bytes.
pub trait VaultKeyring: Send + Sync {
    /// Store `key` under `account`, replacing any previous value.
    fn save(&self, account: &str, key: &[u8; VAULT_KEY_SIZE]) -> Result<(), String>;
    /// Load the key stored under `account`. `Ok(None)` means NO entry — the
    /// ordinary first-run state. A present but malformed entry is
    /// `Err(VaultKeyringError::Invalid)`, never a silent `None`.
    fn load(&self, account: &str) -> Result<Option<[u8; VAULT_KEY_SIZE]>, VaultKeyringError>;
    /// Remove the entry under `account`. IDEMPOTENT: deleting an account that
    /// has no entry is `Ok(())`, not an error.
    fn delete(&self, account: &str) -> Result<(), VaultKeyringError>;
}

/// The production implementation, backed by the OS credential store through the
/// `keyring` crate.
pub struct OsVaultKeyring;

impl VaultKeyring for OsVaultKeyring {
    fn save(&self, account: &str, key: &[u8; VAULT_KEY_SIZE]) -> Result<(), String> {
        let entry = keyring::Entry::new(SERVICE, account).map_err(|error| error.to_string())?;
        // Raw bytes, no base64: `set_secret` takes a byte slice and the
        // selected backends store it verbatim.
        entry.set_secret(key).map_err(|error| error.to_string())
    }

    fn load(&self, account: &str) -> Result<Option<[u8; VAULT_KEY_SIZE]>, VaultKeyringError> {
        let entry = keyring::Entry::new(SERVICE, account)
            .map_err(|error| VaultKeyringError::Unavailable(error.to_string()))?;
        match entry.get_secret() {
            Ok(value) => value
                .try_into()
                .map(Some)
                .map_err(|_| VaultKeyringError::Invalid),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(VaultKeyringError::Unavailable(error.to_string())),
        }
    }

    fn delete(&self, account: &str) -> Result<(), VaultKeyringError> {
        let entry = keyring::Entry::new(SERVICE, account)
            .map_err(|error| VaultKeyringError::Unavailable(error.to_string()))?;
        match entry.delete_credential() {
            Ok(()) => Ok(()),
            // Deleting an absent entry is success: the desired end state is
            // already reached.
            Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(VaultKeyringError::Unavailable(error.to_string())),
        }
    }
}

/// Save the vault key for a credential's stable account identity.
pub fn save_vault_key(
    keyring: &dyn VaultKeyring,
    credential: &LeverCredential,
    key: &[u8; VAULT_KEY_SIZE],
) -> Result<(), VaultKeyringError> {
    keyring
        .save(&account_name(credential), key)
        .map_err(VaultKeyringError::WriteFailed)
}

/// Restore the vault key for a credential's stable account identity, or `None`
/// when no entry exists.
pub fn restore_vault_key(
    keyring: &dyn VaultKeyring,
    credential: &LeverCredential,
) -> Result<Option<[u8; VAULT_KEY_SIZE]>, VaultKeyringError> {
    keyring.load(&account_name(credential))
}

/// Delete the vault key stored for a credential's stable account identity.
/// Idempotent: an absent entry is success.
pub fn delete_vault_key(
    keyring: &dyn VaultKeyring,
    credential: &LeverCredential,
) -> Result<(), VaultKeyringError> {
    keyring.delete(&account_name(credential))
}

/// The stable account name for a credential: SHA-256 over the NORMALIZED base
/// URL (trailing slashes stripped) and the owner hint, base64url-encoded without
/// padding. The token and `paired_at` are deliberately NOT inputs — token
/// rotation and re-pairing keep the same identity, so the stored vault key
/// survives them. Two different owners on the same host get different entries.
fn account_name(credential: &LeverCredential) -> String {
    let mut identity = Sha256::new();
    identity.update(credential.base_url.trim_end_matches('/').as_bytes());
    identity.update([0]);
    identity.update(credential.owner_hint.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(identity.finalize())
}

/// A keyring that stores nothing and returns nothing — the "feature disabled"
/// double. Saving is a no-op; loading always answers `None`; deleting is a
/// no-op. Used where no vault key should persist.
#[cfg(test)]
pub struct NoopVaultKeyring;

#[cfg(test)]
impl VaultKeyring for NoopVaultKeyring {
    fn save(&self, _account: &str, _key: &[u8; VAULT_KEY_SIZE]) -> Result<(), String> {
        Ok(())
    }

    fn load(&self, _account: &str) -> Result<Option<[u8; VAULT_KEY_SIZE]>, VaultKeyringError> {
        Ok(None)
    }

    fn delete(&self, _account: &str) -> Result<(), VaultKeyringError> {
        Ok(())
    }
}

/// An in-memory keyring for tests. No OS credential store, D-Bus or keychain is
/// involved, so the tests run anywhere.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryVaultKeyring {
    values: Mutex<HashMap<String, [u8; VAULT_KEY_SIZE]>>,
    /// Raw values injected by tests to exercise the malformed-length refusal
    /// path. A well-formed `save` clears the entry here.
    malformed: Mutex<HashMap<String, Vec<u8>>>,
}

#[cfg(test)]
impl MemoryVaultKeyring {
    pub fn new() -> Self {
        Self::default()
    }

    /// The raw stored bytes, for tests that need to inspect what was written.
    #[cfg(test)]
    pub fn stored(&self, account: &str) -> Option<[u8; VAULT_KEY_SIZE]> {
        self.values
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(account)
            .copied()
    }

    /// Inject a raw (possibly malformed-length) value, to exercise the
    /// malformed-key refusal path without a real OS store.
    #[cfg(test)]
    pub fn inject_raw(&self, account: &str, value: Vec<u8>) {
        // The in-memory double stores fixed-size keys, so a malformed value is
        // modelled by a separate map the load path consults first.
        self.malformed
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(account.to_string(), value);
    }
}

#[cfg(test)]
impl VaultKeyring for MemoryVaultKeyring {
    fn save(&self, account: &str, key: &[u8; VAULT_KEY_SIZE]) -> Result<(), String> {
        self.values
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(account.to_string(), *key);
        // A save overwrites any previously injected malformed value.
        self.malformed
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(account);
        Ok(())
    }

    fn load(&self, account: &str) -> Result<Option<[u8; VAULT_KEY_SIZE]>, VaultKeyringError> {
        if let Some(raw) = self
            .malformed
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(account)
            .cloned()
        {
            return raw
                .try_into()
                .map(Some)
                .map_err(|_| VaultKeyringError::Invalid);
        }
        Ok(self
            .values
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(account)
            .copied())
    }

    fn delete(&self, account: &str) -> Result<(), VaultKeyringError> {
        self.values
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(account);
        self.malformed
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(account);
        Ok(())
    }
}

/// A keyring whose every operation fails — the "OS store unavailable / write
/// rejected" double.
#[cfg(test)]
pub struct FailingVaultKeyring;

#[cfg(test)]
impl VaultKeyring for FailingVaultKeyring {
    fn save(&self, _account: &str, _key: &[u8; VAULT_KEY_SIZE]) -> Result<(), String> {
        Err("write rejected".to_string())
    }

    fn load(&self, _account: &str) -> Result<Option<[u8; VAULT_KEY_SIZE]>, VaultKeyringError> {
        Err(VaultKeyringError::Unavailable(
            "store unavailable".to_string(),
        ))
    }

    fn delete(&self, _account: &str) -> Result<(), VaultKeyringError> {
        Err(VaultKeyringError::Unavailable(
            "store unavailable".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credential() -> LeverCredential {
        LeverCredential {
            base_url: "https://lever.example/".into(),
            token: "token".into(),
            owner_hint: "usr_test".into(),
            paired_at: 123,
        }
    }

    #[test]
    fn key_restores_and_token_rotation_keeps_the_identity() {
        let keyring = MemoryVaultKeyring::new();
        let credential = credential();
        let key = [7; VAULT_KEY_SIZE];
        save_vault_key(&keyring, &credential, &key).expect("save");
        let rotated = LeverCredential {
            token: "new-token".into(),
            paired_at: 999,
            ..credential.clone()
        };
        assert_eq!(
            restore_vault_key(&keyring, &rotated).expect("restore"),
            Some(key)
        );
    }

    #[test]
    fn trailing_slash_and_owner_scope_the_identity() {
        let keyring = MemoryVaultKeyring::new();
        let key = [9; VAULT_KEY_SIZE];
        save_vault_key(&keyring, &credential(), &key).expect("save");

        // The same URL without the trailing slash is the SAME account.
        let no_slash = LeverCredential {
            base_url: "https://lever.example".into(),
            ..credential()
        };
        assert_eq!(
            restore_vault_key(&keyring, &no_slash).expect("restore"),
            Some(key)
        );

        // A different owner on the same host is a DIFFERENT account.
        let other_owner = LeverCredential {
            owner_hint: "usr_other".into(),
            ..credential()
        };
        assert_eq!(
            restore_vault_key(&keyring, &other_owner).expect("missing"),
            None
        );

        // A different host is a different account too.
        let other_host = LeverCredential {
            base_url: "https://other.example/".into(),
            ..credential()
        };
        assert_eq!(
            restore_vault_key(&keyring, &other_host).expect("missing"),
            None
        );
    }

    #[test]
    fn load_of_an_absent_entry_is_none_not_an_error() {
        let keyring = MemoryVaultKeyring::new();
        assert_eq!(
            restore_vault_key(&keyring, &credential()).expect("load"),
            None
        );
    }

    #[test]
    fn delete_removes_the_entry_and_is_idempotent() {
        let keyring = MemoryVaultKeyring::new();
        let credential = credential();
        let key = [3; VAULT_KEY_SIZE];
        save_vault_key(&keyring, &credential, &key).expect("save");
        delete_vault_key(&keyring, &credential).expect("delete");
        assert_eq!(
            restore_vault_key(&keyring, &credential).expect("load after delete"),
            None
        );
        // Deleting again — the entry is already gone — is still success.
        delete_vault_key(&keyring, &credential).expect("idempotent delete");
    }

    #[test]
    fn a_malformed_stored_key_is_refused_not_truncated() {
        let keyring = MemoryVaultKeyring::new();
        let credential = credential();
        let account = account_name(&credential);
        // 31 bytes and 33 bytes are both malformed; neither may be padded or
        // truncated into a valid key.
        for len in [0usize, 31, 33, 64] {
            keyring.inject_raw(&account, vec![0xAA; len]);
            assert!(
                matches!(
                    restore_vault_key(&keyring, &credential),
                    Err(VaultKeyringError::Invalid)
                ),
                "length {len} must be refused"
            );
        }
    }

    #[test]
    fn a_failed_save_surfaces_as_write_failed() {
        let keyring = FailingVaultKeyring;
        let key = [1; VAULT_KEY_SIZE];
        assert!(matches!(
            save_vault_key(&keyring, &credential(), &key),
            Err(VaultKeyringError::WriteFailed(_))
        ));
    }

    #[test]
    fn a_failed_load_and_delete_surface_as_unavailable() {
        let keyring = FailingVaultKeyring;
        assert!(matches!(
            restore_vault_key(&keyring, &credential()),
            Err(VaultKeyringError::Unavailable(_))
        ));
        assert!(matches!(
            delete_vault_key(&keyring, &credential()),
            Err(VaultKeyringError::Unavailable(_))
        ));
    }

    #[test]
    fn the_noop_double_never_persists_anything() {
        let keyring = NoopVaultKeyring;
        let key = [5; VAULT_KEY_SIZE];
        save_vault_key(&keyring, &credential(), &key).expect("save is a no-op");
        assert_eq!(
            restore_vault_key(&keyring, &credential()).expect("load"),
            None
        );
        delete_vault_key(&keyring, &credential()).expect("delete is a no-op");
    }

    #[test]
    fn saving_twice_overwrites_and_clears_a_malformed_value() {
        let keyring = MemoryVaultKeyring::new();
        let credential = credential();
        let account = account_name(&credential);
        keyring.inject_raw(&account, vec![0xBB; 10]);
        let key = [4; VAULT_KEY_SIZE];
        save_vault_key(&keyring, &credential, &key).expect("save");
        assert_eq!(
            restore_vault_key(&keyring, &credential).expect("load"),
            Some(key)
        );
    }

    #[test]
    fn the_account_name_carries_no_token_or_secret_material() {
        let a = credential();
        let b = LeverCredential {
            token: "a-completely-different-token".into(),
            ..credential()
        };
        assert_eq!(account_name(&a), account_name(&b));
        // The name is a short base64url hash — it cannot contain the token.
        let name = account_name(&a);
        assert!(!name.contains("token"));
        assert!(name.len() <= 64);
    }
}
