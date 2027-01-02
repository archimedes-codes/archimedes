// Shared raw-server fixtures for the HTTP transport tests.
//
// Also shared SCRIPTED-TRANSPORT fixtures: the in-memory protocol tests in
// `scripted.rs`, `session_and_auth.rs`, `response_shape.rs` and
// `retry_and_bytes.rs` build their requests through the owned
// `HttpTransport` seam (`crate::http_transport`) and never dial a socket.
// The helpers below are the common shapes those tests need — a scripted
// `HttpDef`, JSON/202/initialize response builders, and header/body
// assertion helpers that read the captured `HttpRequest`s directly.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::http::PROTOCOL_VERSION;
use crate::http_transport::{HttpBody, HttpRequest, HttpResponse};
use crate::types::{AuthSpec, HttpDef};

// ─────────────────────────────────────────────────────────────────────────────
// Scripted-transport fixtures (in-memory; no socket is ever dialed)
// ─────────────────────────────────────────────────────────────────────────────

/// A `HttpDef` whose URL is a `.invalid` placeholder — the scripted
/// transport never dials it, so the URL only needs to be well-formed.
pub(crate) fn scripted_def() -> HttpDef {
    HttpDef {
        url: "http://scripted.invalid/mcp".to_string(),
        headers: Default::default(),
        auth: AuthSpec::None,
    }
}

/// Build a JSON response with the given status and body (an owned
/// `HttpResponse` for the scripted transport).
pub(crate) fn json_response(status: u16, body: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("Content-Type".to_string(), "application/json".to_string())],
        body: HttpBody::immediate(serde_json::to_vec(&body).expect("the body serializes")),
    }
}

/// An empty `202 Accepted` — the spec-compliant response to an accepted
/// JSON-RPC notification. The handshake's `notifications/initialized` is
/// best-effort, but every scripted sequence must account for it explicitly.
pub(crate) fn notification_response() -> HttpResponse {
    HttpResponse {
        status: 202,
        headers: vec![],
        body: HttpBody::immediate(Vec::new()),
    }
}

/// The canned `initialize` result (the handshake's expected shape).
pub(crate) fn initialize_result() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {},
        "serverInfo": { "name": "fake-http", "version": "0.1.0" }
    })
}

/// A `200 OK` JSON response carrying an `initialize` result for `id`.
pub(crate) fn initialize_response(id: u64) -> HttpResponse {
    json_response(
        200,
        json!({ "jsonrpc": "2.0", "id": id, "result": initialize_result() }),
    )
}

/// The standard handshake response pair: `initialize` (id 1) then the
/// notification's empty `202`. Every scripted `connect` sequence starts
/// with these two responses, in this order.
pub(crate) fn handshake_responses() -> Vec<HttpResponse> {
    vec![initialize_response(1), notification_response()]
}

/// A canned `tools/list` result with one `echo` tool.
pub(crate) fn tools_list_result() -> Value {
    json!({
        "tools": [{ "name": "echo", "description": "echo", "inputSchema": { "type": "object" } }]
    })
}

/// A `200 OK` JSON response carrying a `tools/list` result for `id`.
pub(crate) fn tools_list_response(id: u64) -> HttpResponse {
    json_response(
        200,
        json!({ "jsonrpc": "2.0", "id": id, "result": tools_list_result() }),
    )
}

/// A `200 OK` JSON-RPC `error` response for `id`.
pub(crate) fn jsonrpc_error_response(id: u64, code: i64, message: &str) -> HttpResponse {
    json_response(
        200,
        json!({
            "jsonrpc": "2.0", "id": id,
            "error": { "code": code, "message": message }
        }),
    )
}

/// A `401 Unauthorized` response (an OAuth server's `needs-auth` trigger).
pub(crate) fn unauthorized_response() -> HttpResponse {
    HttpResponse {
        status: 401,
        headers: vec![("Content-Type".to_string(), "application/json".to_string())],
        body: HttpBody::immediate(br#"{"error":"invalid_token"}"#.to_vec()),
    }
}

/// Parse a recorded request's body as JSON.
pub(crate) fn request_json(req: &HttpRequest) -> Value {
    serde_json::from_slice(&req.body).expect("a JSON-RPC request body")
}

/// The value of a header on a recorded request (case-insensitive name).
pub(crate) fn request_header<'a>(req: &'a HttpRequest, name: &str) -> Option<&'a str> {
    req.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// The JSON-RPC `method` of a recorded request.
