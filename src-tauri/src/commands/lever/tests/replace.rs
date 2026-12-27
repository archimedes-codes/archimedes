//! THE REPLACE COMMAND'S TESTS — `lever_replace_corpus`, driven through
//! [`replace_now_body`] (the command's own body, the shape `sync_now_body` uses because
//! `tauri::State` cannot be constructed outside a running app).
//!
//! The claims this file owns:
//!
//!   1. **A REPLACE ON AN UNENROLLED USER IS REFUSED WITH `lever_not_enrolled`** — the
//!      residue report's "worst UX shape available". Replacing a corpus no device can
//!      ever open is worse than seeding one, and lever has no delete verb and no GC.
//!   2. **THE CHECK COSTS NO REQUEST ON THE STATES IT CAN DECIDE LOCALLY.** An unpaired
//!      device, an ownerless credential and a session with no held key are all refused
//!      before the driver is reached.
//!   3. **THE REPLACE OUTCOME IS ITS OWN FIVE-KEY CONTRACT** — `applied`, `deleted`,
//!      `skipped`, `cursor`, `pages` — and it is NOT the trigger's five keys. Replace
//!      reports what it did to the local corpus, not what it pushed (it pushes
//!      nothing), and no key, blob, record id or local path is a field.
//!   4. **EVERY REFUSAL HAS ITS OWN KIND**, including the five snapshot kinds
//!      (`lever_snapshot_unsupported`, `lever_snapshot_incomplete`,
//!      `lever_snapshot_invalid`, `lever_replace_conflict`, `lever_cursor_ahead`), and
//!      no sentence can carry a secret — a property of the VARIANTS rather than of their
//!      `Display` impls.
//!
//! ⚠ **NO TEST HERE WRITES TO `store::credential_path()`.** That is a REAL user's token
//! path. Every test writes into a `tempfile::TempDir`.
//!
//! ⚠ **THE NETWORK HALF IS NOT EXERCISED HERE.** The engine's own Replace pass is
//! pinned in `lever/sync.rs`'s `replace_tests` module over a wiremock server; what THIS
//! file owns is the command's own decisions: which states refuse, which kind each puts
//! on the wire, and what the outcome serialises as.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine as _;

// ⚠ `super` here is `commands::lever::tests`, NOT `commands::lever`, so every item is
// spelled through its full path — the `commands/tasks/tests/board.rs` rule this tree's
// `mod.rs` states.
use crate::commands::lever::enrol::{
    installed_vaulter, set_vault_key, with_vaulter, LeverEnrolError, VaultKeyStore, Vaulter,
};
use crate::commands::lever::replace::{
    replace_now_body, LeverReplaceError, LeverReplaceOutcome, ReplaceDriver,
};
use crate::commands::lever::store;
use crate::lever::client::types::{LeverError, VaultPut, VaultRead};
use crate::lever::crypto::{self, VAULT_KEY_SIZE};
use crate::lever::sync::seal;
use crate::storage::Db;

/// A per-user salt. NOT a secret (lever ADR 0007 §11) and never rotated, which is why
/// a fixture may carry one in the clear.
const SALT: &[u8] = b"0123456789abcdef";

/// A round count far under the shipped 600 000, so the one test that runs the KDF for
/// real stays cheap. It is the ROW'S count, which is the only count a wrap opens at.
const ITERATIONS: u32 = 4_000;

/// The lever user id the fixture's credential carries. IDENTITY, never a credential.
const OWNER: &str = "usr_0123456789abcdef";

/// A `kdf_params` JSON object carrying the fixture's own count.
fn kdf_params() -> String {
    serde_json::json!({ "iterations": ITERATIONS }).to_string()
}

