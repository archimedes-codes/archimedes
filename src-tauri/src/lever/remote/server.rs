//! The Target LAN HTTP+SSE server.
//!
//! An axum [`Router`] bound to `0.0.0.0:0` (an ephemeral port) that serves the
//! controller-facing surface of this device. It is mounted ONLY when
//! `controlEnabled` is true and the device is paired — the presence loop in
//! [`super::presence_loop`] owns that gate — and it is torn down (listener
//! stopped, streams dropped, R2 cancellations fired) the moment the gate
//! closes or the app shuts down.
//!
//! # THE ROUTES
//!
//! | method | route | answers |
//! |---|---|---|
//! | GET | `/remote/v1/spaces` | the space registry (read-only) |
//! | GET | `/remote/v1/sessions?includeArchived=true` | stored + live sessions |
//! | GET | `/remote/v1/sessions/recency` | recency as a field (ADR 0075) |
//! | GET | `/remote/v1/sessions/{id}/history` | one session's transcript page |
//! | POST | `/remote/v1/sessions/start` | start a session in a cwd |
//! | POST | `/remote/v1/sessions/resume` | resume a stored session |
//! | POST | `/remote/v1/sessions/prompt` | send a prompt to a live session |
//! | POST | `/remote/v1/sessions/cancel` | cancel an in-flight turn |
//! | POST | `/remote/v1/sessions/close` | close a live session |
//! | POST | `/remote/v1/sessions/compact` | request compaction |
//! | POST | `/remote/v1/sessions/config` | set a session config option |
//! | POST | `/remote/v1/permissions/{request_id}` | the R1 decision (`allow`/`reject`) |
//! | POST | `/remote/v1/interactive/{request_id}` | answer an interactive request |
//! | GET | `/remote/v1/events` | SSE stream of [`RemoteEventFrame`]s |
//!
//! # WHAT IS DELIBERATELY NOT MOUNTED
//!
//! `set_space_trusted`, `save_settings`, `delete_space` and every policy-edit
//! route are NOT here and MUST NOT be added. R1's closed [`RemoteDecision`]
//! type is the structural half of that rule; this route table is the
//! behavioural half.
//!
//! # AUTHENTICATION
//!
//! Every route requires the `Authorization: Bearer <token>` header, verified
//! by [`super::auth`] against lever — same user only, fail-closed on every
//! arm. The `controlEnabled` gate is polled by every handler; `false` means
//! every route refuses with 403.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::response::sse::{Event, Sse};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::broadcast;

use crate::agent::{EventSink, PermissionOutcome, SessionManager};
use crate::lever::remote::auth::{BearerVerifier, Verification};
use crate::lever::remote::events::{RemoteEventBus, RemoteEventFrame};
use crate::lever::remote::permission::{DisconnectTracker, RemoteDecision};
use crate::storage::Db;

/// The server's shared state, carried through axum's `State` extractor.
#[derive(Clone)]
pub struct ServerState {
    /// The session manager every session route delegates to.
    pub sessions: Arc<SessionManager>,
    /// The database the read routes (spaces, history, recency) query.
    pub db: Arc<Db>,
    /// The event sink the write routes need to hand to the manager (start,
    /// resume, config). The managed `Arc<dyn EventSink>` — the tee — so a
    /// remote action reaches the webview exactly like a local one.
    pub sink: Arc<dyn EventSink>,
    /// The event bus the SSE route subscribes to.
    pub bus: RemoteEventBus,
    /// The R2 disconnect tracker: which stream owns which pending permission.
    pub tracker: DisconnectTracker,
    /// The bearer verifier, for routes that authenticate per request.
    pub verifier: Option<BearerVerifier>,
    /// Whether `controlEnabled` is currently set — polled by every handler.
    /// `false` means every route refuses.
    pub control_enabled: Arc<dyn Fn() -> bool + Send + Sync>,
}

