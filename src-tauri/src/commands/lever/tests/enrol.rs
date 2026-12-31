//! THE VAULT ENROLMENT COMMAND'S TESTS — the four claims the plan names for
//! `commands/lever/enrol.rs`, plus the two ADR 0149 sentences that are requirements
//! on the CALLER rather than on the crypto module:
//!
//!   1. **THE KEY LEAVES THE COMMAND** — `new_vault_key()`'s output reaches the
//!      session store in the SAME command that seals it. This is the claim the ADR
//!      says has no symptom until a human hits it, so it is pinned by reading the key
//!      back out through [`take_vault_key`] and by opening the sealed blob with
//!      [`seal::vault_unwrap`] to prove the two are the SAME 32 bytes.
//!   2. **THE PASSWORD NEVER PERSISTS** — no file in the fixture carries it, no error
//!      sentence carries it, and the outcome has no field for it.
//!   3. **THE WRAP IS SEALED THE WAY ADR 0149 SPECIFIES IT** — the plaintext is the
//!      random `WK` and not the derived key, and the row's OWN salt and count are
//!      what travel.
//!   4. **EVERY REFUSAL HAS ITS OWN KIND**, and the two the panel branches on hardest
//!      (`lever_bad_password`, `lever_ownerless`) are distinct strings.
//!
//! ⚠ **NO TEST HERE WRITES TO `store::credential_path()`.** That is a REAL user's
//! token path, shown once and unrecoverable, and `lever/notify.rs` shipped exactly
//! that defect once. Every test writes into a `tempfile::TempDir` through
//! [`Fixture`].
//!
//! ⚠ **AND NO PASSWORD, KEY OR BLOB IS ECHOED INTO A SENTENCE A LOG CARRIES.** The
//! fixtures carry a fake password that is obviously fake; the assertions compare
//! values rather than printing them.
//!
//! WHY THIS IS A `tests/` CHILD AND NOT AN INLINE `mod tests`: `commands/lever.rs`
//! measured 582 code lines against a production gate of 800 when this landed, and an
//! inline `#[cfg(test)] mod tests` COUNTS toward that figure — while a file under a
//! `tests/` directory classifies as the TEST class with its own 1,000 gate. The split
//! is ADR 0113's "split on a subject boundary", recorded in `enrol.rs`'s header.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use base64::Engine as _;

// ⚠ `super` here is `commands::lever::tests`, NOT `commands::lever`, so every item of
// the parent's sibling module is spelled through its full path — the
// `commands/tasks/tests/board.rs` precedent's rule.
use crate::commands::lever::enrol::installed_vaulter;
use crate::commands::lever::enrol::vault_inputs_from;
use crate::commands::lever::enrol::with_vaulter;
use crate::commands::lever::enrol::{
    enrol_with_vaulter, install_vaulter, require_credential, set_vault_key, take_vault_key,
    LeverEnrolError, LeverEnrolOutcome, VaultKeyStore, Vaulter,
};
use crate::commands::lever::store;
use crate::commands::lever::take_vault_key as take_key_from_parent;
use crate::lever::client::types::{VaultPut, VaultRead};
use crate::lever::crypto::{self, VAULT_KEY_SIZE};
use crate::lever::sync::{seal, SUPPORTED_KDF_VERSION};

// ── the fixtures every test below reads ──────────────────────────────────────

/// A password over the 8-rune floor, and DELIBERATELY not a word: the floor is
/// counted in runes, so a test that wanted to prove the count is in runes rather than
/// in bytes uses a multi-byte one further down.
const PASSWORD: &str = "correct horse battery staple";

/// A per-user salt. NOT a secret (lever ADR 0007 §11) and never rotated, which is why
/// a fixture may carry one in the clear.
const SALT: &[u8] = b"0123456789abcdef";

/// A round count that is NOT the shipped 600 000, so a test that defaulted the count
/// instead of reading the row's own would produce a wrap that does not open at this
/// figure — the failure `docs/api-v1.md:764-770` exists to prevent. It is also cheap:
/// the KDF is only run twice per enrolment here.
const ITERATIONS: u32 = 4_000;

/// The lever user id the fixture's credential carries. IDENTITY, never a credential —
/// and deliberately NOT the device label, so an assertion that the store is keyed on
/// the OWNER and not on the device cannot pass by accident.
const OWNER: &str = "usr_0123456789abcdef";

/// A `kdf_params` JSON object carrying the fixture's own count.
fn kdf_params() -> String {
    serde_json::json!({ "iterations": ITERATIONS }).to_string()
}

/// The row a first enrolment reads: a vault miss is a **200 with `has_vault_key:
/// false`** and the server's all-zero empty response. There is no existing row, salt,
/// or iteration count to recover yet.
fn vault_miss() -> VaultRead {
    VaultRead {
        kdf_params: String::new(),
        kdf_version: 0,
        kdf_salt: String::new(),
        has_vault_key: false,
    }
}

/// A populated miss with derivation inputs already present. Strict parsing tests use
/// this shape; it is not Lever's empty first-run response.
fn populated_vault_miss() -> VaultRead {
    VaultRead {
        kdf_params: kdf_params(),
        kdf_version: SUPPORTED_KDF_VERSION,
        kdf_salt: base64::engine::general_purpose::STANDARD.encode(SALT),
        has_vault_key: false,
    }
}

/// The same populated row AFTER a wrap was stored — the one difference is the flag,
/// which is what the enrolment REFUSAL reads (`AlreadyEnrolled`).
fn vault_hit() -> VaultRead {
    VaultRead {
        has_vault_key: true,
        ..populated_vault_miss()
    }
}

// ── the vaulter slot, and the one door a test uses to drive it ───────────────
//
// The slot is a PROCESS-GLOBAL (`enrol.rs`'s `VAULTER`) and `cargo test` runs a
// module's tests CONCURRENTLY, which is the hazard the parent module's `PAIRER` doc
// MEASURED in its own development: an unregistered-refusal test found a pairer where
// it had just cleared one. So [`with_vaulter`] installs the fake for ONE synchronous
// callback and restores the previous value afterwards.
//
// ⚠ **AND THE GUARD BELOW IS EXCLUSIVE, NOT SHARED.** `pair.rs` tried a read-preferring
// `RwLock` and measured it WORSE (five failures in eight runs against one in six with a
// plain `Mutex`): `install_vaulter()` and a sibling's enrolment are both short, so a
// read lock lets them interleave and the sibling then reads the PRODUCTION vaulter.
// Only mutual exclusion fixes that, and it costs nothing — every test here finishes in
// microseconds, because the one test that spends wall clock takes no part of the slot.
static SLOT: Mutex<()> = Mutex::new(());

/// Take the slot's lock — every test that touches the slot holds this.
///
/// ⚠ **CALLED BY [`enrol_through`] AND BY NO TEST.** A test that took it as well would
/// deadlock, because the door already holds it and `std::sync::Mutex` is not
/// re-entrant.
pub(crate) fn slot_guard() -> MutexGuard<'static, ()> {
    SLOT.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// THE KEY SLOT'S GUARD, shared with `commands::lever::tests::sync` — the two files both
/// read and write the process-global `VAULT_KEYS`, so they have to hold ONE mutex rather
/// than each having their own. `commands::lever::enrol` owns the slot and this is the
/// door beside it, for the reason its own `SLOT` doc gives.
pub(crate) fn key_slot_guard() -> MutexGuard<'static, ()> {
    use std::sync::{Mutex, OnceLock};
    static KEYS_SLOT: OnceLock<Mutex<()>> = OnceLock::new();
    KEYS_SLOT
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A vaulter that answers a canned row and RECORDS the body it was handed.
///
/// The recorder is the point: the wrap's plaintext is the claim under test, so a test
/// has to read the blob the command PUT rather than reconstructing one.
struct RecordingVaulter {
    read: VaultRead,
    /// What `write_vault` received, if it ran at all.
    written: Mutex<Option<VaultPut>>,
    /// Whether the read ran — a refusal that never spent the request is a different
    /// fact from one that did.
    read_ran: Mutex<bool>,
    /// The row's answer on the read. `Err` drives the remote-refusal arms.
    read_error: Option<LeverEnrolError>,
    /// The credential the READ saw and the credential the WRITE saw. A fake that
    /// re-read the disk per route would answer both from disk; this one records what
    /// the BODY handed it, so a case can prove both routes ran against ONE credential.
    read_credential: Mutex<Option<store::LeverCredential>>,
    write_credential: Mutex<Option<store::LeverCredential>>,
    /// A one-shot disk mutation, run INSIDE the fake's `read_vault` — i.e. BETWEEN the
    /// body's step-(2) read and the body's pre-write re-read. This is the only honest
    /// way to drive the swap window: the body reads the credential once at its step
    /// (2), so a file replaced before the call changes nothing, and the window the fix
    /// defends against is precisely "the file changed after the body read it".
    swap_on_read: Mutex<Option<store::LeverCredential>>,
    /// The write's answer. `Err` drives the unknown-outcome arm — a transport failure
    /// after the server may have COMMITTED the PUT — which is a different fact from a
    /// definitive refusal and the state the key must survive.
    write_error: Option<LeverEnrolError>,
}

