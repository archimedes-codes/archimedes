//! The MCP streamable-HTTP transport client (ADR 0018): one JSON-RPC 2.0
//! request per `POST` to the server `url`; the response is EITHER a JSON
//! object OR a `text/event-stream` SSE stream (`event:` / `data:` lines —
//! a `message` event carries the JSON-RPC response; a `ping` event is
//! ignored); a `Mcp-Session-Id` response header is stored + resent on
//! every subsequent request; `initialize` → `notifications/initialized`;
//! `tools/list`; `tools/call`.
//!
//! The request bound is IDLE-based (the `provider.rs` discipline): a
//! generous `connect_timeout` + a `read_timeout` (the time BETWEEN bytes —
//! a stalled provider ERRORS, a healthy slow stream that dribbles bytes
//! keeps flowing). Every operation races the TURN `CancellationToken`.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::http_transport::{HttpRequest, HttpTransport, ReqwestTransport};
use super::types::{extract_tool_call_result, AuthSpec, HttpDef, ToolCallResult, ToolInfo};
use archimedes_codes_harness_core::ClientIdentity;

const PROTOCOL_VERSION: &str = "2025-06-18";

/// A token provider for an OAuth server (the Task 5 seam — a closure that
/// returns the current valid token, if any; `None` = no token yet, so the
/// request goes out unauthenticated and a 401 → `needs-auth`).
pub type TokenProvider = Box<dyn Fn() -> Option<String> + Send + Sync>;

/// A REFRESH seam: run the `refresh_token` grant for this server and hand back
/// the rotated token, or `None` when there is nothing to refresh with.
///
/// WHY THE PROVIDER ALONE COULD NOT DO THIS. `usable_token_provider` decides
/// whether a refresh is needed ONCE, while building the `TokenProvider`
/// closure, and the closure it returns captures the resolved token BY VALUE
/// (`Some(Box::new(move || Some(token.clone())))`). So a provider is a
/// snapshot: re-reading it after a mid-session 401 returns the SAME expired
/// string, and replaying the request sends an identical, still-rejected
/// request. That is exactly the case a 401 retry exists for, which is why this
/// seam exists separately — the refresh decision has to be re-runnable.
///
/// # Why this is ASYNC, and why that is not a style choice
///
/// `oauth::refresh` awaits, so a sync seam would have to bridge the await — and
/// the only bridge available from inside a Tokio worker is `block_on`, which
/// PANICS there. Measured, not assumed: `Builder::new_current_thread().build()`
/// inside a spawned task on a multi-thread runtime dies with
///
/// ```text
/// Cannot start a runtime from within a runtime. This happens because a function
/// (like `block_on`) attempted to block the current thread while the thread is
/// being used to drive asynchronous tasks.
/// ```
///
/// so a sync seam would have turned every mid-session 401 into a panic instead
/// of a refresh. An earlier revision of this commit shipped exactly that.
///
/// The seam is therefore an `async fn` on a boxed future, and the caller AWAITS
/// it — `send_request_with_refresh` is already async, so nothing is blocked and
/// no second runtime is ever constructed.
///
/// `None` is the honest "cannot refresh": no refresh token stored, or the
/// ADR 0015 public-client guard (no `client_secret`) — both decided inside
/// `oauth::refresh`, which this must NOT duplicate.
pub type TokenRefresher = Box<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<String>> + Send>>
        + Send
        + Sync,
>;

/// The `needs-auth` marker: what an OAuth server's 401 maps to, and what
/// `manager::ensure_connected` matches on to set `McpState::NeedsAuth`.
///
/// A constant because it is now COMPARED against in two places (the manager's
/// `Err(e) if e == "needs-auth"` arm and this module's retry), and a bare
/// literal in each would let one of them drift into a silent no-op — a retry
/// that never fires is indistinguishable from no retry at all.
pub const NEEDS_AUTH: &str = "needs-auth";

