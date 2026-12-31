//! THE VAULT ENROLMENT COMMAND — the one caller of
//! [`seal::vault_wrap_request`], and the place the vault key it seals has to LEAVE.
//!
//! WHY THIS IS A FILE OF ITS OWN AND NOT MORE LINES IN `commands/lever.rs`:
//! `commands/lever.rs` measured **582** code lines when this task landed against
//! it, against a production gate of 800 — so the room left was under 220 lines, and
//! an enrolment command with its eight-variant error family, its IPC envelope, its
//! seam and the doc comments this repo writes could not fit in that without
//! starving the next feature. AGENTS.md's rule for that situation is to SPLIT
//! rather than append, on ADR 0113's "split on a subject boundary": enrolment
//! (`PUT /v1/sync/vault` + the vault key's one journey) is a subject, pairing
//! (`claim` + the credential) is another, and the notifier is a third.
//! `commands/lever.rs` carries the `pub use` below so `commands::lever::lever_enrol`
//! is still the path `lib.rs`'s `generate_handler!` names, and its `tests/` tree
//! keeps gaining children the same way `commands/tasks/tests/` does.
//!
//! ⚠ **THE REQUIREMENT THIS FILE EXISTS TO SATISFY** (ADR 0149, restated verbatim
//! in `crypto::new_vault_key`'s and `seal::vault_wrap_request`'s own docs):
//! *"`new_vault_key()`'s output must reach the session store in the SAME command
//! that seals it."* `new_vault_key` runs EXACTLY ONCE per install and its output is
//! NEVER re-derived: the sealed row is the only durable copy written by first-time
//! enrolment. The separate unlock flow reads the existing wrapped key through lever's
//! authenticated key-delivery route (`GET /v1/sync/vault/key`) and unwraps it with the
//! user's password; it does not mint another key. [`seal::vault_unwrap`] needs the very
//! password whose whole point is that this machine did not keep it. An enrolment that sealed
//! `WK`, returned, and kept no local copy would leave the enrol-then-enable path
//! deadlocked on a password prompt it cannot satisfy.
//!
//! ⚠ **AND THE STORE TASK 5 READS IS TASK 5'S, NOT THIS FILE'S.** What lands here is
//! the SEAM — [`VaultKeyStore`], [`set_vault_key`] and [`take_vault_key`] — in the
//! shape `commands/lever.rs`'s `set_pairer` / pairer-slot pair uses, plus the ONE
//! write at the end of the command. Building the reader Task 5 wires into
//! `lever_sync_now` and `sync_loop`'s corpus cycle is that task's; half-doing it
//! here would leave two writers for one key, which is the failure the ADR sentence
//! exists to prevent. [`take_vault_key`] names its consumer for that reason.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;

use crate::agent::debuglog;
use crate::commands::lever::{LeverConfigDir, LeverCredentialDir};
use crate::lever::client::http::LeverClient;
use crate::lever::client::types::{LeverError, VaultPut, VaultRead};
use crate::lever::crypto::{self, MIN_PASSWORD_RUNES, VAULT_KEY_SIZE};
use crate::lever::store;
use crate::lever::sync::{seal, VaultInputs, SUPPORTED_KDF_VERSION};
use crate::lever::vault_keyring::{self, OsVaultKeyring, VaultKeyring};

// ── the session-scoped vault-key store (the seam Task 5 reads) ───────────────

/// The unwrapped vault keys this process is willing to hold, keyed on the lever
/// **user id**.
///
/// ⚠ **KEYED ON `credential.owner_hint`'s VALUE, which is the lever `users.id`.**
/// `lever_pair` writes that id into the field (it is the AAD's user half) and ADR
/// 0149 names that field as the seam's key. It is NOT the base URL and NOT the
/// device, because a user with two Archimedes installs is ONE vault: two devices
/// sealed under one `WK` must read the same key, and keying on the device would
/// make the second enrolment mint a SECOND `WK` for the same corpus.
///
/// WHY A MAP AND NOT ONE SLOT. The `NOTIFIER` and `PAIRER` slots in the parent
/// module are single-valued because a process holds one client and one credential.
/// This one is keyed because a process can hold SEVERAL vault keys at once —
/// `lever_sync_now` is keyed on `user_key` the same way (`lever/mod.rs`'s per-user
/// state), and a second user enrolling on a shared install must not evict the first
/// user's only copy. The cost is a `HashMap` where a `Mutex<Option<…>>` would do for
/// one user; that is the honest price of not silently losing the other user's key.
///
/// ⚠ **IN MEMORY ONLY, FOR THE LIFE OF THE PROCESS, AND NEVER ON DISK.**
/// `SyncEngine::new`'s doc states the rule this obeys — "a type with a field is a
/// thing a logger can render, and there is no logger in this tree that may hold a
/// password or a key" — and ADR 0149 rejects a clear-text local copy outright
/// ("somebody reads this machine's disk" is the boundary E2EE moved in the first
/// place). So this type has NO `Serialize`, and its `Debug` is hand-written below
/// rather than derived, because a derived one would print 32 raw key bytes into any
/// log that rendered it.
///
#[derive(Clone, Copy, Default)]
pub(super) struct OwnerState {
    pub(super) generation: u64,
    /// True after Lock/re-pair cleanup until an explicit operation replaces the
    /// tombstone. Restores are refused while this is set.
    pub(super) restore_blocked: bool,
}

/// A PROCESS RESTART LOSES EVERY KEY AND THE PANEL ASKS FOR THE PASSWORD AGAIN. That is
/// the honest cost of the shape, it is stated in [`lever_enrol`]'s doc, and it is why
/// this reader answers `Option` rather than blocking: an already-enrolled device uses
/// the unlock flow, while a device with no stored wrap still needs first-time enrolment.
#[derive(Default)]
pub struct VaultKeyStore {
    keys: Mutex<HashMap<String, [u8; VAULT_KEY_SIZE]>>,
    /// One generation per owner. Explicit operations capture it before blocking work;
    /// cleanup advances it so stale operations and restores cannot write afterward.
    states: Mutex<HashMap<String, OwnerState>>,
    /// Per-owner gates serialize token capture, cleanup, and final operation commits.
    operations: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

/// ⚠ **HAND-WRITTEN, AND A `#[derive(Debug)]` HERE WOULD BE A LEAK.** A derived
/// `Debug` would print every key's 32 bytes. What a debugging session actually needs
/// is WHICH USERS have a key in this process and how many there are — both of which
/// this prints, and neither of which is a secret.
impl std::fmt::Debug for VaultKeyStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let held = self.keys.lock().map(|keys| keys.len()).unwrap_or(0);
        f.debug_struct("VaultKeyStore")
            .field("users_holding_a_key", &held)
            .field("key_length", &VAULT_KEY_SIZE)
            .finish_non_exhaustive()
    }
}