impl RecordingVaulter {
    fn new(read: VaultRead) -> Arc<Self> {
        Arc::new(Self {
            read,
            written: Mutex::new(None),
            read_ran: Mutex::new(false),
            read_error: None,
            read_credential: Mutex::new(None),
            write_credential: Mutex::new(None),
            swap_on_read: Mutex::new(None),
            write_error: None,
        })
    }

    /// The same, but the read fails with `error` — the two remote-refusal arms.
    fn failing_read(read: VaultRead, error: LeverEnrolError) -> Arc<Self> {
        Arc::new(Self {
            read,
            written: Mutex::new(None),
            read_ran: Mutex::new(false),
            read_error: Some(error),
            read_credential: Mutex::new(None),
            write_credential: Mutex::new(None),
            swap_on_read: Mutex::new(None),
            write_error: None,
        })
    }

    /// The same, but the WRITE fails with `error` — the unknown-outcome arm's driver.
    fn failing_write(read: VaultRead, error: LeverEnrolError) -> Arc<Self> {
        Arc::new(Self {
            read,
            written: Mutex::new(None),
            read_ran: Mutex::new(false),
            read_error: None,
            read_credential: Mutex::new(None),
            write_credential: Mutex::new(None),
            swap_on_read: Mutex::new(None),
            write_error: Some(error),
        })
    }

    /// Replace the credential on disk the next time `read_vault` runs — the swap
    /// window, driven from inside the call rather than before it.
    fn swap_credential_on_read(&self, credential: store::LeverCredential) {
        *self.swap_on_read.lock().expect("the swap slot") = Some(credential);
    }

    fn written(&self) -> Option<VaultPut> {
        self.written.lock().ok().and_then(|slot| slot.clone())
    }

    fn read_ran(&self) -> bool {
        *self.read_ran.lock().expect("the read flag")
    }

    /// The credential the read ran against, as the body handed it.
    fn read_credential(&self) -> Option<store::LeverCredential> {
        self.read_credential
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
    }

    /// The credential the write ran against, as the body handed it.
    fn write_credential(&self) -> Option<store::LeverCredential> {
        self.write_credential
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
    }
}

impl Vaulter for RecordingVaulter {
    fn read_vault(
        &self,
        credential_dir: &std::path::Path,
        credential: &store::LeverCredential,
    ) -> Result<VaultRead, LeverEnrolError> {
        *self.read_credential.lock().expect("the read credential") = Some(credential.clone());
        *self.read_ran.lock().expect("the read flag") = true;
        // THE SWAP WINDOW, driven from here and nowhere else: the disk changes AFTER
        // the body read the credential and BEFORE the body's pre-write re-read.
        if let Some(swapped) = self.swap_on_read.lock().expect("the swap slot").take() {
            store::save(&store::credential_path_in(credential_dir), &swapped)
                .expect("the mid-flight swap writes");
        }
        match &self.read_error {
            Some(error) => Err(clone_enrol_error(error)),
            None => Ok(self.read.clone()),
        }
    }

    fn write_vault(
        &self,
        _credential_dir: &std::path::Path,
        credential: &store::LeverCredential,
        body: &VaultPut,
    ) -> Result<(), LeverEnrolError> {
        *self.write_credential.lock().expect("the write credential") = Some(credential.clone());
        *self.written.lock().expect("the written slot") = Some(body.clone());
        match &self.write_error {
            Some(error) => Err(clone_enrol_error(error)),
            None => Ok(()),
        }
    }
}

/// A [`LeverEnrolError`] is not `Clone` (its two payloads are not — see the enum's
/// doc), so the fixture carries a FACTORY rather than a value and the fake builds a
/// fresh one per call.
fn clone_enrol_error(error: &LeverEnrolError) -> LeverEnrolError {
    match error {
        LeverEnrolError::Unauthenticated => LeverEnrolError::Unauthenticated,
        LeverEnrolError::Forbidden => LeverEnrolError::Forbidden,
        LeverEnrolError::NotPaired => LeverEnrolError::NotPaired,
        LeverEnrolError::Ownerless => LeverEnrolError::Ownerless,
        LeverEnrolError::ShortPassword => LeverEnrolError::ShortPassword,
        LeverEnrolError::Unreachable(msg) => LeverEnrolError::Unreachable(msg.clone()),
        other => LeverEnrolError::Unreachable(other.to_string()),
    }
}

/// A tempdir and the credential dir inside it — the shape the enrolment body is
/// driven against.
///
/// ⚠ A NESTED DIR ON PURPOSE, twice over, for the reason `pair.rs`'s fixture gives: the
/// credential dir is `dirs::data_dir()/archimedes` in production, so a bare tempdir
/// would not exercise `store::save`'s "the dir may not exist yet" path, and the nesting
/// is what makes a DOUBLED component visible.
pub(crate) struct Fixture {
    /// Keeps the tempdir alive; the credential dir lives inside it.
    _dir: tempfile::TempDir,
    /// The credential dir handed to the enrolment body.
    pub(crate) credential_dir: PathBuf,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let credential_dir = dir.path().join("archimedes");
        Self {
            _dir: dir,
            credential_dir,
        }
    }

    /// Write a paired credential with `owner_hint` set, the way `lever_pair` does.
    pub(crate) fn pair(&self, owner_hint: &str) {
        let credential = store::LeverCredential {
            base_url: "https://lever.example".to_string(),
            // A FAKE token, shaped like lever's and never sent: no request in this file
            // carries it, because every test drives the seam rather than a socket.
            token: "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
            owner_hint: owner_hint.to_string(),
            paired_at: 0,
        };
        store::save(
            &store::credential_path_in(&self.credential_dir),
            &credential,
        )
        .expect("the fixture's credential writes");
    }

    /// THE FILES ON DISK, walked — the proof that no password, key or blob landed
    /// anywhere. A path list rather than a byte scan, because a scan would have to
    /// hold the password to compare against and that is the thing under test.
    fn files(&self) -> Vec<String> {
        let mut out = Vec::new();
        walk(self._dir.path(), &mut out);
        out.sort();
        out
    }
}

fn walk(dir: &std::path::Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        out.push(path.display().to_string());
        if path.is_dir() {
            walk(&path, out);
        }
    }
}

/// THE SEVEN STEPS, spelled out where every test can see them — the body the
/// `#[tauri::command]` wrapper's `enrol_with_vaulter` call runs. Rune floor, credential,
/// owner, read the row, generate `WK`, seal it, `PUT`, store the key.
///
/// It is spelled out per test rather than factored into a helper ON PURPOSE, for the
/// reason `pair.rs`'s macro comment gives: a helper that read the slot at a point no
/// test could see reddened three of its tests with the empty-slot refusal. Every test
/// here goes through [`enrol_through`] instead, which holds the slot's lock for the
/// whole callback and hands the fake back so a test can read what it recorded.
/// ⚠ **ONE WINDOW PER ENROLMENT, TAKING BOTH SLOTS — and it is the MACRO that takes it,
/// not the door, and the reason is a MEASURED DEADLOCK plus a MEASURED race.**
///
/// THE RACE: `VAULT_KEYS` is a process-global `OnceLock` and `cargo test` runs a module's
/// tests concurrently, so a test that read `take_vault_key(OWNER)` AFTER its enrolment
/// returned sometimes got ANOTHER TEST'S key — which reddened
/// `the_wrap_seals_the_random_key_at_the_rows_own_salt_and_count`, whose ciphertext-slot
/// assertion compares two 32-byte arrays.
///
/// THE DEADLOCK: `std::sync::Mutex` is not re-entrant. A first attempt put the key guard
/// in a door of this file and had it call [`enrol_through`], which takes the vaulter slot —
/// and a test that held the key window and then called a door that took BOTH hung the whole
/// suite until it was killed. ⚠ **THE RULE, stated once here because
/// a reader of either file needs it: ONE WINDOW PER TEST, taken in the order KEY THEN
/// VAULTER, and the two doors are never nested.** [`enrol_through`] takes NO lock at all;
/// the macro does, and every case in this file goes through the macro.
macro_rules! enrol_steps {
    ($fixture:expr, $password:expr, $vaulter:expr) => {{
        let fixture: &Fixture = $fixture;
        let vaulter: Arc<RecordingVaulter> = $vaulter;
        let _key_guard = key_slot_guard();
        let _vaulter_guard = slot_guard();
        // A FRESH STORE, so the body starts from "this process holds no key" whatever an
        // earlier test left behind.
        set_vault_key(Arc::new(VaultKeyStore::new()));
        enrol_through(&fixture.credential_dir, $password, vaulter)
    }};
}

