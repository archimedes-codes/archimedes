//! The REPLACE transaction: one atomic storage replacement of the in-scope synced
//! corpus from a validated Lever snapshot.
//!
//! WHY THIS FILE EXISTS SEPARATELY FROM `lever_apply`. A pull applies records one at a
//! time through the conflict/park path. Replace is DIFFERENT IN KIND: it is ONE
//! transaction that
//!
//! 1. reads the stored cursor INSIDE the transaction and refuses with
//!    `lever_cursor_ahead` when it is greater than the snapshot's `base_version`;
//! 2. upserts every remote record in `REPLACE_KIND_ORDER` with an explicit REMOTE-WINS
//!    policy (no timestamp comparison — the snapshot is the authority, even when a
//!    local `updated_at` is newer). The per-kind writers live in the sibling
//!    [`lever_replace_upsert`].
//! 3. deletes every in-scope local row in the seven synced tables whose identity is
//!    absent remotely, handling supported tombstones as deletions. The delete guards
//!    live in the sibling [`lever_replace_delete`].
//! 4. reconciles dirty/parked state and advances the cursor forward-only to
//!    `base_version` — all in the SAME transaction, so a failure/rollback restores
//!    corpus, dirty, parked, and cursor state together.
//!
//! ⚠ THE NEVER-WRITE LIST STILL HOLDS. The remote-wins policy changes the CONFLICT
//! rule, not the never-write columns: `tasks.number`/`sort_order`, `spaces.trusted`/
//! `sort_order`/timestamps, and `stages.sort_order` are local-only and are preserved on
//! the update arm. New rows may receive locally derived number/order values. Stage
//! `position_x`/`position_y`/`graph_mirrored` and workflow action positions/edge
//! ordering/session fields ARE written — they are synced projection columns, not
//! local-only ones.
//!
//! ⚠ THE SCOPE IS EXPLICIT. Linked portable Spaces (via `space_sync_links`) and exact
//! legacy raw-path matches belong to the authenticated user's synced corpus; unlinked
//! machine-local Spaces and their rows are preserved. Remote records with an
//! unresolved portable key abort the whole operation — never fabricated into a Space.
//! `SpaceConfig` updates only the existing synced policy fields on a linked local
//! Space and never creates/deletes a `spaces` row.
//!
//! ⚠ THE CONNECTION MUTEX IS NOT REENTRANT. Everything here runs under ONE
//! `rusqlite::Transaction` on the connection the caller's guard already holds; no
//! helper takes `self.conn` again.

use rusqlite::{params, Connection, OptionalExtension, Transaction};

use archimedes_codes_harness::clock::now_ms;

use crate::lever::ids;
use crate::lever::schema::RecordKind;

use super::lever_replace_delete::{delete_guarded, delete_predicate, delete_tombstoned};
use super::lever_replace_identity::validate_replace_record_identity;
use super::lever_replace_markers::{
    identity_marker_spellings, local_record_id_for_identity, marker_spellings,
};
use super::lever_replace_upsert::{upsert_remote_wins, Upsert};
use super::lever_scope::{
    identity_of, is_linked_space, resolve_scope, stored_space_paths_match, ScopeResolution,
};
use super::{Db, DbError};

/// The seven synced kinds, in dependency order (parents before children).
///
/// `SpaceConfig` first (it writes `spaces` policy fields), then `Stage` (tasks
/// reference a `stage_slug`), then the workflows graph, then `Task`, then the two
/// Task-scoped children (`task_artifacts`, `remote_task_sessions`).
pub(super) const REPLACE_KIND_ORDER: [RecordKind; 7] = [
    RecordKind::SpaceConfig,
    RecordKind::Stage,
    RecordKind::WorkflowAction,
    RecordKind::WorkflowEdge,
    RecordKind::Task,
    RecordKind::TaskArtifact,
    RecordKind::RemoteTaskSession,
];

/// One remote record the replacement transaction consumes: the validated record id,
/// the kind, the opened row's cells, and whether the payload says the row is gone.
///
/// ⚠ NO SEALED PAYLOAD IS CARRIED HERE. The staging layer has already opened and
/// validated every blob; only the opened cells travel into the transaction.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplaceRecord {
    /// The validated sealed record id (ADR 0147 §2's spelling).
    pub record_id: String,
    /// The kind the envelope declares.
    pub kind: RecordKind,
    /// The opened row's cells. Empty for a tombstone.
    pub cells: Vec<(String, serde_json::Value)>,
    /// `true` when the payload says the row is gone (`{"deleted": true}`).
    pub deleted: bool,
}

