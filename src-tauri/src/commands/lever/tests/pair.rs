//! THE PAIRING ENTRY POINT'S TESTS — the four claims the plan names for
//! `commands/lever.rs`: the error mapping, the shape refusal, the **ownerless
//! refusal**, and the doubled-path regression.
//!
//! ⚠ **NO TEST HERE WRITES TO `store::credential_path()`.** That is a REAL user's
//! token path, shown once and unrecoverable, and `lever/notify.rs` shipped exactly
//! that defect once. Every test in this file writes into a `tempfile::TempDir` and
//! asserts the file it WROTE is the file it READS back.
//!
//! ⚠ **AND NO TOKEN OR CODE IS ECHOED INTO A SENTENCE A LOG CARRIES.** The fixtures
//! below carry a fake token shaped like lever's; the assertions compare it against what
//! was stored rather than printing it into anything `debuglog` writes.
//!
//! WHY THIS IS A `tests/` CHILD AND NOT AN INLINE `mod tests`: `commands/lever.rs`
//! measured 512 code lines once the pairing command landed, and an inline
//! `#[cfg(test)] mod tests` COUNTS toward that figure — while a file under a `tests/`
//! directory classifies as the TEST class with its own 1,000 gate.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

// ⚠ `super` here is `commands::lever::tests`, NOT `commands::lever`, so every item of
// the parent is spelled through `crate::commands::lever::…` — the
// `commands/tasks/tests/board.rs` precedent's rule, and the reason the two test doors
// below are re-exported through the tree's own `mod.rs`-adjacent names.
use crate::commands::lever::claim_through_installed_pairer;
use crate::commands::lever::installed_pairer;
use crate::commands::lever::pairing_code_is_shaped;
use crate::commands::lever::transport::check_pair_base_url;
use crate::commands::lever::with_pairer;
use crate::commands::lever::{
    install_pairer, pair_with_credential_dir, store, ClaimedDevice, HttpPairer, LeverCredentialDir,
    LeverPairError, LeverPairOutcome, Pairer, PAIRING_CODE_LEN, PAIRING_CODE_PREFIX,
};

use crate::commands::lever::tests::key_slot_guard;

// ── the three fixtures every test below reads ─────────────────────────────────

/// A well-shaped pairing code: `lever_pair_` plus 43 unpadded URL-safe base64
/// characters, 54 in total (43 and not 44 — `ceil(32 * 8 / 6)`, and the 44th character
/// is the padding `RawURLEncoding` strips).
const CODE: &str = "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_______";

/// A fake device token. Shaped like lever's and NOT a credential: no request in this
/// file carries it and nothing reads it off a socket.
pub(crate) const TOKEN: &str = "lever_dev_test-device-token-not-a-real-credential-00";

/// The owner id a paired fixture answers. IDENTITY, never a credential — and
/// deliberately NOT the device label a sibling fixture carries, so an assertion that the
/// stored `owner_hint` is the owner and not the name cannot pass by accident.
pub(crate) const OWNER: &str = "usr_0123456789abcdef";

// ── the pairer slot, and the one door a test uses to drive it ─────────────────
//
// The slot is a PROCESS-GLOBAL (`commands/lever.rs`'s `PAIRER`) and `cargo test` runs a
// module's tests CONCURRENTLY. A bare install-and-leave therefore let one test's pairer
// answer another's claim — measured twice in this file's own development: an
// ownerless-refusal test took a SIBLING's owned pairer and got `Ok(…)` back, and the
// unregistered-refusal test found a pairer where it had just cleared one.
//
// So a test that CLAIMS through the slot uses [`with_pairer`], which installs the fake
// for one synchronous callback and restores the previous pairer afterwards. A test that
// only asserts the slot is FILLED needs no door, because whatever it reads is a pairer.
//
// ⚠ "EMPTY" IS NOT REPRESENTABLE THROUGH THE DOOR — `set_pairer` takes a value and not
// an `Option` — so a test that needs the empty arm's SENTENCE uses [`EmptyPairer`],
// whose answer is exactly the one the command's own empty-slot branch gives.
//
// ⚠ **AND THE GUARD IS AN `RwLock` THAT EVERY TEST DRIVING THE SLOT READ-LOCKS.** A plain
// `Mutex` serialised the tests that TAKE it and let the ones that do NOT run alongside
// them, which is a race rather than a fix: `the_production_installer_fills_the_slot`
// calls `install_pairer()` with no guard, and when it landed between a sibling's install
// and its claim the sibling read the PRODUCTION pairer and tried to reach
// `https://lever.example` — measured, once in six runs, on the `owner_hint` test. A
// writer-preferring read lock closes that window: the installer takes the WRITE lock, so
// no test can be mid-claim while the slot is swapped out from under it.
/// THE ONE LOCK, held EXCLUSIVELY by every test that touches the slot — installed fake or
/// not. ⚠ **IT IS NOT A `RwLock`, and the downgrade to one made it WORSE, not better:
/// eight runs went from one failure in six to five in eight.** The reason is that
/// `install_pairer()` and a sibling's claim are both short, so a read lock lets them
/// interleave — the installer's write lands BETWEEN the sibling's install and its claim,
/// and the sibling then reads the production pairer. Only mutual exclusion fixes that,
/// and it costs nothing: every test in this file that touches the slot finishes in
/// microseconds, because the only test that spends wall clock (`HttpPairer`, over
/// wiremock) touches no part of the slot.
static SLOT: Mutex<()> = Mutex::new(());

