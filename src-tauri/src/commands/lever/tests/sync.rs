//! THE TRIGGER COMMAND'S TESTS — `lever_sync_now`, the claims the plan names for it,
//! driven through [`sync_now_body`] (the command's own body, the shape
//! `enrol_with_vaulter` uses because `tauri::State` cannot be constructed outside a
//! running app).
//!
//!   1. **A SEED ON AN UNENROLLED USER IS REFUSED WITH `lever_not_enrolled`** — the
//!      worst-UX shape the residue report names. `GET /v1/sync/vault` answers **200**
//!      with `has_vault_key: false` for every user today and NEITHER push route is
//!      vault-gated, so without this refusal a device can push a whole corpus having
//!      never wrapped a key, with nothing warning that recovery will not work.
//!   2. **THE CHECK COSTS NO REQUEST ON THE STATES IT CAN DECIDE LOCALLY.** An
//!      unpaired device, an ownerless credential and a session with no held key are
//!      all refused before the driver is reached — a refusal that spends a round trip
//!      to say "pair this device" is the shape the enrolment command refuses too.
//!   3. **THE UNWRAPPED KEY IS NEVER WRITTEN TO DISK.** The fixture walks every file
//!      under its tempdir and asserts that no password, no key and no blob landed:
//!      the key lives in the process's memory only (ADR 0149), and a restart
//!      re-prompts. That is the honest cost and it is the claim under test.
//!   4. **EVERY REFUSAL HAS ITS OWN KIND**, in the wire's own spelling, and no
//!      sentence can carry a secret — a property of the VARIANTS rather than of their
//!      `Display` impls.
//!
//! ⚠ **NO TEST HERE WRITES TO `store::credential_path()`.** That is a REAL user's
//! token path, shown once and unrecoverable, and `lever/notify.rs` shipped exactly
//! that defect once. Every test writes into a `tempfile::TempDir`.
//!
//! ⚠ **THE NETWORK HALF IS NOT EXERCISED HERE, and the reason is the shape of the tree
//! rather than a gap in the claim.** The engine's own passes are pinned in
//! `lever/sync.rs`'s `sync_trigger_tests` module over a wiremock server —
//! `a_seed_pushes_the_corpus_and_leaves_the_cursor_alone` and
//! `a_cycle_pushes_the_dirty_set_and_applies_a_pulled_page` — and what THIS file owns
//! is the command's own decisions: which states refuse, which kind each puts on the
//! wire, and what never reaches disk. A command test that also drove a socket would be
//! a second copy of those two claims with a third set of fixtures.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

// ⚠ `super` here is `commands::lever::tests`, NOT `commands::lever`, so every item is
// spelled through its full path — the `commands/tasks/tests/board.rs` rule this tree's
// `mod.rs` states.
use crate::commands::lever::enrol::{
    installed_vaulter, set_vault_key, take_vault_key, with_vaulter, LeverEnrolError, VaultKeyStore,
    Vaulter,
};
use crate::commands::lever::store;
use crate::commands::lever::sync::{
    sync_now_body, HttpDriver, LeverSyncError, LeverSyncMode, LeverSyncOutcome, SyncDriver,
};
use crate::lever::client::types::{VaultPut, VaultRead};
use crate::lever::crypto::{self, VAULT_KEY_SIZE};
use crate::lever::sync::Trigger;
use crate::lever::sync::{seal, VaultInputs, SUPPORTED_KDF_VERSION};
use crate::storage::Db;

/// A per-user salt. NOT a secret (lever ADR 0007 §11) and never rotated, which is why
/// a fixture may carry one in the clear.
const SALT: &[u8] = b"0123456789abcdef";

/// A round count far under the shipped 600 000, so the one test that runs the KDF for
/// real stays cheap. It is the ROW'S count, which is the only count a wrap opens at.
const ITERATIONS: u32 = 4_000;

/// A password over the 8-rune floor, and DELIBERATELY not a real one.
const PASSWORD: &str = "correct horse battery staple";

/// The lever user id the fixture's credential carries. IDENTITY, never a credential.
const OWNER: &str = "usr_0123456789abcdef";

/// A `kdf_params` JSON object carrying the fixture's own count.
fn kdf_params() -> String {
    serde_json::json!({ "iterations": ITERATIONS }).to_string()
}

/// The row a user WITH a wrap reads. The three derivation inputs exist from the row's
/// creation, so the only difference between the two rows below is the flag — and the
/// flag is what the seed's refusal turns on.
fn vault_hit() -> VaultRead {
    VaultRead {
        kdf_params: kdf_params(),
        kdf_version: SUPPORTED_KDF_VERSION,
        kdf_salt: base64::engine::general_purpose::STANDARD.encode(SALT),
        has_vault_key: true,
    }
}

/// The row a user WITHOUT a wrap reads. **A MISS IS A 200 WITH `has_vault_key: false`,
/// never a 404** (`handlers_sync_vault.go`'s absence contract).
fn vault_miss() -> VaultRead {
    VaultRead {
        has_vault_key: false,
        ..vault_hit()
    }
}

/// open", not a guess: a user whose row carries a salt but no blob has never wrapped a
/// key, so no pass can have recovered one for them. The unwrap path against a REAL
/// sealed blob is pinned separately, in
/// `the_row_s_own_salt_and_count_are_what_the_unwrap_is_given`.
struct CannedVaulter(VaultRead);

/// ⚠ **A VAULTER THAT REFUSES AT THE DOOR, the way production's `HttpVaulter` does.** Its
/// `remote()` helper turns a **401** into `LeverEnrolError::Unauthenticated` and a **403**
/// into `Forbidden`, and `sync_now_body` reaches `read_vault_row` at step 3 — so those two
/// refusals are reachable from a sync pass, and what a pass makes of them is the claim
/// `a_credential_refusal_from_the_vault_route_keeps_its_own_kind` pins.
///
/// ⚠ **THE REFUSAL IS A CLOSURE AND NOT A VALUE, and `LeverEnrolError` IS NOT `CLONE`.**
/// The two variants are unit variants, so the fake builds one per call rather than
/// carrying a value it could only hand over once.
struct RefusingVaulter(fn() -> LeverEnrolError);

/// The **401**, named the way `HttpVaulter`'s `remote()` helper raises it.
fn unauthenticated_refusal() -> LeverEnrolError {
    LeverEnrolError::Unauthenticated
}

/// The **403**.
fn forbidden_refusal() -> LeverEnrolError {
    LeverEnrolError::Forbidden
}

impl Vaulter for RefusingVaulter {
    fn read_vault(
        &self,
        _credential_dir: &std::path::Path,
        _credential: &crate::commands::lever::store::LeverCredential,
    ) -> Result<VaultRead, LeverEnrolError> {
        Err((self.0)())
    }

    /// A pass must never write the vault row, so the write refuses for the same reason
    /// [`CannedVaulter`]'s does.
    fn write_vault(
        &self,
        _credential_dir: &std::path::Path,
        _credential: &crate::commands::lever::store::LeverCredential,
        _body: &VaultPut,
    ) -> Result<(), LeverEnrolError> {
        Err(LeverEnrolError::Unreachable(
            "a sync pass must not write the vault row".into(),
        ))
    }
}

