//! THE REPLACE COMMAND — `lever_replace_corpus`, the destructive, confirmation-only
//! whole-corpus recovery operation.
//!
//! WHY THIS IS A FILE OF ITS OWN AND NOT A FOURTH MODE OF `lever_sync_now`: Replace is
//! a DESTRUCTIVE operation with its own outcome and error mapping, and the ordinary
//! Seed/Cycle/Pull runner keeps its five-key public outcome contract and its three
//! passes. Adding `replace` to `lever_sync_now`'s mode union would blur the
//! confirmation-only semantics (Replace discards in-scope unsynced edits) and mix a
//! destructive operation into the ordinary sync path. So Replace is a SEPARATE Tauri
//! command beside the trigger, on the same subject-split rule `commands/lever/sync.rs`
//! records for the trigger itself (ADR 0113).
//!
//! ⚠ **THE FLOW, AND EVERY STEP'S REFUSAL IS NAMED ON THE WIRE:**
//!
//! 1. The credential is read from the managed dir → else
//!    [`LeverReplaceError::NotPaired`]; its `owner_hint` is non-empty → else
//!    [`LeverReplaceError::Ownerless`].
//! 2. `GET /v1/sync/vault` says whether a wrap is stored → else
//!    [`LeverReplaceError::NotEnrolled`]. **A MISS IS A 200 WITH `has_vault_key: false`,
//!    NEVER A 404.** A Replace on an unenrolled user would replace a corpus no device
//!    can ever open — the residue report's "worst UX shape available", and lever has no
//!    delete verb and no GC, so those rows are permanent.
//! 3. The row's KDF generation must be one this build can read → else
//!    [`LeverReplaceError::Seal`].
//! 4. This process holds a key for the owner → else
//!    [`LeverReplaceError::NotEnrolled`], because a restart is the locked state. The
//!    panel offers unlock for an already-enrolled device.
//! 5. The replacement runs on a runtime this file owns (see [`ReplaceHttpDriver`]) and
//!    the counts come back. **THE KEY IS AN ARGUMENT TO THE ENGINE AND NOTHING ELSE**:
//!    no log line, no error variant and no field of [`LeverReplaceOutcome`] can hold
//!    it.
//!
//! ⚠ **REPLACE PUSHES NOTHING AND PROMISES NOTHING.** There is no `take_dirty_entries`,
//! no seal/push and no `push_records` path. Replace is a point-in-time local operation:
//! it does not delete server records, create server tombstones, or promise that other
//! PCs cannot later resurrect removed records. No backup is created and this cannot be
//! undone — the confirmation dialog says so, and this command's outcome never claims
//! recoverability.

use std::sync::Arc;

use serde::Serialize;

use crate::agent::debuglog;
use crate::commands::lever::enrol::{
    installed_vaulter, require_credential, take_vault_key, vault_inputs_from, LeverEnrolError,
};
use crate::commands::lever::LeverCredentialDir;
use crate::lever::client::types::{LeverError, VaultRead};
use crate::lever::store;
use crate::lever::sync::replace::{replace_corpus, ReplaceError};
use crate::lever::sync::{run, NoopSyncEventSink, SyncEventSink};
use crate::storage::Db;

/// What a successful Replace answers.
///
/// ⚠ **NO VAULT KEY, NO PASSWORD, NO RECORD ID, NO LOCAL PATH AND NO BLOB IS A FIELD.**
/// Replace outcome types never carry corpus identities or sealed payloads — the same
/// absence [`super::sync::LeverSyncOutcome`]'s doc records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverReplaceOutcome {
    /// How many remote records landed (upserted or deleted by tombstone).
    pub applied: usize,
    /// How many in-scope local rows were deleted because their identity is absent
    /// remotely or a tombstone named them.
    pub deleted: usize,
    /// How many legacy coding-session records were skipped (their local rows
    /// preserved).
    pub skipped: usize,
    /// The cursor after the replacement — the snapshot's `base_version`, never
    /// backward.
    pub cursor: i64,
    /// How many snapshot pages were fetched.
    pub pages: usize,
}

