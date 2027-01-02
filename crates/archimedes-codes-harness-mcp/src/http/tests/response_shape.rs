// `response_to_result` shape branches — the pure unit-level pins stay
// exactly where they were (they never touched a socket), and the two
// server-facing variants (a JSON-RPC `error` arriving over the JSON
// transport and over the SSE transport) now run through the SCRIPTED
// in-memory transport instead of a raw loopback listener.
//
// The scripted variants assert the SAME pinned error string
// (`"no such tool (code -32601)"`) — the conversion changes the transport,
// not the assertion. The handshake's notification is scripted explicitly
// (an empty `202`) in every sequence.

use std::sync::Arc;

use serde_json::{json, Value};

use super::scripted::{echoing_factory, MethodAwareTransport, ResponseFactory};
use super::support::{
    cancel, initialize_result, jsonrpc_error_response, notification_response, scripted_def,
};
use crate::http::HttpClient;

/// Every decision `response_to_result` can make, pinned at the unit level
/// (an in-module test calls the private fn directly — no listener), then
/// the two server-facing variants pinned THROUGH THE SCRIPTED TRANSPORT
/// (the JSON response shape and the SSE response shape), so the shape
/// logic is pinned at both levels without any socket.
#[tokio::test]
async fn http_response_to_result_shape_branches() {
    // ── the unit-level branches (the function) ──
    // A top-level NON-object (`as_object` fails) — the `else` branch.
    for not_object in [
        json!([1, 2]),
        json!("a string"),
        json!(7),
        json!(null),
        json!(true),
    ] {
        assert_eq!(
            HttpClient::response_to_result(&not_object),
            Err("the response is not a JSON object".to_string()),
            "a top-level non-object is the `the response is not a JSON object` error"
        );
    }
    // An `error` object with code + message — the exact `format!` shape,
    // byte-exact including the space.
    assert_eq!(
        HttpClient::response_to_result(&json!({
            "jsonrpc": "2.0", "id": 1,
            "error": { "code": -32601, "message": "no such tool" }
        })),
        Err("no such tool (code -32601)".to_string()),
        "an error object formats as `<message> (code <n>)`"
    );
    // An `error` object MISSING `message` — the `unwrap_or_default()`
    // branch: the message is `""`, so the string LEADS with the space the
    // `format!` puts between them.
    assert_eq!(
        HttpClient::response_to_result(&json!({
            "jsonrpc": "2.0", "id": 1, "error": { "code": 1 }
        })),
        Err(" (code 1)".to_string()),
        "an error without a message is the empty-message shape ` (code <n>)`"
    );
    // An `error` object MISSING `code` — the `unwrap_or(-1)` branch.
    assert_eq!(
        HttpClient::response_to_result(&json!({
            "jsonrpc": "2.0", "id": 1, "error": { "message": "b" }
        })),
        Err("b (code -1)".to_string()),
        "an error without a code reports `code -1`"
    );
    // THE FLOAT-`code` QUIRK — PINNED BY DECISION. A server sending a
    // NON-INTEGER code: `Value::as_i64` FAILS on a JSON float, so
    // `unwrap_or(-1)` kicks in and the code reports `-1` — EXACTLY as if
    // `code` were absent. If the shape logic is ever reworked to preserve
    // a float code, THIS PIN BREAKS LOUDLY, which is the point.
    assert_eq!(
        HttpClient::response_to_result(&json!({
            "jsonrpc": "2.0", "id": 1,
            "error": { "code": 1.5, "message": "b" }
        })),
        Err("b (code -1)".to_string()),
        "a float `code` is not an i64, so it collapses to `code -1` (the pinned quirk)"
    );
    // A `result` present → `Ok(cloned result)`.
    let result = json!({ "tools": [{ "name": "echo" }] });
    assert_eq!(
        HttpClient::response_to_result(&json!({
            "jsonrpc": "2.0", "id": 2, "result": result
        })),
        Ok(result.clone()),
        "a `result` is returned cloned"
    );
    // A `result` ABSENT (and no `error`) → the `unwrap_or(Value::Null)`
    // branch. NOTE: an `error` that is NOT an object (a string) falls
    // through to here — so it is `Ok(Null)`, NOT an error.
    assert_eq!(
        HttpClient::response_to_result(&json!({ "jsonrpc": "2.0", "id": 3 })),
        Ok(Value::Null),
        "a response with no `result` is `Ok(Value::Null)`"
    );
    assert_eq!(
        HttpClient::response_to_result(&json!({
            "jsonrpc": "2.0", "id": 3, "error": "a malformed string error"
        })),
        Ok(Value::Null),
        "a NON-object `error` is not an error at all — it falls through to `Ok(Null)`"
    );

    // ── the two server-facing variants, THROUGH THE SCRIPTED TRANSPORT ──
    // A server that answers the `initialize` handshake normally (so the
    // transport itself is proven good) and then answers `tools/list` with
    // a JSON-RPC `error` — the error must surface from `list_tools` in the
    // SAME shape the unit calls pinned. `sse` picks the response shape.
    for (transport_kind, sse) in [("JSON", false), ("SSE", true)] {
        let tools_list_factory: ResponseFactory = if sse {
            // An SSE `message` event carrying the JSON-RPC error.
            Box::new(|req: &crate::http_transport::HttpRequest| {
                let id = serde_json::from_slice::<Value>(&req.body)
                    .ok()
                    .and_then(|v| v.get("id").cloned())
                    .unwrap_or(Value::Null);
                let payload = json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": { "code": -32601, "message": "no such tool" }
                })
                .to_string();
                crate::http_transport::HttpResponse {
                    status: 200,
                    headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
                    body: crate::http_transport::HttpBody::immediate(
                        format!("event: message\r\ndata: {payload}\r\n\r\n").into_bytes(),
                    ),
                }
            })
        } else {
            Box::new(|req: &crate::http_transport::HttpRequest| {
                let id = serde_json::from_slice::<Value>(&req.body)
                    .ok()
                    .and_then(|v| v.get("id").cloned())
                    .unwrap_or(Value::Null);
                jsonrpc_error_response(id.as_u64().unwrap_or(0), -32601, "no such tool")
            })
        };
        let transport = Arc::new(MethodAwareTransport::new(vec![
            ("initialize", vec![echoing_factory(initialize_result())]),
            (
                "notifications/initialized",
                vec![Box::new(|_req| notification_response())],
            ),
            ("tools/list", vec![tools_list_factory]),
        ]));
        let client = HttpClient::connect_with_transport(&scripted_def(), &cancel(), transport)
            .await
            .expect("the handshake completes (the server answers `initialize` fine)");
        let r = client.list_tools(&cancel()).await;
        assert_eq!(
            r,
            Err("no such tool (code -32601)".to_string()),
            "a JSON-RPC `error` arriving over the {transport_kind} transport surfaces in the pinned shape"
        );
        drop(client);
    }
}
