//! The REPLACE transaction's UPSERT writers: one remote-wins upsert per synced kind.
//!
//! WHY THIS IS A SEPARATE SUBJECT MODULE. `db/lever_replace.rs` owns the transaction
//! orchestration (cursor check, scope resolution, delete guards, dirty/parked/cursor
//! reconciliation). This sibling owns the seven per-kind remote-wins writers — the
//! statements that land a validated remote record into a local table. ADR 0113's
//! subject split: the transaction decides WHAT happens, this file decides HOW each
//! kind's row is written.
//!
//! ⚠ **REMOTE-WINS, NOT THE PULL CONFLICT RULE.** The normal pull writers
//! (`lever_apply.rs`) compare `updated_at` and keep the local row when it is newer.
//! Replace does NOT: the validated snapshot is the authority, and the remote record
//! overwrites even when the local `updated_at` is newer. The never-write columns are
//! still preserved on the update arm:
//!
//! - `tasks.number` / `tasks.sort_order` — local-only, derived per Space;
//! - `spaces.trusted` / `spaces.sort_order` / timestamps — local-only;
//! - `stages.sort_order` — local layout.
//!
//! But stage `position_x`/`position_y`/`graph_mirrored`, workflow action
//! positions, and workflow edge ordering/session fields ARE synced projection
//! columns and ARE written — they are not local-only.
//!
//! ⚠ **THE CONNECTION MUTEX IS NOT REENTRANT.** Every writer takes the
//! `&Transaction` the caller's guard already holds; none takes `self.conn`.

use rusqlite::{params, OptionalExtension, Transaction};

use crate::lever::schema::RecordKind;

use super::lever_replace::{missing_cell, ReplaceConflict};

/// How one remote-wins upsert landed.
pub(super) enum Upsert {
    /// The row landed (inserted or updated). `space_path` is the affected Space, when
    /// the kind carries one.
    Written { space_path: Option<String> },
    /// A no-op: a SpaceConfig for a Space with no local `spaces` row.
    Skipped,
}

/// Upsert one remote record with an explicit REMOTE-WINS policy.
pub(super) fn upsert_remote_wins(
    tx: &Transaction<'_>,
    kind: RecordKind,
    cells: &[(String, serde_json::Value)],
) -> Result<Upsert, ReplaceConflict> {
    match kind {
        RecordKind::SpaceConfig => upsert_space_config(tx, cells),
        RecordKind::Stage => upsert_stage(tx, cells),
        RecordKind::WorkflowAction => upsert_workflow_action(tx, cells),
        RecordKind::WorkflowEdge => upsert_workflow_edge(tx, cells),
        RecordKind::Task => upsert_task(tx, cells),
        RecordKind::TaskArtifact => upsert_task_artifact(tx, cells),
        RecordKind::RemoteTaskSession => upsert_remote_task_session(tx, cells),
        _ => Ok(Upsert::Skipped),
    }
}

/// Remote-wins `spaces` policy update. Only the existing synced policy fields
/// (`board_strict`, `auto_max_steps`, `auto_ceiling_usd`) are written; trust, order and
/// timestamps are never touched. A config for a Space with no local `spaces` row is a
/// no-op — never a fabricated row.
fn upsert_space_config(
    tx: &Transaction<'_>,
    cells: &[(String, serde_json::Value)],
) -> Result<Upsert, ReplaceConflict> {
    let path = cell_text(cells, "space_path").ok_or_else(|| missing_cell("space_path"))?;
    let strict = cell_i64(cells, "board_strict");
    let steps = cell_i64(cells, "auto_max_steps");
    let ceiling = cell_f64(cells, "auto_ceiling_usd");
    let has_steps = cells.iter().any(|(name, _)| name == "auto_max_steps");
    let has_ceiling = cells.iter().any(|(name, _)| name == "auto_ceiling_usd");
    let updated = tx.execute(
        "UPDATE spaces SET board_strict = COALESCE(?2, board_strict),
         auto_max_steps = CASE WHEN ?3 THEN auto_max_steps ELSE ?4 END,
         auto_ceiling_usd = CASE WHEN ?5 THEN auto_ceiling_usd ELSE ?6 END
         WHERE path = ?1",
        params![path, strict, !has_steps, steps, !has_ceiling, ceiling],
    )?;
    if updated == 0 {
        return Ok(Upsert::Skipped);
    }
    Ok(Upsert::Written {
        space_path: Some(path.to_string()),
    })
}

