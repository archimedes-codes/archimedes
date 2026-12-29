//! The TOTAL-SYNC ENGINE: one install's corpus, one device credential, one vault key.
//!
//! This file is the BARREL; the SIX subjects it is split over are [`seal`], [`batch`],
//! [`cursor`], [`walk`], [`apply`] and [`engine`], each named after the thing it decides.
//! [`apply`] is the newest and the one that closes the unit's largest hole: a pull used
//! to download the corpus, advance the cursor and discard every record, because
//! `open_payload` had zero non-test callers.
//! The split is the one ADR 0147's Consequences name for this layer and the in-repo
//! worked example is `storage/db/` — and it happened because a single file holding all
//! five broke the 800-code-line ratchet with its tests counted in, which
//! `scripts/check-file-size.sh` does on purpose: a cut-at-`#[cfg(test)]` ratchet can be
//! satisfied by MOVING code into the test module, and nothing real changes.
//!
//! Three things about the whole unit are worth stating here, because each is a rule a
//! sibling could break without reddening its own file:
//!
//! 1. **The corpus READ is 6a's, not this unit's.** Every row here arrives as a `SyncRow`
//!    — already raw, already keyset-paged, already filtered by `sessions.is_subagent = 0`.
//!    Neither v1 exclusion is re-implemented. ⚠ **AND THAT FILTER IS NOT ONE CLAUSE IN ONE
//!    READ**: `is_subagent` lives on `sessions`, while the two transcript tables key their
//!    rows by `session_id` and carry no session kind, so the `sessions` read's own filter
//!    reaches a subagent's SESSION ROW and none of its TRANSCRIPT ROWS. Both transcript
//!    read-alls therefore filter through
//!    `session_id IN (SELECT id FROM sessions WHERE is_subagent = 0)` themselves — see
//!    `storage::db::messages`, whose docs state why filtering `sessions` alone is not
//!    enough. And there is no mail surface to exclude: no `mail.db` and no `mail_sidecar`
//!    code path exists in this repo, the email surface having been stripped in `fdbfae96`,
//!    so a mail filter here would filter nothing.
//! 2. **The vault route is READ-ONLY for v1, and the wrap is now SPECIFIED.**
//!    [`vault_wrap_request`] builds the body a `PUT /v1/sync/vault` would send — a
//!    RANDOM vault key sealed under a password-derived key, ADR 0149 — and
//!    [`vault_unwrap`] reads one back, and NOTHING SENDS IT: the `PUT` belongs to the
//!    enrolment command that also has to store the key it sealed.
//! 3. **The cursor is echoed and never computed**, and the one comparison in the unit —
//!    [`is_caught_up_echo`] — refuses a rewind rather than performing one. See
//!    [`cursor`]'s doc for lever's `4fe8eb0`.
//! 4. **A pull hands each page to its caller AS IT LANDS**, and the caller applies it
//!    before the page's cursor is persisted — [`SyncEngine::pull_pages`]'s ordering rule,
//!    and the reason [`PullSummary`] carries no records. [`apply::apply_pulled`] is the
//!    write-back: kind order (parents before children), the park for a missing parent,
//!    and the never-write column list that keeps a pull from moving a local board.
//!
//! ⚠ THE TEST TREE IS INLINE AND NOT A `sync/tests/` MIRROR, and the reason is ADR
//! 0147's own Consequences: this feature has no `tests/` tree by decision, because a
//! shared `tests/mod.rs` would be the one file every wave's siblings had to edit. ADR
//! 0113's mirror rule governs a SPLIT unit's test tree; here the split is of PRODUCTION
//! code inside one module, so each subject's tests live in that subject's file and the
//! barrel carries none.

pub mod apply;
pub mod batch;
pub mod cursor;
pub mod dirty_cells;
pub mod engine;
pub mod events;
// THE PULL-ONLY PASS (Task 2's remediation): `SyncEngine::pull_once` and the per-page
// apply-into-cycle callback it shares with the cycle's pull half live in this sibling,
// not in `engine.rs` — a subject of its own on ADR 0113's rule, and the reason
// `engine.rs` fits its baseline with its inline tests counted in.
pub mod pull;
// THE TRIGGER (Task 5): which pass runs, in what order, and with which key. A sibling
// rather than more lines in this barrel, on the size rule this file's own header states
// for the other six subjects.
pub mod push;
pub mod replace;
pub mod run;
pub mod seal;
pub mod snapshot;
pub mod walk;

use crate::lever::client::types::{LeverError, PushRecord};
use crate::storage::{BoardError, DbError};

