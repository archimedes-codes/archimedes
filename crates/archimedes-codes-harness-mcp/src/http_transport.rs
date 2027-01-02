//! The owned asynchronous HTTP transport boundary for the streamable-HTTP
//! MCP client (`http.rs`).
//!
//! `HttpClient` previously owned a concrete `reqwest::Client` and both the
//! request path (`send_request_inner`) and the notification path
//! (`send_notification`) built `reqwest` requests independently. That made
//! every protocol decision untestable without a real socket. This module
//! introduces ONE narrow seam at that boundary:
//!
//! - an OWNED request shape (`HttpRequest`: URL, method — POST only —
//!   headers, JSON body bytes),
//! - an OWNED response shape (`HttpResponse`: status, headers, and a body
//!   abstraction), and
//! - a one-method trait (`HttpTransport::post`) returning a boxed `'static`
//!   + `Send` future over those owned inputs/outputs.
//!
//! The default adapter (`ReqwestTransport`) wraps the existing client built
//! by `http_support::build_client(timeout)` — the five-second connect
//! timeout and the caller-supplied idle read timeout are UNCHANGED — and
//! delegates whole-body reads to `reqwest::Response::bytes`, `text` and
//! `json` exactly as the pre-seam call sites did.
//!
//! # Why OWNED, and why a boxed future and not `async-trait`
//!
//! The seam must be injectable from tests (a scripted transport) WITHOUT
//! changing any public constructor signature, so the trait object is stored
//! behind `Arc<dyn HttpTransport>` on `HttpClient`. A borrowed
//! trait-object future (`dyn Fn(&HttpRequest) -> Future`) would tie the
//! lifetime of the request to the future — the caller could not move the
//! request into a spawned task or race it against a cancellation token
//! without borrowing across the await. The `TokenRefresher` seam in
//! `http.rs` already settled this shape: a `Box<dyn Fn() -> Pin<Box<dyn
//! Future<Output = …> + Send>> + Send + Sync>`. `HttpTransport::post`
//! follows it with owned inputs, so dropping the losing future of a
//! `tokio::select!` cancels the in-flight operation exactly as today — no
//! spawn, no borrowed state.
//!
//! # Why the body is an abstraction and not just `Vec<u8>`
//!
//! The pre-seam code reads the body in three distinct ways, each with its
//! own semantics that must NOT drift:
//!
//! - the SSE path reads the WHOLE body with `resp.bytes()` (bounded by the
//!   idle `read_timeout` / a `Content-Length`) and races it against the
//!   `CancellationToken`;
//! - the error paths read `resp.text()` (lossy UTF-8, defaulting to empty
//!   on error);
//! - the JSON path reads `resp.json()` (strict decode, error text is
//!   reqwest's own).
//!
//! `HttpBody` exposes exactly those three operations — `bytes`, `text`,
//! `json` — each consuming the body. The reqwest variant delegates to the
//! corresponding `reqwest::Response` method, so the decoding and the error
//! text are reqwest's own, not a re-implementation. Test-only variants
//! (`immediate` bytes and a `pending` controlled completion, both
//! `#[cfg(test)]`) let a scripted transport model an already-arrived body
//! or a body that stays pending until the test releases it — without any
//! new production dependency and without a direct hyper/http-body edge.

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

/// An OWNED HTTP request: everything the transport needs, nothing borrowed.
///
/// `method` is `"POST"` only — the MCP streamable-HTTP transport is one
/// JSON-RPC request per `POST`; no other method exists in the client, so
/// the shape carries the literal rather than a general method enum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HttpRequest {
    pub url: String,
    pub method: String,
    /// The request headers, in construction order (duplicates preserved —
    /// reqwest's `RequestBuilder::header` APPENDS, and the wire order is
    /// reqwest's own; the seam must not re-order or deduplicate).
    pub headers: Vec<(String, String)>,
    /// The JSON body, serialized (the pre-seam `req.json(&body)` produced
    /// `serde_json::to_vec` bytes with a `Content-Type: application/json`
    /// default ONLY when no content type was already set — the call sites
    /// always set it explicitly, so the adapter sets the body bytes and
    /// leaves header construction to the caller).
    pub body: Vec<u8>,
}

/// An OWNED HTTP response: status, headers, and a body that can be read in
/// the three ways the client uses.
#[derive(Debug)]
pub(crate) struct HttpResponse {
    /// The numeric status code (`resp.status().as_u16()` pre-seam).
    pub status: u16,
    /// The response headers. Lookups at the call sites are
    /// case-INSENSITIVE (`Mcp-Session-Id`, `Content-Type`) — the adapter
    /// must preserve that, so the owned shape keeps the original names and
    /// the call site compares with `eq_ignore_ascii_case`.
    ///
    /// Reqwest-backed lookups use the response's original `HeaderMap` to
    /// retain opaque-value semantics; this owned snapshot is used by
    /// scripted responses and diagnostics.
    #[cfg_attr(not(test), allow(dead_code))]
    pub headers: Vec<(String, String)>,
    pub body: HttpBody,
}

