// Scripted in-memory transport adapter for the HTTP protocol tests.
//
// The owned `HttpTransport` seam (`crate::http_transport`) lets a test
// inject a transport that records every owned request and returns a
// scripted response — NO socket is ever dialed. This module provides the
// adapter itself plus the adapter's own contract tests:
//
// - `ScriptedTransport`: a queued-response adapter. Every `post` records
//   the owned `HttpRequest` and returns the next queued response. The
//   queue can end with a PENDING send (`with_one_pending`), which stays
//   pending until the test releases it — the shape needed by later
//   cancellation tests.
// - `MethodAwareTransport`: a method-aware adapter that inspects each
//   recorded request's JSON-RPC `method` and builds a response from a
//   per-method script of FACTORIES. A factory receives the request (so it
//   can echo the request's own JSON-RPC `id` — essential for a replay,
//   which allocates a FRESH id) and returns the owned response. When a
//   method's script is exhausted, its LAST factory repeats, so a replay of
//   the same method still gets a response.
//
// The handshake is TWO requests — `initialize` and
// `notifications/initialized` — so every scripted sequence must account
// for the notification explicitly (an empty `202`, per the MCP Streamable
// HTTP spec, or any other status the test wants to pin as best-effort).

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::{
    assert_poll_pending,
    support::{
        handshake_responses, initialize_response, notification_response, scripted_def,
        unauthorized_response,
    },
};
use crate::http::HttpClient;
use crate::http_transport::{
    HttpBody, HttpRequest, HttpResponse, HttpTransport, PendingBody, PendingBodyRelease,
};
use crate::types::AuthSpec;

/// A queued response slot: either an immediately-available response or a
/// body that stays PENDING until the test releases it.
enum ScriptedResponse {
    /// Return this response as soon as the request is posted.
    Ready(HttpResponse),
    /// Record the request, then stay pending until the test releases the
    /// body bytes — the shape for a cancellation test that races a request
    /// whose response never arrives on its own (the SEND arm).
    Pending(PendingBody),
    /// Record the request, return an SSE response IMMEDIATELY (status 200,
    /// Content-Type: text/event-stream), but the BODY stays pending until
    /// the test releases it — the shape for a cancellation test that races
    /// the whole-body read inside `read_sse_response` (the READ arm).
    PendingSseBody(PendingBody),
}

/// A handle to release a pending scripted send. The released bytes become
/// the body of a `200 OK` `application/json` response (a pending body
/// models the BODY, not the status line — which is exactly what a
/// cancellation test needs: the request is in flight and the body read is
/// what stays pending).
pub(crate) struct PendingSendRelease(PendingBodyRelease);

impl PendingSendRelease {
    pub(crate) fn send(self, body: Vec<u8>) {
        self.0.send(body);
    }
}

/// A handle to release a pending SSE body. The released bytes become the
/// body of the SSE response (the whole-body read inside `read_sse_response`
/// completes with these bytes).
pub(crate) struct PendingSseBodyRelease(PendingBodyRelease);

impl PendingSseBodyRelease {
    pub(crate) fn send(self, body: Vec<u8>) {
        self.0.send(body);
    }
}

/// A queued-response scripted transport: records every owned request and
/// returns the queued responses in order (one per request).
pub(crate) struct ScriptedTransport {
    requests: Mutex<Vec<HttpRequest>>,
    responses: Mutex<VecDeque<ScriptedResponse>>,
}

impl ScriptedTransport {
    /// A transport whose responses are all immediately ready.
    pub(crate) fn new(responses: Vec<HttpResponse>) -> Self {
        ScriptedTransport {
            requests: Mutex::new(Vec::new()),
            responses: Mutex::new(responses.into_iter().map(ScriptedResponse::Ready).collect()),
        }
    }

    /// A convenience: a queue of ready responses followed by ONE pending
    /// send, returning the transport and its single release handle.
    pub(crate) fn with_one_pending(ready: Vec<HttpResponse>) -> (Self, PendingSendRelease) {
        let (release, pending) = PendingBody::new();
        let mut queued: Vec<ScriptedResponse> =
            ready.into_iter().map(ScriptedResponse::Ready).collect();
        queued.push(ScriptedResponse::Pending(pending));
        (
            ScriptedTransport {
                requests: Mutex::new(Vec::new()),
                responses: Mutex::new(queued.into()),
            },
            PendingSendRelease(release),
        )
    }