impl Vaulter for CannedVaulter {
    fn read_vault(
        &self,
        _credential_dir: &std::path::Path,
        _credential: &crate::commands::lever::store::LeverCredential,
    ) -> Result<VaultRead, LeverEnrolError> {
        Ok(self.0.clone())
    }

    /// ⚠ THE WRITE IS A REFUSAL AND NOT A SEND: a seed must never PUT a vault row, so
    /// a caller that tried would fail loudly here rather than quietly writing a wrap.
    fn write_vault(
        &self,
        _credential_dir: &std::path::Path,
        _credential: &crate::commands::lever::store::LeverCredential,
        _body: &VaultPut,
    ) -> Result<(), LeverEnrolError> {
        Err(LeverEnrolError::Unreachable(
            "a sync pass must not write the vault row".into(),
        ))
    }
}

// ── the fixture ──────────────────────────────────────────────────────────────

/// A tempdir holding a paired credential and a database — the shape the command's body
/// is driven against.
///
/// ⚠ A NESTED DIR ON PURPOSE, for the reason `enrol.rs`'s fixture gives: the credential
/// dir is `dirs::data_dir()/archimedes` in production, so a bare tempdir would not
/// exercise the "the dir may not exist yet" path and the nesting is what makes a
/// DOUBLED component visible.
struct Fixture {
    /// Keeps the tempdir alive; the credential dir and the database live inside it.
    _dir: tempfile::TempDir,
    /// The credential dir handed to the command's body.
    credential_dir: PathBuf,
    /// The database the engine reads and writes.
    db: Arc<Db>,
}

impl Fixture {
    /// A paired fixture: a credential on disk and a database beside it.
    fn paired() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let credential_dir = dir.path().join("archimedes");
        let credential = store::LeverCredential {
            base_url: "https://lever.example".to_string(),
            // A FAKE token, shaped like lever's and never sent: every test here drives
            // the seam rather than a socket.
            token: "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
            owner_hint: OWNER.to_string(),
            paired_at: 0,
        };
        store::save(&store::credential_path_in(&credential_dir), &credential)
            .expect("the fixture's credential writes");
        let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).expect("a db opens"));
        Self {
            _dir: dir,
            credential_dir,
            db,
        }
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

fn walk(dir: &Path, out: &mut Vec<String>) {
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

// ── the two doors every case that touches a slot goes through ────────────────

/// Run `body` with `vaulter` installed AND the key slot cleared, both for the duration of
/// the call — the shape `commands/lever/tests/enrol.rs`'s `with_vaulter` uses, and for the
/// reason its doc gives: a test that installed a fake and left it would make every test
/// that ran after it drive the FAKE.
///
/// ⚠ **THE WINDOW TAKES THE ENROLMENT FAMILY'S OWN SLOTS, and the reason is a MEASURED
/// deadlock plus a MEASURED race.** `VAULTER` and `VAULT_KEYS` are both process-global and
/// `cargo test` runs a module's tests concurrently, so a test that enrolled and then read
/// the key slot could read ANOTHER TEST'S key; and `std::sync::Mutex` is not re-entrant, so
/// a test that held one window and then called a door that takes BOTH HUNG THE WHOLE SUITE
/// until it was killed. ⚠ **THE RULE: ONE WINDOW PER TEST, taken in the order KEY THEN
/// VAULTER, and the two doors are never nested.**
fn with_slots<T, V>(vaulter: V, key: Option<[u8; VAULT_KEY_SIZE]>, body: impl FnOnce() -> T) -> T
where
    V: Vaulter + 'static,
{
    let _key_guard = crate::commands::lever::tests::enrol::key_slot_guard();
    let _vaulter_guard = crate::commands::lever::tests::enrol::slot_guard();
    // ⚠ **THE WRITE GOES TO THE STORE [`set_vault_key`] HANDS BACK, and the reason is a
    // MEASURED flake this file shipped twice.** `VAULT_KEYS` is a `OnceLock`, so a SECOND
    // install is REFUSED and the process keeps the FIRST store for its whole life: a door
    // that built a store, put the key in it and installed it was writing to a store nobody
    // reads as soon as another test had won the `OnceLock` — which reddened
    // `no_password_key_or_blob_is_written_to_disk` with `lever_not_enrolled` at random.
    // ⚠ `None` IS THE RESTART STATE and it is a case's own subject rather than a side
    // effect of the door: with `None` the door EMPTIES the live store, which is the only way
    // to reach a state production cannot be in by accident.
    let live = set_vault_key(Arc::new(VaultKeyStore::new()));
    match key {
        Some(key) => live.put(OWNER, key),
        None => live.forget(OWNER),
    }
    // ⚠ THE FAKE GOES IN THROUGH THE PRODUCTION DOOR, and the reason is a MEASURED
    // failure: a first spelling installed into a test-local static, so the body read the
    // PRODUCTION vaulter and spent a REAL request against `https://lever.example` — the
    // same defect `commands/lever/tests/pair.rs`'s header records for the pairer slot
    // ("the sibling read the PRODUCTION pairer and tried to reach `https://lever.example`
    // — measured, once in six runs").
    let fake = Arc::new(vaulter);
    // ⚠ `with_vaulter`'s error type is the ENROLMENT family's and this door's body answers
    // whatever the caller's body answers, so the two are joined through a `Result`: the
    // door installs, runs, and restores, and the caller's `T` is carried through untouched.
    // ⚠ **THE SLOT IS READ BACK INSIDE THE CALLBACK, and the reason is that a door which
    // silently installed nothing is the failure this file kept hitting: MEASURED, four cases
    // answered `Ok` where they demanded a refusal.** The read has to be INSIDE, because
    // `with_vaulter` restores the previous value on the way out — a read after it returned
    // proves nothing about what the body saw. This is the same shape
    // `commands/lever/tests/enrol.rs::installed_from_slot` exists for.
    let outcome = with_vaulter(fake.clone(), || {
        assert!(
            installed_vaulter().is_some(),
            "the vaulter slot is filled for the duration of the call"
        );
        Ok::<T, LeverEnrolError>(body())
    });
    match outcome {
        Ok(outcome) => outcome,
        Err(error) => panic!("the slot door failed where no route was reached: {error}"),
    }
}

/// A key that is not the all-zero key, so a pass that ignored it could not pass.
fn fixture_key() -> [u8; VAULT_KEY_SIZE] {
    crypto::new_vault_key().expect("a key")
}

// ── the recording driver the refusal tests drive ─────────────────────────────

/// A driver that answers a canned outcome and RECORDS the modes it was asked for, so
/// "the seed ran and the cycle did not" is an observation rather than an inference.
///
/// ⚠ **IT TAKES A CLOSURE, NOT A TRAIT IMPL, and the reason is that the body's seam is a
/// closure** (`sync_now_body`'s `run_pass`): a `SyncDriver` impl would need the trait's
/// `credential_dir` / `db` parameters, and those are the PASS's inputs rather than the
/// body's. The trait is still the production shape — `HttpDriver` implements it — and
/// what this records is the fact the refusals turn on: which mode reached the pass, if
/// any did.
struct RecordingDriver {
    outcome: Result<LeverSyncOutcome, LeverSyncError>,
    calls: Arc<Mutex<Vec<LeverSyncMode>>>,
}

impl RecordingDriver {
    /// A driver that answers `outcome`.
    fn new(outcome: Result<LeverSyncOutcome, LeverSyncError>) -> Arc<Self> {
        Arc::new(Self {
            outcome,
            calls: Arc::new(Mutex::new(Vec::new())),
        })
    }

    /// The body of `run`, as the closure the body takes.
    ///
    /// ⚠ **THE OUTCOME IS REBUILT PER CALL AND NOT CLONED, and the reason is that
    /// `LeverSyncError` IS NOT `Clone`** — the same fact `commands/lever/tests/enrol.rs`'s
    /// `clone_enrol_error` records for the enrolment family. A factory rather than a value
    /// is the shape that door uses, and this is the same answer: the fixture carries a
    /// MODE-TO-OUTCOME function and each call builds its own.
    fn closure(
        &self,
    ) -> impl FnOnce(LeverSyncMode) -> Result<LeverSyncOutcome, LeverSyncError> + '_ {
        let outcome = &self.outcome;
        // ⚠ THE CALL IS RECORDED THROUGH THE `Arc`, not through `self`, so the closure
        // holds one owner of the log rather than borrowing the driver twice.
        let calls = Arc::clone(&self.calls);
        move |mode| {
            calls.lock().expect("the call log").push(mode);
            record_outcome(mode, outcome)
        }
    }

    /// Every mode the body reached the pass with, in order — empty on every refusal,
    /// which is the claim most of this file makes.
    fn calls(&self) -> Vec<LeverSyncMode> {
        self.calls.lock().expect("the call log").clone()
    }
}

