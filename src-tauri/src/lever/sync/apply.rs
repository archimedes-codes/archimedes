//! The WRITE-BACK: a pulled record becomes a row in this machine's corpus.
//!
//! Coding sessions (`Session`, `Message`, `NativeMessage`) are machine-local and are
//! NEVER written from a pull: `is_synced_kind` answers `false` for them and
//! `apply_pulled` counts such records and tombstones as `skipped`, acknowledging any
//! legacy `lever_dirty` row so old queues drain instead of wedging. The variants stay
//! in `RecordKind` so historical Lever blobs remain deserializable.
//!
//! This is the defect the pull had and this file closes: `open_payload` →
//! [`OpenedRecord`] had ZERO non-test callers, so a pull downloaded the corpus,
//! advanced the cursor, and threw every record away — permanently, because the pull
//! is forward-only and the cursor had already moved past them.
//!
//! ⚠ THE ORDER IS **KIND** ORDER AND NOT SERVER VERSION ORDER: `stages` → `tasks` →
//! `task_artifacts`. The constraint is real and not a preference: `create_task` ERRORS
//! on an absent `stage_slug`, and `task_artifacts` keys on a `task_id` that must exist.
//! Sorting by version would put a child before its parent and every such record would
//! be a constraint error.
//!
//! ⚠ A RECORD WHOSE PARENT IS MISSING IS PARKED, NOT REFUSED AND NOT DROPPED. The pull
//! is strictly forward-only (`pull_pages` persists `next_cursor` on `Ok`), so a record
//! parked during cycle N is never re-requested by cycle N+1 — "left for a later cycle"
//! with nowhere to live is the same permanent loss as dropping it, which is why
//! `lever_parked` exists at all. The drain runs FIRST on every cycle, before the dirty
//! set is touched, and each parked row's SEALED blob is re-opened and handed back
//! through this same path.
//!
//! ⚠ THE PARK HOLDS THE SEALED BLOB AND NEVER AN [`OpenedRecord`]. Re-sealing would
//! rebuild the AAD from a DIFFERENT `record_id` and store a row that authenticates
//! under an id the server never saw — undecryptable by the only reader that can read
//! it. The blob travels verbatim and is re-opened on the drain.
//!
//! THE CONFLICT RULE IS DECISION 3, and it applies to TWO KINDS ONLY. `tasks` and
//! `task_artifacts` have `updated_at` on both sides, so lever's RFC 3339 stamp is
//! parsed into epoch millis and compared: an OLDER pull keeps the local row, appends
//! to `conflicts`, and marks the local version dirty so it goes back out. `stages`
//! carries NEITHER `created_at` nor `updated_at`, so it is last-write-wins with NO
//! conflict entry, and that is a fact about the columns rather than a policy choice.
//! See [`rfc3339_to_epoch_millis`] for the parse's failure arm, which is stated there
//! and is the difference between "no conflict" and "every local edit conflicts
//! forever".

use base64::Engine as _;

use crate::lever::client::types::PulledRecord;
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::schema::RecordKind;
use crate::storage::{ApplyWrite, Db, LeverDirtyEntry};

use super::events::LeverSyncApplied;
use super::seal::{open_payload, SealError};
use super::SyncError;

/// Whether `kind` belongs to the synced corpus — `SpaceConfig`, `Stage`,
/// `WorkflowAction`, `WorkflowEdge`, `Task`, `TaskArtifact`.
///
/// Coding sessions (`Session`, `Message`, `NativeMessage`) are machine-local and are
/// never synced. The variants remain in `RecordKind` so historical Lever blobs stay
/// deserializable; `apply_pulled` skips and acknowledges them instead of writing.
pub(super) const fn is_synced_kind(kind: RecordKind) -> bool {
    matches!(
        kind,
        RecordKind::Stage
            | RecordKind::WorkflowAction
            | RecordKind::WorkflowEdge
            | RecordKind::Task
            | RecordKind::TaskArtifact
            | RecordKind::SpaceConfig
            | RecordKind::RemoteTaskSession
    )
}

/// How one batch of pulled records landed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplyOutcome {
    /// Records that reached a corpus table.
    pub applied: usize,
    /// TOMBSTONES WHOSE DELETE LANDED, their ids listed in [`Self::deleted_records`].
    ///
    /// ⚠ A SEPARATE COUNTER AND NOT A SECOND `applied`, because the two are different
    /// facts and a caller reports them differently: a delete writes no row, and its id
    /// has to be kept out of the set that landed (see `apply_pulled`'s `landed` block).
    ///
    /// AND A TOMBSTONE IS NEVER "NOTHING TO DO" — the difference is a resurrection.
    /// lever has no delete verb, so a delete travels as a record whose payload says so
    /// (ADR 0147 §4), and a pull that only OBSERVED one left the row here, in the dirty
    /// queue, to be pushed back under its original `record_id` on the next cycle. A
    /// tombstone that acted on NOTHING is `refused`, so the residue is visible rather
    /// than silently undone.
    pub deleted: usize,
    /// The record ids whose local row a tombstone DELETED.
    ///
    /// Kept apart from the counts for one reason: `apply_pulled` clears `lever_dirty` for
    /// everything it LANDED, and a delete's row is already GONE — there is no local
    /// version to push and nothing to acknowledge.
    pub deleted_records: Vec<String>,
    /// Records that are not new rows and not deletes: a row whose parent is not here
    /// yet, which is therefore PARKED rather than refused.
    pub skipped: usize,
    /// Records this build could not read: an unknown `envelope.v` (ADR 0147 §3 —
    /// refused, never guessed), a blob that will not open, or a row whose shape is not
    /// the shape it claims. A refusal is LOUD and the pull continues past it.
    pub refused: usize,
    /// Records whose local row was NEWER, as `record_id`s. The local row was kept and
    /// marked dirty, so the local version goes back out on the next push.
    pub conflicts: Vec<String>,
    /// The Spaces whose rows were applied or deleted, deduplicated.
    pub affected_spaces: Vec<String>,
    /// Whether a Task, TaskArtifact or Stage changed (the Tasks board's domains).
    pub tasks_changed: bool,
    /// Whether a Stage, WorkflowAction or WorkflowEdge changed (the canvas's domains).
    pub workflows_changed: bool,
}

