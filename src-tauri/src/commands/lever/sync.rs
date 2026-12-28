//! THE TRIGGER COMMAND — `lever_sync_now`, and the only place in the tree that turns a
//! paired device into a device that syncs.
//!
//! WHY THIS IS A FILE OF ITS OWN AND NOT MORE LINES IN `commands/lever.rs`: the parent
//! measured 587 code lines against a production gate of 800 when this landed, and its own
//! header records that `enrol` was split out for the same reason. AGENTS.md's rule for
//! that situation is to SPLIT on a subject boundary — pairing is `claim` + the
//! credential, enrolment is `PUT /v1/sync/vault` + the vault key's one journey, and the
//! TRIGGER is "run a pass now" — and the re-export in the parent keeps
//! `commands::lever::lever_sync_now` the path `lib.rs`'s `generate_handler!` names, which
//! is what `scripts/check-commands.sh` extracts on.
//!
//! ⚠ **WHERE THE UNWRAPPED KEY LIVES — DECIDED, AND NEVER ON DISK.** A vault key is
//! held in THIS PROCESS'S MEMORY for the session, keyed on the lever `users.id`, in
//! [`VaultKeyStore`] — the store Task 4 landed and [`take_vault_key`] reads.
//! [`lever_sync_now`] and `sync_loop`'s corpus cycle both read it from there. **It is
//! never written to disk**: `SyncEngine::new`'s doc states why a key is not a field of
//! any store — *"a type with a field is a thing a logger can render, and there is no
//! logger in this tree that may hold a password or a key"* — and ADR 0149 rejects a
//! clear-text local copy outright. **A PROCESS RESTART LOCKS THE VAULT**: the panel's
//! Unlock card accepts the password for an already-enrolled account, while a device with
//! no stored wrap still needs first-time enrolment. Until the key is held, a pass refuses
//! with `lever_not_enrolled`. That is the honest cost of never writing a key down, and it
//! is stated in the command's own doc comment because a user meeting it needs to know it
//! is not a bug.
//!
//! ⚠ **AND THE PASSWORD IS NOT A PARAMETER OF ANYTHING HERE.** Unwrapping needs it, and
//! the current unlock flow reads the wrapped key from `GET /v1/sync/vault/key` (the
//! enrollment route itself still uses `GET /v1/sync/vault`). A restart cannot recover
//! silently — the command refuses and the panel offers unlock rather than inventing a key.
//! That is the difference between a prompt and a silent hang.
//!
//! ⚠ **REFUSING TO SEED AN UNENROLLED USER IS THE REASON THIS FILE'S FIRST CHECK IS
//! THERE AT ALL.** `GET /v1/sync/vault` answers **200** with `has_vault_key: false` for
//! every user today, and NEITHER push route is vault-gated — so a device can push a whole
//! corpus having never wrapped a key, with no warning that recovery will not work. The
//! residue report calls that "the worst UX shape available", and `lever_not_enrolled` is
//! the named error the panel renders instead.

use std::sync::Arc;

use serde::Serialize;

use crate::agent::debuglog;
use crate::commands::lever::enrol::{
    installed_vaulter, require_credential, take_vault_key, vault_inputs_from, LeverEnrolError,
};
use crate::commands::lever::LeverCredentialDir;
use crate::lever::client::types::{LeverError, VaultRead};
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::store;
use crate::lever::sync::{run, run_once, NoopSyncEventSink, SyncError, SyncEventSink, Trigger};
use crate::storage::Db;

/// Which pass the user asked for — the three words `lever_sync_now`'s `mode` argument
/// accepts.
///
/// A PARSE AND NOT A `str` ON THE WIRE, because the renderer sends a `String` and a
/// fourth word has to be refused HERE with a sentence rather than spent as a request.
/// The wire spelling is the lowercase one [`Trigger`] serialises to, so the two cannot
/// drift without a compile error at the `From` impls below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeverSyncMode {
    /// The whole corpus, pushed. Does NOT move the cursor.
    Seed,
    /// One cycle: the park, the dirty set, then every page.
    Cycle,
    /// One pull: the park, then every page applied — and NOTHING pushed.
    Pull,
}

