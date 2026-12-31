//! THE OS KEYRING SEAM'S TESTS (Task 3) — opt-in save, restart restore, no-overwrite,
//! Lock/Forget, and failing-keyring graceful fallback.
//!
//! These tests live in their own file because `tests/enrol.rs` was at exactly its
//! 1000-code-line hard gate and this feature added ~200 lines of tests. ADR 0113's
//! "split on a subject boundary": the keyring seam is a subject of its own.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::commands::lever::enrol::forget_vault_key;
use crate::commands::lever::enrol::{
    lock_vault_key, put_vault_key, restore_keyring_if_remembered, save_keyring_if_remembered,
    take_vault_key, with_keyring, VaultKeyStore,
};
use crate::commands::lever::store;
use crate::commands::lever::tests::enrol::{key_slot_guard, Fixture};
use crate::lever::crypto::{self, VAULT_KEY_SIZE};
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
        let deleted = *self.deleted.lock().expect("delayed keyring deleted state");
        if deleted {
            Ok(None)
        } else {
            Ok(Some(self.key))
        }
    }

    fn delete(&self, _account: &str) -> Result<(), VaultKeyringError> {
        *self.deleted.lock().expect("delayed keyring deleted state") = true;
        Ok(())
    }
}

#[test]
fn put_if_missing_refuses_an_owner_blocked_by_lock() {
    let store = VaultKeyStore::new();
    store.block_restores(OWNER);

    assert!(!store.put_if_missing(OWNER, [1u8; VAULT_KEY_SIZE]));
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

    let restore = std::thread::spawn({
        let keyring = keyring.clone();
        let credential = credential.clone();
        move || {
            crate::commands::lever::enrol::set_keyring(keyring.clone());
            restore_keyring_if_remembered(true, &credential)
        }
    });
    entered_rx.recv().expect("the keyring load started");
    // This is the write unlock/enrolment performs while the old keyring load is blocked.
    put_vault_key(OWNER, newer);
    release_tx.send(()).expect("release the delayed restore");
    restore.join().expect("restore finishes");

    assert_eq!(
        take_vault_key(OWNER),
        Some(newer),
        "the delayed keyring result did not replace the newer key"
    );
    forget_vault_key(OWNER);
    crate::commands::lever::enrol::set_keyring(Arc::new(MemoryVaultKeyring::new()));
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
    crate::commands::lever::enrol::set_keyring(keyring.clone());

    let restore_credential = credential.clone();
    let restore = std::thread::spawn(move || {
        restore_keyring_if_remembered(true, &restore_credential);
    });
    entered_rx.recv().expect("the keyring load started");

    // Lock runs while load is blocked. It invalidates the owner before deleting the
    // entry; the delayed load is released only after Lock has returned.
    let outcome = lock_vault_key(&config.config_dir, &fixture.credential_dir, OWNER)
        .expect("lock succeeds while restore is blocked");
    assert!(outcome.keyring_removed);
    assert!(outcome.remember_disabled);
    release_tx.send(()).expect("release the delayed restore");
    restore.join().expect("restore finishes");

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
    crate::commands::lever::enrol::set_keyring(Arc::new(MemoryVaultKeyring::new()));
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
        lock_vault_key(&config.config_dir, &fixture.credential_dir, OWNER)
            .expect("the lock succeeds")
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
        lock_vault_key(&config.config_dir, &fixture.credential_dir, OWNER)
            .expect("the local lock still completes")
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