/// [`enrol_steps!`], for the cases that read the KEY SLOT after the enrolment.
///
/// ⚠ **THE READ GOES INSIDE THE WINDOW, and the reason is the race above: a read taken
/// after the door returned is a read taken outside the window, and no amount of clearing
/// fixes that.** So the door takes a callback and the read goes inside it.
macro_rules! enrol_key_slot {
    ($fixture:expr, $password:expr, $vaulter:expr) => {{
        let fixture: &Fixture = $fixture;
        let vaulter: Arc<RecordingVaulter> = $vaulter;
        let _key_guard = key_slot_guard();
        let _vaulter_guard = slot_guard();
        set_vault_key(Arc::new(VaultKeyStore::new()));
        // ⚠ THE KEY IS READ INSIDE THIS BLOCK, on the reason the macro exists: a read taken
        // after the door returned is a read taken outside the window. The block answers a
        // TUPLE, so a case that needs the outcome AND the key gets both from one window —
        // which is what `the_wrap_seals_the_random_key_at_the_rows_own_salt_and_count`
        // needs, and what a `Option`-returning door could not express.
        //
        // ⚠ **AND THE PARENT'S RE-EXPORT IS READ INSIDE THE SAME WINDOW**, as the tuple's
        // third element, and the reason is the same race a second time: `take_key_from_parent`
        // is the PARENT module's door onto the SAME process-global store, so a case that
        // called it after the macro returned compared against a key a SIBLING test could
        // have installed in between — the comparison would then prove nothing about THIS
        // enrolment. Both reads must come from one window to mean "the store holds one
        // key and both doors see it".
        let outcome = enrol_through(&fixture.credential_dir, $password, vaulter);
        let held = take_vault_key(OWNER);
        let held_in_parent = take_key_from_parent(OWNER);
        (outcome, held, held_in_parent)
    }};
}

thread_local! {
    /// The vaulter the enclosing [`enrol_through`] installed, so the door's callback
    /// can read it back out of the slot. A `thread_local` because the door's callback
    /// is synchronous, so no other test's callback can observe it.
    static CURRENT: std::cell::RefCell<Option<Arc<dyn Vaulter>>> =
        const { std::cell::RefCell::new(None) };
}

/// Install `vaulter` through the production door, holding the slot's lock for the
/// whole callback, and hand the caller the fake back so a test can read what it
/// recorded.
fn enrol_through(
    credential_dir: &std::path::Path,
    password: &str,
    vaulter: Arc<RecordingVaulter>,
) -> Result<LeverEnrolOutcome, LeverEnrolError> {
    // ⚠ NO LOCK IN HERE, and the reason is on [`enrol_steps`]: the window is taken by the
    // macro, and a second door taking the same mutex would deadlock rather than race. What
    // IS still done here is the `CURRENT` hand-off, so the callback reads the fake out of
    // the slot rather than holding a second reference to it.
    let fake: Arc<dyn Vaulter> = vaulter.clone();
    CURRENT.with(|slot| *slot.borrow_mut() = Some(fake));
    let outcome = with_vaulter(vaulter, || {
        enrol_with_vaulter(credential_dir, password, installed_from_slot())
    });
    CURRENT.with(|slot| *slot.borrow_mut() = None);
    outcome
}

/// Read the slot back INSIDE the door's callback — what the door put there, and not a
/// second reference to the test's own fake, so a test that read this is proving the
/// door installed rather than proving it did not.
fn installed_from_slot() -> Option<Arc<dyn Vaulter>> {
    CURRENT.with(|slot| slot.borrow().clone())
}

// ── the tests ────────────────────────────────────────────────────────────────

/// ⚠ **THE CLAIM ADR 0149 PLACES ON THE CALLER, and the one this file exists for.**
///
/// A fresh `WK` is generated, sealed, and the SEALED bytes come back out under the
/// same password — proving the key that reached the session store is the key the row
/// carries, and not a second one. The store is read through [`take_vault_key`], the
/// function Task 5 calls, so the seam is proven through its own consumer's door rather
/// than through the store's internals.
#[test]
fn the_key_the_command_seals_is_the_key_the_session_store_holds() {
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let vaulter = RecordingVaulter::new(populated_vault_miss());

    // The key is read through the PARENT's re-export as well as the declaring module's,
    // because `lib.rs` and Task 5 both name the re-exported path. ⚠ **BOTH READS COME
    // OUT OF ONE WINDOW** — the macro's third element is the parent's read, taken
    // INSIDE the guard, and the comparison below runs afterwards on the two values: a
    // `take_key_from_parent` call HERE would run after the guard dropped, against a
    // key a sibling test could have installed in between.
    let (outcome, held_in_window, held_in_parent) =
        enrol_key_slot!(&fixture, PASSWORD, vaulter.clone());
    let outcome = outcome.expect("the enrolment works");

    assert!(outcome.enrolled, "a wrap was stored");
    assert_eq!(
        outcome.owner_hint, OWNER,
        "sealed under the credential's owner"
    );
    assert!(
        outcome.key_held_in_session,
        "the outcome says the key is held — and the next line proves it"
    );

    // THE KEY IS IN THE SESSION STORE, under the owner. ⚠ **READ INSIDE THE WINDOW** —
    // [`enrol_key_slot`] hands it back rather than leaving the case to read it after the
    // door returned, on the race the macro's doc records.
    let held = held_in_window.expect("the key reached the session store");
    assert_eq!(
        held_in_parent,
        Some(held),
        "and the parent's re-export is the same key"
    );

    // ⚠ AND THE SEALED BLOB OPENS TO EXACTLY THOSE BYTES — which is the proof that the
    // store holds the key the ROW carries rather than a second one. A one-bit change to
    // the password is `Err`, so this round trip is not vacuous.
    let written = vaulter.written().expect("the PUT ran");
    let wrapped = base64::engine::general_purpose::STANDARD
        .decode(&written.wrapped_key)
        .expect("standard base64, padded");
    let opened = seal::vault_unwrap(OWNER, SALT, ITERATIONS, PASSWORD, &written.wrapped_key)
        .expect("the row opens under its own password");
    assert_eq!(opened, held, "the row and the store hold the SAME key");
    assert_eq!(
        wrapped.len(),
        12 + VAULT_KEY_SIZE + 16,
        "the framing is 12 ‖ 32 ‖ 16"
    );

    // And the negative half, so the round trip above is not a fixture that always
    // matches: one flipped bit of the password does not open it.
    let wrong = format!("{}X", &PASSWORD[..PASSWORD.len() - 1]);
    assert_ne!(wrong, PASSWORD, "the two passwords really differ");
    assert!(
        seal::vault_unwrap(OWNER, SALT, ITERATIONS, &wrong, &written.wrapped_key).is_err(),
        "a one-character change does not open the wrap"
    );
}

/// A first enrolment must accept Lever's empty vault-miss response. The server has
/// no row to read yet, so there is no salt or iteration count to recover; the client
/// initializes those inputs instead of treating the zero-valued response as an
/// unsupported existing vault.
#[test]
fn first_enrolment_accepts_the_empty_vault_miss_response() {
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let vaulter = RecordingVaulter::new(VaultRead {
        kdf_params: String::new(),
        kdf_version: 0,
        kdf_salt: String::new(),
        has_vault_key: false,
    });

    let (outcome, held_in_window, _) = enrol_key_slot!(&fixture, PASSWORD, vaulter.clone());
    let outcome = outcome.expect("a first enrolment initializes the empty vault row");
    assert!(outcome.enrolled);
    assert!(held_in_window.is_some());

    let written = vaulter.written().expect("the first wrap was written");
    assert_eq!(written.kdf_version, None, "the server defaults this to v1");
    let salt = base64::engine::general_purpose::STANDARD
        .decode(&written.kdf_salt)
        .expect("the new salt is standard base64");
    assert_eq!(salt.len(), crypto::SALT_SIZE);
    let iterations =
        seal::iterations_of(&written.kdf_params).expect("the new row records its PBKDF2 count");
    assert_eq!(iterations, crypto::DEFAULT_ITERATIONS);
    let opened = seal::vault_unwrap(OWNER, &salt, iterations, PASSWORD, &written.wrapped_key)
        .expect("the newly initialized wrap opens with the same password");
    assert_eq!(
        opened,
        held_in_window.expect("the key is held in the session")
    );
}