impl LeverSyncMode {
    /// Parse the wire's three words, refusing anything else.
    ///
    /// ⚠ CASE-SENSITIVE AND NOT TRIMMED, on the ground `lever_pair`'s code shape and
    /// `lever_enrol`'s rune count both record: a caller that normalised would turn a
    /// malformed argument into a DIFFERENT argument rather than into a refusal.
    pub fn parse(raw: &str) -> Result<Self, LeverSyncError> {
        match raw {
            "seed" => Ok(Self::Seed),
            "cycle" => Ok(Self::Cycle),
            "pull" => Ok(Self::Pull),
            other => {
                debuglog::log(&format!(
                    "lever sync: REFUSED — `{other}` is not a mode (the three are `seed`, `cycle` \
                     and `pull`)"
                ));
                Err(LeverSyncError::UnknownMode(other.to_string()))
            }
        }
    }

    /// The word this mode travels as, which is the engine's own spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Seed => "seed",
            Self::Cycle => "cycle",
            Self::Pull => "pull",
        }
    }
}

impl From<LeverSyncMode> for Trigger {
    fn from(mode: LeverSyncMode) -> Self {
        match mode {
            LeverSyncMode::Seed => Trigger::Seed,
            LeverSyncMode::Cycle => Trigger::Cycle,
            LeverSyncMode::Pull => Trigger::Pull,
        }
    }
}

/// What a successful pass answers.
///
/// ⚠ **NO VAULT KEY, NO PASSWORD AND NO BLOB IS A FIELD, and that absence is the
/// design** — the same absence `LeverEnrolOutcome` records, for the same reason: a
/// command that returned the key would put 32 raw bytes on the IPC wire and into whatever
/// the renderer does with the resolved value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverSyncOutcome {
    /// Which pass ran, in the wire's own spelling.
    pub mode: String,
    /// How many records the push sent.
    pub pushed: usize,
    /// The cursor the last page named — and on a SEED, the cursor the pass was LEFT AT,
    /// because a seed does not move it.
    pub cursor: i64,
    /// How many pull requests the pass spent.
    pub pages: usize,
    /// How many records the pull APPLIED — the far side's edits, which is the number a
    /// user watching a second device's changes arrive is watching.
    pub applied: usize,
    // ⚠ **`key_recovered` WAS DELETED FROM THIS STRUCT, and the deletion is the fix rather
    // than a trim.** It was documented on both sides as "whether this pass recovered the
    // key by opening the sealed blob", and NO PASS COULD EVER SET IT: `seal::vault_unwrap`
    // has no non-test caller, so the state it described is unreachable and the field was
    // hard-coded `false` at its one construction site. An always-`false` bool reads as a
    // feature a caller can branch on, which is worse than no field at all.
    //
    // Key recovery uses lever's existing delivery route (`GET /v1/sync/vault/key`) and the
    // separate unlock flow. The sync outcome still reports only whether the process holds
    // the key: a caller that wants that fact asks `take_vault_key`, the read that answers it.
}