/// The ways a Replace is refused, each with its own `kind()` on the wire.
///
/// ⚠ **EVERY VARIANT MAPS TO A FIXED PUBLIC MESSAGE.** The `Display` impls never carry
/// server error bodies, local paths, record ids, parser/SQLite details, vault keys, or
/// sealed bytes. The `{0}` payloads on `SnapshotIncomplete`/`SnapshotInvalid`/
/// `ReplaceConflict`/`Unreachable`/`Seal` are internal-only fixed strings chosen by this
/// file — never forwarded server text. Detailed diagnostics are retained only in
/// redacted internal logs (`debuglog`), never on the IPC wire.
///
/// ⚠ **FIVE OF THE KINDS ARE THE SYNC/ENROLMENT FAMILY'S, VERBATIM, and that is
/// deliberate rather than lazy.** "This device is not paired", "this device has no
/// owner", "lever rejected this credential", "this device has no user" and "the stored
/// vault row is not one this build can read" are the same facts a Replace can hit that
/// a sync pass can, and the panel's advice for each is identical. The kinds that are
/// this command's OWN are `lever_not_enrolled` (shared with the trigger),
/// `lever_snapshot_unsupported`, `lever_snapshot_incomplete`, `lever_snapshot_invalid`,
/// `lever_replace_conflict`, `lever_cursor_ahead`, and the transport arm's own reach.
#[derive(Debug, thiserror::Error)]
pub enum LeverReplaceError {
    /// ⚠ **THE SAME REFUSAL THE TRIGGER'S FIRST CHECK EXISTS FOR.**
    ///
    /// Raised when the vault row says no wrap is stored (`has_vault_key: false`, which
    /// arrives as a **200** and never a 404), when this process holds no key for an
    /// already-enrolled owner after a restart, or when the owner's credential is empty.
    ///
    /// ⚠ WHY A REPLACE IS REFUSED RATHER THAN ALLOWED: neither push route is
    /// vault-gated, so without this check a device could replace a whole corpus having
    /// never wrapped a key, with no warning that recovery will not work — and lever has
    /// no delete verb and no GC, so those rows are permanent.
    #[error("lever replace: this install has not enrolled an encryption password, or this device is locked; enrol a password first if needed, otherwise unlock the vault")]
    NotEnrolled,

    /// This install holds no `lever-device.json`, so there is no server to sync with.
    #[error("lever replace: this device is not paired with a lever deployment, so pair it first")]
    NotPaired,

    /// The stored credential's `owner_hint` is EMPTY — the AAD's user half would be an
    /// empty string, which is fail-closed, and `kdf_salt` is never rotated so the wrap
    /// could not be re-written either.
    #[error("lever replace: this device has no owner on the lever deployment, so it cannot sync (re-pair it)")]
    Ownerless,

    /// Lever rejected the device credential (**401**) — pair again.
    #[error("lever replace: lever rejected this device's credential, so it must pair again")]
    Unauthenticated,

