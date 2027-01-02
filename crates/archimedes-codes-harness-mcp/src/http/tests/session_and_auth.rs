use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::support::{cancel, http_def, http_response, http_server, json_handler, TestHandler};
use crate::http::{HttpClient, TokenProvider};
use crate::types::AuthSpec;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_session_id_is_resent() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    // A JSON handler that ALSO sets a `Mcp-Session-Id` response header.
    let handler: Arc<Mutex<TestHandler>> =
        Arc::new(Mutex::new(json_handler("\r\nMcp-Session-Id: sess-123")));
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
    // The recorded requests: the 2nd (tools/list) MUST carry the
    // `Mcp-Session-Id: sess-123` header (the 1st — initialize — set it).
    let headers = recorded.lock().unwrap().clone();
    assert!(headers.len() >= 2, "at least 2 requests were recorded");
    assert!(
        headers[1]
            .to_lowercase()
            .contains("mcp-session-id: sess-123"),
        "the 2nd request resends the session id, got:\n{}",
        headers[1]
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_401_on_an_oauth_server_is_needs_auth() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    // A server that answers with a 401 (an OAuth server — the special
    // `needs-auth` marker, NOT a generic HTTP error).
    let handler: Arc<Mutex<TestHandler>> = Arc::new(Mutex::new(Box::new(|_h, _body| {
        (
            http_response(
                "HTTP/1.1 401 Unauthorized",
                "Content-Type: application/json",
                "{}",
            ),
            false,
        )
    })));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let server = http_server(listener, handler, recorded.clone());
    let r = HttpClient::connect(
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
        None, // no token yet → unauthenticated → the 401.
    )
    .await;
    match r {
        Err(e) => assert_eq!(e, "needs-auth", "a 401 on an OAuth server is `needs-auth`"),
        Ok(_) => panic!("a 401 on an OAuth server should be an error, not Ok"),
    }
    server.abort();
}

/// The `Bearer` prefix ON THE WIRE for an **OAuth** server — the token
/// arrives through the `TokenProvider` closure rather than the static
/// `Authorization` header, and the two used to be built by different code
/// (`connect` wraps the static one in `format!("Bearer {t}")`; the closure's
/// value was attached VERBATIM in both `send_request` and
/// `send_notification`).
///
/// THE FAILURE THIS PINS IS REAL AND WAS OBSERVED LIVE. Against a
/// spec-strict MCP server, a raw JWT in `Authorization` is rejected with
/// `401 no bearer token` — measured three ways against one such server with
/// one valid token: `<token>` → 401, `Bearer <token>` → 200, `Bearer Bearer
/// <token>` → 401. So the OAuth flow COMPLETES (DCR, PKCE, callback, token
/// exchange all succeed and the token is stored) and every request AFTER it
/// still 401s → `needs-auth` → the user is asked to authenticate again,
/// forever. The stored credential was never the problem; the header was.
///
/// Why no existing test caught it: the static-header test above
/// (`http_bearer_prefix_on_the_wire_for_a_static_header_spec`) pins the
/// OTHER branch and its own docblock disclaims this one ("NOT the OAuth
/// path, which is `http_401_on_an_oauth_server_is_needs_auth`'s
/// territory") — but that test only drives `get_token: None`, so it asserts
/// the 401 MAPPING and never reads the `Authorization` header on the
/// success path. Nothing in the suite ever asserted what an OAuth token
/// looks like on the wire.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_oauth_token_carries_the_bearer_prefix_on_the_wire() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    let handler: Arc<Mutex<TestHandler>> = Arc::new(Mutex::new(json_handler("")));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let server = http_server(listener, handler, recorded.clone());
    // The provider hands over a BARE token — exactly what
    // `manager::usable_token_provider` closes over (`stored.token`, a raw
    // JWT from `mcp-auth.json`). The prefix is the transport's job.
    let get_token: TokenProvider = Box::new(|| Some("oauth-access-token".to_string()));
    let client = HttpClient::connect(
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
    .expect("the handshake completes");
    let _ = client
        .list_tools(&cancel())
        .await
        .expect("tools/list answers");
    let headers = recorded.lock().unwrap().clone();
    server.abort();
    assert!(
        headers.len() >= 3,
        "the handshake + the notification + tools/list were recorded, got {}",
        headers.len()
    );
    // THE PREFIX, on EVERY request — `send_request` AND `send_notification`
    // each build this header independently, so a fix applied to only one of
    // them leaves the other sending a bare token (the notification's
    // identical code path is why this loop is not just `headers[0]`).
    // Compared on the LOWERCASED line, as the static test does: the header
    // NAME's casing is reqwest's, and what is pinned is the `bearer ` prefix
    // plus the token.
    for (i, h) in headers.iter().enumerate() {
        let lower = h.to_lowercase();
        assert!(
            lower.contains("authorization: bearer oauth-access-token"),
            "request {i} must carry `Authorization: Bearer <token>` — a bare token is \
             rejected by a spec-strict server (`401 no bearer token`), which sends the \
             user back through the whole auth flow. Got:\n{h}"
        );
        // And NOT doubled: `Bearer Bearer <t>` is as rejected as the bare
        // form, so a fix that wrapped BOTH the static and the provider
        // branch would fail here rather than quietly.
        assert!(
            !lower.contains("authorization: bearer bearer"),
            "request {i} doubles the prefix, which is rejected just as hard. Got:\n{h}"
        );
    }
}