/// The ways a pass is refused, each with its own `kind()` on the wire.
///
/// ⚠ **NO PAYLOAD CAN CARRY THE PASSWORD, THE KEY OR THE BLOB, and that is a property of
/// the VARIANTS rather than of the `Display` impls.** The three local refusals are
/// payload-free, the two remote ones carry lever's fixed message set, and the transport
/// arm carries a sentence built from a [`SyncError`]'s own variants — none of which holds
/// a secret (`SyncError`'s four arms are a `DbError`, a `BoardError`, a [`LeverError`] and
/// a `SealError`).
///
/// ⚠ **FIVE OF THE EIGHT KINDS ARE ENROLMENT'S, VERBATIM, and that is deliberate rather
/// than lazy.** "This device is not paired", "this device has no owner", "lever rejected
/// this credential", "this device has no user" and "the stored vault row is not one this
/// build can read" are the same five facts a pass can hit that an enrolment can, and the
/// panel's advice for each is identical — collapsing them into `lever_unreachable` would
/// have made the panel's union grow a kind whose sentence says nothing a user can act on.
/// The THREE kinds that are this command's OWN are `lever_not_enrolled`,
/// `lever_unknown_mode`, and the transport arm's own reach.
#[derive(Debug, thiserror::Error)]
pub enum LeverSyncError {
    /// ⚠ **THE REFUSAL THE RESIDUE REPORT CALLS "THE WORST UX SHAPE AVAILABLE."**
    ///
    /// Raised when the vault row says no wrap is stored (`has_vault_key: false`, which
    /// arrives as a **200** and never a 404), when this process holds no key for an
    /// already-enrolled owner after a restart, or when the owner's credential is empty.
    ///
    /// ⚠ WHY A SEED IS REFUSED RATHER THAN ALLOWED: neither push route is vault-gated, so
    /// without this check a device can push a whole corpus having never wrapped a key,
    /// with no warning that recovery will not work — and lever has no delete verb and no
    /// GC, so those rows are permanent.
    #[error("lever sync: this install has not enrolled an encryption password, or this device is locked; enrol a password first if needed, otherwise unlock the vault")]
    NotEnrolled,

    /// This install holds no `lever-device.json`, so there is no server to sync with.
    #[error("lever sync: this device is not paired with a lever deployment, so pair it first")]
    NotPaired,

    /// The stored credential's `owner_hint` is EMPTY — the AAD's user half would be an
    /// empty string, which is fail-closed, and `kdf_salt` is never rotated so the wrap
    /// could not be re-written either. `lever_pair` refuses to write one from this build
    /// on, so this means a credential written before lever `0c02770`.
    #[error("lever sync: this device has no owner on the lever deployment, so it cannot sync (re-pair it)")]
    Ownerless,

    /// Lever rejected the device credential (**401**) — pair again.
    #[error("lever sync: lever rejected this device's credential, so it must pair again")]
    Unauthenticated,

    /// Lever answered **403**: authenticated and correctly scoped but with NO OWNER.
    #[error(
        "lever sync: this device has no user on the lever deployment, so it cannot sync (403)"
    )]
    Forbidden,

    /// The pass never completed: the corpus could not be read, a record could not be
    /// sealed, or the request did not reach lever. Lever's own sentence rides inside and
    /// it NEVER carries a key, a blob or a password.
    #[error("lever sync: the sync pass did not complete: {0}")]
    Unreachable(String),

    /// The stored vault row is not one this build can read: a `kdf_params` with no
    /// usable count, a KDF generation it does not know, or a body it could not
    /// serialise. **ENROLMENT'S OWN KIND, VERBATIM**, because the fact and the fix are
    /// enrolment's: the row has to be re-written by an enrolment at a generation this
    /// build knows, and no advice a sync pass could give differs from it.
    #[error("lever sync: the stored vault row is not one this build can read: {0}")]
    Seal(#[from] crate::lever::sync::seal::SealError),

    /// `mode` was neither `seed`, `cycle` nor `pull`.
    #[error("lever sync: `{0}` is not a mode — the three are `seed`, `cycle` and `pull`")]
    UnknownMode(String),
}

impl LeverSyncError {
    /// The wire discriminator (the ADR 0063 shape both sibling families set, and the
    /// words the panel's union is written against).
    ///
    /// ⚠ `lever_not_enrolled` IS THIS COMMAND'S OWN and it is the one the panel branches
    /// on hardest: it is the difference between "seed your corpus" and "seed a corpus
    /// nobody can ever recover".
    pub fn kind(&self) -> &'static str {
        match self {
            LeverSyncError::NotEnrolled => "lever_not_enrolled",
            LeverSyncError::NotPaired => "lever_not_paired",
            LeverSyncError::Ownerless => "lever_ownerless",
            LeverSyncError::Unauthenticated => "lever_enrol_unauthenticated",
            LeverSyncError::Forbidden => "lever_enrol_forbidden",
            LeverSyncError::Seal(_) => "lever_enrol_seal",
            LeverSyncError::Unreachable(_) => "lever_unreachable",
            LeverSyncError::UnknownMode(_) => "lever_unknown_mode",
        }
    }
}

