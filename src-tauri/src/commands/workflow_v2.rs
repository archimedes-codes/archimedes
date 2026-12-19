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

#[tauri::command]
pub async fn record_workflow_loop_failure(
    space_path: String,
    max_consecutive_failures: Option<i64>,
    db: State<'_, Arc<Db>>,
) -> Result<Option<WorkflowLoopRunRow>, String> {
    run_db(&db, move |db| {
        db.record_workflow_loop_failure(&space_path, max_consecutive_failures)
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

#[tauri::command]
pub async fn replace_workflow_graph(
    space_path: String,
    actions: Vec<WorkflowActionInput>,
    edges: Vec<WorkflowEdgeInput>,
    db: State<'_, Arc<Db>>,
) -> Result<WorkflowGraphRow, String> {
    run_db(&db, move |db| {
        db.replace_workflow_graph(&space_path, &actions, &edges)
    })
    .await
}