/// A false row that merely resembles a miss is not the empty response. With a populated
/// salt or parameter row, strict parsing still applies and enrolment refuses instead of
/// silently replacing derivation inputs.
#[test]
fn a_partially_populated_false_row_is_not_treated_as_an_empty_miss() {
    const MALFORMED_OWNER: &str = "usr_malformed_false_vault_row";
    let fixture = Fixture::new();
    fixture.pair(MALFORMED_OWNER);
    let vaulter = RecordingVaulter::new(VaultRead {
        kdf_params: kdf_params(),
        kdf_version: SUPPORTED_KDF_VERSION,
        kdf_salt: String::new(),
        has_vault_key: false,
    });

    let _key_guard = key_slot_guard();
    let _vaulter_guard = slot_guard();
    set_vault_key(Arc::new(VaultKeyStore::new()));
    let outcome = enrol_through(&fixture.credential_dir, PASSWORD, vaulter.clone());
    let error = outcome.expect_err("a malformed false row is refused");

    assert!(
        matches!(&error, LeverEnrolError::Seal(_)),
        "the strict row parser reports the malformed derivation inputs: {error:?}"
    );
    assert!(vaulter.written().is_none());
    assert!(take_vault_key(MALFORMED_OWNER).is_none());
}

/// THE PASSWORD NEVER PERSISTS. Three claims, in one test, because they are one
/// promise: no file in the fixture's tree carries it, no error sentence carries it, and
/// the outcome has no field for it.
///
/// ⚠ THE FILE CLAIM IS A FILE LIST AND NOT A BYTE SCAN, and the reason is stated rather
/// than hidden: a scan would have to hold the password to compare against, and holding
/// it is the thing under test. What the list proves is that the enrolment wrote EXACTLY
/// ONE file — the credential `lever_pair` had already written — and no second document
/// beside it, which is where a persisted password would land.
#[test]
fn no_password_key_or_blob_is_written_to_disk() {
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let before = fixture.files();
    let vaulter = RecordingVaulter::new(vault_miss());

    enrol_steps!(&fixture, PASSWORD, vaulter.clone()).expect("the enrolment works");

    let after = fixture.files();
    assert_eq!(
        after, before,
        "the enrolment wrote NO file at all — the key went to memory, not to disk"
    );
    assert!(
        after.iter().any(|path| path.ends_with("lever-device.json")),
        "and the only file in the tree is still the credential: {after:?}"
    );

    // ⚠ THE OUTCOME HAS NO FIELD THAT COULD CARRY A SECRET. `LeverEnrolOutcome` is
    // `Serialize`, so its JSON is the whole claim a reviewer can check: four keys, and
    // none of them a key, a blob or a password.
    let outcome = LeverEnrolOutcome {
        enrolled: true,
        owner_hint: OWNER.to_string(),
        key_held_in_session: true,
    };
    let wire = serde_json::to_value(&outcome).expect("the outcome serializes");
    let mut keys: Vec<&str> = wire
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        vec!["enrolled", "keyHeldInSession", "ownerHint"],
        "three keys and none of them a secret"
    );
    assert!(
        !serde_json::to_string(&wire)
            .expect("a string")
            .contains(PASSWORD),
        "and the JSON carries no password"
    );
}

/// THE WRAP IS SEALED THE WAY ADR 0149 SPECIFIES IT: the row's OWN salt and count
/// travel, `kdf_version` is OMITTED rather than sent as a zero, and — the claim the
/// whole decision rests on — **the plaintext is the random `WK` and NOT the derived
/// key.**
///
/// The last one is proved by REBUILDING the ciphertext slot from the blob's own nonce
/// under the derived key and comparing: AES-GCM is deterministic given
/// (key, nonce, AAD, plaintext), so a blob whose ciphertext slot equals
/// `seal(derived, nonce, aad, WK)`'s is a blob that sealed `WK`. Sealing the derived
/// key instead would produce a DIFFERENT ciphertext slot, and this assertion is the
/// one that tells the two shapes apart — the round trip cannot, because AES-GCM
/// authenticates the AAD and the key and never asks what the plaintext was.
#[test]
fn the_wrap_seals_the_random_key_at_the_rows_own_salt_and_count() {
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let vaulter = RecordingVaulter::new(populated_vault_miss());

    let (outcome, held_in_window, _held_in_parent) =
        enrol_key_slot!(&fixture, PASSWORD, vaulter.clone());
    outcome.expect("the enrolment works");
    // ⚠ THE KEY COMES OUT OF THE WINDOW, not out of a read taken afterwards — which is the
    // race this macro exists to close, and it reddened THIS case first: the ciphertext-slot
    // assertion compared this enrolment's blob against a sibling test's key.
    let held = held_in_window.expect("the key is in the store");

    let written = vaulter.written().expect("the PUT ran");
    assert_eq!(
        written.kdf_salt,
        base64::engine::general_purpose::STANDARD.encode(SALT),
        "the row's OWN salt travels beside the wrap"
    );
    assert_eq!(
        written.kdf_params,
        kdf_params(),
        "and the row's OWN count, not `crypto::DEFAULT_ITERATIONS`"
    );
    assert_ne!(
        written.kdf_params,
        serde_json::json!({ "iterations": crypto::DEFAULT_ITERATIONS }).to_string(),
        "so a caller that defaulted the count is caught here"
    );
    assert_eq!(
        written.kdf_version, None,
        "`kdf_version` is OMITTED — a serde `null` decodes into lever's `*int16` as an \
         EXPLICIT ZERO and lever answers 400 for one"
    );
    assert!(
        !written.wrapped_key.is_empty(),
        "and the wrap itself is non-empty, which is all lever validates"
    );

    // THE PLAINTEXT SLOT IS `WK`. Rebuild it from the blob's own nonce.
    let blob = base64::engine::general_purpose::STANDARD
        .decode(&written.wrapped_key)
        .expect("standard base64");
    let (nonce_bytes, tail) = blob.split_at(crypto::NONCE_SIZE);
    let nonce: &[u8; crypto::NONCE_SIZE] = nonce_bytes.try_into().expect("NONCE_SIZE bytes");
    let (ciphertext, tag) = tail.split_at(tail.len() - crypto::TAG_SIZE);

    let derived = crypto::derive_vault_key(PASSWORD, SALT, ITERATIONS).expect("the KDF runs");
    let mut derived_key = [0u8; VAULT_KEY_SIZE];
    derived_key.copy_from_slice(&derived);
    let aad = crypto::build_vault_aad(OWNER);

    let rebuilt = crypto::seal(&derived_key, nonce, &aad, &held).expect("the seal runs");
    let (rebuilt_nonce, rebuilt_tail) = rebuilt.split_at(crypto::NONCE_SIZE);
    let (rebuilt_cipher, rebuilt_tag) =
        rebuilt_tail.split_at(rebuilt_tail.len() - crypto::TAG_SIZE);
    assert_eq!(rebuilt_nonce, nonce_bytes, "the same nonce");
    assert_eq!(rebuilt_cipher, ciphertext, "the SAME ciphertext slot");
    assert_eq!(rebuilt_tag, tag, "under the SAME tag");
    assert_eq!(
        ciphertext.len(),
        VAULT_KEY_SIZE,
        "the plaintext is 32 bytes — `WK`, which is what `SyncEngine` seals records under"
    );

    // ⚠ AND THE DERIVED KEY IS NOT WHAT WAS SEALED. Sealing it would produce a
    // ciphertext slot of the same LENGTH (both are 32 bytes), so the length check above
    // cannot tell the two shapes apart and this one can: a seal under the derived key
    // of the DERIVED key is a different blob, and the row is not that blob.
    let derived_of_derived = crypto::seal(&derived_key, nonce, &aad, &derived_key).expect("a seal");
    let (_, derived_tail) = derived_of_derived.split_at(crypto::NONCE_SIZE);
    let (derived_cipher, _) = derived_tail.split_at(derived_tail.len() - crypto::TAG_SIZE);
    assert_ne!(
        derived_cipher, ciphertext,
        "the sealed plaintext is the RANDOM key, not the derived one — ADR 0149's whole \
         decision, and the reason `wrapped_key` is not a second offline password oracle"
    );
}

/// A re-enrol over an EXISTING wrap is REFUSED, and the stored wrap is untouched.
///
/// ⚠ **THIS TEST IS THE FIX FOR A DATA-LOSS DEFECT.** `seal_and_store_wrap` used to
/// mint a fresh vault key unconditionally and PUT it over the old wrap, so a second
/// enrolment at a new password replaced the key every existing record was sealed
/// under. Lever never returns `wrapped_key` (ADR 0149's first limit), so nothing
/// could recover the old key, and lever has no delete verb and no GC — the records
/// stayed on the server unreadable by anyone. The refusal is the fix; the assertion
/// that the wire carried NO Put is what makes it non-vacuous.
#[test]
fn a_re_enrol_over_an_existing_wrap_is_refused_and_the_wrap_is_untouched() {
    let fixture = Fixture::new();
    // ⚠ A DISTINCT OWNER, and it is the fix for a measured flake rather than tidiness:
    // `VAULT_KEYS` is a process-global `OnceLock`, so `set_vault_key` only sets it ONCE
    // and a key a SIBLING test put under `OWNER` is still there when this test reads.
    // Asserting "no key is held under OWNER" would then redden on another test's key —
    // and it did, in the full run but not in isolation. A unique owner cannot be another
    // test's, so the assertion below is about THIS call.
    const ONLY_OWNER: &str = "usr_re_enrol_refusal_owner";
    fixture.pair(ONLY_OWNER);
    // The fake answers a row that ALREADY has a wrap, which is the state a second
    // enrolment — or a first one against an account enrolled on another device —
    // meets.
    let vaulter = RecordingVaulter::new(vault_hit());

    let _key_guard = key_slot_guard();
    let _vaulter_guard = slot_guard();
    let outcome = enrol_through(&fixture.credential_dir, PASSWORD, vaulter.clone());
    let error = outcome.expect_err("an existing wrap is refused, not replaced");

    assert_eq!(
        error.kind(),
        "lever_already_enrolled",
        "its own kind, so the panel can tell a user why the form is refusing"
    );
    assert!(
        take_vault_key(ONLY_OWNER).is_none(),
        "no key was sealed or stored for this owner — the refusal fires before \
         `new_vault_key` and before the store write"
    );
    assert!(
        vaulter.written().is_none(),
        "NOTHING was PUT: a replacement blob would have orphaned every record sealed \
         under the old key, and lever has no route that could ever hand it back"
    );
}

