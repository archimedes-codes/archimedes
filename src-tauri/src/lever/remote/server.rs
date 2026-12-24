//! The Target LAN HTTPS+SSE server.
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
use std::time::Duration;

use axum::extract::{Path, State};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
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
    /// The Target's persisted TLS identity. `serve` refuses to bind without it;
    /// there is deliberately no plaintext production listener fallback.
    pub tls_identity: Option<Arc<super::tls_identity::TlsIdentity>>,
    /// Whether `controlEnabled` is currently set — polled by every handler.
    /// `false` means every route refuses.
    pub control_enabled: Arc<dyn Fn() -> bool + Send + Sync>,
}

/// How often an open controller stream re-checks its bearer and the control
/// gate. This is deliberately independent of the presence beat: a revocation
/// must end an existing stream even while no new beat is due.
pub const STREAM_REVERIFY_INTERVAL: Duration = Duration::from_secs(30);

/// How often an idle SSE stream emits a comment. A dead TCP peer is detected by
/// the write failing; a healthy peer sees traffic even when the event bus is
/// quiet.
pub const STREAM_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);

/// How often an idle stream polls the local control gate. The bearer is still
/// re-verified on the 30 s cadence above; this shorter gate poll makes a local
/// disable observable without waiting for a lever request.
pub const STREAM_GATE_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Build the router.
///
/// The router carries no listener and no shutdown signal — those belong to
/// [`serve`], which binds, serves and gracefully shuts down.
pub fn router(state: ServerState) -> Router {
    let auth_state = state.clone();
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
        // `route_layer` covers the routes declared above. Routes added after
        // this call need their own layer; do not move this call above new
        // routes and assume the authentication middleware follows them.
        .route_layer(middleware::from_fn_with_state(
            auth_state,
            authenticate_and_gate,
        ))
        .with_state(state)
}

/// Authenticate and gate one request before it reaches a route handler.
///
/// There is intentionally no per-handler auth bypass: `/remote/v1/events` is
/// the only route whose response is long-lived, and its stream performs the
/// additional periodic checks below. A missing verifier is a refusal, never an
/// open route.
async fn authenticate_and_gate(
    State(state): State<ServerState>,
    request: axum::extract::Request,
    next: Next,
) -> axum::response::Response {
    if !(state.control_enabled)() {
        return forbidden();
    }
    let Some(verifier) = state.verifier.as_ref() else {
        return unauthorized("no verifier configured");
    };
    let authorization = request
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok());
    match verifier.verify(authorization).await {
        Verification::Verified { .. } => next.run(request).await,
        Verification::Refused(_) => unauthorized("bearer verification failed"),
    }
}

/// Bind a dual-stack listener, serve `router`, and shut down gracefully on
/// `shutdown`.
///
/// Tries an IPv6 wildcard socket with `IPV6_V6ONLY` off, accepting BOTH IPv4
/// and IPv6 on one socket — matching the families the beat advertises. The old
/// `0.0.0.0` IPv4-only bind advertised IPv6 ULA addresses no socket accepted.
/// Falls back to the IPv4 wildcard (and IPv4-only advertisement) where the
/// platform refuses the dual-stack bind.
///
/// Returns the bound [`LanEndpoint`](super::lan_addrs::LanEndpoint) and a
/// [`tokio::task::JoinHandle`] that resolves when the server has stopped.
pub async fn serve(
    state: ServerState,
    shutdown: tokio_util::sync::CancellationToken,
) -> Result<(super::lan_addrs::LanEndpoint, tokio::task::JoinHandle<()>), std::io::Error> {
    let identity = state.tls_identity.clone().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the Target LAN server requires a persisted TLS identity",
        )
    })?;
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let tls_config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(std::io::Error::other)?
        .with_no_client_auth()
        .with_single_cert(identity.certificate_chain(), identity.private_key())
        .map_err(std::io::Error::other)?;

    use socket2::{Domain, Protocol, Socket, Type};

    // Dual-stack first; IPv4-only fallback where the platform refuses it.
    let (listener, dual_stack): (tokio::net::TcpListener, bool) =
        match Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP)) {
            Ok(socket) => {
                let _ = socket.set_only_v6(false);
                let bind_addr: std::net::SocketAddr = "[::]:0".parse().unwrap();
                if socket.bind(&bind_addr.into()).is_ok() && socket.listen(128).is_ok() {
                    socket.set_nonblocking(true).expect("socket nonblocking");
                    let std_listener: std::net::TcpListener = socket.into();
                    let listener = tokio::net::TcpListener::from_std(std_listener)
                        .expect("listener into tokio");
                    (listener, true)
                } else {
                    (tokio::net::TcpListener::bind("0.0.0.0:0").await?, false)
                }
            }
            Err(_) => (tokio::net::TcpListener::bind("0.0.0.0:0").await?, false),
        };
    let port = listener.local_addr()?.port();
    // Advertise only the families the listener can actually serve.
    let addrs: Vec<std::net::IpAddr> = super::lan_addrs::local_advertisable_addrs()
        .into_iter()
        .filter(|addr| dual_stack || addr.is_ipv4())
        .collect();
    let endpoint = super::lan_addrs::LanEndpoint { port, addrs };
    let app = router(state.clone());
    let tracker = state.tracker.clone();
    let handle = tokio::spawn(async move {
        let listener =
            super::tls_listener::TlsListener::new(listener, std::sync::Arc::new(tls_config));
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                shutdown.cancelled().await;
                tracker.cancel_streams();
            })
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
    // The controller proxy sends the camelCase wire spelling
    // (`includeArchived=true`); serde must alias it onto the snake_case field
    // or the key is silently ignored and the field defaults to `false`, which
    // would drop archived sessions from the remote boot.
    #[serde(default, alias = "includeArchived")]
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