/// A connected streamable-HTTP MCP server.
///
/// Shareable (`Sync`, held behind an `Arc` by the manager): every receiver is
/// `&self`, and the only mutated state is interior — `next_id` (atomic) and
/// `session_id` (a lock, held only to read or write the id itself).
pub struct HttpClient {
    /// The owned asynchronous HTTP transport (the Task 2 seam). The
    /// default is the reqwest-backed adapter wrapping the client built by
    /// `http_support::build_client(timeout)`; tests inject a scripted
    /// transport through [`HttpClient::connect_with_transport`] without
    /// touching any public constructor signature.
    transport: std::sync::Arc<dyn HttpTransport>,
    url: String,
    /// The `Mcp-Session-Id` (set by the server's `initialize` response —
    /// resent on every subsequent request). Behind a lock because a `&self`
    /// request path must WRITE it (the server first returns it on
    /// `initialize`); a concurrent call's update serializes against the read
    /// that decides this call's header.
    session_id: tokio::sync::Mutex<Option<String>>,
    /// The static `Authorization` header (a `Bearer` token / env-resolved
    /// token; `None` for an OAuth server — its token comes from the
    /// `get_token` provider per request).
    auth_header: Option<String>,
    /// An OAuth server's token provider (the Task 5 seam; `None` for a
    /// non-OAuth server).
    get_token: Option<TokenProvider>,
    /// The REFRESH seam (an OAuth server only; `None` when the server cannot be
    /// refreshed). See [`TokenRefresher`] for why a re-read of `get_token` is
    /// not enough: that closure is a snapshot taken while the connection was
    /// built, so it keeps returning the expired token that just earned the 401.
    refresh_token: Option<TokenRefresher>,
    /// An OAuth server (a 401 → the special `needs-auth` error, NOT a
    /// generic HTTP error).
    is_oauth: bool,
    /// The static (non-auth) headers (the `def.headers` — sent with every
    /// request).
    static_headers: BTreeMap<String, String>,
    next_id: std::sync::atomic::AtomicU64,
}

impl HttpClient {
    /// Connect: the `initialize` handshake (with `timeout`, raced against
    /// `cancel`), then `notifications/initialized` (no response expected).
    /// A 401 on an OAuth server → the special `needs-auth` error (the
    /// manager marks the server `NeedsAuth`; the `authenticate` action,
    /// Task 5, is how the token is obtained).
    pub async fn connect(
        def: &HttpDef,
        timeout: Duration,
        cancel: &CancellationToken,
        get_token: Option<TokenProvider>,
    ) -> Result<Self, String> {
        let identity = super::identity::default_client_identity();
        Self::connect_with_identity(def, timeout, cancel, get_token, &identity).await
    }

    /// [`HttpClient::connect`] with the identity sent in the MCP
    /// `initialize.clientInfo` handshake.
    pub async fn connect_with_identity(
        def: &HttpDef,
        timeout: Duration,
        cancel: &CancellationToken,
        get_token: Option<TokenProvider>,
        identity: &ClientIdentity,
    ) -> Result<Self, String> {
        let transport: std::sync::Arc<dyn HttpTransport> = std::sync::Arc::new(
            ReqwestTransport::new(super::http_support::build_client(timeout)),
        );
        Self::connect_with_transport_and_identity(def, cancel, get_token, identity, transport).await
    }