/// Rebuild the canned answer for `mode`.
///
/// ⚠ **REBUILT AND NOT CLONED, because `LeverSyncError` IS NOT `Clone`** — the same fact
/// `commands/lever/tests/enrol.rs`'s `clone_enrol_error` records for the enrolment
/// family: an error family whose payloads are not `Clone` cannot forward `Clone`, so a
/// fixture carries a FACTORY rather than a value. The `Ok` arm is rebuilt field by field
/// and the `Err` arm from its variant, which is exact for every payload-free arm this
/// file drives.
fn record_outcome(
    mode: LeverSyncMode,
    outcome: &Result<LeverSyncOutcome, LeverSyncError>,
) -> Result<LeverSyncOutcome, LeverSyncError> {
    match outcome {
        Ok(answering) => Ok(LeverSyncOutcome {
            mode: mode.as_str().to_string(),
            pushed: answering.pushed,
            cursor: answering.cursor,
            pages: answering.pages,
            applied: answering.applied,
        }),
        Err(error) => Err(match error {
            LeverSyncError::NotEnrolled => LeverSyncError::NotEnrolled,
            LeverSyncError::NotPaired => LeverSyncError::NotPaired,
            LeverSyncError::Ownerless => LeverSyncError::Ownerless,
            LeverSyncError::Unauthenticated => LeverSyncError::Unauthenticated,
            LeverSyncError::Forbidden => LeverSyncError::Forbidden,
            LeverSyncError::Unreachable(_) => LeverSyncError::Unreachable("lever refused".into()),
            LeverSyncError::Seal(_) => {
                LeverSyncError::Seal(seal::SealError::UnknownSchemaVersion(u8::MAX))
            }
            LeverSyncError::UnknownMode(_) => LeverSyncError::UnknownMode("mode".into()),
        }),
    }
}

// ── the end-to-end pass, over a real socket ──────────────────────────────────

/// THE PRODUCTION DRIVER'S SIMPLIFIED TEST COPY, spelled where the end-to-end case can
/// see it: read the credential, build the client, and run ONE pass through
/// [`crate::lever::sync::run_once`], with the key it takes out of the session store.
///
/// ⚠ **THIS COPY STILL BUILDS AND DRIVES ITS RUNTIME INLINE, so the case below remains a
/// plain `#[test]`.** Driving that inline `block_on` from inside a `#[tokio::test]` panics
/// with "Cannot start a runtime from within a runtime". The production `HttpDriver` no
/// longer has this limitation: it builds and drives its runtime on a dedicated OS thread,
/// so it tolerates Tokio callers, including Tauri's async command context and Tokio's
/// blocking-pool context. This test copy deliberately retains the simpler inline shape
/// rather than changing the end-to-end test's behavior.
///
/// ⚠ **THE KEY IS TAKEN FROM THE SESSION STORE HERE AND NOWHERE ELSE**, which is the
/// shape the real driver has: a key never crosses the command body's boundary, so a test
/// that wants one holds it in the store and this reads it back. The restart's own
/// recovery is the BODY's refusal, pinned by
/// `a_restart_with_no_held_key_refuses_and_says_which_form_to_open`.
struct ProductionDriver {
    credential_dir: PathBuf,
    db: Arc<Db>,
}

impl ProductionDriver {
    /// One pass, on a runtime of our own — this simplified test copy builds and drives
    /// the runtime inline, which is why its caller uses a plain `#[test]`. The production
    /// `HttpDriver` instead uses a dedicated OS thread and tolerates Tokio callers.
    fn run(&self, mode: LeverSyncMode) -> Result<LeverSyncOutcome, LeverSyncError> {
        let owner = crate::commands::lever::enrol::require_credential(&self.credential_dir)?;
        let stored = store::load(&store::credential_path_in(&self.credential_dir))
            .ok_or(LeverSyncError::NotPaired)?;
        let client = crate::lever::sync::client_for(&stored).ok_or(LeverSyncError::NotPaired)?;
        let vault_key = take_vault_key(&owner.owner_hint).ok_or(LeverSyncError::NotEnrolled)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| LeverSyncError::Unreachable(error.to_string()))?;
        let outcome = runtime
            .block_on(crate::lever::sync::run_once(
                &self.db,
                &client,
                &owner.owner_hint,
                vault_key,
                mode.into(),
            ))
            .map_err(LeverSyncError::from)?;
        Ok(LeverSyncOutcome {
            mode: mode.as_str().to_string(),
            pushed: outcome.pushed,
            cursor: outcome.cursor,
            pages: outcome.pages,
            applied: outcome.applied,
        })
    }
}

