//! The DIRTY-PUSH cell lookup: one dirty row's cells, read by its primary key
//! through the reader for its kind.
//!
//! WHY THIS IS ITS OWN SIBLING (ADR 0113's subject rule, and the size ratchet):
//! [`super::engine`] is baselined at its 764-code-line gate with zero headroom.
//! `cells_for` — the read that turns a dirty marker's record id back into the row
//! the push seals — moves here so the engine's dirty-push arm and the park drain
//! stay inside their baseline while the Workflows v2 kinds join the corpus.
//!
//! THE TWO READ SHAPES, and why they differ per kind:
//!
//! - `Stage`, `Task`, `TaskArtifact` keep their KEYSET reads: a marker's key is not
//!   derivable to a single row lookup for the composite keys, and the existing
//!   "may sit past a full page" refusal (`past_the_page`) is the pin that keeps a
//!   marker from being silently dropped when its row sorts behind the page.
//! - `WorkflowAction` / `WorkflowEdge` read DIRECTLY by primary key: both tables
//!   have a globally unique UUID `id`, and the id's place in the keyset ordering is
//!   not derivable from the marker — so a keyset page would either miss the row or
//!   scan up to `LEVER_SYNC_PAGE_ROWS` rows to find it. The point read is the honest
//!   answer and it is what [`crate::storage::db::workflow_v2_sync`]'s
//!   `workflow_action_cells_for_sync` / `workflow_edge_cells_for_sync` provide.

use crate::lever::ids::{self, RecordIdError};
use crate::lever::schema::RecordKind;
use crate::storage::Db;

use super::engine::past_the_page;
use super::seal::SealError;
use super::SyncError;

/// Validate a dirty tombstone's identity before it can be sealed or sent.
///
/// A queue row is durable local state, not a trusted wire value. Rebuilding its parts
/// without checking the result could authenticate a tombstone under a different id or
/// send an id lever rejects. Keep the checks beside the dirty-push read so a bad row
/// follows the existing `failed`/retain path instead of being acknowledged.
pub(super) fn validated_tombstone_parts(
    record_id: &str,
    kind: RecordKind,
) -> Result<ids::RecordIdParts, RecordIdError> {
    let parts = ids::split_record_id(record_id)?;
    if parts.kind != kind {
        return Err(RecordIdError::Malformed(record_id.len()));
    }
    let borrowed: Vec<&str> = std::iter::once(parts.subject.as_str())
        .chain(parts.components.iter().map(String::as_str))
        .collect();
    let canonical = ids::record_id(kind, &borrowed)?;
    if canonical != record_id {
        return Err(RecordIdError::Malformed(record_id.len()));
    }
    let expected_components = match kind {
        RecordKind::Stage | RecordKind::TaskArtifact => 2,
        RecordKind::Task | RecordKind::WorkflowAction | RecordKind::WorkflowEdge => 1,
        RecordKind::SpaceConfig => 1,
        RecordKind::RemoteTaskSession => 3,
        RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage => return Ok(parts),
    };
    if parts.components.len() != expected_components {
        return Err(RecordIdError::Malformed(record_id.len()));
    }
    let empty_subject = matches!(
        kind,
        RecordKind::Stage
            | RecordKind::TaskArtifact
            | RecordKind::WorkflowAction
            | RecordKind::WorkflowEdge
            | RecordKind::SpaceConfig
            | RecordKind::RemoteTaskSession
    );
    if empty_subject != parts.subject.is_empty() {
        return Err(RecordIdError::Malformed(record_id.len()));
    }
    Ok(parts)
}