/// `GET /remote/v1/sessions/{id}/history?limit=...&before_id=...`.
async fn history(
    State(state): State<ServerState>,
    Path(id): Path<String>,
    axum::extract::Query(query): axum::extract::Query<HistoryQuery>,
) -> impl IntoResponse {
    if !gate(&state) {
        return forbidden();
    }
    match crate::commands::history::history_page(&state.db, &id, query.limit, query.before_id) {
        Ok(page) => Json(serde_json::to_value(page).unwrap_or(Value::Null)).into_response(),
        Err(e) => internal(&e.to_string()),
    }
}

/// The cursor and page size accepted by the history route.
///
/// These names deliberately match the frontend's `load_history` arguments:
/// `limit` bounds each page and `before_id` selects the strictly older page.
#[derive(Debug, Deserialize)]
struct HistoryQuery {
    limit: Option<u32>,
    before_id: Option<i64>,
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
    match state
        .sessions
        .respond_permission(&body.session_id, &request_id, body.decision.into_outcome())
        .await
    {
        // Only a resolved request releases R2 ownership. `Ok(false)` means the
        // worker had no matching pending request (or the session already
        // closed), and an error means the answer did not land; in both cases a
        // disconnect must still be able to cancel the claimed request.
        Ok(true) => {
            state.tracker.answered(&body.session_id, &request_id);
            Json(serde_json::json!({ "answered": true })).into_response()
        }
        Ok(false) => bad_request("permission request was not pending"),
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
/// The router middleware has already authenticated and gated this request.
/// The returned stream owns the R2 guard and re-checks the same authorization
/// and gate every 30 seconds. Ending the stream for any reason drops the guard,
/// which drains the stream's unanswered permission claims and cancels them.
async fn events(
    State(state): State<ServerState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    // Defense in depth: the router middleware is the primary gate, and this
    // check also covers direct handler use in tests or future embedders.
    if !gate(&state) {
        return forbidden().into_response();
    }
    let authorization = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let receiver = state.bus.subscribe();
    let stream_ordinal = state.tracker.register_stream();
    let guard = StreamGuard {
        tracker: state.tracker.clone(),
        ordinal: stream_ordinal,
        sessions: state.sessions.clone(),
    };
    let stream = event_stream(
        receiver,
        guard,
        state.clone(),
        authorization,
        state.tracker.stream_shutdown(),
    );
    Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(STREAM_KEEPALIVE_INTERVAL)
                .text("keepalive"),
        )
        .into_response()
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

/// The state carried by one controller SSE stream.
///
/// `unfold` owns this value for the whole stream. When the stream is dropped —
/// disconnect, server shutdown, gate closure, or failed re-verification — the
/// state (and therefore [`StreamGuard`]) is dropped and R2 fires.
struct EventStreamState {
    receiver: broadcast::Receiver<RemoteEventFrame>,
    guard: StreamGuard,
    state: ServerState,
    authorization: Option<String>,
    shutdown: tokio_util::sync::CancellationToken,
    next_reverify: tokio::time::Instant,
    next_gate_poll: tokio::time::Instant,
}

impl EventStreamState {
    fn new(
        receiver: broadcast::Receiver<RemoteEventFrame>,
        guard: StreamGuard,
        state: ServerState,
        authorization: Option<String>,
        shutdown: tokio_util::sync::CancellationToken,
    ) -> Self {
        Self {
            receiver,
            guard,
            state,
            authorization,
            shutdown,
            next_reverify: tokio::time::Instant::now() + STREAM_REVERIFY_INTERVAL,
            next_gate_poll: tokio::time::Instant::now() + STREAM_GATE_POLL_INTERVAL,
        }
    }

    /// Wait for the next bus frame, or finish the stream when either lifecycle
    /// check fails. A lagging bus fails closed: `next_event` returns `None`,
    /// closing the stream and dropping the R2 guard instead of skipping frames.
    async fn next_event(&mut self) -> Option<Result<Event, std::convert::Infallible>> {
        let reverify = tokio::time::sleep_until(self.next_reverify);
        let gate_poll = tokio::time::sleep_until(self.next_gate_poll);
        let shutdown = self.shutdown.cancelled();
        tokio::pin!(reverify);
        tokio::pin!(gate_poll);
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                _ = &mut shutdown => return None,
                _ = &mut reverify => {
                    if !self.authorized().await {
                        return None;
                    }
                    self.next_reverify = tokio::time::Instant::now() + STREAM_REVERIFY_INTERVAL;
                    reverify.as_mut().reset(self.next_reverify);
                }
                _ = &mut gate_poll => {
                    if !(self.state.control_enabled)() {
                        return None;
                    }
                    self.next_gate_poll = tokio::time::Instant::now() + STREAM_GATE_POLL_INTERVAL;
                    gate_poll.as_mut().reset(self.next_gate_poll);
                }
                frame = self.receiver.recv() => {
                    match frame {
                        Ok(frame) => {
                            if frame.kind == "permission-request" {
                                if let Some((session_id, request_id)) = permission_claim(&frame) {
                                    self.guard.tracker.claim(
                                        self.guard.ordinal,
                                        &session_id,
                                        &request_id,
                                    );
                                }
                            }
                            let data = frame.to_wire().to_string();
                            return Some(Ok(Event::default().data(data)));
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            // A controller stream is authoritative, not an observability
                            // tap: skipped frames can carry permission claims and their
                            // absence must not leave an unauthorised stream running.
                            return None;
                        }
                        Err(broadcast::error::RecvError::Closed) => return None,
                    }
                }
            }
        }
    }

