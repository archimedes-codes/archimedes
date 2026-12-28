//! Read-only workflow validation for a corpus replacement.
//!
//! The ordinary graph verbs validate one edit against the current database. Replace
//! instead applies a whole snapshot, so a record can name a row that is also being
//! deleted. Preflight therefore computes the deletion plan first and validates the
//! graph that would remain. No writes happen in this module.

use std::collections::{HashMap, HashSet};

use rusqlite::{OptionalExtension, Transaction};

use crate::lever::ids;
use crate::lever::schema::RecordKind;

use super::lever_replace::{absent_in_scope_rows, ReplaceConflict, ResolvedRecord};
use super::lever_scope::{cell_text, is_linked_space, stored_space_paths_match};
use super::workflow_v2::{
    validate_action_kind, validate_endpoint_kind, validate_session_mode, ACTION_KIND_PULL_NEXT,
    ACTION_KIND_SEQUENCE,
};

pub(super) fn validate_workflow_records(
    tx: &Transaction<'_>,
    resolved: &[ResolvedRecord],
    remote_identities: &HashSet<(RecordKind, String)>,
) -> Result<(), ReplaceConflict> {
    let deleted = deleted_graph_identities(tx, remote_identities)?;
    let mut stages = local_stages(tx, &deleted)?;
    let mut actions = local_actions(tx, &deleted)?;
    let mut incoming_action_ids: HashSet<(String, String)> = HashSet::new();
    let mut edges = local_edges(tx, &deleted)?;

    for record in resolved.iter().filter(|record| !record.record.deleted) {
        match record.record.kind {
            RecordKind::Stage => {
                let path = graph_space_key(required(record, "space_path", "stages")?);
                let slug = required(record, "slug", "stages")?;
                if slug.trim().is_empty() {
                    return Err(invalid("stages"));
                }
                stages.entry(path).or_default().insert(slug.to_string());
            }
            RecordKind::WorkflowAction => {
                let path = graph_space_key(required(record, "space_path", "workflow_actions")?);
                let id = required(record, "id", "workflow_actions")?;
                let kind = required(record, "kind", "workflow_actions")?;
                validate_action_kind(kind).map_err(|_| invalid("workflow_actions"))?;
                if id.trim().is_empty() {
                    return Err(invalid("workflow_actions"));
                }
                if !incoming_action_ids.insert((path.clone(), id.to_string())) {
                    return Err(invalid("workflow_actions"));
                }
                let by_id = actions.entry(path).or_default();
                by_id.insert(id.to_string(), kind.to_string());
            }
            RecordKind::WorkflowEdge => {
                let mut edge = WorkflowEdge::from_cells(&record.cells)?;
                validate_endpoint_kind(&edge.source_kind)
                    .and_then(|_| validate_endpoint_kind(&edge.target_kind))
                    .and_then(|_| validate_session_mode(&edge.session_mode))
                    .map_err(|_| invalid("workflow_edges"))?;
                if edge.source_kind == edge.target_kind && edge.source_id == edge.target_id {
                    return Err(invalid("workflow_edges"));
                }
                edge.space_path = graph_space_key(&edge.space_path);
                let path_edges = edges.entry(edge.space_path.clone()).or_default();
                if let Some(existing) = path_edges.iter_mut().find(|other| other.id == edge.id) {
                    *existing = edge;
                } else {
                    path_edges.push(edge);
                }
            }
            _ => {}
        }
    }

    for (path, path_edges) in &edges {
        let stage_slugs = stages.get(path).cloned().unwrap_or_default();
        let action_kinds = actions.get(path).cloned().unwrap_or_default();
        for edge in path_edges {
            validate_endpoint(
                tx,
                path,
                &stage_slugs,
                &action_kinds,
                &edge.source_kind,
                &edge.source_id,
            )?;
            validate_endpoint(
                tx,
                path,
                &stage_slugs,
                &action_kinds,
                &edge.target_kind,
                &edge.target_id,
            )?;
        }
        validate_sequence_rules(&action_kinds, path_edges)?;
    }

    validate_stage_transitions(tx, resolved, &stages, &deleted, remote_identities)
}