    /// Lever answered **403**: authenticated and correctly scoped but with NO OWNER.
    #[error(
        "lever replace: this device has no user on the lever deployment, so it cannot sync (403)"
    )]
    Forbidden,

    /// The deployment lacks the snapshot endpoint (404 on creation). Replace fails
    /// with upgrade guidance — NEVER a live pull or a cursor-0 replay, which lever
    /// explicitly rejects.
    #[error("lever replace: this lever deployment does not serve the snapshot endpoint; update lever to a version that has it")]
    SnapshotUnsupported,

    /// The snapshot is incomplete or torn (missing page, changed metadata, count or
    /// digest mismatch, out-of-order ordinals, duplicate ids, non-advancing cursor).
    /// Nothing was written; retry only by creating a fresh snapshot.
    ///
    /// ⚠ THE PAYLOAD IS A FIXED INTERNAL STRING, never a forwarded server body.
    #[error("lever replace: the sync snapshot is incomplete or was replaced mid-download")]
    SnapshotIncomplete(String),

    /// A record is invalid: a sealed blob that will not open, an unsupported kind, or
    /// an unresolved portable `space_sync_key`. Nothing was written.
    ///
    /// ⚠ THE PAYLOAD IS A FIXED INTERNAL STRING, never a forwarded server body, path,
    /// record id, or payload-like string.
    #[error("lever replace: the sync snapshot contains an invalid record")]
    SnapshotInvalid(String),

    /// A delete would orphan a non-synced dependent row. Nothing changed.
    ///
    /// ⚠ THE PAYLOAD IS A FIXED INTERNAL STRING naming a table, never a path or id.
    #[error("lever replace: a dependent local record would be orphaned")]
    ReplaceConflict(String),

    /// The stored cursor is greater than the snapshot's `base_version` — the snapshot
    /// is behind the device's position. Nothing changed.
    #[error("lever replace: the stored sync cursor is ahead of the snapshot boundary")]
    CursorAhead,

    /// The stored vault row is not one this build can read: a `kdf_params` with no
    /// usable count, a KDF generation it does not know, or a body it could not
    /// serialise. **ENROLMENT'S OWN KIND, VERBATIM**, because the fact and the fix are
    /// enrolment's.
    ///
    /// ⚠ THE UNDERLYING `SealError` IS NEVER FORWARDED — only its kind reaches the
    /// wire. Detailed diagnostics go to the redacted internal log.
    #[error("lever replace: the stored vault row is not one this build can read")]
    Seal(#[from] crate::lever::sync::seal::SealError),

    /// The pass never completed: the corpus could not be read, a record could not be
    /// opened, or the request did not reach lever.
    ///
    /// ⚠ THE PAYLOAD IS A FIXED INTERNAL STRING, never a forwarded server message,
    /// transport error, parser detail, or SQLite error.
    #[error("lever replace: the replacement did not complete")]
    Unreachable(String),
}

impl LeverReplaceError {
    /// The wire discriminator (the ADR 0063 shape both sibling families set, and the
    /// words the panel's union is written against).
    pub fn kind(&self) -> &'static str {
        match self {
            LeverReplaceError::NotEnrolled => "lever_not_enrolled",
            LeverReplaceError::NotPaired => "lever_not_paired",
            LeverReplaceError::Ownerless => "lever_ownerless",
            LeverReplaceError::Unauthenticated => "lever_enrol_unauthenticated",
            LeverReplaceError::Forbidden => "lever_enrol_forbidden",
            LeverReplaceError::Seal(_) => "lever_enrol_seal",
            LeverReplaceError::SnapshotUnsupported => "lever_snapshot_unsupported",
            LeverReplaceError::SnapshotIncomplete(_) => "lever_snapshot_incomplete",
            LeverReplaceError::SnapshotInvalid(_) => "lever_snapshot_invalid",
            LeverReplaceError::ReplaceConflict(_) => "lever_replace_conflict",
            LeverReplaceError::CursorAhead => "lever_cursor_ahead",
            LeverReplaceError::Unreachable(_) => "lever_unreachable",
        }
    }
}