    /// Re-read the gate and verify the original controller bearer. Both halves
    /// must hold; there is no stale-verifier fallback.
    async fn authorized(&self) -> bool {
        if !(self.state.control_enabled)() {
            return false;
        }
        let Some(verifier) = self.state.verifier.as_ref() else {
            return false;
        };
        matches!(
            verifier.verify(self.authorization.as_deref()).await,
            Verification::Verified { .. }
        )
    }
}

/// Build the safe, `Unpin` stream used by axum's SSE response.
fn event_stream(
    receiver: broadcast::Receiver<RemoteEventFrame>,
    guard: StreamGuard,
    state: ServerState,
    authorization: Option<String>,
    shutdown: tokio_util::sync::CancellationToken,
) -> futures_util::stream::BoxStream<'static, Result<Event, std::convert::Infallible>> {
    let stream_state = EventStreamState::new(receiver, guard, state, authorization, shutdown);
    futures_util::stream::unfold(stream_state, |mut stream_state| async move {
        let event = stream_state.next_event().await;
        event.map(|event| (event, stream_state))
    })
    .boxed()
}

/// Extract the ownership key from a real `permission-request` frame.
fn permission_claim(frame: &RemoteEventFrame) -> Option<(String, String)> {
    let session_id = frame
        .payload
        .get("sessionId")
        .and_then(Value::as_str)?
        .to_string();
    let request_id = frame
        .payload
        .get("requestId")
        .and_then(Value::as_str)?
        .to_string();
    (!session_id.is_empty() && !request_id.is_empty()).then_some((session_id, request_id))
}

/// The `controlEnabled` gate, polled by every handler.
fn gate(state: &ServerState) -> bool {
    (state.control_enabled)()
}

/// One JSON error body, lever's `{"error":"…"}` shape.
fn json_error(message: &str) -> Value {
    serde_json::json!({ "error": message })
}

