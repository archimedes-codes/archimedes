//! Tauri commands for Workflows v2: edge-level transition rules, Action nodes
//! (`Then` / `Pull next`), mutable Session stage tracking, and Ralph loop runs.

use std::sync::Arc;

use tauri::State;

use crate::storage::{
    Db, FieldPatch, LoopStepVerdict, WorkflowActionInput, WorkflowActionRow, WorkflowEdgeInput,
    WorkflowEdgeRow, WorkflowGraphRow, WorkflowLoopRunRow,
};

async fn run_db<T, F>(db: &State<'_, Arc<Db>>, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&Db) -> Result<T, crate::storage::BoardError> + Send + 'static,
{
    let db = db.inner().clone();
    tokio::task::spawn_blocking(move || f(&db).map_err(|e| e.to_string()))
        .await
        .map_err(|e| format!("workflow task join error: {e}"))?
}

#[tauri::command]
pub async fn get_workflow_graph(
    space_path: String,
    db: State<'_, Arc<Db>>,
) -> Result<WorkflowGraphRow, String> {
    run_db(&db, move |db| db.get_workflow_graph(&space_path)).await
}

/// `sort_order` is the SPLICE's position and is `None` for an ordinary append. A fresh
/// edge id cannot be matched to the row it replaces, so without it the replacement lands
/// after the source's remaining edges (`MAX(sort_order) + 1`) and `advise.rs`'s
/// head-is-the-default rule resolves a DIFFERENT connection than the one the person
/// split.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn upsert_workflow_edge(
    space_path: String,
    id: Option<String>,
    source_kind: String,
    source_id: String,
    source_port: String,
    target_kind: String,
    target_id: String,
    auto: bool,
    outcome: Option<String>,
    session_mode: String,
    sort_order: Option<i64>,
    db: State<'_, Arc<Db>>,
) -> Result<WorkflowEdgeRow, String> {
    run_db(&db, move |db| {
        db.upsert_workflow_edge(
            &space_path,
            id.as_deref(),
            &source_kind,
            &source_id,
            &source_port,
            &target_kind,
            &target_id,
            auto,
            outcome.as_deref(),
            &session_mode,
            sort_order,
        )
    })
    .await
}