/// Remote-wins `stages` upsert. `sort_order` is local-only and preserved on the update
/// arm; `position_x`/`position_y`/`graph_mirrored` ARE synced projection columns and
/// are written.
fn upsert_stage(
    tx: &Transaction<'_>,
    cells: &[(String, serde_json::Value)],
) -> Result<Upsert, ReplaceConflict> {
    let space_path = cell_text(cells, "space_path").ok_or_else(|| missing_cell("space_path"))?;
    let slug = cell_text(cells, "slug").ok_or_else(|| missing_cell("slug"))?;
    let label = cell_text(cells, "label").ok_or_else(|| missing_cell("label"))?;
    let on_enter = cell_text(cells, "on_enter");
    let on_enter_skill = cell_text(cells, "on_enter_skill");
    let next_slugs = raw_cell(cells, "next_slugs");
    let next_outcomes = raw_cell(cells, "next_outcomes");
    let auto = cell_i64(cells, "auto").unwrap_or(0);
    let prompt_prefix = cell_text(cells, "prompt_prefix");
    let position_x = cell_f64(cells, "position_x");
    let position_y = cell_f64(cells, "position_y");
    let graph_mirrored = cell_i64(cells, "graph_mirrored").unwrap_or(0);
    // A brand-new row needs a locally derived `sort_order` (it is NOT NULL); an
    // existing row keeps its local one — the UPDATE never writes it.
    let sort_order: i64 = tx.query_row(
        "SELECT COALESCE((SELECT MAX(sort_order) FROM stages WHERE space_path = ?1), -1) + 1",
        params![space_path],
        |row| row.get(0),
    )?;
    tx.execute(
        "INSERT INTO stages
           (space_path, slug, label, sort_order, on_enter, on_enter_skill, next_slugs,
            auto, prompt_prefix, position_x, position_y, next_outcomes, graph_mirrored)
         VALUES (?1, ?2, ?3, ?4, COALESCE(?5, 'none'), ?6, ?7, COALESCE(?8, 0), ?9, ?10,
                 ?11, ?12, ?13)
         ON CONFLICT(space_path, slug) DO UPDATE SET
           label = excluded.label,
           on_enter = COALESCE(excluded.on_enter, stages.on_enter),
           on_enter_skill = excluded.on_enter_skill,
           next_slugs = excluded.next_slugs,
           auto = COALESCE(excluded.auto, stages.auto),
           prompt_prefix = excluded.prompt_prefix,
           position_x = excluded.position_x,
           position_y = excluded.position_y,
           next_outcomes = excluded.next_outcomes,
           graph_mirrored = excluded.graph_mirrored",
        params![
            space_path,
            slug,
            label,
            sort_order,
            on_enter,
            on_enter_skill,
            next_slugs,
            auto,
            prompt_prefix,
            position_x,
            position_y,
            next_outcomes,
            graph_mirrored,
        ],
    )?;
    Ok(Upsert::Written {
        space_path: Some(space_path.to_string()),
    })
}

/// Remote-wins `workflow_actions` upsert. Action positions ARE synced projection
/// columns and are written.
fn upsert_workflow_action(
    tx: &Transaction<'_>,
    cells: &[(String, serde_json::Value)],
) -> Result<Upsert, ReplaceConflict> {
    let id = cell_text(cells, "id").ok_or_else(|| missing_cell("id"))?;
    let space_path = cell_text(cells, "space_path").ok_or_else(|| missing_cell("space_path"))?;
    let kind = cell_text(cells, "kind").ok_or_else(|| missing_cell("kind"))?;
    let config_json = raw_cell(cells, "config_json").unwrap_or_else(|| "{}".to_string());
    let label = cell_text(cells, "label");
    let position_x = cell_f64(cells, "position_x");
    let position_y = cell_f64(cells, "position_y");
    let existing: Option<String> = tx
        .query_row(
            "SELECT space_path FROM workflow_actions WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(local_space) = &existing {
        if local_space != space_path {
            return Err(cross_space_conflict("workflow action"));
        }
    }
    tx.execute(
        "INSERT INTO workflow_actions
           (id, space_path, kind, label, config_json, position_x, position_y)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
           kind = excluded.kind,
           label = excluded.label,
           config_json = excluded.config_json,
           position_x = excluded.position_x,
           position_y = excluded.position_y",
        params![
            id,
            space_path,
            kind,
            label,
            config_json,
            position_x,
            position_y
        ],
    )?;
    Ok(Upsert::Written {
        space_path: Some(space_path.to_string()),
    })
}