/// ⚠ NO SERDE DERIVE on [`LeverReplaceError`], and it is load-bearing rather than
/// conventional: Tauri's blanket `From` impl for every serde-encodable error would win
/// over this one and replace the sentence with whatever serde could encode. The
/// hand-written envelope below is what reaches the webview.
impl From<LeverReplaceError> for tauri::ipc::InvokeError {
    fn from(err: LeverReplaceError) -> Self {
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

impl From<ReplaceError> for LeverReplaceError {
    fn from(error: ReplaceError) -> Self {
        // ⚠ DETAILED DIAGNOSTICS GO TO THE REDACTED INTERNAL LOG, never to the wire.
        // The public message is always a fixed string from this file.
        match error {
            ReplaceError::SnapshotUnsupported => LeverReplaceError::SnapshotUnsupported,
            ReplaceError::SnapshotIncomplete(reason) => {
                debuglog::log(&format!(
                    "lever replace: snapshot incomplete (internal detail redacted): {reason}"
                ));
                LeverReplaceError::SnapshotIncomplete(String::new())
            }
            ReplaceError::SnapshotInvalid(reason) => {
                debuglog::log(&format!(
                    "lever replace: snapshot invalid (internal detail redacted): {reason}"
                ));
                LeverReplaceError::SnapshotInvalid(String::new())
            }
            ReplaceError::CursorAhead => LeverReplaceError::CursorAhead,
            ReplaceError::ReplaceConflict(detail) => {
                debuglog::log(&format!(
                    "lever replace: dependent conflict (internal detail redacted): {detail}"
                ));
                LeverReplaceError::ReplaceConflict(String::new())
            }
            ReplaceError::Storage(db_error) => {
                debuglog::log(&format!(
                    "lever replace: storage failure (internal detail redacted): {db_error}"
                ));
                LeverReplaceError::Unreachable(String::new())
            }
            ReplaceError::Transport(reason) => {
                debuglog::log(&format!(
                    "lever replace: transport failure (internal detail redacted): {reason}"
                ));
                LeverReplaceError::Unreachable(String::new())
            }
            ReplaceError::Server(LeverError::Unauthenticated { .. }) => {
                LeverReplaceError::Unauthenticated
            }
            ReplaceError::Server(LeverError::Forbidden { .. }) => LeverReplaceError::Forbidden,
            ReplaceError::Server(LeverError::SnapshotUnsupported { .. }) => {
                LeverReplaceError::SnapshotUnsupported
            }
            ReplaceError::Server(LeverError::SnapshotNotFound { .. }) => {
                LeverReplaceError::SnapshotIncomplete(String::new())
            }
            ReplaceError::Server(other) => {
                // The server error body, transport detail, or parser message is NEVER
                // forwarded. Only a fixed category name goes to the internal log.
                let category = match other {
                    LeverError::Transport(_) => "transport",
                    LeverError::MalformedBody(_) => "malformed response",
                    LeverError::SnapshotNotFound { .. } => "snapshot not found",
                    LeverError::SnapshotUnsupported { .. } => "snapshot unsupported",
                    _ => "server response",
                };
                debuglog::log(&format!(
                    "lever replace: server failure ({category}), detail redacted"
                ));
                LeverReplaceError::Unreachable(String::new())
            }
        }
    }
}

impl From<LeverEnrolError> for LeverReplaceError {
    /// THE ENROLMENT FAMILY'S REFUSALS, forwarded with their own kinds so a reader of
    /// `require_credential`'s answer does not have to know which family raised it.
    ///
    /// ⚠ DETAILED DIAGNOSTICS GO TO THE REDACTED INTERNAL LOG, never to the wire.
    fn from(error: LeverEnrolError) -> Self {
        match error {
            LeverEnrolError::NotPaired => LeverReplaceError::NotPaired,
            LeverEnrolError::Ownerless => LeverReplaceError::Ownerless,
            LeverEnrolError::Seal(error) => {
                debuglog::log(&format!(
                    "lever replace: vault row unreadable (internal detail redacted): {error}"
                ));
                LeverReplaceError::Seal(error)
            }
            LeverEnrolError::Unauthenticated => LeverReplaceError::Unauthenticated,
            LeverEnrolError::Forbidden => LeverReplaceError::Forbidden,
            other => {
                debuglog::log(&format!(
                    "lever replace: enrolment failure (internal detail redacted): {other}"
                ));
                LeverReplaceError::Unreachable(String::new())
            }
        }
    }
}

// ── the driver seam ──────────────────────────────────────────────────────────

/// The one thing a Replace needs that this file does not own: the runtime, the client
/// and the engine, all three reached from a credential dir and a database.
///
/// A TRAIT because `tauri::State` cannot be constructed outside a running app, so a
/// command that reached the engine directly could only be driven through
/// `src-tauri/tests/ipc.rs`'s harness — which declares its OWN handler list and so
/// cannot prove `lib.rs` registers this command. [`ReplaceHttpDriver`] is the
/// production implementation and `replace_now_body`'s tests install their own.
pub trait ReplaceDriver: Send + Sync + 'static {
    /// Run ONE Replace pass over `credential_dir`'s deployment and `db`'s corpus.
    ///
    /// ⚠ **THE VAULT KEY DOES NOT CROSS THIS BOUNDARY, and that is the design rather
    /// than an omission.** The production implementation reads it out of the session
    /// store itself; a test's own implementation never has one.
    fn run(
        &self,
        credential_dir: &std::path::Path,
        db: &Db,
    ) -> Result<LeverReplaceOutcome, LeverReplaceError>;
}

/// THE PRODUCTION DRIVER: read the credential, read the row, take the key out of the
/// session store, and run ONE Replace over a real client and a real engine.
///
/// ⚠ **THE RUNTIME QUESTION IS ANSWERED HERE.** Tauri runs async commands on its own
/// Tokio runtime, and Tokio's blocking pool also enters a runtime context. Calling
/// `block_on` on either caller thread panics, so the driver builds and drives its runtime
/// on a dedicated, scoped OS thread. A worker panic is returned as `lever_unreachable`
/// rather than terminating the IPC task without a response.
pub struct ReplaceHttpDriver {
    sink: Arc<dyn SyncEventSink>,
}

impl Default for ReplaceHttpDriver {
    fn default() -> Self {
        Self {
            sink: Arc::new(NoopSyncEventSink),
        }
    }
}

impl ReplaceHttpDriver {
    pub fn with_sink(sink: Arc<dyn SyncEventSink>) -> Self {
        Self { sink }
    }
}

impl ReplaceDriver for ReplaceHttpDriver {
    fn run(
        &self,
        credential_dir: &std::path::Path,
        db: &Db,
    ) -> Result<LeverReplaceOutcome, LeverReplaceError> {
        // ⚠ THE OWNER IS READ HERE AND NOT IN THE BODY, because the body's step (2)
        // has to decide whether a wrap is stored before a key can even be looked for,
        // and the owner is the key it is looked up under. The credential is read ONCE
        // and reused below for the client.
        let owner = require_credential(credential_dir)?;
        // ⚠ THE KEY COMES OUT OF THE SESSION STORE AND GOES STRAIGHT INTO THE ENGINE.
        // It is not logged, not stored further, not in the outcome, and not in a local
        // variable this function's caller can see.
        let vault_key = take_vault_key(&owner.owner_hint).ok_or_else(|| {
            debuglog::log(
                "lever replace: REFUSED — this process holds no vault key for the owner, which is \
                 what a restart looks like; unlock the already-enrolled vault, or enrol first \
                 if this account has no wrapped key",
            );
            LeverReplaceError::NotEnrolled
        })?;
        let client = run::client_for(&owner).ok_or(LeverReplaceError::NotPaired)?;
        // Tauri runs this command on a Tokio worker, and Tokio's blocking pool also
        // enters a runtime context. Build and drive the runtime on a dedicated OS
        // thread rather than calling `block_on` on either caller thread.
        let outcome = std::thread::scope(|scope| {
            let worker = std::thread::Builder::new()
                .name("lever-replace".into())
                .spawn_scoped(scope, || {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|_| {
                            LeverReplaceError::Unreachable(
                                "no runtime could be built for the replacement".into(),
                            )
                        })?;
                    runtime.block_on(async {
                        replace_corpus(db, &client, &owner.owner_hint, vault_key)
                            .await
                            .map_err(LeverReplaceError::from)
                    })
                })
                .map_err(|_| {
                    LeverReplaceError::Unreachable(
                        "no thread could be spawned to run the replacement".into(),
                    )
                })?;
            worker.join().map_err(|_| {
                LeverReplaceError::Unreachable("the replacement thread failed".into())
            })?
        })?;
        if let Some(event) = outcome.applied_event.clone() {
            self.sink.emit_applied(event);
        }
        // ⚠ THE ONE LINE THIS FILE WRITES ABOUT A REPLACE. It carries the COUNTS and
        // NOT the key, the blob, the password, a single record id or a local path.
        debuglog::log(&format!(
            "lever replace: ran — applied {}, deleted {}, skipped {} over {} page(s), cursor {}",
            outcome.applied, outcome.deleted, outcome.skipped, outcome.pages, outcome.cursor
        ));
        Ok(LeverReplaceOutcome {
            applied: outcome.applied,
            deleted: outcome.deleted,
            skipped: outcome.skipped,
            cursor: outcome.cursor,
            pages: outcome.pages,
        })
    }
}