fn deleted_graph_identities(
    tx: &Transaction<'_>,
    remote_identities: &HashSet<(RecordKind, String)>,
) -> Result<HashSet<(RecordKind, String)>, ReplaceConflict> {
    let mut deleted = HashSet::new();
    for kind in [
        RecordKind::Stage,
        RecordKind::WorkflowAction,
        RecordKind::WorkflowEdge,
    ] {
        for row in absent_in_scope_rows(tx, kind, remote_identities)? {
            deleted.insert((kind, row.identity));
        }
    }
    Ok(deleted)
}

fn local_stages(
    tx: &Transaction<'_>,
    deleted: &HashSet<(RecordKind, String)>,
) -> Result<HashMap<String, HashSet<String>>, ReplaceConflict> {
    let rows: Vec<(String, String)> = tx
        .prepare("SELECT space_path, slug FROM stages")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut stages: HashMap<String, HashSet<String>> = HashMap::new();
    for (path, slug) in rows {
        if !deleted.contains(&(RecordKind::Stage, identity(&path, &slug)))
            && is_linked_space(tx, &path)?
        {
            stages
                .entry(graph_space_key(&path))
                .or_default()
                .insert(slug);
        }
    }
    Ok(stages)
}

fn local_actions(
    tx: &Transaction<'_>,
    deleted: &HashSet<(RecordKind, String)>,
) -> Result<HashMap<String, HashMap<String, String>>, ReplaceConflict> {
    let rows: Vec<(String, String, String)> = tx
        .prepare("SELECT space_path, id, kind FROM workflow_actions")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mut actions: HashMap<String, HashMap<String, String>> = HashMap::new();
    for (path, id, kind) in rows {
        if !deleted.contains(&(RecordKind::WorkflowAction, id.clone()))
            && is_linked_space(tx, &path)?
        {
            actions
                .entry(graph_space_key(&path))
                .or_default()
                .insert(id, kind);
        }
    }
    Ok(actions)
}