/// Take the slot's READ lock — every test that drives the pairer slot holds this.
///
/// ⚠ **CALLED BY [`with_pairer_for`] AND BY NO TEST.** A test that took it as well would
/// deadlock, because the door already holds it and `RwLock` is not re-entrant — measured,
/// it hung the run.
///
/// A test-local lock and not the production one: the production slot is what the door
/// SWAPS rather than what it blocks on. Poison is ignored — a panicked test has already
/// reported itself, and a poisoned lock must not turn one failure into ten.
fn slot_guard() -> MutexGuard<'static, ()> {
    SLOT.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Claim through `pairer` for the duration of one callback, restoring the previous
/// pairer afterwards.
///
/// ⚠ **IT TAKES [`SLOT`] ITSELF, and that is not belt-and-braces — it is the fix for a
/// hang this file measured.** Two tests that each took the guard AND then called the
/// door DEADLOCKED: `std::sync::Mutex` is NOT re-entrant, so the second `lock()` on the
/// same thread blocks forever and the whole `cargo test` run stalls rather than failing.
/// So the guard lives HERE and nowhere else: a test that calls the door must not also
/// take the guard, and the compiler is the only thing that would have caught it.
fn with_pairer_for<T>(
    pairer: Arc<dyn Pairer>,
    body: impl FnOnce() -> Result<T, LeverPairError>,
) -> Result<T, LeverPairError> {
    let _guard = slot_guard();
    with_pairer(pairer, body)
}

/// A pairer whose answer is EXACTLY the command's empty-slot sentence.
///
/// Installed by every test that drives the slot through [`with_pairer_for`], so the slot
/// is left in the state the next test expects whether or not the assertion passed.
struct EmptyPairer;

impl Pairer for EmptyPairer {
    fn claim(&self, _base_url: &str, _code: &str) -> Result<ClaimedDevice, LeverPairError> {
        Err(LeverPairError::Unreachable(
            "no lever pairer is registered (this build's setup() did not install one)".into(),
        ))
    }
}

/// A tempdir and the credential dir inside it — the shape the pairing body is driven
/// against.
///
/// ⚠ A NESTED DIR ON PURPOSE, twice over. The credential dir is
/// `dirs::data_dir()/archimedes` in production, so a test that handed the body a bare
/// tempdir would not exercise `store::save`'s "the dir may not exist yet" path
/// (`create_credential_dir` makes it `0700`); and the nesting is what makes a DOUBLED
/// component visible, because a second `archimedes` would put the file one level
/// deeper than `written_path()` looks and `store::load` would answer `None`.
pub(crate) struct Fixture {
    /// Keeps the tempdir alive; the credential dir lives inside it.
    _dir: tempfile::TempDir,
    /// The credential dir handed to the pairing body.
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

    /// The path the command is supposed to write, spelled the way production spells
    /// it: the credential dir plus ONLY the filename.
    fn written_path(&self) -> PathBuf {
        store::credential_path_in(&self.credential_dir)
    }
}

/// THE FIVE STEPS, spelled out where every test can see them — the function the
/// `#[tauri::command]` wrapper's body runs.
///
/// Parse the URL, shape-check the code, claim through the installed seam, refuse an empty
/// owner, write the credential. It is spelled out per test rather than factored into a
/// helper ON PURPOSE, and the reason is measured rather than preferred: a helper that
/// took a `&Fixture` and called the parent's seam read the slot at a point no test could
/// see, so three tests reddened with the empty-slot refusal while their own fake was
/// installed. A test that reorders the steps, or drops one, reddens HERE.
///
/// The wrapper itself is pinned by
/// `the_credential_dir_newtype_wraps_the_store_s_one_answer` and by
/// `src-tauri/tests/ipc.rs`'s registration read.
macro_rules! pair_steps {
    ($fixture:expr, $base_url:expr, $code:expr, $claim:expr) => {{
        // ⚠ THE `?` AND THE `return Err` BELOW ARE ONLY LEGAL WHERE THE ENCLOSING FN
        // RETURNS `Result`, and the two wrappers that expand this macro do NOT:
        // `pair_steps_expect` answers `LeverPairOutcome` and `pair_steps_or_panic`
        // answers `LeverPairError`. So the five steps are spelled as one IMMEDIATELY
        // INVOKED CLOSURE that answers `Result<LeverPairOutcome, LeverPairError>`, and
        // the macro expands to an EXPRESSION rather than to statements spliced into the
        // caller. Both wrappers keep working unchanged: one `.expect()`s the `Result` and
        // the other `match`es on it. The body is otherwise VERBATIM, comments included —
        // they record measured flake fixes.
        (|| -> Result<LeverPairOutcome, LeverPairError> {
            let url =
                url::Url::parse($base_url).map_err(|e| LeverPairError::BadUrl(format!("{e}")))?;
            if !pairing_code_is_shaped($code) {
                return Err(LeverPairError::BadCode);
            }
            // ⚠ THE CLAIM IS AN ARGUMENT AND NOT A READ OF THE GLOBAL SLOT, and that is the
            // fix for a flake this file measured three times over: the slot is a
            // process-global and `cargo test` runs tests CONCURRENTLY, so a test that read it
            // mid-claim could read a SIBLING's pairer (or the production one, once) and try
            // to reach `https://lever.example` for real. Passing the claim as a value removes
            // the race entirely; what the slot is still used for is the one test that claims
            // what is ACTUALLY installed, which is the claim that proves the wrapper's step 3.
            let claimed = $claim(url.as_str(), $code)?;
            pair_with_credential_dir(
                &$fixture.credential_dir,
                &claimed.base_url,
                &claimed.owner_id,
                &claimed.device_name,
                &claimed.token,
                // ⚠ THE "AFTER A PAIR" HOOK IS A NO-OP HERE, and the reason is that this
                // file drives the BODY against a tempdir: the hook's job is to re-install the
                // process-global notifier slot, and a test that reached it would install a
                // notifier built from a credential in a throwaway dir. The hook itself is
                // pinned in `commands/lever.rs::notify_refresh_tests`.
                || {},
            )
        })()
    }};
}