/// Remote-wins `workflow_edges` upsert. Edge ordering and session fields ARE synced
/// projection columns and are written.
fn upsert_workflow_edge(
    tx: &Transaction<'_>,
    cells: &[(String, serde_json::Value)],
) -> Result<Upsert, ReplaceConflict> {
    let id = cell_text(cells, "id").ok_or_else(|| missing_cell("id"))?;
    let space_path = cell_text(cells, "space_path").ok_or_else(|| missing_cell("space_path"))?;
    let source_kind = cell_text(cells, "source_kind").ok_or_else(|| missing_cell("source_kind"))?;
    let source_id = cell_text(cells, "source_id").ok_or_else(|| missing_cell("source_id"))?;
    let source_port = cell_text(cells, "source_port").unwrap_or("out");
    let target_kind = cell_text(cells, "target_kind").ok_or_else(|| missing_cell("target_kind"))?;
    let target_id = cell_text(cells, "target_id").ok_or_else(|| missing_cell("target_id"))?;
    let session_mode = cell_text(cells, "session_mode").unwrap_or("new");
    let sort_order = cell_i64(cells, "sort_order").unwrap_or(0);
    let auto = cell_i64(cells, "auto").unwrap_or(0);
    let outcome = cell_text(cells, "outcome");
    let existing: Option<String> = tx
        .query_row(
            "SELECT space_path FROM workflow_edges WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(local_space) = &existing {
        if local_space != space_path {
            return Err(cross_space_conflict("workflow edge"));
        }
    }
    tx.execute(
        "INSERT INTO workflow_edges
           (id, space_path, source_kind, source_id, source_port, target_kind, target_id,
            sort_order, auto, outcome, session_mode)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(id) DO UPDATE SET
           source_kind = excluded.source_kind,
           source_id = excluded.source_id,
           source_port = excluded.source_port,
           target_kind = excluded.target_kind,
           target_id = excluded.target_id,
           sort_order = excluded.sort_order,
           auto = excluded.auto,
           outcome = excluded.outcome,
           session_mode = excluded.session_mode",
        params![
            id,
            space_path,
            source_kind,
            source_id,
            source_port,
            target_kind,
            target_id,
            sort_order,
            auto,
            outcome,
            session_mode,
        ],
    )?;
    Ok(Upsert::Written {
        space_path: Some(space_path.to_string()),
    })
}

/// Remote-wins `tasks` upsert. `number` and `sort_order` are local-only and preserved
/// on the update arm; a brand-new row receives locally derived values.
fn upsert_task(
    tx: &Transaction<'_>,
    cells: &[(String, serde_json::Value)],
) -> Result<Upsert, ReplaceConflict> {
    let id = cell_text(cells, "id").ok_or_else(|| missing_cell("id"))?;
    let space_path = cell_text(cells, "space_path").ok_or_else(|| missing_cell("space_path"))?;
    let title = cell_text(cells, "title").ok_or_else(|| missing_cell("title"))?;
    let body = cell_text(cells, "body");
    let spec_path = cell_text(cells, "spec_path");
    let stage_slug = cell_text(cells, "stage_slug").ok_or_else(|| missing_cell("stage_slug"))?;
    let created_at = cell_i64(cells, "created_at").ok_or_else(|| missing_cell("created_at"))?;
    let updated_at = cell_i64(cells, "updated_at").ok_or_else(|| missing_cell("updated_at"))?;
    let tags = raw_cell(cells, "tags");
    let local: Option<String> = tx
        .query_row(
            "SELECT space_path FROM tasks WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(local_space) = &local {
        if local_space != space_path {
            // A Space remap is a record-id change, not a column update — refused rather
            // than moved into another Space's numbering.
            return Err(cross_space_conflict("task"));
        }
    }
    // `number` / `sort_order` are NOT in the UPDATE's SET list — they are local-only.
    // A brand-new row still has to carry them (both are NOT NULL), floored the same way
    // `create_task` does.
    let number: i64 = tx.query_row(
        "SELECT COALESCE((SELECT MAX(number) FROM tasks WHERE space_path = ?1), 0) + 1",
        params![space_path],
        |row| row.get(0),
    )?;
    let sort_order: i64 = tx.query_row(
        "SELECT COALESCE((SELECT MAX(sort_order) FROM tasks WHERE space_path = ?1), -1) + 1",
        params![space_path],
        |row| row.get(0),
    )?;
    tx.execute(
        "INSERT INTO tasks
           (id, space_path, number, title, body, spec_path, stage_slug, sort_order,
            created_at, updated_at, tags)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(id) DO UPDATE SET
           title = excluded.title,
           body = excluded.body,
           spec_path = excluded.spec_path,
           stage_slug = excluded.stage_slug,
           created_at = excluded.created_at,
           updated_at = excluded.updated_at,
           tags = excluded.tags",
        params![
            id, space_path, number, title, body, spec_path, stage_slug, sort_order, created_at,
            updated_at, tags,
        ],
    )?;
    Ok(Upsert::Written {
        space_path: Some(space_path.to_string()),
    })
}