impl HttpResponse {
    /// A case-insensitive header lookup, returning the FIRST value for the
    /// name — matching `HeaderMap::get` (which returns the first value for
    /// a name) pre-seam. A reqwest-backed response is looked up in its
    /// original `HeaderMap`, so opaque/non-UTF-8 values have the same
    /// `to_str().ok()` behavior as the pre-seam call sites.
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        match &self.body {
            HttpBody::Reqwest(resp) => resp
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok()),
            #[cfg(test)]
            _ => self
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str()),
        }
    }

    /// The status formatted the way `reqwest::StatusCode`'s `Display` does
    /// (`"200 OK"`, `"401 Unauthorized"`, `"599 <unknown status code>"`),
    /// so the `HTTP {status}: {text}` error strings are byte-identical to
    /// the pre-seam ones. Delegating to `StatusCode` (not a hand-maintained
    /// reason table) is what keeps them identical across reqwest bumps.
    pub(crate) fn status_text(&self) -> String {
        reqwest::StatusCode::from_u16(self.status)
            .map(|s| s.to_string())
            .unwrap_or_else(|_| format!("{} <unknown status code>", self.status))
    }
}

/// The response BODY, readable in exactly the three ways the client uses.
///
/// Every read CONSUMES the body (the reqwest body methods consume the
/// `Response`), matching the pre-seam ownership semantics: a body read
/// twice is a compile error, not a silent second read.
pub(crate) enum HttpBody {
    /// The reqwest-backed body: whole-body reads delegate to the
    /// corresponding `reqwest::Response` method (`bytes`, `text`, `json`),
    /// so the decoding and the error text are reqwest's own.
    Reqwest(reqwest::Response),
    /// Test-only: an immediately-available body (a scripted transport's
    /// canned response).
    #[cfg(test)]
    Immediate(Vec<u8>),
    /// Test-only: a body whose completion is controlled by the test — it
    /// stays pending until the test releases it with the final bytes.
    #[cfg(test)]
    Pending(PendingBody),
}

impl std::fmt::Debug for HttpBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpBody::Reqwest(_) => f.write_str("HttpBody::Reqwest(..)"),
            #[cfg(test)]
            HttpBody::Immediate(bytes) => {
                f.debug_tuple("HttpBody::Immediate").field(bytes).finish()
            }
            #[cfg(test)]
            HttpBody::Pending(_) => f.write_str("HttpBody::Pending(..)"),
        }
    }
}

impl HttpBody {
    /// A test-only body that is already complete.
    #[cfg(test)]
    pub(crate) fn immediate(bytes: Vec<u8>) -> Self {
        HttpBody::Immediate(bytes)
    }

    /// A test-only body that stays pending until the release handle fires.
    #[cfg(test)]
    pub(crate) fn pending(pending: PendingBody) -> Self {
        HttpBody::Pending(pending)
    }

    /// The WHOLE body as bytes — the SSE path (`resp.bytes()` pre-seam).
    ///
    /// The reqwest variant delegates to `Response::bytes`, so the idle
    /// `read_timeout` bound and the error text are reqwest's own. The
    /// immediate variant returns its bytes at once; the pending variant
    /// awaits the test's release.
    pub(crate) async fn bytes(self) -> Result<Vec<u8>, String> {
        match self {
            HttpBody::Reqwest(resp) => resp
                .bytes()
                .await
                .map(|b| b.to_vec())
                .map_err(|e| e.to_string()),
            #[cfg(test)]
            HttpBody::Immediate(bytes) => Ok(bytes),
            #[cfg(test)]
            HttpBody::Pending(pending) => pending.bytes().await,
        }
    }

    /// The body as TEXT, lossy UTF-8 — the error paths
    /// (`resp.text().await.unwrap_or_default()` pre-seam; the call site
    /// keeps its `.unwrap_or_default()`, so an error here still defaults
    /// to empty exactly as before).
    ///
    /// The reqwest variant delegates to `Response::text`, so the decoding
    /// is reqwest's own.
    pub(crate) async fn text(self) -> Result<String, String> {
        match self {
            HttpBody::Reqwest(resp) => resp.text().await.map_err(|e| e.to_string()),
            #[cfg(test)]
            HttpBody::Immediate(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
            #[cfg(test)]
            HttpBody::Pending(pending) => {
                let bytes = pending.bytes().await?;
                Ok(String::from_utf8_lossy(&bytes).into_owned())
            }
        }
    }

    /// The body as a JSON `Value` — the JSON response path
    /// (`resp.json()` pre-seam).
    ///
    /// The reqwest variant delegates to `Response::json`, so the strict
    /// decode and the error text are reqwest's own. The immediate/pending
    /// variants decode with `serde_json::from_slice`, which is the same
    /// decoder reqwest uses under the hood.
    pub(crate) async fn json(self) -> Result<Value, String> {
        match self {
            HttpBody::Reqwest(resp) => resp.json().await.map_err(|e| e.to_string()),
            #[cfg(test)]
            HttpBody::Immediate(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
            #[cfg(test)]
            HttpBody::Pending(pending) => {
                let bytes = pending.bytes().await?;
                serde_json::from_slice(&bytes).map_err(|e| e.to_string())
            }
        }
    }
}

/// A test-only controlled body completion: the reader stays pending until
/// the test calls `release.send(bytes)` with the final body.
///
/// Built on a `tokio::sync::Notify` + a shared slot, so the release can
/// happen from another task (or the same task, before the read is awaited)
/// without any new production dependency.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct PendingBody {
    state: std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>,
    notify: std::sync::Arc<tokio::sync::Notify>,
}

#[cfg(test)]
impl PendingBody {
    /// A new pending body and its release handle.
    pub(crate) fn new() -> (PendingBodyRelease, PendingBody) {
        let state = std::sync::Arc::new(std::sync::Mutex::new(None));
        let notify = std::sync::Arc::new(tokio::sync::Notify::new());
        (
            PendingBodyRelease {
                state: state.clone(),
                notify: notify.clone(),
            },
            PendingBody { state, notify },
        )
    }