pub(crate) fn request_method(req: &HttpRequest) -> String {
    request_json(req)["method"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// Build a raw HTTP response (a status line + headers + a `Content-Length`
/// + a body).
pub(crate) fn http_response(status: &str, headers: &str, body: &str) -> String {
    format!(
        "{status}\r\n{headers}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// A raw HTTP server: reads the request (headers + body), applies the
/// handler (raw request bytes → raw response bytes + whether to
/// dribble the body in 50 ms chunks), and records the request headers
/// (for the session-id test).
/// The test server's handler (a raw request → a raw response + whether to
/// dribble the body).
pub(crate) type TestHandler = Box<dyn Fn(&str, &str) -> (String, bool) + Send>;

/// Handle the requests on a connection (keep-alive — until the client
/// closes it).
///
/// PRESERVES LEFTOVER BYTES between requests: `data` is declared OUTSIDE
/// the loop and any bytes read beyond the current request's headers+body
/// are carried into the next iteration. The pre-fix code recreated `data`
/// on each iteration, silently dropping pipelined or already-buffered
/// bytes — a fixture defect that could corrupt the request stream.
async fn handle_connection(
    stream: &mut tokio::net::TcpStream,
    handler: &Mutex<TestHandler>,
    recorded: &Mutex<Vec<String>>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buf = [0u8; 8192];
    let mut data: Vec<u8> = Vec::new();
    loop {
        // Read the request headers (until `\r\n\r\n`), preserving any
        // bytes already in `data` from a previous iteration.
        while !data.windows(4).any(|w| w == b"\r\n\r\n") {
            let Ok(n) = stream.read(&mut buf).await else {
                return;
            };
            if n == 0 {
                return; // the client closed the connection.
            }
            data.extend_from_slice(&buf[..n]);
        }
        let header_end = data.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let headers = String::from_utf8_lossy(&data[..header_end + 4]).to_string();
        let content_length = headers
            .lines()
            .find_map(|l| {
                l.to_lowercase()
                    .strip_prefix("content-length:")
                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
            })
            .unwrap_or(0);
        // Read headers and body into `data` itself. Bytes read while
        // completing the body may already contain the next request; keeping
        // them only in `body` would discard those bytes from `data`.
        while data.len() < header_end + 4 + content_length {
            let Ok(n) = stream.read(&mut buf).await else {
                return;
            };
            if n == 0 {
                return;
            }
            data.extend_from_slice(&buf[..n]);
        }
        let consumed = header_end + 4 + content_length;
        let body_str = String::from_utf8_lossy(&data[header_end + 4..consumed]).to_string();
        data = data[consumed..].to_vec();
        recorded.lock().unwrap().push(headers.clone());
        let (response, dribble) = handler.lock().unwrap()(&headers, &body_str);
        if dribble {
            // Dribble ONLY the body (the headers go out immediately — a
            // real SSE server sends the headers at once and then streams
            // the body). Split at the header/body boundary (`\r\n\r\n`).
            let bytes_all = response.as_bytes();
            let sep = bytes_all
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .unwrap_or(0);
            if stream.write_all(&bytes_all[..sep + 4]).await.is_err() {
                return;
            }
            let bytes = bytes_all[sep + 4..].to_vec();
            let mut i = 0;
            while i < bytes.len() {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                let end = (i + 1).min(bytes.len());
                if stream.write_all(&bytes[i..end]).await.is_err() {
                    return;
                }
                i = end;
            }
        } else if stream.write_all(response.as_bytes()).await.is_err() {
            return;
        }
    }
}

pub(crate) fn http_server(
    listener: tokio::net::TcpListener,
    handler: Arc<Mutex<TestHandler>>,
    recorded: Arc<Mutex<Vec<String>>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            // Spawn a task PER CONNECTION so a keep-alive connection that
            // stays open does NOT block the acceptance of a second
            // connection. The pre-fix serial structure awaited
            // `handle_connection` inline, which starved any second
            // connection while the first stayed open — the hazard this
            // fixture now removes (see the two-connection test in
            // `timeout_and_cancel.rs`).
            let handler = handler.clone();
            let recorded = recorded.clone();
            tokio::spawn(async move {
                handle_connection(&mut stream, &handler, &recorded).await;
            });
        }
    })
}

/// A `HttpDef` (a URL + an optional auth).
pub(crate) fn http_def(url: &str, auth: AuthSpec) -> HttpDef {
    HttpDef {
        url: url.to_string(),
        headers: Default::default(),
        auth,
    }
}

pub(crate) fn cancel() -> CancellationToken {
    CancellationToken::new()
}

/// A canned `tools/list` / `tools/call` result (a `Value`).
pub(crate) fn canned_result(method: &str, v: &Value) -> Value {
    match method {
        "initialize" => json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "serverInfo": { "name": "fake-http", "version": "0.1.0" }
        }),
        "tools/list" => json!({
            "tools": [{ "name": "echo", "description": "echo", "inputSchema": { "type": "object" } }]
        }),
        "tools/call" => {
            let t = v["params"]["arguments"]["text"]
                .as_str()
                .unwrap_or_default();
            json!({ "content": [{ "type": "text", "text": t }] })
        }
        _ => json!({}),
    }
}