impl VaultKeyStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Advance an owner's generation and set its restore tombstone in one critical section.
    pub(super) fn advance_owner(
        states: &mut HashMap<String, OwnerState>,
        user_id: &str,
        blocked: bool,
    ) {
        states
            .entry(user_id.to_string())
            .and_modify(|state| {
                state.generation = state.generation.wrapping_add(1);
                state.restore_blocked = blocked;
            })
            .or_insert(OwnerState {
                generation: 1,
                restore_blocked: blocked,
            });
    }

    /// ⚠ **PUT THE KEY THIS COMMAND JUST SEALED, under the user it sealed it for.**
    ///
    /// This is the write ADR 0149 requires and the reason this file exists: the key's
    /// ONLY other copy is ciphertext on lever's server, and this process is the one
    /// that can still read it. Replaces any key already held for `user_id`, because
    /// a re-enrol at a new password seals a NEW `WK` and the old one is then the
    /// wrong key for every record this install seals from now on.
    ///
    /// ⚠ THE LOCK IS TAKEN ON A `&self` AND NOT A `&mut self`, and that is the shape
    /// the parent module's `NOTIFIER` / `PAIRER` slots use rather than decoration:
    /// the store is shared through an `Arc` and a `#[tauri::command]` body is async,
    /// so a `MutexGuard` (not `Send`) cannot be held across an `await`. The critical
    /// section is one `HashMap` insert, which is why a plain mutex is enough and an
    /// `RwLock` would only add a type.
    ///
    /// ⚠ **AND A POISONED LOCK IS A PANIC, NOT A SILENTLY-DROPPED WRITE.** The old shape
    /// was `if let Ok(mut keys) = self.keys.lock() { insert }`, so a poisoned map made
    /// this return with the key NOT stored and the enrolment answered `Ok` — the one
    /// place in the process that could still read the key would hold nothing, and the
    /// caller would seal records under no key at all. [`Self::keys_locked`] carries the
    /// rule and its rationale.
    pub fn put(&self, user_id: &str, key: [u8; VAULT_KEY_SIZE]) {
        // A successful unlock/enrolment is newer than every restore that started before
        // it. Hold the state guard through the key write so a restore cannot observe the
        // new generation and insert before this newer key is visible.
        let mut states = self.states_locked();
        Self::advance_owner(&mut states, user_id, false);
        self.keys_locked().insert(user_id.to_string(), key);
    }

    /// Capture an explicit unlock/enrolment operation's token before blocking work.
    /// Returns `None` if Lock/re-pair cleanup is currently holding the owner gate. A
    /// token captured before cleanup is stale; one captured afterward is fresh.
    pub fn operation_token(&self, user_id: &str) -> Option<u64> {
        let gate = self.operation_gate(user_id);
        let _guard = gate.try_lock().ok()?;
        Some(
            self.states_locked()
                .entry(user_id.to_string())
                .or_default()
                .generation,
        )
    }

    /// Return the per-owner gate used by token capture, cleanup, and operation commits.
    pub(super) fn operation_gate(&self, user_id: &str) -> Arc<Mutex<()>> {
        self.operations
            .lock()
            .expect("vault key operation gate mutex poisoned")
            .entry(user_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// Commit an unlock/enrolment key and, when requested, its keyring entry as one
    /// owner-state critical section. The generation is checked only after acquiring the
    /// same gate Lock uses for its complete cleanup.
    pub fn commit_operation(
        &self,
        user_id: &str,
        key: [u8; VAULT_KEY_SIZE],
        generation: u64,
        credential: &store::LeverCredential,
        remember: bool,
    ) -> bool {
        let gate = self.operation_gate(user_id);
        let _guard = gate
            .lock()
            .expect("vault key owner operation gate poisoned");
        let mut states = self.states_locked();
        let state = states.get(user_id);
        if state.is_some_and(|state| state.generation != generation)
            || (state.is_none() && generation != 0)
        {
            return false;
        }
        if remember {
            if let Some(kr) = keyring() {
                if let Err(error) = vault_keyring::save_vault_key(kr.as_ref(), credential, &key) {
                    debuglog::log(&format!(
                        "lever: vault keyring save failed for owner {} — the in-memory key is retained: {}",
                        credential.owner_hint, error
                    ));
                }
            }
        }
        Self::advance_owner(&mut states, user_id, false);
        self.keys_locked().insert(user_id.to_string(), key);
        true
    }

    /// The generation and restore permission an in-flight restore captured.
    /// `None` means Lock/re-pair has blocked restores for this owner.
    pub fn generation(&self, user_id: &str) -> Option<u64> {
        self.states_locked().get(user_id).map_or(Some(0), |state| {
            (!state.restore_blocked).then_some(state.generation)
        })
    }

    /// Invalidate restores and clear memory while holding the same owner gate as
    /// explicit operations. Lock and re-pair cleanup both use this method.
    pub fn block_restores(&self, user_id: &str) {
        let gate = self.operation_gate(user_id);
        let _guard = gate
            .lock()
            .expect("vault key owner operation gate poisoned");
        self.block_restores_without_gate(user_id);
    }

    pub(super) fn block_restores_without_gate(&self, user_id: &str) {
        let mut states = self.states_locked();
        Self::advance_owner(&mut states, user_id, true);
        self.keys_locked().remove(user_id);
    }

    /// Insert a restored key only when this process does not already hold one and the
    /// owner's generation and restore permission are unchanged.
    ///
    /// The state check, missing-key check and insert share one critical section. Lock
    /// therefore cannot clear memory between the check and insertion: if Lock ran first,
    /// it advanced the generation or blocked restores and this method refuses the key.
    pub fn put_if_missing_at_generation(
        &self,
        user_id: &str,
        key: [u8; VAULT_KEY_SIZE],
        generation: u64,
    ) -> bool {
        let states = self.states_locked();
        let state = states.get(user_id);
        if state.is_some_and(|state| state.restore_blocked || state.generation != generation)
            || (state.is_none() && generation != 0)
        {
            return false;
        }
        let mut keys = self.keys_locked();
        if keys.contains_key(user_id) {
            return false;
        }
        keys.insert(user_id.to_string(), key);
        true
    }

    /// Insert a restored key only when this process does not already hold one.
    ///
    /// The check and insert share one lock. Kept for the store-level invariant test;
    /// production restores use [`Self::put_if_missing_at_generation`] so Lock can
    /// invalidate them.
    pub fn put_if_missing(&self, user_id: &str, key: [u8; VAULT_KEY_SIZE]) -> bool {
        let Some(generation) = self.generation(user_id) else {
            return false;
        };
        self.put_if_missing_at_generation(user_id, key, generation)
    }

    /// The key held for `user_id`, if this process still has one.
    ///
    /// THE CLONE IS THE POINT: a caller that sealed a corpus under the returned
    /// array must not hold the store's copy hostage, and a caller that dropped it
    /// must not take the store's only copy with it.
    ///
    /// ⚠ **AND A POISONED LOCK IS A PANIC AND NEVER A `None`** — the same rule as
    /// [`Self::put`] and for a sharper reason. `None` is this store's "this process
    /// never held a key" answer, the one `commands/lever::sync` reads to decide the
    /// device is at a restart and the vault is locked; the panel offers unlock for an
    /// already-enrolled account, while first-time enrolment remains available when no wrap
    /// exists. A poisoned map says something else happened, and answering `None` for it would
    /// send the caller down a path whose remedy is to unlock or complete first-time enrolment,
    /// depending on whether the account already has a wrapped key.
    pub fn get(&self, user_id: &str) -> Option<[u8; VAULT_KEY_SIZE]> {
        self.keys_locked().get(user_id).copied()
    }

    /// Forget `user_id`'s key.
    ///
    /// ⚠ **THE ONLY CALLERS ARE TESTS, and the verb is now `#[cfg(test)]` BECAUSE OF
    /// THAT — a production verb with no production caller is the write-only shape this
    /// repo's findings keep turning up.** Production never clears a key: the process
    /// exiting is the clear, and a production path that dropped one would drop the only
    /// readable copy of it (see the module header).
    ///
    /// The door that reaches it THROUGH THE SLOT is [`forget_vault_key`], and it is
    /// `#[cfg(test)]` for the same reason.
    ///
    /// ⚠ A POISONED LOCK IS TOLERATED HERE AND NOT A PANIC, and the asymmetry with
    /// [`Self::put`] is deliberate rather than an oversight: a reader that failed here
    /// leaves a key HELD, which is the safe direction (the process keeps a copy it can
    /// still read), while a writer that failed leaves a key MISSING. The test that clears
    /// a key is a restart-state fixture, and a poisoned map is not a state a test drive
    /// should be allowed to make unrecoverable.
    #[cfg(test)]
    pub fn forget(&self, user_id: &str) {
        if let Ok(mut states) = self.states.lock() {
            states.remove(user_id);
        }
        if let Ok(mut keys) = self.keys.lock() {
            keys.remove(user_id);
        }
    }

    /// Forget `user_id`'s key in PRODUCTION — the explicit Lock command's door.
    ///
    /// ⚠ **THIS IS THE PRODUCTION COUNTERPART OF [`Self::forget`], and it exists for
    /// ONE reason: the `lever_lock` command.** The person explicitly asked to lock
    /// the vault, which means they want the key gone from memory AND from the OS
    /// keyring so a restart cannot silently restore it. This is the deliberate,
    /// user-initiated exception to "production never clears a key".
    ///
    /// ⚠ **THE POISON RULE IS PRESERVED.** Unlike the test-only `forget`, this
    /// production verb uses `keys_locked()` — a poisoned lock PANICS, exactly as
    /// `put` and `get` do. The reason is the same: the map holds the process's
    /// ONLY readable copy of the vault key, and a panic mid-remove could leave
    /// it half-mutated. The Lock command is not a diagnostic path; it is a
    /// security-relevant operation that must refuse a corrupted store rather
    /// than answer success with the key still held.
    pub fn forget_production(&self, user_id: &str) {
        self.block_restores(user_id);
    }

    /// ⚠ **THE POISON RULE, spelled once because it is a rule about this type and not
    /// about four call sites.**
    ///
    /// AGENTS.md's discriminator is a fact about the DATA rather than a preference:
    /// recover with `unwrap_or_else(|p| p.into_inner())` when the lock guards INDEPENDENT
    /// PER-KEY rows, and `.expect(…)`/panic when it guards a SINGLE shared resource a
    /// panic may have left genuinely unusable. The session registry recovers;
    /// `storage/db/` panics on `Db`'s one `rusqlite::Connection`
    /// (`expect("db mutex poisoned")`, with its `WHY THIS FILE PANICS` header); this store
    /// is on the PANICKING side, for the reason its own header gives — it holds the ONLY
    /// readable copy of the vault key for the process, and there is no per-key
    /// independence to preserve here even though the data is keyed: one panicked writer
    /// under owner `X` leaves `X`'s entry exactly as a panic mid-`HashMap::insert` left it,
    /// and the map is the process's whole copy.
    ///
    /// ⚠ **AND THE RECOVERING SHAPE IS NOT MERELY QUIET, it is WRONG HERE.** `get`'s old
    /// `if let Ok(…)` answered `None` on a poisoned lock, and `None` is this store's
    /// "never enrolled in this process" answer — the one `commands/lever::sync` branches
    /// on to say "this is a restart, unlock the vault". A poisoned map is a
    /// DIFFERENT fact, and answering `None` for it sends the caller down a path whose
    /// remedy is to unlock the existing vault (or enrol first if none exists). `put`'s old
    /// shape was worse: it returned `Ok` with the key NOT stored, so an enrolment reported
    /// success and the caller sealed records under no key at all.
    ///
    /// `len`, `Debug` and the test-only `forget` deliberately stay poison-TOLERANT, and
    /// the reason is stated rather than left to a reader to infer: `len` reads
    /// `map(|keys| keys.len()).unwrap_or(0)`, which is `PoisonError::map`'s ERROR arm, so
    /// on a poisoned lock it answers `0` — a sentinel, not a count — and it is a
    /// diagnostic that must not be the thing that fails. `forget` is `#[cfg(test)]` for
    /// the same reason, spelled at its own doc.
    ///
    /// ⚠ AND THIS IS A PRIVATE HELPER, not a second panic site: the rationale this repo's
    /// rule asks for lives HERE, once, and the message carries it so the sentence a
    /// supporter reads names the resource rather than just "poisoned".
    pub(super) fn states_locked(&self) -> std::sync::MutexGuard<'_, HashMap<String, OwnerState>> {
        self.states.lock().expect(
            "vault key generation mutex poisoned — a restore may have observed a stale \
             owner generation, so the generation state is refused rather than guessed",
        )
    }

    pub(super) fn keys_locked(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, [u8; VAULT_KEY_SIZE]>> {
        self.keys.lock().expect(
            "vault key store mutex poisoned — the map holds this process's ONLY readable copy \
             of the vault key (the sealed row on lever's server is the only other one), and a \
             panic mid-write can leave it half-mutated, so this one shared resource is refused \
             rather than read: AGENTS.md's poisoned-mutex rule, `storage/db`'s precedent",
        )
    }

    /// How many users' keys this process holds. Never the keys themselves.
    pub fn len(&self) -> usize {
        self.keys.lock().map(|keys| keys.len()).unwrap_or(0)
    }

    /// Whether no user's key is held.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// ⚠ **THE LOCK THIS STORE'S KEYS ARE UNDER — and it is a TEST DOOR AND NOT A
    /// PRODUCTION ONE.**
    ///
    /// A poisoned-lock arm cannot be driven through any of the verbs above: `put` and `get`
    /// now refuse a poisoned map, and `len` answers `0` through the poison. So the one test
    /// that has to MAKE the lock unusable needs the lock itself, and the guard it needs is
    /// not `Send` — the door returns the field so the test can take the guard, move it into
    /// a caught scope and let the panic drop it there, which is the only route that actually
    /// poisons (the two that do not work are recorded in that test).
    ///
    /// It carries no behaviour, and its callers are
    /// `a_poisoned_key_store_refuses_to_drop_a_key_or_answer_as_if_none_held_one`, which
    /// asserts the premise through `is_poisoned()` before it reads either arm.
    #[cfg(test)]
    pub(crate) fn keys(&self) -> &Mutex<HashMap<String, [u8; VAULT_KEY_SIZE]>> {
        &self.keys
    }
}

type SharedVaultKeyStore = Arc<VaultKeyStore>;

/// THE SLOT. A process-global for the same reason the parent module's `PAIRER` and
/// `NOTIFIER` are: a `#[tauri::command]` is called by the webview with no
/// `AppHandle` of its own, and taking a second managed state would mean that state
/// being managed in every harness that builds an app.
///
/// `OnceLock` and not `Mutex<Option<…>>`: unlike the pairer slot this one has ONE
/// writer for the whole process — the command installs it on first use and every
/// later enrolment reads the same `Arc` — so there is no per-test install/restore
/// window to defend against, and the lock is on the `HashMap` inside, held only for
/// the length of one insert or read.
static VAULT_KEYS: OnceLock<SharedVaultKeyStore> = OnceLock::new();

/// The store this process holds its keys in, installing an empty one on first call.
pub(super) fn vault_keys() -> SharedVaultKeyStore {
    VAULT_KEYS
        .get_or_init(|| Arc::new(VaultKeyStore::new()))
        .clone()
}

// ── the OS keyring seam ──────────────────────────────────────────────────────

/// The OS credential store seam, following the `VAULTER` / `NOTIFIER` / `PAIRER`
/// slot pattern in this module.
///
/// ⚠ **A PROCESS-GLOBAL SLOT, NOT A `OnceLock`.** The production installer
/// (`install_keyring`) runs once in `lib.rs`'s `setup()`, but tests need to swap in
/// `MemoryVaultKeyring` / `FailingVaultKeyring` doubles. A `Mutex<Option<…>>`
/// slot — exactly the shape the parent module's `PAIRER` uses — lets a test
/// install a double for one synchronous callback and restore afterwards.
static KEYRING: Mutex<Option<Arc<dyn VaultKeyring>>> = Mutex::new(None);

/// Install the production [`OsVaultKeyring`]. Idempotent: a second call overwrites
/// the first, so a re-entrant `setup()` on a mock runtime does not panic.
pub fn install_keyring() {
    set_keyring(Arc::new(OsVaultKeyring));
}

/// Install a keyring implementation into the slot.
pub fn set_keyring(keyring: Arc<dyn VaultKeyring>) {
    if let Ok(mut slot) = KEYRING.lock() {
        *slot = Some(keyring);
    }
}

/// The installed keyring, if one is installed. `None` means the feature is
/// disabled (no keyring was wired at setup).
pub(super) fn keyring() -> Option<Arc<dyn VaultKeyring>> {
    KEYRING.lock().ok().and_then(|slot| slot.clone())
}

/// Install `keyring` for the duration of `body`, then restore whatever was there.
///
/// The test door — the same shape as [`with_vaulter`]. A test that left a double
/// installed would make every sibling test drive the FAKE.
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
///
/// `load_settings` writes defaults when the file is absent, which is correct for app
/// startup but would make a command test touch a real user's config directory. The
/// keyring preference is opt-in, so an absent document simply means `false`.
pub(crate) fn remember_vault_key(config_dir: &std::path::Path) -> bool {
    if !config_dir.join("settings.json").exists() {
        return false;
    }
    crate::config::load_settings(config_dir)
        .lever
        .remember_vault_key
}

/// Install `keyring` for the duration of an async `body`, then restore whatever was there.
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
/// `remember` is true.
///
/// ⚠ **FAILURES ARE LOGGED, NEVER RAISED.** Keyring unavailability, a rejected
/// write, or a malformed entry must never fail enrolment or unlock — the in-memory
/// key is the source of truth for this process, and the keyring is a convenience
/// for restart restore. The log line carries NO key bytes.
///
/// The `remember` flag is read by the CALLER from settings — this keeps the function
/// pure and testable without touching the filesystem or the real config dir.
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

/// Restore a remembered vault key from the OS keyring into the process-global
/// [`VaultKeyStore`], if one exists and `remember` is true.
///
/// ⚠ **NEVER OVERWRITES A NEWER IN-MEMORY KEY.** If the process already holds a
/// key for `credential.owner_hint` (recovered by password unlock or a fresh
/// enrolment), the keyring copy is NOT written over it — the in-memory key is
/// newer and authoritative.
///
/// ⚠ **FAILURES ARE LOGGED, NEVER RAISED.** A missing entry (`Ok(None)`), a
/// malformed entry (`Err(Invalid)`), or an unavailable store (`Err(Unavailable)`)
/// all leave the process in its current state. Boot must not fail over the
/// keyring.
///
/// The `remember` flag is read by the CALLER from settings — this keeps the
/// function pure and testable without touching the filesystem.
pub fn restore_keyring_if_remembered(remember: bool, credential: &store::LeverCredential) {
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
    let Some(generation) = store.generation(&credential.owner_hint) else {
        // Lock/re-pair already invalidated this owner. Do not start another load that
        // could race with deletion of the persistent entry.
        return;
    };
    match vault_keyring::restore_vault_key(kr.as_ref(), credential) {
        Ok(Some(key)) => {
            if store.put_if_missing_at_generation(&credential.owner_hint, key, generation) {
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

/// Restore a remembered vault key from the OS keyring into the process-global
/// [`VaultKeyStore`] at app startup.
///
/// This is the `lib.rs` setup hook's entry point. It reads `remember_vault_key`
/// from settings using the app's normal startup loader, loads the credential, and calls
/// [`restore_keyring_if_remembered`] — all failures are logged and never raised,
/// so app boot never fails over the keyring.
pub fn restore_remembered_key_at_startup(
    config_dir: &std::path::Path,
    credential_dir: &std::path::Path,
) {
    let remember = crate::config::load_settings(config_dir)
        .lever
        .remember_vault_key;
    if !remember {
        return;
    }
    let Some(credential) = store::load(&store::credential_path_in(credential_dir)) else {
        return;
    };
    restore_keyring_if_remembered(remember, &credential);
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
/// delete that same credential's OS keyring entry. The credential is loaded once by the
/// caller and passed here so a re-pair between the caller's read and this function can
/// never delete a different owner's keyring identity.
pub fn lock_vault_key(
    config_dir: &std::path::Path,
    credential: &store::LeverCredential,
) -> Result<LeverLockResult, String> {
    crate::commands::lever::unlock::lock_vault_key(config_dir, credential)
}

/// ⚠ **THE SEAM TASK 5 READS.** The vault key this process holds for `user_id`, or
/// `None` when it holds none — which is every key before an enrolment in this
/// session, and every key after a restart.
///
/// THE CONSUMER IS TASK 5, named here so its implementer finds it: `lever_sync_now`
/// and `sync_loop`'s corpus cycle both need the `WK` a `SyncEngine` seals records
/// under, and this is the only place in the tree that has one without re-deriving
/// it. A `None` is not an error and must not block — Task 5 refuses a cycle whose
/// key is missing rather than guessing one.
pub fn take_vault_key(user_id: &str) -> Option<[u8; VAULT_KEY_SIZE]> {
    vault_keys().get(user_id)
}

/// Clear a previous owner's in-memory key when re-pairing changes the owner identity.
///
/// This is deliberately separate from the test-only `forget` door: pairing needs a
/// production transition from one owner's session key to another's.
pub fn forget_vault_key_for_pairing(user_id: &str) {
    vault_keys().forget_production(user_id);
}

/// Store an unwrapped vault key under the owner it was recovered for.
///
/// The unlock command uses this same process-global store as enrolment, so a
/// successful unlock immediately makes the key available to sync without
/// persisting it to disk.
pub fn put_vault_key(user_id: &str, key: [u8; VAULT_KEY_SIZE]) {
    vault_keys().put(user_id, key);
}

/// Capture the generation for an explicit unlock/enrolment before its blocking work.
pub fn operation_token(user_id: &str) -> Option<u64> {
    vault_keys().operation_token(user_id)
}

/// Commit an explicit unlock/enrolment only if its pre-work generation is still current.
/// The memory write and optional keyring save share the owner-state lock with Lock.
pub fn commit_vault_key_operation(
    user_id: &str,
    key: [u8; VAULT_KEY_SIZE],
    generation: u64,
    credential: &store::LeverCredential,
    remember: bool,
) -> bool {
    vault_keys().commit_operation(user_id, key, generation, credential, remember)
}

/// Install a store as THE session store, and hand back the one that WON.
///
/// ⚠ **`OnceLock` REFUSES A SECOND INSTALL, and the refusal is the reason this returns
/// anything at all.** A caller that kept the `Arc` it passed in would be holding a store
/// nobody writes the moment it lost the race, and reading THAT would answer `None` for a
/// key it had just written — silently, which is the shape a seam test must not be able to
/// land in. So the winner is read back out of the `OnceLock` either way and handed back.
pub fn set_vault_key(store: SharedVaultKeyStore) -> SharedVaultKeyStore {
    let _ = VAULT_KEYS.set(store);
    vault_keys()
}

// ── the seam the two routes go through ───────────────────────────────────────

/// The two vault routes, as a seam — the parent module's `Pairer` shape, for the two
/// reasons it gives there: a test must not spend a request against a real
/// deployment, and a test must never write a real vault row.
///
/// SYNC and the routes are ASYNC, and the cost of that pairing is spelled out at
/// [`HttpVaulter`] rather than hidden, exactly as the parent module does for
/// `Pairer::claim`.
pub trait Vaulter: Send + Sync + 'static {
    /// Read `GET /v1/sync/vault` from the deployment `credential`'s deployment,
    /// answering the row's own salt and round count plus whether a wrap is already
    /// stored.
    ///
    /// ⚠ **THE CREDENTIAL IS AN ARGUMENT AND THE ROUTE NEVER RE-READS DISK, and the
    /// reason is a wrong-account wrap.** The body reads the credential ONCE (its step
    /// (2)) and hands the SAME one to both routes: the seal's AAD is built from
    /// `credential.owner_hint`, so a `lever_pair` that swapped the credential between
    /// the GET and the PUT would otherwise seal under the OLD owner's AAD and send with
    /// the NEW device's token — a wrap no device could ever open, committed permanently
    /// (lever has no delete verb and no GC). [`HttpVaulter`] builds its client from the
    /// credential handed in here; a test's fake records it instead of ignoring it.
    ///
    /// ⚠ `credential_dir` stays an ARGUMENT because Task 5's caller still spells the
    /// route by dir — `commands/lever::sync`'s seed refusal reads this same route from
    /// the dir `lib.rs` MANAGED and resolves the credential itself with
    /// [`require_credential`] before calling. An implementation that ignored the
    /// argument and resolved its own would answer the PRODUCTION credential from a
    /// test's fixture-driven call — the shape `commands/lever/tests/enrol.rs`'s header
    /// warns has already shipped once (`lever/notify.rs` wrote a real user's token
    /// path).
    fn read_vault(
        &self,
        credential_dir: &std::path::Path,
        credential: &store::LeverCredential,
    ) -> Result<VaultRead, LeverEnrolError>;

    /// Write `PUT /v1/sync/vault` with `body`, against the deployment `credential`
    /// names — the SAME credential the read ran against, handed by the body. Answers
    /// `Ok(())` on lever's **204**.
    ///
    /// ⚠ `body` carries the sealed blob. It is an ARGUMENT and never logged: the one
    /// thing a caller may log about this call is the status it answered.
    fn write_vault(
        &self,
        credential_dir: &std::path::Path,
        credential: &store::LeverCredential,
        body: &VaultPut,
    ) -> Result<(), LeverEnrolError>;
}

type SharedVaulter = Arc<dyn Vaulter>;

/// The installed vaulter, `None` until a wiring installs one.
///
/// NOT a `OnceLock`, for the reason the parent module's `PAIRER` gives: a test
/// replaces the registration to drive the command, and a second registration is what
/// a re-entrant `setup()` would do on a mock runtime.
static VAULTER: Mutex<Option<SharedVaulter>> = Mutex::new(None);

/// Install the vaulter.
pub fn set_vaulter(vaulter: SharedVaulter) {
    if let Ok(mut slot) = VAULTER.lock() {
        *slot = Some(vaulter);
    }
}

/// The installed vaulter, if one is installed.
fn vaulter() -> Option<SharedVaulter> {
    VAULTER.lock().ok().and_then(|slot| slot.clone())
}

/// THE PRODUCTION [`Vaulter`]: the real HTTP client over the real two routes.
///
/// ⚠ **THE SEAM IS SYNC AND THE TWO ROUTES ARE ASYNC, so this drives them on a
/// thread IT spawns** — the `HttpPairer` precedent in the parent module, and for its
/// reason: `block_on` inside a Tauri async command panics ("Cannot start a runtime
/// from within a runtime"), and building a current-thread runtime and blocking on
/// the caller's own thread panics the same way. The cost is that the command task's
/// worker is occupied for the length of the round trip while the work happens
/// elsewhere; enrolment is a human-scale, once-per-install event, so that is the
/// right trade, and the repair is widening [`Vaulter`] to `async fn`.
///
/// ⚠ AND A THREAD THAT CANNOT BE SPAWNED IS A REFUSED ENROLMENT, never a panic.
struct HttpVaulter;

impl Vaulter for HttpVaulter {
    fn read_vault(
        &self,
        credential_dir: &std::path::Path,
        credential: &store::LeverCredential,
    ) -> Result<VaultRead, LeverEnrolError> {
        let dir = credential_dir.to_path_buf();
        let credential = credential.clone();
        spawn_on_in(&dir, credential, |client| {
            Box::pin(async move { client.get_vault().await })
        })
    }

    fn write_vault(
        &self,
        credential_dir: &std::path::Path,
        credential: &store::LeverCredential,
        body: &VaultPut,
    ) -> Result<(), LeverEnrolError> {
        let dir = credential_dir.to_path_buf();
        // OWNED, because the thread takes them by move: a `&VaultPut` cannot cross a
        // `spawn`, and the body is one base64 blob on a once-per-install call.
        let body = body.clone();
        let credential = credential.clone();
        spawn_on_in(&dir, credential, move |client| {
            Box::pin(async move { client.put_vault(&body).await })
        })
    }
}

/// Drive one async vault route call on a thread this spawns, with a client built
/// from the credential handed in — NOT re-read from disk.
///
/// ⚠ **THE CREDENTIAL IS AN ARGUMENT AND NOT A RE-READ, and the reason is the
/// wrong-account wrap.** The enrolment body reads the credential ONCE and threads the
/// SAME one through both routes, so a `lever_pair` that swapped the credential between
/// the GET and the PUT cannot have the wrap sealed under the OLD owner's AAD (the AAD
/// comes from the body's copy) and sent with the NEW device's token (which a per-route
/// re-read would have picked up). Re-reading here per route was the defect.
///
/// ⚠ **`credential_dir` IS UNUSED ON PURPOSE, and kept because the trait's shape names
/// the route's home**: `commands/lever::sync`'s seed refusal resolves its own credential
/// first ([`require_credential`]) and still spells the route by dir. The client is built
/// from the CREDENTIAL argument alone — never from a disk load — so no route can observe
/// a credential the body did not hand it.
///
/// `T` is `LeverEnrolError` on every call site: the route's own
/// `Result<_, LeverError>` is mapped by [`remote`] INSIDE the spawned thread, so a
/// `LeverError` never crosses the join and no caller has to remember to map one.
///
/// THE TOKEN crosses the `spawn` inside the client rather than as a captured
/// `String`: a token in a closure's environment is one more copy of it in memory, and
/// the client already owns one.
fn spawn_on_in<T, F>(
    _credential_dir: &std::path::Path,
    credential: store::LeverCredential,
    run: F,
) -> Result<T, LeverEnrolError>
where
    T: Send + 'static,
    F: FnOnce(
            LeverClient,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, LeverError>> + Send>>
        + Send
        + 'static,
{
    let url = url::Url::parse(&credential.base_url).map_err(|e| {
        LeverEnrolError::Unreachable(format!("the stored base URL is not a URL: {e}"))
    })?;
    let client = LeverClient::new(url, credential.token);

    let handle = std::thread::Builder::new()
        .name("lever-enrol".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(e) => {
                    return Err(LeverEnrolError::Unreachable(format!(
                        "no runtime could be built to enrol on: {e}"
                    )))
                }
            };
            // ⚠ THE MAP IS HERE AND NOT AT THE CALL SITE, which is what makes `T`
            // unambiguous: the closure's future answers `Result<T, LeverError>`, and
            // a `LeverError` that escaped the thread would be a second error
            // vocabulary on this command's wire.
            runtime
                .block_on(run(client))
                .map_err(|e: LeverError| remote(e))
        })
        .map_err(|e| {
            LeverEnrolError::Unreachable(format!("no thread could be spawned to enrol on: {e}"))
        })?;
    match handle.join() {
        Ok(result) => result,
        // `{:?}` and not `{}`: a `JoinError`'s payload is `Box<dyn Any + Send>`,
        // which implements `Debug` and not `Display`.
        Err(e) => Err(LeverEnrolError::Unreachable(format!(
            "the enrolment thread failed: {e:?}"
        ))),
    }
}

// ── the outcome and the error family ─────────────────────────────────────────

/// What a successful enrolment answers.
///
/// ⚠ **THE VAULT KEY IS NOT ONE OF THESE FIELDS, and that absence is the point.** A
/// command that returned the `WK` would put 32 raw key bytes on the IPC wire and
/// into whatever the renderer does with the resolved value — the same class of leak
/// the in-memory store's hand-written `Debug` refuses. The key went to
/// [`take_vault_key`]; see [`lever_enrol`]'s doc for exactly where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverEnrolOutcome {
    /// `true` — the wrap is stored and this process holds the key it sealed.
    pub enrolled: bool,
    /// The lever user id the wrap was sealed under — the AAD's user half, and the
    /// key Task 5's store is keyed on. Identity, so it is safe to show and to log.
    pub owner_hint: String,
    /// Whether this process now holds the key it sealed. `true` on every `Ok` arm;
    /// it exists so a test can prove the store write is not vacuous rather than
    /// trusting that it ran.
    pub key_held_in_session: bool,
}

/// The eight ways an enrolment is refused, each with its own `kind()` on the wire.
///
/// ⚠ **NO PAYLOAD CAN CARRY THE PASSWORD, THE KEY OR THE BLOB, and that is a property
/// of the VARIANTS rather than of the `Display` impls.** Nothing here can even be
/// constructed with one: the short-password arm is payload-free (the floor is the
/// constant `MIN_PASSWORD_RUNES`), the crypto arm carries a [`crypto::VaultError`]
/// whose four variants carry no payload at all, the seal arm carries a
/// [`seal::SealError`] whose four variants are an id error, a JSON error, a
/// [`crypto::VaultError`] and a version number, and the two remote arms carry lever's
/// own sentences, which are drawn from a fixed set and never echo a request body.
///
/// ⚠ THIS FAMILY SITS IN `commands/` AND NOT IN `agent/errors.rs`, on the MEASURED
/// collision both sibling families in the parent module record: that file is
/// baselined with zero headroom and `src-tauri/tests/error_wire_gate.rs` asserts
/// counts over it, so a third `impl From<…> for InvokeError` there reddens three
/// assertions in a file this task does not own.
/// ⚠ **NO `Clone` AND NO `PartialEq` ON THIS FAMILY, and it is the two payloads'
/// fault rather than a preference.** [`crypto::VaultError`] derives
/// `Debug, thiserror::Error, PartialEq, Eq` and NOT `Clone`, and [`seal::SealError`]
/// derives only `Debug, thiserror::Error` — so the `#[from]` arms cannot forward
/// either trait. Both live in `lever/` and are baselined-free, but neither's derive is
/// this task's to widen, and a `Clone` on an error family is a convenience no caller
/// of this one needs: the IPC envelope below takes it BY VALUE and answers once.
/// `LeverNotifyError` and `LeverPairError` in the parent module carry both derives
/// because their payloads are all `String`; that is the difference.
#[derive(Debug, thiserror::Error)]
pub enum LeverEnrolError {
    /// The password is under [`MIN_PASSWORD_RUNES`] runes. Refused BEFORE any
    /// request is spent and before the KDF runs, so a typo fails cheaply and
    /// identically everywhere rather than at the row's round count.
    #[error(
        "lever_enrol: the password is too short to derive a vault key (at least 8 characters)"
    )]
    ShortPassword,

    /// This install holds no `lever-device.json`, so there is no server to enrol
    /// with and no owner to seal under.
    #[error("lever_enrol: this device is not paired with a lever deployment, so pair it first")]
    NotPaired,

    /// The stored credential's `owner_hint` is EMPTY — an OWNERLESS device, which
    /// `lever_pair` refuses to write from this build on.
    ///
    /// ⚠ REFUSED HERE TOO, and not only at pair time: the AAD's user half is this
    /// string, so an empty one would seal a wrap no device could ever open
    /// (fail-closed) — and `kdf_salt` is never rotated, so the wrap could not be
    /// re-written either. The pairing's refusal and this one share a wire kind,
    /// because both mean "pair this device" and the panel's advice is identical.
    #[error("lever_enrol: this device has no owner on the lever deployment, so it cannot enrol (re-pair it)")]
    Ownerless,

    /// The KDF or the seal refused: an empty salt, a zero round count, or the AES-GCM
    /// call itself. [`crypto::VaultError`]'s four variants carry no payload, so none
    /// can carry a secret.
    #[error("lever_enrol: the vault key could not be derived or sealed: {0}")]
    Crypto(#[from] crypto::VaultError),

    /// The reader cannot open the row's shape: a `kdf_params` with no usable count, a
    /// KDF generation this build does not know, or a body it could not serialise.
    #[error("lever_enrol: the stored vault row is not one this build can read: {0}")]
    Seal(#[from] seal::SealError),

    /// Lever rejected the device credential (**401**) — the token is gone, revoked,
    /// or malformed. The recovery is to pair again.
    #[error("lever_enrol: lever rejected this device's credential, so it must pair again")]
    Unauthenticated,

    /// Lever answered **403**: the device is authenticated and correctly scoped but
    /// has NO OWNER, so the vault does not exist for this caller.
    #[error(
        "lever_enrol: this device has no user on the lever deployment, so it cannot enrol (403)"
    )]
    Forbidden,

    /// Lever already holds a wrapped key for this user, so THIS build cannot
    /// enrol again without ORPHANING the corpus.
    ///
    /// ⚠ **THE REFUSAL IS THE FIX FOR A DATA-LOSS DEFECT, not a convenience.**
    /// `seal_and_store_wrap` used to mint a fresh vault key unconditionally and
    /// `PUT` it over the old wrap, so a second enrolment at a new password
    /// replaced the key every existing record was sealed under. The first enrolment route
    /// does not return the blob (`VaultRead` has four fields and none is the blob), while
    /// the separate unlock route delivers the existing wrapped key. Password changes still
    /// need the old password to unwrap and re-seal the same key, so replacing an existing
    /// wrap remains a data-loss risk rather than a supported operation.
    ///
    /// A real password CHANGE is a separate feature: it needs the OLD password
    /// to unwrap the existing blob and re-seal the SAME key under the new one.
    /// The existing wrapped key is available through lever's key-delivery route;
    /// refusing a replacement here keeps that operation explicit and safe.
    #[error(
        "lever_enrol: this account already has an encryption password, and this build cannot \
         replace it without losing access to everything sealed under it"
    )]
    AlreadyEnrolled,

    /// The read or the write never completed: DNS, TLS, the 30 s bound, a 5xx, a
    /// 413, a malformed body, or a thread that could not be spawned. Lever's own
    /// sentence rides inside and it NEVER carries the password, the key or the blob —
    /// lever's vault errors are drawn from its fixed message set, and its 400 body
    /// for a malformed vault row says nothing readable by design.
    ///
    /// ⚠ THE SAME WIRE KIND AS THE PAIRING'S transport arm, on purpose: the panel's
    /// advice for "the claim did not complete" and "the vault request did not
    /// complete" is the same sentence (check the deployment, try again), and two
    /// kinds that mean one thing are the collapse this family exists to avoid.
    #[error("lever_enrol: the vault request did not complete: {0}")]
    Unreachable(String),

    /// ⚠ **THE WRITE'S OUTCOME IS UNKNOWN, and the key is RETAINED with it.**
    ///
    /// A transport failure (or any failure that is not a definitive refusal) on
    /// `PUT /v1/sync/vault` leaves the one state this build cannot resolve from the
    /// client alone: the server may have COMMITTED the wrap after the request left. The
    /// body therefore does NOT discard the freshly minted key on this arm — it keeps it
    /// in the session store under its owner and answers this kind, so the UI can offer
    /// "finish enrolment" instead of the retry's `lever_already_enrolled`, which cannot
    /// tell "someone else's wrap" from "my own PUT that landed" and used to block
    /// first-time setup until the process restarted.
    ///
    /// ⚠ **THE FULL FIX NEEDS THE LEVER SERVER**: a truly idempotent create, or a
    /// reconcile that compares the landed row against the EXACT wrap, needs a server
    /// capability (the row would have to identify WHICH wrap it holds) this client
    /// cannot get alone. This variant is the client half — retain + a distinct kind.
    ///
    /// A DEFINITIVE server refusal (400/401/403/409/413 — the variants
    /// [`remote`] names) still means the wrap was NOT stored, and those arms keep
    /// dropping the key.
    #[error(
        "lever_enrol: the write's outcome is unknown (the server may have committed the wrap), \
         so the fresh vault key is retained for this session — retry to finish enrolment"
    )]
    WriteUnknownOutcome(String),
}