/// ⚠ **THE TWO ROUTES RUN AGAINST ONE CREDENTIAL, AND A RE-PAIR MID-FLIGHT IS A
/// REFUSAL.**
///
/// THE DEFECT THIS PINS: the body used to re-read the credential from disk PER ROUTE —
/// the body's step (2) read for the seal's AAD, and the vaulter re-read for the client.
/// A `lever_pair` that swapped the credential between the GET and the PUT would have the
/// wrap SEALED under the OLD owner's AAD and SENT with the NEW device's token — a wrap
/// no device could ever open, committed permanently (lever has no delete verb and no
/// GC). The body now reads the credential ONCE and hands the SAME one to both routes;
/// the fake below records what each route was handed and the assertions are that the
/// two are equal and equal to the disk.
///
/// ⚠ **THE SENTINEL OWNER IS DELIBERATELY NOT A FIXTURE OWNER.** A credential swapped in
/// under a sibling's owner would still seal a wrap under the body's ORIGINAL owner hint
/// — which is exactly the wrong-account wrap — so the swap is detected by the recorded
/// credentials, and the sentinel's owner differs from every fixture owner so a leak of
/// it into the outcome's `ownerHint` could never masquerade as a correct answer.
#[test]
fn a_credential_swapped_mid_enrolment_is_refused_and_the_write_never_runs() {
    const SWAPPED_OWNER: &str = "usr_credential_swap_sentinel";
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let credential_path = store::credential_path_in(&fixture.credential_dir);

    // THE FIRST CLAIM, over a fake that records: both routes see the ONE credential the
    // body read, and it is the credential on disk. ⚠ **THE WINDOW IS AN INNER SCOPE** —
    // `key_slot_guard` and `slot_guard` are NOT re-entrant, so the second window below
    // must not be taken while the first is still held (a deadlock this test measured).
    let vaulter = RecordingVaulter::new(vault_miss());
    let (read_seen, write_seen, on_disk) = {
        let _key_guard = key_slot_guard();
        let _vaulter_guard = slot_guard();
        set_vault_key(Arc::new(VaultKeyStore::new()));
        let outcome = enrol_through(&fixture.credential_dir, PASSWORD, vaulter.clone());
        outcome.expect("the enrolment works with one stable credential");
        (
            vaulter.read_credential().expect("the read ran"),
            vaulter.write_credential().expect("the write ran"),
            store::load(&credential_path).expect("the credential reads"),
        )
    };
    assert_eq!(
        read_seen, write_seen,
        "both routes ran against the SAME credential, read once"
    );
    assert_eq!(
        write_seen, on_disk,
        "and that credential is the one on disk"
    );
    assert_ne!(
        read_seen.owner_hint, SWAPPED_OWNER,
        "the sentinel owner never reached the seal"
    );

    // THE SECOND CLAIM, WITH THE SWAP: the credential on disk is replaced INSIDE the
    // fake's read — i.e. after the body's step-(2) read and before the body's
    // pre-write re-read — which is the window a `lever_pair` landing mid-flight opens.
    // The production `HttpVaulter` re-read per route and would have compared nothing;
    // the body re-reads the credential before the write and REFUSES, so no wrap is PUT
    // under a mixture of two accounts.
    let swapped = store::LeverCredential {
        base_url: "https://lever.example".to_string(),
        token: "lever_dev_swapped-device-token-not-a-real-credential-00".to_string(),
        owner_hint: SWAPPED_OWNER.to_string(),
        paired_at: 0,
    };
    let vaulter = RecordingVaulter::new(vault_miss());
    vaulter.swap_credential_on_read(swapped);
    let _key_guard = key_slot_guard();
    let _vaulter_guard = slot_guard();
    set_vault_key(Arc::new(VaultKeyStore::new()));
    let outcome = enrol_through(&fixture.credential_dir, PASSWORD, vaulter.clone());
    let error = outcome.expect_err("a re-pair mid-flight is refused, not proceeded past");
    assert_eq!(
        error.kind(),
        "lever_not_paired",
        "the refusal names the pairing fault: {error}"
    );
    assert!(
        vaulter.written().is_none(),
        "NOTHING was PUT — the wrap under the OLD owner's AAD must never be sent with \
         the NEW device's token"
    );
    assert!(
        vaulter.read_ran(),
        "the read DID run — the refusal is between the routes, not before them"
    );
}

/// A FIRST enrolment still works — the refusal above must not have swallowed the
/// ordinary path. Paired with the test above, the pair pins that the branch is on
/// the ROW'S state (`has_vault_key`) and not on "an enrolment happened".
#[test]
fn a_first_enrolment_against_a_miss_still_seals_and_stores() {
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let vaulter = RecordingVaulter::new(populated_vault_miss());

    let (outcome, held, _held_in_parent) = enrol_key_slot!(&fixture, PASSWORD, vaulter.clone());
    let outcome = outcome.expect("a first enrolment works");
    assert!(outcome.enrolled);
    let key = held.expect("and the key is held for the session");
    assert_eq!(
        seal::vault_unwrap(
            OWNER,
            SALT,
            ITERATIONS,
            PASSWORD,
            &vaulter.written().expect("a PUT ran").wrapped_key
        )
        .expect("the wrap opens"),
        key,
        "the row and the store agree"
    );
}

/// ⚠ **A WRITE WHOSE OUTCOME IS UNKNOWN RETAINS THE FRESHLY MINTED KEY, and a
/// transport error is the case that proves it.**
///
/// THE DEFECT THIS PINS: the body used to discard the key on ANY `write_vault` error,
/// including a transport error AFTER the server committed — and the retry then met
/// `has_vault_key: true` and answered `lever_already_enrolled`, which cannot tell
/// "someone else's wrap" from "my own PUT that landed", blocking first-time setup
/// until the process restarted. The fix: an UNKNOWN outcome (a transport failure, or
/// any failure that is not a definitive refusal) retains the pending key under its
/// owner and answers `lever_enrol_write_unknown`, so the UI can offer "finish
/// enrolment" — a retry reads the row back, sees the wrap THIS enrolment stored, and
/// hands the retained key over.
///
/// ⚠ **THE FULL FIX NEEDS THE LEVER SERVER AND IS NOT DONE HERE**: a truly
/// idempotent create / a reconcile-against-the-exact-wrap needs a server capability
/// (the row would have to identify WHICH wrap it holds) this client cannot get alone.
/// What lands here is the client half — retain + a distinct kind — and the commit
/// message says so.
///
/// ⚠ THE OWNER IS UNIQUE TO THIS TEST, on the same measured-flake ground
/// `an_existing_wrap_is_a_refusal`'s gives: `VAULT_KEYS` is a process-global
/// `OnceLock` and a key a sibling left under `OWNER` would make a "the key is held"
/// assertion vacuous.
#[test]
fn a_write_with_an_unknown_outcome_retains_the_pending_key() {
    const PENDING_OWNER: &str = "usr_write_unknown_outcome_owner";
    let fixture = Fixture::new();
    fixture.pair(PENDING_OWNER);
    // THE TRANSPORT ERROR: the request left and no answer came back, which is exactly
    // the state in which the server may have COMMITTED the wrap.
    let vaulter = RecordingVaulter::failing_write(
        populated_vault_miss(),
        LeverEnrolError::Unreachable("lever could not be reached".into()),
    );

    let _key_guard = key_slot_guard();
    let _vaulter_guard = slot_guard();
    set_vault_key(Arc::new(VaultKeyStore::new()));
    let outcome = enrol_through(&fixture.credential_dir, PASSWORD, vaulter.clone());
    let error = outcome.expect_err("an unknown outcome is not a success");
    assert_eq!(error.kind(), "lever_enrol_write_unknown");
    assert_eq!(
        error.to_string(),
        "lever_enrol: the write's outcome is unknown (the server may have committed the wrap): lever could not be reached; the fresh vault key is retained for this session — retry to finish enrolment"
    );
    assert!(
        vaulter.written().is_some(),
        "the PUT was ATTEMPTED — the failure is after the body was handed over"
    );

    // ⚠ THE KEY SURVIVES, under the owner it was sealed for — read INSIDE the window,
    // on the race `enrol_key_slot`'s doc records.
    let held = take_vault_key(PENDING_OWNER);
    assert!(
        held.is_some(),
        "the pending key is RETAINED — discarding it on an unknown outcome is what made \
         the retry answer `already enrolled` with a key nobody can produce"
    );
    let held = held.expect("the retained key reads back");

    // THE RETRY SEMANTICS, over the blob the FIRST PUT carried: the retained key must
    // OPEN the wrap that was (possibly) committed — that is the client-half
    // reconcile-against-the-exact-wrap, and the proof a retry that opens the landed
    // row's wrap with the retained key is proving identity, not guessing. (A re-SEAL
    // would differ: the GCM nonce is born per wrap, so two wraps of one key are two
    // different blobs — the identity test is the OPEN, not a byte comparison.)
    // ⚠ THE FULL FIX (an idempotent create / a server-side reconcile) needs a lever
    // capability this client cannot get alone and is NOT done here.
    let written = vaulter.written().expect("the first PUT ran");
    assert_eq!(
        seal::vault_unwrap(
            PENDING_OWNER,
            SALT,
            ITERATIONS,
            PASSWORD,
            &written.wrapped_key
        )
        .expect("the landed wrap opens under the retained key"),
        held,
        "the retained key opens the EXACT blob the first PUT carried — so a retry \
         that opens the landed row's wrap with it is proving identity, not guessing"
    );
}