/// ⚠ NO SERDE DERIVE on [`LeverSyncError`], and it is load-bearing rather than
/// conventional: Tauri's blanket `From` impl for every serde-encodable error would win
/// over this one and replace the sentence with whatever serde could encode. The
/// hand-written envelope below is what reaches the webview.
impl From<LeverSyncError> for tauri::ipc::InvokeError {
    fn from(err: LeverSyncError) -> Self {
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

impl From<SyncError> for LeverSyncError {
    fn from(error: SyncError) -> Self {
        match error {
            SyncError::Server(LeverError::Unauthenticated { .. }) => {
                LeverSyncError::Unauthenticated
            }
            SyncError::Server(LeverError::Forbidden { .. }) => LeverSyncError::Forbidden,
            other => LeverSyncError::Unreachable(other.to_string()),
        }
    }
}

impl From<LeverEnrolError> for LeverSyncError {
    /// THE ENROLMENT FAMILY'S TWO LOCAL REFUSALS, forwarded with their own kinds so a
    /// reader of `require_credential`'s answer does not have to know which family raised
    /// it. ⚠ THE SHORT-PASSWORD ARM IS UNREACHABLE HERE — a pass never sees a password —
    /// and it lands on the transport arm rather than on a variant that would imply a
    /// password reached this file.
    ///
    /// ⚠ **AND THE TWO CREDENTIAL REFUSALS ARE FORWARD TOO, and the catch-all used to
    /// swallow them.** Production's `HttpVaulter` answers a **401** as `Unauthenticated` and
    /// a **403** as `Forbidden`, and `sync_now_body` step 3 reads the vault row — so both
    /// arrive HERE, on a revoked or ownerless device credential. [`LeverSyncError`] already
    /// has both variants and both wire kinds (`lever_enrol_unauthenticated` /
    /// `lever_enrol_forbidden`), the engine-side `From<SyncError>` above maps them the same
    /// way, and the doc on that enum lists these two among the FIVE kinds that are
    /// enrolment's — so the flattening was contradicting the sentence above the type it
    /// converts into, and the user read "the sync pass did not complete" where the advice
    /// they needed was "pair again".
    fn from(error: LeverEnrolError) -> Self {
        match error {
            LeverEnrolError::NotPaired => LeverSyncError::NotPaired,
            LeverEnrolError::Ownerless => LeverSyncError::Ownerless,
            LeverEnrolError::Seal(error) => LeverSyncError::Seal(error),
            LeverEnrolError::Unauthenticated => LeverSyncError::Unauthenticated,
            LeverEnrolError::Forbidden => LeverSyncError::Forbidden,
            other => LeverSyncError::Unreachable(other.to_string()),
        }
    }
}

// ── the driver seam ──────────────────────────────────────────────────────────

/// The one thing a pass needs that this file does not own: the runtime, the client and
/// the engine, all three reached from a credential dir and a database.
///
/// A TRAIT because `tauri::State` cannot be constructed outside a running app, so a
/// command that reached the engine directly could only be driven through
/// `src-tauri/tests/ipc.rs`'s harness — which declares its OWN handler list and so cannot
/// prove `lib.rs` registers this command. [`HttpDriver`] is the production implementation
/// and [`sync_now_body`]'s tests install their own.
pub trait SyncDriver: Send + Sync + 'static {
    /// Run ONE pass over `credential_dir`'s deployment and `db`'s corpus.
    ///
    /// ⚠ **THE VAULT KEY DOES NOT CROSS THIS BOUNDARY, and that is the design rather
    /// than an omission.** The production implementation reads it out of the session
    /// store itself; a test's own implementation never has one. A seam that took
    /// `[u8; 32]` as a parameter would put a key in a test's local variables and in
    /// every assertion about it, which is the shape this tree's rules forbid.
    fn run(
        &self,
        mode: LeverSyncMode,
        credential_dir: &std::path::Path,
        db: &Db,
    ) -> Result<LeverSyncOutcome, LeverSyncError>;
}

/// THE PRODUCTION DRIVER: read the credential, read the row, take the key out of the
/// session store, and run ONE pass over a real client and a real engine.
///
/// ⚠ **THE RUNTIME QUESTION IS ANSWERED HERE.** Tauri runs async commands on its own
/// Tokio runtime, and Tokio's blocking pool also enters a runtime context. Calling
/// `block_on` on either caller thread panics, so the driver builds and drives its runtime
/// on a dedicated, scoped OS thread. A worker panic is returned as `lever_unreachable`
/// rather than terminating the IPC task without a response.
pub struct HttpDriver {
    sink: Arc<dyn SyncEventSink>,
}

impl Default for HttpDriver {
    fn default() -> Self {
        Self {
            sink: Arc::new(NoopSyncEventSink),
        }
    }
}

impl HttpDriver {
    pub fn with_sink(sink: Arc<dyn SyncEventSink>) -> Self {
        Self { sink }
    }
}

impl SyncDriver for HttpDriver {
    fn run(
        &self,
        mode: LeverSyncMode,
        credential_dir: &std::path::Path,
        db: &Db,
    ) -> Result<LeverSyncOutcome, LeverSyncError> {
        // ⚠ THE OWNER IS READ HERE AND NOT IN THE BODY, because the body's step (3) has
        // to decide whether a wrap is stored before a key can even be looked for, and the
        // owner is the key it is looked up under. The credential is read ONCE and reused
        // below for the client — a second `store::load` of the same file bought nothing
        // and cost a second read of a 0600 secret on a path a user can hit repeatedly.
        let owner = require_credential(credential_dir)?;
        // ⚠ THE KEY COMES OUT OF THE SESSION STORE AND GOES STRAIGHT INTO THE ENGINE.
        // It is not logged, not stored further, not in the outcome, and not in a local
        // variable this function's caller can see.
        let vault_key = take_vault_key(&owner.owner_hint).ok_or_else(|| {
            debuglog::log(
                "lever sync: REFUSED — this process holds no vault key for the owner, which is \
                 what a restart looks like; unlock the already-enrolled vault, or enrol first \
                 if this account has no wrapped key",
            );
            LeverSyncError::NotEnrolled
        })?;
        // ⚠ THE CLIENT IS BUILT FROM THE CREDENTIAL ALREADY IN HAND — `require_credential`
        // above read it, so a second `store::load` of the same file bought nothing
        // and cost a second read of a 0600 secret on a path a user can hit repeatedly.
        let client = run::client_for(&owner).ok_or(LeverSyncError::NotPaired)?;
        // Tauri runs this command on a Tokio worker, and Tokio's blocking pool also
        // enters a runtime context. Build and drive the runtime on a dedicated OS
        // thread rather than calling `block_on` on either caller thread.
        let outcome = std::thread::scope(|scope| {
            let worker = std::thread::Builder::new()
                .name("lever-sync".into())
                .spawn_scoped(scope, || {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|error| {
                            LeverSyncError::Unreachable(format!(
                                "no runtime could be built: {error}"
                            ))
                        })?;
                    runtime.block_on(async {
                        run_once(db, &client, &owner.owner_hint, vault_key, mode.into())
                            .await
                            .map_err(LeverSyncError::from)
                    })
                })
                .map_err(|error| {
                    LeverSyncError::Unreachable(format!(
                        "no thread could be spawned to run the sync pass: {error}"
                    ))
                })?;
            worker.join().map_err(|error| {
                LeverSyncError::Unreachable(format!("the sync pass thread failed: {error:?}"))
            })?
        })?;
        if let Some(event) = outcome.applied_event.clone() {
            self.sink.emit_applied(event);
        }
        // ⚠ THE ONE LINE THIS FILE WRITES ABOUT A PASS. It carries the MODE and the
        // COUNTS and NOT the key, the blob, the password or a single record id.
        debuglog::log(&format!(
            "lever sync: {} ran — pushed {}, applied {} over {} page(s), cursor {}",
            mode.as_str(),
            outcome.pushed,
            outcome.applied,
            outcome.pages,
            outcome.cursor
        ));
        Ok(LeverSyncOutcome {
            mode: mode.as_str().to_string(),
            pushed: outcome.pushed,
            cursor: outcome.cursor,
            pages: outcome.pages,
            applied: outcome.applied,
        })
    }
}