// ── the command ──────────────────────────────────────────────────────────────

/// Replace the in-scope synced corpus from one complete Lever snapshot.
///
/// ⚠ **THIS COMMAND IS DESTRUCTIVE AND CONFIRMATION-ONLY.** The renderer's dialog is
/// the only door to it: it names the seven synced domains, warns that in-scope unsynced
/// edits and local-only synced rows will be discarded, and states "No backup is created.
/// This cannot be undone." There is no mode argument, no shortcut and no retry — a
/// refusal leaves the corpus unchanged.
///
/// ⚠ **THE UNWRAPPED KEY IS IN THIS PROCESS'S MEMORY AND NOWHERE ELSE, so a restart
/// locks the vault.** [`lever_enrol`] holds the key it sealed for the life of the
/// process; this command reads it from there through [`take_vault_key`], keyed on the
/// lever user id, and NEVER writes it to disk. Until the key is held, this command
/// refuses with `lever_not_enrolled`.
///
/// ⚠ **REPLACE PUSHES NOTHING AND PROMISES NOTHING.** It does not delete server
/// records, create server tombstones, or promise that other PCs cannot later resurrect
/// removed records. No backup is created and this cannot be undone.
#[tauri::command]
pub async fn lever_replace_corpus(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<LeverCredentialDir>>,
    db: tauri::State<'_, Arc<Db>>,
) -> Result<LeverReplaceOutcome, LeverReplaceError> {
    // THE DIR AND THE DATABASE FROM MANAGED STATE, on `lib.rs`'s rule that the on-disk
    // dirs are resolved ONCE in `setup()`.
    let credential_dir = state.0.clone();
    let db = db.inner().clone();
    // Use the repository's Tauri runtime wrapper rather than `tokio::task::spawn_blocking`.
    // ReplaceHttpDriver builds and drives its runtime on a dedicated OS thread, so its
    // `block_on` does not panic even though Tokio's blocking-pool context is a runtime
    // context.
    tauri::async_runtime::spawn_blocking(move || {
        replace_now_body(&credential_dir, &db, |credential_dir, db| {
            ReplaceHttpDriver::with_sink(crate::lever::sync::events::tauri_sink(&app))
                .run(credential_dir, db)
        })
    })
    .await
    .map_err(|_| LeverReplaceError::Unreachable("the replacement task failed".into()))?
}