/// A handler that answers with a JSON response.
pub(crate) fn json_handler(extra_headers: &'static str) -> TestHandler {
    Box::new(move |_h, body| {
        let v: Value = serde_json::from_str(body).expect("a JSON body");
        let method = v["method"].as_str().unwrap_or_default();
        let id = v["id"].clone();
        let result = canned_result(method, &v);
        let resp = json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string();
        (
            http_response(
                "HTTP/1.1 200 OK",
                &format!("Content-Type: application/json{extra_headers}"),
                &resp,
            ),
            false,
        )
    })
}

/// A handler that answers with an SSE response.
pub(crate) fn sse_handler(dribble: bool) -> TestHandler {
    Box::new(move |_h, body| {
        let v: Value = serde_json::from_str(body).expect("a JSON body");
        let method = v["method"].as_str().unwrap_or_default();
        let id = v["id"].clone();
        let result = canned_result(method, &v);
        let resp = json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string();
        (
            http_response(
                "HTTP/1.1 200 OK",
                "Content-Type: text/event-stream",
                &format!("event: message\r\ndata: {resp}\r\n\r\n"),
            ),
            dribble,
        )
    })
}

/// A handler that responds quickly to `initialize` / `tools/list` (JSON)
/// but DRIBBLES the `tools/call` response (an SSE `message` event in 50 ms
/// chunks — a healthy slow stream, under the `read_timeout`).
pub(crate) fn slow_handler() -> TestHandler {
    Box::new(move |_h, body| {
        let v: Value = serde_json::from_str(body).expect("a JSON body");
        let method = v["method"].as_str().unwrap_or_default();
        let id = v["id"].clone();
        let result = canned_result(method, &v);
        let resp = json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string();
        if method == "tools/call" {
            // Dribble the `tools/call` response (an SSE `message` event).
            (
                http_response(
                    "HTTP/1.1 200 OK",
                    "Content-Type: text/event-stream",
                    &format!("event: message\r\ndata: {resp}\r\n\r\n"),
                ),
                true,
            )
        } else {
            // A fast JSON response (the handshake / `tools/list`).
            (
                http_response("HTTP/1.1 200 OK", "Content-Type: application/json", &resp),
                false,
            )
        }
    })
}

/// A server for the STALLED-BODY timeout test: it answers the `initialize`
/// handshake and `notifications/initialized` FAST (JSON), then for
/// `tools/call` it writes the SSE HEADERS immediately (status 200,
/// Content-Type: text/event-stream) and then NEVER writes a single body
/// byte — the body read stalls forever, exceeding any idle read timeout.
///
/// Why this fixture is test-local rather than a `TestHandler` over
/// `http_server`: the harness handler is a SYNC
/// `Box<dyn Fn(&str, &str) -> (String, bool) + Send>` — it cannot
/// `tokio::time::sleep` (a nested runtime panics) and `std::thread::sleep`
/// is forbidden here. The stall is an `await` inside the spawned server
/// task, which means the fixture owns its request read (the same
/// `\r\n\r\n` + `Content-Length` discipline `handle_connection` uses).
pub(crate) fn stalled_body_server(
    listener: tokio::net::TcpListener,
    recorded: Arc<Mutex<Vec<String>>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let recorded = recorded.clone();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut stream = stream;
                let mut buf = [0u8; 8192];
                let mut data: Vec<u8> = Vec::new();
                loop {
                    // Read the request headers (until `\r\n\r\n`).
                    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
                        let Ok(n) = stream.read(&mut buf).await else {
                            return;
                        };
                        if n == 0 {
                            return; // the client closed the connection.
                        }
                        data.extend_from_slice(&buf[..n]);
                    }
                    let header_end = data.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
                    let headers = String::from_utf8_lossy(&data[..header_end + 4]).to_string();
                    let content_length = headers
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    // Keep all reads in `data`: a read completing this body
                    // can also contain the next request's bytes.
                    while data.len() < header_end + 4 + content_length {
                        let Ok(n) = stream.read(&mut buf).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        data.extend_from_slice(&buf[..n]);
                    }
                    let consumed = header_end + 4 + content_length;
                    let body_str =
                        String::from_utf8_lossy(&data[header_end + 4..consumed]).to_string();
                    data = data[consumed..].to_vec();
                    recorded.lock().unwrap().push(headers.clone());
                    let v: Value = serde_json::from_str(&body_str).unwrap_or(Value::Null);
                    let method = v["method"].as_str().unwrap_or_default().to_string();
                    if method == "tools/call" {
                        // Write the SSE HEADERS immediately, then STALL —
                        // never write a single body byte. The client's
                        // whole-body read (inside `read_sse_response`)
                        // exceeds the idle read timeout and errors.
                        let headers_only =
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
                        if stream.write_all(headers_only.as_bytes()).await.is_err() {
                            return;
                        }
                        // Stall forever — the test's read_timeout will fire.
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        return;
                    }
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": v["id"].clone(),
                        "result": canned_result(&method, &v)
                    })
                    .to_string();
                    let resp =
                        http_response("HTTP/1.1 200 OK", "Content-Type: application/json", &resp);
                    if stream.write_all(resp.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    })
}