/// EVERY REFUSAL HAS ITS OWN KIND, and no variant's sentence can carry a secret.
///
/// The two the panel branches on hardest are pinned as DISTINCT STRINGS: a password
/// that is too short and a device with no owner have different fixes, and collapsing
/// them was a review finding on the notifier.
#[test]
fn every_enrol_refusal_has_its_own_kind_and_no_sentence_carries_a_secret() {
    let cases: Vec<(LeverEnrolError, &str)> = vec![
        (LeverEnrolError::ShortPassword, "lever_bad_password"),
        (LeverEnrolError::NotPaired, "lever_not_paired"),
        (LeverEnrolError::Ownerless, "lever_ownerless"),
        (
            LeverEnrolError::Crypto(crypto::VaultError::Unopenable),
            "lever_enrol_crypto",
        ),
        (
            LeverEnrolError::Crypto(crypto::VaultError::ShortPassword),
            "lever_enrol_crypto",
        ),
        (
            LeverEnrolError::Seal(seal::SealError::UnknownSchemaVersion(u8::MAX)),
            "lever_enrol_seal",
        ),
        (
            LeverEnrolError::Unauthenticated,
            "lever_enrol_unauthenticated",
        ),
        (LeverEnrolError::Forbidden, "lever_enrol_forbidden"),
        (
            LeverEnrolError::Unreachable("lever answered 502".to_string()),
            "lever_unreachable",
        ),
        (
            LeverEnrolError::WriteUnknownOutcome("the connection dropped".to_string()),
            "lever_enrol_write_unknown",
        ),
    ];
    let mut kinds: Vec<&str> = Vec::new();
    for (error, expected) in &cases {
        assert_eq!(error.kind(), *expected, "frozen spelling for {error:?}");
        kinds.push(error.kind());
        // ⚠ THE SENTENCE CARRIES NO SECRET. The three values a leak would carry are
        // checked: the fixture's password, a fresh vault key rendered the two ways it
        // could be rendered (hex, the way a `Debug` derive would print it, and standard
        // base64, the way the blob carries it). A variant that grew a payload would show
        // up here rather than in a supporter's log.
        let sentence = error.to_string();
        assert!(
            !sentence.is_empty(),
            "a sentence the user can read for {error:?}"
        );
        assert!(!sentence.contains(PASSWORD), "no password in {sentence:?}");
        let key = fixture_key();
        assert!(
            !sentence.contains(&hex_of(&key)),
            "no vault key in hex in {sentence:?}"
        );
        assert!(
            !sentence.contains(&b64_of(&key)),
            "no vault key in base64 in {sentence:?}"
        );
    }
    // ⚠ THE COUNT IS A MEASURE AND NOT AN ARITHMETIC CLAIM, and the reason it is spelled
    // out is that the two obvious ones are both wrong: TEN cases carry NINE distinct
    // kinds, because the crypto arm is listed twice (two `VaultError` variants, one wire
    // kind) while the other nine each have one. So the enum has NINE variants, the
    // family answers NINE kinds, and `lever_unreachable` is the one kind SHARED with
    // the pairing family — which is the panel's advice being the same, not a collapse.
    // ⚠ `lever_enrol_write_unknown` IS THE TENTH CASE'S OWN KIND and NOT shared: an
    // unknown write outcome and an unreachable request are DIFFERENT facts (the server
    // may have committed), and the panel's advice differs with them.
    let mut distinct = kinds.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        9,
        "ten cases, nine distinct kinds — the crypto arm is one kind: {distinct:?}"
    );
    assert_eq!(
        kinds.len(),
        10,
        "the case list itself has ten entries, or this count proves nothing"
    );
    assert_ne!(
        LeverEnrolError::ShortPassword.kind(),
        LeverEnrolError::NotPaired.kind(),
        "a short password and an unpaired device are different advice"
    );
    assert_ne!(
        LeverEnrolError::NotPaired.kind(),
        LeverEnrolError::Ownerless.kind().to_string(),
        "and an unpaired device and an ownerless one differ only in the sentence"
    );
}

/// The ADR 0063 envelope, per variant: `{"kind", "message"}`, `message` equal to
/// `Display`, and NO key beyond those two. The pin that replaces the family gate in
/// `src-tauri/tests/error_wire_gate.rs`, which cannot see this family.
#[test]
fn the_enrol_error_envelope_is_kind_and_message_and_nothing_beside() {
    let errors = [
        LeverEnrolError::ShortPassword,
        LeverEnrolError::NotPaired,
        LeverEnrolError::Ownerless,
        LeverEnrolError::Unauthenticated,
        LeverEnrolError::Forbidden,
        LeverEnrolError::Crypto(crypto::VaultError::EmptySalt),
        LeverEnrolError::Seal(seal::SealError::UnknownSchemaVersion(7)),
        LeverEnrolError::Unreachable("lever answered 503".to_string()),
    ];
    for error in errors {
        // ⚠ THE THREE READINGS ARE TAKEN BEFORE THE MOVE, because this family is not
        // `Clone` (its two payloads are not — see the enum's doc) and `InvokeError::from`
        // takes it by value. Reading them first is what keeps the assertions about the
        // value that was converted rather than about a reconstruction of it.
        let kind = error.kind();
        let sentence = error.to_string();
        let wire = tauri::ipc::InvokeError::from(error).0;
        assert!(wire.is_object(), "it reaches the wire as an object");
        assert_eq!(wire["kind"].as_str(), Some(kind));
        assert_eq!(
            wire["message"].as_str(),
            Some(sentence.as_str()),
            "`message` is the Display sentence"
        );
        let mut keys: Vec<&str> = wire
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            vec!["kind", "message"],
            "the envelope is exactly kind + message for {kind}"
        );
    }
}

/// THE PASSWORD FLOOR, in RUNES and not in bytes — refused BEFORE any request is
/// spent, which is the claim that makes it cheap.
#[test]
fn a_short_password_is_refused_before_any_request_is_spent() {
    let fixture = Fixture::new();
    fixture.pair(OWNER);
    let vaulter = RecordingVaulter::new(vault_miss());

    for short in ["", "a", "1234567", "correct"] {
        let error = enrol_steps!(&fixture, short, vaulter.clone())
            .expect_err("a short password is refused");
        assert_eq!(error.kind(), "lever_bad_password", "for {short:?}");
        assert!(
            !vaulter.read_ran(),
            "and the read was never spent for {short:?} — the floor is checked first"
        );
    }

    // EIGHT RUNES IS THE FLOOR, counted in runes: eight ASCII characters pass, and
    // eight THREE-BYTE runes pass too even though that is 24 bytes — a byte count would
    // have refused it and the KDF would have accepted it.
    let eight_ascii = "a".repeat(crypto::MIN_PASSWORD_RUNES);
    let eight_wide = "é".repeat(crypto::MIN_PASSWORD_RUNES);
    assert!(
        eight_wide.len() > crypto::MIN_PASSWORD_RUNES,
        "the wide password is longer in bytes than in runes, which is the point"
    );
    for password in [eight_ascii, eight_wide] {
        let fresh = Fixture::new();
        fresh.pair(OWNER);
        let vaulter = RecordingVaulter::new(vault_miss());
        enrol_steps!(&fresh, &password, vaulter).expect("the floor is inclusive");
    }
}

