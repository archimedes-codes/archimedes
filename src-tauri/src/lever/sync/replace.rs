//! The REPLACE ORCHESTRATION: fetch → stage → validate → replace, in that order.
//!
//! WHY THIS IS A SEPARATE MODULE AND NOT A `Trigger::Replace` ARM. Replace is a
//! DESTRUCTIVE, confirmation-only operation with its own outcome and error mapping.
//! The ordinary Seed/Cycle/Pull runner (`run_once`) keeps its five-key public outcome
//! contract and its three passes; Replace is a fourth pass that lives beside it, not
//! inside it. Adding `Trigger::Replace` to the runner would:
//!
//! - change the public `SyncOutcome` serialization (the five-key contract is pinned
//!   by `run.rs`'s `sync_outcome_keeps_its_five_serialized_keys`);
//! - blur the confirmation-only semantics (Replace discards in-scope unsynced edits);
//! - mix a destructive operation into the ordinary sync loop.
//!
//! So Replace has its own entry point, [`replace_corpus`], which acquires the SAME
//! `Db` sync-pass gate as `run_once` (so no two corpus passes can overlap through any
//! production caller), then:
//!
//! 1. **Fetches, stages and validates** the complete snapshot through Task 3's
//!    [`fetch_and_stage_snapshot`] — NO local write occurs until every page, the
//!    count, the digest, and every sealed record validate.
//! 2. **Opens every staged record** through `open_payload` and builds the
//!    [`ReplaceRecord`] list the storage transaction consumes. Legacy
//!    session/message/native records are skipped; any unresolved portable
//!    `space_sync_key` fails with `lever_snapshot_invalid` before any write.
//! 3. **Calls one storage replacement transaction** (`Db::replace_corpus`), which
//!    upserts every remote record remote-wins, deletes in-scope local rows absent
//!    remotely (guarded by dependent references), reconciles dirty/parked state, and
//!    advances the cursor forward-only to `base_version` — all in ONE transaction.
//! 4. **Emits the applied event AFTER COMMIT ONLY**, with the affected Spaces and
//!    task/workflow flags.
//!
//! ⚠ **REPLACE PUSHES NOTHING.** There is no `take_dirty_entries`, no seal/push and
//! no `push_records` path here. Replace is a point-in-time local operation: it does
//! not delete server records, create server tombstones, or promise that other PCs
//! cannot later resurrect removed records.

use crate::lever::client::http::LeverClient;
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::schema::RecordKind;
use crate::storage::{Db, ReplaceConflict, ReplaceRecord};

use super::events::LeverSyncApplied;
use super::seal::open_payload;
use super::snapshot::{fetch_and_stage_snapshot, SnapshotError, StagedSnapshot};
use super::SyncError;

/// What ONE Replace pass did.
///
/// ⚠ **NO VAULT KEY, NO PASSWORD, NO RECORD ID AND NO BLOB IS A FIELD.** Replace
/// outcome types never carry corpus identities or sealed payloads — the same rule
/// [`super::run::SyncOutcome`]'s doc states.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceOutcome {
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
    /// How many snapshot pages were fetched (the staging layer's page count).
    pub pages: usize,
    /// The internal UI refresh payload. Emitted AFTER COMMIT ONLY.
    #[serde(skip)]
    pub applied_event: Option<LeverSyncApplied>,
}

/// What went wrong during a Replace pass.
///
/// The variants map onto the plan's explicit wire kinds:
/// `lever_snapshot_unsupported`, `lever_snapshot_incomplete`, `lever_snapshot_invalid`,
/// `lever_replace_conflict`, and `lever_cursor_ahead`.
#[derive(Debug, thiserror::Error)]
pub enum ReplaceError {
    /// The deployment lacks the snapshot endpoint (404 on creation). Replace fails
    /// with upgrade guidance — NEVER a live pull or a cursor-0 replay.
    #[error("this lever deployment does not serve the snapshot endpoint; update lever")]
    SnapshotUnsupported,

    /// The snapshot is incomplete or torn (missing page, changed metadata, count or
    /// digest mismatch, out-of-order ordinals, duplicate ids, non-advancing cursor).
    #[error("the sync snapshot is incomplete or was replaced mid-download: {0}")]
    SnapshotIncomplete(String),

    /// A record is invalid: a sealed blob that will not open, an unsupported kind, or
    /// an unresolved portable `space_sync_key`. Nothing was written.
    #[error("the sync snapshot contains an invalid record: {0}")]
    SnapshotInvalid(String),

    /// The stored cursor is greater than the snapshot's `base_version` — the
    /// snapshot is behind the device's position. Nothing changed.
    #[error("the stored sync cursor is ahead of the snapshot boundary")]
    CursorAhead,

    /// A delete would orphan a non-synced dependent row. Nothing changed.
    #[error("a dependent local record would be orphaned: {0}")]
    ReplaceConflict(String),

