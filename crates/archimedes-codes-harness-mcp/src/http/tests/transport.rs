// Transport-seam tests: the owned `HttpTransport` boundary and its reqwest
// adapter, exercised WITHOUT sockets (except where the adapter itself must
// be proven against a real response — those two tests use a raw loopback
// listener and are the adapter's own regression pins, not a replacement
// for the real-socket suite in the sibling modules).
//
// These pin the seam's CONTRACT (owned request/response shapes, the
// case-insensitive header lookups, the body ownership semantics, the
// test-only body variants, the injected-construction path) at the unit
// level.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::http::HttpClient;
use crate::http_transport::{
    HttpBody, HttpRequest, HttpResponse, HttpTransport, PendingBody, ReqwestTransport,
};
use crate::types::{AuthSpec, HttpDef};

use super::assert_poll_pending;

/// A `HttpDef` for a transport-injected client (no socket is ever dialed
/// by the scripted transport).
fn def() -> HttpDef {
    HttpDef {
        url: "http://transport.invalid/mcp".to_string(),
        headers: Default::default(),
        auth: AuthSpec::None,
    }
}

/// A scripted transport: records every request and replays a queue of
/// scripted responses (one per request, in order).
struct ScriptedTransport {
    requests: Mutex<Vec<HttpRequest>>,
    responses: Mutex<VecDeque<HttpResponse>>,
}

impl ScriptedTransport {
    fn new(responses: Vec<HttpResponse>) -> Self {
        Self {
            requests: Mutex::new(Vec::new()),
            responses: Mutex::new(responses.into()),
        }
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl HttpTransport for ScriptedTransport {
    fn post(
        &self,
        req: HttpRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<HttpResponse, String>> + Send>>
    {
        self.requests.lock().unwrap().push(req);
        let resp = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("a scripted response for every request");
        Box::pin(async move { Ok(resp) })
    }
}

/// Build a JSON response with the given status and body.
fn json_response(status: u16, body: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("Content-Type".to_string(), "application/json".to_string())],
        body: HttpBody::immediate(serde_json::to_vec(&body).expect("the body serializes")),
    }
}

/// A canned `initialize` result (the handshake's expected shape).
fn initialize_result() -> Value {
    json!({
        "protocolVersion": "2025-06-18",
        "capabilities": {},
        "serverInfo": { "name": "fake-http", "version": "0.1.0" }
    })
}

fn initialize_response(id: u64) -> HttpResponse {
    json_response(
        200,
        json!({ "jsonrpc": "2.0", "id": id, "result": initialize_result() }),
    )
}

fn cancel_token() -> tokio_util::sync::CancellationToken {
    tokio_util::sync::CancellationToken::new()
}

#[tokio::test]
async fn injected_transport_runs_the_handshake_without_sockets() {
    // The handshake (initialize → notifications/initialized) is TWO
    // requests; script both responses.
    let transport = Arc::new(ScriptedTransport::new(vec![
        initialize_response(1),
        json_response(202, Value::Null),
    ]));
    let client = HttpClient::connect_with_transport(&def(), &cancel_token(), transport.clone())
        .await
        .expect("the handshake completes through the injected transport");

    let requests = transport.requests();
    assert_eq!(requests.len(), 2, "initialize + notifications/initialized");
    assert_eq!(requests[0].url, "http://transport.invalid/mcp");
    assert_eq!(requests[0].method, "POST");
    let body: Value = serde_json::from_slice(&requests[0].body).expect("a JSON body");
    assert_eq!(body["method"], "initialize");
    assert_eq!(body["id"], 1);
    let body: Value = serde_json::from_slice(&requests[1].body).expect("a JSON body");
    assert_eq!(body["method"], "notifications/initialized");
    assert!(body.get("id").is_none(), "a notification carries NO id");
    drop(client);
}

#[tokio::test]
async fn response_headers_are_case_insensitive_for_session_and_content_type() {
    // `Mcp-Session-Id` in ANY case is stored and resent; `Content-Type` in
    // any case selects the JSON vs SSE path.
    let transport = Arc::new(ScriptedTransport::new(vec![
        HttpResponse {
            status: 200,
            headers: vec![
                ("mcp-session-id".to_string(), "sess-1".to_string()),
                ("content-type".to_string(), "application/json".to_string()),
            ],
            body: HttpBody::immediate(
                serde_json::to_vec(&json!({
                    "jsonrpc": "2.0", "id": 1, "result": initialize_result()
                }))
                .expect("the body serializes"),
            ),
        },
        json_response(202, Value::Null),
        json_response(
            200,
            json!({ "jsonrpc": "2.0", "id": 3, "result": { "tools": [] } }),
        ),
    ]));
    let client = HttpClient::connect_with_transport(&def(), &cancel_token(), transport.clone())
        .await
        .expect("the handshake completes");
    let tools = client
        .list_tools(&cancel_token())
        .await
        .expect("tools/list answers through the injected transport");
    assert!(tools.is_empty());

    let requests = transport.requests();
    let resent = requests[2]
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("mcp-session-id"))
        .map(|(_, v)| v.clone());
    assert_eq!(
        resent.as_deref(),
        Some("sess-1"),
        "the session id learned from a lowercased response header is resent"
    );
}

