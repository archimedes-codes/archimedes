//! Command-level tests for vault status and password-based unlock.

use std::sync::{Arc, Mutex};

use base64::Engine as _;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

struct GatedResponse {
    entered: std::sync::mpsc::Sender<()>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    body: serde_json::Value,
}

impl Respond for GatedResponse {
    fn respond(&self, _request: &Request) -> ResponseTemplate {
        self.entered.send(()).expect("gated response entered");
        self.release
            .lock()
            .expect("gated response lock")
            .recv()
            .expect("gated response released");
        ResponseTemplate::new(200).set_body_json(self.body.clone())
    }
}

use crate::commands::lever::enrol::{
    forget_vault_key, take_vault_key, with_keyring_async, with_keyring_slot_async,
};
use crate::commands::lever::store;
use crate::commands::lever::tests::enrol::key_slot_guard;
use crate::commands::lever::tests::keyring::keyring_guard;
use crate::commands::lever::unlock::{
    lock_with_dirs_blocking, status_with_dir, unlock_with_dir, LeverUnlockError,
};
use crate::lever::crypto::{self, VAULT_KEY_SIZE};
use crate::lever::sync::{seal, SUPPORTED_KDF_VERSION};
use crate::lever::vault_keyring::{
    restore_vault_key, FailingVaultKeyring, MemoryVaultKeyring, VaultKeyring, VaultKeyringError,
};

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

fn enable_remember(config_dir: &std::path::Path) {
    std::fs::create_dir_all(config_dir).expect("config dir");
    crate::config::load_mutate_write(config_dir, |settings| {
        settings.lever.remember_vault_key = true;
    })
    .expect("enable rememberVaultKey");
}

fn disable_remember(config_dir: &std::path::Path) {
    std::fs::create_dir_all(config_dir).expect("config dir");
    crate::config::load_mutate_write(config_dir, |settings| {
        settings.lever.remember_vault_key = false;
    })
    .expect("disable rememberVaultKey");
}

struct RecordingKeyring {
    saves: Mutex<Vec<[u8; VAULT_KEY_SIZE]>>,
    values: Mutex<std::collections::HashMap<String, [u8; VAULT_KEY_SIZE]>>,
}

impl RecordingKeyring {
    fn new() -> Self {
        Self {
            saves: Mutex::new(Vec::new()),
            values: Mutex::new(std::collections::HashMap::new()),
        }
    }

    fn save_count(&self) -> usize {
        self.saves.lock().expect("recording keyring saves").len()
    }
}

impl VaultKeyring for RecordingKeyring {
    fn save(&self, account: &str, key: &[u8; VAULT_KEY_SIZE]) -> Result<(), String> {
        self.saves
            .lock()
            .expect("recording keyring saves")
            .push(*key);
        self.values
            .lock()
            .expect("recording keyring values")
            .insert(account.to_string(), *key);
        Ok(())
    }

    fn load(&self, account: &str) -> Result<Option<[u8; VAULT_KEY_SIZE]>, VaultKeyringError> {
        Ok(self
            .values
            .lock()
            .expect("recording keyring values")
            .get(account)
            .copied())
    }

    fn delete(&self, account: &str) -> Result<(), VaultKeyringError> {
        self.values
            .lock()
            .expect("recording keyring values")
            .remove(account);
        Ok(())
    }
}

fn save_keyring_for_test(
    keyring: &dyn VaultKeyring,
    credential: &store::LeverCredential,
    key: &[u8; VAULT_KEY_SIZE],
) {
    crate::lever::vault_keyring::save_vault_key(keyring, credential, key).expect("seed keyring");
}

struct DelayedKeyring {
    entered: std::sync::mpsc::Sender<()>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    key: [u8; VAULT_KEY_SIZE],
}

impl VaultKeyring for DelayedKeyring {
    fn save(&self, _account: &str, _key: &[u8; VAULT_KEY_SIZE]) -> Result<(), String> {
        Ok(())
    }

    fn load(&self, _account: &str) -> Result<Option<[u8; VAULT_KEY_SIZE]>, VaultKeyringError> {
        self.entered.send(()).expect("restore entered");
        self.release
            .lock()
            .expect("delayed keyring lock")
            .recv()
            .expect("restore released");
        Ok(Some(self.key))
    }

