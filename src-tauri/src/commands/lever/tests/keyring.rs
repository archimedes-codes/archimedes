//! THE OS KEYRING SEAM'S TESTS (Task 3) — opt-in save, restart restore, no-overwrite,
//! Lock/Forget, and failing-keyring graceful fallback.
//!
//! These tests live in their own file because `tests/enrol.rs` was at exactly its
//! 1000-code-line hard gate and this feature added ~200 lines of tests. ADR 0113's
//! "split on a subject boundary": the keyring seam is a subject of its own.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use base64::Engine as _;

use crate::commands::lever::enrol::forget_vault_key;
use crate::commands::lever::enrol::{
    enrol_with_vaulter_in_dirs, lock_vault_key, put_vault_key, restore_keyring_if_remembered,
    save_keyring_if_remembered, take_vault_key, with_keyring, LeverEnrolError, VaultKeyStore,
    Vaulter,
};
use crate::commands::lever::store;
use crate::commands::lever::tests::enrol::{key_slot_guard, Fixture};
use crate::lever::client::types::{VaultPut, VaultRead};
use crate::lever::crypto::{self, VAULT_KEY_SIZE};
use crate::lever::sync::SUPPORTED_KDF_VERSION;
use crate::lever::vault_keyring::{
    restore_vault_key, save_vault_key, FailingVaultKeyring, MemoryVaultKeyring, VaultKeyring,
    VaultKeyringError,
};

const OWNER: &str = "usr_keyring_test_owner";

/// A slot guard for the keyring slot, so keyring tests do not race each other.
pub(crate) fn keyring_guard() -> MutexGuard<'static, ()> {
    use std::sync::{Mutex, OnceLock};
    static KEYRING_SLOT: OnceLock<Mutex<()>> = OnceLock::new();
    KEYRING_SLOT
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Enable `rememberVaultKey` in a temp config dir.
struct GatedVaulter {
    entered: std::sync::mpsc::Sender<()>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
    read: VaultRead,
    unknown: bool,
}

impl Vaulter for GatedVaulter {
    fn read_vault(
        &self,
        _credential_dir: &std::path::Path,
        _credential: &store::LeverCredential,
    ) -> Result<VaultRead, LeverEnrolError> {
        Ok(self.read.clone())
    }

    fn write_vault(
        &self,
        _credential_dir: &std::path::Path,
        _credential: &store::LeverCredential,
        _body: &VaultPut,
    ) -> Result<(), LeverEnrolError> {
        self.entered.send(()).expect("enrolment write entered");
        self.release
            .lock()
            .expect("enrolment release lock")
            .recv()
            .expect("enrolment write released");
        if self.unknown {
            Err(LeverEnrolError::Unreachable(
                "connection lost after write".into(),
            ))
        } else {
            Ok(())
        }
    }
}

fn populated_vault_miss() -> VaultRead {
    VaultRead {
        kdf_params: serde_json::json!({ "iterations": 4_000 }).to_string(),
        kdf_version: SUPPORTED_KDF_VERSION,
        kdf_salt: base64::engine::general_purpose::STANDARD.encode(b"0123456789abcdef"),
        has_vault_key: false,
    }
}

fn disable_remember(config_dir: &std::path::Path) {
    std::fs::create_dir_all(config_dir).expect("config dir");
    crate::config::load_mutate_write(config_dir, |s| {
        s.lever.remember_vault_key = false;
    })
    .expect("disable rememberVaultKey");
}

fn enable_remember(config_dir: &std::path::Path) {
    std::fs::create_dir_all(config_dir).expect("config dir");
    crate::config::load_mutate_write(config_dir, |s| {
        s.lever.remember_vault_key = true;
    })
    .expect("enable rememberVaultKey");
}

/// A temp config dir for the keyring tests.
struct ConfigFixture {
    _dir: tempfile::TempDir,
    config_dir: PathBuf,
}

impl ConfigFixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let config_dir = dir.path().join("config");
        Self {
            _dir: dir,
            config_dir,
        }
    }
}

fn fixture_key() -> [u8; VAULT_KEY_SIZE] {
    crypto::new_vault_key().expect("a key")
}

struct DelayedKeyring {
    entered: std::sync::mpsc::Sender<()>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
    key: [u8; VAULT_KEY_SIZE],
    deleted: Mutex<bool>,
}

