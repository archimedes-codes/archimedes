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
use super::lever_replace_upsert::{upsert_remote_wins, Upsert};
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
    for record in &records {
        match resolve_record_scope(tx, record)? {
            ScopeResolution::InScope(cells) => {
                let scope = record_scope(record, &cells);
                resolved.push(ResolvedRecord {
                    record: record.clone(),
                    cells,
                    scope,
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

    // (3) UPSERT EVERY REMOTE RECORD IN KIND ORDER, WITH REMOTE-WINS. Supported
    // tombstones are deletions, handled through the same dependent guards.
    let mut outcome = ReplaceOutcome {
        skipped: skipped_legacy,
        ..Default::default()
    };
    let mut remote_identities: std::collections::HashSet<(RecordKind, String)> =
        std::collections::HashSet::new();
    let mut workflow_spaces: Vec<String> = Vec::new();
    for kind in REPLACE_KIND_ORDER {
        for resolved_record in resolved
            .iter()
            .filter(|r| r.record.kind == kind && !r.record.deleted)
        {
            let cells = &resolved_record.cells;
            if let Some(identity) = identity_of(kind, cells) {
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
        for resolved_record in resolved
            .iter()
            .filter(|r| r.record.kind == kind && r.record.deleted)
        {
            let record = &resolved_record.record;
            if delete_tombstoned(tx, record)? {
                outcome.applied += 1;
                outcome.deleted += 1;
                if let Some(space) = &resolved_record.scope {
                    note_space(&mut outcome, &Some(space.clone()));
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
            delete_guarded(tx, *kind, &row)?;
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
            if matches!(kind, RecordKind::WorkflowAction | RecordKind::WorkflowEdge) {
                if !workflow_spaces.contains(&row.space_path) {
                    workflow_spaces.push(row.space_path.clone());
                }
            }
        }
    }

    // (5) RECONCILE DIRTY/PARKED FOR THE IN-SCOPE RECORDS, IN THE SAME TRANSACTION.
    reconcile_dirty_parked(tx, &resolved, &remote_identities)?;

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
    record: ReplaceRecord,
    /// The cells with `space_path` remapped to the local path and `space_sync_key`
    /// removed — the shape the local writers consume.
    cells: Vec<(String, serde_json::Value)>,
    /// The record's Space scope (the local path), when the kind carries one.
    scope: Option<String>,
}

/// How one remote record's Space scope resolves.
enum ScopeResolution {
    /// The record belongs to the synced corpus; its cells are remapped to the local
    /// path.
    InScope(Vec<(String, serde_json::Value)>),
    /// A machine-local (unlinked) Space's row — preserved, not part of the scope.
    MachineLocal,
    /// A portable key with no local link — aborts the whole operation.
    Unresolved,
    /// A legacy coding-session record — skipped and untouched.
    LegacySkipped,
}

/// Resolve one remote record's Space scope against the local links.
fn resolve_record_scope(
    tx: &Transaction<'_>,
    record: &ReplaceRecord,
) -> Result<ScopeResolution, ReplaceConflict> {
    // Legacy coding-session records are skipped and their local rows preserved.
    if matches!(
        record.kind,
        RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage
    ) {
        return Ok(ScopeResolution::LegacySkipped);
    }

    let payload_key = cell_text(&record.cells, "space_sync_key");
    let id_scope = ids::split_record_id(&record.record_id)
        .ok()
        .and_then(|parts| match record.kind {
            RecordKind::Task => Some(parts.subject),
            RecordKind::Stage | RecordKind::SpaceConfig => parts.components.first().cloned(),
            _ => None,
        });
    let sync_key = payload_key.map(str::to_string).or(id_scope);

    let Some(sync_key) = sync_key else {
        // No portable scope: a workflow/artifact/remote-session record. Its
        // `space_path` cell (if any) is the scope.
        let raw_path = cell_text(&record.cells, "space_path").map(str::to_string);
        return Ok(match raw_path {
            Some(path) if is_linked_space(tx, &path)? => {
                ScopeResolution::InScope(record.cells.clone())
            }
            Some(_) => ScopeResolution::MachineLocal,
            None => ScopeResolution::InScope(record.cells.clone()),
        });
    };

    // A portable key: resolve it through `space_sync_links`.
    let local_path: Option<String> = tx
        .query_row(
            "SELECT space_path FROM space_sync_links WHERE sync_key = ?1",
            params![sync_key],
            |row| row.get(0),
        )
        .optional()?;
    let Some(local_path) = local_path else {
        // A legacy absolute-path scope is a local path even when no link exists (the
        // legacy raw-path grammar). An unlinked custom key is NOT a path and must
        // abort — never fabricated into a Space.
        if payload_key.is_none() && looks_like_local_path(&sync_key) {
            let mut cells = record.cells.clone();
            remap_space_path(&mut cells, &sync_key);
            return Ok(ScopeResolution::InScope(cells));
        }
        return Ok(ScopeResolution::Unresolved);
    };
    let mut cells = record.cells.clone();
    remap_space_path(&mut cells, &local_path);
    cells.retain(|(name, _)| name != "space_sync_key");
    Ok(ScopeResolution::InScope(cells))
}

/// Whether a local path is a linked (in-scope) Space.
fn is_linked_space(tx: &Transaction<'_>, path: &str) -> Result<bool, ReplaceConflict> {
    let linked: Option<String> = tx
        .query_row(
            "SELECT space_path FROM space_sync_links WHERE space_path = ?1",
            params![path],
            |row| row.get(0),
        )
        .optional()?;
    Ok(linked.is_some())
}

/// Remap a `space_path` cell (and add one when absent) to the local path.
fn remap_space_path(cells: &mut Vec<(String, serde_json::Value)>, local_path: &str) {
    let mut found = false;
    for (name, value) in cells.iter_mut() {
        if name == "space_path" {
            *value = serde_json::Value::String(local_path.to_string());
            found = true;
        }
    }
    if !found {
        cells.push((
            "space_path".to_string(),
            serde_json::Value::String(local_path.to_string()),
        ));
    }
}

/// The record's Space scope (the local path), when the kind carries one.
fn record_scope(record: &ReplaceRecord, cells: &[(String, serde_json::Value)]) -> Option<String> {
    cell_text(cells, "space_path")
        .map(str::to_string)
        .or_else(|| {
            ids::split_record_id(&record.record_id)
                .ok()
                .and_then(|parts| match record.kind {
                    RecordKind::Task => Some(parts.subject),
                    RecordKind::Stage | RecordKind::SpaceConfig => {
                        parts.components.first().cloned()
                    }
                    _ => None,
                })
        })
}

/// One cell of text, by column name.
fn cell_text<'c>(cells: &'c [(String, serde_json::Value)], name: &str) -> Option<&'c str> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_str())
}

/// Whether a scope string looks like a legacy local path (absolute or Windows).
fn looks_like_local_path(scope: &str) -> bool {
    scope.starts_with('/') || scope.starts_with("\\\\") || scope.contains(":\\") || scope == "C:"
}

/// The row identity a remote record names, per ADR 0147 §2's table — the key columns
/// the local row is keyed by, joined with the record-id delimiter.
fn identity_of(kind: RecordKind, cells: &[(String, serde_json::Value)]) -> Option<String> {
    let text = |name: &str| cell_text(cells, name).map(str::to_string);
    let d = ids::RECORD_ID_DELIMITER.to_string();
    match kind {
        RecordKind::Task => Some(format!("{}{d}{}", text("space_path")?, text("id")?)),
        RecordKind::Stage => Some(format!("{}{d}{}", text("space_path")?, text("slug")?)),
        RecordKind::SpaceConfig => Some(text("space_path")?),
        RecordKind::WorkflowAction | RecordKind::WorkflowEdge => Some(text("id")?),
        RecordKind::TaskArtifact => Some(format!("{}{d}{}", text("task_id")?, text("key")?)),
        RecordKind::RemoteTaskSession => Some(format!(
            "{}{d}{}{d}{}",
            text("task_id")?,
            text("device_id")?,
            text("session_id")?
        )),
        _ => None,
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
fn absent_in_scope_rows(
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
                let parent: Option<String> = tx
                    .query_row(
                        "SELECT space_path FROM tasks WHERE id = ?1",
                        params![task_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                (
                    format!("{}{d}{}", values[0], values[1]),
                    parent.unwrap_or_default(),
                )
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
                (
                    format!("{}{d}{}{d}{}", values[0], values[1], values[2]),
                    parent.unwrap_or_default(),
                )
            }
            _ => continue,
        };
        if remote_identities.contains(&(kind, identity.clone())) {
            continue;
        }
        // Only in-scope Spaces are replaced. A machine-local (unlinked) Space's rows
        // are preserved.
        if !space_path.is_empty() && !is_linked_space(tx, &space_path)? {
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
fn reconcile_dirty_parked(
    tx: &Transaction<'_>,
    resolved: &[ResolvedRecord],
    remote_identities: &std::collections::HashSet<(RecordKind, String)>,
) -> Result<(), ReplaceConflict> {
    // The in-scope record ids the replacement touched (upserted or tombstoned), plus
    // the local identities of the rows it deleted.
    let mut in_scope_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    for resolved_record in resolved {
        in_scope_ids.insert(resolved_record.record.record_id.clone());
        if let Some(identity) = identity_of(resolved_record.record.kind, &resolved_record.cells) {
            in_scope_ids.insert(identity);
        }
    }
    for (_, identity) in remote_identities {
        in_scope_ids.insert(identity.clone());
    }

    // Discard dirty entries for the in-scope records. A dirty entry names a record id
    // (the wire spelling); the local writers mark under the raw local id. Both
    // spellings are discarded when the record is in scope.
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
        if in_scope_ids.contains(&record_id) {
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
        if in_scope_ids.contains(&record_id) {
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
