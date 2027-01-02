use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::support::{
    cancel, canned_result, http_def, http_response, http_server, json_handler, TestHandler,
};
use crate::http::{HttpClient, TokenProvider, PROTOCOL_VERSION};
use crate::types::AuthSpec;

/// The 401 retry test's refresher is a STUB, which is right for an HTTP-layer
/// test — it isolates the transport's replay behaviour from the grant. What it
/// does NOT cover is the MANAGER's seam, and that gap is why a `block_on`
/// bridge in the refresher survived to review: the stub never built a runtime,
/// so nothing panicked here. The manager-side test that does
/// (`the_real_seams_run_on_a_multi_thread_runtime_without_a_nested_runtime` in
/// `manager.rs`) awaits the REAL seam on a multi-thread runtime, which is the
/// production shape and the one that panics on a nested runtime.
/// A 401 on a MID-SESSION request refreshes and replays instead of ending in
/// `needs-auth`.
///
/// THE GAP THIS CLOSES, and why it was worth closing. The stored token is
/// read ONCE, when the connection is built (`manager::usable_token_provider`
/// at the single `ensure_connected` call site), and a 401 on a later request
/// mapped straight to `needs-auth` — so a server with a SHORT-LIVED access
/// token made a person re-authorize every few minutes inside one session while
/// a good refresh token sat in the store. Observed live against a real MCP
/// server whose tokens carry a 300-second TTL: `needs-auth` on every tool call
/// long after a successful authorize, while `status` still read `Connected`
/// (that state is set by the handshake and never re-validated per call).
///
/// THE DISCRIMINATOR IS THE METHOD, NOT A REQUEST COUNT. An earlier draft of
/// this test rejected "the 2nd request" and PASSED WITH NO FIX: the 2nd
/// request is `notifications/initialized`, whose response `connect` discards
/// (`let _ = http.send_notification(…)`), so its 401 was swallowed and
/// `tools/list` was never rejected at all. Keying on `method == "tools/list"`
/// is what makes the pin able to fail.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_a_mid_session_401_refreshes_and_replays_the_request() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    // Reject EXACTLY `tools/list`, once — the handshake and the notification
    // succeed, so `connect` returns Ok and the rejection lands on the call a
    // person actually made. `saw` counts EVERY `tools/list` the server
    // received, which is the wire-level proof of a replay: incrementing only
    // on the rejecting branch would make the count structurally unable to
    // reach 2 (a first draft of this test did exactly that and asserted
    // against a counter that could never move).
    let sent = Arc::new(Mutex::new(0u32));
    let s = sent.clone();
    let handler: Arc<Mutex<TestHandler>> = Arc::new(Mutex::new(Box::new(move |_h, body| {
        let v: Value = serde_json::from_str(body).expect("a JSON body");
        let method = v["method"].as_str().unwrap_or_default();
        if method == "tools/list" {
            let mut g = s.lock().unwrap();
            *g += 1;
            let attempt = *g;
            drop(g);
            if attempt == 1 {
                return (
                    http_response(
                        "HTTP/1.1 401 Unauthorized",
                        "Content-Type: application/json",
                        r#"{"error":"invalid_token"}"#,
                    ),
                    false,
                );
            }
        }
        let id = v["id"].clone();
        let result = canned_result(method, &v);
        let resp = json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string();
        (
            http_response("HTTP/1.1 200 OK", "Content-Type: application/json", &resp),
            false,
        )
    })));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let server = http_server(listener, handler, recorded.clone());

    // Every read of the store is counted: a retry that RE-READS the credential
    // is what a refresh looks like from here. The pre-fix shape reads it once
    // per request but never revisits after a 401, so the count alone is not
    // the assertion — the server's `sent` count and the outcome are.
    let reads = Arc::new(Mutex::new(0u32));
    let r = reads.clone();
    let get_token: TokenProvider = Box::new(move || {
        *r.lock().unwrap() += 1;
        Some("a-token".to_string())
    });
    let mut client = HttpClient::connect(
        &http_def(
            &format!("http://{addr}/mcp"),
            AuthSpec::OAuth {
                grant_type: Some("authorization_code".into()),
                client_id: None,
                client_secret: None,
                scope: None,
                redirect_uri: None,
                client_name: None,
                authorization_server_url: None,
            },
        ),
        Duration::from_secs(5),
        &cancel(),
        Some(get_token),
    )
    .await
    .expect("the handshake succeeds — only `tools/list` is rejected");
    // THE REFRESHER, and this is the part an earlier draft of this test left
    // out. Without one the retry correctly declines to replay — there is
    // nothing to replay WITH — so the test would be asserting that a client
    // with no refresh capability recovers, which is the opposite of the rule.
    // The returned value is what the replay must carry, so `rotated-token`
    // being the wire token on attempt 2 is the assertion that the GRANT ran
    // rather than the same expired token being resent.
    let grants = Arc::new(Mutex::new(0u32));
    let g = grants.clone();
    client.with_token_refresher(Box::new(move || {
        let g = g.clone();
        Box::pin(async move {
            *g.lock().unwrap() += 1;
            Some("rotated-token".to_string())
        })
    }));

    let outcome = client.list_tools(&cancel()).await;
    let server_saw = *sent.lock().unwrap();
    server.abort();

    // (1) THE REPLAY, at the wire: the server saw `tools/list` TWICE. The
    // pre-fix shape sends it once, gets its 401, and returns `needs-auth`.
    assert_eq!(
        server_saw, 2,
        "the rejected `tools/list` must be REPLAYED once after the refresh, so the \
         server saw it twice. It saw {server_saw} time(s) — 1 means the 401 ended \
         the call instead of being retried. Outcome: {outcome:?}"
    );
    // (2) AND the call SUCCEEDS rather than surfacing `needs-auth`.
    assert!(
        outcome.is_ok(),
        "a mid-session 401 that is refreshable must not surface `needs-auth` — \
         that is what made a 5-minute token cost a person a browser flow every \
         few minutes. Got: {outcome:?}"
    );
    let tools = outcome.expect("the retry succeeded");
    assert_eq!(tools.len(), 1, "the replayed call returns the tool set");
    // (3) THE GRANT RAN, and the replay carried the ROTATED token — proving
    // this is a refresh and not the same expired credential sent twice.
    // Compared on the lowercased line, as the Bearer tests do.
    assert_eq!(
        *grants.lock().unwrap(),
        1,
        "the refresher must run exactly once for one replay"
    );
    let header = recorded
        .lock()
        .unwrap()
        .iter()
        .filter(|h| {
            h.to_lowercase()
                .contains("authorization: bearer rotated-token")
        })
        .count();
    assert!(
        header >= 1,
        "the replay must carry the REFRESHED token on the wire, not the expired              one — a resend of the same token is rejected identically and would make              this retry cosmetic. Requests carrying the rotated token: {header}. \nAll \n---\n{}",
        recorded.lock().unwrap().join("\n---\n")
    );
}

