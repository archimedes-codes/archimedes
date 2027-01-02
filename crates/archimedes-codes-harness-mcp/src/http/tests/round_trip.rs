use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;

use super::support::{cancel, http_def, http_server, json_handler, sse_handler, TestHandler};
use crate::http::HttpClient;
use crate::types::AuthSpec;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_json_response_round_trip() {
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
    let tools = client
        .list_tools(&cancel())
        .await
        .expect("tools/list answers");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "echo");
    let r = client
        .call_tool("echo", &json!({ "text": "hi" }), &cancel())
        .await
        .expect("the call answers");
    assert_eq!(r.text, "hi");
    assert!(!r.is_error);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_sse_response_round_trip() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    let handler: Arc<Mutex<TestHandler>> = Arc::new(Mutex::new(sse_handler(false)));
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
    let r = client
        .call_tool("echo", &json!({ "text": "sse" }), &cancel())
        .await
        .expect("the SSE call answers");
    assert_eq!(r.text, "sse");
    server.abort();
}
