// Shared raw-server fixtures for the HTTP transport tests.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::http::PROTOCOL_VERSION;
use crate::types::{AuthSpec, HttpDef};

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
async fn handle_connection(
    stream: &mut tokio::net::TcpStream,
    handler: &Mutex<TestHandler>,
    recorded: &Mutex<Vec<String>>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buf = [0u8; 8192];
    loop {
        let mut data = Vec::new();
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
        let mut body = data[header_end + 4..].to_vec();
        while body.len() < content_length {
            let Ok(n) = stream.read(&mut buf).await else {
                return;
            };
            if n == 0 {
                break;
            }
            body.extend_from_slice(&buf[..n]);
        }
        let body_str = String::from_utf8_lossy(&body).to_string();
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
            handle_connection(&mut stream, &handler, &recorded).await;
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
                let mut body = data[header_end + 4..].to_vec();
                while body.len() < content_length {
                    let Ok(n) = stream.read(&mut buf).await else {
                        continue 'accept;
                    };
                    if n == 0 {
                        break;
                    }
                    body.extend_from_slice(&buf[..n]);
                }
                let consumed = (header_end + 4 + content_length).min(data.len());
                data = data[consumed..].to_vec();
                let body_str = String::from_utf8_lossy(&body).to_string();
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