impl LeverEnrolError {
    /// The wire discriminator (the ADR 0063 shape both sibling families set, and the
    /// words the panel's union is written against).
    ///
    /// ⚠ `lever_bad_password` AND `lever_not_paired` ARE DIFFERENT STRINGS ON
    /// PURPOSE. The panel renders each state distinctly — collapsing them was a review
    /// finding on the notifier — and "your password is too short" and "pair this
    /// device first" have different fixes.
    ///
    /// ⚠ **THE THREE REMOTE-FAMILY KINDS ARE SHARED WITH `commands::lever::sync`'s own
    /// family, VERBATIM, and that is deliberate rather than lazy.** `lever_not_paired`,
    /// `lever_ownerless` and `lever_enrol_seal` are the same three facts a sync pass can
    /// hit that an enrolment can, and the panel's advice for each is identical — which is
    /// why `LeverSyncError` names all three with the same strings rather than inventing
    /// sync-spelled copies. A reader changing one of these strings changes both panels.
    pub fn kind(&self) -> &'static str {
        match self {
            LeverEnrolError::ShortPassword => "lever_bad_password",
            LeverEnrolError::NotPaired => "lever_not_paired",
            LeverEnrolError::Ownerless => "lever_ownerless",
            LeverEnrolError::Crypto(_) => "lever_enrol_crypto",
            LeverEnrolError::Seal(_) => "lever_enrol_seal",
            LeverEnrolError::Unauthenticated => "lever_enrol_unauthenticated",
            LeverEnrolError::Forbidden => "lever_enrol_forbidden",
            LeverEnrolError::AlreadyEnrolled => "lever_already_enrolled",
            LeverEnrolError::Unreachable(_) => "lever_unreachable",
            LeverEnrolError::WriteUnknownOutcome(_) => "lever_enrol_write_unknown",
        }
    }
}