    /// The internal construction path: identical to
    /// [`HttpClient::connect_with_identity`], but with an INJECTED
    /// transport instead of the reqwest default.
    ///
    /// Crate-visible — the public [`HttpClient::connect_with_identity`]
    /// builds the reqwest default and delegates here; tests inject a
    /// scripted [`HttpTransport`] through [`HttpClient::connect_with_transport`]
    /// (the `#[cfg(test)]` wrapper below) to drive the handshake (and every
    /// later request) without a socket, pinning the protocol decisions
    /// (header construction, session-ID propagation, status mapping,
    /// JSON-RPC shapes) deterministically. The public constructors are
    /// UNCHANGED.
    async fn connect_with_transport_and_identity(
        def: &HttpDef,
        cancel: &CancellationToken,
        get_token: Option<TokenProvider>,
        identity: &ClientIdentity,
        transport: std::sync::Arc<dyn HttpTransport>,
    ) -> Result<Self, String> {
        // The static `Authorization` header: a `Bearer` token (literal or
        // env-resolved — a missing / empty env var is a connect error);
        // `None` for an OAuth server (its token comes from `get_token`).
        let auth_header = match &def.auth {
            AuthSpec::None => None,
            AuthSpec::Bearer { token, env_var } => {
                let t = token
                    .clone()
                    .or_else(|| env_var.as_ref().and_then(|v| std::env::var(v).ok()));
                match t {
                    Some(t) if !t.is_empty() => Some(format!("Bearer {t}")),
                    _ => {
                        if env_var.is_some() {
                            return Err(format!(
                                "the {} env var is not set (a Bearer token is required)",
                                env_var.as_deref().unwrap_or_default()
                            ));
                        }
                        None
                    }
                }
            }
            AuthSpec::OAuth { .. } => None,
        };
        let http = HttpClient {
            transport,
            url: def.url.clone(),
            session_id: tokio::sync::Mutex::new(None),
            auth_header,
            get_token,
            refresh_token: None,
            is_oauth: matches!(def.auth, AuthSpec::OAuth { .. }),
            static_headers: def.headers.clone(),
            next_id: std::sync::atomic::AtomicU64::new(1),
        };
        // The `initialize` handshake (a 401 on an OAuth server is the
        // special `needs-auth` error — see `send_request`).
        http.send_request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": super::identity::client_info(identity),
            }),
            cancel,
        )
        .await?;
        // `notifications/initialized` (NO response expected — best-effort;
        // a 4xx/5xx here is not fatal — the server may already be ready).
        let _ = http.send_notification("notifications/initialized").await;
        Ok(http)
    }

    /// Crate/test-visible convenience over
    /// [`HttpClient::connect_with_transport_and_identity`] with the default
    /// client identity — the injection point the transport tests use.
    #[cfg(test)]
    pub(crate) async fn connect_with_transport(
        def: &HttpDef,
        cancel: &CancellationToken,
        transport: std::sync::Arc<dyn HttpTransport>,
    ) -> Result<Self, String> {
        let identity = super::identity::default_client_identity();
        Self::connect_with_transport_and_identity(def, cancel, None, &identity, transport).await
    }

    /// Attach the refresh seam (an OAuth server's only way to recover from a
    /// mid-session 401 — see [`TokenRefresher`]).
    ///
    /// A setter rather than a fifth `connect` parameter for the same reason the
    /// module's other seams are optional: the handshake needs only the provider,
    /// and a caller that has no refresh capability (a test, a non-OAuth server)
    /// simply never calls this, leaving the retry to fall back to `needs-auth`.
    pub fn with_token_refresher(&mut self, refresh: TokenRefresher) -> &mut Self {
        self.refresh_token = Some(refresh);
        self
    }

    /// `send_request` with ONE refresh-and-replay on a 401, which is what a
    /// SHORT-LIVED access token needs.
    ///
    /// WHY THIS EXISTS. The token is captured when the connection is built, so a
    /// request that outlives the token's TTL is answered 401 — and the old shape
    /// returned `needs-auth` there, sending a person back through a browser flow
    /// every few minutes on a server whose tokens live 300 s, with a valid refresh
    /// token already in the store. `needs-auth` is still the answer when there is
    /// nothing to refresh WITH; it is simply no longer the answer to "your token
    /// expired mid-session".
    ///
    /// THE REFRESH IS A GRANT, NOT A RE-READ. Re-reading `get_token` and replaying
    /// looks like a fix and is not: that closure captures the resolved token by
    /// value while the connection is built, so the replay sends the SAME expired
    /// token and is rejected identically. This calls [`TokenRefresher`], which
    /// re-runs the expiry check and the `refresh_token` grant, and replays with
    /// the ROTATED token.
    ///
    /// BOUNDED TO ONE ATTEMPT, deliberately. A server that keeps answering 401 has
    /// either revoked the client or is rejecting the credential for a reason a
    /// refresh cannot fix, and replaying in a loop would hammer an auth server
    /// with a grant it will keep refusing. One retry, then `needs-auth`, which is
    /// the honest "go authenticate" signal the manager already maps to
    /// `McpState::NeedsAuth`.
    ///
    /// NOT APPLIED TO THE HANDSHAKE. `connect`'s `initialize` is where a first-ever
    /// unauthenticated call is supposed to produce `needs-auth` — retrying there
    /// would turn "you have never authorized this server" into a wasted grant.
    /// The retry is for requests that SUCCEEDED once and then lost their token.
    async fn send_request_with_refresh(
        &self,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        match self.send_request(method, params.clone(), cancel).await {
            Err(e) if e == NEEDS_AUTH && self.is_oauth => {
                // Run the grant FIRST. Without a refresher there is nothing to
                // replay with, so the original `needs-auth` stands.
                let Some(refresher) = &self.refresh_token else {
                    return Err(e);
                };
                // AWAITED, never blocked: the seam is an async fn precisely so
                // this cannot become a nested-runtime panic (see
                // [`TokenRefresher`]).
                let Some(rotated) = refresher().await else {
                    return Err(NEEDS_AUTH.to_string());
                };
                // Replay under the ROTATED token. `send_request` reads the
                // provider per request, so the rotated value has to be visible to
                // it: hand the request its own provider rather than mutating
                // shared state a concurrent call is also reading.
                self.send_request_with_token(method, params, &rotated, cancel)
                    .await
            }
            other => other,
        }
    }

    /// One JSON-RPC request (a `POST` with the request body; the response
    /// is a JSON object OR an SSE stream — `read_sse_response` handles the
    /// latter): `Ok(result)` / `Err` (a JSON-RPC `error`, a 401 →
    /// `needs-auth` (OAuth) / HTTP error, a timeout, a cancel).
    ///
    /// CONCURRENT-SAFE: `&self` — the shared state is `next_id` (atomic) and
    /// `session_id`, and the `session_id` lock is held ONLY to read or write
    /// the id itself (never across the `send` / body awaits), so a concurrent
    /// call's `session_id` update simply serializes against this call's read.
    /// The response is matched by this request's own `id`, so no per-call
    /// interleaving hazard exists.
    async fn send_request(
        &self,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        self.send_request_inner(method, params, None, cancel).await
    }

    /// [`Self::send_request`] with an EXPLICIT token for this one request — the
    /// replay path. `override_token` is `Some` only for the retry, so the shared
    /// provider is never mutated: a concurrent call reads the same `get_token`
    /// and must not see this request's rotated value, and this request must not
    /// have to wait for anyone.
    async fn send_request_with_token(
        &self,
        method: &str,
        params: Value,
        token: &str,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        self.send_request_inner(method, params, Some(token.to_string()), cancel)
            .await
    }

    /// The one implementation. `override_token` `Some` = send exactly this as the
    /// `Authorization` value (prefixed by [`Self::authorization_value`], so the
    /// scheme rule stays in one place); `None` = consult the provider.
    async fn send_request_inner(
        &self,
        method: &str,
        params: Value,
        override_token: Option<String>,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let id = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        // The owned request shape: header construction order is preserved
        // exactly (Content-Type, Accept, Mcp-Session-Id, Authorization,
        // then the static headers) — the adapter applies them in this
        // order, matching the pre-seam `RequestBuilder` appends.
        let mut headers: Vec<(String, String)> = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            (
                "Accept".to_string(),
                "application/json, text/event-stream".to_string(),
            ),
        ];
        {
            // The lock is released before the request is sent (the header is
            // an owned clone by then).
            let session = self.session_id.lock().await;
            if let Some(sid) = session.as_ref() {
                headers.push(("Mcp-Session-Id".to_string(), sid.clone()));
            }
        }
        // The `Authorization` header: the static `Bearer` token, else (an
        // OAuth server) the current token from the provider (the Task 5
        // seam — `None` = unauthenticated → a 401 → `needs-auth`).
        let auth = match override_token {
            // The retry's rotated token. The static header still wins, matching
            // the provider path's precedence.
            Some(t) => self.auth_header.clone().or(Some(t)),
            None => self
                .auth_header
                .clone()
                .or_else(|| self.get_token.as_ref().and_then(|f| f())),
        };
        if let Some(a) = Self::authorization_value(&auth) {
            headers.push(("Authorization".to_string(), a));
        }
        for (k, v) in self.static_headers.iter() {
            headers.push((k.clone(), v.clone()));
        }
        let req = HttpRequest {
            url: self.url.clone(),
            method: "POST".to_string(),
            headers,
            body: serde_json::to_vec(&body).map_err(|e| e.to_string())?,
        };
        let resp = tokio::select! {
            r = self.transport.post(req) => r,
            _ = cancel.cancelled() => return Err("cancelled".to_string()),
        }?;
        // The `Mcp-Session-Id` response header (stored + resent on every
        // subsequent request). The clone takes the value OUT of the header map
        // so the `session_id` lock is never held across an await.
        let sid = resp.header("Mcp-Session-Id").map(str::to_string);
        if let Some(sid) = sid {
            *self.session_id.lock().await = Some(sid);
        }
        let status = resp.status;
        let status_text = resp.status_text();
        if status == 401 {
            if self.is_oauth {
                // The special `needs-auth` marker (the manager marks the
                // server `NeedsAuth`; `authenticate`, Task 5, is the fix).
                return Err("needs-auth".to_string());
            }
            let text = resp.body.text().await.unwrap_or_default();
            return Err(format!("HTTP 401: {text}"));
        }
        if !(200..300).contains(&status) {
            let text = resp.body.text().await.unwrap_or_default();
            return Err(format!("HTTP {status_text}: {text}"));
        }
        let ct = resp.header("Content-Type").unwrap_or_default();
        if ct.contains("text/event-stream") {
            // An SSE stream: read until a `message` event whose `data` is a
            // JSON-RPC response for this `id`.
            return self.read_sse_response(resp.body, id, cancel).await;
        }
        // A JSON response.
        let v: Value = resp.body.json().await?;
        Self::response_to_result(&v)
    }

    /// A JSON-RPC response (a `result` → `Ok(result)`; an `error` →
    /// `Err(error.message)`).
    fn response_to_result(v: &Value) -> Result<Value, String> {
        let Some(resp) = v.as_object() else {
            return Err("the response is not a JSON object".to_string());
        };
        if let Some(e) = resp.get("error").and_then(Value::as_object) {
            let code = e.get("code").and_then(Value::as_i64).unwrap_or(-1);
            let message = e.get("message").and_then(Value::as_str).unwrap_or_default();
            return Err(format!("{message} (code {code})"));
        }
        Ok(resp.get("result").cloned().unwrap_or(Value::Null))
    }

    /// Read the response body (a `text/event-stream` SSE stream — `event:` /
    /// `data:` lines; a `message` event carries the JSON-RPC response; a
    /// `ping` / other event is ignored) and return the JSON-RPC `result` for
    /// `id`. The body is read whole (`HttpBody::bytes` — bounded by the
    /// `read_timeout` / a `Content-Length`; a `ping`-only stream that never
    /// delivers the `message` event times out on the `read_timeout`). Raced
    /// against `cancel`.
    async fn read_sse_response(
        &self,
        body: super::http_transport::HttpBody,
        id: u64,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        // Read the body (raced against `cancel`).
        let body = tokio::select! {
            b = body.bytes() => b,
            _ = cancel.cancelled() => return Err("cancelled".to_string()),
        }?;
        let text = String::from_utf8_lossy(&body);
        // Parse the SSE events (`event:` / `data:` lines; an empty line ends
        // an event).
        let mut event: Option<String> = None;
        let mut data: Vec<String> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                // An empty line: the event is complete.
                let data_text = data.join("\n");
                data.clear();
                if event.as_deref() == Some("message") && !data_text.is_empty() {
                    if let Ok(v) = serde_json::from_str::<Value>(&data_text) {
                        if v.get("id").and_then(Value::as_u64) == Some(id) {
                            return Self::response_to_result(&v);
                        }
                    }
                }
                event = None;
            } else if let Some(rest) = line.strip_prefix("event:") {
                event = Some(rest.trim().to_string());
            } else if let Some(rest) = line.strip_prefix("data:") {
                data.push(rest.trim().to_string());
            }
        }
        // The stream ended without a `message` event for `id`.
        Err("the SSE stream ended before a response".to_string())
    }

    /// The `Authorization` header VALUE for one request: the scheme prefix,
    /// applied exactly once.
    ///
    /// THE BUG THIS EXISTS TO PREVENT, observed live against a real MCP server.
    /// `connect` builds the STATIC `AuthSpec::Bearer` header as
    /// `format!("Bearer {t}")`, but the OAuth `TokenProvider` closure yields a
    /// BARE token (`manager::usable_token_provider` closes over `stored.token`,
    /// a raw JWT) — and this helper did not exist, so both send paths attached
    /// it VERBATIM. Measured with one valid token against a spec-strict server:
    /// `Authorization: <token>` → `401 no bearer token`, `Bearer <token>` →
    /// `200 OK`, `Bearer Bearer <token>` → `401`. The OAuth flow itself
    /// COMPLETED (DCR, PKCE, callback and token exchange all succeeded and the
    /// token was stored) and every request after it still 401'd → `needs-auth`,
    /// so the user was asked to authenticate again forever. The stored
    /// credential was never wrong; the header was.
    ///
    /// WHY IT IS A FUNCTION AND NOT `format!` AT EACH SITE. `send_request` and
    /// `send_notification` each build this header independently, so the defect
    /// was in TWO places and a fix to either alone would have left the other
    /// sending a bare token. That same split is what produced the bug: one
    /// branch knew about the prefix and the other did not. Deriving it in one
    /// place is what keeps the two from drifting again — and it makes the
    /// doubling case impossible rather than merely untested.
    ///
    /// IDEMPOTENT ON PURPOSE. A token that ALREADY carries a scheme passes
    /// through unchanged, so a provider that hands over a formatted value cannot
    /// produce `Bearer Bearer <t>` — which a strict server rejects exactly as
    /// hard as the bare form. The comparison looks at the first
    /// SPACE-DELIMITED token only, so a token whose VALUE happens to contain the
    /// word "bearer" is not mistaken for a scheme.
    ///
    /// `None` and an empty value both mean "send no header at all": an empty
    /// `Authorization: ` is not a credential, and sending one is worse than
    /// sending nothing because it reads as an attempted authentication.
    fn authorization_value(auth: &Option<String>) -> Option<String> {
        super::http_support::authorization_value(auth)
    }

    /// A notification (NO `id` — no response expected; best-effort).
    pub async fn send_notification(&self, method: &str) -> Result<(), String> {
        let body = json!({ "jsonrpc": "2.0", "method": method });
        // The owned request shape — the SAME construction order as
        // `send_request_inner` (Content-Type, Accept, Mcp-Session-Id,
        // Authorization, then the static headers).
        let mut headers: Vec<(String, String)> = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            (
                "Accept".to_string(),
                "application/json, text/event-stream".to_string(),
            ),
        ];
        {
            // The lock covers only the header read (released before the send).
            let session = self.session_id.lock().await;
            if let Some(sid) = session.as_ref() {
                headers.push(("Mcp-Session-Id".to_string(), sid.clone()));
            }
        }
        if let Some(a) = Self::authorization_value(
            &self
                .auth_header
                .clone()
                .or_else(|| self.get_token.as_ref().and_then(|f| f())),
        ) {
            headers.push(("Authorization".to_string(), a));
        }
        for (k, v) in self.static_headers.iter() {
            headers.push((k.clone(), v.clone()));
        }
        let req = HttpRequest {
            url: self.url.clone(),
            method: "POST".to_string(),
            headers,
            body: serde_json::to_vec(&body).map_err(|e| e.to_string())?,
        };
        // NO cancellation race here (matching the pre-seam behavior — the
        // notification send is best-effort and not raced).
        let _resp = self.transport.post(req).await?;
        // A 2xx/204/202 = success (a notification has no response body); a
        // 4xx/5xx is NOT fatal (best-effort).
        Ok(())
    }

    /// `tools/list` → the server's tools (name + description +
    /// `inputSchema`).
    pub async fn list_tools(&self, cancel: &CancellationToken) -> Result<Vec<ToolInfo>, String> {
        let result = self
            .send_request_with_refresh("tools/list", json!({}), cancel)
            .await?;
        Ok(result
            .get("tools")
            .and_then(Value::as_array)
            .map(|tools| {
                tools
                    .iter()
                    .filter_map(|t| {
                        Some(ToolInfo {
                            name: t.get("name")?.as_str()?.to_string(),
                            description: t
                                .get("description")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            input_schema: t.get("inputSchema").cloned().unwrap_or(Value::Null),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// `tools/call` → the normalized result (the `content[]` text joined +
    /// the non-text count + `isError`).
    pub async fn call_tool(
        &self,
        name: &str,
        args: &Value,
        cancel: &CancellationToken,
    ) -> Result<ToolCallResult, String> {
        let result = self
            .send_request_with_refresh(
                "tools/call",
                json!({ "name": name, "arguments": args }),
                cancel,
            )
            .await?;
        Ok(extract_tool_call_result(&result))
    }
}

#[cfg(test)]
mod tests;