    fn delete(&self, _account: &str) -> Result<(), VaultKeyringError> {
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(clippy::await_holding_lock)]
async fn lock_before_delayed_unlock_leaves_memory_and_keyring_empty() {
    let owner = "usr_unlock_lock_before_delayed_commit";
    let _keyring_guard = keyring_guard();
    let _guard = key_slot_guard();
    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    let config = dir.path().join("injected-config");
    enable_remember(&config);
    let key = crypto::new_vault_key().expect("vault key");
    forget_vault_key(owner);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v1/sync/vault/key"))
        .respond_with(GatedResponse {
            entered: entered_tx,
            release: std::sync::Mutex::new(release_rx),
            body: key_body(&key, owner),
        })
        .mount(&server)
        .await;
    let keyring = Arc::new(RecordingKeyring::new());
    let credential = store::load(&store::credential_path_in(dir.path())).expect("credential");

    let error = with_keyring_async(keyring.clone(), || async {
        let unlock_dir = dir.path().to_path_buf();
        let unlock_config = config.clone();
        let unlock = tokio::spawn(async move {
            unlock_with_dir(&unlock_dir, &unlock_config, PASSWORD)
                .await
                .expect_err("the stale unlock is refused")
        });
        entered_rx.recv().expect("the unlock request started");
        let lock_config = config.clone();
        let lock_credential = credential.clone();
        let lock = std::thread::spawn(move || {
            crate::commands::lever::enrol::lock_vault_key(&lock_config, &lock_credential)
                .expect("lock completes before delayed unlock")
        });
        lock.join().expect("lock thread finishes");
        release_tx.send(()).expect("release the delayed unlock");
        unlock.await.expect("unlock task finishes")
    })
    .await;
    assert!(matches!(error, LeverUnlockError::OperationSuperseded));
    assert_eq!(error.kind(), "lever_vault_locked");
    assert_eq!(
        error.to_string(),
        "lever_unlock: this vault operation was superseded by a lock or another vault operation; unlock with the encryption password again"
    );
    assert_eq!(keyring.save_count(), 0, "no post-lock keyring save");
    assert_eq!(take_vault_key(owner), None);
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &credential).expect("keyring read"),
        None
    );
    forget_vault_key(owner);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(clippy::await_holding_lock)]
