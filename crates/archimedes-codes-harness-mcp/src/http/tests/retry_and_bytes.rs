// Protocol tests driven through the owned `HttpTransport` seam with a
// SCRIPTED in-memory transport — no socket is ever dialed — plus the one
// test that MUST stay on a real wire: `http_exact_request_bytes_on_the_wire`.
//
// RENAMES (old → new), recorded for the coverage mapping:
// - `http_bearer_prefix_on_the_wire_for_a_static_header_spec`
//   → `http_bearer_prefix_for_a_static_header_spec`
//   (the test no longer touches a wire; "on_the_wire" would be misleading)
//
// RETAINED ON THE REAL WIRE (not converted):
// - `http_exact_request_bytes_on_the_wire` — an in-memory request record
//   cannot prove reqwest/hyper wire framing (request line, header order,
//   Content-Length); this test pins exactly that, so it stays on a real
//   loopback listener.
//
// The handshake is TWO requests — `initialize` and
// `notifications/initialized` — and every scripted sequence scripts the
// notification response explicitly (an empty `202`, per the MCP
// Streamable HTTP spec). The production notification path stays
// best-effort (its response is discarded); the script simply accounts for
// it so the queue never runs dry.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::scripted::{echoing_factory, MethodAwareTransport, ResponseFactory, ScriptedTransport};
use super::support::{
    cancel, canned_result, http_def, http_response, http_server, initialize_response,
    initialize_result, notification_response, request_header, request_json, request_method,
    scripted_def, tools_list_response, tools_list_result, unauthorized_response, TestHandler,
};
use crate::http::{HttpClient, TokenProvider};
use crate::http_transport::HttpRequest;
use crate::types::AuthSpec;

fn oauth_def() -> crate::types::HttpDef {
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
    def
}

/// Connect through the scripted transport WITH a token provider (the OAuth
/// path). This is the private `connect_with_transport_and_identity`,
/// reachable because `http::tests` is a child module of `http`.
async fn connect_oauth(
    def: &crate::types::HttpDef,
    get_token: TokenProvider,
    transport: Arc<MethodAwareTransport>,
) -> Result<HttpClient, String> {
    let identity = crate::identity::default_client_identity();
    HttpClient::connect_with_transport_and_identity(
        def,
        &cancel(),
        Some(get_token),
        &identity,
        transport,
    )
    .await
}