// ── the command ──────────────────────────────────────────────────────────────

/// Run ONE sync pass now: `"seed"` pushes the whole corpus, `"cycle"` drains the park,
/// pushes the dirty set and applies every page that comes back, and `"pull"` drains the
/// park and applies every page WITHOUT pushing anything.
///
/// ⚠ **THE UNWRAPPED KEY IS IN THIS PROCESS'S MEMORY AND NOWHERE ELSE, so a restart
/// locks the vault.** [`lever_enrol`] holds the key it sealed for the life of the process;
/// this command reads it from there through [`take_vault_key`], keyed on the lever user
/// id, and NEVER writes it to disk — `SyncEngine::new`'s doc says why a key is not a
/// field of any store, and ADR 0149 rejects a clear-text local copy outright. **A process
/// restart therefore requires the Unlock card for an already-enrolled device; a device
/// without a stored wrap still uses first-time enrolment.** Until the key is held, this
/// command refuses with `lever_not_enrolled`. That is the honest cost of never writing a
/// key down and it is stated here because a user meeting it needs to know it is not a bug.
///
/// ⚠ **A SEED ON AN UNENROLLED USER IS REFUSED, and the reason is worth stating because
/// the alternative is worse.** `GET /v1/sync/vault` answers **200** with
/// `has_vault_key: false` for every user today, and NEITHER push route is vault-gated — so
/// without the check a device can push a whole corpus having never wrapped a key, with no
/// warning that recovery will not work. lever has no delete verb and no GC, so those rows
/// are permanent. The check runs FIRST and costs nothing beyond the row's own read.
///
/// **THE FLOW, and every step's refusal is named on the wire:**
///
/// 1. `mode` is `seed`, `cycle` or `pull` → else [`LeverSyncError::UnknownMode`].
/// 2. The credential is read from the managed dir → else
///    [`LeverSyncError::NotPaired`]; its `owner_hint` is non-empty → else
///    [`LeverSyncError::Ownerless`].
/// 3. ⚠ `GET /v1/sync/vault` says whether a wrap is stored → else
///    [`LeverSyncError::NotEnrolled`]. **A MISS IS A 200 WITH `has_vault_key: false`,
///    NEVER A 404.**
/// 4. This process holds a key for the owner → else
///    [`LeverSyncError::NotEnrolled`], because a restart is the locked state. The panel
///    uses `leverStatus` to offer unlock for an already-enrolled device; first-time
///    enrolment remains the remedy only when the vault row has no wrap.
/// 5. The pass runs on a runtime this file owns (see [`HttpDriver`]) and the counts come
///    back. **THE KEY IS AN ARGUMENT TO THE ENGINE AND NOTHING ELSE**: no log line, no
///    error variant and no field of [`LeverSyncOutcome`] can hold it.
#[tauri::command]
pub async fn lever_sync_now(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<LeverCredentialDir>>,
    db: tauri::State<'_, Arc<Db>>,
    mode: String,
) -> Result<LeverSyncOutcome, LeverSyncError> {
    // THE DIR AND THE DATABASE FROM MANAGED STATE, on `lib.rs`'s rule that the on-disk
    // dirs are resolved ONCE in `setup()`; a command that re-resolved is a second source
    // of truth for where the credential lives, which is the disagreement that made a
    // doubled `archimedes/` component ship once.
    let credential_dir = state.0.clone();
    let db = db.inner().clone();
    // Use the repository's Tauri runtime wrapper rather than `tokio::task::spawn_blocking`.
    // HttpDriver builds and drives its runtime on a dedicated OS thread, so its `block_on`
    // does not panic even though Tokio's blocking-pool context is a runtime context.
    tauri::async_runtime::spawn_blocking(move || {
        sync_now_body(&credential_dir, &db, mode, |mode| {
            HttpDriver::with_sink(crate::lever::sync::events::tauri_sink(&app)).run(
                mode,
                &credential_dir,
                &db,
            )
        })
    })
    .await
    .map_err(|error| LeverSyncError::Unreachable(format!("the sync pass task failed: {error}")))?
}