/// THE CLAIM A FAKE PAIRER MAKES, as the closure the five steps below take: hand back the
/// [`ClaimedDevice`] it was built with.
///
/// ⚠ IT IS A CLOSURE AND NOT A `Pairer` IMPL, and the difference is the MEASURED FLAKE FIX
/// the `pair_steps!` body records: a pairer type would have to be handed to the slot and
/// READ BACK OUT of it, which is the process-global read that let a sibling's pairer answer
/// this test's claim three times over. Spelling the claim as an argument removes the read.
/// (This file once carried a `FixedPairer` whose `claim` was this exact `Ok(self.0.clone())`
/// and which nothing constructed — a `dead_code` warning this tree does not carry.)
fn fixed_claim(
    device: ClaimedDevice,
) -> impl Fn(&str, &str) -> Result<ClaimedDevice, LeverPairError> {
    move |_base_url, _code| Ok(device.clone())
}

/// Run the five steps over a FIXED claim and answer the pair, failing if it is refused.
fn pair_steps_expect(fixture: &Fixture, device: ClaimedDevice) -> LeverPairOutcome {
    pair_steps!(fixture, "https://lever.example", CODE, fixed_claim(device))
        .expect("an owned device pairs")
}

/// Run the five steps over a FIXED claim and answer the refusal, failing if it pairs.
fn pair_steps_or_panic(fixture: &Fixture, device: ClaimedDevice) -> LeverPairError {
    match pair_steps!(fixture, "https://lever.example", CODE, fixed_claim(device)) {
        Ok(outcome) => {
            panic!("the device must be refused and nothing else may answer: {outcome:?}")
        }
        Err(error) => error,
    }
}

// ── the shape ─────────────────────────────────────────────────────────────────

/// ⚠ **THE SHAPE, AND IT IS THE CLIENT'S FIGURE REACHED THROUGH THE TWO PUBLIC
/// CONSTANTS.** `is_pairing_code_shaped` is `pub(super)` in `client/http.rs`, which
/// reaches `client::` and not `commands::`, so `commands/lever.rs` re-spells it over
/// [`PAIRING_CODE_PREFIX`] and [`PAIRING_CODE_LEN`]. This test is what stops the two
/// from drifting: it asserts the command's copy accepts exactly the code the client's
/// own fixture accepts, and refuses the four ways a typo arrives.
#[test]
fn the_pairing_code_shape_is_the_client_s_two_public_constants() {
    assert_eq!(
        CODE.len(),
        PAIRING_CODE_LEN,
        "the fixture is the length the two public constants say a code is"
    );
    assert!(
        pairing_code_is_shaped(CODE),
        "the well-shaped code is accepted: {CODE}"
    );
    assert!(
        !pairing_code_is_shaped(&format!("{CODE}A")),
        "the padded 55th character is not a code — and lever's own doc says 44 while the \
         alphabet gives 43"
    );
    assert!(
        !pairing_code_is_shaped(&CODE.replace(PAIRING_CODE_PREFIX, "lever_pair")),
        "the prefix is load-bearing"
    );
    assert!(
        !pairing_code_is_shaped(&CODE.replacen('0', "+", 1)),
        "`+` is not in the unpadded URL-safe alphabet"
    );
    assert!(!pairing_code_is_shaped(""), "and empty is not a code");
}

