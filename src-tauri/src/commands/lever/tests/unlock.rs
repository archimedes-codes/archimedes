//! Command-level tests for vault status and password-based unlock.

use base64::Engine as _;
use wiremock::{MockServer, ResponseTemplate};

use crate::commands::lever::enrol::{forget_vault_key, take_vault_key};
use crate::commands::lever::store;
use crate::commands::lever::tests::enrol::key_slot_guard;
use crate::commands::lever::unlock::{status_with_dir, unlock_with_dir, LeverUnlockError};
use crate::lever::crypto::{self, VAULT_KEY_SIZE};
use crate::lever::sync::{seal, SUPPORTED_KDF_VERSION};

const PASSWORD: &str = "correct horse battery staple";
const SALT: &[u8] = b"0123456789abcdef";
const ITERATIONS: u32 = 4_000;

fn fixture(server: &MockServer, owner: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let credential = store::LeverCredential {
        base_url: server.uri(),
        token: "test-token".into(),
        owner_hint: owner.into(),
        paired_at: 1,
    };
    store::save(&store::credential_path_in(dir.path()), &credential).expect("credential");
    dir
}

fn wrap(key: &[u8; VAULT_KEY_SIZE], owner: &str, password: &str) -> String {
    let inputs = seal::VaultInputs {
        iterations: ITERATIONS,
        kdf_version: SUPPORTED_KDF_VERSION,
        salt: SALT.to_vec(),
        has_wrapped_key: true,
    };
    seal::vault_wrap_request(owner, password, key, &inputs)
        .expect("wrap")
        .wrapped_key
}

fn key_body(key: &[u8; VAULT_KEY_SIZE], owner: &str) -> serde_json::Value {
    serde_json::json!({
        "wrapped_key": wrap(key, owner, PASSWORD),
        "kdf_params": serde_json::json!({"iterations": ITERATIONS}).to_string(),
        "kdf_version": SUPPORTED_KDF_VERSION,
        "kdf_salt": base64::engine::general_purpose::STANDARD.encode(SALT),
        "has_vault_key": true,
    })
}

async fn mount_key(server: &MockServer, body: serde_json::Value) {
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v1/sync/vault/key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // the process-global vault-key slot must stay serialized
async fn unlock_recovers_the_exact_key_and_status_reports_it() {
    let owner = "usr_unlock_recovery";
    let _guard = key_slot_guard();
    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    let key = crypto::new_vault_key().expect("vault key");
    forget_vault_key(owner);
    mount_key(&server, key_body(&key, owner)).await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v1/sync/vault"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "kdf_params": "{}", "kdf_version": 1, "kdf_salt": "", "has_vault_key": true
        })))
        .mount(&server)
        .await;

    let outcome = unlock_with_dir(dir.path(), PASSWORD).await.expect("unlock");
    assert!(outcome.unlocked);
    assert_eq!(take_vault_key(owner), Some(key));

    let status = status_with_dir(dir.path()).await;
    assert!(status.paired);
    assert_eq!(status.enrolled, Some(true));
    assert!(status.unlocked);
    forget_vault_key(owner);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // the process-global vault-key slot must stay serialized
async fn wrong_and_short_passwords_are_distinct_and_do_not_populate_the_store() {
    let owner = "usr_unlock_wrong_password";
    let _guard = key_slot_guard();
    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    let key = crypto::new_vault_key().expect("vault key");
    forget_vault_key(owner);
    mount_key(&server, key_body(&key, owner)).await;

    let error = unlock_with_dir(dir.path(), "wrong password")
        .await
        .expect_err("wrong password");
    assert!(matches!(error, LeverUnlockError::WrongPassword));
    assert_eq!(error.kind(), "lever_wrong_password");
    assert_eq!(take_vault_key(owner), None);

    let error = unlock_with_dir(dir.path(), "short")
        .await
        .expect_err("short password");
    assert!(matches!(error, LeverUnlockError::BadPassword));
    assert_eq!(take_vault_key(owner), None);
}

#[test]
fn keyring_helpers_restore_after_restart_and_preserve_a_recovered_key() {
    use std::sync::Arc;

    use crate::commands::lever::enrol::{
        ensure_vault_key_for_dir, set_test_vault_keyring, set_vault_key, VaultKeyStore,
    };
    use crate::lever::store::LeverCredential;
    use crate::lever::vault_keyring::MemoryVaultKeyring;

    let _guard = key_slot_guard();
    let previous_store = set_vault_key(Arc::new(VaultKeyStore::new()));
    let keyring = Arc::new(MemoryVaultKeyring::new());
    let previous_keyring = set_test_vault_keyring(keyring.clone());
    let dir = tempfile::tempdir().expect("tempdir");
    let credential = LeverCredential {
        base_url: "https://lever.example".into(),
        token: "token".into(),
        owner_hint: "usr_keyring_restart".into(),
        paired_at: 1,
    };
    store::save(&store::credential_path_in(dir.path()), &credential).expect("credential");
    let key = [11; VAULT_KEY_SIZE];
    let recovered = [12; VAULT_KEY_SIZE];

    crate::commands::lever::persist_vault_key(keyring.as_ref(), &credential, &key);
    forget_vault_key(&credential.owner_hint);
    assert_eq!(take_vault_key(&credential.owner_hint), None);

    ensure_vault_key_for_dir(dir.path());
    assert_eq!(take_vault_key(&credential.owner_hint), Some(key));

    crate::commands::lever::put_vault_key(&credential.owner_hint, recovered);
    ensure_vault_key_for_dir(dir.path());
    assert_eq!(take_vault_key(&credential.owner_hint), Some(recovered));

    set_test_vault_keyring(previous_keyring);
    set_vault_key(previous_store);
}