fn unauthorized(message: &str) -> axum::response::Response {
    (
        axum::http::StatusCode::UNAUTHORIZED,
        Json(json_error(message)),
    )
        .into_response()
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

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::lever::store::LeverCredential;

    struct NoopSink;

    impl EventSink for NoopSink {
        fn emit(&self, _event: &str, _payload: Value) {}
    }

    fn test_state(
        directory: &Path,
        verifier: Option<BearerVerifier>,
        enabled: Arc<AtomicBool>,
    ) -> ServerState {
        let db = Arc::new(Db::open(&directory.join("archimedes.db")).expect("test db"));
        let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
        let mut sessions = SessionManager::new(directory.to_path_buf());
        sessions.attach_db(db.clone());
        sessions.set_sink(sink.clone());
        ServerState {
            sessions: Arc::new(sessions),
            db,
            sink,
            bus: RemoteEventBus::new(),
            tracker: DisconnectTracker::new(),
            verifier,
            tls_identity: None,
            control_enabled: Arc::new(move || enabled.load(Ordering::SeqCst)),
        }
    }

    fn test_stream(
        state: &ServerState,
    ) -> futures_util::stream::BoxStream<'static, Result<Event, Infallible>> {
        let tracker = state.tracker.clone();
        let ordinal = tracker.register_stream();
        let guard = StreamGuard {
            tracker: tracker.clone(),
            ordinal,
            sessions: state.sessions.clone(),
        };
        event_stream(
            state.bus.subscribe(),
            guard,
            state.clone(),
            Some("Bearer caller-token".to_string()),
            tracker.stream_shutdown(),
        )
    }

    #[tokio::test]
    async fn sse_stream_closes_when_the_bus_lag_is_detected() {
        let directory = tempfile::tempdir().expect("test directory");
        let enabled = Arc::new(AtomicBool::new(true));
        let state = test_state(directory.path(), None, enabled);
        let receiver = state.bus.subscribe();
        for index in 0..=256 {
            state
                .bus
                .publish(crate::lever::remote::events::RemoteEventFrame::new(
                    "test",
                    serde_json::json!({ "index": index }),
                ));
        }
        let tracker = state.tracker.clone();
        let ordinal = tracker.register_stream();
        let guard = StreamGuard {
            tracker: tracker.clone(),
            ordinal,
            sessions: state.sessions.clone(),
        };
        let mut stream = event_stream(
            receiver,
            guard,
            state.clone(),
            Some("Bearer caller-token".to_string()),
            tracker.stream_shutdown(),
        );

        assert!(stream.next().await.is_none(), "a lag closes the stream");
        assert_eq!(tracker.stream_count(), 0, "the R2 guard is dropped");
    }

    #[tokio::test(start_paused = true)]
    async fn sse_stream_ends_when_the_control_gate_closes() {
        let directory = tempfile::tempdir().expect("test directory");
        let enabled = Arc::new(AtomicBool::new(true));
        let state = test_state(directory.path(), None, enabled.clone());
        let mut stream = test_stream(&state);

        enabled.store(false, Ordering::SeqCst);
        tokio::time::advance(Duration::from_secs(1)).await;

        assert!(stream.next().await.is_none(), "the gate closes the stream");
    }

    #[tokio::test(start_paused = true)]
    async fn sse_reverification_fails_closed_after_managed_credential_revocation() {
        let directory = tempfile::tempdir().expect("test directory");
        let credential = LeverCredential {
            base_url: "http://127.0.0.1:1".to_string(),
            token: "local-token".to_string(),
            owner_hint: "owner-1".to_string(),
            paired_at: 1,
        };
        let path = crate::lever::store::credential_path_in(directory.path());
        crate::lever::store::save(&path, &credential).expect("credential saved");
        let verifier =
            BearerVerifier::from_managed(&credential, directory.path()).expect("managed verifier");
        let enabled = Arc::new(AtomicBool::new(true));
        let state = test_state(directory.path(), Some(verifier), enabled);
        let mut stream = test_stream(&state);

        crate::lever::store::clear(&path).expect("credential revoked");
        tokio::time::advance(Duration::from_secs(30)).await;

        assert!(
            stream.next().await.is_none(),
            "a revoked managed credential must not leave the stream authorized"
        );
    }

    #[tokio::test]
    async fn serve_refuses_to_bind_without_a_tls_identity() {
        let directory = tempfile::tempdir().expect("test directory");
        let enabled = Arc::new(AtomicBool::new(true));
        let state = test_state(directory.path(), None, enabled);
        let result = serve(state, tokio_util::sync::CancellationToken::new()).await;
        assert!(
            result.is_err(),
            "a Target listener without an identity must never fall back to plaintext"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn idle_sse_stream_emits_the_configured_keepalive() {
        let directory = tempfile::tempdir().expect("test directory");
        let enabled = Arc::new(AtomicBool::new(true));
        let state = test_state(directory.path(), None, enabled);
        let response = events(
            State(state),
            [(
                axum::http::header::AUTHORIZATION,
                "Bearer caller-token".parse().expect("authorization header"),
            )]
            .into_iter()
            .collect(),
        )
        .await
        .into_response();
        let mut body = response.into_body().into_data_stream();

        tokio::time::advance(Duration::from_secs(15)).await;
        let data = body
            .next()
            .await
            .expect("keepalive frame")
            .expect("keepalive body frame");
        let text = String::from_utf8_lossy(&data);
        assert!(
            text.contains("keepalive"),
            "the idle stream emits an SSE comment, got {text:?}"
        );
    }
}