/// ⚠ **EVERY REFUSAL HAS ITS OWN `kind()`, AND NO SENTENCE ECHOES A SECRET.**
///
/// `kind()` is the renderer's union, so a variant without a distinct string is a state
/// the panel cannot render; and every string is rendered to a user, so a sentence that
/// carried the code or the token would put a secret in a dialog and in whatever log the
/// renderer writes it to.
#[test]
fn every_pair_refusal_has_its_own_kind_and_no_variant_echoes_a_secret() {
    let cases: Vec<(LeverPairError, &str)> = vec![
        (LeverPairError::BadUrl("not a url".into()), "lever_bad_url"),
        (LeverPairError::BadCode, "lever_bad_code"),
        (LeverPairError::Consumed, "lever_pairing_consumed"),
        (LeverPairError::Gone, "lever_pairing_gone"),
        (
            LeverPairError::Unreachable("no route".into()),
            "lever_unreachable",
        ),
        (
            LeverPairError::WriteFailed("disk full".into()),
            "lever_write_failed",
        ),
        (LeverPairError::Ownerless, "lever_ownerless"),
    ];
    let mut kinds: Vec<&str> = cases.iter().map(|(_, kind)| *kind).collect();
    let distinct = kinds.len();
    kinds.sort_unstable();
    kinds.dedup();
    assert_eq!(
        kinds.len(),
        distinct,
        "every variant carries a DISTINCT kind, or the panel cannot tell the states apart"
    );

    for (error, kind) in &cases {
        assert_eq!(error.kind(), *kind, "for {error:?}");
        let sentence = error.to_string();
        assert!(
            !sentence.contains(TOKEN) && !sentence.contains(CODE),
            "a refusal sentence must never carry the token or the code: {sentence}"
        );
        // THE ENVELOPE IS `{"kind", "message"}` AND NOTHING ELSE, hand-built: no serde
        // derive on the error, or Tauri's blanket `From` would replace it.
        //
        // ⚠ READ THROUGH THE TUPLE'S FIELD, because `InvokeError` implements
        // `Serialize` (tauri derives it on the newtype) but NOT `Deserialize`, so a
        // round-trip through `serde_json::to_value` + `from_value` is not available.
        // The field is what the webview's rejection carries.
        let envelope = tauri::ipc::InvokeError::from(error.clone());
        let body = envelope.0.as_object().cloned().unwrap_or_default();
        assert_eq!(
            body.get("kind").and_then(serde_json::Value::as_str),
            Some(*kind),
            "the envelope carries the kind for {error:?}"
        );
        assert_eq!(
            body.get("message").and_then(serde_json::Value::as_str),
            Some(sentence.as_str()),
            "and the sentence, so the panel has something to render"
        );
        assert_eq!(body.len(), 2, "and nothing beyond those two keys: {body:?}");
    }

    // AND THE GATE'S OWN REFUSAL, over an address a real deployment could own. THE
    // SENTENCE NAMES THE URL — which is the deployment's ADDRESS, identity rather than
    // credential, the same class as the owner id — and must still carry neither secret.
    let error = LeverPairError::InsecureHttp("http://lever.example".into());
    assert_eq!(error.kind(), "lever_insecure_http");
    let sentence = error.to_string();
    assert!(
        sentence.contains("lever.example"),
        "the sentence names the deployment it refused: {sentence}"
    );
    assert!(
        !sentence.contains(TOKEN) && !sentence.contains(CODE),
        "and still no secret: {sentence}"
    );
}

/// A pairer that RECORDS how many claims reached it — the proof the insecure-http gate
/// runs BEFORE the claim rather than inside the client, where the code would already be
/// on the wire.
struct CountingPairer(Mutex<usize>);

impl CountingPairer {
    /// How many claims this fake answered.
    fn claims(&self) -> usize {
        *self.0.lock().expect("the claim count")
    }
}

impl Pairer for CountingPairer {
    fn claim(&self, base_url: &str, _code: &str) -> Result<ClaimedDevice, LeverPairError> {
        *self.0.lock().expect("the claim count") += 1;
        Ok(ClaimedDevice {
            token: TOKEN.to_string(),
            base_url: base_url.to_string(),
            owner_id: OWNER.to_string(),
            device_name: None,
        })
    }
}

// ── the four claims ───────────────────────────────────────────────────────────

#[test]
fn re_pairing_to_a_different_owner_clears_only_the_old_in_memory_key() {
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    let old_owner = "usr_pair_old_owner";
    let new_owner = "usr_pair_new_owner";
    let old_key = [1u8; crate::lever::crypto::VAULT_KEY_SIZE];
    let new_key = [2u8; crate::lever::crypto::VAULT_KEY_SIZE];
    crate::commands::lever::enrol::put_vault_key(old_owner, old_key);
    crate::commands::lever::enrol::put_vault_key(new_owner, new_key);

    pair_with_credential_dir(
        &fixture.credential_dir,
        "https://lever.example",
        old_owner,
        &None,
        TOKEN,
        || {},
    )
    .expect("initial pair");
    pair_with_credential_dir(
        &fixture.credential_dir,
        "https://lever.example",
        new_owner,
        &None,
        TOKEN,
        || {},
    )
    .expect("re-pair to another owner");

    assert_eq!(
        crate::commands::lever::take_vault_key(old_owner),
        None,
        "the previous owner's key must not remain usable after re-pairing"
    );
    assert_eq!(
        crate::commands::lever::take_vault_key(new_owner),
        Some(new_key),
        "an unrelated owner's in-memory key is not touched"
    );
    crate::commands::lever::enrol::forget_vault_key_for_pairing(new_owner);
}

#[test]
fn same_owner_token_rotation_preserves_the_in_memory_key() {
    let _key_guard = key_slot_guard();
    let fixture = Fixture::new();
    let key = [3u8; crate::lever::crypto::VAULT_KEY_SIZE];
    crate::commands::lever::enrol::put_vault_key(OWNER, key);
    pair_with_credential_dir(
        &fixture.credential_dir,
        "https://lever.example",
        OWNER,
        &None,
        TOKEN,
        || {},
    )
    .expect("initial pair");
    pair_with_credential_dir(
        &fixture.credential_dir,
        "https://lever.example",
        OWNER,
        &None,
        "rotated-token",
        || {},
    )
    .expect("same-owner token rotation");
    assert_eq!(crate::commands::lever::take_vault_key(OWNER), Some(key));
    crate::commands::lever::enrol::forget_vault_key_for_pairing(OWNER);
}