impl DelayedKeyring {
    fn new(
        entered: std::sync::mpsc::Sender<()>,
        release: std::sync::mpsc::Receiver<()>,
        key: [u8; VAULT_KEY_SIZE],
    ) -> Self {
        Self {
            entered,
            release: Mutex::new(release),
            key,
            deleted: Mutex::new(false),
        }
    }
    fn is_deleted(&self) -> bool {
        *self.deleted.lock().expect("delayed keyring deleted state")
    }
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
        // Return the captured key even if Lock deleted the entry while this load was
        // blocked. The generation check, not keyring deletion, must reject the stale Some.
        Ok(Some(self.key))
    }

    fn delete(&self, _account: &str) -> Result<(), VaultKeyringError> {
        *self.deleted.lock().expect("delayed keyring deleted state") = true;
        Ok(())
    }
}

#[test]
fn lock_refuses_a_credential_whose_owner_does_not_match() {
    const OWNER: &str = "usr_lock_owner_mismatch";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let other = store::LeverCredential {
        owner_hint: "usr_different_lock_owner".into(),
        ..credential
    };
    let keyring = Arc::new(MemoryVaultKeyring::new());
    save_vault_key(keyring.as_ref(), &other, &[2u8; VAULT_KEY_SIZE]).expect("save other");
    let result = with_keyring(keyring.clone(), || {
        VaultKeyStore::new().lock(OWNER, &other, Some(keyring.clone()), || true)
    });
    assert!(result.is_err());
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &other).expect("other keyring read"),
        Some([2u8; VAULT_KEY_SIZE])
    );
}

#[test]
fn operation_token_waits_for_the_gate_instead_of_rejecting_contention() {
    const OWNER: &str = "usr_operation_gate_contention";
    let store = Arc::new(VaultKeyStore::new());
    let config = ConfigFixture::new();
    let credential = store::LeverCredential {
        base_url: "https://lever.example".into(),
        token: "test-token".into(),
        owner_hint: OWNER.into(),
        paired_at: 0,
    };
    let _gate = store.cleanup_gate();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (token_tx, token_rx) = std::sync::mpsc::channel();
    let capture_store = store.clone();
    let capture = std::thread::spawn(move || {
        entered_tx.send(()).expect("capture started");
        let token = capture_store.operation_token();
        token_tx.send(token).expect("capture returns a token");
    });
    entered_rx.recv().expect("capture thread started");
    assert!(
        token_rx.try_recv().is_err(),
        "capture must wait for the gate, not answer contention"
    );
    drop(_gate);
    let token = token_rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("capture completes after the gate is released");
    capture.join().expect("capture finishes");
    assert!(store.commit_operation(
        OWNER,
        [4u8; VAULT_KEY_SIZE],
        token,
        &credential,
        &config.config_dir,
    ));
    assert_eq!(store.get(OWNER), Some([4u8; VAULT_KEY_SIZE]));
}

#[test]
fn superseded_enrolment_error_has_the_exact_locked_kind_and_recovery_message() {
    let error = LeverEnrolError::OperationSuperseded;
    assert_eq!(error.kind(), "lever_vault_locked");
    assert_eq!(
        error.to_string(),
        "lever_enrol: this vault operation was superseded by a lock or another vault operation; unlock with the encryption password before trying again"
    );
    let wire = tauri::ipc::InvokeError::from(error).0;
    assert_eq!(wire["kind"], "lever_vault_locked");
    assert_eq!(
        wire["message"],
        "lever_enrol: this vault operation was superseded by a lock or another vault operation; unlock with the encryption password before trying again"
    );
}

