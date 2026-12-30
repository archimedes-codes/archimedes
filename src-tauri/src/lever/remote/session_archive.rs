//! Target LAN routes for listing and archiving sessions.

use axum::extract::{Query, State};
use axum::response::IntoResponse;
use axum::Json;
use serde::Deserialize;
use serde_json::Value;

use super::server::{forbidden, gate, internal, ServerState};

#[derive(Debug, Deserialize)]
pub(super) struct SessionsQuery {
    // The controller proxy sends the camelCase wire spelling
    // (`includeArchived=true`); serde must alias it onto the snake_case field
    // or the key is silently ignored and the field defaults to `false`, which
    // would drop archived sessions from the remote boot.
    #[serde(default, alias = "includeArchived")]
    include_archived: bool,
}

/// `GET /remote/v1/sessions?includeArchived=true`.
pub(super) async fn sessions(
    State(state): State<ServerState>,
    Query(query): Query<SessionsQuery>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match state.sessions.list_sessions(query.include_archived).await {
        Ok(list) => {
            let annotated =
                crate::commands::history::annotate_listed_sessions(&state.sessions, list);
            Json(serde_json::to_value(annotated).unwrap_or(Value::Null)).into_response()
        }
        Err(e) => internal(&e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct ArchiveBody {
    #[serde(rename = "sessionId")]
    session_id: String,
    archived: bool,
}

/// `POST /remote/v1/sessions/archive` — `{sessionId, archived}`.
pub(super) async fn archive(
    State(state): State<ServerState>,
    Json(body): Json<ArchiveBody>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    let is_live = state.workers.test_is_attached(&body.session_id)
        || state
            .sessions
            .live_session_states()
            .contains_key(&body.session_id);
    match crate::commands::history::set_session_archived_core(
        state.db.as_ref(),
        state.batched.as_ref(),
        &body.session_id,
        body.archived,
        is_live,
    ) {
        Ok(matched) => Json(serde_json::json!({ "archived": matched })).into_response(),
        Err(e) => internal(&e.to_string()),
    }
}