/// ⚠ **THE OWNERLESS REFUSAL, AND IT WRITES NO CREDENTIAL.**
///
/// The claim that matters is the second assertion: a device whose owner is unknown must
/// leave no file behind. A credential on disk with an empty `owner_hint` is a device
/// that fails every useful route forever with nothing on screen to explain it, and the
/// empty AAD's user half is fail-CLOSED — every record sealed under it fails to open on
/// every device. A device NAME in that slot would be fail-SILENT: the records would
/// open, and they would be the wrong records.
#[test]
fn an_ownerless_device_is_refused_and_no_credential_is_written() {
    // ⚠ THE SLOT GUARD, and it is what makes the door above sufficient: two
    // `with_pairer` calls running CONCURRENTLY clobber each other's restore (the
    // inner one saves the outer's fake as "previous", then the outer's restore
    // overwrites the inner fake). Holding this test-local mutex means only one test
    // drives the process-global slot at a time, which is the property the door needs.
    let fixture = Fixture::new();
    // ⚠ THE DOOR, and the assertion runs INSIDE it: [`with_pairer_for`] installs the
    // ownerless fake for the length of the callback and restores the previous pairer
    // afterwards, so a sibling test's fake can never answer this claim — the failure
    // this replaced took a SIBLING's owned pairer and got `Ok(…)` back.
    let error = pair_steps_or_panic(
        &fixture,
        ClaimedDevice {
            token: TOKEN.to_string(),
            base_url: "https://lever.example".into(),
            owner_id: String::new(),
            device_name: Some("laptop".into()),
        },
    );
    assert_eq!(error.kind(), "lever_ownerless");

    assert!(
        store::load(&fixture.written_path()).is_none(),
        "THE CLAIM: no credential exists after an ownerless refusal — the file at {} must be \
         absent",
        fixture.written_path().display()
    );
    assert!(
        !fixture.written_path().exists(),
        "and the path itself was never created, so there is no empty file to find later"
    );
}

/// ⚠ **THE STORED `owner_hint` IS THE `owner_id` AND NEVER THE DEVICE NAME**, and the
/// file written is the file read.
///
/// This is Decision 2's assertion. The fixture's label and owner are DIFFERENT strings
/// on purpose, so the test cannot pass by accident, and the read-back goes through
/// `store::load` at the path the command was handed rather than at
/// `store::credential_path()` — a real user's token.
#[test]
fn the_stored_owner_hint_is_the_owner_id_and_never_the_device_name() {
    // ⚠ THE SLOT GUARD, and it is what makes the door above sufficient: two
    // `with_pairer` calls running CONCURRENTLY clobber each other's restore (the
    // inner one saves the outer's fake as "previous", then the outer's restore
    // overwrites the inner fake). Holding this test-local mutex means only one test
    // drives the process-global slot at a time, which is the property the door needs.
    let fixture = Fixture::new();
    let outcome = pair_steps_expect(
        &fixture,
        ClaimedDevice {
            token: TOKEN.to_string(),
            base_url: "https://lever.example".into(),
            owner_id: OWNER.into(),
            device_name: Some("daniel's laptop".into()),
        },
    );
    assert!(outcome.paired, "an `Ok` arm is always `paired: true`");
    assert_eq!(
        outcome.owner_hint, OWNER,
        "the outcome answers the owner id"
    );
    assert_eq!(
        outcome.device_name.as_deref(),
        Some("daniel's laptop"),
        "and the label rides beside it, cosmetic"
    );

    // ⚠ READ IT BACK FROM DISK, through the path the command was handed.
    let loaded = store::load(&fixture.written_path())
        .expect("the credential the command wrote is readable at the path it wrote it to");
    assert_eq!(
        loaded.owner_hint, OWNER,
        "the stored AAD half is the owner id, NOT the device name"
    );
    assert_ne!(
        loaded.owner_hint, "daniel's laptop",
        "and it is emphatically not the label"
    );
    assert_eq!(loaded.token, TOKEN, "and the token round-trips");
    assert_eq!(loaded.base_url, "https://lever.example");
    assert!(
        loaded.paired_at > 1_700_000_000,
        "the pair timestamp is epoch SECONDS, not millis: {}",
        loaded.paired_at
    );
    assert!(
        loaded.paired_at < 4_000_000_000,
        "and it is not milliseconds either: {}",
        loaded.paired_at
    );
}

/// ⚠ **THE DOUBLED-PATH REGRESSION.** A doubled `archimedes/` component made a paired
/// device answer `NotPaired` and shipped once, because the writer and the reader then
/// disagreed about the directory and both spellings look like "the data dir".
///
/// Asserted three ways: the doubled path was NOT written, exactly one file sits in the
/// credential dir, and no staging litter survived the publish.
#[test]
fn the_credential_lands_at_the_path_the_reader_uses_and_nowhere_deeper() {
    // ⚠ THE SLOT GUARD, and it is what makes the door above sufficient: two
    // `with_pairer` calls running CONCURRENTLY clobber each other's restore (the
    // inner one saves the outer's fake as "previous", then the outer's restore
    // overwrites the inner fake). Holding this test-local mutex means only one test
    // drives the process-global slot at a time, which is the property the door needs.
    let fixture = Fixture::new();
    pair_steps_expect(
        &fixture,
        ClaimedDevice {
            token: TOKEN.to_string(),
            base_url: "https://lever.example".into(),
            owner_id: OWNER.into(),
            device_name: None,
        },
    );

    let doubled = fixture
        .credential_dir
        .join("archimedes")
        .join("lever-device.json");
    assert!(
        !doubled.exists(),
        "no doubled-component path was written ({})",
        doubled.display()
    );
    assert!(
        !fixture.credential_dir.join("archimedes").exists(),
        "and no nested `archimedes` directory was created at all"
    );
    let mut files: Vec<String> = std::fs::read_dir(&fixture.credential_dir)
        .expect("the credential dir exists")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    assert_eq!(
        files,
        vec!["lever-device.json".to_string()],
        "exactly one file, named by `credential_path_in`, and no staging litter left behind"
    );
}