/// AN UNPAIRED INSTALL AND AN OWNERLESS ONE ARE BOTH REFUSED, and neither spends a
/// request. The ownerless refusal is the half `lever_pair` also makes: the AAD's user
/// half is the owner, so an empty one seals a wrap no device could open, and
/// `kdf_salt` is never rotated so it could not be re-written either.
#[test]
fn an_unpaired_install_and_an_ownerless_credential_are_both_refused() {
    // UNPAIRED: no credential on disk at all.
    let unpaired = Fixture::new();
    let vaulter = RecordingVaulter::new(vault_miss());
    let error =
        enrol_steps!(&unpaired, PASSWORD, vaulter.clone()).expect_err("unpaired is refused");
    assert_eq!(error.kind(), "lever_not_paired");
    assert!(
        !vaulter.read_ran(),
        "and no request was spent — the credential is read first"
    );

    // OWNERLESS: a credential whose `owner_hint` is the empty string, which is what a
    // `lever-device.json` written before lever `0c02770` carries.
    let ownerless = Fixture::new();
    ownerless.pair("");
    let vaulter = RecordingVaulter::new(vault_miss());
    let error =
        enrol_steps!(&ownerless, PASSWORD, vaulter.clone()).expect_err("ownerless is refused");
    assert_eq!(error.kind(), "lever_ownerless");
    assert!(
        !vaulter.read_ran(),
        "and no request was spent — the owner is checked before the row is read"
    );
    assert!(
        error.to_string().contains("no owner"),
        "the sentence says why: {error}"
    );
}

/// THE TWO REMOTE REFUSALS, and the empty-slot refusal — each a distinct kind, because
/// the panel's advice differs: 401 is "pair again", 403 is "this device has no user",
/// and an unregistered slot is a build that did not wire the seam.
#[test]
fn the_remote_refusals_and_the_empty_slot_keep_their_own_kinds() {
    let fixture = Fixture::new();
    fixture.pair(OWNER);

    let error = enrol_steps!(
        &fixture,
        PASSWORD,
        RecordingVaulter::failing_read(vault_miss(), LeverEnrolError::Unauthenticated)
    )
    .expect_err("401 is refused");
    assert_eq!(error.kind(), "lever_enrol_unauthenticated");

    let error = enrol_steps!(
        &fixture,
        PASSWORD,
        RecordingVaulter::failing_read(vault_miss(), LeverEnrolError::Forbidden)
    )
    .expect_err("403 is refused");
    assert_eq!(error.kind(), "lever_enrol_forbidden");
    assert_ne!(
        LeverEnrolError::Unauthenticated.kind(),
        LeverEnrolError::Forbidden.kind(),
        "the two have different recoveries"
    );

    // ⚠ THE EMPTY SLOT IS READ DIRECTLY rather than through [`enrol_through`], which
    // installs a fake by construction. `with_vaulter` takes a value and not an
    // `Option`, so "empty" is not representable through the door — the same shape
    // `pair.rs` records for the pairer slot, and the same answer.
    let _guard = slot_guard();
    let error = enrol_with_vaulter(&fixture.credential_dir, PASSWORD, None)
        .expect_err("an empty slot is refused");
    assert_eq!(error.kind(), "lever_not_paired");
    assert!(
        error.to_string().contains("not paired"),
        "the sentence names the pairing: {error}"
    );
}

/// THE PRODUCTION INSTALLER FILLS THE SLOT, and it is IDEMPOTENT — a second call does
/// not panic and does not leave the slot empty. `lib.rs`'s `setup()` calls it
/// unconditionally, so a re-entrant `setup()` on a mock runtime must not reddens.
#[test]
fn the_production_installer_fills_the_slot_and_a_second_install_does_not_panic() {
    let _guard = slot_guard();
    // Whatever was there before this test, put it back: leaving the PRODUCTION vaulter
    // installed would make every sibling that drives the slot drive a real client.
    let previous = installed_vaulter();
    install_vaulter();
    install_vaulter();
    assert!(
        installed_vaulter().is_some(),
        "the slot is filled, and twice over without panicking"
    );
    if let Some(previous) = previous {
        crate::commands::lever::enrol::set_vaulter(previous);
    }
}

/// [`vault_inputs_from`] reads the row's OWN two derivation inputs and refuses a KDF
/// generation this build does not know — the refusal `seal.rs`'s own doc places on
/// `VaultInputs::kdf_version` ("MUST refuse anything but `SUPPORTED_KDF_VERSION` before
/// spending a round"), and the reason this function exists beside
/// `seal::vault_inputs` rather than calling it.
#[test]
fn the_row_s_own_salt_and_count_are_read_and_an_unknown_kdf_version_is_refused() {
    let inputs = vault_inputs_from(&populated_vault_miss()).expect("a v1 row reads");
    assert_eq!(inputs.iterations, ITERATIONS, "the row's OWN count");
    assert_eq!(inputs.salt, SALT, "and the row's OWN salt");
    assert_eq!(inputs.kdf_version, SUPPORTED_KDF_VERSION);
    assert!(!inputs.has_wrapped_key, "a miss is `has_vault_key: false`");

    assert!(
        vault_inputs_from(&vault_hit())
            .expect("a hit reads too")
            .has_wrapped_key,
        "and a hit says so"
    );

    // ⚠ A GENERATION THIS BUILD DOES NOT KNOW IS REFUSED, and the figure carried is the
    // one the reader saw — `UnknownSchemaVersion` is the arm this enum already uses for
    // "the shape is not the shape it claims".
    for version in [0i16, 2, i16::MAX] {
        let row = VaultRead {
            kdf_version: version,
            ..populated_vault_miss()
        };
        let error = vault_inputs_from(&row).expect_err("an unknown version is refused");
        assert!(
            matches!(error, seal::SealError::UnknownSchemaVersion(v) if v == version as u8),
            "the version the reader saw is the one carried: {error:?}"
        );
    }

    // AND A `kdf_params` WITH NO USABLE COUNT IS REFUSED rather than defaulted to
    // `crypto::DEFAULT_ITERATIONS`, which `docs/api-v1.md:764-770` forbids.
    for params in ["{}", r#"{"iterations":0}"#, "not json"] {
        let row = VaultRead {
            kdf_params: params.to_string(),
            ..populated_vault_miss()
        };
        assert!(
            vault_inputs_from(&row).is_err(),
            "a `kdf_params` of {params:?} is refused rather than defaulted"
        );
    }
}

/// THE SESSION STORE'S OWN CONTRACT: keyed on the OWNER, several users at once, and a
/// `Debug` that cannot print a key.
///
/// ⚠ THE `Debug` ASSERTION IS THE LOAD-BEARING HALF. A `#[derive(Debug)]` on
/// `VaultKeyStore` would compile, pass every other assertion in this file, and print 32
/// raw key bytes into any log that rendered it — which is the leak ADR 0149's "no
/// logger in this tree may hold a password or a key" exists to prevent.
#[test]
fn the_store_is_keyed_on_the_owner_and_its_debug_cannot_print_a_key() {
    let store = VaultKeyStore::new();
    assert!(store.is_empty());

    let first = crypto::new_vault_key().expect("a key");
    let second = crypto::new_vault_key().expect("another key");
    store.put(OWNER, first);
    store.put("usr_other", second);

    assert_eq!(store.len(), 2, "two users, two keys");
    assert_eq!(store.get(OWNER), Some(first), "keyed on the owner");
    assert_eq!(store.get("usr_other"), Some(second));
    assert_eq!(store.get("usr_nobody"), None, "an unknown owner has no key");

    // A THIRD ENROLMENT FOR AN OWNER ALREADY HELD REPLACES rather than adds.
    let third = crypto::new_vault_key().expect("a third key");
    store.put(OWNER, third);
    assert_eq!(
        store.len(),
        2,
        "a re-enrol replaces, it does not accumulate"
    );
    assert_eq!(store.get(OWNER), Some(third));

    // ⚠ THE `Debug` IMPL IS HAND-WRITTEN AND PRINTS A COUNT, NOT BYTES.
    let rendered = format!("{store:?}");
    assert!(
        rendered.contains("users_holding_a_key"),
        "it says how many users hold a key: {rendered}"
    );
    assert!(
        !rendered.contains(&hex_of(&first)) && !rendered.contains(&hex_of(&second)),
        "and no key byte appears in it: {rendered}"
    );

    store.forget(OWNER);
    assert_eq!(
        store.get(OWNER),
        None,
        "and forgetting one leaves the other"
    );
    assert_eq!(store.len(), 1);
}