/// The `Bearer` prefix ON THE WIRE for a static-header auth spec. Every
/// other test here runs `AuthSpec::None` or `AuthSpec::OAuth`, so nothing
/// pinned that the `format!("Bearer {t}")` built at connect time (`:86`)
/// actually lands as an `Authorization` request header (`:157` in
/// `send_request`, `:281` in `send_notification`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_bearer_prefix_on_the_wire_for_a_static_header_spec() {
    // A literal token (NOT the `env_var` branch — that is a connect-time
    // resolution decision, not a wire byte, and is out of scope here; and
    // NOT the OAuth path, which is `http_401_on_an_oauth_server_is_needs_auth`'s
    // territory).
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    let handler: Arc<Mutex<TestHandler>> = Arc::new(Mutex::new(json_handler("")));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let server = http_server(listener, handler, recorded.clone());
    let client = HttpClient::connect(
        &http_def(
            &format!("http://{addr}/mcp"),
            AuthSpec::Bearer {
                token: Some("s3cr3t-token".to_string()),
                env_var: None,
            },
        ),
        Duration::from_secs(5),
        &cancel(),
        None,
    )
    .await
    .expect("the handshake completes");
    let _ = client
        .list_tools(&cancel())
        .await
        .expect("tools/list answers");
    let _ = client
        .call_tool("echo", &json!({ "text": "auth" }), &cancel())
        .await
        .expect("tools/call answers");
    let headers = recorded.lock().unwrap().clone();
    server.abort();
    // 3 id-bearing requests + the `notifications/initialized` notification
    // — the pin below covers ALL of them, so a leak on ANY request fails.
    assert!(
        headers.len() >= 3,
        "the handshake + the notification + tools/list + tools/call were recorded, got {}",
        headers.len()
    );
    // The `initialize` request (index 0) carries the prefix. Compared on the
    // LOWERCASED header line (the session-id test's pattern at :605-610):
    // the header NAME's casing on the wire is reqwest's, and the compare
    // pins the `bearer ` PREFIX + the token, not reqwest's spelling.
    let initialize = headers[0].to_lowercase();
    assert!(
        initialize.contains("authorization: bearer s3cr3t-token"),
        "the initialize request carries `Authorization: Bearer <token>` on the wire, got:\n{}",
        headers[0]
    );
    // EVERY request of the connection carries it (the header is fixed at
    // connect time and re-attached per request — `:152-157` and the
    // notification's identical path at `:276-282`).
    for (i, h) in headers.iter().enumerate() {
        assert!(
            h.to_lowercase()
                .contains("authorization: bearer s3cr3t-token"),
            "request {i} also carries the `Bearer` prefix, got:\n{h}"
        );
    }

    // ── the negative control: `AuthSpec::None` sends NO `Authorization` ──
    // Its OWN server + client (a fresh connection, so the recorder can only
    // hold this client's bytes).
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    let handler: Arc<Mutex<TestHandler>> = Arc::new(Mutex::new(json_handler("")));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let server = http_server(listener, handler, recorded.clone());
    let client = HttpClient::connect(
        &http_def(&format!("http://{addr}/mcp"), AuthSpec::None),
        Duration::from_secs(5),
        &cancel(),
        None,
    )
    .await
    .expect("the handshake completes");
    let _ = client
        .list_tools(&cancel())
        .await
        .expect("tools/list answers");
    let headers = recorded.lock().unwrap().clone();
    server.abort();
    assert!(
        headers.len() >= 2,
        "the unauthenticated connection recorded its requests, got {}",
        headers.len()
    );
    for (i, h) in headers.iter().enumerate() {
        assert!(
            !h.to_lowercase().contains("authorization:"),
            "an `AuthSpec::None` connection sends NO `Authorization` header at all, but request {i} carries one:\n{h}"
        );
    }
}