/// ⚠ NO SERDE DERIVE on [`LeverEnrolError`], and it is load-bearing rather than
/// conventional (both sibling families in the parent module record the same): Tauri's
/// blanket `From` impl for every serde-encodable error would win over this one and
/// replace the sentence with whatever serde could encode. `#[from]` on two variants
/// does NOT make the enum serde-encodable — that needs `#[derive(Serialize)]` — so
/// the hand-written envelope below is what reaches the webview.
impl From<LeverEnrolError> for tauri::ipc::InvokeError {
    fn from(err: LeverEnrolError) -> Self {
        // Exhaustive on purpose: no catch-all arm, so a new variant has to be named
        // HERE and in `kind()`, and neither can be added without the other.
        let mut body = serde_json::Map::new();
        body.insert(
            "kind".into(),
            serde_json::Value::String(err.kind().to_string()),
        );
        body.insert("message".into(), serde_json::Value::String(err.to_string()));
        tauri::ipc::InvokeError(serde_json::Value::Object(body))
    }
}

/// Map a `LeverError` from one of the two vault routes onto this family.
fn remote(err: LeverError) -> LeverEnrolError {
    match err {
        LeverError::Unauthenticated { .. } => LeverEnrolError::Unauthenticated,
        LeverError::Forbidden { .. } => LeverEnrolError::Forbidden,
        // ⚠ `Transport` IS THE ONE ARM WHOSE OUTCOME IS UNKNOWN: the request may have
        // reached the server and committed before the connection failed, so on the
        // WRITE route it is not the same fact as "lever refused" and the caller
        // re-maps it to `WriteUnknownOutcome` (which retains the key). A malformed
        // body or a refused status still means the wrap was NOT stored.
        other => LeverEnrolError::Unreachable(other.to_string()),
    }
}