#[test]
fn lock_before_delayed_enrolment_success_leaves_memory_and_keyring_empty() {
    const OWNER: &str = "usr_enrol_lock_before_success";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let config = ConfigFixture::new();
    enable_remember(&config.config_dir);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let keyring = Arc::new(MemoryVaultKeyring::new());
    forget_vault_key(OWNER);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let vaulter = Arc::new(GatedVaulter {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        read: populated_vault_miss(),
        unknown: false,
    });

    with_keyring(keyring.clone(), || {
        let enrol = std::thread::spawn({
            let credential_dir = fixture.credential_dir.clone();
            let config_dir = config.config_dir.clone();
            let vaulter = vaulter.clone();
            move || {
                crate::commands::lever::enrol::enrol_with_vaulter_in_dirs(
                    &credential_dir,
                    &config_dir,
                    "correct horse battery staple",
                    Some(vaulter),
                )
                .expect_err("the stale enrolment is refused")
            }
        });
        entered_rx.recv().expect("the enrolment write started");
        let lock_result = lock_vault_key(&config.config_dir, &credential).expect("lock");
        assert!(lock_result.keyring_removed);
        release_tx.send(()).expect("release the enrolment write");
        let error = enrol.join().expect("enrolment finishes");
        assert!(matches!(error, LeverEnrolError::OperationSuperseded));
        assert_eq!(error.kind(), "lever_vault_locked");
        assert_eq!(
            error.to_string(),
            "lever_enrol: this vault operation was superseded by a lock or another vault operation; unlock with the encryption password before trying again"
        );
    });
    assert_eq!(take_vault_key(OWNER), None);
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &credential).expect("keyring read"),
        None
    );
    forget_vault_key(OWNER);
}

#[test]
fn enrol_reads_remember_at_commit_not_before_the_network_write() {
    const OWNER: &str = "usr_enrol_commit_time_preference";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let config = ConfigFixture::new();
    enable_remember(&config.config_dir);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let keyring = Arc::new(MemoryVaultKeyring::new());
    forget_vault_key(OWNER);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let vaulter = Arc::new(GatedVaulter {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        read: populated_vault_miss(),
        unknown: false,
    });

    with_keyring(keyring.clone(), || {
        let enrol = std::thread::spawn({
            let credential_dir = fixture.credential_dir.clone();
            let config_dir = config.config_dir.clone();
            let vaulter = vaulter.clone();
            move || {
                enrol_with_vaulter_in_dirs(
                    &credential_dir,
                    &config_dir,
                    "correct horse battery staple",
                    Some(vaulter),
                )
                .expect("enrolment commits with the current preference")
            }
        });
        entered_rx.recv().expect("the enrolment write started");
        disable_remember(&config.config_dir);
        release_tx.send(()).expect("release the enrolment write");
        enrol.join().expect("enrolment finishes");
    });

    assert!(
        take_vault_key(OWNER).is_some(),
        "the key is retained in memory"
    );
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &credential).expect("keyring read"),
        None,
        "the commit reads the preference changed while the write was paused"
    );
    forget_vault_key(OWNER);
}

#[test]
fn lock_before_delayed_enrolment_unknown_outcome_retains_nothing() {
    const OWNER: &str = "usr_enrol_lock_before_unknown";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let config = ConfigFixture::new();
    enable_remember(&config.config_dir);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let keyring = Arc::new(MemoryVaultKeyring::new());
    forget_vault_key(OWNER);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let vaulter = Arc::new(GatedVaulter {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        read: populated_vault_miss(),
        unknown: true,
    });

    with_keyring(keyring.clone(), || {
        let enrol = std::thread::spawn({
            let credential_dir = fixture.credential_dir.clone();
            let config_dir = config.config_dir.clone();
            let vaulter = vaulter.clone();
            move || {
                enrol_with_vaulter_in_dirs(
                    &credential_dir,
                    &config_dir,
                    "correct horse battery staple",
                    Some(vaulter),
                )
            }
        });
        entered_rx.recv().expect("the enrolment write started");
        let lock_result = lock_vault_key(&config.config_dir, &credential).expect("lock");
        assert!(lock_result.keyring_removed);
        release_tx.send(()).expect("release the enrolment write");
        let error = enrol.join().expect("enrolment finishes");
        let error = error.expect_err("a stale unknown PUT must not claim key retention");
        assert!(matches!(error, LeverEnrolError::OperationSuperseded));
        assert_eq!(error.kind(), "lever_vault_locked");
        assert_eq!(
            error.to_string(),
            "lever_enrol: this vault operation was superseded by a lock or another vault operation; unlock with the encryption password before trying again"
        );
    });
    assert_eq!(take_vault_key(OWNER), None);
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &credential).expect("keyring read"),
        None
    );
    forget_vault_key(OWNER);
}