#[test]
fn a_delayed_keyring_restore_cannot_replace_a_recovered_key() {
    use std::sync::{Arc, Barrier};

    use crate::commands::lever::enrol::{ensure_vault_key_for_dir, set_test_vault_keyring};
    use crate::commands::lever::{put_vault_key, take_vault_key};
    use crate::lever::store::LeverCredential;
    use crate::lever::vault_keyring::{VaultKeyring, VaultKeyringError};

    struct DelayedKeyring {
        key: [u8; VAULT_KEY_SIZE],
        barrier: Barrier,
    }

    impl VaultKeyring for DelayedKeyring {
        fn save(&self, _account: &str, _key: &[u8; VAULT_KEY_SIZE]) -> Result<(), String> {
            Ok(())
        }

        fn load(&self, _account: &str) -> Result<Option<[u8; VAULT_KEY_SIZE]>, VaultKeyringError> {
            // The first barrier wait lets the test install the recovered key while the
            // keyring read is in flight; the second releases the stale restore.
            self.barrier.wait();
            self.barrier.wait();
            Ok(Some(self.key))
        }
    }

    let _guard = key_slot_guard();
    let owner = "usr_delayed_keyring_restore";
    forget_vault_key(owner);
    let stale = [21; VAULT_KEY_SIZE];
    let recovered = [22; VAULT_KEY_SIZE];
    let keyring = Arc::new(DelayedKeyring {
        key: stale,
        barrier: Barrier::new(2),
    });
    let previous_keyring = set_test_vault_keyring(keyring.clone());
    let dir = tempfile::tempdir().expect("tempdir");
    let credential = LeverCredential {
        base_url: "https://lever.example".into(),
        token: "token".into(),
        owner_hint: owner.into(),
        paired_at: 1,
    };
    store::save(&store::credential_path_in(dir.path()), &credential).expect("credential");

    let credential_dir = dir.path().to_path_buf();
    let restore = std::thread::spawn(move || ensure_vault_key_for_dir(&credential_dir));
    keyring.barrier.wait();
    put_vault_key(owner, recovered);
    keyring.barrier.wait();
    let restore_result = restore.join();
    set_test_vault_keyring(previous_keyring);

    restore_result.expect("the delayed restore finishes");
    assert_eq!(
        take_vault_key(owner),
        Some(recovered),
        "a late keyring value must not replace the recovered key"
    );
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // the process-global vault-key slot must stay serialized
async fn unenrolled_rows_are_refused() {
    let owner = "usr_unlock_unenrolled";
    let _guard = key_slot_guard();
    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    forget_vault_key(owner);
    mount_key(&server, serde_json::json!({"has_vault_key": false})).await;

    let error = unlock_with_dir(dir.path(), PASSWORD)
        .await
        .expect_err("unenrolled");
    assert!(matches!(error, LeverUnlockError::NotEnrolled));
    assert_eq!(take_vault_key(owner), None);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // the process-global vault-key slot must stay serialized
async fn unsupported_kdf_versions_are_refused_before_unwrapping() {
    let owner = "usr_unlock_unsupported_kdf";
    let _guard = key_slot_guard();
    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    forget_vault_key(owner);
    mount_key(
        &server,
        serde_json::json!({
            "wrapped_key": "c2VhbGVk", "kdf_params": "{}", "kdf_version": 2,
            "kdf_salt": "", "has_vault_key": true
        }),
    )
    .await;

    let error = unlock_with_dir(dir.path(), PASSWORD)
        .await
        .expect_err("unsupported KDF");
    assert!(matches!(error, LeverUnlockError::KdfUnsupported));
    assert_eq!(take_vault_key(owner), None);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // the process-global vault-key slot must stay serialized
async fn status_is_accurate_when_unpaired_and_offline() {
    let owner = "usr_unlock_offline_status";
    let _guard = key_slot_guard();
    let dir = tempfile::tempdir().expect("tempdir");
    let status = status_with_dir(dir.path()).await;
    assert!(!status.paired);
    assert_eq!(status.enrolled, None);

    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    let status = status_with_dir(dir.path()).await;
    assert!(status.paired);
    assert_eq!(
        status.enrolled, None,
        "an offline deployment degrades enrolment only"
    );
    assert!(!status.unlocked);
}