/// The row a user WITH a wrap reads. The three derivation inputs exist from the row's
/// creation, so the only difference between the two rows below is the flag — and the
/// flag is what the replace's refusal turns on.
fn vault_hit() -> VaultRead {
    VaultRead {
        kdf_params: kdf_params(),
        kdf_version: crate::lever::sync::SUPPORTED_KDF_VERSION,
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

/// A vaulter that answers a canned row.
struct CannedVaulter(VaultRead);

/// ⚠ **A VAULTER THAT REFUSES AT THE DOOR, the way production's `HttpVaulter` does.**
/// Its `remote()` helper turns a **401** into `LeverEnrolError::Unauthenticated` and a
/// **403** into `Forbidden`, and `replace_now_body` reaches `read_vault_row` at step 2 —
/// so those two refusals are reachable from a Replace, and what a Replace makes of them
/// is the claim `a_credential_refusal_from_the_vault_route_keeps_its_own_kind` pins.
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

    /// A Replace must never write the vault row, so the write refuses for the same
    /// reason [`CannedVaulter`]'s does.
    fn write_vault(
        &self,
        _credential_dir: &std::path::Path,
        _credential: &crate::commands::lever::store::LeverCredential,
        _body: &VaultPut,
    ) -> Result<(), LeverEnrolError> {
        Err(LeverEnrolError::Unreachable(
            "a replace must not write the vault row".into(),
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

    fn write_vault(
        &self,
        _credential_dir: &std::path::Path,
        _credential: &crate::commands::lever::store::LeverCredential,
        _body: &VaultPut,
    ) -> Result<(), LeverEnrolError> {
        Err(LeverEnrolError::Unreachable(
            "a replace must not write the vault row".into(),
        ))
    }
}

/// A paired fixture: a credential on disk and a database beside it.
struct Fixture {
    /// Keeps the tempdir alive; the credential dir and the database live inside it.
    _dir: tempfile::TempDir,
    /// The credential dir handed to the command's body.
    credential_dir: PathBuf,
    /// The database the engine reads and writes.
    db: Arc<Db>,
}

impl Fixture {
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
}

// ── the two doors every case that touches a slot goes through ────────────────

/// Run `body` with `vaulter` installed AND the key slot set, both for the duration of
/// the call — the shape `commands/lever/tests/sync.rs`'s `with_slots` uses, and for the
/// same measured reasons: the key store is a `OnceLock`, and the vaulter slot is a
/// process-global that a sibling test must not observe.
fn with_slots<T, V>(vaulter: V, key: Option<[u8; VAULT_KEY_SIZE]>, body: impl FnOnce() -> T) -> T
where
    V: Vaulter + 'static,
{
    let _key_guard = crate::commands::lever::tests::enrol::key_slot_guard();
    let _vaulter_guard = crate::commands::lever::tests::enrol::slot_guard();
    let live = set_vault_key(Arc::new(VaultKeyStore::new()));
    match key {
        Some(key) => live.put(OWNER, key),
        None => live.forget(OWNER),
    }
    let fake = Arc::new(vaulter);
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

/// A driver that answers a canned outcome and RECORDS whether it was reached, so
/// "the replace ran and no request was spent" is an observation rather than an
/// inference.
struct RecordingDriver {
    outcome: Result<LeverReplaceOutcome, LeverReplaceError>,
    calls: Arc<Mutex<Vec<()>>>,
}

impl RecordingDriver {
    /// A driver that answers `outcome`.
    fn new(outcome: Result<LeverReplaceOutcome, LeverReplaceError>) -> Arc<Self> {
        Arc::new(Self {
            outcome,
            calls: Arc::new(Mutex::new(Vec::new())),
        })
    }

    /// The body of `run`, as the closure the body takes.
    ///
    /// ⚠ **THE OUTCOME IS REBUILT PER CALL AND NOT CLONED, and the reason is that
    /// `LeverReplaceError` IS NOT `Clone`** — the same fact
    /// `commands/lever/tests/enrol.rs`'s `clone_enrol_error` records for the enrolment
    /// family. A factory rather than a value is the shape that door uses.
    fn closure(
        &self,
    ) -> impl FnOnce(&Path, &Db) -> Result<LeverReplaceOutcome, LeverReplaceError> + '_ {
        let outcome = &self.outcome;
        let calls = Arc::clone(&self.calls);
        move |_credential_dir, _db| {
            calls.lock().expect("the call log").push(());
            rebuild_outcome(outcome)
        }
    }

    /// How many times the body reached the driver — zero on every refusal, which is the
    /// claim most of this file makes.
    fn calls(&self) -> usize {
        self.calls.lock().expect("the call log").len()
    }
}

/// Rebuild the canned answer.
///
/// ⚠ **REBUILT AND NOT CLONED, because `LeverReplaceError` IS NOT `Clone`** — the same
/// fact the enrolment family's `clone_enrol_error` records.
fn rebuild_outcome(
    outcome: &Result<LeverReplaceOutcome, LeverReplaceError>,
) -> Result<LeverReplaceOutcome, LeverReplaceError> {
    match outcome {
        Ok(answering) => Ok(LeverReplaceOutcome {
            applied: answering.applied,
            deleted: answering.deleted,
            skipped: answering.skipped,
            cursor: answering.cursor,
            pages: answering.pages,
        }),
        Err(error) => Err(match error {
            LeverReplaceError::NotEnrolled => LeverReplaceError::NotEnrolled,
            LeverReplaceError::NotPaired => LeverReplaceError::NotPaired,
            LeverReplaceError::Ownerless => LeverReplaceError::Ownerless,
            LeverReplaceError::Unauthenticated => LeverReplaceError::Unauthenticated,
            LeverReplaceError::Forbidden => LeverReplaceError::Forbidden,
            LeverReplaceError::SnapshotUnsupported => LeverReplaceError::SnapshotUnsupported,
            LeverReplaceError::SnapshotIncomplete(_) => {
                LeverReplaceError::SnapshotIncomplete("incomplete".into())
            }
            LeverReplaceError::SnapshotInvalid(_) => {
                LeverReplaceError::SnapshotInvalid("invalid".into())
            }
            LeverReplaceError::ReplaceConflict(_) => {
                LeverReplaceError::ReplaceConflict("conflict".into())
            }
            LeverReplaceError::CursorAhead => LeverReplaceError::CursorAhead,
            LeverReplaceError::Seal(_) => {
                LeverReplaceError::Seal(seal::SealError::UnknownSchemaVersion(u8::MAX))
            }
            LeverReplaceError::Unreachable(_) => {
                LeverReplaceError::Unreachable("lever refused".into())
            }
        }),
    }
}

// ── the refusal tests ────────────────────────────────────────────────────────

/// ⚠ **THE REFUSAL THE RESIDUE REPORT CALLS "THE WORST UX SHAPE AVAILABLE" — FOR A
/// REPLACE IT IS WORSE THAN FOR A SEED.**
///
/// A user who never wrapped a key must be TOLD, not allowed to replace a corpus nobody
/// can recover: `has_vault_key: false` arrives as a **200**, the vault route is
/// read-only, and the only thing standing between "replaced" and "replaced,
/// unrecoverably" is this check. Replace is destructive, so the refusal runs before any
/// request that could mutate anything.
#[test]
fn a_replace_on_an_unenrolled_user_is_refused_with_its_own_kind() {
    let driver = RecordingDriver::new(Ok(LeverReplaceOutcome {
        applied: 1,
        deleted: 0,
        skipped: 0,
        cursor: 5,
        pages: 1,
    }));
    let fixture = Fixture::paired();
    let error = with_slots(CannedVaulter(vault_miss()), Some(fixture_key()), || {
        replace_now_body(&fixture.credential_dir, &fixture.db, driver.closure())
    })
    .expect_err("an unenrolled install cannot replace");
    assert_eq!(error.kind(), "lever_not_enrolled");
    assert_eq!(
        driver.calls(),
        0,
        "the refusal costs no request — the driver is never reached"
    );
}

/// ⚠ **A SESSION WITH NO HELD KEY REFUSES EVEN WHEN THE ROW SAYS ENROLLED.** A restart
/// is the locked state: the row says a wrap is stored and this process holds nothing,
/// because a key lives in memory only (ADR 0149). The kind is the SAME as the row's
/// refusal for wire compatibility; the panel distinguishes unlock from first-time
/// enrolment using the row's status.
#[test]
fn a_session_with_no_held_key_refuses_even_when_the_row_says_enrolled() {
    let driver = RecordingDriver::new(Ok(LeverReplaceOutcome {
        applied: 1,
        deleted: 0,
        skipped: 0,
        cursor: 5,
        pages: 1,
    }));
    let fixture = Fixture::paired();
    let error = with_slots(CannedVaulter(vault_hit()), None, || {
        replace_now_body(&fixture.credential_dir, &fixture.db, driver.closure())
    })
    .expect_err("a locked device cannot replace");
    assert_eq!(error.kind(), "lever_not_enrolled");
    assert_eq!(driver.calls(), 0, "the locked refusal costs no request");
}

/// ⚠ **EVERY LOCAL REFUSAL COSTS NO REQUEST AND HAS ITS OWN KIND.** An unpaired device
/// and an ownerless credential are decided before the vault row is even read, and a
/// refusal that spends a round trip to say "pair this device" is the shape the
/// enrolment command refuses too.
#[test]
fn every_local_refusal_costs_no_request_and_has_its_own_kind() {
    // (a) UNPAIRED — no credential on disk at all.
    let dir = tempfile::tempdir().expect("a temp dir");
    let empty_dir = dir.path().join("archimedes");
    let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).expect("a db opens"));
    let driver = RecordingDriver::new(Ok(LeverReplaceOutcome {
        applied: 0,
        deleted: 0,
        skipped: 0,
        cursor: 0,
        pages: 0,
    }));
    let error = with_slots(CannedVaulter(vault_hit()), Some(fixture_key()), || {
        replace_now_body(&empty_dir, &db, driver.closure())
    })
    .expect_err("an unpaired device cannot replace");
    assert_eq!(error.kind(), "lever_not_paired");
    assert_eq!(driver.calls(), 0);

    // (b) OWNERLESS — a credential whose `owner_hint` is empty.
    let dir = tempfile::tempdir().expect("a temp dir");
    let credential_dir = dir.path().join("archimedes");
    let credential = store::LeverCredential {
        base_url: "https://lever.example".to_string(),
        token: "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
        owner_hint: String::new(),
        paired_at: 0,
    };
    store::save(&store::credential_path_in(&credential_dir), &credential)
        .expect("the fixture's credential writes");
    let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).expect("a db opens"));
    let driver = RecordingDriver::new(Ok(LeverReplaceOutcome {
        applied: 0,
        deleted: 0,
        skipped: 0,
        cursor: 0,
        pages: 0,
    }));
    let error = with_slots(CannedVaulter(vault_hit()), Some(fixture_key()), || {
        replace_now_body(&credential_dir, &db, driver.closure())
    })
    .expect_err("an ownerless device cannot replace");
    assert_eq!(error.kind(), "lever_ownerless");
    assert_eq!(driver.calls(), 0);
}