/// Build the router.
///
/// The router carries no listener and no shutdown signal — those belong to
/// [`serve`], which binds, serves and gracefully shuts down.
pub fn router(state: ServerState) -> Router {
    Router::new()
        .route("/remote/v1/spaces", get(spaces))
        .route("/remote/v1/sessions", get(sessions))
        .route("/remote/v1/sessions/recency", get(recency))
        .route("/remote/v1/sessions/{id}/history", get(history))
        .route("/remote/v1/sessions/start", post(start))
        .route("/remote/v1/sessions/resume", post(resume))
        .route("/remote/v1/sessions/prompt", post(prompt))
        .route("/remote/v1/sessions/cancel", post(cancel))
        .route("/remote/v1/sessions/close", post(close))
        .route("/remote/v1/sessions/compact", post(compact))
        .route("/remote/v1/sessions/config", post(config))
        .route("/remote/v1/permissions/{request_id}", post(permission))
        .route("/remote/v1/interactive/{request_id}", post(interactive))
        .route("/remote/v1/events", get(events))
        .with_state(state)
}

/// Bind `0.0.0.0:0`, serve `router`, and shut down gracefully on `shutdown`.
///
/// Returns the bound [`LanEndpoint`](super::lan_addrs::LanEndpoint) so the
/// presence loop can put the port and addresses in its beat, and a
/// [`tokio::task::JoinHandle`] that resolves when the server has stopped.
pub async fn serve(
    state: ServerState,
    shutdown: tokio_util::sync::CancellationToken,
) -> Result<(super::lan_addrs::LanEndpoint, tokio::task::JoinHandle<()>), std::io::Error> {
    let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await?;
    let port = listener.local_addr()?.port();
    let addrs = super::lan_addrs::local_advertisable_addrs();
    let endpoint = super::lan_addrs::LanEndpoint { port, addrs };
    let app = router(state);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await;
    });
    Ok((endpoint, handle))
}

// ── the handlers ─────────────────────────────────────────────────────────────

/// `GET /remote/v1/spaces` — the space registry, read-only.
async fn spaces(State(state): State<ServerState>) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match state.db.list_spaces() {
        Ok(spaces) => Json(serde_json::to_value(spaces).unwrap_or(Value::Null)).into_response(),
        Err(e) => internal(&e.to_string()),
    }
}