impl ApplyOutcome {
    /// Record one applied or deleted row for the UI refresh event.
    pub fn note_change(
        &mut self,
        db: &Db,
        kind: RecordKind,
        cells: Option<&[(String, serde_json::Value)]>,
        space_path: Option<&str>,
        record_id: Option<&str>,
    ) {
        let mut event = LeverSyncApplied::default();
        event.note_change(db, kind, cells, space_path, record_id);
        for space in event.space_paths {
            if !self.affected_spaces.contains(&space) {
                self.affected_spaces.push(space);
            }
        }
        self.tasks_changed |= event.tasks;
        self.workflows_changed |= event.workflows;
    }

    /// The payload handed to a `SyncEventSink` after a non-empty cycle.
    pub fn applied_event(&self) -> Option<LeverSyncApplied> {
        let event = LeverSyncApplied {
            space_paths: self.affected_spaces.clone(),
            tasks: self.tasks_changed,
            workflows: self.workflows_changed,
        };
        (self.applied > 0 || self.deleted > 0).then_some(event)
    }
}

/// Apply `records`, in KIND ORDER, to `db`.
///
/// THE ONE ENTRY POINT, and it is called TWICE per cycle by the engine: once with the
/// page as it lands, and once by the park drain with the rows that re-opened.
///
/// ⚠ THE ARGUMENTS ARE `(db, user_id, vault_key)` AND NOT AN ENGINTE, and the reason is
/// a borrow one rather than a taste one: `SyncEngine<'a>` holds `db: &'a Db`, so
/// passing the engine through would borrow `db` twice through two lifetimes the
/// compiler cannot unify at the call. The three values are exactly what the engine
/// would have handed over, and the engine's own call site reads
/// `apply_pulled(self.db, self.user_id, &self.vault_key, page.records)`.
///
/// ⚠ THE RETURNED `conflicts` ARE THE LOCAL VERSIONS THE PULL LOST TO, and marking
/// them dirty is what makes that recoverable: the next push carries the local row, so
/// a conflict costs a round trip rather than an edit.
pub fn apply_pulled(
    db: &Db,
    user_id: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    records: &[PulledRecord],
) -> Result<ApplyOutcome, SyncError> {
    let queue_snapshot = db.take_dirty_snapshot()?;
    apply_pulled_version_checked(db, user_id, vault_key, records, &queue_snapshot)
}

/// Apply pulled records while acknowledging only queue entries captured before this
/// call. A local edit or delete that arrives during the write-back gets a new revision
/// and therefore remains in the active queue.
pub fn apply_pulled_version_checked(
    db: &Db,
    user_id: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    records: &[PulledRecord],
    queue_snapshot: &[LeverDirtyEntry],
) -> Result<ApplyOutcome, SyncError> {
    apply_pulled_version_checked_impl(db, user_id, vault_key, records, queue_snapshot, false)
}

/// The explicit Pull-only pass protects queue entries that existed before the pass.
/// The ordinary sync cycle retains its established push-then-pull acknowledgement
/// behavior; this guard is deliberately opt-in at the Pull call site.
pub(super) fn apply_pulled_version_checked_protected(
    db: &Db,
    user_id: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    records: &[PulledRecord],
    queue_snapshot: &[LeverDirtyEntry],
) -> Result<ApplyOutcome, SyncError> {
    apply_pulled_version_checked_impl(db, user_id, vault_key, records, queue_snapshot, true)
}

/// The queue identities that represent unsent local versions at the start of an
/// explicit Pull-only pass. Both wire and resolved local spellings are included so
/// portable records cannot bypass the guard through a path remap.
pub(super) fn pending_record_ids(
    db: &Db,
    queue_snapshot: &[LeverDirtyEntry],
) -> std::collections::HashSet<String> {
    let mut pending = std::collections::HashSet::new();
    for entry in queue_snapshot {
        pending.insert(entry.record_id.clone());
        let cells = entry
            .space_path
            .as_ref()
            .map(|space_path| vec![("space_path".to_string(), serde_json::json!(space_path))]);
        if let Ok(Some(local_id)) =
            db.local_tombstone_id_with_cells(entry.kind, &entry.record_id, cells.as_deref())
        {
            pending.insert(local_id);
        }
    }
    pending
}

