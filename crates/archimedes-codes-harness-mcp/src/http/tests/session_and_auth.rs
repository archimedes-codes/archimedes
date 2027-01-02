// Session-ID propagation and auth-header construction, driven through the
// owned `HttpTransport` seam with a SCRIPTED in-memory transport — no
// socket is ever dialed. The assertions read the captured `HttpRequest`s
// directly (headers and bodies), which is stronger than the old
// raw-socket recording: the owned request shape pins the header NAMES and
// VALUES exactly, not a lowercased substring of a raw header block.
//
// RENAMES (old → new), recorded for the coverage mapping:
// - `http_oauth_token_carries_the_bearer_prefix_on_the_wire`
//   → `http_oauth_token_carries_the_bearer_prefix`
//   (the test no longer touches a wire; "on_the_wire" would be misleading)
//
// The handshake is TWO requests — `initialize` and
// `notifications/initialized` — and every scripted sequence below scripts
// the notification response explicitly (an empty `202`, per the MCP
// Streamable HTTP spec). The production notification path stays
// best-effort (its response is discarded); the script simply accounts for
// it so the queue never runs dry.
//
// The tests live in `http::tests`, a child module of `http`, so they can
// call the private `HttpClient::connect_with_transport_and_identity`
// (which takes a `TokenProvider`) — no production change is needed.

use std::sync::Arc;

use serde_json::json;

use super::scripted::ScriptedTransport;
use super::support::{
    cancel, initialize_response, notification_response, request_header, scripted_def,
    tools_list_response, unauthorized_response,
};
use crate::http::HttpClient;
use crate::http_transport::{HttpBody, HttpResponse};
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
    get_token: crate::http::TokenProvider,
    transport: Arc<ScriptedTransport>,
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

/// The session id learned from the `initialize` response is RESENT on
/// every subsequent request — including the notification and `tools/list`.
/// Asserted on the captured owned requests' headers directly.
#[tokio::test]
async fn http_session_id_is_resent() {
    // The initialize response carries `Mcp-Session-Id: sess-123`; every
    // later request must resend it.
    let initialize_with_session = HttpResponse {
        status: 200,
        headers: vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Mcp-Session-Id".to_string(), "sess-123".to_string()),
        ],
        body: HttpBody::immediate(
            serde_json::to_vec(&json!({
                "jsonrpc": "2.0", "id": 1,
                "result": super::support::initialize_result()
            }))
            .expect("the body serializes"),
        ),
    };
    let transport = Arc::new(ScriptedTransport::new(vec![
        initialize_with_session,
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
    assert_eq!(requests.len(), 3, "initialize + notification + tools/list");
    // The FIRST request (initialize) cannot carry a session id it has not
    // learned yet.
    assert!(
        request_header(&requests[0], "Mcp-Session-Id").is_none(),
        "the initialize request carries no session id yet"
    );
    // The notification AND tools/list MUST resend the learned id.
    for (i, req) in requests.iter().enumerate().skip(1) {
        assert_eq!(
            request_header(req, "Mcp-Session-Id"),
            Some("sess-123"),
            "request {i} resends the session id learned from the initialize response"
        );
    }
    drop(client);
}

/// A 401 on an OAuth server maps to the special `needs-auth` error — NOT a
/// generic HTTP error. Driven entirely in memory: the scripted transport
/// returns a single 401 for the `initialize` handshake.
#[tokio::test]
async fn http_401_on_an_oauth_server_is_needs_auth() {
    let transport = Arc::new(ScriptedTransport::new(vec![unauthorized_response()]));
    let r = HttpClient::connect_with_transport(&oauth_def(), &cancel(), transport).await;
    match r {
        Err(e) => assert_eq!(e, "needs-auth", "a 401 on an OAuth server is `needs-auth`"),
        Ok(_) => panic!("a 401 on an OAuth server should be an error, not Ok"),
    }
}

/// The `Bearer` prefix for an **OAuth** server's token provider. The
/// provider hands over a BARE token (what `manager::usable_token_provider`
/// closes over); the transport must attach `Authorization: Bearer <token>`
/// on EVERY request — `send_request` AND `send_notification` each build
/// this header independently, so a fix applied to only one of them leaves
/// the other sending a bare token.
///
/// RENAMED from `http_oauth_token_carries_the_bearer_prefix_on_the_wire`:
/// the assertions now read the captured owned requests' headers directly
/// (in memory), so "on_the_wire" would be misleading. The pin is the same:
/// the `Bearer ` prefix plus the token on every request, and never a
/// doubled `Bearer Bearer <t>`.
#[tokio::test]
async fn http_oauth_token_carries_the_bearer_prefix() {
    // The provider hands over a BARE token — exactly what
    // `manager::usable_token_provider` closes over (a raw JWT).
    // The prefix is the transport's job.
    let get_token: crate::http::TokenProvider = Box::new(|| Some("oauth-access-token".to_string()));
    let transport = Arc::new(ScriptedTransport::new(vec![
        initialize_response(1),
        notification_response(),
        tools_list_response(2),
    ]));
    let client = connect_oauth(&oauth_def(), get_token, transport.clone())
        .await
        .expect("the handshake completes");
    let _ = client
        .list_tools(&cancel())
        .await
        .expect("tools/list answers");

    let requests = transport.requests();
    assert_eq!(
        requests.len(),
        3,
        "the handshake + the notification + tools/list were recorded"
    );
    // THE PREFIX on EVERY request — `send_request` AND `send_notification`
    // each build this header independently. Asserted on the captured
    // owned headers directly (case-insensitive name, exact value).
    for (i, req) in requests.iter().enumerate() {
        let auth = request_header(req, "Authorization")
            .unwrap_or_else(|| panic!("request {i} must carry an `Authorization` header"));
        assert_eq!(
            auth, "Bearer oauth-access-token",
            "request {i} carries `Authorization: Bearer <token>` — a bare token is \
             rejected by a spec-strict server (`401 no bearer token`). Got: {auth:?}"
        );
        assert!(
            !auth.contains("Bearer Bearer"),
            "request {i} doubles the prefix, which is rejected just as hard. Got: {auth:?}"
        );
    }
    drop(client);
}