/// A 401 on a MID-SESSION request refreshes and replays instead of ending
/// in `needs-auth`.
///
/// THE DISCRIMINATOR IS THE METHOD + ATTEMPT COUNT, NOT A REQUEST INDEX.
/// The scripted transport keys on `method == "tools/list"`: the FIRST
/// `tools/list` gets a 401, the SECOND (the replay) gets success. The
/// last factory for a method repeats, so the replay is answered. This is
/// what makes the pin able to fail: keying on a raw request index would
/// let a draft pass vacuously (the notification's response is discarded
/// by `connect`, so its 401 would be swallowed).
///
/// The replay allocates a FRESH JSON-RPC id (the id counter advances), so
/// the assertions check that the replay's id DIFFERS from the first
/// attempt's id and that the rotated token is carried — NOT that the
/// bodies are byte-identical.
#[tokio::test]
async fn http_a_mid_session_401_refreshes_and_replays_the_request() {
    // The tools/list script: first attempt → 401, replay → success. The
    // success factory echoes the replay's OWN id (a fresh one).
    let tools_list_script = vec![
        // First `tools/list` → 401 Unauthorized.
        Box::new(|_req: &HttpRequest| unauthorized_response()) as ResponseFactory,
        // The replay → success, echoing the request's own (fresh) id.
        echoing_factory(tools_list_result()),
    ];
    let transport = Arc::new(MethodAwareTransport::new(vec![
        ("initialize", vec![echoing_factory(initialize_result())]),
        (
            "notifications/initialized",
            vec![Box::new(|_req| notification_response())],
        ),
        ("tools/list", tools_list_script),
    ]));

    // The token provider hands over the EXPIRED token; the refresher
    // returns the ROTATED one. The replay must carry the rotated token.
    let get_token: TokenProvider = Box::new(|| Some("a-token".to_string()));
    let grants = Arc::new(Mutex::new(0u32));
    let g = grants.clone();

    let mut client = connect_oauth(&oauth_def(), get_token, transport.clone())
        .await
        .expect("the handshake succeeds — only `tools/list` is rejected");
    client.with_token_refresher(Box::new(move || {
        let g = g.clone();
        Box::pin(async move {
            *g.lock().unwrap() += 1;
            Some("rotated-token".to_string())
        })
    }));

    let outcome = client.list_tools(&cancel()).await;

    // (1) THE REPLAY: the server (the scripted transport's recorder) saw
    // `tools/list` TWICE — the first attempt and the replay.
    let requests = transport.requests();
    let tools_list_requests: Vec<&HttpRequest> = requests
        .iter()
        .filter(|r| request_method(r) == "tools/list")
        .collect();
    assert_eq!(
        tools_list_requests.len(),
        2,
        "the rejected `tools/list` must be REPLAYED once after the refresh, so the \
         transport saw it twice. It saw {} time(s) — 1 means the 401 ended the call \
         instead of being retried. Outcome: {outcome:?}",
        tools_list_requests.len()
    );
    // (2) AND the call SUCCEEDS rather than surfacing `needs-auth`.
    assert!(
        outcome.is_ok(),
        "a mid-session 401 that is refreshable must not surface `needs-auth`. Got: {outcome:?}"
    );
    let tools = outcome.expect("the retry succeeded");
    assert_eq!(tools.len(), 1, "the replayed call returns the tool set");
    // (3) THE GRANT RAN exactly once for the one replay.
    assert_eq!(
        *grants.lock().unwrap(),
        1,
        "the refresher must run exactly once for one replay"
    );
    // (4) THE REPLAY CARRIED THE ROTATED TOKEN — proving this is a refresh
    // and not the same expired credential sent twice.
    let replay = tools_list_requests[1];
    assert_eq!(
        request_header(replay, "Authorization"),
        Some("Bearer rotated-token"),
        "the replay must carry the REFRESHED token, not the expired one — a resend of the \
         same token is rejected identically and would make this retry cosmetic"
    );
    // (5) THE FIRST ATTEMPT CARRIED THE EXPIRED TOKEN.
    assert_eq!(
        request_header(tools_list_requests[0], "Authorization"),
        Some("Bearer a-token"),
        "the first `tools/list` attempt carries the original (expired) token"
    );
    // (6) THE REPLAY HAS A FRESH JSON-RPC ID — the id counter advances; the
    // bodies are NOT byte-identical.
    let first_id = request_json(tools_list_requests[0])["id"].as_u64();
    let replay_id = request_json(replay)["id"].as_u64();
    assert!(
        first_id.is_some() && replay_id.is_some() && first_id != replay_id,
        "the replay allocates a FRESH JSON-RPC id (first={first_id:?}, replay={replay_id:?}); \
         the bodies are not byte-identical"
    );
    drop(client);
}

/// The `Bearer` prefix for a static-header auth spec. Every other test here
/// runs `AuthSpec::None` or `AuthSpec::OAuth`, so nothing pinned that the
/// `format!("Bearer {t}")` built at connect time actually lands as an
/// `Authorization` request header on `send_request` and
/// `send_notification`.
///
/// RENAMED from `http_bearer_prefix_on_the_wire_for_a_static_header_spec`:
/// the assertions now read the captured owned requests' headers directly
/// (in memory), so "on_the_wire" would be misleading. The pin is the same:
/// every request of the connection carries `Bearer <token>`, and an
/// `AuthSpec::None` connection sends NO `Authorization` header at all.
#[tokio::test]
async fn http_bearer_prefix_for_a_static_header_spec() {
    // A literal token (NOT the `env_var` branch — that is a connect-time
    // resolution decision, not a header value, and is out of scope here).
    let mut def = scripted_def();
    def.auth = AuthSpec::Bearer {
        token: Some("s3cr3t-token".to_string()),
        env_var: None,
    };
    let transport = Arc::new(ScriptedTransport::new(vec![
        initialize_response(1),
        notification_response(),
        tools_list_response(2),
        {
            // tools/call → a canned text result echoing the arguments.
            super::support::json_response(
                200,
                json!({
                    "jsonrpc": "2.0", "id": 3,
                    "result": { "content": [{ "type": "text", "text": "auth" }] }
                }),
            )
        },
    ]));
    let client = HttpClient::connect_with_transport(&def, &cancel(), transport.clone())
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

    let requests = transport.requests();
    // 3 id-bearing requests + the `notifications/initialized` notification
    // = 4 requests total; the pin below covers ALL of them.
    assert_eq!(
        requests.len(),
        4,
        "the handshake + the notification + tools/list + tools/call were recorded"
    );
    // EVERY request carries the `Bearer` prefix (the header is fixed at
    // connect time and re-attached per request — in `send_request_inner`
    // and the notification's identical path).
    for (i, req) in requests.iter().enumerate() {
        assert_eq!(
            request_header(req, "Authorization"),
            Some("Bearer s3cr3t-token"),
            "request {i} carries `Authorization: Bearer <token>`"
        );
    }
    drop(client);

    // ── the negative control: `AuthSpec::None` sends NO `Authorization` ──
    let transport = Arc::new(ScriptedTransport::new(vec![
        initialize_response(1),
        notification_response(),
        tools_list_response(2),
    ]));
    let client = HttpClient::connect_with_transport(&scripted_def(), &cancel(), transport.clone())
        .await
        .expect("the handshake completes");
    let _ = client
        .list_tools(&cancel())
        .await
        .expect("tools/list answers");
    let requests = transport.requests();
    assert!(
        requests.len() >= 2,
        "the unauthenticated connection recorded its requests"
    );
    for (i, req) in requests.iter().enumerate() {
        assert!(
            request_header(req, "Authorization").is_none(),
            "an `AuthSpec::None` connection sends NO `Authorization` header at all, but \
             request {i} carries one"
        );
    }
    drop(client);
}