#[tauri::command]
pub async fn update_workflow_edge(
    space_path: String,
    edge_id: String,
    auto: Option<bool>,
    outcome: Option<Option<String>>,
    session_mode: Option<String>,
    db: State<'_, Arc<Db>>,
) -> Result<WorkflowEdgeRow, String> {
    run_db(&db, move |db| {
        // OWNED, then borrowed: `outcome` is MOVED into this closure, so a patch
        // borrowed from the `value` inside its arm would borrow a local that dies at the
        // end of the arm. `Set` carries a `&str`, so the string has to outlive the patch
        // — and the only thing here that can is a binding declared beside it.
        let owned_outcome = outcome;
        let outcome_patch = match &owned_outcome {
            Some(Some(value)) => FieldPatch::Set(value),
            Some(None) => FieldPatch::Clear,
            None => FieldPatch::Keep,
        };
        db.update_workflow_edge(
            &space_path,
            &edge_id,
            auto,
            outcome_patch,
            session_mode.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub async fn delete_workflow_edge(
    space_path: String,
    edge_id: String,
    db: State<'_, Arc<Db>>,
) -> Result<(), String> {
    run_db(&db, move |db| {
        db.delete_workflow_edge(&space_path, &edge_id)
    })
    .await
}

#[tauri::command]
pub async fn create_workflow_action(
    space_path: String,
    kind: String,
    label: Option<String>,
    config_json: String,
    position_x: Option<f64>,
    position_y: Option<f64>,
    db: State<'_, Arc<Db>>,
) -> Result<WorkflowActionRow, String> {
    let pos = match (position_x, position_y) {
        (Some(x), Some(y)) => Some((x, y)),
        (None, None) => None,
        _ => return Err("position_x and position_y must both be set or both null".to_string()),
    };
    run_db(&db, move |db| {
        db.create_workflow_action(&space_path, &kind, label.as_deref(), &config_json, pos)
    })
    .await
}

#[tauri::command]
pub async fn update_workflow_action(
    space_path: String,
    action_id: String,
    label: Option<Option<String>>,
    config_json: Option<String>,
    db: State<'_, Arc<Db>>,
) -> Result<WorkflowActionRow, String> {
    run_db(&db, move |db| {
        let owned_label = label;
        let label_patch = match &owned_label {
            Some(Some(value)) => FieldPatch::Set(value),
            Some(None) => FieldPatch::Clear,
            None => FieldPatch::Keep,
        };
        db.update_workflow_action(&space_path, &action_id, label_patch, config_json.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn delete_workflow_action(
    space_path: String,
    action_id: String,
    db: State<'_, Arc<Db>>,
) -> Result<(), String> {
    run_db(&db, move |db| {
        db.delete_workflow_action(&space_path, &action_id)
    })
    .await
}

#[tauri::command]
pub async fn set_workflow_action_position(
    space_path: String,
    action_id: String,
    position_x: Option<f64>,
    position_y: Option<f64>,
    db: State<'_, Arc<Db>>,
) -> Result<(), String> {
    let pos = match (position_x, position_y) {
        (Some(x), Some(y)) => Some((x, y)),
        (None, None) => None,
        _ => return Err("position_x and position_y must both be set or both null".to_string()),
    };
    run_db(&db, move |db| {
        db.set_workflow_action_position(&space_path, &action_id, pos)
    })
    .await
}

#[tauri::command]
pub async fn update_task_session_stage(
    task_id: String,
    session_id: String,
    stage_slug: String,
    db: State<'_, Arc<Db>>,
) -> Result<(), String> {
    run_db(&db, move |db| {
        db.update_task_session_stage(&task_id, &session_id, &stage_slug)
    })
    .await
}

#[tauri::command]
pub async fn step_workflow_loop(
    space_path: String,
    action_id: String,
    origin_task_id: Option<String>,
    cost_delta_usd: Option<f64>,
    running_session_ids: Vec<String>,
    db: State<'_, Arc<Db>>,
) -> Result<LoopStepVerdict, String> {
    run_db(&db, move |db| {
        db.step_workflow_loop(
            &space_path,
            &action_id,
            origin_task_id.as_deref(),
            cost_delta_usd,
            &running_session_ids,
        )
    })
    .await
}

/// `loop_action_id` and `origin_task_id` are the FAILURE'S IDENTITY, and storage is the
/// authority that checks it: a caller whose graph cache is cold still submits, and a run
/// that is not this action's — or whose loop did not select this task — declines rather
/// than being charged by a card that never joined the loop.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn record_workflow_loop_failure(
    space_path: String,
    max_consecutive_failures: Option<i64>,
    loop_action_id: Option<String>,
    origin_task_id: Option<String>,
    db: State<'_, Arc<Db>>,
) -> Result<Option<WorkflowLoopRunRow>, String> {
    run_db(&db, move |db| {
        db.record_workflow_loop_failure(
            &space_path,
            max_consecutive_failures,
            loop_action_id.as_deref(),
            origin_task_id.as_deref(),
        )
    })
    .await
}

/// Which loop run a Task is reserved under, or `null`. The composer's settle path reads
/// it to credit the loop's task counter for a queue pull, which is the one place a
/// `maxTasks` bound can otherwise never be reached.
#[tauri::command]
pub async fn workflow_loop_run_for_session(
    session_id: String,
    db: State<'_, Arc<Db>>,
) -> Result<Option<WorkflowLoopRunRow>, String> {
    run_db(&db, move |db| db.workflow_loop_run_for_session(&session_id)).await
}

/// Credit one completed loop Task, named by the SESSION whose turn just settled.
#[tauri::command]
pub async fn credit_workflow_loop_task_for_session(
    session_id: String,
    db: State<'_, Arc<Db>>,
) -> Result<Option<WorkflowLoopRunRow>, String> {
    run_db(&db, move |db| {
        db.credit_workflow_loop_task_for_session(&session_id)
    })
    .await
}

/// Give a Task back that a loop selected but never started — the reservation's release.
#[tauri::command]
pub async fn release_workflow_loop_pick(
    loop_run_id: String,
    task_id: String,
    db: State<'_, Arc<Db>>,
) -> Result<(), String> {
    run_db(&db, move |db| {
        db.release_workflow_loop_pick(&loop_run_id, &task_id)
    })
    .await
}

#[tauri::command]
pub async fn close_workflow_loop(
    space_path: String,
    stop_reason: String,
    db: State<'_, Arc<Db>>,
) -> Result<(), String> {
    run_db(&db, move |db| {
        db.close_workflow_loop(&space_path, &stop_reason)
    })
    .await
}

/// The fixed terminal outcome of a whole-graph workflow replacement. Callers can
/// supply ONLY the variant and the two numeric counts — no arbitrary log text,
/// no error string, no category, no Space path, no IDs, no labels, no config
/// JSON, no document names, no file paths, no positions, no raw SQL values.
/// ADR 0110 supports the no-user-content rule. The committed arm deliberately
/// adds ONE non-error line to the ALWAYS-ON diagnostics channel: it is the
/// per-gesture replacement outcome signal, and its volume stays bounded to one
/// line per replacement. The exactly ONE terminal line per replacement — with no
/// start event and no per-stage events — is this call site's own bounded policy.
enum ReplacementOutcome {
    Committed,
    Failed,
}

/// Format the fixed diagnostics line for a workflow-graph replacement terminal
/// event. The line is entirely determined by the enum variant and the two
/// counts, so callers cannot inject user content into the always-on
/// diagnostics channel.
fn workflow_graph_replace_diagnostic(
    outcome: ReplacementOutcome,
    actions: usize,
    edges: usize,
) -> String {
    let event = match outcome {
        ReplacementOutcome::Committed => "committed",
        ReplacementOutcome::Failed => "failed",
    };
    format!("workflow-graph-replace:{event} actions={actions} edges={edges}")
}

#[tauri::command]
pub async fn replace_workflow_graph(
    space_path: String,
    actions: Vec<WorkflowActionInput>,
    edges: Vec<WorkflowEdgeInput>,
    db: State<'_, Arc<Db>>,
) -> Result<WorkflowGraphRow, String> {
    // Capture the input counts BEFORE the vectors move into the closure — the
    // failed terminal event reports these, the committed event reports the
    // returned graph's counts.
    let input_actions = actions.len();
    let input_edges = edges.len();
    let result = run_db(&db, move |db| {
        db.replace_workflow_graph(&space_path, &actions, &edges)
    })
    .await;
    // Exactly ONE terminal event per replacement. On success the returned
    // graph's counts are the authoritative ones; on failure the input counts
    // are all that is known. The original result is returned unchanged, so
    // diagnostics never alter success or the frontend's error path.
    match &result {
        Ok(graph) => crate::agent::diagnostics::record(&workflow_graph_replace_diagnostic(
            ReplacementOutcome::Committed,
            graph.actions.len(),
            graph.edges.len(),
        )),
        Err(_) => crate::agent::diagnostics::record(&workflow_graph_replace_diagnostic(
            ReplacementOutcome::Failed,
            input_actions,
            input_edges,
        )),
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{workflow_graph_replace_diagnostic, ReplacementOutcome};

    #[test]
    fn committed_form_is_fixed_with_numeric_counts() {
        assert_eq!(
            workflow_graph_replace_diagnostic(ReplacementOutcome::Committed, 2, 8),
            "workflow-graph-replace:committed actions=2 edges=8"
        );
    }

    #[test]
    fn failed_form_is_fixed_with_numeric_counts() {
        assert_eq!(
            workflow_graph_replace_diagnostic(ReplacementOutcome::Failed, 2, 8),
            "workflow-graph-replace:failed actions=2 edges=8"
        );
    }

    #[test]
    fn counts_interpolate_without_any_other_text() {
        assert_eq!(
            workflow_graph_replace_diagnostic(ReplacementOutcome::Committed, 0, 0),
            "workflow-graph-replace:committed actions=0 edges=0"
        );
        assert_eq!(
            workflow_graph_replace_diagnostic(ReplacementOutcome::Failed, 17, 3),
            "workflow-graph-replace:failed actions=17 edges=3"
        );
    }
}