fn apply_pulled_version_checked_impl(
    db: &Db,
    user_id: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    records: &[PulledRecord],
    queue_snapshot: &[LeverDirtyEntry],
    protect_pending: bool,
) -> Result<ApplyOutcome, SyncError> {
    let mut opened: Vec<OpenedRecord> = Vec::with_capacity(records.len());
    let mut parked_ids: Vec<String> = Vec::new();
    // ⚠ THE ACKNOWLEDGED SET IS BUILT POSITIVELY, and the reason is this function's
    // own rule: "a record that was REFUSED stays dirty, so a later cycle tries it
    // again." The old `landed` filter was "not conflicted AND not parked" and nothing
    // else, so a `Rejected` record — or a tombstone that acted on nothing — was still
    // in `opened` and still cleared: a refused record that was ALSO a local dirty row
    // lost its marker with no local version to push back out (a lost local edit), and
    // a refused TOMBSTONE lost its marker leaving the tombstoned row live locally to
    // be pushed again — the resurrection this file exists to prevent. An id enters
    // here only from an arm that ACTED: a delete that landed (`Deleted`), `Written`,
    // and `Conflict` deliberately (the pulled copy is spent and the local version was
    // marked dirty) — and NOT the `Conflict` arm, for the ordering reason spelled
    // at that arm: its mark is written before the clear, and acknowledging the id
    // there would have the clear delete the recovery mark itself. Every refusal arm
    // — `Rejected`, a tombstone that acted on nothing, an unopenable blob, an
    // unknown envelope version — leaves the id OUT, so its dirty row (if it has
    // one) survives to a later cycle.
    let mut acknowledged: Vec<String> = Vec::new();
    let mut acknowledged_local: Vec<String> = Vec::new();
    // A queue entry captured BEFORE this call represents a local edit or delete that
    // has not been pushed. Protect that entry from both a pulled live row and a pulled
    // tombstone: applying either would destroy the very version the next push must
    // carry. The revision-checked acknowledgement below still protects edits that
    // arrive WHILE the pull is running.
    let pending: std::collections::HashSet<String> = if protect_pending {
        pending_record_ids(db, queue_snapshot)
    } else {
        std::collections::HashSet::new()
    };
    let mut outcome = ApplyOutcome::default();
    // THE SPACES WHOSE WORKFLOWS v2 ROWS LANDED OR WERE DELETED, collected so the
    // stage mirrors can be re-synced ONCE PER SPACE after the kind loop — not per
    // row. A pull that wrote or deleted `workflow_edges`/`workflow_actions` has to
    // leave the local `stages` mirror columns matching the pulled graph, and
    // `resync_stage_mirrors_for_space` does that WITHOUT re-marking `stages` dirty
    // (the pull is already acknowledged into the cleared set; re-marking would echo
    // the receiver's own records back).
    let mut workflow_spaces: Vec<String> = Vec::new();
    for record in records {
        match open_sealed(user_id, vault_key, record) {
            Ok(Opened::Record(row)) => {
                if !is_synced_kind(row.kind) {
                    // A legacy coding-session record: counted as SKIPPED (not refused —
                    // the blob opened fine), and its record id is ACKNOWLEDGED so any
                    // legacy `lever_dirty` row is cleared. Nothing is written to SQLite.
                    outcome.skipped += 1;
                    acknowledged.push(row.record_id.clone());
                    continue;
                }
                if protect_pending {
                    let local_id = db.local_tombstone_id_with_cells(
                        row.kind,
                        &row.record_id,
                        Some(&row.cells),
                    )?;
                    if pending.contains(row.record_id.as_str())
                        || local_id.as_deref().is_some_and(|id| pending.contains(id))
                    {
                        outcome.skipped += 1;
                        continue;
                    }
                }
                opened.push(*row);
            }
            Ok(Opened::Tombstone(kind, cells)) => {
                if !is_synced_kind(kind) {
                    // A legacy coding-session tombstone: counted as SKIPPED and its id
                    // ACKNOWLEDGED, and `db.apply_tombstone` is NOT called — protecting
                    // local coding sessions from old Lever tombstones.
                    outcome.skipped += 1;
                    acknowledged.push(record.record_id.clone());
                    continue;
                }
                if protect_pending {
                    let local_id = db.local_tombstone_id_with_cells(
                        kind,
                        &record.record_id,
                        cells.as_deref(),
                    )?;
                    if pending.contains(record.record_id.as_str())
                        || local_id.as_deref().is_some_and(|id| pending.contains(id))
                    {
                        outcome.skipped += 1;
                        continue;
                    }
                }
                match db.apply_tombstone_with_cells(&record.record_id, cells.as_deref()) {
                    Ok(ApplyWrite::Deleted {
                        record_id: local_id,
                        space_path,
                    }) => {
                        outcome.deleted += 1;
                        outcome.deleted_records.push(local_id.clone());
                        acknowledged.push(record.record_id.clone());
                        acknowledged_local.push(local_id);
                        outcome.note_change(
                            db,
                            kind,
                            None,
                            space_path.as_deref(),
                            Some(&record.record_id),
                        );
                        // A Workflows v2 tombstone's `space_path` was captured BEFORE
                        // the delete ran (the record id carries no path), so the Space's
                        // stage mirrors can be re-synced once the kind loop finishes —
                        // the deleted edge/action changed what the mirrors derive.
                        if let Some(space) = space_path {
                            if matches!(kind, RecordKind::WorkflowAction | RecordKind::WorkflowEdge)
                                && !workflow_spaces.iter().any(|s| s == &space)
                            {
                                workflow_spaces.push(space);
                            }
                        }
                    }
                    Ok(ApplyWrite::Parked) => {
                        let sync_key = cells.as_deref().and_then(|cells| {
                            cells.iter().find_map(|(name, value)| {
                                (name == "space_sync_key")
                                    .then(|| value.as_str().map(str::to_string))
                                    .flatten()
                            })
                        });
                        db.park_with_sync_key(
                            &record.record_id,
                            kind,
                            &record.payload,
                            "the Space sync key is not linked on this machine",
                            sync_key.as_deref(),
                        )?;
                        outcome.skipped += 1;
                    }
                    Ok(other) => {
                        crate::agent::debuglog::log(&format!(
                            "lever: tombstone {} acted on nothing — {other:?} — THE RESIDUE \
                             IS HERE ON PURPOSE: a delete that landed nowhere is a refusal, not \
                             a skip",
                            record.record_id
                        ));
                        outcome.refused += 1;
                    }
                    Err(error) => {
                        // ⚠ A STORAGE FAILURE IS FATAL AND PROPAGATES, and it is NOT
                        // the shape class a skip is for: "this record's shape is bad"
                        // means the server holds the same bytes next cycle and the
                        // shape will be the same, so skipping loses nothing — but a
                        // tombstone delete that ERRORED is this machine's storage
                        // failing, and SQLite errors are not record-specific. Counting
                        // it let the caller's callback yield `Ok`, `pull_pages`
                        // persisted the cursor, and a FORWARD-ONLY cursor moved past a
                        // row this pull never deleted: the tombstone would never be
                        // re-sent. A re-fetched page re-runs this whole function and
                        // the earlier records re-apply — every writer is an idempotent
                        // UPSERT on its own key, so the replay is already safe.
                        crate::agent::debuglog::log(&format!(
                            "lever: tombstone {} could not be applied — {error} — the row it \
                             names is STILL HERE, its queue row is untouched, and the cycle \
                             PROPAGATES the failure so the cursor stays behind the page",
                            record.record_id
                        ));
                        return Err(error.into());
                    }
                }
            }
            Err(reason) => {
                crate::agent::debuglog::log(&format!(
                    "lever: record {} was refused on the way in — {reason}",
                    record.record_id
                ));
                outcome.refused += 1;
            }
        }
    }
    // THE SPACES WHOSE WORKFLOWS v2 ROWS LANDED, collected so the stage mirrors can
    // be re-synced ONCE PER SPACE after the kind loop — not per row. A pull that
    // wrote `workflow_edges`/`workflow_actions` has to leave the local `stages`
    // mirror columns matching the pulled graph, and `resync_stage_mirrors_for_space`
    // does that WITHOUT re-marking `stages` dirty (the pull is already acknowledged
    // into the cleared set; re-marking would echo the receiver's own records back).
    for kind in KIND_ORDER {
        let batch: Vec<&OpenedRecord> = opened.iter().filter(|row| row.kind == kind).collect();
        if batch.is_empty() {
            continue;
        }
        for row in batch {
            let portable_sync_key = row
                .cells
                .iter()
                .find(|(name, _)| name == "space_sync_key")
                .and_then(|(_, value)| value.as_str())
                .map(str::to_string);
            let remapped = match resolve_local_space(db, row.kind, &row.record_id, &row.cells) {
                Ok(Some(cells)) => cells,
                Ok(None) => {
                    let payload = row.payload.clone();
                    let sync_key = row
                        .cells
                        .iter()
                        .find(|(name, _)| name == "space_sync_key")
                        .and_then(|(_, value)| value.as_str().map(str::to_string))
                        .or_else(|| portable_scope_from_record_id(row.kind, &row.record_id));
                    db.park_with_sync_key(
                        &row.record_id,
                        row.kind,
                        &payload,
                        "the Space sync key is not linked on this machine",
                        sync_key.as_deref(),
                    )?;
                    outcome.skipped += 1;
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            let row = OpenedRecord {
                cells: remapped,
                ..row.clone()
            };
            match land(db, &row) {
                Ok(ApplyWrite::Written { .. }) => {
                    outcome.applied += 1;
                    acknowledged.push(row.record_id.clone());
                    if let Some(local_id) = db.local_record_id_for_cells(row.kind, &row.cells)? {
                        acknowledged_local.push(local_id);
                    }
                    outcome.note_change(db, row.kind, Some(&row.cells), None, Some(&row.record_id));
                    // A Workflows v2 row that landed carries its `space_path` in the
                    // row cells — collect it for the mirror resync below.
                    if matches!(
                        row.kind,
                        RecordKind::WorkflowAction | RecordKind::WorkflowEdge
                    ) {
                        if let Some(space) = row
                            .cells
                            .iter()
                            .find(|(name, _)| name == "space_path")
                            .and_then(|(_, value)| value.as_str())
                        {
                            if !workflow_spaces.iter().any(|s| s == space) {
                                workflow_spaces.push(space.to_string());
                            }
                        }
                    }
                }
                // UNREACHABLE TODAY — a tombstone carries no cells and is deleted in the
                // OPEN loop above — and answered rather than ignored, because the writer
                // that returns it is the same verb the open loop calls and a new arm that
                // silently counted as "written" would be the resurrection again.
                Ok(ApplyWrite::Deleted {
                    record_id,
                    space_path,
                }) => {
                    outcome.deleted += 1;
                    outcome.deleted_records.push(record_id.clone());
                    acknowledged.push(record_id);
                    outcome.note_change(
                        db,
                        row.kind,
                        Some(&row.cells),
                        space_path.as_deref(),
                        Some(&row.record_id),
                    );
                    if let Some(space) = space_path {
                        if matches!(
                            row.kind,
                            RecordKind::WorkflowAction | RecordKind::WorkflowEdge
                        ) && !workflow_spaces.iter().any(|s| s == &space)
                        {
                            workflow_spaces.push(space);
                        }
                    }
                }
                Ok(ApplyWrite::Conflict { record_id, .. }) => {
                    // THE LOCAL ROW WON, and the recovery is a MARK: the local version
                    // goes back out on the next push, so the conflict resolves by
                    // round trip rather than by an edit nobody made.
                    mark_local_dirty(db, &row);
                    // ⚠ THE ID IS **NOT** ACKNOWLEDGED, and the reason is an ordering
                    // fact about this function's own shape: the mark above is written
                    // NOW, and the clear is the call's LAST statement — so an id
                    // acknowledged here would have the clear DELETE the recovery mark
                    // the arm just wrote, and the local edit would never go back out.
                    // The rule "a CONFLICT is cleared, because the local row won and
                    // the pulled copy is spent" is honoured by the NEXT cycle: the
                    // record is not on the dirty side any more (nothing re-marks it),
                    // the local version's mark survives to be pushed, and the push's
                    // own ack clears the row. Acknowledging it here would trade a
                    // one-cycle delay for a lost edit.
                    outcome.conflicts.push(record_id);
                    outcome.skipped += 1;
                }
                Ok(ApplyWrite::Rejected(reason)) => {
                    // The writer refused the row's own shape — a key column absent or of
                    // the wrong type. Loud, and the pull continues.
                    crate::agent::debuglog::log(&format!(
                        "lever: record {} was refused by its own writer — {reason} — the row \
                         is untouched and its queue row is untouched",
                        row.record_id
                    ));
                    outcome.refused += 1;
                }
                Ok(ApplyWrite::Parked) => {
                    // NOT a refusal: the parent is not here YET. The SEALED blob is
                    // parked verbatim and the drain re-opens it when the parent lands.
                    let payload = row.payload.clone();
                    let parked = db.park_with_sync_key(
                        &row.record_id,
                        row.kind,
                        &payload,
                        "the parent row had not arrived when this record did",
                        portable_sync_key
                            .clone()
                            .or_else(|| portable_scope_from_record_id(row.kind, &row.record_id))
                            .as_deref(),
                    );
                    if let Err(parked) = parked {
                        // ⚠ A PARK THAT FAILS IS A STORAGE FAILURE AND PROPAGATES. The
                        // old shape logged "LOST for this cycle" and then fell through
                        // to `parked_ids.push` + `skipped`, which let the CURSOR advance
                        // past a record this machine could not keep — and the park is
                        // the ONLY home a forward-only pull will ever give it. The
                        // record was read and understood, but keeping it is the park's
                        // job and the park failed: that is this machine's storage
                        // failing, not the record's shape, and the cycle must not
                        // advance past it.
                        crate::agent::debuglog::log(&format!(
                            "lever: record {} could not be parked — {parked:?} — the cycle \
                             PROPAGATES the failure so the cursor stays behind the page and \
                             the next cycle re-fetches the record",
                            row.record_id
                        ));
                        return Err(parked.into());
                    }
                    parked_ids.push(row.record_id.clone());
                    outcome.skipped += 1;
                }
                Err(error) => {
                    // ⚠ A WRITER `Err` IS THIS MACHINE'S STORAGE FAILING AND
                    // PROPAGATES — the same rule the tombstone `Err` arm gives, and
                    // the loss is the same: the pull is forward-only, so a cursor
                    // persisted past a record whose write FAILED loses it permanently
                    // (lever will not re-send it). The SHAPE class stays a skip:
                    // `Ok(Rejected)` above is the writer refusing the record's own
                    // shape, the server holds the same bytes next cycle, and the
                    // refusal counts and continues. A re-fetched page re-applies the
                    // earlier records — every writer is an idempotent UPSERT on its
                    // own key, so the replay is already safe.
                    crate::agent::debuglog::log(&format!(
                        "lever: record {} could not be written — {error} — the cycle \
                         PROPAGATES the failure so the cursor stays behind the page",
                        row.record_id
                    ));
                    return Err(error);
                }
            }
        }
    }
    // THE MIRROR RESYNC, once per affected Space, AFTER the kind loop: the pulled
    // workflow rows have landed, so the local `stages` mirror columns are recomputed
    // from them — WITHOUT re-marking `stages` dirty. The pull is already acknowledged
    // into the cleared set below; re-marking the stages would push the same graph
    // back out under the stage ids and echo the receiver's own records.
    for space in &workflow_spaces {
        db.resync_stage_mirrors_for_space(space)?;
    }
    // THE QUEUE'S OTHER END, and it is EXACTLY THE APPLIED SET — no more. The
    // caller supplies the queue snapshot captured before this function's writes;
    // `clear_dirty_versions` then acknowledges only those exact versions. A local
    // edit or delete that arrives during write-back receives a new revision and
    // survives, including a recovery mark written by the conflict arm below.
    //
    // - a record that LANDED is cleared, which is the whole point;
    // - a record that was REFUSED stays dirty, so a later cycle tries it again;
    // - a record that was PARKED stays dirty TOO, and that is deliberate: the parked row
    //   is what the drain re-opens, and the dirty row is what makes the record visible to
    //   a push as well. Clearing it here would leave a record the pull understands and
    //   the queue has forgotten — the same permanent loss the park exists to prevent, on
    //   the other side of the queue.
    // - a CONFLICT is not acknowledged here: its recovery mark is written during this
    //   call and must survive to the next push.
    //
    // A tombstone that acted on nothing is `refused`, stays dirty, and leaves the
    // residue visible; only a delete that actually landed enters `acknowledged`.
    let landed: Vec<LeverDirtyEntry> = queue_snapshot
        .iter()
        .filter(|entry| {
            acknowledged.contains(&entry.record_id) || acknowledged_local.contains(&entry.record_id)
        })
        .cloned()
        .collect();
    db.clear_dirty_versions(&landed)?;
    Ok(outcome)
}

/// The apply order: parents before children, and the six synced kinds in
/// dependency order. Coding sessions are excluded — see [`is_synced_kind`].
///
/// ⚠ THE WORKFLOWS KINDS SIT BETWEEN `SpaceConfig`/`Stage` AND `Task`: a stage's mirror derivation
/// reads `workflow_edges`, so the edges must land before any later read of the
/// mirrored `stages` columns; and a `task_artifact` keys on a `task_id` that must
/// exist, so `Task` precedes `TaskArtifact`.
const KIND_ORDER: [RecordKind; 7] = [
    RecordKind::SpaceConfig,
    RecordKind::Stage,
    RecordKind::WorkflowAction,
    RecordKind::WorkflowEdge,
    RecordKind::Task,
    RecordKind::TaskArtifact,
    RecordKind::RemoteTaskSession,
];

/// One record that came off the wire and opened.
struct OpenedRecord {
    record_id: String,
    kind: RecordKind,
    cells: Vec<(String, serde_json::Value)>,
    /// lever's `updated_at`, parsed into epoch millis — `i64::MAX` when it did not
    /// parse, which reads as "newer than anything" so the record APPLIES (see
    /// [`rfc3339_to_epoch_millis`]'s failure arm, which states why the other direction
    /// is the one that loses).
    updated_at: i64,
    /// THE SEALED BLOB AS THE WIRE SENT IT, base64 and verbatim, kept only so a
    /// record whose parent is missing can be PARKED without re-sealing it.
    ///
    /// ⚠ RE-SEALING WOULD BE THE BUG: the AAD's second half is the `record_id`, so a
    /// re-sealed blob authenticates under an id the server never saw and the parked row
    /// would be undecryptable by the only reader that can read it.
    payload: String,
}

impl Clone for OpenedRecord {
    fn clone(&self) -> Self {
        Self {
            record_id: self.record_id.clone(),
            kind: self.kind,
            cells: self.cells.clone(),
            updated_at: self.updated_at,
            payload: self.payload.clone(),
        }
    }
}

pub(super) fn remap_cells_for_local_space(
    db: &Db,
    kind: RecordKind,
    record_id: &str,
    cells: &[(String, serde_json::Value)],
) -> Result<Option<Vec<(String, serde_json::Value)>>, crate::storage::DbError> {
    resolve_local_space(db, kind, record_id, cells)
}

/// Resolve a pulled row's portable Space identity to this machine's canonical
/// local path. Legacy rows without `space_sync_key` keep their old raw-path
/// behavior; portable rows park when no local link exists.
fn resolve_local_space(
    db: &Db,
    kind: RecordKind,
    record_id: &str,
    cells: &[(String, serde_json::Value)],
) -> Result<Option<Vec<(String, serde_json::Value)>>, crate::storage::DbError> {
    if kind == RecordKind::RemoteTaskSession {
        return db.local_remote_task_session_cells(cells);
    }
    let payload_key = cells
        .iter()
        .find(|(name, _)| name == "space_sync_key")
        .and_then(|(_, value)| value.as_str());
    let id_scope =
        crate::lever::ids::split_record_id(record_id)
            .ok()
            .and_then(|parts| match kind {
                RecordKind::Task => Some(parts.subject),
                RecordKind::Stage | RecordKind::SpaceConfig => parts.components.first().cloned(),
                _ => None,
            });
    let sync_key = payload_key.map(str::to_string).or(id_scope);
    let Some(sync_key) = sync_key else {
        return Ok(Some(cells.to_vec()));
    };
    let Some(local_path) = db.local_space_path_for_sync_key(&sync_key)? else {
        // A legacy absolute-path scope is a local path even when no link exists.
        // An unlinked custom key is not a path and must park rather than be guessed.
        if payload_key.is_none() && looks_like_local_path(&sync_key) {
            return Ok(Some(cells.to_vec()));
        }
        return Ok(None);
    };
    let mut remapped = cells.to_vec();
    for (name, value) in &mut remapped {
        if name == "space_path" {
            *value = serde_json::Value::String(local_path.clone());
        }
    }
    if !remapped.iter().any(|(name, _)| name == "space_path") {
        remapped.push((
            "space_path".to_string(),
            serde_json::Value::String(local_path),
        ));
    }
    remapped.retain(|(name, _)| name != "space_sync_key");
    Ok(Some(remapped))
}

fn portable_scope_from_record_id(kind: RecordKind, record_id: &str) -> Option<String> {
    let parts = crate::lever::ids::split_record_id(record_id).ok()?;
    match kind {
        RecordKind::Task => Some(parts.subject),
        RecordKind::Stage | RecordKind::SpaceConfig => parts.components.first().cloned(),
        _ => None,
    }
}

fn looks_like_local_path(scope: &str) -> bool {
    scope.starts_with('/') || scope.starts_with("\\\\") || scope.contains(":\\") || scope == "C:"
}

/// What [`open_sealed`] answered with: a row, or a tombstone that has no row.
/// `Tombstone` carries the kind the envelope named, so the caller can skip legacy
/// coding-session tombstones without calling `db.apply_tombstone`.
enum Opened {
    Record(Box<OpenedRecord>),
    Tombstone(RecordKind, Option<Vec<(String, serde_json::Value)>>),
}

/// Open one sealed blob, or say why it could not be opened.
///
/// THE TOMBSTONE ARM IS WHY THIS IS NOT A `Result<Opened, _>`: lever has no delete
/// verb, so a delete travels as a record whose payload says `{"deleted": true}`
/// (ADR 0147 §4). It OPENS — the crypto and the envelope are real — and there is no
/// row to write, so it is `skipped` and not `applied`. Counting it as `refused` would
/// put a delete the server sent deliberately next to a blob this build cannot read,
/// and the two want different answers from a human.
fn open_sealed(
    user_id: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    record: &PulledRecord,
) -> Result<Opened, String> {
    let blob = base64::engine::general_purpose::STANDARD
        .decode(record.payload.as_str())
        .map_err(|error| format!("the payload is not base64 ({error})"))?;
    let opened = open_payload(user_id, &record.record_id, vault_key, &blob).map_err(seal_reason)?;
    let deleted = opened
        .row
        .get("deleted")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    if deleted {
        let cells = opened.row.as_object().map(|map| {
            map.iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect()
        });
        return Ok(Opened::Tombstone(opened.kind, cells));
    }
    let cells = match opened.row.as_object() {
        Some(map) => map
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        None => return Err("the envelope's `row` is not an object".to_string()),
    };
    Ok(Opened::Record(Box::new(OpenedRecord {
        record_id: opened.record_id,
        kind: opened.kind,
        cells,
        updated_at: rfc3339_to_epoch_millis(&record.updated_at),
        payload: record.payload.clone(),
    })))
}

/// Land one opened record through the writer for its kind.
///
/// Only the six synced kinds reach here — `apply_pulled` filters legacy
/// coding-session records through [`is_synced_kind`] before they are pushed into
/// `opened`. The session/message arms of the writers remain for historical calls.
fn land(db: &Db, row: &OpenedRecord) -> Result<ApplyWrite, SyncError> {
    match row.kind {
        RecordKind::Stage => db.apply_stage(&row.cells).map_err(SyncError::from),
        RecordKind::WorkflowAction => db
            .apply_workflow_action(&row.cells)
            .map_err(SyncError::from),
        RecordKind::WorkflowEdge => db.apply_workflow_edge(&row.cells).map_err(SyncError::from),
        RecordKind::Task => db
            .apply_task(&row.cells, row.updated_at)
            .map_err(SyncError::from),
        RecordKind::TaskArtifact => db
            .apply_task_artifact(&row.cells, row.updated_at)
            .map_err(SyncError::from),
        RecordKind::SpaceConfig => db.apply_space_config(&row.cells).map_err(SyncError::from),
        RecordKind::RemoteTaskSession => db
            .apply_remote_task_session(&row.cells, row.updated_at)
            .map_err(SyncError::from),
        // LEGACY KINDS ARE UNREACHABLE HERE: `apply_pulled` skips them through
        // `is_synced_kind` before they enter `opened`. Answered rather than
        // ignored, because a new arm that silently counted as "written" would be
        // the resurrection again.
        kind @ (RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage) => Err(
            SyncError::Seal(SealError::Json(serde::de::Error::custom(format!(
                "a legacy {kind:?} record reached the writer — is_synced_kind must filter it first"
            )))),
        ),
    }
}

/// Mark the LOCAL version of a conflicting row dirty, so it goes back out.
///
/// ⚠ THE MARKER IS BUILT BY [`crate::storage::LeverMarker::of`] AND NOT BY A STRUCT
/// LITERAL, for the reason the marker's own doc gives: a literal here is a SECOND
/// spelling of what a marker means, and every field added to it is a field this site
/// silently gets wrong (it would not compile once, and that is the only reason this
/// sentence is worth reading). The record id is the WRITER's, which is why
/// `apply_task` / `apply_task_artifact` now build it through `task_record_id` /
/// `artifact_record_id`: a marker under an id `split_record_id` reads as an unknown
/// kind is refused, and the local version never goes back out — the opposite of what
/// this function's name promises.
fn mark_local_dirty(db: &Db, row: &OpenedRecord) {
    // ⚠ THE MARK IS THE CALLER'S, and the reason is ordering: `apply_pulled`'s last
    // statement clears the acknowledged set, and a conflict's id IS in that set (the
    // pulled copy is spent). A clear that ran AFTER this mark would delete the very
    // row the mark just wrote — the recovery marker gone, the local edit never pushed
    // back out, the exact loss the mark exists to prevent. Marking INSIDE the arm
    // (before the clear) and then acknowledging the id is therefore not redundant:
    // the UPSERT re-presents the row after the clear removes it, and what survives
    // is the conflict arm's own mark. See the acknowledged set's declaration.
    let _ = db.mark_local_row_dirty(row.kind, &row.cells);
}

/// Parse lever's RFC 3339 `updated_at` into EPOCH MILLIS, the unit every `*_at`
/// column in `archimedes.db` uses.
///
/// ⚠ THE FAILURE ARM IS `i64::MAX` — "NO CONFLICT" — and it is the other
/// direction that would be a disaster. Every comparison in `apply_task` /
/// `apply_task_artifact` is `pulled < local`, so a stamp this build cannot read has to
/// land on the side that APPLIES: `i64::MAX` reads as "newer than anything", the record
/// applies and the local row is overwritten — one wrong write, recoverable by the next
/// pull.
///
/// ⚠ AND THE SYMMETRY THIS PARAGRAPH USED TO CLAIM **DOES NOT EXIST**. It read
/// "`i64::MIN` reads as not older than anything and the record applies", which is the
/// opposite of what `i64::MIN` means to `pulled < local`: it reads as INFINITELY OLD, so
/// every local edit of that record becomes a permanent conflict, the record is marked
/// dirty forever, and the queue never drains. A future reader following that sentence
/// would reintroduce exactly the stuck-queue outcome this plan forbids, which is why the
/// sentinel is named here as `i64::MAX` and the reason is spelled out at both ends.
///
/// THE PARSE IS HAND-ROLLED AND NOT A DEPENDENCY, because this repo adds no new
/// dependency and `chrono`/`time` are not direct ones. It accepts the shape lever
/// actually emits — a date, a `T`, a time with a fractional part, and either `Z` or a
/// `±HH:MM` offset — and refuses everything else through the arm above rather than
/// guessing at a timezone.
pub fn rfc3339_to_epoch_millis(stamp: &str) -> i64 {
    // ⚠ `i64::MAX`, AND THE DIRECTION IS THE WHOLE ANSWER. Every comparison in
    // `apply_task` / `apply_task_artifact` is `pulled < local`, so a stamp this build
    // cannot read has to land on the side that APPLIES:
    //
    // - `i64::MAX` reads as "newer than anything", the record applies, and the local row
    //   is overwritten — one wrong write, recoverable by the next pull;
    // - `i64::MIN` reads as "older than anything", so EVERY local edit of that record
    //   becomes a permanent conflict, the record is marked dirty forever, and the queue
    //   never drains.
    //
    // The first is a bounded loss and the second is a stuck queue with no diagnostic, so
    // the parse's failure arm is the former. `db/lever_apply.rs` states the same rule at
    // its own conflict arms, reached by a park carrying no wire stamp at all.
    parse(stamp).unwrap_or(i64::MAX)
}

/// The parse itself, as an `Option`, so every refusal is ONE `unwrap_or` at the
/// boundary above rather than a `?` in a function that returns `i64`.
fn parse(stamp: &str) -> Option<i64> {
    let bytes = stamp.as_bytes();
    // `YYYY-MM-DDTHH:MM:SS` is 19 bytes and the shortest form accepted; a shorter one
    // cannot carry a date, a `T` and a clock.
    if bytes.len() < 20 {
        return None;
    }
    let (date, rest) = stamp.split_once(['T', 't'])?;
    let (year, month, day) = split_three(date, '-')?;
    // ⚠ THE OFFSET'S SIGN IS CAPTURED AND NOT CONSUMED. `rsplit_once(['+', '-'])` returns
    // the text AFTER the separator, so the sign that decided which half of the string it
    // split on is gone by the time the offset is a number — and an unsigned offset can only
    // be applied one way. The first version of this arm applied `- offset` to both signs,
    // which put `-05:00` and `+05:00` at the SAME instant and moved both the wrong way.
    let (time, offset_sign, offset_minutes) = match rest.split_once(['Z', 'z']) {
        Some((time, "")) => (time, 0i64, 0i64),
        // A `Z` with anything behind it is not a UTC designator.
        Some(_) => return None,
        // No designator at all: treated as UTC rather than refused, because a naive
        // local stamp is still a stamp and the alternative is "no conflict" for a record
        // whose server wrote a local time.
        //
        // ⚠ THE SIGN IS FOUND BY POSITION AND NOT BY SPLITTING. `rsplit_once(['+', '-'])`
        // returns the text AFTER the separator, so the character that decided which half of
        // the string it split on is consumed and gone — an offset with its sign consumed can
        // only be applied in one direction, which is the defect this replaces.
        None => match rest.rfind(['+', '-']) {
            Some(index) if rest[index + 1..].len() == 5 => {
                let (sign, minutes) = parse_offset(&rest[index..])?;
                (&rest[..index], sign, minutes)
            }
            _ => (rest, 0, 0),
        },
    };
    let (hour, minute, second, millis) = split_clock(time)?;
    let days = days_from_civil(year, month, day)?;
    // ⚠ NO `checked_*` HERE AND THAT IS A CLAIM, not an omission: `split_three` bounds the
    // year to RFC 3339's own `4DIGIT`, so `days` is at most 2,932,897 and `seconds * 1_000`
    // at most ~2.5e14 — three orders of magnitude inside `i64::MAX`. The bound is what makes
    // the arithmetic safe; removing it would make these multiplications unchecked overflow.
    let local = (days * 86_400 + hour * 3_600 + minute * 60 + second).saturating_mul(1_000);
    // An offset is ADDED to the local wall clock to reach UTC when it is behind us
    // (`-05:00`) and subtracted when it is ahead (`+05:00`), which is `sign * minutes`.
    local
        .checked_sub(offset_sign.saturating_mul(offset_minutes.saturating_mul(60_000)))
        .and_then(|utc| utc.checked_add(millis))
}

/// `HH:MM:SS` plus an optional fractional part, as `(hour, minute, second, millis)`.
///
/// ⚠ THE FRACTION IS KEPT, because the conflict comparison reads these stamps and a
/// dropped millisecond makes two stamps in the same second compare EQUAL — so a stale pull
/// and a fresh local edit made in the same second tie, and which one wins is decided by
/// the tie-break rather than by the clock. `.900` is 900 ms, `.5` is 500 (a fraction of a
/// SECOND, not "5"), and a six-digit fraction truncates to whole milliseconds: a server
/// emitting microseconds still lands on the same instant to the precision every `*_at`
/// column stores.
fn split_clock(time: &str) -> Option<(i64, i64, i64, i64)> {
    let (head, fraction) = match time.split_once('.') {
        Some((head, fraction)) => (head, Some(fraction)),
        None => (time, None),
    };
    // A second `.` is not a fractional part.
    if fraction
        .map(|fraction| fraction.contains('.'))
        .unwrap_or(false)
    {
        return None;
    }
    let mut parts = head.split(':');
    let hour = parts.next().and_then(|part| part.parse::<i64>().ok())?;
    let minute = parts.next().and_then(|part| part.parse::<i64>().ok())?;
    let second = parts.next().and_then(|part| part.parse::<i64>().ok())?;
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let millis = match fraction {
        None => 0,
        // RFC 3339's `time-secfrac` is `"." 1*DIGIT`, so an empty or non-digit fraction is
        // a malformed stamp rather than a zero.
        Some(fraction) if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) => {
            return None;
        }
        Some(fraction) => {
            // Take at most three digits and right-pad a short one, so `.5` scales to 500
            // and `.123456` truncates to 123 rather than rounding to 124.
            let taken: String = fraction.chars().take(3).collect();
            let mut padded = taken;
            while padded.len() < 3 {
                padded.push('0');
            }
            padded.parse::<i64>().ok()?
        }
    };
    Some((hour, minute, second, millis))
}

/// `±HH:MM` as `(sign, minutes)` — the SIGN is returned alongside the magnitude, because
/// an offset with its sign consumed cannot be applied in the right direction.
fn parse_offset(offset: &str) -> Option<(i64, i64)> {
    let (sign, rest) = match offset.as_bytes().first() {
        Some(b'+') => (1i64, &offset[1..]),
        Some(b'-') => (-1i64, &offset[1..]),
        _ => return None,
    };
    let (hours, minutes) = rest.split_once(':')?;
    let hours = hours.parse::<i64>().ok()?;
    let minutes = minutes.parse::<i64>().ok()?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    Some((sign, hours * 60 + minutes))
}

/// `YYYY-MM-DD` as three numbers, or `None`.
///
/// ⚠ THE CALENDAR IS CHECKED, and the year is BOUNDED — both for the same reason: a
/// `1..=31` day bound let `2026-02-30` parse to a finite instant a day or two out, which
/// in `pulled < local` is either harmless or a slightly-wrong ordering and never the
/// documented refusal. An unbounded year was worse: `days_from_civil` multiplied it in
/// unchecked `i64` arithmetic. RFC 3339's `full-date` is `4DIGIT`, so `0..=9999` is both
/// the standard's own bound and the bound that makes that arithmetic safe.
fn split_three(date: &str, separator: char) -> Option<(i64, i64, i64)> {
    let mut parts = date.split(separator);
    let year = parts.next().and_then(|part| part.parse::<i64>().ok())?;
    let month = parts.next().and_then(|part| part.parse::<i64>().ok())?;
    let day = parts.next().and_then(|part| part.parse::<i64>().ok())?;
    if parts.next().is_some()
        || !(0..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
    {
        return None;
    }
    Some((year, month, day))
}

/// The length of `year-month` in days, leap years included.
fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        // The Gregorian rule, in full: divisible by 4, except centuries, unless 400ths.
        _ => {
            if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
                29
            } else {
                28
            }
        }
    }
}