/// Poll the harness's request recorder until at least `want` requests have
/// been RECORDED. A recorded request proves the server READ it (the record
/// at `handle_connection` precedes the response write), which is the
/// ARRIVAL PROOF the cancel phases need — a cancel that fires before the
/// request arrives is the SEND arm (`:164`), never the READ arm (`:235`).
/// Returns whether the threshold was reached before `limit`, so the caller
/// FAILS LOUDLY on a miss instead of hanging on an un-armed cancel.
pub(crate) async fn wait_for_recorded(
    recorded: &Arc<Mutex<Vec<String>>>,
    want: usize,
    limit: Duration,
) -> bool {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        if recorded.lock().unwrap().len() >= want {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A server for the SEND-arm cancel phase: it answers the `initialize`
/// handshake and `notifications/initialized` FAST (JSON, via
/// `canned_result`) — so the client reaches `tools/call` — and then NEVER
/// ANSWERS the `tools/call`: it records the request and awaits a 6 s sleep
/// before writing a SINGLE response byte.
///
/// Why this fixture is test-local rather than a `TestHandler` over
/// `http_server`: the harness handler is a SYNC
/// `Box<dyn Fn(&str, &str) -> (String, bool) + Send>` — it cannot
/// `tokio::time::sleep` (a nested runtime panics) and `std::thread::sleep`
/// is forbidden here (it would occupy one of this runtime's 4 worker
/// threads for the whole stall). The stall is an `await` inside the spawned
/// server task, which means the fixture owns its request read (the same
/// `\r\n\r\n` + `Content-Length` discipline `handle_connection` uses).
///
/// The 6 s stall EXCEEDS the client's hardcoded 5 s `connect_timeout`
/// (`build_client` :58) on purpose, so the fixture can never turn the
/// observable into a timeout; the cancel lands ~100 ms after the request is
/// recorded, so the stall is never waited out — it only has to outlive the
/// assertion.
pub(crate) fn unanswered_call_server(
    listener: tokio::net::TcpListener,
    recorded: Arc<Mutex<Vec<String>>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut buf = [0u8; 8192];
        'accept: loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut data = Vec::new();
            loop {
                // The request headers (until `\r\n\r\n`).
                while !data.windows(4).any(|w| w == b"\r\n\r\n") {
                    let Ok(n) = stream.read(&mut buf).await else {
                        continue 'accept;
                    };
                    if n == 0 {
                        continue 'accept; // the client closed the connection.
                    }
                    data.extend_from_slice(&buf[..n]);
                }
                let header_end = data.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
                let headers = String::from_utf8_lossy(&data[..header_end + 4]).to_string();
                let content_length = headers
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                    })
                    .unwrap_or(0);
                // The final body read can also buffer the next request.
                while data.len() < header_end + 4 + content_length {
                    let Ok(n) = stream.read(&mut buf).await else {
                        continue 'accept;
                    };
                    if n == 0 {
                        continue 'accept;
                    }
                    data.extend_from_slice(&buf[..n]);
                }
                let consumed = header_end + 4 + content_length;
                let body_str = String::from_utf8_lossy(&data[header_end + 4..consumed]).to_string();
                data = data[consumed..].to_vec();
                recorded.lock().unwrap().push(headers);
                let v: Value = serde_json::from_str(&body_str).unwrap_or(Value::Null);
                let method = v["method"].as_str().unwrap_or_default().to_string();
                if method == "tools/call" {
                    // NEVER answered — not one response byte is written.
                    tokio::time::sleep(Duration::from_secs(6)).await;
                    return;
                }
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": v["id"].clone(),
                    "result": canned_result(&method, &v)
                })
                .to_string();
                let resp =
                    http_response("HTTP/1.1 200 OK", "Content-Type: application/json", &resp);
                if stream.write_all(resp.as_bytes()).await.is_err() {
                    return;
                }
            }
        }
    })
}