/// THE BODY, with the credential dir, the database, the mode and the seam taken
/// directly — the shape `enrol_with_vaulter` uses, for the reason it gives: `tauri::State`
/// cannot be constructed outside a running app, so a wrapper taking it could only be
/// driven through `src-tauri/tests/ipc.rs`'s harness.
///
/// ⚠ **AND THE VAULT ROW IS REACHED THROUGH THE ENROLMENT FAMILY'S [`Vaulter`] SLOT, NOT
/// RE-INVENTED HERE**: the same `GET /v1/sync/vault` route the enrolment command reads,
/// through the same trait. A second spelling of "does this user have a wrap" would be a
/// second thing to keep in step with lever's absence contract.
///
/// ⚠ `db` IS AN ARGUMENT AND NOT READ HERE, and the reason is worth stating rather than
/// letting a reader wonder: the database is the PASS's, and a pass is the driver's. The
/// body owns the DECISIONS — which states refuse and in which kind — and the driver owns
/// the corpus. Keeping the two apart is what lets a test drive the refusals without a
/// database-shaped fixture AND lets the end-to-end case drive the real engine.
pub fn sync_now_body(
    credential_dir: &std::path::Path,
    _db: &Db,
    mode: String,
    run_pass: impl FnOnce(LeverSyncMode) -> Result<LeverSyncOutcome, LeverSyncError>,
) -> Result<LeverSyncOutcome, LeverSyncError> {
    // (1) THE MODE, before anything is spent.
    let mode = LeverSyncMode::parse(&mode)?;

    // (2) THE CREDENTIAL AND ITS OWNER. `require_credential` is the enrolment
    // command's own reader, so the two empty states are answered with the same two
    // sentences the panel already renders for enrolment.
    let owner = require_credential(credential_dir)?;

    // (3) ⚠ THE ENROLMENT CHECK, and it is the check the residue report exists for.
    //
    // ⚠ **THE ROW IS READ FIRST, AND UNCONDITIONALLY, and the reason is that the two halves
    // of the check answer DIFFERENT QUESTIONS:**
    //
    //   * **THE ROW answers "has this install ever wrapped a key"** — the question the
    //     residue report is about. `GET /v1/sync/vault` answers **200** with
    //     `has_vault_key: false` for every user who never enrolled, and NEITHER push route
    //     is vault-gated, so without this check a device can push a whole corpus having
    //     never wrapped a key, with no warning that recovery will not work.
    //   * **THE SESSION STORE answers "can THIS PROCESS seal right now"** — which is a
    //     restart, and it is refused with the same kind because the panel distinguishes
    //     unlock from first-time enrolment using the row's status.
    //
    // ⚠ **SO A HELD KEY DOES NOT SKIP THE ROW, and the reason a first spelling skipped it is
    // wrong:** a held key proves an enrolment happened in THIS PROCESS, not that the row is
    // readable by this build. A row whose KDF generation moved under an old key is exactly
    // the state the skip would let through, and it is the state that produces a corpus no
    // device can open. The cost is one `GET` per pass, and every `GET` stamps
    // `devices.last_used_at` — which is the price this API charges for any read at all, and
    // the loop's own cadence already pays it for the settings push.
    let read = read_vault_row(credential_dir, &owner)?;
    if !read.has_vault_key {
        debuglog::log(
            "lever sync: REFUSED — the vault row carries no wrapped key, so this install has \
             never enrolled an encryption password (a 200 with `has_vault_key: false`, never a \
             404); seeding now would push a corpus that recovery cannot open",
        );
        return Err(LeverSyncError::NotEnrolled);
    }
    // ⚠ THE GENERATION IS CHECKED HERE TOO, not merely the flag: a row whose KDF generation
    // this build does not know cannot be read at all, so letting it through on
    // `has_vault_key` alone would seed against a derivation this build cannot perform.
    // [`vault_inputs_from`] is the enrolment command's own reader, so the two commands
    // refuse the same row for the same reason.
    vault_inputs_from(&read).map_err(|error| {
        debuglog::log(&format!(
            "lever sync: REFUSED — the vault row's KDF generation is not one this build can \
             read: {error}"
        ));
        LeverSyncError::Seal(error)
    })?;

    // (3b) ⚠ THE SESSION KEY, and `false` here is the LOCKED state after a restart: the
    // row says a wrap is stored and this process holds nothing, because a key lives in
    // memory only (ADR 0149). The kind is the SAME as the row's refusal for wire
    // compatibility; the log line and panel distinguish unlock from first-time enrolment.
    if !take_vault_key(&owner.owner_hint).is_some() {
        debuglog::log(
            "lever sync: REFUSED — this process holds no vault key for the owner, which is what \
             a restart looks like; unlock the already-enrolled vault, or enrol first if this \
             account has no wrapped key",
        );
        return Err(LeverSyncError::NotEnrolled);
    }

    // (4) THE PASS. ⚠ THE KEY NEVER COMES THROUGH HERE: the driver reads it out of the
    // session store itself, so this file's stack never holds one past the engine's
    // argument list.
    run_pass(mode)
}