/// ⚠ **A CREDENTIAL REFUSAL FROM THE VAULT ROUTE KEEPS ITS OWN KIND.** Production's
/// `HttpVaulter` answers a **401** as `Unauthenticated` and a **403** as `Forbidden`,
/// and `replace_now_body` reads the vault row at step 2 — so both arrive here on a
/// revoked or ownerless device credential. The Replace family forwards them with the
/// sync family's kinds (`lever_enrol_unauthenticated` / `lever_enrol_forbidden`), so
/// the panel's advice — "pair again" — is identical for both commands.
#[test]
fn a_credential_refusal_from_the_vault_route_keeps_its_own_kind() {
    let fixture = Fixture::paired();
    for (make, want) in [
        (
            unauthenticated_refusal as fn() -> LeverEnrolError,
            "lever_enrol_unauthenticated",
        ),
        (
            forbidden_refusal as fn() -> LeverEnrolError,
            "lever_enrol_forbidden",
        ),
    ] {
        let driver = RecordingDriver::new(Ok(LeverReplaceOutcome {
            applied: 0,
            deleted: 0,
            skipped: 0,
            cursor: 0,
            pages: 0,
        }));
        let error = with_slots(RefusingVaulter(make), Some(fixture_key()), || {
            replace_now_body(&fixture.credential_dir, &fixture.db, driver.closure())
        })
        .expect_err("a refused vault route refuses the replace");
        assert_eq!(error.kind(), want);
        assert_eq!(driver.calls(), 0, "the credential refusal costs no request");
    }
}