fn local_edges(
    tx: &Transaction<'_>,
    deleted: &HashSet<(RecordKind, String)>,
) -> Result<HashMap<String, Vec<WorkflowEdge>>, ReplaceConflict> {
    let rows: Vec<WorkflowEdge> = tx
        .prepare(
            "SELECT id, space_path, source_kind, source_id, target_kind, target_id, session_mode \
             FROM workflow_edges",
        )?
        .query_map([], |row| {
            Ok(WorkflowEdge {
                id: row.get(0)?,
                space_path: row.get(1)?,
                source_kind: row.get(2)?,
                source_id: row.get(3)?,
                target_kind: row.get(4)?,
                target_id: row.get(5)?,
                session_mode: row.get(6)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut edges: HashMap<String, Vec<WorkflowEdge>> = HashMap::new();
    for mut edge in rows {
        if !deleted.contains(&(RecordKind::WorkflowEdge, edge.id.clone()))
            && is_linked_space(tx, &edge.space_path)?
        {
            edge.space_path = graph_space_key(&edge.space_path);
            edges.entry(edge.space_path.clone()).or_default().push(edge);
        }
    }
    Ok(edges)
}

#[derive(Debug)]
struct WorkflowEdge {
    id: String,
    space_path: String,
    source_kind: String,
    source_id: String,
    target_kind: String,
    target_id: String,
    session_mode: String,
}

impl WorkflowEdge {
    fn from_cells(cells: &[(String, serde_json::Value)]) -> Result<Self, ReplaceConflict> {
        let text = |name: &str| cell_text(cells, name).map(str::to_string);
        let (
            Some(id),
            Some(space_path),
            Some(source_kind),
            Some(source_id),
            Some(target_kind),
            Some(target_id),
        ) = (
            text("id"),
            text("space_path"),
            text("source_kind"),
            text("source_id"),
            text("target_kind"),
            text("target_id"),
        )
        else {
            return Err(invalid("workflow_edges"));
        };
        Ok(Self {
            id,
            space_path,
            source_kind,
            source_id,
            target_kind,
            target_id,
            session_mode: text("session_mode").unwrap_or_else(|| "new".to_string()),
        })
    }
}

fn validate_endpoint(
    tx: &Transaction<'_>,
    path: &str,
    stages: &HashSet<String>,
    actions: &HashMap<String, String>,
    kind: &str,
    id: &str,
) -> Result<(), ReplaceConflict> {
    let present = match kind {
        "stage" => stages.contains(id),
        "action" => actions.contains_key(id),
        _ => return Err(invalid("workflow_edges")),
    };
    if present {
        return Ok(());
    }
    // A row that exists locally but is in the deletion plan is a dependent
    // conflict, not a malformed remote record. Refuse it now because a tombstone
    // for that row can be processed before an incoming edge is upserted.
    if local_endpoint_exists(tx, path, kind, id)? {
        return Err(ReplaceConflict::Dependent {
            table: "workflow_edges",
            count: 1,
        });
    }
    Err(invalid("workflow_edges"))
}

fn local_endpoint_exists(
    tx: &Transaction<'_>,
    path: &str,
    kind: &str,
    id: &str,
) -> Result<bool, ReplaceConflict> {
    match kind {
        "action" => {
            let stored: Option<String> = tx
                .query_row(
                    "SELECT space_path FROM workflow_actions WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(stored.is_some_and(|stored| stored_space_paths_match(&stored, path)))
        }
        "stage" => {
            let stored: Vec<String> = tx
                .prepare("SELECT space_path FROM stages WHERE slug = ?1")?
                .query_map([id], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            Ok(stored
                .iter()
                .any(|stored| stored_space_paths_match(stored, path)))
        }
        _ => Ok(false),
    }
}

fn validate_sequence_rules(
    actions: &HashMap<String, String>,
    edges: &[WorkflowEdge],
) -> Result<(), ReplaceConflict> {
    for edge in edges {
        if edge.source_kind == "action"
            && edge.target_kind == "action"
            && actions.get(&edge.source_id).map(String::as_str) == Some(ACTION_KIND_SEQUENCE)
            && actions.get(&edge.target_id).map(String::as_str) == Some(ACTION_KIND_SEQUENCE)
        {
            return Err(invalid("workflow_edges"));
        }
        if edge.source_kind != "action"
            || actions.get(&edge.source_id).map(String::as_str) != Some(ACTION_KIND_SEQUENCE)
        {
            continue;
        }
        let others: Vec<_> = edges
            .iter()
            .filter(|other| {
                other.source_kind == "action"
                    && other.source_id == edge.source_id
                    && other.id != edge.id
            })
            .collect();
        if edge.target_kind == "stage" && others.iter().any(|other| other.target_kind == "stage") {
            return Err(invalid("workflow_edges"));
        }
        if edge.target_kind == "action"
            && actions.get(&edge.target_id).map(String::as_str) == Some(ACTION_KIND_PULL_NEXT)
            && others.iter().any(|other| {
                other.target_kind == "action"
                    && actions.get(&other.target_id).map(String::as_str)
                        == Some(ACTION_KIND_PULL_NEXT)
            })
        {
            return Err(invalid("workflow_edges"));
        }
    }
    Ok(())
}

pub(super) fn validate_task_stage_references(
    tx: &Transaction<'_>,
    resolved: &[ResolvedRecord],
    remote_identities: &HashSet<(RecordKind, String)>,
) -> Result<(), ReplaceConflict> {
    let deleted = deleted_graph_identities(tx, remote_identities)?;
    let mut stages = local_stages(tx, &deleted)?;
    for record in resolved
        .iter()
        .filter(|record| record.record.kind == RecordKind::Stage && !record.record.deleted)
    {
        let path = graph_space_key(required(record, "space_path", "stages")?);
        let slug = required(record, "slug", "stages")?;
        stages.entry(path).or_default().insert(slug.to_string());
    }
    for record in resolved
        .iter()
        .filter(|record| record.record.kind == RecordKind::Task && !record.record.deleted)
    {
        let stored_path = required(record, "space_path", "tasks")?;
        // Replace deliberately preserves unlinked machine-local rows. The final-snapshot
        // invariant applies to the synced corpus, not to those preserved rows.
        if !is_linked_space(tx, stored_path)? {
            continue;
        }
        let path = graph_space_key(stored_path);
        let slug = required(record, "stage_slug", "tasks")?;
        if !stages.get(&path).is_some_and(|slugs| slugs.contains(slug)) {
            // A linked local Stage that is itself absent from the snapshot is a
            // dependent-reference conflict, not a malformed Task. Keep the established
            // refusal shape while still rejecting a Stage that does not exist at all.
            if local_stage_exists(tx, stored_path, slug)? {
                return Err(ReplaceConflict::Dependent {
                    table: "tasks",
                    count: 1,
                });
            }
            return Err(invalid("tasks"));
        }
    }
    Ok(())
}

fn validate_stage_transitions(
    tx: &Transaction<'_>,
    resolved: &[ResolvedRecord],
    stages: &HashMap<String, HashSet<String>>,
    deleted: &HashSet<(RecordKind, String)>,
    remote_identities: &HashSet<(RecordKind, String)>,
) -> Result<(), ReplaceConflict> {
    for record in resolved
        .iter()
        .filter(|record| record.record.kind == RecordKind::Stage && !record.record.deleted)
    {
        let path = graph_space_key(required(record, "space_path", "stages")?);
        let slug = required(record, "slug", "stages")?;
        let next_slugs = raw_cell(&record.cells, "next_slugs");
        let malformed_next_slugs = next_slugs.is_some();
        let next_outcomes = raw_cell(&record.cells, "next_outcomes");
        let next = super::stages::lenient_next_slugs(next_slugs);
        let outcomes = super::stages::lenient_next_outcomes(next_outcomes);
        if next.is_none() && malformed_next_slugs {
            return Err(invalid("stages"));
        }
        if let Some(next) = next {
            if outcomes.is_some_and(|outcomes| outcomes.len() != next.len()) {
                return Err(invalid("stages"));
            }
            let stage_slugs = stages
                .get(&graph_space_key(&path))
                .cloned()
                .unwrap_or_default();
            for destination in next {
                if destination == slug {
                    return Err(invalid("stages"));
                }
                if !stage_slugs.contains(&destination) {
                    if local_stage_exists(tx, &path, &destination)? {
                        return Err(ReplaceConflict::Dependent {
                            table: "stages",
                            count: 1,
                        });
                    }
                    return Err(invalid("stages"));
                }
            }
        }
    }

    // Existing local transitions matter only for rows the snapshot does not replace.
    // A surviving row may not point at a destination the replacement removes; an
    // overwritten row's old edge has already been superseded by the snapshot.
    let rows: Vec<(String, String, Option<String>)> = tx
        .prepare("SELECT space_path, slug, next_slugs FROM stages")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    for (path, slug, next_slugs) in rows {
        if deleted.contains(&(RecordKind::Stage, identity(&path, &slug)))
            || remote_identities.contains(&(RecordKind::Stage, identity(&path, &slug)))
        {
            continue;
        }
        let Some(next) = super::stages::lenient_next_slugs(next_slugs) else {
            continue;
        };
        let stage_slugs = stages.get(&path).cloned().unwrap_or_default();
        for destination in next {
            if !stage_slugs.contains(&destination)
                && deleted.contains(&(RecordKind::Stage, identity(&path, &destination)))
            {
                return Err(ReplaceConflict::Dependent {
                    table: "stages",
                    count: 1,
                });
            }
        }
    }
    Ok(())
}

fn local_stage_exists(
    tx: &Transaction<'_>,
    path: &str,
    slug: &str,
) -> Result<bool, ReplaceConflict> {
    let stored: Vec<String> = tx
        .prepare("SELECT space_path FROM stages WHERE slug = ?1")?
        .query_map([slug], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(stored
        .iter()
        .any(|stored| stored_space_paths_match(stored, path)))
}

fn graph_space_key(path: &str) -> String {
    super::seams::space_key(path).unwrap_or_else(|| path.to_string())
}

fn required<'a>(
    record: &'a ResolvedRecord,
    name: &str,
    table: &'static str,
) -> Result<&'a str, ReplaceConflict> {
    cell_text(&record.cells, name).ok_or_else(|| invalid(table))
}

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

fn identity(path: &str, slug: &str) -> String {
    format!("{path}{}{slug}", ids::RECORD_ID_DELIMITER)
}

fn invalid(table: &'static str) -> ReplaceConflict {
    ReplaceConflict::Invalid { table, count: 1 }
}