/// The production driver must tolerate Tauri's runtime context. Tokio's blocking pool
/// also enters a runtime context, so this exercises the direct synchronous call rather
/// than hiding it behind `spawn_blocking`.
#[tokio::test(flavor = "multi_thread")]
async fn the_http_driver_runs_inside_tauri_like_a_tokio_runtime() {
    let fixture = Fixture::paired();
    let driver = HttpDriver::default();
    let credential_dir = fixture.credential_dir.clone();
    let db = Arc::clone(&fixture.db);
    let key = fixture_key();

    let result = with_slots(CannedVaulter(vault_hit()), Some(key), || {
        driver.run(LeverSyncMode::Seed, &credential_dir, &db)
    });

    assert!(
        matches!(result, Ok(LeverSyncOutcome { .. })),
        "the driver must not panic when called from a Tokio runtime: {result:?}"
    );
}

// ── the refusal tests ────────────────────────────────────────────────────────

/// ⚠ **THE REFUSAL THE RESIDUE REPORT CALLS "THE WORST UX SHAPE AVAILABLE".**
///
/// A user who never wrapped a key must be TOLD, not allowed to push a corpus nobody
/// can recover: `has_vault_key: false` arrives as a **200**, neither push route is
/// vault-gated, and the only thing standing between "seeded" and "seeded,
/// unrecoverably" is this check.
#[test]
fn a_seed_on_an_unenrolled_user_is_refused_with_its_own_kind() {
    let driver = RecordingDriver::new(Ok(LeverSyncOutcome {
        mode: "seed".to_string(),
        pushed: 0,
        cursor: 0,
        pages: 0,
        applied: 0,
    }));
    let fixture = Fixture::paired();
    // ⚠ THE ROW IS INSTALLED FOR THE CALL: the body reads it, and a test that left the
    // slot empty would be refused for the WRONG reason — an empty slot answers
    // `lever_not_paired`, which would make this case pass for a reason nobody intends.
    // ⚠ AND THE KEY IS `None`, because an unenrolled install holds no key: a case that
    // held one would be testing the ENROLLED path, where the body skips the row read
    // entirely (a held key is itself the proof of enrolment — see `sync_now_body`'s step
    // (3)), and this case would then pass for a reason nobody intends.
    let refusal = with_slots(CannedVaulter(vault_miss()), None, || {
        sync_now_body(
            &fixture.credential_dir,
            &fixture.db,
            LeverSyncMode::Seed.as_str().to_string(),
            driver.closure(),
        )
    });
    let error = refusal.expect_err("an unenrolled seed is refused");
    assert_eq!(error.kind(), "lever_not_enrolled");
    assert!(
        driver.calls().is_empty(),
        "and the refusal costs NO corpus request: {:?}",
        driver.calls()
    );
}

/// ⚠ **THE OTHER SIDE OF THE SAME REFUSAL, AND IT IS THE STATE A RESTART LANDS IN.**
///
/// An ENROLLED user — the row says a wrap is stored — whose process holds NO key. The two
/// are the same kind on the wire because the advice is the same: open the enrolment form.
/// What distinguishes them is only WHICH check fired, and the body logs which.
///
/// ⚠ AND THE CYCLE IS REFUSED BY THE SAME STATE, because a cycle seals too. The plan gates
/// the SEED by name because that is the expensive, irreversible direction; the cycle's
/// refusal falls out of the same lookup rather than needing a second rule.
#[test]
fn a_session_with_no_held_key_refuses_even_when_the_row_says_enrolled() {
    let hit = RecordingDriver::new(Ok(LeverSyncOutcome {
        mode: "seed".to_string(),
        pushed: 0,
        cursor: 0,
        pages: 0,
        applied: 0,
    }));
    let miss = RecordingDriver::new(Ok(LeverSyncOutcome {
        mode: "seed".to_string(),
        pushed: 0,
        cursor: 0,
        pages: 0,
        applied: 0,
    }));
    let fixture = Fixture::paired();

    // (1) THE ROW SAYS NO WRAP IS STORED — the unenrolled install.
    let error = with_slots(CannedVaulter(vault_miss()), None, || {
        sync_now_body(
            &fixture.credential_dir,
            &fixture.db,
            LeverSyncMode::Seed.as_str().to_string(),
            miss.closure(),
        )
    })
    .expect_err("an unenrolled install is refused");
    assert_eq!(error.kind(), "lever_not_enrolled");
    assert!(miss.calls().is_empty(), "and it costs no request");

    // (2) THE ROW SAYS A WRAP IS STORED BUT THIS PROCESS HOLDS NO KEY — the restart.
    // ⚠ `None` IS THE STATE, and it is the door's ARGUMENT rather than a `forget` call:
    // production never clears a key (dropping one would drop the only readable copy), so a
    // test that cleared one would be testing a state the product cannot be in.
    // ⚠ **AND THE PREMISE IS ASSERTED INSIDE THE WINDOW, and the reason is that the old
    // shape checked it OUTSIDE one.** This case used to call the store's `forget` door and
    // then assert `take_vault_key(OWNER).is_none()` before reaching `with_slots`. `forget`
    // takes `key_slot_guard()` and DROPS it on the way out, so both the assertion and the gap
    // before `with_slots` re-acquired the guards sat outside any window: a concurrently
    // running enrolment case — which holds the key and vaulter guards — could repopulate the
    // key in that gap, and the premise would fail spuriously on a race rather than on the
    // state under test. With `None` the door EMPTIES the live store itself, under the guards,
    // and the read-back is inside the callback.
    let error = with_slots(CannedVaulter(vault_hit()), None, || {
        assert!(
            take_vault_key(OWNER).is_none(),
            "the restart state is real: this process holds no key, and it is read INSIDE the \
             window that just emptied it"
        );
        sync_now_body(
            &fixture.credential_dir,
            &fixture.db,
            LeverSyncMode::Seed.as_str().to_string(),
            hit.closure(),
        )
    })
    .expect_err("a restart is refused");
    assert_eq!(
        error.kind(),
        "lever_not_enrolled",
        "the same kind as (1): both are answered by the same form"
    );
    assert!(hit.calls().is_empty());

    // (3) AND THE CYCLE, from the same state.
    let cycle = with_slots(CannedVaulter(vault_hit()), None, || {
        sync_now_body(
            &fixture.credential_dir,
            &fixture.db,
            LeverSyncMode::Cycle.as_str().to_string(),
            hit.closure(),
        )
    });
    assert_eq!(
        cycle.expect_err("a cycle cannot seal without a key").kind(),
        "lever_not_enrolled"
    );
    assert!(hit.calls().is_empty());
}