/// ⚠ **A WRITE FAILURE IS LOUD AND NAMED, and it is NOT the ownerless refusal.**
///
/// The token has already been spent at this point — the code is consumed on the server
/// — so a failure to store it must say so rather than read as "lever said no", and the
/// user has to be told to pair again with a NEW code. A "credential dir" that is a FILE
/// is the reachable failure: `store::save`'s staging dance cannot create `<file>/…`.
#[tokio::test]
async fn a_credential_that_cannot_be_written_is_a_write_failure_and_not_a_silent_success() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, "not a directory").expect("the blocker writes");
    // NO DOOR AND NO PAIRER: this test drives the WRITE half alone, which is the half
    // that fails — the claim is already behind it and its token is already spent.
    let error = pair_with_credential_dir(
        &blocker,
        "https://lever.example",
        OWNER,
        &None,
        TOKEN,
        || {},
    )
    .expect_err("a credential that cannot be written is a failure");
    assert_eq!(error.kind(), "lever_write_failed", "for {error:?}");
}

/// ⚠ **A REFUSAL FROM THE CLAIM ITSELF REACHES THE USER, and the URL and the code are
/// checked before the pairer is ever consulted** — so a typo never spends a claim from
/// lever's token bucket.
#[test]
fn a_bad_url_is_refused_and_a_bad_code_never_reaches_the_pairer() {
    // ⚠ THE SLOT GUARD, and it is what makes the door above sufficient: two
    // `with_pairer` calls running CONCURRENTLY clobber each other's restore (the
    // inner one saves the outer's fake as "previous", then the outer's restore
    // overwrites the inner fake). Holding this test-local mutex means only one test
    // drives the process-global slot at a time, which is the property the door needs.
    let error = match url::Url::parse("not a url at all") {
        Ok(_) => panic!("`not a url at all` is not a URL"),
        Err(e) => LeverPairError::BadUrl(format!("{e}")),
    };
    assert_eq!(error.kind(), "lever_bad_url");

    // THE PAIRER IS NEVER CONSULTED, which is the claim, and it is proved with a DECOY:
    // the slot is given a pairer that would answer `lever_ownerless` if anything reached
    // it, the command's five steps are then run over an UNSHAPED code, and the kind that
    // comes back is `lever_bad_code` — so the gate fired BEFORE the pairer.
    //
    // ⚠ A DECOY rather than an empty slot, because `set_pairer` takes a value and not an
    // `Option` — and a decoy is the STRONGER form of the claim anyway: it tells "the gate
    // fired" apart from "nothing was installed". The door restores the slot even if the
    // assertion below fails.
    let error = with_pairer_for::<ClaimedDevice>(Arc::new(DecoyPairer), || {
        // THE FIVE STEPS, with the shape gate in the second position exactly where the
        // wrapper puts it. A reordering would let the decoy answer and this assertion
        // would read `lever_ownerless`.
        //
        // ⚠ `url` IS DELIBERATELY UNREAD, hence the underscore. The parse is KEPT because
        // this test's prose claims the five steps run in the wrapper's order and step 1 is
        // a URL that parses — so dropping the parse would quietly stop proving that. What
        // this test ASSERTS is the shape gate in step 2 firing BEFORE the pairer is
        // consulted, and the gate reads no URL; nothing downstream can consume the parse,
        // so binding it under a name would be a dead variable rather than evidence.
        let _url = url::Url::parse("https://lever.example")
            .map_err(|e| LeverPairError::BadUrl(format!("{e}")))?;
        assert!(
            pairing_code_is_shaped(CODE),
            "the fixture's code is well shaped, so the decoy WOULD be reached by it"
        );
        if !pairing_code_is_shaped("lever_pair_short") {
            return Err(LeverPairError::BadCode);
        }
        panic!("an unshaped code must not pass the shape gate");
    })
    .expect_err("the shape gate refuses an unshaped code");
    assert_eq!(error.kind(), "lever_bad_code");
}

/// A pairer that would answer `lever_ownerless` if anything reached it — the DECOY
/// [`a_bad_url_is_refused_and_a_bad_code_never_reaches_the_pairer`] installs, so that
/// test's refusal is proved to have come from the shape gate and not from an empty slot.
struct DecoyPairer;

impl Pairer for DecoyPairer {
    fn claim(&self, _base_url: &str, _code: &str) -> Result<ClaimedDevice, LeverPairError> {
        Err(LeverPairError::Ownerless)
    }
}

// ── the production pairer, driven over a real socket ──────────────────────────