#[test]
fn stale_unlock_operation_cannot_commit_after_lock() {
    const OWNER: &str = "usr_unlock_stale_operation";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let config = ConfigFixture::new();
    enable_remember(&config.config_dir);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let keyring = Arc::new(MemoryVaultKeyring::new());
    save_vault_key(keyring.as_ref(), &credential, &[1u8; VAULT_KEY_SIZE]).expect("seed keyring");
    forget_vault_key(OWNER);

    let token = crate::commands::lever::enrol::operation_token();
    let outcome = with_keyring(keyring.clone(), || {
        lock_vault_key(&config.config_dir, &credential).expect("lock")
    });
    assert!(outcome.keyring_removed);
    assert!(!crate::commands::lever::enrol::commit_vault_key_operation(
        OWNER,
        [2u8; VAULT_KEY_SIZE],
        token,
        &credential,
        &config.config_dir,
    ));
    assert_eq!(take_vault_key(OWNER), None);
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &credential).expect("keyring read"),
        None
    );

    // A new explicit operation after Lock captures the new generation and may unlock.
    // Lock disabled the preference, so this commit retains memory but does not save.
    let fresh = crate::commands::lever::enrol::operation_token();
    assert!(with_keyring(keyring.clone(), || {
        crate::commands::lever::enrol::commit_vault_key_operation(
            OWNER,
            [3u8; VAULT_KEY_SIZE],
            fresh,
            &credential,
            &config.config_dir,
        )
    }));
    assert_eq!(take_vault_key(OWNER), Some([3u8; VAULT_KEY_SIZE]));
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &credential).expect("keyring read"),
        None,
        "the current preference was read at commit and Lock disabled it"
    );

    // Re-enabling the preference makes a later fresh commit save at commit time.
    enable_remember(&config.config_dir);
    let fresh = crate::commands::lever::enrol::operation_token();
    assert!(with_keyring(keyring.clone(), || {
        crate::commands::lever::enrol::commit_vault_key_operation(
            OWNER,
            [4u8; VAULT_KEY_SIZE],
            fresh,
            &credential,
            &config.config_dir,
        )
    }));
    assert_eq!(take_vault_key(OWNER), Some([4u8; VAULT_KEY_SIZE]));
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &credential).expect("keyring read"),
        Some([4u8; VAULT_KEY_SIZE])
    );
    forget_vault_key(OWNER);
}

#[test]
fn delayed_restore_returns_some_after_delete_but_is_rejected_by_generation() {
    const OWNER: &str = "usr_restore_stale_some_after_lock";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let config = ConfigFixture::new();
    enable_remember(&config.config_dir);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let remembered = [1u8; VAULT_KEY_SIZE];
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let keyring = Arc::new(DelayedKeyring::new(entered_tx, release_rx, remembered));
    forget_vault_key(OWNER);

    with_keyring(keyring.clone(), || {
        let restore_credential = credential.clone();
        let restore =
            std::thread::spawn(move || restore_keyring_if_remembered(true, &restore_credential));
        entered_rx.recv().expect("the keyring load started");
        let outcome = lock_vault_key(&config.config_dir, &credential).expect("lock");
        assert!(outcome.keyring_removed);
        release_tx.send(()).expect("release the delayed restore");
        restore.join().expect("restore finishes");
    });

    assert_eq!(take_vault_key(OWNER), None);
    assert!(keyring.is_deleted());
    forget_vault_key(OWNER);
}