    /// A convenience: a queue of ready responses followed by ONE SSE
    /// response whose BODY stays pending until the test releases it,
    /// returning the transport and its single release handle. The response
    /// HEADERS arrive immediately (status 200, Content-Type:
    /// text/event-stream) — this models the SSE-READ cancellation arm,
    /// where the body read inside `read_sse_response` is what stays pending.
    pub(crate) fn with_pending_sse_body(ready: Vec<HttpResponse>) -> (Self, PendingSseBodyRelease) {
        let (release, pending) = PendingBody::new();
        let mut queued: Vec<ScriptedResponse> =
            ready.into_iter().map(ScriptedResponse::Ready).collect();
        queued.push(ScriptedResponse::PendingSseBody(pending));
        (
            ScriptedTransport {
                requests: Mutex::new(Vec::new()),
                responses: Mutex::new(queued.into()),
            },
            PendingSseBodyRelease(release),
        )
    }

    pub(crate) fn requests(&self) -> Vec<HttpRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl HttpTransport for ScriptedTransport {
    fn post(
        &self,
        req: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HttpResponse, String>> + Send>> {
        self.requests.lock().unwrap().push(req);
        let slot = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("a scripted response for every request");
        match slot {
            ScriptedResponse::Ready(resp) => Box::pin(async move { Ok(resp) }),
            ScriptedResponse::Pending(pending) => Box::pin(async move {
                // The pending body resolves when the test releases it; the
                // released bytes become the body of a `200 OK` JSON response.
                // Read through `HttpBody::pending` (the pub(crate) path —
                // `PendingBody::bytes` itself is private to http_transport).
                let bytes = HttpBody::pending(pending).bytes().await?;
                Ok(HttpResponse {
                    status: 200,
                    headers: vec![("Content-Type".to_string(), "application/json".to_string())],
                    body: HttpBody::immediate(bytes),
                })
            }),
            ScriptedResponse::PendingSseBody(pending) => Box::pin(async move {
                // The response arrives IMMEDIATELY (status + SSE content
                // type), but the BODY is a pending body: the whole-body read
                // inside `read_sse_response` stays pending until the test
                // releases it. This models the READ arm of the cancellation
                // race — the response has arrived, the body read is pending.
                Ok(HttpResponse {
                    status: 200,
                    headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
                    body: HttpBody::pending(pending),
                })
            }),
        }
    }
}

/// A response factory: builds the owned response for ONE request. It
/// receives the request so it can echo the request's own JSON-RPC `id` —
/// essential for a replay, which allocates a FRESH id rather than
/// reusing the original body bytes.
pub(crate) type ResponseFactory = Box<dyn Fn(&HttpRequest) -> HttpResponse + Send>;

/// A method-aware scripted transport: inspects each recorded request's
/// JSON-RPC `method` and builds a response from a per-method script of
/// factories. When a method's script is exhausted, its LAST factory
/// repeats, so a replay of the same method still gets a response.
pub(crate) struct MethodAwareTransport {
    requests: Mutex<Vec<HttpRequest>>,
    scripts: Mutex<std::collections::HashMap<String, VecDeque<ResponseFactory>>>,
}

impl MethodAwareTransport {
    pub(crate) fn new(scripts: Vec<(&str, Vec<ResponseFactory>)>) -> Self {
        let mut map = std::collections::HashMap::new();
        for (method, factories) in scripts {
            map.insert(method.to_string(), factories.into());
        }
        MethodAwareTransport {
            requests: Mutex::new(Vec::new()),
            scripts: Mutex::new(map),
        }
    }

    pub(crate) fn requests(&self) -> Vec<HttpRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl HttpTransport for MethodAwareTransport {
    fn post(
        &self,
        req: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HttpResponse, String>> + Send>> {
        // Extract the method BEFORE recording (the request is moved into
        // the recorder below).
        let method = serde_json::from_slice::<Value>(&req.body)
            .ok()
            .and_then(|v| v["method"].as_str().map(str::to_string))
            .unwrap_or_default();
        // Build the response from the request (the factory may need to
        // echo the request's own JSON-RPC id), then record the original.
        let resp = {
            let mut scripts = self.scripts.lock().unwrap();
            let queue = scripts
                .get_mut(&method)
                .expect("a scripted response for every method");
            if queue.len() > 1 {
                let factory = queue.pop_front().expect("a queued factory");
                factory(&req)
            } else {
                // The last factory for a method REPEATS, so a replay of the
                // same method still gets a response.
                let factory = queue.front().expect("a scripted factory");
                factory(&req)
            }
        };
        self.requests.lock().unwrap().push(req);
        Box::pin(async move { Ok(resp) })
    }
}

/// Build a response factory that echoes the request's own JSON-RPC `id`
/// with a fixed result payload.
pub(crate) fn echoing_factory(result: Value) -> ResponseFactory {
    Box::new(move |req: &HttpRequest| {
        let id = serde_json::from_slice::<Value>(&req.body)
            .ok()
            .and_then(|v| v.get("id").cloned())
            .unwrap_or(Value::Null);
        super::support::json_response(
            200,
            serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        )
    })
}

// ─────────────────────────────────────────────────────────────────────────────
// Adapter contract tests
// ─────────────────────────────────────────────────────────────────────────────

use tokio_util::sync::CancellationToken;

fn cancel_token() -> CancellationToken {
    CancellationToken::new()
}

#[tokio::test]
async fn scripted_transport_records_every_request_and_answers_in_order() {
    // The handshake is TWO requests; script both and prove the order and
    // that the notification is accounted for.
    let transport = Arc::new(ScriptedTransport::new(handshake_responses()));
    let client =
        HttpClient::connect_with_transport(&scripted_def(), &cancel_token(), transport.clone())
            .await
            .expect("the handshake completes through the scripted transport");

    let requests = transport.requests();
    assert_eq!(requests.len(), 2, "initialize + notifications/initialized");
    let body0: Value = serde_json::from_slice(&requests[0].body).expect("a JSON body");
    assert_eq!(body0["method"], "initialize");
    let body1: Value = serde_json::from_slice(&requests[1].body).expect("a JSON body");
    assert_eq!(body1["method"], "notifications/initialized");
    assert!(body1.get("id").is_none(), "a notification carries NO id");
    drop(client);
}

#[tokio::test]
async fn method_aware_transport_keys_responses_on_the_method() {
    // `initialize` → success, the notification → empty 202, `tools/list`
    // → a canned tool set. No request index is assumed.
    let transport = Arc::new(MethodAwareTransport::new(vec![
        (
            "initialize",
            vec![echoing_factory(super::support::initialize_result())],
        ),
        (
            "notifications/initialized",
            vec![Box::new(|_req| notification_response())],
        ),
        (
            "tools/list",
            vec![echoing_factory(super::support::tools_list_result())],
        ),
    ]));
    let client =
        HttpClient::connect_with_transport(&scripted_def(), &cancel_token(), transport.clone())
            .await
            .expect("the handshake completes");
    let tools = client
        .list_tools(&cancel_token())
        .await
        .expect("tools/list answers through the method-aware transport");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "echo");

    let requests = transport.requests();
    assert_eq!(requests.len(), 3);
    drop(client);
}

#[tokio::test]
async fn a_401_scripted_response_maps_to_needs_auth_on_an_oauth_server() {
    // The 401 → `needs-auth` mapping, driven entirely in memory.
    let transport = Arc::new(ScriptedTransport::new(vec![unauthorized_response()]));
    let mut def = scripted_def();
    def.auth = AuthSpec::OAuth {
        grant_type: Some("authorization_code".into()),
        client_id: None,
        client_secret: None,
        scope: None,
        redirect_uri: None,
        client_name: None,
        authorization_server_url: None,
    };
    let r = HttpClient::connect_with_transport(&def, &cancel_token(), transport).await;
    match r {
        Err(e) => assert_eq!(e, "needs-auth", "a 401 on an OAuth server is `needs-auth`"),
        Ok(_) => panic!("a 401 on an OAuth server should be an error, not Ok"),
    }
}

#[tokio::test]
async fn a_pending_send_stays_pending_until_released() {
    // A pending send models a response whose body never arrives on its
    // own — the shape a later cancellation test races against a token.
    let (transport, release) =
        ScriptedTransport::with_one_pending(vec![initialize_response(1), notification_response()]);
    let transport = Arc::new(transport);
    let client =
        HttpClient::connect_with_transport(&scripted_def(), &cancel_token(), transport.clone())
            .await
            .expect("the handshake completes");

    let cancel = cancel_token();
    let args = serde_json::json!({ "text": "hi" });
    let mut call = Box::pin(client.call_tool("echo", &args, &cancel));
    // Prove the call reached the pending send before releasing it. A sleep
    // alone does not prove which state the unawaited future reached.
    assert_poll_pending(&mut call);
    // Release it with a JSON-RPC result body (id 2: initialize=1, the
    // notification does not allocate, tools/call=2).
    release.send(
        br#"{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"hi"}]}}"#.to_vec(),
    );
    let result = call
        .await
        .expect("the pending send completes when released");
    assert_eq!(result.text, "hi");
    drop(client);
}