#[tokio::test]
async fn pending_body_completes_when_released_and_drives_the_sse_path() {
    // A test-only PENDING body: the SSE whole-body read stays pending
    // until the test releases it, proving the body abstraction can model
    // a controlled completion without a socket.
    let (release, pending) = PendingBody::new();
    let transport = Arc::new(ScriptedTransport::new(vec![
        initialize_response(1),
        json_response(202, Value::Null),
        HttpResponse {
            status: 200,
            headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
            body: HttpBody::pending(pending),
        },
    ]));
    let client = HttpClient::connect_with_transport(&def(), &cancel_token(), transport)
        .await
        .expect("the handshake completes");

    let cancel = cancel_token();
    let args = json!({ "text": "hi" });
    let mut call = Box::pin(client.call_tool("echo", &args, &cancel));
    // Let the call reach the body read, then release it with an SSE
    // `message` event. Polling first proves the body—not the pre-send
    // cancellation arm—is the state being completed. The id counter:
    // initialize=1, the notification does not allocate, tools/call=2.
    assert_poll_pending(&mut call);
    release.send(
        b"event: message\r\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\r\n\r\n"
            .to_vec(),
    );
    let result = call.await.expect("the SSE body completes when released");
    assert_eq!(result.text, "hi");
}

#[tokio::test]
async fn immediate_body_supports_bytes_text_and_json_reads() {
    // The test-only immediate body variant supports all three read
    // operations the client uses, each consuming the body.
    let body = HttpBody::immediate(b"{\"a\":1}".to_vec());
    let v: Value = body.json().await.expect("the JSON reads");
    assert_eq!(v, json!({ "a": 1 }));

    let body = HttpBody::immediate(b"hello".to_vec());
    let text = body.text().await.expect("the text reads");
    assert_eq!(text, "hello");

    let body = HttpBody::immediate(b"raw".to_vec());
    let bytes = body.bytes().await.expect("the bytes read");
    assert_eq!(bytes, b"raw");
}