/// ⚠ **THE POISON RULE, on the one store whose dropped write is the finding this pin is
/// about: a POISONED LOCK IS A PANIC, never a silently-`Ok` write and never a
/// silently-`None` read.**
///
/// THE DISCRIMINATOR IS AGENTS.md's, and it is a fact about the data rather than a
/// preference: recover with `unwrap_or_else(|p| p.into_inner())` when the lock guards
/// INDEPENDENT PER-KEY rows, panic when it guards a SINGLE shared resource a panic may
/// have left unusable. The session registry recovers; `storage/db/` panics; this store is
/// on the panicking side for the reason its own header gives — it holds the ONLY
/// readable copy of the vault key for the process, keyed on the owner, and there is no
/// per-key independence to preserve: one panicked writer under owner `X` and the map's
/// contents for `X` are exactly the state a panic mid-`HashMap::insert` leaves behind.
///
/// THE TWO HALVES ARE ONE CLAIM, and `get`'s half is the quieter one: answering `None` on
/// a poisoned lock sends the caller down the "never enrolled" path — `commands/lever::sync`
/// reads it exactly that way and answers `NotEnrolled` — which is the same
/// silent-wrong-answer class as the `Ok` that dropped the write, and worse than it,
/// because a `None` here is indistinguishable from a restart.
///
/// EACH HALF'S `catch_unwind` IS ALSO THE PROOF THAT THE ARM RUNS: a `put` that ignored
/// the poison and a `get` that ignored it would both pass the `is_err()` half of their
/// assertion vacuously, so the `Err` is asserted before the sentence is read.
#[test]
fn a_poisoned_key_store_refuses_to_drop_a_key_or_answer_as_if_none_held_one() {
    // ── THE PREMISE, and reaching it is the expensive half of this pin. Two routes were
    // tried first and BOTH lie, measured rather than assumed:
    //
    //   * MOVING THE GUARD TO ANOTHER THREAD cannot work at all — a `MutexGuard` is not
    //     `Send`, which is the same fact this type's `put` doc gives for why the lock is
    //     taken on a `&self`.
    //   * A DOUBLE acquisition does not poison either: `Guard::drop` runs `Flag::done` with
    //     `panicking = false`, so it is a no-op. Measured.
    //
    // What DOES poison, and this was measured too: a `panic!` caught by `catch_unwind` on
    // the SAME thread, with the guard MOVED INTO the caught scope. `std` poisons when the
    // unwinding guard drops while `thread::panicking()` is true, and libtest's own hook does
    // not suppress it — a value that outlives the caught panic is NOT dropped by it, which is
    // the shape `agent/harness/store.rs` and `agent/session/naming.rs` use for the same
    // reason. A plain local guard would have left the lock clean.
    let store = VaultKeyStore::new();
    store.put(OWNER, fixture_key());
    {
        let taken = store.keys().lock().expect("a clean guard");
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _held = taken;
            panic!("an assertion fails while the key map is held");
        }));
        assert!(
            panicked.is_err(),
            "the caught scope really panicked while it held the guard"
        );
    }
    assert!(
        store.keys().is_poisoned(),
        "the premise: a real panic left the key map poisoned, which is the state the two arms \
         below read"
    );

    // ── THE WRITE. The old shape was `if let Ok(mut keys) = … { insert }`, so the
    // enrolment returned `Ok` with the key NOT stored — the store then held no readable
    // copy and the caller sealed records under no key at all.
    let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        store.put("usr_poison_probe", fixture_key());
    }));
    assert!(
        written.is_err(),
        "⚠ A POISONED LOCK IS A PANIC ON THE WRITE, and never an `Ok` that dropped the key: \
         the key map holds this process's only readable copy, so an enrolment that answered \
         success without storing it left the caller to seal under no key at all"
    );

    // ── THE READ. `None` is the "never enrolled" answer and it must not be reachable
    // from a lock state that says something else happened.
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| store.get(OWNER)));
    assert!(
        read.is_err(),
        "⚠ AND A POISONED LOCK IS A PANIC ON THE READ TOO, never a `None`: `None` answers \
         \"this process never held a key\", which is the restart path, and a poisoned map is \
         a DIFFERENT fact — one a caller that read it as a restart would retry forever"
    );

    // ── THE COUNT, spelled out rather than left to a reader to infer, because it is the
    // reason `len` and `Debug` stay poison-TOLERANT while `get` does not: `len` reads
    // `map(|keys| keys.len()).unwrap_or(0)`, which is `PoisonError::map`'s ERROR arm, so on
    // a poisoned lock it answers `0` and NOT the real count. A caller that read `len()` as a
    // count would be reading a sentinel; `get` answers a question about a KEY and has no
    // sentinel to fall back on, which is why it panics instead.
    assert_eq!(
        store.len(),
        0,
        "`len` reads the ERROR arm of `map`, so a poisoned map answers `0` and not the count \
         — stated here so a reader does not \"fix\" it into a panic on a diagnostic path"
    );
}

/// [`set_vault_key`] HANDS BACK THE STORE THAT WON, so a caller never holds a losing
/// `Arc` and reads a store nobody writes — the vacuous-green shape a test of the seam
/// must not be able to land in.
///
/// ⚠ **THE `OnceLock` MAKES THIS A ONE-SHOT FACT, and that is stated rather than
/// engineered around:** the first install in the process wins and every later one hands
/// back the same store, so this test compares the two RETURNS rather than trying to
/// observe a swap. What it proves is the property a caller depends on — the value
/// handed back is the live store — which is the property that keeps a future edit from
/// "fixing" the installer into returning the caller's own `Arc`.
#[test]
fn the_store_installer_hands_back_the_store_that_won() {
    let first = Arc::new(VaultKeyStore::new());
    let installed = set_vault_key(first.clone());
    let second = Arc::new(VaultKeyStore::new());
    let handed_back = set_vault_key(second.clone());

    assert_eq!(
        Arc::as_ptr(&installed),
        Arc::as_ptr(&handed_back),
        "both installs hand back the SAME store"
    );
    // ⚠ AND THE LIVE STORE IS REACHABLE THROUGH THE READER, which is the half that
    // matters: a caller that kept its own losing `Arc` would find `take_vault_key`
    // answering `None` for a key it had just written, silently.
    let winner = installed;
    // ⚠ THE KEY SLOT'S GUARD ONLY, and not the macro: this test's subject IS the installer,
    // and a window would install a store of its own and prove nothing about it.
    let _key_guard = key_slot_guard();
    winner.put(OWNER, fixture_key());
    assert!(
        take_vault_key(OWNER).is_some(),
        "the reader reaches the store the installer handed back"
    );
    winner.forget(OWNER);
}

/// `require_credential` reads the credential the pairing wrote and answers the two
/// refusals the empty states need — the same two the command makes, read through the
/// function that makes them so a test can drive them without a seam.
#[test]
fn the_credential_reader_answers_the_two_empty_states() {
    let paired = Fixture::new();
    paired.pair(OWNER);
    let credential = require_credential(&paired.credential_dir).expect("a paired fixture reads");
    assert_eq!(credential.owner_hint, OWNER);

    let unpaired = Fixture::new();
    assert!(
        matches!(
            require_credential(&unpaired.credential_dir),
            Err(LeverEnrolError::NotPaired)
        ),
        "an empty dir is `NotPaired`, not an error about the file"
    );

    let ownerless = Fixture::new();
    ownerless.pair("");
    assert!(
        matches!(
            require_credential(&ownerless.credential_dir),
            Err(LeverEnrolError::Ownerless)
        ),
        "an empty owner_hint is `Ownerless`"
    );
}

/// The outcome serializes in camelCase — the wire contract the renderer's mirror is
/// written against, and the reason the field names are pinned as literals rather than
/// read back off the type.
#[test]
fn the_enrol_outcome_serializes_in_camel_case() {
    let outcome = LeverEnrolOutcome {
        enrolled: true,
        owner_hint: OWNER.to_string(),
        key_held_in_session: true,
    };
    assert_eq!(
        serde_json::to_value(&outcome).expect("serializes"),
        serde_json::json!({
            "enrolled": true,
            "ownerHint": OWNER,
            "keyHeldInSession": true,
        }),
        "`owner_hint` travels as `ownerHint` and `key_held_in_session` as \
         `keyHeldInSession`"
    );
}

// ── the two helpers the secret-scan assertions read ──────────────────────────

/// A key to scan error sentences for, built the way production builds one.
fn fixture_key() -> [u8; VAULT_KEY_SIZE] {
    crypto::new_vault_key().expect("a key")
}

/// A key rendered as hex — what a `Debug`-derived leak would print.
fn hex_of(key: &[u8; VAULT_KEY_SIZE]) -> String {
    key.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A key rendered as standard base64 — the form the sealed blob carries, so a sentence
/// that echoed the wrap would be caught too.
fn b64_of(key: &[u8; VAULT_KEY_SIZE]) -> String {
    base64::engine::general_purpose::STANDARD.encode(key)
}