/// THE BODY, with the credential dir, the database and the seam taken directly — the
/// shape `sync_now_body` uses, for the reason it gives: `tauri::State` cannot be
/// constructed outside a running app, so a wrapper taking it could only be driven
/// through `src-tauri/tests/ipc.rs`'s harness.
///
/// ⚠ **AND THE VAULT ROW IS REACHED THROUGH THE ENROLMENT FAMILY'S [`Vaulter`] SLOT,
/// NOT RE-INVENTED HERE**: the same `GET /v1/sync/vault` route the enrolment command
/// reads, through the same trait. A second spelling of "does this user have a wrap"
/// would be a second thing to keep in step with lever's absence contract.
pub fn replace_now_body(
    credential_dir: &std::path::Path,
    _db: &Db,
    run_replace: impl FnOnce(&std::path::Path, &Db) -> Result<LeverReplaceOutcome, LeverReplaceError>,
) -> Result<LeverReplaceOutcome, LeverReplaceError> {
    // (1) THE CREDENTIAL AND ITS OWNER. `require_credential` is the enrolment
    // command's own reader, so the two empty states are answered with the same two
    // sentences the panel already renders for enrolment.
    let owner = require_credential(credential_dir)?;

    // (2) ⚠ THE ENROLMENT CHECK, and it is the check the residue report exists for.
    //
    // ⚠ **THE ROW IS READ FIRST, AND UNCONDITIONALLY:** a held key proves an enrolment
    // happened in THIS PROCESS, not that the row is readable by this build. A row whose
    // KDF generation moved under an old key is exactly the state the skip would let
    // through, and it is the state that produces a corpus no device can open. The cost
    // is one `GET` per Replace.
    let read = read_vault_row(credential_dir, &owner)?;
    if !read.has_vault_key {
        debuglog::log(
            "lever replace: REFUSED — the vault row carries no wrapped key, so this install has \
             never enrolled an encryption password (a 200 with `has_vault_key: false`, never a \
             404); replacing now would overwrite a corpus that recovery cannot open",
        );
        return Err(LeverReplaceError::NotEnrolled);
    }
    // ⚠ THE GENERATION IS CHECKED HERE TOO, not merely the flag: a row whose KDF
    // generation this build does not know cannot be read at all.
    vault_inputs_from(&read).map_err(|error| {
        debuglog::log(&format!(
            "lever replace: REFUSED — the vault row's KDF generation is not one this build can \
             read: {error}"
        ));
        LeverReplaceError::Seal(error)
    })?;

    // (3) ⚠ THE SESSION KEY, and `false` here is the LOCKED state after a restart: the
    // row says a wrap is stored and this process holds nothing, because a key lives in
    // memory only (ADR 0149). The kind is the SAME as the row's refusal for wire
    // compatibility; the log line and panel distinguish unlock from first-time enrolment.
    if take_vault_key(&owner.owner_hint).is_none() {
        debuglog::log(
            "lever replace: REFUSED — this process holds no vault key for the owner, which is what \
             a restart looks like; unlock the already-enrolled vault, or enrol first if this \
             account has no wrapped key",
        );
        return Err(LeverReplaceError::NotEnrolled);
    }

    // (4) THE REPLACE. ⚠ THE KEY NEVER COMES THROUGH HERE: the driver reads it out of
    // the session store itself, so this file's stack never holds one past the engine's
    // argument list.
    run_replace(credential_dir, _db)
}

/// `GET /v1/sync/vault`, through the installed vaulter.
///
/// ⚠ **A MISS IS A 200 WITH `has_vault_key: false`, NEVER A 404** — so there is no
/// "row not found" branch here and none is needed.
fn read_vault_row(
    credential_dir: &std::path::Path,
    credential: &store::LeverCredential,
) -> Result<VaultRead, LeverReplaceError> {
    let vaulter = installed_vaulter().ok_or_else(|| {
        debuglog::log(
            "lever replace: REFUSED — no vaulter is registered (this build's setup() did not \
             install one)",
        );
        LeverReplaceError::NotPaired
    })?;
    vaulter
        .read_vault(credential_dir, credential)
        .map_err(LeverReplaceError::from)
}
