//! Shared route-table and request helpers for the production router tests.
//!
//! The router tests remain in the parent `tests.rs`; this small child module
//! keeps the complete route table out of that production-classified file.

use serde_json::json;

/// The complete production route table, including valid bodies. The middleware
/// must refuse every route before its handler or JSON extractor runs.
pub(super) fn remote_route_cases() -> Vec<(reqwest::Method, &'static str, Option<serde_json::Value>)>
{
    vec![
        (reqwest::Method::GET, "/remote/v1/spaces", None),
        (reqwest::Method::GET, "/remote/v1/sessions", None),
        (reqwest::Method::GET, "/remote/v1/sessions/recency", None),
        (
            reqwest::Method::GET,
            "/remote/v1/sessions/arch_123e4567-e89b-42d3-a456-426614174000/execution-directory",
            None,
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/sessions/arch_123e4567-e89b-42d3-a456-426614174000/execution-directory",
            Some(json!({
                "reference": {
                    "spaceSyncKey": "git:example.com/team/shared",
                    "relativePath": "nested"
                },
                "approvedOutsideSpace": false
            })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/sessions/arch_123e4567-e89b-42d3-a456-426614174001/git-summary",
            Some(json!({})),
        ),
        (
            reqwest::Method::GET,
            "/remote/v1/sessions/session-1/history",
            None,
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/sessions/start",
            Some(json!({ "cwd": "/tmp" })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/sessions/resume",
            Some(json!({ "sessionId": "session-1", "cwd": "/tmp" })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/sessions/prompt",
            Some(json!({ "sessionId": "session-1", "text": "hello" })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/sessions/cancel",
            Some(json!({ "sessionId": "session-1" })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/sessions/close",
            Some(json!({ "sessionId": "session-1" })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/sessions/archive",
            Some(json!({ "sessionId": "session-1", "archived": true })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/sessions/transfer",
            Some(json!({
                "sessionId": "session-1",
                "spaceSyncKey": null,
                "sourceCwd": "/tmp",
                "capabilities": {},
                "title": null,
                "archived": false,
                "contextUsage": null,
                "costUsd": null,
                "todosJson": null,
                "messages": [],
                "nativeMessages": []
            })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/sessions/compact",
            Some(json!({ "sessionId": "session-1" })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/sessions/config",
            Some(json!({ "sessionId": "session-1", "configId": "model", "value": "m" })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/tasks/dispatch",
            Some(json!({
                "taskId": "tsk_1",
                "spaceSyncKey": "git:example.com/team/shared",
                "stageSlug": "research",
                "prompt": "hello"
            })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/permissions/request-1",
            Some(json!({ "sessionId": "session-1", "decision": "allow" })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/interactive/request-1",
            Some(json!({ "sessionId": "session-1", "result": { "confirmed": true } })),
        ),
        (reqwest::Method::GET, "/remote/v1/events", None),
    ]
}

/// Send one route case with an optional JSON body.
pub(super) async fn send_route_case(
    client: &reqwest::Client,
    base: &str,
    method: reqwest::Method,
    path: &str,
    body: Option<serde_json::Value>,
) -> reqwest::Response {
    let mut request = client.request(method, format!("{base}{path}"));
    if let Some(body) = body {
        request = request.json(&body);
    }
    request.send().await.expect("request sent")
}