async fn unlock_reads_remember_at_commit_not_before_the_network_response() {
    let owner = "usr_unlock_commit_time_preference";
    let _keyring_guard = keyring_guard();
    let _guard = key_slot_guard();
    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    let config = dir.path().join("injected-config");
    enable_remember(&config);
    let key = crypto::new_vault_key().expect("vault key");
    forget_vault_key(owner);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v1/sync/vault/key"))
        .respond_with(GatedResponse {
            entered: entered_tx,
            release: std::sync::Mutex::new(release_rx),
            body: key_body(&key, owner),
        })
        .mount(&server)
        .await;
    let keyring = Arc::new(MemoryVaultKeyring::new());
    let credential = store::load(&store::credential_path_in(dir.path())).expect("credential");

    with_keyring_async(keyring.clone(), || async {
        let unlock_dir = dir.path().to_path_buf();
        let unlock_config = config.clone();
        let unlock = tokio::spawn(async move {
            unlock_with_dir(&unlock_dir, &unlock_config, PASSWORD)
                .await
                .expect("unlock commits with the current preference")
        });
        entered_rx.recv().expect("the unlock request started");
        disable_remember(&config);
        release_tx.send(()).expect("release the delayed unlock");
        unlock.await.expect("unlock task finishes");
    })
    .await;

    assert!(
        take_vault_key(owner).is_some(),
        "the key is retained in memory"
    );
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &credential).expect("keyring read"),
        None,
        "the commit reads the preference changed while the response was paused"
    );
    forget_vault_key(owner);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn unlock_after_lock_starts_a_fresh_operation_and_succeeds() {
    let owner = "usr_unlock_after_lock";
    let _keyring_guard = keyring_guard();
    let _guard = key_slot_guard();
    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    let config = dir.path().join("injected-config");
    enable_remember(&config);
    let key = crypto::new_vault_key().expect("vault key");
    forget_vault_key(owner);
    mount_key(&server, key_body(&key, owner)).await;
    let credential = store::load(&store::credential_path_in(dir.path())).expect("credential");
    let keyring = Arc::new(MemoryVaultKeyring::new());
    save_keyring_for_test(keyring.as_ref(), &credential, &[1u8; VAULT_KEY_SIZE]);

    let outcome = with_keyring_async(keyring.clone(), || async {
        crate::commands::lever::enrol::lock_vault_key(&config, &credential).expect("lock");
        unlock_with_dir(dir.path(), &config, PASSWORD)
            .await
            .expect("a fresh unlock after Lock succeeds")
    })
    .await;

    assert!(outcome.unlocked);
    assert_eq!(take_vault_key(owner), Some(key));
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &credential).expect("keyring read"),
        None,
        "Lock disabled rememberVaultKey, so the fresh commit does not save"
    );
    forget_vault_key(owner);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn unlock_uses_the_injected_config_dir_for_keyring_save() {
    let owner = "usr_unlock_injected_config";
    let _keyring_guard = keyring_guard();
    let _guard = key_slot_guard();
    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    let config = dir.path().join("injected-config");
    enable_remember(&config);
    let key = crypto::new_vault_key().expect("vault key");
    forget_vault_key(owner);
    mount_key(&server, key_body(&key, owner)).await;
    let keyring = Arc::new(MemoryVaultKeyring::new());

    with_keyring_async(keyring.clone(), || async {
        unlock_with_dir(dir.path(), &config, PASSWORD)
            .await
            .expect("unlock")
    })
    .await;

    let credential = store::load(&store::credential_path_in(dir.path())).expect("credential");
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &credential).expect("keyring read"),
        Some(key),
        "the injected settings directory enabled the keyring save"
    );
    assert!(!dir.path().join("settings.json").exists());
    forget_vault_key(owner);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn password_unlock_wins_over_a_delayed_keyring_restore() {
    let owner = "usr_unlock_delayed_restore";
    let _keyring_guard = keyring_guard();
    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    let config = dir.path().join("injected-config");
    let remembered = [1u8; VAULT_KEY_SIZE];
    let recovered = crypto::new_vault_key().expect("vault key");
    forget_vault_key(owner);
    mount_key(&server, key_body(&recovered, owner)).await;
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let keyring = Arc::new(DelayedKeyring {
        entered: entered_tx,
        release: std::sync::Mutex::new(release_rx),
        key: remembered,
    });
    with_keyring_slot_async(Some(keyring), || async {
        let credential = store::load(&store::credential_path_in(dir.path())).expect("credential");
        let restore = tokio::task::spawn_blocking(move || {
            crate::commands::lever::restore_keyring_if_remembered(true, &credential)
        });
        entered_rx.recv().expect("the keyring load started");

        unlock_with_dir(dir.path(), &config, PASSWORD)
            .await
            .expect("unlock wins while restore is blocked");
        assert_eq!(take_vault_key(owner), Some(recovered));
        release_tx.send(()).expect("release the delayed restore");
        restore.await.expect("restore finishes");
        assert_eq!(
            take_vault_key(owner),
            Some(recovered),
            "the delayed keyring result did not replace the newer recovered key"
        );
        forget_vault_key(owner);
    })
    .await;
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn lock_reports_a_partial_keyring_removal() {
    let owner = "usr_lock_partial";
    let _keyring_guard = keyring_guard();
    let _guard = key_slot_guard();
    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    let config = dir.path().join("injected-config");
    enable_remember(&config);
    crate::commands::lever::enrol::put_vault_key(owner, [2u8; VAULT_KEY_SIZE]);

    let outcome =
        crate::commands::lever::enrol::with_keyring(Arc::new(FailingVaultKeyring), || {
            lock_with_dirs_blocking(dir.path(), &config)
        })
        .expect("local lock completes");
    assert!(outcome.locked);
    assert!(!outcome.keyring_removed);
    assert!(outcome.remember_disabled);
    assert!(outcome.status.contains("may remain"));
    let wire = serde_json::to_value(&outcome).expect("lock outcome serializes");
    assert_eq!(wire["locked"], true);
    assert_eq!(wire["keyringRemoved"], false);
    assert_eq!(wire["rememberDisabled"], true);
    assert!(
        !crate::config::load_settings(&config)
            .lever
            .remember_vault_key
    );
    assert_eq!(take_vault_key(owner), None);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // the process-global vault-key slot must stay serialized
async fn unlock_recovers_the_exact_key_and_status_reports_it() {
    let owner = "usr_unlock_recovery";
    let _keyring_guard = keyring_guard();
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

    let outcome = unlock_with_dir(dir.path(), &dir.path().join("injected-config"), PASSWORD)
        .await
        .expect("unlock");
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
    let _keyring_guard = keyring_guard();
    let _guard = key_slot_guard();
    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    let key = crypto::new_vault_key().expect("vault key");
    forget_vault_key(owner);
    mount_key(&server, key_body(&key, owner)).await;

    let error = unlock_with_dir(
        dir.path(),
        &dir.path().join("injected-config"),
        "wrong password",
    )
    .await
    .expect_err("wrong password");
    assert!(matches!(error, LeverUnlockError::WrongPassword));
    assert_eq!(error.kind(), "lever_wrong_password");
    assert_eq!(take_vault_key(owner), None);

    let error = unlock_with_dir(dir.path(), &dir.path().join("injected-config"), "short")
        .await
        .expect_err("short password");
    assert!(matches!(error, LeverUnlockError::BadPassword));
    assert_eq!(take_vault_key(owner), None);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // the process-global vault-key slot must stay serialized
async fn unenrolled_rows_are_refused() {
    let owner = "usr_unlock_unenrolled";
    let _keyring_guard = keyring_guard();
    let _guard = key_slot_guard();
    let server = MockServer::start().await;
    let dir = fixture(&server, owner);
    forget_vault_key(owner);
    mount_key(&server, serde_json::json!({"has_vault_key": false})).await;

    let error = unlock_with_dir(dir.path(), &dir.path().join("injected-config"), PASSWORD)
        .await
        .expect_err("unenrolled");
    assert!(matches!(error, LeverUnlockError::NotEnrolled));
    assert_eq!(take_vault_key(owner), None);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // the process-global vault-key slot must stay serialized
async fn unsupported_kdf_versions_are_refused_before_unwrapping() {
    let owner = "usr_unlock_unsupported_kdf";
    let _keyring_guard = keyring_guard();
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

    let error = unlock_with_dir(dir.path(), &dir.path().join("injected-config"), PASSWORD)
        .await
        .expect_err("unsupported KDF");
    assert!(matches!(error, LeverUnlockError::KdfUnsupported));
    assert_eq!(take_vault_key(owner), None);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // the process-global vault-key slot must stay serialized
async fn status_is_accurate_when_unpaired_and_offline() {
    let owner = "usr_unlock_offline_status";
    let _keyring_guard = keyring_guard();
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