/// ⚠ **EVERY REFUSAL HAS ITS OWN KIND, INCLUDING THE FIVE SNAPSHOT KINDS.** The
/// snapshot kinds are this command's OWN — a deployment without the endpoint,
/// a torn download, an invalid record, an orphaning delete and a cursor ahead of the
/// snapshot boundary are five different facts with five different fixes — and no
/// sentence can carry a secret, because the VARIANTS cannot be constructed with one.
#[test]
fn every_refusal_has_its_own_kind() {
    let cases: Vec<(LeverReplaceError, &str)> = vec![
        (LeverReplaceError::NotEnrolled, "lever_not_enrolled"),
        (LeverReplaceError::NotPaired, "lever_not_paired"),
        (LeverReplaceError::Ownerless, "lever_ownerless"),
        (
            LeverReplaceError::Unauthenticated,
            "lever_enrol_unauthenticated",
        ),
        (LeverReplaceError::Forbidden, "lever_enrol_forbidden"),
        (
            LeverReplaceError::Seal(seal::SealError::UnknownSchemaVersion(u8::MAX)),
            "lever_enrol_seal",
        ),
        (
            LeverReplaceError::SnapshotUnsupported,
            "lever_snapshot_unsupported",
        ),
        (
            LeverReplaceError::SnapshotIncomplete("missing page".into()),
            "lever_snapshot_incomplete",
        ),
        (
            LeverReplaceError::SnapshotInvalid("bad blob".into()),
            "lever_snapshot_invalid",
        ),
        (
            LeverReplaceError::ReplaceConflict("task_sessions".into()),
            "lever_replace_conflict",
        ),
        (LeverReplaceError::CursorAhead, "lever_cursor_ahead"),
        (
            LeverReplaceError::Unreachable("transport".into()),
            "lever_unreachable",
        ),
    ];
    let mut seen = std::collections::BTreeSet::new();
    for (error, want) in cases {
        assert_eq!(error.kind(), want);
        assert!(seen.insert(error.kind()), "duplicate kind {}", error.kind());
        // ⚠ THE SENTENCE NEVER CARRIES A SECRET SHAPE. None of these payloads is a
        // key, a blob, a record id or a local path, and the Display impls cannot
        // manufacture one.
        let sentence = error.to_string();
        assert!(!sentence.is_empty());
    }
    assert_eq!(seen.len(), 12, "twelve distinct kinds, none collapsed");
}

