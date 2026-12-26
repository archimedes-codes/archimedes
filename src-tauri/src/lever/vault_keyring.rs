//! OS-keyring persistence for Lever's random vault key. Calls are synchronous and must
//! run on a blocking thread. The encryption password is never stored.

use base64::Engine as _;
use sha2::{Digest, Sha256};

use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::store::LeverCredential;

const SERVICE: &str = "archimedes-lever-vault-v1";

#[derive(Debug, thiserror::Error)]
pub enum VaultKeyringError {
    #[error("the OS keyring is unavailable: {0}")]
    Unavailable(String),
    #[error("the OS keyring contains an invalid vault key")]
    Invalid,
    #[error("the OS keyring rejected the vault key: {0}")]
    WriteFailed(String),
}

pub trait VaultKeyring: Send + Sync {
    fn save(&self, account: &str, key: &[u8; VAULT_KEY_SIZE]) -> Result<(), String>;
    fn load(&self, account: &str) -> Result<Option<[u8; VAULT_KEY_SIZE]>, VaultKeyringError>;
}

pub struct OsVaultKeyring;

impl VaultKeyring for OsVaultKeyring {
    fn save(&self, account: &str, key: &[u8; VAULT_KEY_SIZE]) -> Result<(), String> {
        let entry = keyring::Entry::new(SERVICE, account).map_err(|error| error.to_string())?;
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
}

pub fn save_vault_key(
    keyring: &dyn VaultKeyring,
    credential: &LeverCredential,
    key: &[u8; VAULT_KEY_SIZE],
) -> Result<(), VaultKeyringError> {
    keyring
        .save(&account_name(credential), key)
        .map_err(VaultKeyringError::WriteFailed)
}

pub fn restore_vault_key(
    keyring: &dyn VaultKeyring,
    credential: &LeverCredential,
) -> Result<Option<[u8; VAULT_KEY_SIZE]>, VaultKeyringError> {
    keyring.load(&account_name(credential))
}

fn account_name(credential: &LeverCredential) -> String {
    let mut identity = Sha256::new();
    identity.update(credential.base_url.trim_end_matches('/').as_bytes());
    identity.update([0]);
    identity.update(credential.owner_hint.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(identity.finalize())
}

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
}

#[cfg(test)]
#[derive(Default)]
pub struct MemoryVaultKeyring {
    values: std::sync::Mutex<std::collections::HashMap<String, [u8; VAULT_KEY_SIZE]>>,
}

#[cfg(test)]
impl MemoryVaultKeyring {
    pub fn new() -> Self {
        Self::default()
    }
}

#[cfg(test)]
impl VaultKeyring for MemoryVaultKeyring {
    fn save(&self, account: &str, key: &[u8; VAULT_KEY_SIZE]) -> Result<(), String> {
        self.values
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(account.to_string(), *key);
        Ok(())
    }

    fn load(&self, account: &str) -> Result<Option<[u8; VAULT_KEY_SIZE]>, VaultKeyringError> {
        Ok(self
            .values
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(account)
            .copied())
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
    fn key_restores_and_repair_or_token_rotation_keeps_the_identity() {
        let keyring = MemoryVaultKeyring::new();
        let credential = credential();
        let key = [7; VAULT_KEY_SIZE];
        save_vault_key(&keyring, &credential, &key).expect("save");
        let repaired = LeverCredential {
            token: "new-token".into(),
            paired_at: 999,
            ..credential.clone()
        };
        assert_eq!(
            restore_vault_key(&keyring, &repaired).expect("restore"),
            Some(key)
        );

        let other_owner = LeverCredential {
            owner_hint: "usr_other".into(),
            ..credential
        };
        assert_eq!(
            restore_vault_key(&keyring, &other_owner).expect("missing"),
            None
        );
    }
}