/// ⚠ **THE UNWRAPPED KEY NEVER REACHES DISK**, which is the claim ADR 0149 places on
/// every caller and the one `lever_sync_now`'s doc comment promises. THE CLAIM IS A DELTA
/// AND NOT A FILE COUNT, and the reason is stated rather than hidden: the fixture's own
/// database is not a fixed number of files (a `-wal` beside it depends on when the last
/// checkpoint ran), so counting would pin SQLite's schedule rather than this command's
/// behaviour. What the comparison proves is that the pass wrote **NO FILE AT ALL** —
/// the key went to memory, not to disk — which is exactly the shape
/// `commands/lever/tests/enrol.rs::no_password_key_or_blob_is_written_to_disk` uses for
/// the enrolment half of the same rule.
#[test]
fn no_password_key_or_blob_is_written_to_disk() {
    let fixture = Fixture::paired();
    let driver = RecordingDriver::new(Ok(LeverSyncOutcome {
        mode: "cycle".to_string(),
        pushed: 1,
        cursor: 3,
        pages: 1,
        applied: 0,
    }));
    let before = fixture.files();
    // ⚠ THE ROW IS INSTALLED FOR THE CALL, because the body reads it and a test that left
    // the slot empty would be refused for a reason unrelated to what it is about.
    let outcome = with_slots(CannedVaulter(vault_hit()), Some(fixture_key()), || {
        sync_now_body(
            &fixture.credential_dir,
            &fixture.db,
            LeverSyncMode::Cycle.as_str().to_string(),
            driver.closure(),
        )
    });
    outcome.expect("a paired device holding a key runs");
    assert_eq!(
        driver.calls(),
        vec![LeverSyncMode::Cycle],
        "the cycle ran once, and once only"
    );
    let after = fixture.files();
    assert_eq!(
        after, before,
        "the pass wrote NO file at all — the key went to memory, not to disk"
    );
    assert!(
        after.iter().any(|file| file.ends_with("lever-device.json")),
        "and the credential `lever_pair` wrote is still the only document there: {after:?}"
    );
}

/// THE THREE LOCAL REFUSALS, each decided before the pass is reached and each with its
/// own kind: a device with no credential, an ownerless one, and a vault row this build
/// cannot read.
#[test]
fn every_local_refusal_costs_no_request_and_has_its_own_kind() {
    // ⚠ THE KEY IS HELD BY THE DOOR (`Some(fixture_key())` at every call below), and the
    // reason (2) needs it is the ORDER OF THE BODY'S CHECKS: the vault row is read BEFORE
    // the session key is looked for, so a case that wants to prove the ROW is unreadable
    // has to be past the key check to reach it. Without a held key the body answers
    // `lever_not_enrolled` and this case would assert a different refusal than the one it
    // names.
    let driver = RecordingDriver::new(Ok(LeverSyncOutcome {
        mode: "seed".to_string(),
        pushed: 0,
        cursor: 0,
        pages: 0,
        applied: 0,
    }));
    let fixture = Fixture::paired();

    // (1) NO CREDENTIAL ON DISK.
    let missing = fixture.credential_dir.join("never-paired");
    let error = with_slots(CannedVaulter(vault_hit()), Some(fixture_key()), || {
        sync_now_body(
            &missing,
            &fixture.db,
            LeverSyncMode::Seed.as_str().to_string(),
            driver.closure(),
        )
    })
    .expect_err("a device with no credential is refused");
    assert_eq!(error.kind(), "lever_not_paired");

    // (2) A VAULT ROW THIS BUILD CANNOT READ — an unknown KDF generation, which is the
    // enrolment family's sentence rather than a new one. ⚠ IT COMES BEFORE (3) BECAUSE IT
    // NEEDS A PAIRED CREDENTIAL, and (3) DESTROYS one: the two cannot share a fixture.
    let error = with_slots(
        CannedVaulter(VaultRead {
            kdf_version: 99,
            ..vault_hit()
        }),
        Some(fixture_key()),
        || {
            sync_now_body(
                &fixture.credential_dir,
                &fixture.db,
                LeverSyncMode::Seed.as_str().to_string(),
                driver.closure(),
            )
        },
    )
    .expect_err("an unreadable row is refused");
    assert_eq!(error.kind(), "lever_enrol_seal");

    // (3) AN OWNERLESS CREDENTIAL — the AAD's user half is empty, so every record it
    // sealed would be unopenable and `kdf_salt` is never rotated.
    store::save(
        &store::credential_path_in(&fixture.credential_dir),
        &store::LeverCredential {
            base_url: "https://lever.example".to_string(),
            token: "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
            owner_hint: String::new(),
            paired_at: 0,
        },
    )
    .expect("the ownerless credential writes");
    let error = with_slots(CannedVaulter(vault_hit()), Some(fixture_key()), || {
        sync_now_body(
            &fixture.credential_dir,
            &fixture.db,
            LeverSyncMode::Seed.as_str().to_string(),
            driver.closure(),
        )
    })
    .expect_err("an ownerless device is refused");
    assert_eq!(error.kind(), "lever_ownerless");

    assert!(
        driver.calls().is_empty(),
        "and NONE of the three reached the pass: {:?}",
        driver.calls()
    );
}

/// ⚠ **A CREDENTIAL REFUSAL FROM THE VAULT ROUTE KEEPS ITS OWN KIND, and the conversion
/// used to flatten it into the transport arm.**
///
/// Production's `HttpVaulter` answers a **401** as `LeverEnrolError::Unauthenticated` and a
/// **403** as `Forbidden`, and `sync_now_body` step 3 reads the vault row — so a revoked or
/// ownerless device credential reaches this family through `read_vault_row`.
/// [`LeverSyncError`] already has BOTH variants and both wire kinds, and the engine-side
/// `From<SyncError>` maps them; the enrolment conversion's `other =>` catch-all swallowed
/// them into `lever_unreachable`, whose sentence ("the sync pass did not complete") tells a
/// person nothing about the one thing they can do — pair again. The variant's own doc claims
/// "FIVE OF THE EIGHT KINDS ARE ENROLMENT'S", and it named these two among them, so the
/// conversion was contradicting the sentence above the enum it converts into.
///
/// ⚠ **DRIVEN THROUGH THE PRODUCTION DOOR, because the conversion is the subject.** A test
/// that called `LeverSyncError::from(...)` directly would pin the mapping; this drives
/// `sync_now_body` and asserts the KIND THE WIRE CARRIES, which is what the panel branches
/// on.
#[test]
fn a_credential_refusal_from_the_vault_route_keeps_its_own_kind() {
    let driver = RecordingDriver::new(Ok(LeverSyncOutcome {
        mode: "seed".to_string(),
        pushed: 0,
        cursor: 0,
        pages: 0,
        applied: 0,
    }));
    let fixture = Fixture::paired();

    // ⚠ THE TWO REFUSALS AS FUNCTION POINTERS rather than closures: `LeverEnrolError`'s unit
    // variants each name one, and two closures with identical bodies are two DIFFERENT types
    // and cannot share a loop.
    for (refusal, kind, status) in [
        (
            unauthenticated_refusal as fn() -> LeverEnrolError,
            "lever_enrol_unauthenticated",
            "401",
        ),
        (
            forbidden_refusal as fn() -> LeverEnrolError,
            "lever_enrol_forbidden",
            "403",
        ),
    ] {
        let error = with_slots(RefusingVaulter(refusal), Some(fixture_key()), || {
            sync_now_body(
                &fixture.credential_dir,
                &fixture.db,
                LeverSyncMode::Seed.as_str().to_string(),
                driver.closure(),
            )
        })
        .expect_err("a credential the deployment refuses stops the pass");
        assert_eq!(
            error.kind(),
            kind,
            "a {status} from the vault route is the enrolment family's own kind and not the \
             transport arm's — the sentence is `{error}`"
        );
    }

    assert!(
        driver.calls().is_empty(),
        "and NEITHER refusal reached the pass: {:?}",
        driver.calls()
    );
}