/// Days from 1970-01-01 to `y-m-d` — Howard Hinnant's `days_from_civil`, the
/// calendar arithmetic a timestamp parse needs and the one thing a hand-rolled parse
/// cannot get right by counting.
fn days_from_civil(year: i64, month: i64, day: i64) -> Option<i64> {
    let year = if month <= 2 { year - 1 } else { year };
    let era = div_floor(year, 400);
    let year_of_era = year - era * 400;
    let month_shifted = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_shifted + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

/// Euclidean division, so a negative year floors the same way the algorithm needs.
fn div_floor(numerator: i64, denominator: i64) -> i64 {
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    if (remainder < 0) != (denominator < 0) {
        quotient - 1
    } else {
        quotient
    }
}
/// Why a blob could not be opened, as the sentence the log line carries.
///
/// ⚠ THE FOUR ARMS ARE ONE FACT SEEN FROM FOUR SIDES — not ours, not this record's,
/// not intact, or not a version this build knows — and
/// [`SealError`]'s `Crypto` arm deliberately does not say which. The sentence therefore
/// names the arm it came from and nothing more, because inventing a distinction the
/// crypto layer refuses to make would be the guess this refusal exists to prevent.
fn seal_reason(error: SealError) -> String {
    match error {
        SealError::UnknownSchemaVersion(version) => format!(
            "the payload arrived at schema version {version} and this build knows only \
             {KNOWN} — refused, not guessed",
            KNOWN = crate::lever::schema::PAYLOAD_SCHEMA_VERSION
        ),
        other => other.to_string(),
    }
}

// ── the tests ─────────────────────────────────────────────────────────────────
//
// THE TEST TREE IS A `tests/` MIRROR, and that is ADR 0112's own arithmetic rather
// than a preference: this file crossed a share of the 800-code-line production gate the
// moment the drain landed, and a cut-at-`#[cfg(test)]` ratchet can be satisfied by
// MOVING code into the test module — so the sanctioned answer to that red is a
// `tests/` child, which classifies as the TEST class in its own right under its own
// 1,000 gate. `seal.rs` is the in-unit precedent, attaching `tests/seal.rs` by
// `#[path]` for exactly this reason.

#[cfg(test)]
#[path = "tests/apply.rs"]
mod apply_tests;

#[cfg(test)]
#[path = "tests/apply_pending.rs"]
mod apply_pending_tests;

// The applied-event payload has its own subject and fixtures, keeping the write-back
// test file below the test-class gate while preserving the same apply_pulled coverage.
#[cfg(test)]
#[path = "tests/apply_events.rs"]
mod apply_event_tests;

// THE READ SIDE OF THE TOMBSTONE IS ITS OWN CHILD, on ADR 0113's subject rule and for the
// same reason `tests/seal.rs` and `tests/apply.rs` are: the DELETE arm is six kinds, both
// `message` spellings and a full cycle that proves a deleted row does not come back, which
// is a fixture and not an assertion beside the write-back's. `tests/tombstone.rs` (attached
// by `engine.rs`) pins the WRITE side's grammar; this one pins what the read side DOES with
// the id it receives.
#[cfg(test)]
#[path = "tests/space_identity.rs"]
mod space_identity_tests;

#[cfg(test)]
#[path = "tests/tombstone_read.rs"]
mod tombstone_read_tests;