/// `GET /remote/v1/sessions?includeArchived=true`.
async fn sessions(
    State(state): State<ServerState>,
    axum::extract::Query(query): axum::extract::Query<SessionsQuery>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match state.sessions.list_sessions(query.include_archived).await {
        Ok(list) => Json(serde_json::to_value(list).unwrap_or(Value::Null)).into_response(),
        Err(e) => internal(&e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct SessionsQuery {
    #[serde(default)]
    include_archived: bool,
}

/// `GET /remote/v1/sessions/recency`.
async fn recency(State(state): State<ServerState>) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match state.db.session_recency() {
        Ok(rows) => Json(serde_json::to_value(rows).unwrap_or(Value::Null)).into_response(),
        Err(e) => internal(&e.to_string()),
    }
}

/// `GET /remote/v1/sessions/{id}/history`.
async fn history(State(state): State<ServerState>, Path(id): Path<String>) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match crate::commands::history::history_page(&state.db, &id, None, None) {
        Ok(page) => Json(serde_json::to_value(page).unwrap_or(Value::Null)).into_response(),
        Err(e) => internal(&e.to_string()),
    }
}

/// `POST /remote/v1/sessions/start` — `{cwd}`.
async fn start(State(state): State<ServerState>, Json(body): Json<StartBody>) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match state
        .sessions
        .start_session(body.cwd.into(), &state.sink)
        .await
    {
        Ok(info) => Json(serde_json::to_value(info).unwrap_or(Value::Null)).into_response(),
        Err(e) => bad_request(&e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct StartBody {
    cwd: String,
}

/// `POST /remote/v1/sessions/resume` — `{sessionId, cwd}`.
async fn resume(
    State(state): State<ServerState>,
    Json(body): Json<ResumeBody>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match state
        .sessions
        .resume_session(&body.session_id, body.cwd.into(), &state.sink)
        .await
    {
        Ok(info) => Json(serde_json::to_value(info).unwrap_or(Value::Null)).into_response(),
        Err(e) => bad_request(&e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct ResumeBody {
    #[serde(rename = "sessionId")]
    session_id: String,
    cwd: String,
}

/// `POST /remote/v1/sessions/prompt` — `{sessionId, text}`.
async fn prompt(
    State(state): State<ServerState>,
    Json(body): Json<PromptBody>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match state
        .sessions
        .send_prompt(&body.session_id, body.text)
        .await
    {
        Ok(reason) => Json(serde_json::json!({ "stopReason": reason })).into_response(),
        Err(e) => bad_request(&e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct PromptBody {
    #[serde(rename = "sessionId")]
    session_id: String,
    text: String,
}

/// `POST /remote/v1/sessions/cancel` — `{sessionId}`.
async fn cancel(
    State(state): State<ServerState>,
    Json(body): Json<SessionIdBody>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match state.sessions.cancel_session(&body.session_id).await {
        Ok(()) => Json(serde_json::json!({ "cancelled": true })).into_response(),
        Err(e) => bad_request(&e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct SessionIdBody {
    #[serde(rename = "sessionId")]
    session_id: String,
}

/// `POST /remote/v1/sessions/close` — `{sessionId}`.
async fn close(
    State(state): State<ServerState>,
    Json(body): Json<SessionIdBody>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match state.sessions.close_session(&body.session_id).await {
        Ok(()) => Json(serde_json::json!({ "closed": true })).into_response(),
        Err(e) => bad_request(&e.to_string()),
    }
}

/// `POST /remote/v1/sessions/compact` — `{sessionId, instructions?}`.
async fn compact(
    State(state): State<ServerState>,
    Json(body): Json<CompactBody>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match state
        .sessions
        .compact_session(&body.session_id, body.instructions)
        .await
    {
        Ok(sent) => Json(serde_json::json!({ "sent": sent })).into_response(),
        Err(e) => bad_request(&e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct CompactBody {
    #[serde(rename = "sessionId")]
    session_id: String,
    instructions: Option<String>,
}

/// `POST /remote/v1/sessions/config` — `{sessionId, configId, value}`.
async fn config(
    State(state): State<ServerState>,
    Json(body): Json<ConfigBody>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match state
        .sessions
        .set_config_option(&body.session_id, &body.config_id, &body.value, &state.sink)
        .await
    {
        Ok(options) => Json(serde_json::to_value(options).unwrap_or(Value::Null)).into_response(),
        Err(e) => bad_request(&e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct ConfigBody {
    #[serde(rename = "sessionId")]
    session_id: String,
    #[serde(rename = "configId")]
    config_id: String,
    value: String,
}

/// `POST /remote/v1/permissions/{request_id}` — the R1 decision.
///
/// The body is `{sessionId, decision}` where `decision` is a
/// [`RemoteDecision`], whose `deny_unknown_fields` makes any smuggled
/// `option_id`/`value`/`trust-space` key a 400/422 at the extractor. The
/// translation to [`PermissionOutcome`] can only produce `allow`/`reject`
/// with `value: None`.
async fn permission(
    State(state): State<ServerState>,
    Path(request_id): Path<String>,
    Json(body): Json<PermissionBody>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    // R2: the request was answered, so no disconnect may cancel it. Clear the
    // claim for this (session, request) pair before answering.
    state.tracker.answered(&body.session_id, &request_id);
    match state
        .sessions
        .respond_permission(&body.session_id, &request_id, body.decision.into_outcome())
        .await
    {
        Ok(_) => Json(serde_json::json!({ "answered": true })).into_response(),
        Err(e) => bad_request(&e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct PermissionBody {
    #[serde(rename = "sessionId")]
    session_id: String,
    decision: RemoteDecision,
}

/// `POST /remote/v1/interactive/{request_id}` — `{sessionId, result}`.
async fn interactive(
    State(state): State<ServerState>,
    Path(request_id): Path<String>,
    Json(body): Json<InteractiveBody>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match state
        .sessions
        .respond_interactive_request(&body.session_id, &request_id, body.result)
        .await
    {
        Ok(_) => Json(serde_json::json!({ "answered": true })).into_response(),
        Err(e) => bad_request(&e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct InteractiveBody {
    #[serde(rename = "sessionId")]
    session_id: String,
    result: Value,
}

/// `GET /remote/v1/events` — the SSE stream of [`RemoteEventFrame`]s.
///
/// The stream subscribes to the [`RemoteEventBus`] and emits each frame as an
/// SSE `data:` line. It is verified once at open. When the stream ends for
/// ANY reason — the connection dropped, the server shut down — the R2 guard
/// fires: every request this stream owned and had not answered is cancelled.
async fn events(
    State(state): State<ServerState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    let authorization = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let Some(verifier) = &state.verifier else {
        return (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            Json(json_error("no verifier configured")),
        )
            .into_response();
    };
    match verifier.verify(authorization).await {
        Verification::Verified { .. } => {}
        Verification::Refused(_) => {
            return (
                axum::http::StatusCode::UNAUTHORIZED,
                Json(json_error("bearer verification failed")),
            )
                .into_response();
        }
    }
    let stream_ordinal = state.tracker.register_stream();
    let receiver = state.bus.subscribe();
    // The R2 guard: when this struct is dropped — the stream ended, the
    // connection dropped, or the server shut down — every request this
    // stream owned and had not answered is cancelled.
    let guard = StreamGuard {
        tracker: state.tracker.clone(),
        ordinal: stream_ordinal,
        sessions: state.sessions.clone(),
    };
    let stream = EventStream::new(receiver, guard);
    Sse::new(stream).into_response()
}

/// Holds the R2 state for one SSE stream and fires the disconnect
/// cancellation when dropped.
struct StreamGuard {
    tracker: DisconnectTracker,
    ordinal: u64,
    sessions: Arc<SessionManager>,
}

impl Drop for StreamGuard {
    fn drop(&mut self) {
        // R2: the stream is gone. Cancel every request it owned and had not
        // answered, immediately, through the same path the local UI uses.
        for (session_id, request_id) in self.tracker.drain(self.ordinal) {
            let sessions = self.sessions.clone();
            tokio::spawn(async move {
                let _ = sessions
                    .respond_permission(&session_id, &request_id, PermissionOutcome::Cancelled)
                    .await;
            });
        }
    }
}

/// An SSE event stream over the [`RemoteEventBus`], holding the R2 guard.
struct EventStream {
    inner: futures_util::stream::BoxStream<'static, Result<Event, std::convert::Infallible>>,
    _guard: StreamGuard,
}

impl EventStream {
    fn new(receiver: broadcast::Receiver<RemoteEventFrame>, guard: StreamGuard) -> Self {
        let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
            loop {
                match receiver.recv().await {
                    Ok(frame) => {
                        let data = frame.to_wire().to_string();
                        return Some((
                            Ok::<_, std::convert::Infallible>(Event::default().data(data)),
                            receiver,
                        ));
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => return None,
                }
            }
        })
        .boxed();
        Self {
            inner: stream,
            _guard: guard,
        }
    }
}

impl futures_util::Stream for EventStream {
    type Item = Result<Event, std::convert::Infallible>;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        // Safety: `inner` is a BoxStream, which is `Unpin`; we project through
        // the Pin without moving it.
        let this = unsafe { self.get_unchecked_mut() };
        std::pin::Pin::new(&mut this.inner).poll_next(cx)
    }
}

/// The `controlEnabled` gate, polled by every handler.
fn gate(state: &ServerState) -> bool {
    (state.control_enabled)()
}

/// One JSON error body, lever's `{"error":"…"}` shape.
fn json_error(message: &str) -> Value {
    serde_json::json!({ "error": message })
}

fn forbidden() -> axum::response::Response {
    (
        axum::http::StatusCode::FORBIDDEN,
        Json(json_error("control disabled")),
    )
        .into_response()
}

fn bad_request(message: &str) -> axum::response::Response {
    (
        axum::http::StatusCode::BAD_REQUEST,
        Json(json_error(message)),
    )
        .into_response()
}

fn internal(message: &str) -> axum::response::Response {
    (
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        Json(json_error(message)),
    )
        .into_response()
}