#[tokio::test]
async fn pending_body_bytes_text_and_json_all_await_the_release() {
    // Each read operation on a pending body awaits the same release.
    for kind in ["bytes", "text", "json"] {
        let (release, pending) = PendingBody::new();
        let body = HttpBody::pending(pending);
        let reader = tokio::spawn(async move {
            match kind {
                "bytes" => body.bytes().await.map(|b| b.len()),
                "text" => body.text().await.map(|t| t.len()),
                _ => body.json().await.map(|v| v.to_string().len()),
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        release.send(b"{\"a\":1}".to_vec());
        let len = reader
            .await
            .expect("the reader task joins")
            .expect("the read completes");
        assert!(len > 0, "the {kind} read produced a non-empty result");
    }
}

#[test]
fn owned_shapes_are_send_sync_and_the_trait_object_is_object_safe() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<HttpRequest>();
    assert_send_sync::<HttpResponse>();
    assert_send_sync::<Arc<dyn HttpTransport>>();
    assert_send_sync::<PendingBody>();
}

#[test]
fn status_text_matches_reqwest_status_code_display() {
    // The `HTTP {status}: {text}` error strings must be byte-identical to
    // the pre-seam ones, which formatted `reqwest::StatusCode`.
    for (code, expected) in [
        (200, "200 OK"),
        (202, "202 Accepted"),
        (401, "401 Unauthorized"),
        (404, "404 Not Found"),
        (500, "500 Internal Server Error"),
    ] {
        let resp = HttpResponse {
            status: code,
            headers: vec![],
            body: HttpBody::immediate(vec![]),
        };
        assert_eq!(resp.status_text(), expected);
        assert_eq!(
            resp.status_text(),
            reqwest::StatusCode::from_u16(code)
                .expect("a valid status")
                .to_string()
        );
    }
}

#[test]
fn header_lookup_is_case_insensitive_and_returns_the_first_value() {
    let resp = HttpResponse {
        status: 200,
        headers: vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("content-type".to_string(), "text/plain".to_string()),
        ],
        body: HttpBody::immediate(vec![]),
    };
    assert_eq!(resp.header("Content-Type"), Some("application/json"));
    assert_eq!(resp.header("content-type"), Some("application/json"));
    assert_eq!(resp.header("CONTENT-TYPE"), Some("application/json"));
    assert_eq!(resp.header("Mcp-Session-Id"), None);
}

#[tokio::test]
async fn reqwest_adapter_maps_a_real_response_into_the_owned_shape() {
    // The adapter's own regression pin: a real response is mapped into the
    // owned shape with the status, headers (original casing preserved) and
    // a reqwest-backed body. This uses a raw loopback listener — it proves
    // the ADAPTER delegates correctly and does NOT replace the real-socket
    // suite in the sibling modules.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    let server = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut stream, _) = listener.accept().await.expect("a connection");
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf).await;
        let body = "{\"ok\":true}";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-Test: yes\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        stream
            .write_all(resp.as_bytes())
            .await
            .expect("the response is written");
    });
    let transport =
        ReqwestTransport::new(crate::http_support::build_client(Duration::from_secs(5)));
    let resp = transport
        .post(HttpRequest {
            url: format!("http://{addr}/mcp"),
            method: "POST".to_string(),
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: b"{}".to_vec(),
        })
        .await
        .expect("the adapter sends");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.header("content-type"), Some("application/json"));
    assert_eq!(resp.header("X-Test"), Some("yes"));
    let body = resp.body.bytes().await.expect("the whole body reads");
    assert_eq!(body, b"{\"ok\":true}");
    server.abort();
}

#[tokio::test]
async fn reqwest_header_lookup_preserves_invalid_and_duplicate_value_semantics() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    let server = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut stream, _) = listener.accept().await.expect("a connection");
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf).await;
        let mut response = b"HTTP/1.1 200 OK\r\nMcp-Session-Id: ".to_vec();
        response.extend_from_slice(&[0x80]);
        response.extend_from_slice(
            b"\r\nMcp-Session-Id: later-value\r\nContent-Type: application/json\r\nContent-Length: 0\r\n\r\n",
        );
        stream
            .write_all(&response)
            .await
            .expect("the response is written");
    });
    let transport =
        ReqwestTransport::new(crate::http_support::build_client(Duration::from_secs(5)));
    let resp = transport
        .post(HttpRequest {
            url: format!("http://{addr}/mcp"),
            method: "POST".to_string(),
            headers: vec![],
            body: b"{}".to_vec(),
        })
        .await
        .expect("the adapter sends");

    assert_eq!(
        resp.header("Mcp-Session-Id"),
        None,
        "an opaque first value is absent, not an empty session id; a later duplicate must not win"
    );
    assert_eq!(resp.header("Content-Type"), Some("application/json"));
    server.abort();
}

#[tokio::test]
async fn reqwest_adapter_error_text_is_reqwests_own() {
    // A connection refused maps to reqwest's `e.to_string()` text — the
    // SAME string the pre-seam call sites produced, not a new taxonomy.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    drop(listener); // nothing is listening: connection refused.
    let transport =
        ReqwestTransport::new(crate::http_support::build_client(Duration::from_secs(5)));
    let err = transport
        .post(HttpRequest {
            url: format!("http://{addr}/mcp"),
            method: "POST".to_string(),
            headers: vec![],
            body: b"{}".to_vec(),
        })
        .await
        .expect_err("the connection is refused");
    assert!(
        err.contains("error sending request"),
        "the error text is reqwest's own, got: {err}"
    );
}