// The unit's public face is the siblings', re-exported so a caller names
// `lever::sync::PushBatch` and not the path that happens to declare it.
pub use apply::{apply_pulled, rfc3339_to_epoch_millis, ApplyOutcome};
pub use batch::{PushBatch, SealedRecord, DEFAULT_PUSH_BUDGET, PUSH_MAX_BYTES, PUSH_MAX_RECORDS};
pub use cursor::{
    is_caught_up_echo, Page, PullSummary, DEFAULT_PULL_LIMIT_BYTES, PULL_MAX_LIMIT_BYTES,
};
pub use engine::{SyncCycle, SyncEngine};
pub use events::{
    LeverSyncApplied, NoopSyncEventSink, SyncEventSink, TauriSyncEventSink,
    LEVER_SYNC_APPLIED_EVENT,
};
// THE TRIGGER'S OWN FACE, re-exported so a caller names `lever::sync::run_once` and not
// the path that happens to declare it — the rule this barrel already states for its six
// subjects.
pub use replace::{replace_corpus, ReplaceError, ReplaceOutcome};
pub use run::{client_for, run_once, SyncOutcome, Trigger};
pub use seal::{
    fresh_nonce, iterations_of, open_payload, vault_inputs, vault_put_request, vault_unwrap,
    vault_unwrap_inputs, vault_wrap_request, CorpusRow, OpenedRecord, SealError, VaultInputs,
    SUPPORTED_KDF_VERSION,
};

/// How many rows ONE page of the corpus read-all holds — 6a's `LEVER_SYNC_PAGE_ROWS`,
/// named here because it is 6a's figure and not this unit's to choose. `pub(super)`:
/// nothing outside this module may set it.
pub(super) const CORPUS_PAGE_ROWS: i64 = 2_000;

/// What went wrong in the engine.
///
/// The barrel owns it rather than a sibling, because every sibling raises it and none of
/// them owns it: the three arms that are NOT lever statuses are the ones a reader acts on
/// — a corpus that cannot be read is a local fault, a refusal is the payload convention
/// doing its job, and an over-long record id is data lever would 400.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    /// A read of `archimedes.db` failed — the corpus could not be walked.
    #[error("the corpus could not be read: {0}")]
    Db(#[from] DbError),
    /// A Board-side failure. Nothing in the engine writes a row; this arm exists so a
    /// caller that seals a row it just wrote gets one error type either way.
    #[error("the board write failed: {0}")]
    Board(#[from] BoardError),
    /// Every route call, with lever's status inside it.
    #[error("lever refused or failed the request: {0}")]
    Server(#[from] LeverError),
    /// A record could not be sealed or read back, and the reason is one of four.
    #[error("the record could not be sealed or read: {0}")]
    Seal(#[from] SealError),
}

/// The wire form of a batch: [`SealedRecord`] is the byte count the batcher measures and
/// [`PushRecord`] is what the client sends, and the conversion between them is the same
/// one call at every flush site.
pub(super) fn into_push_records(records: Vec<SealedRecord>) -> Vec<PushRecord> {
    records.into_iter().map(Into::into).collect()
}

/// Wall-clock milliseconds, the unit every `*_at` column in `archimedes.db` uses.
pub(super) fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
#[path = "sync/tests/sync_trigger.rs"]
mod sync_trigger_tests;

// THE SNAPSHOT CLIENT AND STAGING LAYER'S TESTS (Task 3) LIVE IN `sync/tests/snapshot.rs`,
// attached by the `#[path]` below — the same shape `seal.rs` and `engine.rs` use for
// subjects that crossed the file-size gate. The subject is the one this file decides: a
// complete, authentic, valid snapshot staged to temporary files, with every error path
// leaving local state untouched.
#[cfg(test)]
#[path = "sync/tests/snapshot.rs"]
mod snapshot_tests;

#[cfg(test)]
#[path = "sync/tests/snapshot_review3.rs"]
mod snapshot_review3_tests;

// THE REPLACE ORCHESTRATION'S TESTS (Task 4) LIVE IN `sync/tests/replace.rs`, attached
// by the `#[path]` below — the same shape the snapshot tests use. The subject is the
// one this file decides: fetch → stage → validate → replace, with NO push and NO local
// write before the snapshot validates.
#[cfg(test)]
#[path = "sync/tests/replace.rs"]
mod replace_tests;

#[cfg(test)]
#[path = "sync/tests/replace_review2.rs"]
mod replace_review2_tests;