/// Whether an error from `write_vault` is a DEFINITIVE refusal — lever answered, and
/// the answer says the wrap was NOT stored. Everything else (a transport failure, a
/// thread that could not be spawned, a refusal that never named itself) leaves the
/// outcome UNKNOWN: the server may have committed the PUT after the request left.
///
/// ⚠ THE LIST IS DELIBERATELY SMALL. The four variants are the ones the family's own
/// [`remote`] and its own arms name as lever's ANSWERS; adding one here without a
/// status behind it would turn an unknown outcome into a dropped key, which is the
/// defect this pair exists to prevent.
fn is_definitive_write_refusal(error: &LeverEnrolError) -> bool {
    matches!(
        error,
        LeverEnrolError::Unauthenticated
            | LeverEnrolError::Forbidden
            | LeverEnrolError::AlreadyEnrolled
            | LeverEnrolError::NotPaired
    )
}

// ── the command ──────────────────────────────────────────────────────────────

/// Enrol an encryption password for this install: generate a random vault key, seal
/// it under the password, `PUT /v1/sync/vault`, and KEEP THE KEY.
///
/// ⚠ **WHERE THE KEY WENT — read this before changing anything below.**
/// [`crypto::new_vault_key`] runs EXACTLY ONCE per install and its output is never
/// re-derived, so the sealed row on lever is the only durable copy written by
/// first-time enrolment. The separate unlock route can read that existing wrapped key
/// and [`seal::vault_unwrap`] needs the password this machine did not keep. The fresh key
/// is written into this process's [`VaultKeyStore`] by [`enrol_with_vaulter`], under the
/// credential's `owner_hint` — the lever `users.id`, which is also the AAD's user
/// half — BEFORE this command returns, and Task 5's reader [`take_vault_key`] is
/// what hands it to `lever_sync_now` and to `sync_loop`'s corpus cycle.
///
/// **It is in memory for the life of the process and nowhere else**: not on disk,
/// not in the settings document, not in a log line, and NOT in this command's return
/// value. A process restart locks the already-enrolled vault; the panel offers unlock
/// for that account, while first-time enrolment remains available when no wrap exists.
///
/// THE FLOW, and every step's refusal is named on the wire:
///
/// 1. The password is at least [`MIN_PASSWORD_RUNES`] RUNES → else
///    [`LeverEnrolError::ShortPassword`]. Checked HERE, before any request is spent,
///    because 600 000 rounds to answer a typo is a bad trade and lever's own client
///    refuses the same way.
/// 2. The credential is read from the managed dir → else
///    [`LeverEnrolError::NotPaired`]; its `owner_hint` is non-empty → else
///    [`LeverEnrolError::Ownerless`].
/// 3. `GET /v1/sync/vault` reads the row's OWN salt and round count
///    ([`vault_inputs_from`]). **A MISS IS A 200 WITH `has_vault_key: false`, never a
///    404** — and a HIT is a refusal: a wrap that already exists is
///    [`LeverEnrolError::AlreadyEnrolled`], because replacing it would orphan every
///    record sealed under its key (ADR 0149's third limit). The salt exists from the
///    row's creation and `kdf_salt` is never rotated (lever ADR 0007 §11).
/// 4. [`crypto::new_vault_key`] — the CSPRNG, once, and NOT derived from anything.
/// 5. [`seal::vault_wrap_request`] seals it: PBKDF2 at the row's own count, a fresh
///    nonce, the AAD `crypto::build_vault_aad(user_id)`, and the plaintext is the
///    random `WK` — never the derived key (ADR 0149's whole decision).
/// 6. `PUT /v1/sync/vault` stores the body. **204 is the success.**
/// 7. ⚠ **THE KEY GOES INTO THE SESSION STORE**, then the outcome. A key that was
///    sealed but not stored is the deadlock ADR 0149 names, so step 7 is not
///    optional and a test pins it.
///
/// THE PASSWORD IS AN ARGUMENT TO A DERIVATION AND NOTHING ELSE: it reaches step 1's
/// rune count and step 5's KDF, no `debuglog` line carries it, no error variant can
/// hold it, and it is not a field of anything this module declares.
#[tauri::command]
pub async fn lever_enrol(
    credential: tauri::State<'_, Arc<LeverCredentialDir>>,
    config: tauri::State<'_, Arc<LeverConfigDir>>,
    password: String,
) -> Result<LeverEnrolOutcome, LeverEnrolError> {
    let credential_dir = credential.0.clone();
    let config_dir = config.0.clone();
    // The password is owned by the blocking task: the KDF and keyring operations are
    // synchronous, and no log line, error variant or outcome field may carry it.
    tauri::async_runtime::spawn_blocking(move || {
        enrol_with_vaulter_in_dirs(&credential_dir, &config_dir, &password, vaulter())
    })
    .await
    .map_err(|error| LeverEnrolError::Unreachable(format!("the enrolment task failed: {error}")))?
}