/// What went wrong before or during the replacement transaction.
///
/// ⚠ **NO RECORD ID, LOCAL PATH OR PAYLOAD BYTES APPEAR IN THESE VARIANTS.** The
/// variants carry only table names, counts and the cursor figures — never the corpus.
#[derive(Debug, thiserror::Error)]
pub enum ReplaceConflict {
    /// A stored cursor GREATER than the snapshot's `base_version` — the snapshot is
    /// behind the device's position, so replacing would rewind or skip later records.
    /// The whole operation is refused and nothing changes.
    #[error("the stored sync cursor ({stored}) is ahead of the snapshot boundary ({base})")]
    CursorAhead { stored: i64, base: i64 },

    /// A delete that would orphan a NON-SYNCED dependent row. The whole transaction
    /// aborts and the corpus is unchanged.
    #[error("a dependent row in `{table}` would be orphaned by the replacement")]
    Dependent {
        /// The dependent table that refused the delete.
        table: &'static str,
        /// How many rows referenced the row being deleted.
        count: i64,
    },

    /// A remote record violates the storage layer's validation rules. The whole
    /// transaction aborts before any corpus mutation.
    #[error("a remote record violates the replacement's validation rules")]
    Invalid { table: &'static str, count: i64 },

    /// A remote record's portable Space identity could not be resolved to a linked
    /// local Space. The whole operation aborts; no Space is fabricated.
    #[error("{count} portable Space sync key(s) could not be resolved to a local Space")]
    UnresolvedSpace { count: usize },

    /// A storage failure inside the transaction. The transaction rolls back.
    #[error("the replacement transaction failed: {0}")]
    Storage(#[from] DbError),
}

impl From<rusqlite::Error> for ReplaceConflict {
    fn from(error: rusqlite::Error) -> Self {
        ReplaceConflict::Storage(DbError::Sqlite(error))
    }
}

/// What ONE replacement transaction did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplaceOutcome {
    /// Remote records that landed (upserted or deleted by tombstone).
    pub applied: usize,
    /// Local rows deleted because their identity is absent remotely or a tombstone
    /// named them.
    pub deleted: usize,
    /// Legacy coding-session records skipped (their local rows preserved).
    pub skipped: usize,
    /// The cursor after the replacement — `base_version`, never backward.
    pub cursor: i64,
    /// The Spaces whose rows changed, deduplicated.
    pub affected_spaces: Vec<String>,
    /// Whether a Task, TaskArtifact or Stage changed.
    pub tasks_changed: bool,
    /// Whether a Stage, WorkflowAction or WorkflowEdge changed.
    pub workflows_changed: bool,
}

impl Db {
    /// Validate one opened record against its record id before snapshot mutation.
    /// The connection is held only for the read-only validation; no corpus write occurs.
    pub(crate) fn validate_replace_record(
        &self,
        record: &ReplaceRecord,
    ) -> Result<(), ReplaceConflict> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        super::lever_replace_identity::validate_replace_record_identity(&guard, record)
    }

    /// Replace the in-scope synced corpus from validated remote records, in ONE
    /// transaction.
    ///
    /// `base_version` is the snapshot's high-water boundary. The stored cursor is read
    /// INSIDE the transaction: if it is greater, the operation refuses with
    /// [`ReplaceConflict::CursorAhead`] and changes nothing; otherwise the cursor is
    /// advanced forward-only to `base_version` (never backward, never through the plain
    /// `set_lever_sync_state`).
    pub fn replace_corpus(
        &self,
        user_id: &str,
        base_version: i64,
        records: Vec<ReplaceRecord>,
    ) -> Result<ReplaceOutcome, ReplaceConflict> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        replace_corpus_on(&guard, user_id, base_version, records)
    }
}