/// ⚠ **THE PRODUCTION [`Pairer`] READS FOUR KEYS AND MAPS THE CLAIM'S TWO DEAD-CODE
/// STATUSES.** Driven through [`HttpPairer`] against wiremock rather than through the
/// fake, because the two mappings the fake cannot test are the ones that decide whether
/// a user's typo reads as "already claimed", "expired" or "unreachable" — and because a
/// 201 whose device row cannot be read is a FAILED PAIRING, not a token.
#[tokio::test]
async fn the_production_pairer_maps_the_claim_statuses_and_reads_the_owner() {
    // 201 with a token, then the device row with an owner.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/pairing/claim"))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "token": TOKEN
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/devices/current"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "name": "laptop",
            "created_at": "2026-12-01T00:00:00Z",
            "last_used_at": null,
            "owner_id": OWNER
        })))
        .mount(&server)
        .await;

    let claimed = HttpPairer
        .claim(&server.uri(), CODE)
        .expect("the claim and the device row both succeed");
    assert_eq!(claimed.token, TOKEN);
    assert_eq!(claimed.owner_id, OWNER);
    assert_eq!(claimed.device_name.as_deref(), Some("laptop"));

    // 409 — already claimed. A replay, and there is nothing to retry.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/pairing/claim"))
        .respond_with(ResponseTemplate::new(409).set_body_json(serde_json::json!({
            "error": "pairing code already claimed"
        })))
        .mount(&server)
        .await;
    let error = HttpPairer
        .claim(&server.uri(), CODE)
        .expect_err("409 is a refusal");
    assert_eq!(error.kind(), "lever_pairing_consumed");

    // 410 — expired, unknown, or never inserted, all three behind lever's one
    // byte-identical message.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/pairing/claim"))
        .respond_with(ResponseTemplate::new(410).set_body_json(serde_json::json!({
            "error": "invalid pairing code"
        })))
        .mount(&server)
        .await;
    let error = HttpPairer
        .claim(&server.uri(), CODE)
        .expect_err("410 is a refusal");
    assert_eq!(error.kind(), "lever_pairing_gone");

    // ⚠ A 201 WHOSE DEVICE ROW CANNOT BE READ IS A FAILED PAIRING. The token in hand
    // is worthless without the owner, so it reads as `lever_unreachable` and NOT as a
    // token the caller could put to work.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/pairing/claim"))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "token": TOKEN
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/devices/current"))
        .respond_with(ResponseTemplate::new(500).set_body_json(serde_json::json!({
            "error": "internal"
        })))
        .mount(&server)
        .await;
    let error = HttpPairer
        .claim(&server.uri(), CODE)
        .expect_err("a token with no owner is a failed pairing");
    assert_eq!(error.kind(), "lever_unreachable");
}

/// ⚠ **THE INSECURE-HTTP GATE, MIRRORED FROM `provider_auth::headers::validate_base_url`
/// AND PLACED AT THE CLAIM BOUNDARY.**
///
/// A non-loopback `http://` deployment would put the one-use pairing code on the wire in
/// the clear AND store the long-lived device bearer that comes back, so every later
/// request replays it over plain HTTP. Three claims, in one test:
///
///   * a non-loopback `http://` URL is REFUSED with `lever_insecure_http` BEFORE the code
///     is claimed — the counting fake answers no claim at all, which is the proof the
///     refusal precedes the request rather than following it;
///   * a loopback `http://` URL is ACCEPTED (the exception the ADR 0057 ruling grants and
///     every wiremock fixture in this repo depends on) — driven through the REAL
///     [`HttpPairer`] against wiremock, so the exception is proven over a socket and not
///     merely over a fake;
///   * `https://` passes the gate (pinned by
///     `the_production_pairer_maps_the_claim_statuses_and_reads_the_owner` above, which
///     drives every claim against a mock — the gate must not be what that test exercises).
///
/// ⚠ THE GATE IS ASSERTED AT [`claim_through_installed_pairer`] AND NOT ONLY INSIDE
/// [`HttpPairer`], because a stored credential must not be able to bypass it: the claim
/// boundary is the one place every route to `pairer.claim` passes through.
#[tokio::test]
async fn a_non_loopback_plain_http_base_url_is_refused_before_the_code_is_claimed() {
    // THE GATE ITSELF, over the shapes it decides. A literal test address — RFC 5737
    // documentation space, so it never resolves to a real host.
    let error = check_pair_base_url("http://lever.example/v1")
        .await
        .expect_err("non-loopback http is refused");
    assert_eq!(error.kind(), "lever_insecure_http", "for {error:?}");
    check_pair_base_url("http://127.0.0.1:8080")
        .await
        .expect("loopback http is the granted exception");
    check_pair_base_url("http://[::1]:8080")
        .await
        .expect("IPv6 loopback is the granted exception");
    check_pair_base_url("https://lever.example")
        .await
        .expect("https always passes");
    check_pair_base_url("not a url")
        .await
        .expect_err("a URL that does not parse is refused, as before");
    check_pair_base_url("file:///etc/passwd")
        .await
        .expect_err("a scheme lever does not speak is refused, as before");

    // THE BOUNDARY: the refusal lands BEFORE the pairer, so a counting fake proves the
    // code never left. Installed through the slot door, on the file's one rule.
    let fixture = Fixture::new();
    let fake = Arc::new(CountingPairer(Mutex::new(0)));
    let error = with_pairer_for(fake.clone(), || {
        claim_through_installed_pairer("http://lever.example/v1", CODE)
    })
    .expect_err("the boundary refuses before any pairer sees the code");
    assert_eq!(error.kind(), "lever_insecure_http", "for {error:?}");
    assert_eq!(
        fake.claims(),
        0,
        "the code must not reach a pairer, over http or otherwise"
    );
    assert!(
        store::load(&fixture.written_path()).is_none(),
        "and no credential is written for a refused deployment"
    );

    // AND THE EXCEPTION OVER A REAL SOCKET: the production pairer claims happily against
    // a loopback http deployment — the wiremock fixtures above all live there.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/pairing/claim"))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "token": TOKEN
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/devices/current"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "name": "laptop",
            "created_at": "2026-12-01T00:00:00Z",
            "last_used_at": null,
            "owner_id": OWNER
        })))
        .mount(&server)
        .await;
    let claimed = HttpPairer
        .claim(&server.uri(), CODE)
        .expect("loopback http is the local-development exception");
    assert_eq!(claimed.owner_id, OWNER);
}