/// The exact BYTES of the requests this client puts on the wire — the
/// request line, the headers this crate sets, the JSON-RPC body, and the
/// id sequence. RETAINED ON THE REAL WIRE: an in-memory request record
/// cannot prove reqwest/hyper wire framing (the request line, header
/// order, `Content-Length`), so this test keeps its raw loopback listener.
/// The other tests assert on BEHAVIOUR (a round-trip, a resend, a 401,
/// header values); nothing else pinned the bytes themselves.
///
/// **What "byte-exact" claims, and what it does NOT** (the honest scope):
/// - **Claimed:** the compact JSON body, byte for byte; and NAMED header
///   substrings (`POST /mcp HTTP/1.1`, `content-type:`, `accept:`,
///   `x-custom:`) matched as substrings of the recorded request.
/// - **NOT claimed:** the `Host:` header, reqwest's `Content-Length:`, and
///   the ORDER of headers on the wire — those are reqwest/hyper's output,
///   not this crate's, and may move with a reqwest bump.
/// - **The body IS deterministic in this tree,** because `serde_json`
///   has `preserve_order` OFF, so `Map` is a `BTreeMap` and a given `Value`
///   serializes in SORTED key order — byte-identical run to run.
/// - **The pin is version-coupled:** the first body embeds
///   `env!("CARGO_PKG_VERSION")`, so a version bump breaks this test
///   LOUDLY and on purpose.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_exact_request_bytes_on_the_wire() {
    // Bodies are NOT what `recorded` holds (it stores the request line +
    // headers), so the bodies ride out through the handler closure on their
    // own recorder.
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
    // this test's whole point includes the static-header loop.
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
            "request {i} declares the JSON content type, got: {h}"
        );
        assert!(
            low.contains("accept: application/json, text/event-stream"),
            "request {i} advertises both response shapes, got: {h}"
        );
        assert!(
            low.contains("x-custom: v1"),
            "request {i} carries the def's static header — the static-header loop runs on \
             EVERY request, got: {h}"
        );
    }
    // ── the session id is LEARNED, so the first request cannot carry it ──
    assert!(
        !headers[0].to_lowercase().contains("mcp-session-id:"),
        "the first request cannot resend a session id it has not learned yet, got: {}",
        headers[0]
    );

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
        "a notification carries NO id, got: {}",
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
    assert_eq!(
        parsed[0]["params"]["protocolVersion"],
        crate::http::PROTOCOL_VERSION
    );
    assert_eq!(parsed[0]["params"]["clientInfo"]["name"], "archimedes");
    assert_eq!(
        parsed[0]["params"]["clientInfo"]["version"],
        env!("CARGO_PKG_VERSION"),
        "the version on the wire is the CRATE's version, read the way production reads it"
    );
    assert_eq!(
        parsed[2]["params"],
        json!({}),
        "tools/list sends EMPTY params"
    );
    assert_eq!(
        parsed[3]["params"],
        json!({ "name": "echo", "arguments": { "text": "bytes" } }),
        "tools/call params are `{{name, arguments}}` — the arguments are NOT flattened"
    );

    // ── the BYTES of the first body, pinned ──
    // Sorted-key order (the `BTreeMap` `Map` — `preserve_order` off), which
    // is why `id` leads. A version bump changes `clientInfo.version` and is
    // the EXPECTED reason if this breaks.
    let expected_first = format!(
        "{{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"initialize\",\"params\":{{\"capabilities\":{{}},\"clientInfo\":{{\"name\":\"archimedes\",\"version\":\"{}\"}},\"protocolVersion\":\"{}\"}}}}",
        env!("CARGO_PKG_VERSION"),
        crate::http::PROTOCOL_VERSION
    );
    assert_eq!(
        bodies[0], expected_first,
        "the initialize body is pinned byte-for-byte (version-coupled)"
    );
}