/// ⚠ **REGRESSION (Greptile finding #1):** `restore_remembered_key_at_startup` reads
/// `rememberVaultKey` and loads the credential BEFORE capturing the operation token
/// (which happens inside `restore_keyring_if_remembered`). A Lock that lands between
/// the settings read / credential load and the token capture advances the generation,
/// so the restore captures a FRESH token and reinserts the stale keyring entry after
/// Lock — especially when Lock's keyring deletion failed and the entry remains.
///
/// This test drives the exact window: a DelayedKeyring blocks the keyring load, Lock
/// runs while the load is blocked (advancing the generation and deleting the entry),
/// then the load returns the stale key. The generation check at insertion must refuse
/// the reinsert. The same shape is driven through `restore_remembered_key_at_startup`
/// so the test covers the startup path's own ordering, not only the helper's.
#[test]
fn startup_restore_cannot_reinsert_after_lock_during_keyring_load() {
    const OWNER: &str = "usr_startup_restore_lock_window";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let config = ConfigFixture::new();
    enable_remember(&config.config_dir);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let remembered = [9u8; VAULT_KEY_SIZE];
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let keyring = Arc::new(DelayedKeyring::new(entered_tx, release_rx, remembered));
    forget_vault_key(OWNER);

    with_keyring(keyring.clone(), || {
        let credential_dir = fixture.credential_dir.clone();
        let config_dir = config.config_dir.clone();
        let restore = std::thread::spawn(move || {
            crate::commands::lever::enrol::restore_remembered_key_at_startup(
                &config_dir,
                &credential_dir,
            );
        });
        entered_rx.recv().expect("the keyring load started");
        // Lock runs while the keyring load is blocked. It advances the generation and
        // deletes the entry; the delayed load is released only after Lock returns.
        let outcome = lock_vault_key(&config.config_dir, &credential).expect("lock");
        assert!(outcome.keyring_removed);
        release_tx.send(()).expect("release the delayed restore");
        restore.join().expect("startup restore finishes");
    });

    assert_eq!(
        take_vault_key(OWNER),
        None,
        "a restore that was in flight during Lock must not reinsert the old key"
    );
    assert!(
        keyring.is_deleted(),
        "Lock deleted the persistent entry before the delayed load returned"
    );
    forget_vault_key(OWNER);
}

/// ⚠ **REGRESSION (Greptile finding #1, fresh token after Lock):** even when a restore
/// captures a token AFTER Lock completed (a fresh generation), the ADR 0151
/// restore-permission invariant must still block the reinsert: Lock/re-pair cleanup
/// blocks restores until a successful explicit unlock/enrolment commit clears the
/// block. This test proves a restore attempted with a fresh token after Lock — with
/// the keyring entry still present because Lock's deletion failed — cannot reinsert.
#[test]
fn restore_after_lock_with_fresh_token_is_blocked_until_explicit_unlock() {
    const OWNER: &str = "usr_restore_after_lock_fresh_token";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let config = ConfigFixture::new();
    enable_remember(&config.config_dir);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let remembered = [5u8; VAULT_KEY_SIZE];

    // Seed the keyring with a key, then Lock with a FAILING keyring so the entry
    // remains in the persistent store while memory is cleared and the preference is
    // disabled.
    let keyring = Arc::new(MemoryVaultKeyring::new());
    save_vault_key(keyring.as_ref(), &credential, &remembered).expect("seed keyring");
    forget_vault_key(OWNER);
    let outcome = with_keyring(Arc::new(FailingVaultKeyring), || {
        lock_vault_key(&config.config_dir, &credential).expect("lock with failing keyring")
    });
    assert!(
        !outcome.keyring_removed,
        "the failing keyring could not delete"
    );
    assert_eq!(take_vault_key(OWNER), None, "memory was cleared by Lock");

    // Re-enable the preference (as a user would) and install a keyring whose entry
    // still holds the old key. A restore with a FRESH token captured after Lock must
    // still be refused until an explicit unlock/enrolment commit clears the block.
    enable_remember(&config.config_dir);
    with_keyring(keyring.clone(), || {
        restore_keyring_if_remembered(true, &credential);
    });
    assert_eq!(
        take_vault_key(OWNER),
        None,
        "a restore after Lock must not reinsert until an explicit unlock/enrolment commit"
    );

    // A successful explicit commit (the unlock/enrolment path) clears the block and
    // advances the generation; only then may a restore insert.
    let fresh = crate::commands::lever::enrol::operation_token();
    assert!(with_keyring(keyring.clone(), || {
        crate::commands::lever::enrol::commit_vault_key_operation(
            OWNER,
            [6u8; VAULT_KEY_SIZE],
            fresh,
            &credential,
            &config.config_dir,
        )
    }));
    assert_eq!(take_vault_key(OWNER), Some([6u8; VAULT_KEY_SIZE]));
    forget_vault_key(OWNER);
}