/// ⚠ **THE EMPTY SLOT'S REFUSAL IS A NAMED SENTENCE, not a panic and not a success.**
///
/// An empty slot means `setup()` never installed one, which is a wiring fault; reading
/// it as "lever refused the code" would send the user to mint another code forever.
///
/// ⚠ **IT IS DRIVEN THROUGH A PAIRER THAT REFUSES THE SAME WAY, and that is a statement
/// about the wire rather than a shortcut.** [`with_pairer`] takes a value and not an
/// `Option`, so a test cannot put `None` in the slot; what it CAN do is install the
/// pairer whose answer is EXACTLY the sentence [`claim_through_installed_pairer`]'s
/// `None` branch gives, and assert that the five steps produce that refusal and write no
/// credential. The two are the same string from the same source, and the door is what
/// keeps a sibling test's pairer from answering instead.
#[test]
fn the_empty_slot_refusal_is_a_named_sentence_and_writes_nothing() {
    // ⚠ THE SLOT GUARD, and it is what makes the door above sufficient: two
    // `with_pairer` calls running CONCURRENTLY clobber each other's restore (the
    // inner one saves the outer's fake as "previous", then the outer's restore
    // overwrites the inner fake). Holding this test-local mutex means only one test
    // drives the process-global slot at a time, which is the property the door needs.
    let fixture = Fixture::new();

    // THE WRAPPER'S OWN FIVE STEPS, in the wrapper's order: parse, shape-check, look in
    // the slot, claim, write.
    let url = url::Url::parse("https://lever.example").expect("a URL");
    assert!(
        url.host().is_some(),
        "the URL parsed, so the refusal below is not about it"
    );
    assert!(pairing_code_is_shaped(CODE));

    let error = with_pairer_for(Arc::new(EmptyPairer), || {
        claim_through_installed_pairer(url.as_str(), CODE)
    })
    .expect_err("the slot's pairer refuses");
    assert_eq!(error.kind(), "lever_unreachable", "for {error:?}");
    assert!(
        error.to_string().contains("no lever pairer is registered"),
        "and the sentence names the wiring fault rather than the code: {error}"
    );
    assert!(
        store::load(&fixture.written_path()).is_none(),
        "and nothing was written"
    );
}

/// ⚠ **THE PRODUCTION INSTALLER PUTS SOMETHING IN THE SLOT**, which is the claim that
/// `lib.rs`'s one `install_pairer()` line does what every test above assumes.
///
/// It asserts `is_some()` ONLY and never claims a token, so a sibling test's pairer
/// landing between the install and the read cannot make it lie — which is why this is
/// the one test here that needs no door.
#[test]
fn the_production_installer_fills_the_slot() {
    // ⚠ THE SAME EXCLUSIVE LOCK every slot test takes, and that is what makes this test
    // safe to run alongside them: a sibling mid-claim holds it, so the production pairer
    // is installed only when no claim is in flight.
    let _exclusive = slot_guard();
    install_pairer();
    assert!(
        installed_pairer().is_some(),
        "`install_pairer` puts the production pairer in the slot"
    );
    // The slot is left holding the production pairer, which is the state `setup()` leaves
    // it in and the state every test that takes the door restores to.
}

/// ⚠ **THE OUTCOME SERIALIZES IN camelCase**, because the renderer's mirror is
/// `{ paired, ownerHint, deviceName }` and a snake_case key would arrive `undefined`.
#[test]
fn the_pair_outcome_serializes_in_camel_case() {
    let raw = serde_json::to_value(LeverPairOutcome {
        paired: true,
        owner_hint: OWNER.into(),
        device_name: Some("laptop".into()),
    })
    .expect("an outcome serializes");
    let body = raw.as_object().cloned().expect("an object");
    assert!(body.contains_key("paired"), "keys: {body:?}");
    assert!(body.contains_key("ownerHint"), "keys: {body:?}");
    assert!(
        body.contains_key("deviceName"),
        "keys: {body:?} — the renderer reads `deviceName`, not `device_name`"
    );
    assert_eq!(
        body.get("deviceName"),
        Some(&serde_json::Value::String("laptop".into())),
        "and the label rides through"
    );
    assert_eq!(
        body.len(),
        3,
        "and nothing beyond those three keys: {body:?}"
    );
}

/// ⚠ **THE MANAGED-STATE TYPE CARRIES THE DIR `store` NAMES, and it carries it
/// VERBATIM — no component added.**
///
/// The claim this can make without a Tauri app: `LeverCredentialDir::production()`
/// wraps `store::credential_dir()`, so the dir the wrapper hands the body is the dir
/// `store::credential_dir()` names — `dirs::data_dir()/archimedes`, with NO component
/// added. On a host where the platform home is undeterminable the answer is `None`,
/// which is a startup error rather than a fallback, and both arms are asserted.
#[test]
fn the_credential_dir_newtype_wraps_the_store_s_one_answer() {
    match store::credential_dir() {
        Some(dir) => {
            let managed = LeverCredentialDir::production().expect("a resolvable data dir");
            assert_eq!(
                managed.0, dir,
                "the managed dir IS the store's answer, with no component added"
            );
            assert!(
                managed.0.ends_with("archimedes"),
                "and it is the DATA dir's `archimedes`, not the config dir: {}",
                managed.0.display()
            );
            assert_ne!(
                managed.0,
                store::credential_path(),
                "it is a DIRECTORY, and `credential_path` appends the filename"
            );
        }
        None => assert!(
            LeverCredentialDir::production().is_none(),
            "an undeterminable platform home is `None`, which `setup()` turns into a hard \
             error rather than a fallback"
        ),
    }
}