/// The replacement transaction on a connection the caller already holds.
///
/// The order inside the transaction is load-bearing:
///
/// 1. **Read the stored cursor** and refuse `CursorAhead` before any mutation.
/// 2. **Pre-flight the remote records**: resolve every portable Space identity; an
///    unresolved key aborts with `UnresolvedSpace` before any write.
/// 3. **Upsert every remote record in `REPLACE_KIND_ORDER`** with remote-wins.
/// 4. **Delete in-scope local rows absent remotely**, each guarded by the dependent
///    reference queries (children before parents).
/// 5. **Reconcile dirty/parked** for the in-scope records.
/// 6. **Advance the cursor forward-only** to `base_version`.
/// 7. **Recompute workflow stage mirrors** for affected Spaces, without marking rows
///    dirty.
pub(super) fn replace_corpus_on(
    conn: &Connection,
    user_id: &str,
    base_version: i64,
    records: Vec<ReplaceRecord>,
) -> Result<ReplaceOutcome, ReplaceConflict> {
    let tx = conn.unchecked_transaction()?;
    let result = replace_corpus_tx(&tx, user_id, base_version, records);
    match result {
        Ok(outcome) => {
            tx.commit()?;
            Ok(outcome)
        }
        Err(error) => {
            // The `Transaction` drops on `Err`, which rolls back — corpus, dirty,
            // parked, and cursor state are all restored together.
            Err(error)
        }
    }
}