#[test]
fn lock_uses_the_loaded_credential_not_a_repaired_credential() {
    const OWNER: &str = "usr_lock_loaded_credential";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let config = ConfigFixture::new();
    let loaded = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the loaded credential");
    let repaired = store::LeverCredential {
        owner_hint: "usr_repaired_sentinel".into(),
        ..loaded.clone()
    };
    let keyring = Arc::new(MemoryVaultKeyring::new());
    save_vault_key(keyring.as_ref(), &loaded, &[1u8; VAULT_KEY_SIZE]).expect("save loaded");
    save_vault_key(keyring.as_ref(), &repaired, &[2u8; VAULT_KEY_SIZE]).expect("save repaired");
    store::save(
        &store::credential_path_in(&fixture.credential_dir),
        &repaired,
    )
    .expect("repair the credential after the caller loaded it");

    let outcome = with_keyring(keyring.clone(), || {
        lock_vault_key(&config.config_dir, &loaded).expect("lock the loaded credential")
    });
    assert!(outcome.keyring_removed);
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &loaded).expect("loaded identity"),
        None
    );
    assert_eq!(
        restore_vault_key(keyring.as_ref(), &repaired).expect("repaired identity"),
        Some([2u8; VAULT_KEY_SIZE]),
        "Lock must never delete the credential that replaced the loaded one"
    );
    forget_vault_key(OWNER);
    forget_vault_key("usr_repaired_sentinel");
}

#[test]
fn lock_status_reports_removed_keyring_when_preference_disable_fails() {
    const OWNER: &str = "usr_lock_partial_status";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let config = ConfigFixture::new();
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let keyring = Arc::new(MemoryVaultKeyring::new());
    let outcome = with_keyring(keyring.clone(), || {
        lock_vault_key(&config.config_dir, &credential).expect("lock with partial persistence")
    });
    assert!(outcome.keyring_removed);
    assert!(!outcome.remember_disabled);
    assert!(outcome.status.contains("keyring entry removed"));
    assert!(outcome.status.contains("could not be disabled"));
    assert!(!outcome.status.contains("keyring entry may remain"));
}

#[test]
fn put_if_missing_refuses_a_restore_with_a_stale_generation() {
    let store = VaultKeyStore::new();
    let stale = store.operation_token();
    store.forget_production(OWNER);

    assert!(!store.put_restored_at_token(OWNER, [1u8; VAULT_KEY_SIZE], stale,));
    assert_eq!(store.get(OWNER), None);
}

#[test]
fn put_if_missing_is_atomic_and_preserves_an_existing_key() {
    let store = VaultKeyStore::new();
    let restored = [1u8; VAULT_KEY_SIZE];
    let newer = [2u8; VAULT_KEY_SIZE];

    assert!(store.put_if_missing(OWNER, restored));
    assert!(!store.put_if_missing(OWNER, newer));
    assert_eq!(store.get(OWNER), Some(restored));
}

#[test]
fn a_delayed_restore_cannot_overwrite_a_newer_in_memory_key() {
    const OWNER: &str = "usr_keyring_delayed_restore";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let remembered = [1u8; VAULT_KEY_SIZE];
    let newer = [2u8; VAULT_KEY_SIZE];
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let keyring = Arc::new(DelayedKeyring::new(entered_tx, release_rx, remembered));
    forget_vault_key(OWNER);

    with_keyring(keyring.clone(), || {
        let restore = std::thread::spawn({
            let credential = credential.clone();
            move || restore_keyring_if_remembered(true, &credential)
        });
        entered_rx.recv().expect("the keyring load started");
        // This is the write unlock/enrolment performs while the old keyring load is blocked.
        put_vault_key(OWNER, newer);
        release_tx.send(()).expect("release the delayed restore");
        restore.join().expect("restore finishes");
    });

    assert_eq!(
        take_vault_key(OWNER),
        Some(newer),
        "the delayed keyring result did not replace the newer key"
    );
    forget_vault_key(OWNER);
}