/// THE BODY, with the credential dir, the password and the seam taken directly.
///
/// Split out of the `#[tauri::command]` wrapper for the ONE reason the parent
/// module's `pair_with_credential_dir` is split out: `tauri::State` cannot be
/// constructed outside a running Tauri app, so a wrapper taking it could only be
/// driven through `src-tauri/tests/ipc.rs`'s harness — which declares its OWN handler
/// list and so cannot prove `lib.rs` registers the command either.
#[cfg(test)]
pub fn enrol_with_vaulter(
    credential_dir: &std::path::Path,
    password: &str,
    installed: Option<SharedVaulter>,
) -> Result<LeverEnrolOutcome, LeverEnrolError> {
    // Existing unit tests use a credential-only fixture. Supply a separate temp
    // settings directory so the compatibility path never reads the real config dir.
    let config_dir = credential_dir.join("test-config");
    enrol_with_vaulter_in_dirs(credential_dir, &config_dir, password, installed)
}

pub fn enrol_with_vaulter_in_dirs(
    credential_dir: &std::path::Path,
    config_dir: &std::path::Path,
    password: &str,
    installed: Option<SharedVaulter>,
) -> Result<LeverEnrolOutcome, LeverEnrolError> {
    // (1) THE RUNE COUNT, BEFORE ANYTHING ELSE. A `String` is not a rune count, so
    // the floor is counted in `chars()` — `derive_vault_key`'s own rule, and the
    // reason a multi-byte password is the interesting test case for this arm.
    let runes = password.chars().count();
    if runes < MIN_PASSWORD_RUNES {
        // THE LOG NAMES THE COUNT AND NOT THE PASSWORD. A short password's LENGTH is
        // not a secret and is the only half of this failure a supporter needs.
        debuglog::log(&format!(
            "lever: enrolment REFUSED — the password is {runes} runes, under the \
             {MIN_PASSWORD_RUNES}-rune floor"
        ));
        return Err(LeverEnrolError::ShortPassword);
    }

    // (2) THE CREDENTIAL AND ITS OWNER.
    let credential = require_credential(credential_dir)?;
    // Capture this explicit operation before any blocking network/KDF work. A token
    // captured before Lock is rejected at commit; one captured after Lock can establish
    // a new explicit state.
    let generation = operation_token(&credential.owner_hint).ok_or_else(|| {
        LeverEnrolError::Unreachable(
            "the vault was locked while this enrolment was starting; try again".into(),
        )
    })?;
    let remember = remember_vault_key(config_dir);

    // (3)-(6) THE TWO ROUTES AND THE SEAL, through whatever seam is installed. ⚠ THE
    // CREDENTIAL READ IN STEP (2) IS THREADED THROUGH AND NOT RE-READ PER ROUTE, so the
    // seal's AAD and the PUT's token can never name two different accounts — see
    // `seal_and_store_wrap`'s doc. The key is returned to this caller for one guarded
    // commit on both success and unknown-outcome retention.
    let Some(vaulter) = installed else {
        debuglog::log(
            "lever: enrolment REFUSED — no vaulter is registered (this build's setup() did \
             not install one)",
        );
        return Err(LeverEnrolError::NotPaired);
    };

    // (6b)-(7) THE KEY GOES THROUGH ONE GUARDED COMMIT on both success and unknown-outcome
    // retention. A Lock that completed after the operation token was captured rejects the
    // commit before either memory or keyring is written.
    //
    // ⚠ THE FULL FIX — an idempotent create or a server-side reconcile against the
    // exact wrap — needs a lever capability this client cannot get alone and is NOT
    // done here; the retain + distinct kind IS the client half.
    match seal_and_store_wrap(vaulter.as_ref(), credential_dir, &credential, password) {
        Ok((mut outcome, vault_key, key_retained)) => {
            let committed = commit_vault_key_operation(
                &credential.owner_hint,
                vault_key,
                generation,
                &credential,
                remember,
            );
            if key_retained {
                return Err(LeverEnrolError::WriteUnknownOutcome(
                    if committed {
                        "the write's outcome is unknown; the fresh vault key is retained for this \
                         session — finish enrolment by retrying"
                    } else {
                        "the write's outcome is unknown, but the vault was locked or enrolled again \
                         while this enrolment was in flight; no key was retained — retry enrolment"
                    }
                    .into(),
                ));
            }
            if !committed {
                return Err(LeverEnrolError::Unreachable(
                    "the vault was locked or enrolled again while this enrolment was in flight; try again"
                        .into(),
                ));
            }
            outcome.key_held_in_session = vault_keys().get(&credential.owner_hint).is_some();

            // THE ONE LINE THIS COMMAND WRITES ABOUT THE OUTCOME. It carries the OWNER
            // (identity — `auth.Device.UserID`'s own doc says it is safe to log) and
            // NOT the password, NOT the key and NOT the blob.
            debuglog::log(&format!(
                "lever: enrolled — a fresh vault key was sealed under owner {} and is held in \
                 this process for the session (the sealed row is the durable copy; an \
                 already-enrolled device uses unlock after a restart)",
                credential.owner_hint
            ));
            Ok(outcome)
        }
        Err(error) => Err(error),
    }
}