/// The replacement itself, inside the caller's transaction.
fn replace_corpus_tx(
    tx: &Transaction<'_>,
    user_id: &str,
    base_version: i64,
    records: Vec<ReplaceRecord>,
) -> Result<ReplaceOutcome, ReplaceConflict> {
    // (1) READ THE STORED CURSOR INSIDE THE TRANSACTION, BEFORE ANY MUTATION.
    let stored: Option<i64> = tx
        .query_row(
            "SELECT version FROM lever_sync_state WHERE user_key = ?1",
            params![user_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(stored) = stored {
        if stored > base_version {
            return Err(ReplaceConflict::CursorAhead {
                stored,
                base: base_version,
            });
        }
    }

    // (2) PRE-FLIGHT: resolve every portable Space identity. An unresolved key aborts
    // the whole operation — never fabricated into a Space. Legacy coding-session
    // records are skipped and their local rows preserved.
    let mut unresolved: usize = 0;
    let mut skipped_legacy: usize = 0;
    let mut resolved: Vec<ResolvedRecord> = Vec::with_capacity(records.len());
    let mut snapshot_task_scopes: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut pending_children: Vec<usize> = Vec::new();
    for (index, record) in records.iter().enumerate() {
        validate_replace_record_identity(tx, record)?;
        if matches!(
            record.kind,
            RecordKind::TaskArtifact | RecordKind::RemoteTaskSession
        ) {
            pending_children.push(index);
            continue;
        }
        match resolve_record_scope(tx, record, None)? {
            ScopeResolution::InScope { path, cells } => {
                let task_scope = (record.kind == RecordKind::Task && !record.deleted)
                    .then(|| {
                        super::lever_scope::cell_text(&cells, "id")
                            .map(|id| (id.to_string(), path.clone()))
                    })
                    .flatten();
                if let Some((task_id, scope)) = task_scope {
                    snapshot_task_scopes.insert(task_id, scope);
                }
                resolved.push(ResolvedRecord {
                    record: record.clone(),
                    cells,
                    scope: Some(path),
                });
            }
            ScopeResolution::MachineLocal => continue,
            ScopeResolution::Unresolved => unresolved += 1,
            ScopeResolution::LegacySkipped => skipped_legacy += 1,
        }
    }
    for index in pending_children {
        let record = &records[index];
        let task_id = super::lever_scope::cell_text(&record.cells, "task_id")
            .map(str::to_string)
            .or_else(|| {
                ids::split_record_id(&record.record_id)
                    .ok()
                    .and_then(|parts| parts.components.first().cloned())
            });
        let parent_scope = task_id
            .as_deref()
            .and_then(|id| snapshot_task_scopes.get(id).map(String::as_str));
        match resolve_record_scope(tx, record, parent_scope)? {
            ScopeResolution::InScope { path, cells } => {
                resolved.push(ResolvedRecord {
                    record: record.clone(),
                    cells,
                    scope: Some(path),
                });
            }
            ScopeResolution::MachineLocal => continue,
            ScopeResolution::Unresolved => unresolved += 1,
            ScopeResolution::LegacySkipped => skipped_legacy += 1,
        }
    }
    if unresolved > 0 {
        return Err(ReplaceConflict::UnresolvedSpace { count: unresolved });
    }

    // A live child needs its parent in THIS snapshot. The local parent may exist only
    // because it is about to be replaced; resolving scope from it is not enough.
    let remote_task_ids: std::collections::HashSet<String> = resolved
        .iter()
        .filter(|record| record.record.kind == RecordKind::Task && !record.record.deleted)
        .filter_map(|record| super::lever_scope::cell_text(&record.cells, "id").map(str::to_string))
        .collect();
    for record in &resolved {
        if matches!(
            record.record.kind,
            RecordKind::TaskArtifact | RecordKind::RemoteTaskSession
        ) && !record.record.deleted
        {
            let task_id = super::lever_scope::cell_text(&record.cells, "task_id");
            if task_id.is_none_or(|id| !remote_task_ids.contains(id)) {
                return Err(ReplaceConflict::Dependent {
                    table: match record.record.kind {
                        RecordKind::TaskArtifact => "task_artifacts",
                        RecordKind::RemoteTaskSession => "remote_task_sessions",
                        _ => unreachable!(),
                    },
                    count: 1,
                });
            }
        }
    }

    // (3) UPSERT EVERY LIVE REMOTE RECORD IN KIND ORDER, WITH REMOTE-WINS.
    // Explicit tombstones are deletions too, but they run after all live upserts in
    // reverse dependency order below: a snapshot may remove both a parent and its
    // synced dependents, and deleting the parent first would trip the guards on rows
    // that are themselves being removed.
    let mut outcome = ReplaceOutcome {
        skipped: skipped_legacy,
        ..Default::default()
    };
    let mut remote_identities: std::collections::HashSet<(RecordKind, String)> =
        std::collections::HashSet::new();
    let mut workflow_spaces: Vec<String> = Vec::new();
    let mut deleted_spellings: std::collections::HashSet<String> = std::collections::HashSet::new();
    // Capture local identities BEFORE the write passes. A child cascade-deleted with
    // its parent cannot be queried during reconciliation, and a tombstone may have no
    // cells at all. Only linked Spaces contribute spellings; machine-local rows and
    // their queue entries remain untouched.
    for kind in REPLACE_KIND_ORDER {
        let candidates = absent_in_scope_rows(tx, kind, &std::collections::HashSet::new())?;
        for row in candidates {
            deleted_spellings.extend(identity_marker_spellings(
                tx,
                kind,
                &row.identity,
                &row.space_path,
            ));
        }
    }
    // Validate the graph and Stage transitions before the first mutation. Remote
    // identities are collected here without writing so deletion ordering can be
    // validated against the same corpus the caller supplied.
    let validation_identities = resolved
        .iter()
        .filter(|record| !record.record.deleted)
        .filter_map(|record| {
            identity_of(record.record.kind, &record.cells)
                .map(|identity| (record.record.kind, identity))
        })
        .chain(
            resolved
                .iter()
                .filter(|record| !record.record.deleted)
                .filter_map(|record| {
                    stored_remote_identity(tx, record.record.kind, &record.cells)
                        .ok()
                        .flatten()
                        .map(|identity| (record.record.kind, identity))
                }),
        )
        .collect();
    super::lever_replace_workflow::validate_workflow_records(
        tx,
        &resolved,
        &validation_identities,
    )?;
    // A Task's stage_slug is not a database foreign key: without this check a card
    // can be restored into a custom Stage that the final snapshot does not contain,
    // advance the cursor, and then disappear from get_board. Validate against the
    // same final graph that workflow endpoints use before any mutation.
    super::lever_replace_workflow::validate_task_stage_references(
        tx,
        &resolved,
        &validation_identities,
    )?;
    for kind in REPLACE_KIND_ORDER {
        for resolved_record in resolved
            .iter()
            .filter(|r| r.record.kind == kind && !r.record.deleted)
        {
            let cells = &resolved_record.cells;
            if let Some(identity) = identity_of(kind, cells) {
                remote_identities.insert((kind, identity));
            }
            if let Some(identity) = stored_remote_identity(tx, kind, cells)? {
                remote_identities.insert((kind, identity));
            }
            let write = upsert_remote_wins(tx, kind, cells)?;
            match write {
                Upsert::Written { space_path } => {
                    outcome.applied += 1;
                    note_space(&mut outcome, &space_path);
                    if matches!(
                        kind,
                        RecordKind::Task
                            | RecordKind::TaskArtifact
                            | RecordKind::Stage
                            | RecordKind::SpaceConfig
                    ) {
                        outcome.tasks_changed = true;
                    }
                    if matches!(
                        kind,
                        RecordKind::Stage | RecordKind::WorkflowAction | RecordKind::WorkflowEdge
                    ) {
                        outcome.workflows_changed = true;
                    }
                    if matches!(kind, RecordKind::WorkflowAction | RecordKind::WorkflowEdge) {
                        if let Some(space) = space_path {
                            if !workflow_spaces.contains(&space) {
                                workflow_spaces.push(space);
                            }
                        }
                    }
                }
                Upsert::Skipped => {
                    // A SpaceConfig for a Space with no local `spaces` row is a no-op,
                    // not a fabrication.
                    outcome.skipped += 1;
                }
            }
        }
    }

    // Build the complete deletion plan BEFORE either delete pass. Explicit
    // tombstones are absent from `remote_identities`, so `absent_in_scope_rows`
    // includes them too; keeping one plan makes references from rows removed by the
    // same snapshot non-blocking while references from surviving rows still refuse.
    let mut deletion_plan: std::collections::HashSet<(RecordKind, String)> =
        std::collections::HashSet::new();
    for kind in REPLACE_KIND_ORDER {
        for row in absent_in_scope_rows(tx, kind, &remote_identities)? {
            deletion_plan.insert((kind, row.identity));
        }
    }

    // (4) DELETE EXPLICIT TOMBSTONES, THEN IN-SCOPE LOCAL ROWS ABSENT REMOTELY.
    // Both passes use reverse dependency order (children before parents). The
    // tombstone pass must not be interleaved with parent-first upserts: a Stage's
    // Task may carry a tombstone while the Stage itself is also tombstoned, and a
    // workflow action may be removed together with its referencing edges.
    for kind in REPLACE_KIND_ORDER.iter().rev() {
        for resolved_record in resolved
            .iter()
            .filter(|r| r.record.kind == *kind && r.record.deleted)
        {
            let record = &resolved_record.record;
            let resolution = ScopeResolution::InScope {
                path: resolved_record.scope.clone().unwrap_or_default(),
                cells: resolved_record.cells.clone(),
            };
            if delete_tombstoned(tx, record, &resolution, &deletion_plan)? {
                outcome.applied += 1;
                outcome.deleted += 1;
                deleted_spellings.insert(record.record_id.clone());
                if let Some(space) = &resolved_record.scope {
                    note_space(&mut outcome, &Some(space.clone()));
                }
                if matches!(
                    kind,
                    RecordKind::Task
                        | RecordKind::TaskArtifact
                        | RecordKind::Stage
                        | RecordKind::SpaceConfig
                ) {
                    outcome.tasks_changed = true;
                }
                if matches!(
                    kind,
                    RecordKind::Stage | RecordKind::WorkflowAction | RecordKind::WorkflowEdge
                ) {
                    outcome.workflows_changed = true;
                }
                if matches!(kind, RecordKind::WorkflowAction | RecordKind::WorkflowEdge) {
                    if let Some(space) = &resolved_record.scope {
                        if !workflow_spaces.contains(space) {
                            workflow_spaces.push(space.clone());
                        }
                    }
                }
            }
        }
    }

    // (4) DELETE IN-SCOPE LOCAL ROWS WHOSE IDENTITIES ARE ABSENT REMOTELY.
    // ⚠ DELETE ORDER IS THE REVERSE OF `REPLACE_KIND_ORDER` (children before
    // parents): a TaskArtifact/RemoteTaskSession must go before its parent Task,
    // and a Task must go before its Stage. Deleting parents first would trip the
    // dependent-reference guards on rows that are themselves being deleted.
    for kind in REPLACE_KIND_ORDER.iter().rev() {
        let absent = absent_in_scope_rows(tx, *kind, &remote_identities)?;
        for row in absent {
            delete_guarded(tx, *kind, &row, &deletion_plan)?;
            outcome.deleted += 1;
            note_space(&mut outcome, &Some(row.space_path.clone()));
            if matches!(
                kind,
                RecordKind::Task
                    | RecordKind::TaskArtifact
                    | RecordKind::Stage
                    | RecordKind::SpaceConfig
            ) {
                outcome.tasks_changed = true;
            }
            if matches!(
                kind,
                RecordKind::Stage | RecordKind::WorkflowAction | RecordKind::WorkflowEdge
            ) {
                outcome.workflows_changed = true;
            }
            if matches!(kind, RecordKind::WorkflowAction | RecordKind::WorkflowEdge)
                && !workflow_spaces.contains(&row.space_path)
            {
                workflow_spaces.push(row.space_path.clone());
            }
        }
    }

    // (5) RECONCILE DIRTY/PARKED FOR THE IN-SCOPE RECORDS, IN THE SAME TRANSACTION.
    reconcile_dirty_parked(tx, &resolved, &remote_identities, &deleted_spellings)?;

    // (6) ADVANCE THE CURSOR FORWARD-ONLY TO `base_version`.
    advance_cursor_forward_only(tx, user_id, base_version)?;
    outcome.cursor = base_version;

    // (7) RECOMPUTE WORKFLOW STAGE MIRRORS AFTER GRAPH REPLACEMENT, WITHOUT MARKING
    // ROWS DIRTY.
    for space in &workflow_spaces {
        super::workflow_v2_mirror::sync_stage_mirrors_for_replacement_on(tx, space, false)
            .map_err(|e| {
                ReplaceConflict::Storage(DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(
                    Box::new(e),
                )))
            })?;
    }

    Ok(outcome)
}

/// One record after its Space scope has been resolved to a local path.
pub(super) struct ResolvedRecord {
    pub(super) record: ReplaceRecord,
    /// The cells with `space_path` remapped to the local path and `space_sync_key`
    /// removed — the shape the local writers consume.
    pub(super) cells: Vec<(String, serde_json::Value)>,
    /// The record's Space scope (the local path), when the kind carries one.
    pub(super) scope: Option<String>,
}

/// Resolve one remote record's Space scope against the local links.
///
/// Delegates to the shared [`super::lever_scope`] layer so Replace's scope grammar is
/// the same one normal Pull uses. Child records (`task_artifacts`,
/// `remote_task_sessions`) resolve from their parent Task: a missing or unlinked parent
/// is preserved or rejected as inconsistent, NEVER defaulted InScope.
fn resolve_record_scope(
    tx: &Transaction<'_>,
    record: &ReplaceRecord,
    snapshot_parent_scope: Option<&str>,
) -> Result<ScopeResolution, ReplaceConflict> {
    match resolve_scope(
        tx,
        record.kind,
        &record.record_id,
        &record.cells,
        record.deleted,
        snapshot_parent_scope,
    )? {
        ScopeResolution::InScope { path, cells } => Ok(ScopeResolution::InScope { path, cells }),
        ScopeResolution::MachineLocal => Ok(ScopeResolution::MachineLocal),
        ScopeResolution::Unresolved => Ok(ScopeResolution::Unresolved),
        ScopeResolution::LegacySkipped => Ok(ScopeResolution::LegacySkipped),
    }
}

/// Return the storage spelling of a remote identity when an equivalent local row
/// already exists. Task and Stage keys contain `space_path`; workflow ids do not.
/// The incoming cells are already remapped to the linked Space where possible, so
/// this primarily handles legacy rows whose stored path is the raw spelling.
fn stored_remote_identity(
    tx: &Transaction<'_>,
    kind: RecordKind,
    cells: &[(String, serde_json::Value)],
) -> Result<Option<String>, ReplaceConflict> {
    let text = |name: &str| super::lever_scope::cell_text(cells, name);
    let d = ids::RECORD_ID_DELIMITER;
    match kind {
        RecordKind::Task => {
            let (Some(id), Some(path)) = (text("id"), text("space_path")) else {
                return Ok(None);
            };
            let stored: Option<String> = tx
                .query_row("SELECT space_path FROM tasks WHERE id = ?1", [id], |row| {
                    row.get(0)
                })
                .optional()?;
            Ok(stored
                .filter(|stored| stored_space_paths_match(stored, path))
                .map(|stored| format!("{stored}{d}{id}")))
        }
        RecordKind::Stage => {
            let (Some(slug), Some(path)) = (text("slug"), text("space_path")) else {
                return Ok(None);
            };
            match super::lever_scope::resolve_stage_space_path(tx, path, slug)? {
                super::lever_scope::StageSpaceLookup::Exact(stored)
                | super::lever_scope::StageSpaceLookup::Equivalent(stored) => {
                    Ok(Some(format!("{stored}{d}{slug}")))
                }
                super::lever_scope::StageSpaceLookup::Missing => Ok(None),
                super::lever_scope::StageSpaceLookup::Ambiguous => {
                    Err(rusqlite::Error::ToSqlConversionFailure(Box::new(
                        std::io::Error::other("multiple equivalent Stage identities are ambiguous"),
                    )))?
                }
            }
        }
        _ => Ok(identity_of(kind, cells)),
    }
}

/// One local row slated for deletion, with its Space scope and DELETE predicate.
pub(super) struct LocalRowToDelete {
    /// The identity key (as `identity_of` spells it).
    pub identity: String,
    /// The Space the row belongs to.
    pub space_path: String,
    /// The table the row lives in.
    pub table: &'static str,
    /// The DELETE predicate, with `?1…?n` placeholders.
    pub where_sql: String,
    /// The bound values, in placeholder order.
    pub values: Vec<String>,
}

/// The in-scope local rows of one kind whose identities are ABSENT remotely.
pub(super) fn absent_in_scope_rows(
    tx: &Transaction<'_>,
    kind: RecordKind,
    remote_identities: &std::collections::HashSet<(RecordKind, String)>,
) -> Result<Vec<LocalRowToDelete>, ReplaceConflict> {
    let (table, select_sql): (&'static str, &str) = match kind {
        RecordKind::SpaceConfig => ("spaces", "SELECT path FROM spaces"),
        RecordKind::Stage => ("stages", "SELECT space_path, slug FROM stages"),
        RecordKind::WorkflowAction => (
            "workflow_actions",
            "SELECT id, space_path FROM workflow_actions",
        ),
        RecordKind::WorkflowEdge => (
            "workflow_edges",
            "SELECT id, space_path FROM workflow_edges",
        ),
        RecordKind::Task => ("tasks", "SELECT id, space_path FROM tasks"),
        RecordKind::TaskArtifact => ("task_artifacts", "SELECT task_id, key FROM task_artifacts"),
        RecordKind::RemoteTaskSession => (
            "remote_task_sessions",
            "SELECT task_id, device_id, session_id FROM remote_task_sessions",
        ),
        _ => return Ok(vec![]),
    };
    // Read every row's key columns FIRST (the query cannot run inside the row
    // closure — the transaction is borrowed by the statement), then process them.
    let raw_rows: Vec<Vec<String>> = {
        let mut stmt = tx.prepare(select_sql)?;
        let rows = stmt
            .query_map([], |row| {
                let count = row.as_ref().column_count();
                let mut values: Vec<String> = Vec::with_capacity(count);
                for index in 0..count {
                    values.push(row.get(index)?);
                }
                Ok(values)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        rows
    };

    let d = ids::RECORD_ID_DELIMITER.to_string();
    let mut absent = Vec::new();
    for values in raw_rows {
        let (identity, space_path) = match kind {
            RecordKind::SpaceConfig => (values[0].clone(), values[0].clone()),
            RecordKind::Stage => (format!("{}{d}{}", values[0], values[1]), values[0].clone()),
            RecordKind::WorkflowAction | RecordKind::WorkflowEdge => {
                (values[0].clone(), values[1].clone())
            }
            RecordKind::Task => (format!("{}{d}{}", values[1], values[0]), values[1].clone()),
            RecordKind::TaskArtifact => {
                let task_id = &values[0];
                // Resolve the child's scope from its parent Task. A missing parent is
                // inconsistent — preserve, never default InScope.
                let parent: Option<String> = tx
                    .query_row(
                        "SELECT space_path FROM tasks WHERE id = ?1",
                        params![task_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                let Some(parent) = parent else {
                    continue; // an orphaned child is preserved, not deleted
                };
                (format!("{}{d}{}", values[0], values[1]), parent)
            }
            RecordKind::RemoteTaskSession => {
                let task_id = &values[0];
                let parent: Option<String> = tx
                    .query_row(
                        "SELECT space_path FROM tasks WHERE id = ?1",
                        params![task_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                let Some(parent) = parent else {
                    continue; // an orphaned child is preserved, not deleted
                };
                (
                    format!("{}{d}{}{d}{}", values[0], values[1], values[2]),
                    parent,
                )
            }
            _ => continue,
        };
        if remote_identities.contains(&(kind, identity.clone())) {
            continue;
        }
        // Only in-scope Spaces are replaced. A machine-local (unlinked) Space's rows
        // are preserved. An empty space_path (should not happen after the parent
        // resolution above) is preserved too — never defaulted InScope.
        if space_path.is_empty() || !is_linked_space(tx, &space_path)? {
            continue;
        }
        let (where_sql, bind_values) = delete_predicate(kind, &identity)?;
        absent.push(LocalRowToDelete {
            identity,
            space_path,
            table,
            where_sql,
            values: bind_values,
        });
    }
    Ok(absent)
}

/// Reconcile dirty/parked state for the in-scope records, in the same transaction.
///
/// Entries for in-scope records in the seven synced kinds are discarded AFTER
/// validation and pre-flight succeed; unrelated, legacy, and machine-local entries are
/// preserved. This is intentional destructive behavior covered by the confirmation.
///
/// ⚠ **EVERY SPELLING MATCHES.** A dirty/parked marker may carry the wire record id,
/// the raw local identity key, or the portable wire spelling the engine seals. All
/// three are derived for every resolved record — including tombstones — using the same
/// grammar Push/Pull use, so a live portable record with a raw local dirty marker and a
/// remote tombstone with a dirty tombstone marker are both reconciled.
fn reconcile_dirty_parked(
    tx: &Transaction<'_>,
    resolved: &[ResolvedRecord],
    remote_identities: &std::collections::HashSet<(RecordKind, String)>,
    deleted_spellings: &std::collections::HashSet<String>,
) -> Result<(), ReplaceConflict> {
    // Every spelling a marker may carry for each in-scope record. Built from the
    // resolved records (live AND tombstoned) plus the remote identities of rows that
    // were deleted as absent.
    let mut in_scope_spellings: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    for resolved_record in resolved {
        for spelling in marker_spellings(
            tx,
            resolved_record.record.kind,
            &resolved_record.record.record_id,
            &resolved_record.cells,
            resolved_record.scope.as_deref(),
        ) {
            in_scope_spellings.insert(spelling);
        }
    }
    // The remote identities of upserted records (their full local record-id spelling).
    for (kind, identity) in remote_identities {
        if let Some(spelling) = local_record_id_for_identity(*kind, identity) {
            in_scope_spellings.insert(spelling);
        }
    }
    in_scope_spellings.extend(deleted_spellings.iter().cloned());

    // Discard dirty entries for the in-scope records. A dirty entry names a record id
    // in one of the spellings above; all are discarded when the record is in scope.
    let dirty_rows: Vec<(String, String)> = {
        let mut stmt = tx.prepare("SELECT record_id, kind FROM lever_dirty")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        rows
    };
    for (record_id, spelled_kind) in dirty_rows {
        let kind: RecordKind = match serde_json::from_str(&spelled_kind) {
            Ok(kind) => kind,
            Err(_) => continue, // an unparseable kind is preserved, not guessed
        };
        if !REPLACE_KIND_ORDER.contains(&kind) {
            continue; // legacy coding-session entries are preserved
        }
        if in_scope_spellings.contains(&record_id) {
            tx.execute(
                "DELETE FROM lever_dirty WHERE record_id = ?1",
                params![record_id],
            )?;
        }
    }

    // Discard parked entries for the in-scope records, likewise.
    let parked_rows: Vec<(String, String)> = {
        let mut stmt = tx.prepare("SELECT record_id, kind FROM lever_parked")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        rows
    };
    for (record_id, spelled_kind) in parked_rows {
        let kind: RecordKind = match serde_json::from_str(&spelled_kind) {
            Ok(kind) => kind,
            Err(_) => continue,
        };
        if !REPLACE_KIND_ORDER.contains(&kind) {
            continue;
        }
        if in_scope_spellings.contains(&record_id) {
            tx.execute(
                "DELETE FROM lever_parked WHERE record_id = ?1",
                params![record_id],
            )?;
        }
    }
    Ok(())
}

/// Advance the stored cursor forward-only to `base_version`, inside the transaction.
///
/// ⚠ **NEVER BACKWARD AND NEVER THROUGH PLAIN `set_lever_sync_state`.** The compare is
/// inside the statement (`WHERE lever_sync_state.version <= excluded.version`), so a
/// concurrent or stale writer cannot rewind the stored position.
fn advance_cursor_forward_only(
    tx: &Transaction<'_>,
    user_id: &str,
    base_version: i64,
) -> Result<(), ReplaceConflict> {
    tx.execute(
        "INSERT INTO lever_sync_state (user_key, version, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(user_key) DO UPDATE SET
           version = excluded.version,
           updated_at = excluded.updated_at
         WHERE lever_sync_state.version <= excluded.version",
        params![user_id, base_version, now_ms()],
    )?;
    Ok(())
}

/// Record one affected Space, deduplicated.
fn note_space(outcome: &mut ReplaceOutcome, space_path: &Option<String>) {
    if let Some(space) = space_path {
        if !space.is_empty() && !outcome.affected_spaces.contains(space) {
            outcome.affected_spaces.push(space.clone());
        }
    }
}

/// A required cell is absent, as a storage error (the same carrier
/// `lever_apply.rs`'s `missing_cell` uses).
pub(super) fn missing_cell(name: &str) -> ReplaceConflict {
    ReplaceConflict::Storage(DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(
        Box::new(MissingCell(name.to_string())),
    )))
}

/// A record's cell that a column this writer must have was not carrying.
#[derive(Debug, thiserror::Error)]
#[error("the remote record carries no usable `{0}` cell")]
struct MissingCell(String);