#[test]
fn lock_while_a_delayed_restore_is_blocked_leaves_the_key_absent() {
    const OWNER: &str = "usr_keyring_lock_during_restore";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let config = ConfigFixture::new();
    enable_remember(&config.config_dir);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let remembered = [1u8; VAULT_KEY_SIZE];
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let keyring = Arc::new(DelayedKeyring::new(entered_tx, release_rx, remembered));
    forget_vault_key(OWNER);

    with_keyring(keyring.clone(), || {
        let restore_credential = credential.clone();
        let restore = std::thread::spawn(move || {
            restore_keyring_if_remembered(true, &restore_credential);
        });
        entered_rx.recv().expect("the keyring load started");

        // Lock runs while load is blocked. It invalidates the owner before deleting the
        // entry; the delayed load is released only after Lock has returned.
        let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
            .expect("the credential reads");
        let outcome = lock_vault_key(&config.config_dir, &credential)
            .expect("lock succeeds while restore is blocked");
        assert!(outcome.keyring_removed);
        assert!(outcome.remember_disabled);
        release_tx.send(()).expect("release the delayed restore");
        restore.join().expect("restore finishes");
    });

    assert_eq!(
        take_vault_key(OWNER),
        None,
        "a restore that was in flight during Lock must not reinsert the old key"
    );
    assert!(
        keyring.is_deleted(),
        "Lock deleted the persistent entry before the delayed load returned"
    );
    assert!(
        !crate::config::load_settings(&config.config_dir)
            .lever
            .remember_vault_key,
        "Lock disabled the preference"
    );
    forget_vault_key(OWNER);
}

/// ⚠ **OPT-IN SAVE:** when `remember` is true and the keyring is installed,
/// the save function writes the exact 32-byte WK to the OS keyring.
#[test]
fn save_keyring_writes_the_key_when_remember_is_enabled() {
    let _keyring_guard = keyring_guard();

    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let key = fixture_key();

    let keyring = Arc::new(MemoryVaultKeyring::new());
    with_keyring(keyring.clone(), || {
        save_keyring_if_remembered(true, &credential, &key);
    });

    let saved = restore_vault_key(keyring.as_ref(), &credential).expect("load from keyring");
    assert_eq!(
        saved,
        Some(key),
        "the WK was saved to the OS keyring when rememberVaultKey is enabled"
    );
}

/// ⚠ **OPT-OUT:** when `remember` is false, the save function does NOT write
/// to the keyring.
#[test]
fn save_keyring_does_not_write_when_remember_is_disabled() {
    let _keyring_guard = keyring_guard();

    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let key = fixture_key();

    let keyring = Arc::new(MemoryVaultKeyring::new());
    with_keyring(keyring.clone(), || {
        save_keyring_if_remembered(false, &credential, &key);
    });

    let saved = restore_vault_key(keyring.as_ref(), &credential).expect("load from keyring");
    assert!(
        saved.is_none(),
        "the WK was NOT saved to the keyring when rememberVaultKey is disabled"
    );
}

/// ⚠ **FAILING KEYRING SAVE:** when the keyring write fails, the function does
/// not panic — it logs and returns. The in-memory key is unaffected.
#[test]
fn save_keyring_with_a_failing_keyring_does_not_panic() {
    let _keyring_guard = keyring_guard();

    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let key = fixture_key();

    with_keyring(Arc::new(FailingVaultKeyring), || {
        save_keyring_if_remembered(true, &credential, &key);
    });
}

/// ⚠ **SIMULATED RESTART RESTORE:** a key saved to the keyring in a "previous
/// session" is restored into the process-global store at startup.
#[test]
fn a_remembered_key_is_restored_into_the_store_on_restart() {
    const OWNER: &str = "usr_keyring_restore_restart";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();

    let fixture = Fixture::new();
    fixture.pair(OWNER);

    let keyring = Arc::new(MemoryVaultKeyring::new());
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let key = fixture_key();

    // Simulate a previous session: save the key to the keyring.
    save_vault_key(keyring.as_ref(), &credential, &key).expect("save to keyring");

    // Simulate a restart: the store has no key for this unique owner.
    assert!(
        take_vault_key(OWNER).is_none(),
        "the store starts empty for this unique owner"
    );

    // Restore from the keyring (remember=true).
    with_keyring(keyring.clone(), || {
        restore_keyring_if_remembered(true, &credential);
    });

    assert_eq!(
        take_vault_key(OWNER),
        Some(key),
        "the remembered key was restored into the store"
    );
}

/// ⚠ **NO OVERWRITE OF A NEWER IN-MEMORY KEY:** if the process already holds a
/// key (recovered by password), a keyring restore must NOT overwrite it.
#[test]
fn restore_does_not_overwrite_a_newer_in_memory_key() {
    const OWNER: &str = "usr_keyring_no_overwrite";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();

    let fixture = Fixture::new();
    fixture.pair(OWNER);

    let keyring = Arc::new(MemoryVaultKeyring::new());
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let old_key = [1u8; VAULT_KEY_SIZE];
    let new_key = [2u8; VAULT_KEY_SIZE];

    // The keyring holds an OLD key from a previous session.
    save_vault_key(keyring.as_ref(), &credential, &old_key).expect("save old key");

    // The process already holds a NEWER key (recovered by password unlock).
    put_vault_key(OWNER, new_key);

    // Restore — must NOT overwrite the newer key.
    with_keyring(keyring.clone(), || {
        restore_keyring_if_remembered(true, &credential);
    });

    assert_eq!(
        take_vault_key(OWNER),
        Some(new_key),
        "the newer in-memory key is NOT overwritten by the keyring restore"
    );
}