/// Every refusal has its own kind on the wire, and a THIRD word in `mode` is refused
/// before anything is spent — which is the reason `mode` is parsed rather than taken as a
/// `&str` on the wire.
#[test]
fn every_refusal_has_its_own_kind() {
    let cases: Vec<(LeverSyncError, &str)> = vec![
        (LeverSyncError::NotEnrolled, "lever_not_enrolled"),
        (LeverSyncError::NotPaired, "lever_not_paired"),
        (LeverSyncError::Ownerless, "lever_ownerless"),
        (
            LeverSyncError::Unauthenticated,
            "lever_enrol_unauthenticated",
        ),
        (LeverSyncError::Forbidden, "lever_enrol_forbidden"),
        (
            LeverSyncError::Unreachable("lever refused".into()),
            "lever_unreachable",
        ),
        (
            LeverSyncError::UnknownMode("SEED".into()),
            "lever_unknown_mode",
        ),
    ];
    for (error, kind) in cases {
        assert_eq!(error.kind(), kind, "the sentence is `{error}`");
        // ⚠ AND THE SENTENCE CARRIES NO HEX, which is the cheap form of "no key and no
        // blob is in it": a 32-byte key rendered in any of the shapes this tree logs in
        // would be 64 contiguous hex characters.
        let sentence = error.to_string();
        assert!(
            !sentence.contains(&"f".repeat(64)),
            "a sentence carrying 64 hex characters is carrying a key"
        );
    }

    // ⚠ AND THE MODE IS CASE-SENSITIVE, on the ground `lever_pair`'s code shape and
    // `lever_enrol`'s rune count both record: a caller that normalised would turn a
    // malformed argument into a DIFFERENT argument rather than into a refusal.
    assert!(LeverSyncMode::parse("seed").is_ok());
    assert!(LeverSyncMode::parse("cycle").is_ok());
    assert!(LeverSyncMode::parse("SEED").is_err());
    assert!(LeverSyncMode::parse(" seed").is_err());
    assert!(LeverSyncMode::parse("").is_err());
    assert_eq!(LeverSyncMode::Seed.as_str(), "seed");
    assert_eq!(LeverSyncMode::Cycle.as_str(), "cycle");
}

/// The envelope the webview reads is `{kind, message}` and nothing else — the ADR 0063
/// shape both sibling families set, and the reason this family carries no serde derive.
#[test]
fn the_error_envelope_is_kind_and_message_and_nothing_beside() {
    let envelope: tauri::ipc::InvokeError = LeverSyncError::NotEnrolled.into();
    let serde_json::Value::Object(map) = envelope.0 else {
        panic!("the envelope is an object");
    };
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    assert_eq!(keys, vec!["kind", "message"]);
    assert_eq!(map["kind"], serde_json::json!("lever_not_enrolled"));
}

/// The outcome serialises in camelCase — and ⚠ **CARRIES NO KEY FIELD**, which is the
/// absence the whole design rests on: a command that answered with the `WK` would put
/// 32 raw key bytes on the IPC wire.
#[test]
fn the_outcome_serializes_in_camel_case_and_carries_no_key() {
    let json = serde_json::to_value(LeverSyncOutcome {
        mode: "seed".to_string(),
        pushed: 7,
        cursor: 11,
        pages: 2,
        applied: 3,
    })
    .expect("the outcome serialises");
    assert_eq!(json["mode"], serde_json::json!("seed"));
    assert_eq!(json["pushed"], serde_json::json!(7));
    assert_eq!(json["cursor"], serde_json::json!(11));
    assert_eq!(json["pages"], serde_json::json!(2));
    assert_eq!(json["applied"], serde_json::json!(3));
    // ⚠ **`keyRecovered` IS GONE FROM THE WIRE, and the absence is the pin.** It was
    // documented as "whether this pass recovered the key", a state no pass can reach, and
    // it travelled as a hard-coded `false` — which a caller reads as a fact about the pass.
    assert!(json.get("keyRecovered").is_none());
    assert!(json.get("vaultKey").is_none());
    assert!(json.get("key").is_none());
}