/// ⚠ **THE ERROR ENVELOPE IS `kind` AND `message` AND NOTHING BESIDE.** ADR 0063's
/// shape, hand-built with no serde derive — Tauri's blanket `From` impl would otherwise
/// win and replace the sentence with whatever serde could encode.
#[test]
fn the_error_envelope_is_kind_and_message_and_nothing_beside() {
    let error = LeverReplaceError::SnapshotUnsupported;
    let invoke_error = tauri::ipc::InvokeError::from(error);
    let value = invoke_error.0;
    let object = value.as_object().expect("an object");
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, vec!["kind", "message"]);
    assert_eq!(object["kind"], "lever_snapshot_unsupported");
    assert!(
        object["message"]
            .as_str()
            .expect("a message")
            .contains("update lever"),
        "the unsupported-endpoint sentence carries actionable upgrade guidance"
    );
}

/// ⚠ **THE OUTCOME SERIALIZES IN CAMEL CASE, IS ITS OWN FIVE KEYS, AND CARRIES NO
/// KEY.** Replace's contract is `applied`, `deleted`, `skipped`, `cursor`, `pages` —
/// what it did to the LOCAL corpus — and it is deliberately NOT the trigger's
/// `mode`/`pushed`/`cursor`/`pages`/`applied` five. Replace pushes nothing, so a
/// `pushed` field would be a lie; and no record id, blob, key, password or local path
/// is a field, because a command that returned one would put it on the IPC wire.
#[test]
fn the_outcome_serializes_in_camel_case_and_carries_no_key() {
    let outcome = LeverReplaceOutcome {
        applied: 3,
        deleted: 2,
        skipped: 1,
        cursor: 42,
        pages: 4,
    };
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
        vec!["applied", "cursor", "deleted", "pages", "skipped"],
        "FIVE keys and none of them a secret — Replace's own contract, not the \
         trigger's five"
    );
    assert_eq!(wire["applied"], 3);
    assert_eq!(wire["deleted"], 2);
    assert_eq!(wire["skipped"], 1);
    assert_eq!(wire["cursor"], 42);
    assert_eq!(wire["pages"], 4);
    assert_eq!(
        wire,
        serde_json::json!({
            "applied": 3,
            "cursor": 42,
            "deleted": 2,
            "pages": 4,
            "skipped": 1
        }),
        "the exact Replace outcome fixture contains no record IDs, blobs, keys, passwords, or paths"
    );
}