/// ⚠ **FAILING KEYRING GRACEFUL FALLBACK:** when the keyring is unavailable,
/// restore does not fail — the process boots with no key and the panel offers
/// unlock.
#[test]
fn a_failing_keyring_does_not_fail_restore() {
    const OWNER: &str = "usr_keyring_failing_restore";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();

    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");

    // The keyring is installed but every operation fails.
    with_keyring(Arc::new(FailingVaultKeyring), || {
        restore_keyring_if_remembered(true, &credential);
    });

    assert!(
        take_vault_key(OWNER).is_none(),
        "the store remains empty — the failing keyring did not break boot"
    );
}

/// ⚠ **LOCK/FORGET:** the Lock command removes the key from BOTH process memory
/// AND the OS keyring, and disables `rememberVaultKey`.
#[test]
fn lock_clears_both_stores_and_disables_remember() {
    const OWNER: &str = "usr_keyring_lock_clears";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();

    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let config = ConfigFixture::new();
    enable_remember(&config.config_dir);

    let keyring = Arc::new(MemoryVaultKeyring::new());
    let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
        .expect("the credential reads");
    let key = fixture_key();

    // Set up: key in memory AND in keyring, remember enabled.
    put_vault_key(OWNER, key);
    save_vault_key(keyring.as_ref(), &credential, &key).expect("save to keyring");

    assert!(take_vault_key(OWNER).is_some(), "the key is in memory");

    // Lock.
    let outcome = with_keyring(keyring.clone(), || {
        lock_vault_key(&config.config_dir, &credential).expect("the lock succeeds")
    });
    assert!(outcome.keyring_removed);
    assert!(outcome.status.contains("vault locked"));

    // Memory cleared.
    assert!(
        take_vault_key(OWNER).is_none(),
        "the key was removed from process memory"
    );
    // Keyring cleared.
    let saved = restore_vault_key(keyring.as_ref(), &credential).expect("load from keyring");
    assert!(saved.is_none(), "the key was removed from the OS keyring");
    // Setting disabled.
    let settings = crate::config::load_settings(&config.config_dir);
    assert!(
        !settings.lever.remember_vault_key,
        "rememberVaultKey was disabled so the next boot does not restore"
    );
}

/// ⚠ **LOCK WITH A FAILING KEYRING:** the lock must still clear memory and disable
/// the setting even when the keyring delete fails. The keyring entry may remain,
/// but the setting is off so the next boot will not try to restore it.
#[test]
fn lock_with_a_failing_keyring_still_clears_memory_and_disables_the_setting() {
    const OWNER: &str = "usr_keyring_lock_failing";
    let _keyring_guard = keyring_guard();
    let _key_guard = key_slot_guard();

    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let config = ConfigFixture::new();
    enable_remember(&config.config_dir);

    let key = fixture_key();
    put_vault_key(OWNER, key);

    assert!(take_vault_key(OWNER).is_some(), "the key is in memory");

    // Lock with a failing keyring — memory and the preference still lock, but the
    // outcome must say persistent keyring material may remain.
    let outcome = with_keyring(Arc::new(FailingVaultKeyring), || {
        let credential = store::load(&store::credential_path_in(&fixture.credential_dir))
            .expect("the credential reads");
        lock_vault_key(&config.config_dir, &credential).expect("the local lock still completes")
    });
    assert!(!outcome.keyring_removed);
    assert!(outcome.status.contains("may remain"));

    assert!(
        take_vault_key(OWNER).is_none(),
        "the key was removed from process memory despite the failing keyring"
    );
    let settings = crate::config::load_settings(&config.config_dir);
    assert!(
        !settings.lever.remember_vault_key,
        "rememberVaultKey was disabled despite the failing keyring"
    );
}