/// One dirty row's cells, read by its primary key through the reader for its kind.
///
/// Only the synced kinds reach here — `sync_once` filters legacy coding-session
/// rows through `is_synced_kind` before calling this.
///
/// ⚠ **THE PAGE STARTS BEFORE THE ROW AND THE ROW IS MATCHED INSIDE IT** for the
/// keyset kinds, because those reads are KEYSET reads and not lookups: a caller
/// that passed the row's OWN key as the `after` value asked for the rows that sort
/// AFTER it.
///
/// ⚠ **AND A MARKER'S SUBJECT IS NOT ALWAYS THE ROW'S KEY**: a `stage` marker is
/// `["", space_path, slug]` and a `task_artifact` marker is `["", task_id, key]`
/// (ADR 0147 §2), so for those the SUBJECT is the EMPTY STRING and the key is in the
/// COMPONENTS; a `task` marker's subject IS its `space_path`; a `workflow_action` /
/// `workflow_edge` marker's subject is EMPTY and its sole component is the globally
/// unique id.
///
/// `Ok(None)` IS "THE READ REACHED ITS OWN END AND THE ROW IS NOT IN IT" — the one answer
/// that may be read as the row being gone. `Err` IS "THE ROW MAY SIT PAST A FULL PAGE" or
/// "THE READ COULD NOT RUN", and the caller keeps the marker on that arm.
pub(super) fn cells_for(
    db: &Db,
    page_rows: i64,
    kind: RecordKind,
    parts: &ids::RecordIdParts,
) -> Result<Option<Vec<(String, serde_json::Value)>>, SyncError> {
    let first = parts.components.first().map(String::as_str).unwrap_or("");
    let second = parts.components.get(1).map(String::as_str).unwrap_or("");
    let cells_of = |rows: Vec<(String, Vec<(String, serde_json::Value)>)>| {
        rows.into_iter().next().map(|(_, cells)| cells)
    };
    match kind {
        // ⚠ PAGED FROM THE HEAD OF THE TABLE: a `task` marker's subject is the Space's
        // path and its id is a `tsk_<uuid>`, whose place in the ordering is not derivable
        // from the marker at all.
        RecordKind::Task => {
            let rows = db.tasks_page_for_sync("", page_rows)?;
            if rows.len() >= page_rows as usize {
                return Err(past_the_page("task", rows.len()));
            }
            Ok(cells_of(
                rows.into_iter().filter(|(id, _)| id == first).collect(),
            ))
        }
        // ⚠ `(first, "")`: the predecessor of `(task_id, key)` on that composite key is
        // the same card with the EMPTY key — before every real key of this card, and
        // after every other card's.
        RecordKind::TaskArtifact => {
            let rows = db.task_artifacts_page_for_sync(first, "", page_rows)?;
            if rows.len() >= page_rows as usize {
                return Err(past_the_page("task_artifact", rows.len()));
            }
            Ok(cells_of(
                rows.into_iter()
                    .filter(|((task, key), _)| task == first && key == second)
                    .map(|((_, _), cells)| (String::new(), cells))
                    .collect(),
            ))
        }
        // ⚠ `(first, "")` AND NOT `(subject, first)`: a `stage` marker's subject is the
        // EMPTY STRING and BOTH key columns are components, so the predecessor of
        // `(space_path, slug)` is `(space_path, "")` — before every real slug of this
        // Space.
        RecordKind::Stage => {
            let rows = db.stages_page_for_sync(first, "", page_rows)?;
            if rows.len() >= page_rows as usize {
                return Err(past_the_page("stage", rows.len()));
            }
            Ok(cells_of(
                rows.into_iter()
                    .filter(|((space, slug), _)| space == first && slug == second)
                    .map(|((_, _), cells)| (String::new(), cells))
                    .collect(),
            ))
        }
        // THE WORKFLOWS v2 KINDS: a DIRECT PRIMARY-KEY READ, not a keyset page. Both
        // tables have a globally unique UUID `id`, and the id's place in the keyset
        // ordering is not derivable from the marker — a page would either miss the
        // row or scan up to the page bound to find it.
        RecordKind::WorkflowAction => Ok(db.workflow_action_cells_for_sync(first)?),
        RecordKind::WorkflowEdge => Ok(db.workflow_edge_cells_for_sync(first)?),
        RecordKind::SpaceConfig => {
            let cells = db.space_config_cells_for_sync(first)?;
            Ok((!cells.is_empty()).then_some(cells))
        }
        RecordKind::RemoteTaskSession => {
            let third = parts.components.get(2).map(String::as_str).unwrap_or("");
            Ok(db.remote_task_session_cells_for_sync(first, second, third)?)
        }
        // LEGACY KINDS ARE UNREACHABLE HERE: `sync_once` clears them through
        // `is_synced_kind` before the push path calls this.
        kind @ (RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage) => {
            Err(SyncError::Seal(SealError::Json(serde::de::Error::custom(
                format!("a legacy {kind:?} dirty row reached cells_for — is_synced_kind must filter it first"),
            ))))
        }
    }
}