/// (3)-(6): read the row, generate `WK`, seal it, store the body — all against ONE
/// credential.
///
/// Returns the outcome AND the key rather than writing the store itself, so a reader
/// of [`enrol_with_vaulter`] can see exactly ONE place the key leaves — and so a test
/// can assert the store write happened by reading the key back out of it. The boolean is
/// true when the write's outcome is unknown and the caller must retain the key.
///
/// ⚠ **THE CREDENTIAL IS AN ARGUMENT AND BOTH ROUTES RUN AGAINST IT, and the reason is
/// the wrong-account wrap: the seal's AAD is built from `credential.owner_hint`, so if
/// the routes could observe DIFFERENT credentials — a `lever_pair` swapping the file
/// between the GET and the PUT — the wrap would be sealed under the OLD owner's AAD and
/// sent with the NEW device's token. Lever has no delete verb and no GC, so such a wrap
/// would be committed permanently, unreadable by anyone. The credential is therefore
/// read ONCE (step (2), in the caller) and threaded through here; before the PUT, the
/// disk is re-read and a DIFFERENT credential is a REFUSAL rather than a proceed.**
///
/// ⚠ **THE KEY LEAVES HERE TOO, but not unconditionally.** An `Ok` arm answers the key
/// normally; a write whose outcome is UNKNOWN returns the same key with the retention
/// marker, and the caller performs the guarded commit before answering
/// `lever_enrol_write_unknown`.
fn seal_and_store_wrap(
    vaulter: &dyn Vaulter,
    credential_dir: &std::path::Path,
    credential: &store::LeverCredential,
    password: &str,
) -> Result<
    (
        LeverEnrolOutcome,
        [u8; VAULT_KEY_SIZE],
        bool, /* whether the key was already stored under an unknown outcome */
    ),
    LeverEnrolError,
> {
    // (3) READ THE ROW BEFORE CHOOSING DERIVATION INPUTS. Lever answers a first-run
    // miss with `has_vault_key: false` and ZEROED fields: there is no row, salt, or
    // iteration count to read yet. Only that exact empty response gets fresh inputs;
    // an existing or malformed row is still parsed strictly, and an existing wrap is
    // never replaced.
    let read = vaulter.read_vault(credential_dir, credential)?;
    let inputs = if !read.has_vault_key
        && read.kdf_version == 0
        && read.kdf_params.is_empty()
        && read.kdf_salt.is_empty()
    {
        VaultInputs {
            iterations: crypto::DEFAULT_ITERATIONS,
            kdf_version: SUPPORTED_KDF_VERSION,
            salt: crypto::new_salt()
                .map_err(LeverEnrolError::Crypto)?
                .to_vec(),
            has_wrapped_key: false,
        }
    } else {
        vault_inputs_from(&read).map_err(LeverEnrolError::Seal)?
    };

    // (3b) ⚠ AN ENROLMENT AGAINST AN EXISTING WRAP IS REFUSED, and this is the
    // line that stops a silent, permanent loss of the corpus. Sealing is one-way
    // and `kdf_salt` is never rotated: a second enrolment would mint a DIFFERENT
    // random key and PUT it over the wrap every existing record was sealed under.
    // The first enrolment route does not return the wrapped blob, while the separate unlock
    // route delivers the existing wrapped key. A real password CHANGE still needs the old
    // password to unwrap and re-seal the same key, so replacement remains a refusal here.
    if read.has_vault_key {
        debuglog::log(
            "lever: enrolment REFUSED — this account already has a wrapped key, and replacing \
             it would orphan every record sealed under the old one",
        );
        return Err(LeverEnrolError::AlreadyEnrolled);
    }

    // (4) THE KEY — RANDOM, from the OS CSPRNG, and NEVER derived (ADR 0149).
    let vault_key = crypto::new_vault_key().map_err(LeverEnrolError::Crypto)?;

    // (5) THE SEAL. The count is the row's own and the plaintext is `vault_key`, not
    // the derived key; `vault_wrap_request`'s doc carries both warnings. ⚠ THE AAD'S
    // USER HALF IS THE ONE CREDENTIAL'S OWNER — the same credential the read ran
    // against, which is the whole point of threading it.
    let body = seal::vault_wrap_request(&credential.owner_hint, password, &vault_key, &inputs)
        .map_err(LeverEnrolError::Seal)?;

    // (5b) ⚠ THE RE-PAIR CHECK, BETWEEN THE ROUTES: the disk is re-read and a
    // credential that is no longer the one this enrolment read is a REFUSAL. Without
    // it, a `lever_pair` landing between the GET and the PUT would send the wrap below
    // with the NEW device's token while its AAD named the OLD owner — and the two
    // routes' own clients could not notice, because each is built from the credential
    // it was handed. The kind is the pairing family's own (`NotPaired`): the fact is
    // "this install's pairing changed under an in-flight enrolment", and the remedy is
    // to run the enrolment again against the stable credential.
    let current = store::load(&store::credential_path_in(credential_dir));
    if current.as_ref() != Some(credential) {
        debuglog::log(
            "lever: enrolment REFUSED — the stored credential changed between the vault read \
             and the vault write (a re-pair mid-flight), so the wrap sealed under the old \
             owner's AAD must not be sent with the new device's token",
        );
        return Err(LeverEnrolError::NotPaired);
    }

    // (6) THE WRITE. 204 → `Ok(())`; a definitive refusal is a named refusal above.
    // THE BODY IS NEVER LOGGED — it carries the blob.
    //
    // ⚠ AN UNKNOWN OUTCOME IS NOT A DROPPED KEY. A transport failure after the request
    // left may mean the server COMMITTED the wrap, so the key is RETAINED under its
    // owner and the caller answers `WriteUnknownOutcome` — the panel offers "finish
    // enrolment" rather than the retry's unanswerable `lever_already_enrolled`. A
    // DEFINITIVE refusal means the wrap was not stored and the key is dropped, as it
    // always was.
    if let Err(error) = vaulter.write_vault(credential_dir, credential, &body) {
        if is_definitive_write_refusal(&error) {
            return Err(error);
        }
        // The caller performs the guarded retention commit. Returning the key with an
        // unknown-outcome marker keeps memory and the optional keyring save serialized
        // with Lock instead of writing here before the generation can be checked.
        debuglog::log(
            "lever: enrolment — the write's outcome is UNKNOWN (the server may have committed \
             the wrap); returning the fresh vault key for one guarded retention commit",
        );
        return Ok((
            LeverEnrolOutcome {
                enrolled: false,
                owner_hint: credential.owner_hint.clone(),
                key_held_in_session: false,
            },
            vault_key,
            true,
        ));
    }

    Ok((
        LeverEnrolOutcome {
            enrolled: true,
            owner_hint: credential.owner_hint.clone(),
            key_held_in_session: false,
        },
        vault_key,
        false,
    ))
}