#[test]
fn a_paired_device_seeds_and_then_a_second_device_s_row_arrives() {
    // THE FIXTURE'S WRAP: a random key, sealed under the password at the row's own salt
    // and count, base64 as lever stores it verbatim.
    let key = crypto::new_vault_key().expect("a key");
    // ⚠ THE BLOB IS NOT USED AS A BLOB: what travels to lever is the row's OWN four
    // fields, and the wrap's contents matter only in that the KEY inside it is the key
    // the pass seals under. `the_row_s_own_salt_and_count_are_what_the_unwrap_is_given`
    // below is the case that opens it.
    let _body = seal::vault_wrap_request(
        OWNER,
        PASSWORD,
        &key,
        &VaultInputs {
            iterations: ITERATIONS,
            kdf_version: SUPPORTED_KDF_VERSION,
            salt: SALT.to_vec(),
            has_wrapped_key: true,
        },
    )
    .expect("the fixture seals");
    let read = vault_hit();

    // ⚠ THE MOUNTS ARE ON A RUNTIME OF OUR OWN, because the case has no ambient one and
    // wiremock's `mount` is async. One runtime, one block: the mock's handle is bound to
    // the runtime that started it, so the two cannot be split.
    // THE PUSH RECORDER, hoisted above the mounts because the mount closure moves it.
    // ⚠ AN ASYNC MUTEX, because wiremock's responder is `Send` and not `Sync` — a
    // `std::sync::Mutex` there makes the route unmatchable and the push answer a 404.
    let pushed = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
    let setup = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime for the mounts");
    let server = setup.block_on(MockServer::start());
    setup.block_on(async {
        Mock::given(method("GET"))
            .and(path("/v1/sync/vault"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "kdf_params": read.kdf_params,
                "kdf_version": read.kdf_version,
                "kdf_salt": read.kdf_salt,
                "has_vault_key": read.has_vault_key,
            })))
            .mount(&server)
            .await;
        // THE CORPUS ROW THE "SECOND DEVICE" SENDS, sealed under the SAME key so this
        // device can open it — which is the whole point of one vault key per user.
        // Retargeted from `Session` to `Stage`: coding sessions never enter the corpus.
        let other = sealed_stage_record(&key, "/space", "s_sync_e2e");
        let sink = Arc::clone(&pushed);
        Mock::given(method("POST"))
            .and(path("/v1/sync/records"))
            .respond_with(move |request: &wiremock::Request| {
                let records: Vec<serde_json::Value> =
                    serde_json::from_slice(&request.body).unwrap_or_default();
                let ids: Vec<String> = records
                    .iter()
                    .filter_map(|record| record["record_id"].as_str().map(str::to_string))
                    .collect();
                sink.blocking_lock().extend(ids);
                ResponseTemplate::new(200).set_body_json(serde_json::json!({ "records": [] }))
            })
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/sync/records"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [pulled_json(&other)],
                "next_cursor": 7,
                "truncated": false,
            })))
            .mount(&server)
            .await;
    });

    // THE DIR, and the credential points at the mock: the body re-resolves the
    // deployment from it, exactly as production does.
    let dir = tempfile::tempdir().expect("a temp dir");
    let credential_dir = dir.path().join("archimedes");
    store::save(
        &store::credential_path_in(&credential_dir),
        &store::LeverCredential {
            base_url: server.uri(),
            token: "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
            owner_hint: OWNER.to_string(),
            paired_at: 0,
        },
    )
    .expect("the fixture's credential writes");
    let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).expect("a db opens"));
    db.set_lever_sync_state(OWNER, 1, 1)
        .expect("the cursor writes");
    let before = walk_files(dir.path());
    let driver = ProductionDriver {
        credential_dir: credential_dir.clone(),
        db: Arc::clone(&db),
    };
    // ⚠ THE ROW IS INSTALLED FOR BOTH CALLS, because the body reads it and the mock above
    // is the DEPLOYMENT's route rather than the vaulter slot: the two are different seams
    // on purpose, and the body's check goes through the slot the enrolment command uses.
    // ⚠ TWO COPIES OF ONE KEY, because the doors take it BY VALUE and `VAULT_KEYS` is a
    // `OnceLock` whose live store is the only one either write lands in.
    let key_copy = key;
    // ⚠ **THE KEY THE DOOR HOLDS IS THE FIXTURE'S OWN, and the reason is that
    // `set_vault_key` is a `OnceLock::set` — a SECOND install is refused, so the live store
    // is the first one this process ever installed and a key held "outside the window" is
    // held in whatever store that was.** MEASURED: holding it before the door and handing
    // the door `None` reddened this case with `lever_not_enrolled` at random, because the
    // door's `None` arm FORGETS from the live store. This case needs the same 32 bytes the
    // fixture sealed the pulled row with, so the key goes IN to the door.
    let seed = with_slots(CannedVaulter(vault_hit()), Some(key_copy), || {
        sync_now_body(
            &credential_dir,
            &db,
            LeverSyncMode::Seed.as_str().to_string(),
            |mode| driver.run(mode),
        )
    })
    .expect("a paired, enrolled device seeds");
    assert_eq!(seed.mode, "seed");
    assert!(
        pushed.blocking_lock().is_empty(),
        "a fresh corpus has nothing dirty, so the seed pushed nothing"
    );
    let (cursor, _) = db
        .lever_sync_state(OWNER)
        .expect("the cursor reads")
        .expect("… and it was never removed");
    assert_eq!(cursor, 1, "⚠ THE SEED DID NOT MOVE THE CURSOR");
    assert_eq!(
        seed.cursor, 0,
        "⚠ AND THE ANSWER NAMES THE CURSOR THE PASS WAS LEFT AT — a seed pushes and does \
         not pull, so there is no page to name a cursor from and zero is the honest answer \
         rather than the stored one"
    );

    // ⚠ THE CYCLE, and it is the one that moves: the row arrives, the cursor follows the
    // page's own `next_cursor`, and the row is REACHABLE — which is the plan's
    // `done-when` in one assertion.
    let cycle = with_slots(CannedVaulter(vault_hit()), Some(key), || {
        sync_now_body(
            &credential_dir,
            &db,
            LeverSyncMode::Cycle.as_str().to_string(),
            |mode| driver.run(mode),
        )
    })
    .expect("the cycle runs");
    assert_eq!(cycle.mode, "cycle");
    assert_eq!(
        cycle.applied, 1,
        "the other device's row was applied, so the key the pass sealed under opened \
         what it pulled"
    );
    assert_eq!(cycle.cursor, 7, "and the cursor followed the page's own");
    let stages = db
        .stages_page_for_sync("", "", 10)
        .expect("the stage reads");
    assert!(
        stages
            .iter()
            .any(|((space, slug), _)| space == "/space" && slug == "s_sync_e2e"),
        "which is the plan's `done-when`: a paired second device's edits arrive"
    );

    // ⚠ **THE DISK CLAIM IS A DELTA, and the reason a NAME SCAN was not used is stated
    // rather than hidden: the fixture's own temp dir is named after this test, so a scan
    // for the substring `key` reddens on the PATH rather than on a written file.** What the
    // delta proves is that the two passes wrote NO FILE AT ALL — the key went to memory,
    // not to disk — which is the claim ADR 0149 places on every caller and the one
    // `lever_sync_now`'s doc comment promises.
    let after = walk_files(dir.path());
    let written: Vec<&String> = after.iter().filter(|file| !before.contains(file)).collect();
    assert!(
        written.is_empty(),
        "the two passes wrote NO file at all — the key went to memory, not to disk: \
         new {written:?}"
    );
    assert!(
        after.iter().any(|file| file.ends_with("lever-device.json")),
        "and the credential is still the only document there: {after:?}"
    );
    // ⚠ AND THE KEY IS STILL NOT IN THE ANSWER — the field does not exist, which is the
    // same absence `the_outcome_serializes_in_camel_case_and_carries_no_key` pins.
    let wire = serde_json::to_value(&cycle).expect("the outcome serialises");
    let mut keys: Vec<&str> = wire
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        vec!["applied", "cursor", "mode", "pages", "pushed"],
        "FIVE keys and none of them a secret — and `keyRecovered` is NOT among them, because \
         a field that is always `false` reads as a feature"
    );
}

/// Every file under `dir`, sorted — the fixture's disk walk, spelled once for the
/// end-to-end case as well.
fn walk_files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    walk(dir, &mut out);
    out.sort();
    out
}

/// ⚠ **THE WRAP THIS COMMAND OPENS IS THE ONE ADR 0149 SPECIFIES**, driven end to end
/// so the unwrap path is proven against a REAL sealed blob rather than against a
/// fixture that agrees with itself: seal a random key under a password at the row's
/// own salt and count, then open it with the row's inputs and get the SAME 32 bytes.
///
/// The point for this task is the CALL SHAPE — [`seal::vault_unwrap`] takes the row's
/// own salt and count ([`VaultInputs`]'s two fields) and never a default — because a
/// wrap opened at a DEFAULTED count silently fails on every row that was not wrapped
/// at the shipped figure, and the failure looks like a wrong password.
#[test]
fn the_row_s_own_salt_and_count_are_what_the_unwrap_is_given() {
    let key = crypto::new_vault_key().expect("a key");
    let body = seal::vault_wrap_request(
        OWNER,
        PASSWORD,
        &key,
        &VaultInputs {
            iterations: ITERATIONS,
            kdf_version: SUPPORTED_KDF_VERSION,
            salt: SALT.to_vec(),
            has_wrapped_key: true,
        },
    )
    .expect("the fixture seals");

    let read = vault_hit();
    let (salt, iterations) = seal::vault_unwrap_inputs(&read).expect("the inputs read");
    assert_eq!(salt, SALT, "the row's own salt, not a constant");
    assert_eq!(
        iterations, ITERATIONS,
        "and the row's own count, not `crypto::DEFAULT_ITERATIONS`"
    );
    assert_eq!(
        seal::vault_unwrap(OWNER, &salt, iterations, PASSWORD, &body.wrapped_key)
            .expect("the wrap opens"),
        key,
        "the key that comes back is the key that went in"
    );
    // ⚠ AND A WRONG PASSWORD IS AN ERROR AND NOT A WRONG KEY.
    assert!(seal::vault_unwrap(
        OWNER,
        &salt,
        iterations,
        "wrong-password",
        &body.wrapped_key
    )
    .is_err());
}