    async fn bytes(&self) -> Result<Vec<u8>, String> {
        loop {
            {
                let guard = self.state.lock().unwrap();
                if let Some(bytes) = guard.as_ref() {
                    return Ok(bytes.clone());
                }
            }
            self.notify.notified().await;
        }
    }
}

/// The release half of a [`PendingBody`]: the test calls `send` with the
/// final body bytes, which wakes the reader.
#[cfg(test)]
pub(crate) struct PendingBodyRelease {
    state: std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>,
    notify: std::sync::Arc<tokio::sync::Notify>,
}

#[cfg(test)]
impl PendingBodyRelease {
    pub(crate) fn send(self, bytes: Vec<u8>) {
        *self.state.lock().unwrap() = Some(bytes);
        // Each body has one consuming reader. Unlike `notify_waiters`, this
        // retains a permit when the reader has not registered yet, closing
        // the gap between the slot check and `notified().await`.
        self.notify.notify_one();
    }
}

/// The owned asynchronous HTTP transport boundary.
///
/// One method, owned inputs, owned outputs, a boxed `'static` + `Send`
/// future — the `TokenRefresher` shape from `http.rs`, so dropping the
/// losing future of a `tokio::select!` cancels the in-flight operation
/// exactly as the pre-seam `req.send()` did (no spawn, no borrowed state).
pub(crate) trait HttpTransport: Send + Sync {
    /// POST `req` and return the owned response (or the transport's error
    /// text — the reqwest adapter maps `e.to_string()`, the SAME text the
    /// pre-seam call sites produced).
    fn post(
        &self,
        req: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HttpResponse, String>> + Send>>;
}

/// The reqwest-backed default adapter.
///
/// Wraps the existing client built by `http_support::build_client(timeout)`
/// — the five-second connect timeout and the caller-supplied idle read
/// timeout are UNCHANGED. Header construction replicates the pre-seam
/// `RequestBuilder` semantics exactly:
///
/// - each `(name, value)` pair is applied in order (reqwest's `header`
///   APPENDS, it does not replace);
/// - an invalid name/value pair becomes a builder error whose text is
///   reqwest's own (the pre-seam `.send()` surfaced it the same way);
/// - the body is set as raw bytes — the call sites already set
///   `Content-Type: application/json` explicitly, so reqwest's
///   `.json()`-inserted default never fires (and the seam must not
///   re-serialize a `Value`, which could differ from the pre-seam bytes).
pub(crate) struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    pub(crate) fn new(client: reqwest::Client) -> Self {
        ReqwestTransport { client }
    }
}

impl HttpTransport for ReqwestTransport {
    fn post(
        &self,
        req: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HttpResponse, String>> + Send>> {
        let client = self.client.clone();
        Box::pin(async move {
            let mut builder = client.request(
                reqwest::Method::from_bytes(req.method.as_bytes()).map_err(|e| e.to_string())?,
                &req.url,
            );
            for (name, value) in &req.headers {
                builder = builder.header(name.as_str(), value.as_str());
            }
            builder = builder.body(req.body);
            let resp = builder.send().await.map_err(|e| e.to_string())?;
            let status = resp.status().as_u16();
            let headers = resp
                .headers()
                .iter()
                .map(|(k, v)| {
                    (
                        k.as_str().to_string(),
                        v.to_str().unwrap_or_default().to_string(),
                    )
                })
                .collect();
            Ok(HttpResponse {
                status,
                headers,
                body: HttpBody::Reqwest(resp),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use super::PendingBody;

    #[test]
    fn release_before_notification_registration_retains_a_permit() {
        let (release, pending) = PendingBody::new();
        release.send(b"released".to_vec());

        // Model the race between the slot check and `notified().await`:
        // release happened before this future was created or polled.
        let notified = pin!(pending.notify.notified());
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        assert!(
            matches!(notified.poll(&mut cx), Poll::Ready(())),
            "a release before registration must not be lost"
        );
    }
}