/// The exact BYTES of the requests this client puts on the wire — the
/// request line, the headers this crate sets, the JSON-RPC body, and the
/// id sequence. The other tests assert on BEHAVIOUR (a round-trip, a
/// resend, a 401); nothing pinned the bytes themselves, so a change to the
/// construction at `:141-160` that kept behaviour intact would have been
/// invisible.
///
/// **What "byte-exact" claims, and what it does NOT** (the honest scope):
/// - **Claimed:** the compact JSON body, byte for byte; and NAMED header
///   substrings (`POST /mcp HTTP/1.1`, `content-type:`, `accept:`,
///   `x-custom:`) matched as substrings of the recorded request.
/// - **NOT claimed:** the `Host:` header, reqwest's `Content-Length:`, and
///   the ORDER of headers on the wire — those are reqwest/hyper's output,
///   not this crate's, and may move with a reqwest bump. Nothing here pins
///   them.
/// - **The body IS deterministic in this tree,** because `serde_json`
///   1.0.151 (locked) has `preserve_order` OFF, so `Map` is a `BTreeMap`
///   and a given `Value` serializes in SORTED key order — byte-identical
///   run to run. (Note: that means the bytes follow the MAP's sorted order,
///   NOT the `json!` literal order — the keys of the body are written in
///   `jsonrpc,id,method,params` order in the source and arrive as
///   `id,jsonrpc,method,params`.)
/// - **The pin is version-coupled:** the first body embeds
///   `env!("CARGO_PKG_VERSION")` (the `initialize` `clientInfo.version`),
///   so a version bump breaks this test LOUDLY and on purpose — a bump
///   forces the re-pin to happen with eyes open.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_exact_request_bytes_on_the_wire() {
    // Bodies are NOT what `recorded` holds (it stores the request line +
    // headers — `handle_connection` pushes `headers.clone()`), so the
    // bodies ride out through the handler closure on their own recorder.
    // Still the existing harness — no second server abstraction.
    let bodies: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let bodies_in = bodies.clone();
    let handler: TestHandler = Box::new(move |_headers, body| {
        bodies_in.lock().unwrap().push(body.to_string());
        let v: Value = serde_json::from_str(body).expect("a JSON body");
        let method = v["method"].as_str().unwrap_or_default();
        let id = v["id"].clone();
        let resp =
            json!({ "jsonrpc": "2.0", "id": id, "result": canned_result(method, &v) }).to_string();
        (
            http_response("HTTP/1.1 200 OK", "Content-Type: application/json", &resp),
            false,
        )
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let server = http_server(listener, Arc::new(Mutex::new(handler)), recorded.clone());
    // A DIRECT `HttpDef` literal: `http_def` hardcodes EMPTY headers, and
    // this test's whole point includes the static-header loop at `:160`.
    let mut def = http_def(&format!("http://{addr}/mcp"), AuthSpec::None);
    def.headers = BTreeMap::from([("X-Custom".to_string(), "v1".to_string())]);
    let client = HttpClient::connect(&def, Duration::from_secs(5), &cancel(), None)
        .await
        .expect("the handshake completes");
    let _ = client
        .list_tools(&cancel())
        .await
        .expect("tools/list answers");
    let _ = client
        .call_tool("echo", &json!({ "text": "bytes" }), &cancel())
        .await
        .expect("tools/call answers");
    let headers = recorded.lock().unwrap().clone();
    let bodies = bodies.lock().unwrap().clone();
    server.abort();

    // initialize, notifications/initialized, tools/list, tools/call.
    assert_eq!(
        headers.len(),
        4,
        "four requests on one connection, got {}:\n{}",
        headers.len(),
        headers.join("\n---\n")
    );
    assert_eq!(bodies.len(), 4, "four bodies captured");

    // ── the request line (the URL path is test-controlled) ──
    for (i, h) in headers.iter().enumerate() {
        assert!(
            h.starts_with("POST /mcp HTTP/1.1\r\n"),
            "request {i} is a `POST` to the def's path, got: {h}"
        );
    }
    // ── the headers THIS crate sets (named substrings, lowercased: the
    // wire casing is reqwest's; the compare pins the value, not the case) ──
    for (i, h) in headers.iter().enumerate() {
        let low = h.to_lowercase();
        assert!(
            low.contains("content-type: application/json"),
            "request {i} declares the JSON content type (:144), got: {h}"
        );
        assert!(
            low.contains("accept: application/json, text/event-stream"),
            "request {i} advertises both response shapes (:145), got: {h}"
        );
        assert!(
            low.contains("x-custom: v1"),
            "request {i} carries the def's static header — the `static_headers` \
             loop at :160 runs on EVERY request, got: {h}"
        );
    }
    // ── the session id is LEARNED, so the first request cannot carry it ──
    assert!(
        !headers[0].to_lowercase().contains("mcp-session-id:"),
        "the first request cannot resend a session id it has not learned yet, got: {}",
        headers[0]
    );
    // (the resend itself is `http_session_id_is_resent`'s — not duplicated here)

    // ── the id sequence: 1 (initialize), NONE (the notification), 2, 3 ──
    let parsed: Vec<Value> = bodies
        .iter()
        .map(|b| serde_json::from_str(b).expect("a JSON-RPC body"))
        .collect();
    assert_eq!(parsed[0]["method"], "initialize");
    assert_eq!(parsed[0]["id"], json!(1));
    assert_eq!(parsed[1]["method"], "notifications/initialized");
    assert!(
        parsed[1].get("id").is_none(),
        "a notification carries NO id (:269 builds `{{jsonrpc, method}}` only), got: {}",
        bodies[1]
    );
    assert_eq!(
        parsed[1].get("params"),
        None,
        "a notification carries no params"
    );
    assert_eq!(parsed[2]["method"], "tools/list");
    assert_eq!(parsed[2]["id"], json!(2));
    assert_eq!(parsed[3]["method"], "tools/call");
    assert_eq!(parsed[3]["id"], json!(3));

    // ── the body SHAPES (the contract, not just the bytes) ──
    assert_eq!(parsed[0]["jsonrpc"], "2.0");
    assert_eq!(parsed[0]["params"]["protocolVersion"], PROTOCOL_VERSION);
    assert_eq!(parsed[0]["params"]["clientInfo"]["name"], "archimedes");
    assert_eq!(
        parsed[0]["params"]["clientInfo"]["version"],
        env!("CARGO_PKG_VERSION"),
        "the version on the wire is the CRATE's version, read the way production \
         reads it — never a hardcoded literal"
    );
    assert_eq!(
        parsed[2]["params"],
        json!({}),
        "tools/list sends EMPTY params"
    );
    assert_eq!(
        parsed[3]["params"],
        json!({ "name": "echo", "arguments": { "text": "bytes" } }),
        "tools/call params are `{{name, arguments}}` — the arguments are NOT \
         flattened into params (that shape is the contract)"
    );

    // ── the BYTES of the first body, pinned ──
    // Sorted-key order (the `BTreeMap` `Map` — `preserve_order` off), which
    // is why `id` leads. If this breaks, diff the two strings: a version
    // bump changes `clientInfo.version` and is the EXPECTED reason.
    let expected_first = format!(
        "{{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"initialize\",\"params\":{{\"capabilities\":{{}},\"clientInfo\":{{\"name\":\"archimedes\",\"version\":\"{}\"}},\"protocolVersion\":\"{}\"}}}}",
        env!("CARGO_PKG_VERSION"),
        PROTOCOL_VERSION
    );
    assert_eq!(
        bodies[0], expected_first,
        "the initialize body is pinned byte-for-byte (version-coupled — see the \
         test's doc comment)"
    );
}