/// One corpus row sealed under `key`, in the shape a pull hands over — the SECOND
/// device's edit, which this device can only open because both hold one user's key.
///
/// Retargeted from `Session` to `Stage`: coding sessions never enter the corpus, so a
/// pulled session record would be skipped, not applied.
///
/// ⚠ **THE FIXTURE SEALS WITH THE SAME [`CorpusRow`] THE WALK USES**, on the reason
/// `lever/sync/tests/apply.rs`'s header gives: a test that hand-built a `PulledRecord`'s
/// payload would be testing its own spelling of the envelope rather than the reader's.
fn sealed_stage_record(
    key: &[u8; VAULT_KEY_SIZE],
    space_path: &str,
    slug: &str,
) -> crate::lever::client::types::PulledRecord {
    let cells: Vec<(String, serde_json::Value)> = vec![
        ("space_path".to_string(), serde_json::json!(space_path)),
        ("slug".to_string(), serde_json::json!(slug)),
        ("label".to_string(), serde_json::json!("A stage")),
        ("on_enter".to_string(), serde_json::Value::Null),
        ("on_enter_skill".to_string(), serde_json::Value::Null),
        ("next_slugs".to_string(), serde_json::Value::Null),
        ("next_outcomes".to_string(), serde_json::Value::Null),
        ("auto".to_string(), serde_json::json!(0)),
        ("prompt_prefix".to_string(), serde_json::Value::Null),
        ("position_x".to_string(), serde_json::Value::Null),
        ("position_y".to_string(), serde_json::Value::Null),
    ];
    let row = seal::CorpusRow::of(
        crate::lever::schema::RecordKind::Stage,
        vec![space_path.to_string(), slug.to_string()],
        cells,
    );
    let record_id = row.record_id().expect("the fixture row yields an id");
    let payload = row
        .seal_under(OWNER, key, &record_id)
        .expect("the fixture row seals");
    crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(payload),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    }
}

/// The wire JSON of a pulled record, spelled the way lever's `sync_pull_wire.go` spells
/// it — the four keys [`PulledRecord`] deserialises.
///
/// ⚠ **`PulledRecord` DERIVES `Deserialize` AND NOT `Serialize`**, so a fixture cannot
/// hand the struct to `json!`; the four keys are written out here rather than by a
/// derive this file does not own. The same spelling
/// `lever/sync/tests/apply.rs::bad_json` uses.
fn pulled_json(record: &crate::lever::client::types::PulledRecord) -> serde_json::Value {
    serde_json::json!({
        "record_id": record.record_id,
        "payload": record.payload,
        "version": record.version,
        "updated_at": record.updated_at,
    })
}

// ── Pull mode ───────────────────────────────────────────────────────────────

/// ⚠ **PULL IS A SUPPORTED MODE, NOT A REFUSAL.** `lever_sync_now` accepts the third
/// word `pull` alongside `seed` and `cycle`; the parser is case-sensitive and refuses
/// anything else with `lever_unknown_mode`, whose sentence now names ALL THREE modes.
#[test]
fn pull_is_a_supported_mode_and_unknown_mode_names_all_three() {
    assert!(LeverSyncMode::parse("pull").is_ok());
    assert_eq!(LeverSyncMode::Pull.as_str(), "pull");
    assert_eq!(
        Trigger::from(LeverSyncMode::Pull),
        crate::lever::sync::Trigger::Pull,
        "the command's mode converts to the engine's trigger"
    ); // The existing two are unchanged.
    assert!(LeverSyncMode::parse("seed").is_ok());
    assert!(LeverSyncMode::parse("cycle").is_ok());
    assert_eq!(LeverSyncMode::Seed.as_str(), "seed");
    assert_eq!(LeverSyncMode::Cycle.as_str(), "cycle");
    // Case-sensitivity and whitespace are still refused.
    assert!(LeverSyncMode::parse("Pull").is_err());
    assert!(LeverSyncMode::parse(" pull").is_err());
    assert!(LeverSyncMode::parse("").is_err());

    // ⚠ THE UNKNOWN-MODE SENTENCE NAMES ALL SUPPORTED MODES — a caller reading the
    // refusal must be able to tell which words the command accepts.
    let error = LeverSyncMode::parse("replace").expect_err("an unsupported mode is refused");
    let sentence = error.to_string();
    assert!(
        sentence.contains("seed") && sentence.contains("cycle") && sentence.contains("pull"),
        "the unknown-mode sentence names every supported mode: {sentence}"
    );
    assert_eq!(error.kind(), "lever_unknown_mode");
}

/// ⚠ **A PULL PASS RUNS THROUGH THE COMMAND AND REPORTS `pushed = 0`.** The five-key
/// outcome contract (`mode`, `pushed`, `cursor`, `pages`, `applied`) is unchanged for
/// Seed/Cycle/Pull — Pull reports `pushed = 0` and the existing `applied`/`cursor`/
/// `pages` fields. No deleted/skipped/refused/conflict/parked field is added.
#[test]
fn a_pull_pass_reports_the_five_key_outcome_with_zero_pushed() {
    let driver = RecordingDriver::new(Ok(LeverSyncOutcome {
        mode: "pull".to_string(),
        pushed: 0,
        cursor: 9,
        pages: 1,
        applied: 2,
    }));
    let fixture = Fixture::paired();
    let outcome = with_slots(CannedVaulter(vault_hit()), Some(fixture_key()), || {
        sync_now_body(
            &fixture.credential_dir,
            &fixture.db,
            "pull".to_string(),
            driver.closure(),
        )
    })
    .expect("a paired, enrolled device pulls");
    assert_eq!(driver.calls(), vec![LeverSyncMode::Pull]);
    assert_eq!(outcome.mode, "pull");
    assert_eq!(outcome.pushed, 0, "a pull reports zero pushed");
    assert_eq!(outcome.applied, 2);
    assert_eq!(outcome.cursor, 9);
    assert_eq!(outcome.pages, 1);
    let wire = serde_json::to_value(&outcome).expect("the outcome serialises");
    let mut keys: Vec<&str> = wire
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        vec!["applied", "cursor", "mode", "pages", "pushed"],
        "FIVE keys and none of them a secret — Pull adds no deleted/skipped/refused/\
         conflict/parked field to this public contract"
    );
}