/// The derivation inputs of a `GET /v1/sync/vault` row, refusing a KDF generation this
/// build does not know.
///
/// ⚠ **WHY NOT [`seal::vault_inputs`]**: that one takes a `&LeverClient` and does its
/// OWN `GET`, which would spend the request this function has already spent — and the
/// row it would fetch is the row the argument carries. So the two lines it is made of
/// are spelled here, over the row in hand, and its two refusals are honoured:
/// [`SUPPORTED_KDF_VERSION`] is checked BEFORE a round is spent (`seal.rs`'s own
/// instruction on `VaultInputs::kdf_version`), and the count comes out of the row's
/// OWN `kdf_params` via [`seal::iterations_of`] rather than from
/// `crypto::DEFAULT_ITERATIONS` — `docs/api-v1.md:764-770` forbids the constant, and a
/// wrap is recoverable ONLY at the count it was wrapped at.
///
/// A `pub` because the barrel `lever::sync` re-exports [`seal::vault_inputs`] and not
/// this: the row-reading half of that pair is the async client call, and this is the
/// synchronous one, which is the half a caller holding a `VaultRead` needs.
pub fn vault_inputs_from(read: &VaultRead) -> Result<VaultInputs, seal::SealError> {
    if read.kdf_version != SUPPORTED_KDF_VERSION {
        // ⚠ `UnknownSchemaVersion` IS THE ARM THIS ENUM ALREADY USES for "the shape is
        // not the shape it claims" (`iterations_of`, `text_cell`'s missing column),
        // and the figure carried is the version the reader saw.
        return Err(seal::SealError::UnknownSchemaVersion(
            read.kdf_version as u8,
        ));
    }
    Ok(VaultInputs {
        iterations: seal::iterations_of(&read.kdf_params)?,
        kdf_version: read.kdf_version,
        salt: crypto::b64_decode(&read.kdf_salt)?,
        has_wrapped_key: read.has_vault_key,
    })
}

/// (2) The stored credential, and the two refusals the empty states need.
///
/// ⚠ **THE DIR IS THE DIRECTORY THE CREDENTIAL LIVES IN** —
/// `LeverCredentialDir::production()`'s `dirs::data_dir()/archimedes` — with
/// [`store::credential_path_in`] appending ONLY the filename. A doubled `archimedes/`
/// component made a paired device answer `NotPaired` and shipped once, so this is the
/// pairing that pairing's own doc warns about.
pub fn require_credential(
    credential_dir: &std::path::Path,
) -> Result<store::LeverCredential, LeverEnrolError> {
    let credential = store::load(&store::credential_path_in(credential_dir))
        .ok_or(LeverEnrolError::NotPaired)?;
    // ⚠ THE INVARIANT IS READ FROM ITS ONE HOME (`commands::lever::has_owner`) rather than
    // re-spelled as a bare `is_empty()` — the three call sites that each spelled it are how
    // an invariant ends up with three answers.
    if !crate::commands::lever::has_owner(&credential.owner_hint) {
        debuglog::log(
            "lever: enrolment REFUSED — the stored credential has no owner, so the wrap would be \
             sealed under an empty AAD (fail-closed) and `kdf_salt` is never rotated, so it could \
             not be re-written either",
        );
        return Err(LeverEnrolError::Ownerless);
    }
    Ok(credential)
}

/// Install the production [`Vaulter`] — the ONE line `lib.rs`'s `setup()` calls,
/// beside `commands::lever::install_pairer`.
///
/// ⚠ **IT IS IDEMPOTENT AND IT CANNOT FAIL**, which is why `setup()` calls it
/// unconditionally: the slot is a `Mutex<Option<…>>` and a second registration
/// overwrites the first, so a re-entrant `setup()` on a mock runtime does not panic
/// the way a `OnceLock` would.
///
/// THE ORDER OF THE TWO INSTALLS DOES NOT MATTER and the two are not coupled: a
/// vaulter reads the credential from the managed dir at the point of use, so an
/// unpaired device answers [`LeverEnrolError::NotPaired`] from the command's own step
/// (2) long before the slot is reached.
pub fn install_vaulter() {
    set_vaulter(Arc::new(HttpVaulter));
}

// ── the test doors ───────────────────────────────────────────────────────────
//
// `commands/lever/tests/enrol.rs` drives the command's BODY rather than its
// `#[tauri::command]` wrapper, because `tauri::State` cannot be constructed outside a
// running app, and it drives the vaulter slot through [`with_vaulter`] rather than
// through a `set`/`clear` pair — the parent module's `with_pairer` reasoning, which
// MEASURED two cross-test reads in that file's own development.

/// ⚠ **THE TEST DOOR: forget `user_id`'s key — the RESTART state, made reachable.**
///
/// [`VaultKeyStore::forget`] is the store's own door and its doc says the only callers are
/// tests, because production never clears a key (dropping one would drop the only readable
/// copy). What was missing is a way to reach that state THROUGH THE SLOT rather than by
/// building a store and installing it, which is what a test of a command that READS the
/// slot needs: `commands::lever::tests::sync` drives
/// `a_session_with_no_held_key_refuses_even_when_the_row_says_enrolled`, and the state it
/// needs is "the row says enrolled and this process holds nothing", which is every restart.
///
/// `#[cfg(test)]` AND NOT PRODUCTION, on the reason [`VaultKeyStore::forget`] gives: a door
/// with no production caller is the write-only shape, and this one's only callers are the
/// two restart-state fixtures.
#[cfg(test)]
pub fn forget_vault_key(user_id: &str) {
    vault_keys().forget(user_id);
}

/// Install `vaulter` for the duration of `body`, then restore whatever was there.
///
/// ⚠ THE RESTORE IS THE POINT: a test that installed a fake and left it would make
/// every test that ran after it drive the FAKE. The window is one synchronous
/// callback, which is what a test can actually hold — a `MutexGuard` is not `Send` and
/// the command's body is async, so a lock held across an `await` is not expressible.
#[cfg(test)]
pub fn with_vaulter<T, E>(
    vaulter: SharedVaulter,
    body: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let previous = {
        let mut slot = match VAULTER.lock() {
            Ok(slot) => slot,
            Err(poisoned) => poisoned.into_inner(),
        };
        let previous = slot.clone();
        *slot = Some(vaulter);
        previous
    };
    let outcome = body();
    if let Ok(mut slot) = VAULTER.lock() {
        *slot = previous;
    }
    outcome
}

/// THE INSTALLED VAULTER — the route slot, read.
///
/// ⚠ **IT WAS `#[cfg(test)]` AND NOW IT IS NOT, and the reason is that Task 5's command
/// is a SIBLING MODULE rather than a test.** `commands::lever::sync` has to reach
/// `GET /v1/sync/vault` to decide whether a wrap is stored before it seeds, and the whole
/// point of the [`Vaulter`] seam is that the route is spelled ONCE: a second reader would
/// be a second thing to keep in step with lever's absence contract ("a miss is a 200 with
/// `has_vault_key: false`, never a 404").
///
/// A test that asserts the slot is filled uses the same door, which is why the item lost
/// its `cfg(test)` rather than gaining a second copy.
pub fn installed_vaulter() -> Option<SharedVaulter> {
    vaulter()
}