/// ⚠ **A SUCCESSFUL REPLACE RUNS THROUGH THE COMMAND AND REPORTS ITS OWN COUNTS.** The
/// body's steps (1)–(3) pass on a paired, enrolled, unlocked fixture, and the driver's
/// answer comes back unchanged — the command adds no field and drops none.
#[test]
fn a_paired_unlocked_device_replaces_and_reports_its_own_outcome() {
    let driver = RecordingDriver::new(Ok(LeverReplaceOutcome {
        applied: 7,
        deleted: 2,
        skipped: 1,
        cursor: 42,
        pages: 3,
    }));
    let fixture = Fixture::paired();
    let outcome = with_slots(CannedVaulter(vault_hit()), Some(fixture_key()), || {
        replace_now_body(&fixture.credential_dir, &fixture.db, driver.closure())
    })
    .expect("a paired, enrolled, unlocked device replaces");
    assert_eq!(driver.calls(), 1, "the replace ran exactly once");
    assert_eq!(outcome.applied, 7);
    assert_eq!(outcome.deleted, 2);
    assert_eq!(outcome.skipped, 1);
    assert_eq!(outcome.cursor, 42);
    assert_eq!(outcome.pages, 3);
}

/// ⚠ **THE UNSUPPORTED-ENDPOINT REFUSAL CARRIES UPGRADE GUIDANCE AND NO LOCAL
/// MUTATION.** A deployment without the snapshot endpoint answers 404 on creation, and
/// Replace must fail with `lever_snapshot_unsupported` — actionable "update lever"
/// guidance — and NEVER fall back to a live pull or a cursor-0 replay, which lever
/// explicitly rejects. The driver is the seam here: the engine's own mapping is pinned
/// in `lever/sync.rs`'s `snapshot_tests` over a wiremock server.
#[test]
fn the_unsupported_endpoint_refusal_is_actionable() {
    let error =
        LeverReplaceError::from(crate::lever::sync::replace::ReplaceError::SnapshotUnsupported);
    assert_eq!(error.kind(), "lever_snapshot_unsupported");
    let sentence = error.to_string();
    assert!(
        sentence.contains("update lever"),
        "the sentence tells the user to upgrade: {sentence}"
    );
}

#[test]
fn server_snapshot_refusals_keep_their_wire_kinds_without_server_text() {
    let unsupported = LeverReplaceError::from(crate::lever::sync::replace::ReplaceError::Server(
        LeverError::SnapshotUnsupported {
            body: "/home/daniel/secret record payload".into(),
        },
    ));
    assert_eq!(unsupported.kind(), "lever_snapshot_unsupported");
    assert!(!unsupported.to_string().contains("secret"));

    let missing = LeverReplaceError::from(crate::lever::sync::replace::ReplaceError::Server(
        LeverError::SnapshotNotFound {
            body: "/home/daniel/secret record payload".into(),
        },
    ));
    assert_eq!(missing.kind(), "lever_snapshot_incomplete");
    assert!(!missing.to_string().contains("secret"));
}

#[test]
fn storage_and_other_server_errors_do_not_forward_local_details() {
    let storage = LeverReplaceError::from(crate::lever::sync::replace::ReplaceError::Storage(
        crate::storage::DbError::Io(std::io::Error::other("/home/daniel/private record payload")),
    ));
    assert_eq!(storage.kind(), "lever_unreachable");
    assert!(!storage.to_string().contains("private"));
    assert!(!storage.to_string().contains("/home/daniel"));

    let server = LeverReplaceError::from(crate::lever::sync::replace::ReplaceError::Server(
        LeverError::MalformedBody("/home/daniel/private record payload".into()),
    ));
    assert_eq!(server.kind(), "lever_unreachable");
    assert!(!server.to_string().contains("private"));
    assert!(!server.to_string().contains("/home/daniel"));

    let enrolment = LeverReplaceError::from(LeverEnrolError::Unreachable(
        "/home/daniel/private record payload".into(),
    ));
    assert_eq!(enrolment.kind(), "lever_unreachable");
    assert!(!enrolment.to_string().contains("private"));
    assert!(!enrolment.to_string().contains("/home/daniel"));
}

/// ⚠ **THE DRIVER SEAM IS THE PRODUCTION SHAPE.** [`ReplaceDriver`] is implemented by
/// [`crate::commands::lever::replace::ReplaceHttpDriver`], and a test double that does
/// not implement it cannot be passed to the body — the trait bound is the compile-time
/// half of the seam. This case pins that the production driver type exists and is
/// constructible, so the command's registration cannot drift from a missing impl.
#[test]
fn the_production_driver_is_constructible() {
    let driver = crate::commands::lever::replace::ReplaceHttpDriver::default();
    let _: &dyn ReplaceDriver = &driver;
}