/// `GET /v1/sync/vault`, through the installed vaulter.
///
/// ⚠ **A MISS IS A 200 WITH `has_vault_key: false`, NEVER A 404** — so there is no
/// "row not found" branch here and none is needed: the salt and the count exist from the
/// row's creation and `kdf_salt` is never rotated (lever ADR 0007 §11).
///
/// ⚠ **THE CREDENTIAL IS RESOLVED HERE, ONCE, AND HANDED TO THE ROUTE** — the
/// enrolment family's [`Vaulter`] takes the credential as an argument precisely so no
/// route re-reads it from disk per call. This is the one caller that has not read the
/// credential before the route, so it does the read itself with the enrolment command's
/// own [`require_credential`] (the same reader step (2) uses, so the two commands answer
/// the same two empty states with the same two kinds).
fn read_vault_row(
    credential_dir: &std::path::Path,
    credential: &store::LeverCredential,
) -> Result<VaultRead, LeverSyncError> {
    let vaulter = installed_vaulter().ok_or_else(|| {
        debuglog::log(
            "lever sync: REFUSED — no vaulter is registered (this build's setup() did not \
             install one)",
        );
        LeverSyncError::NotPaired
    })?;
    vaulter
        .read_vault(credential_dir, credential)
        .map_err(LeverSyncError::from)
}

/// THE ROW'S DERIVATION INPUTS, for a caller that has to unwrap rather than merely
/// check — re-exported from the enrolment family's own reader rather than re-spelled, on
/// the ground `vault_inputs_from`'s doc gives for why it is not
/// [`crate::lever::sync::vault_inputs`].
pub fn row_inputs(read: &VaultRead) -> Result<(Vec<u8>, u32), LeverSyncError> {
    let (salt, iterations) = crate::lever::sync::vault_unwrap_inputs(read)
        .map_err(|error| LeverSyncError::Unreachable(error.to_string()))?;
    Ok((salt, iterations))
}

/// The key size, re-exported so a caller of this module does not have to reach into
/// `crypto` for the one constant the store's type names.
///
/// ⚠ **IT IS THE ONLY THING HERE THAT NAMES A SIZE, and nothing in this file ever holds
/// one**: `read_vault_row` answers a BOOL and the key goes from `VaultKeyStore` straight
/// into `SyncEngine::new` inside [`HttpDriver::run`], so no local variable in a decision
/// path is 32 bytes of key.
pub const KEY_SIZE: usize = VAULT_KEY_SIZE;