    /// A storage failure inside the replacement transaction. Rolled back.
    #[error("the replacement transaction failed: {0}")]
    Storage(#[from] crate::storage::DbError),

    /// Every other engine error (server transport, seal, board).
    #[error("lever refused or failed the request: {0}")]
    Server(#[from] crate::lever::client::types::LeverError),
}

impl From<SnapshotError> for ReplaceError {
    fn from(error: SnapshotError) -> Self {
        match error {
            SnapshotError::Unsupported(_) => ReplaceError::SnapshotUnsupported,
            SnapshotError::Incomplete(reason) => ReplaceError::SnapshotIncomplete(reason),
            SnapshotError::Invalid(reason) => ReplaceError::SnapshotInvalid(reason),
            SnapshotError::Transport(reason) => {
                ReplaceError::SnapshotIncomplete(format!("transport: {reason}"))
            }
        }
    }
}

impl From<ReplaceConflict> for ReplaceError {
    fn from(error: ReplaceConflict) -> Self {
        match error {
            ReplaceConflict::CursorAhead { .. } => ReplaceError::CursorAhead,
            ReplaceConflict::Dependent { table, .. } => {
                ReplaceError::ReplaceConflict(format!("dependent table `{table}`"))
            }
            ReplaceConflict::UnresolvedSpace { count } => ReplaceError::SnapshotInvalid(format!(
                "{count} portable Space sync key(s) could not be resolved to a local Space"
            )),
            ReplaceConflict::Storage(db_error) => ReplaceError::Storage(db_error),
        }
    }
}

/// One Replace pass over `db`, talking to `client`, as `user_id`, sealing under
/// `vault_key`.
///
/// ⚠ **THE SYNC-PASS GATE IS ACQUIRED HERE AND HELD FOR THE COMPLETE PASS** — the same
/// gate `run_once` uses, so Replace cannot overlap a Seed/Cycle/Pull through any
/// production caller. The guard is a `tokio::sync::MutexGuard` (which IS `Send`), safe
/// to hold across the pass's network awaits; the SQLite connection mutex is NEVER held
/// across an await.
///
/// ⚠ **NO LOCAL WRITE OCCURS UNTIL THE SNAPSHOT VALIDATES.** The fetch/stage/validate
/// step runs to completion before `Db::replace_corpus` is called. Every error path
/// leaves the local database untouched.
pub async fn replace_corpus(
    db: &Db,
    client: &LeverClient,
    user_id: &str,
    vault_key: [u8; VAULT_KEY_SIZE],
) -> Result<ReplaceOutcome, ReplaceError> {
    // (0) ACQUIRE THE SYNC-PASS GATE for the complete fetch/stage/replace sequence.
    let _pass_guard = db.sync_pass_gate().lock().await;

    // (1) FETCH, STAGE AND VALIDATE the complete snapshot. No local write yet.
    let staged = fetch_and_stage_snapshot(client, &vault_key, user_id).await?;

    // (2) OPEN EVERY STAGED RECORD and build the replacement list. Legacy
    // coding-session records are skipped; an unresolved portable key has already
    // failed in the staging layer's validation pass.
    let mut records: Vec<ReplaceRecord> = Vec::with_capacity(staged.records.len());
    let mut pages = 0usize;
    for staged_record in &staged.records {
        pages += 1;
        let blob = std::fs::read(&staged_record.staged_path).map_err(|e| {
            ReplaceError::SnapshotIncomplete(format!("could not read a staged record: {e}"))
        })?;
        let opened = open_payload(user_id, &staged_record.record_id, &vault_key, &blob)
            .map_err(|e| ReplaceError::SnapshotInvalid(e.to_string()))?;
        // Legacy coding-session records are skipped and their local rows preserved.
        if matches!(
            opened.kind,
            RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage
        ) {
            continue;
        }
        let deleted = opened
            .row
            .get("deleted")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let cells = match opened.row.as_object() {
            Some(map) => map
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
            None => {
                return Err(ReplaceError::SnapshotInvalid(
                    "the envelope's `row` is not an object".to_string(),
                ))
            }
        };
        records.push(ReplaceRecord {
            record_id: staged_record.record_id.clone(),
            kind: opened.kind,
            cells,
            deleted,
        });
    }

    // (3) ONE STORAGE REPLACEMENT TRANSACTION. Remote-wins upserts, guarded deletes,
    // dirty/parked reconciliation and the forward-only cursor advance — all atomic.
    let storage_outcome = db.replace_corpus(user_id, staged.base_version, records)?;

    // (4) EMIT THE APPLIED EVENT AFTER COMMIT ONLY.
    let applied_event = if storage_outcome.applied > 0 || storage_outcome.deleted > 0 {
        Some(LeverSyncApplied {
            space_paths: storage_outcome.affected_spaces.clone(),
            tasks: storage_outcome.tasks_changed,
            workflows: storage_outcome.workflows_changed,
        })
    } else {
        None
    };

    Ok(ReplaceOutcome {
        applied: storage_outcome.applied,
        deleted: storage_outcome.deleted,
        skipped: storage_outcome.skipped,
        cursor: storage_outcome.cursor,
        pages,
        applied_event,
    })
}

/// Keep `StagedSnapshot` referenced: the orchestration consumes it but the type's
/// fields are private to the staging layer.
#[allow(dead_code)]
fn _staged_snapshot_pin(_: &StagedSnapshot) {}

/// Keep `SyncError` referenced: the orchestration's error type is `ReplaceError`,
/// which is deliberately separate from the ordinary runner's `SyncError`.
#[allow(dead_code)]
fn _sync_error_pin(_: SyncError) {}