/// Remote-wins `task_artifacts` upsert. Synced child of `tasks`; replaced/deleted in
/// dependency order with its parent.
fn upsert_task_artifact(
    tx: &Transaction<'_>,
    cells: &[(String, serde_json::Value)],
) -> Result<Upsert, ReplaceConflict> {
    let task_id = cell_text(cells, "task_id").ok_or_else(|| missing_cell("task_id"))?;
    let key = cell_text(cells, "key").ok_or_else(|| missing_cell("key"))?;
    let markdown = cell_text(cells, "markdown").ok_or_else(|| missing_cell("markdown"))?;
    let created_at = cell_i64(cells, "created_at").ok_or_else(|| missing_cell("created_at"))?;
    let updated_at = cell_i64(cells, "updated_at").ok_or_else(|| missing_cell("updated_at"))?;
    let parent: Option<String> = tx
        .query_row(
            "SELECT space_path FROM tasks WHERE id = ?1",
            params![task_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(space_path) = parent else {
        // The parent Task is absent from the replacement — the artifact cannot land.
        // This is a pre-flight shape error, not a park: Replace has no park path.
        return Err(missing_parent("task_artifact"));
    };
    tx.execute(
        "INSERT INTO task_artifacts (task_id, key, markdown, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(task_id, key) DO UPDATE SET
           markdown = excluded.markdown,
           updated_at = excluded.updated_at",
        params![task_id, key, markdown, created_at, updated_at],
    )?;
    Ok(Upsert::Written {
        space_path: Some(space_path),
    })
}

/// Remote-wins `remote_task_sessions` upsert. Synced child of `tasks`.
fn upsert_remote_task_session(
    tx: &Transaction<'_>,
    cells: &[(String, serde_json::Value)],
) -> Result<Upsert, ReplaceConflict> {
    let task_id = cell_text(cells, "task_id").ok_or_else(|| missing_cell("task_id"))?;
    let device_id = cell_text(cells, "device_id").ok_or_else(|| missing_cell("device_id"))?;
    let device_name = cell_text(cells, "device_name").ok_or_else(|| missing_cell("device_name"))?;
    let session_id = cell_text(cells, "session_id").ok_or_else(|| missing_cell("session_id"))?;
    let stage_slug = cell_text(cells, "stage_slug");
    let status = cell_text(cells, "status").ok_or_else(|| missing_cell("status"))?;
    let updated_at = cell_i64(cells, "updated_at").ok_or_else(|| missing_cell("updated_at"))?;
    let parent: Option<String> = tx
        .query_row(
            "SELECT space_path FROM tasks WHERE id = ?1",
            params![task_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(space_path) = parent else {
        return Err(missing_parent("remote_task_session"));
    };
    tx.execute(
        "INSERT INTO remote_task_sessions
           (task_id, device_id, device_name, session_id, stage_slug, status, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(task_id, device_id, session_id) DO UPDATE SET
           device_name = excluded.device_name,
           stage_slug = excluded.stage_slug,
           status = excluded.status,
           updated_at = excluded.updated_at",
        params![
            task_id,
            device_id,
            device_name,
            session_id,
            stage_slug,
            status,
            updated_at,
        ],
    )?;
    Ok(Upsert::Written {
        space_path: Some(space_path),
    })
}

/// A globally unique id already exists in another Space — a cross-Space collision is
/// refused rather than moved.
fn cross_space_conflict(kind: &str) -> ReplaceConflict {
    ReplaceConflict::Storage(crate::storage::DbError::Sqlite(
        rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(format!(
            "a {kind} id already exists in another Space — a cross-Space collision is \
             refused rather than moved"
        )))),
    ))
}

/// A child record names a parent Task absent from the replacement.
fn missing_parent(kind: &str) -> ReplaceConflict {
    ReplaceConflict::Storage(crate::storage::DbError::Sqlite(
        rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(format!(
            "a {kind} record names a Task absent from the replacement"
        )))),
    ))
}

/// One cell of text, by column name.
fn cell_text<'c>(cells: &'c [(String, serde_json::Value)], name: &str) -> Option<&'c str> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_str())
}

/// One cell as an optional integer.
fn cell_i64(cells: &[(String, serde_json::Value)], name: &str) -> Option<i64> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_i64())
}

/// One cell as an optional f64.
fn cell_f64(cells: &[(String, serde_json::Value)], name: &str) -> Option<f64> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_f64())
}

/// One cell as the TEXT its column stores (a String cell lands as its own text; every
/// other JSON value keeps `to_string()`).
fn raw_cell(cells: &[(String, serde_json::Value)], name: &str) -> Option<String> {
    let value = cells
        .iter()
        .find(|(column, _)| column == name)
        .map(|(_, value)| value)?;
    match value {
        serde_json::Value::Null => None,
        serde_json::Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}
