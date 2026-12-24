use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use crate::agent::acp::protocol::AcpMcpServer;
use crate::storage::Db;
use crate::types::SessionInfo;

use super::{AcpMcpBridge, RegisteredAcpSession, ARCHIMEDES_MCP_SERVER_NAME};

fn open_test_db() -> (TempDir, Arc<Db>, PathBuf) {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let space = dir.path().join("space");
    std::fs::create_dir_all(&space).unwrap();
    (dir, db, space)
}

async fn post_mcp(url: &str, token: Option<&str>, body: &Value) -> (u16, String) {
    let client = reqwest::Client::new();
    let mut req = client.post(url).json(body);
    if let Some(tok) = token {
        req = req.bearer_auth(tok);
    }
    let resp = req.send().await.unwrap();
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    (status, text)
}

#[tokio::test]
async fn bridge_serves_host_tools_and_enforces_auth_and_session_lifecycle() {
    let (_dir, db, space) = open_test_db();
    let session_id = "acp-sess-1";
    db.record_session(&SessionInfo {
        session_id: session_id.to_string(),
        cwd: space.clone(),
        capabilities: json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .unwrap();

    let bridge = AcpMcpBridge::start().await.unwrap();
    assert!(bridge.port() > 0);

    let (token, server_desc) = bridge.register(RegisteredAcpSession {
        session_id: session_id.to_string(),
        cwd: space.clone(),
        db: Arc::clone(&db),
        enabled_tools: Vec::new(),
    });

    let AcpMcpServer::Http { name, url, headers } = server_desc;
    assert_eq!(name, ARCHIMEDES_MCP_SERVER_NAME);
    assert_eq!(headers.len(), 1);
    assert_eq!(headers[0].name, "Authorization");
    assert_eq!(headers[0].value, format!("Bearer {token}"));

    // 1. Missing or wrong token → 401.
    let (status, _) = post_mcp(&url, None, &json!({"jsonrpc":"2.0","id":1,"method":"ping"})).await;
    assert_eq!(status, 401);
    let (status, _) = post_mcp(
        &url,
        Some("wrong-token"),
        &json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
    )
    .await;
    assert_eq!(status, 401);

    // 2. initialize + notifications/initialized + unknown method (-32601).
    let (status, text) = post_mcp(
        &url,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-11-25" }
        }),
    )
    .await;
    assert_eq!(status, 200);
    let init: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(init["result"]["serverInfo"]["name"], "archimedes");

    let (status, _) = post_mcp(
        &url,
        Some(&token),
        &json!({"jsonrpc":"2.0","method":"notifications/initialized","params":{}}),
    )
    .await;
    assert_eq!(status, 202);

    let (status, text) = post_mcp(
        &url,
        Some(&token),
        &json!({"jsonrpc":"2.0","id":2,"method":"server/discover","params":{}}),
    )
    .await;
    assert_eq!(status, 200);
    let discover: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(discover["error"]["code"], -32601);

    // 3. tools/list excludes `remember` and makes `space_path` optional.
    let (status, text) = post_mcp(
        &url,
        Some(&token),
        &json!({"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}),
    )
    .await;
    assert_eq!(status, 200);
    let list: Value = serde_json::from_str(&text).unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for expected in [
        "list_board",
        "get_task",
        "create_task",
        "edit_task",
        "move_task",
        "tag_task",
        "get_artifact",
        "write_artifact",
        "mark_done",
        "specstream_search",
    ] {
        assert!(names.contains(&expected), "missing {expected} in {names:?}");
    }
    assert!(!names.contains(&"remember"));

    let create_schema =
        tools.iter().find(|t| t["name"] == "create_task").unwrap()["inputSchema"].clone();
    let req_fields: Vec<&str> = create_schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(req_fields.contains(&"title"));
    assert!(!req_fields.contains(&"space_path"));

    // 4. Full CRUD + artifact + tag + mark_done flow without passing `space_path`.
    let (status, text) = post_mcp(
        &url,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "create_task",
                "arguments": { "title": "Wire ACP MCP tools", "body": "Initial body" }
            }
        }),
    )
    .await;
    assert_eq!(status, 200);
    let created: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(created["result"]["isError"], false);
    assert!(created["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Wire ACP MCP tools"));

    let tasks = db.list_tasks(&space.to_string_lossy()).unwrap();
    assert_eq!(tasks.len(), 1);
    let task_id = tasks[0].id.clone();

    let (_, text) = post_mcp(
        &url,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "list_board", "arguments": {} }
        }),
    )
    .await;
    let listed: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(listed["result"]["isError"], false);
    assert!(listed["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains(&task_id));

    let (_, text) = post_mcp(
        &url,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "edit_task",
                "arguments": { "task_id": task_id, "title": "Updated title" }
            }
        }),
    )
    .await;
    let edited: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(edited["result"]["isError"], false);
    assert_eq!(
        db.get_task(&tasks[0].id).unwrap().unwrap().title,
        "Updated title"
    );

    let (_, text) = post_mcp(
        &url,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "tag_task",
                "arguments": { "task_id": tasks[0].id, "tags": "acp,mcp" }
            }
        }),
    )
    .await;
    let tagged: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(tagged["result"]["isError"], false);

    let (_, text) = post_mcp(
        &url,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "write_artifact",
                "arguments": { "task_id": tasks[0].id, "key": "plan", "markdown": "# Plan\nHello" }
            }
        }),
    )
    .await;
    let wrote_art: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(wrote_art["result"]["isError"], false);

    let (_, text) = post_mcp(
        &url,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "get_artifact",
                "arguments": { "task_id": tasks[0].id, "key": "plan" }
            }
        }),
    )
    .await;
    let got_art: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(got_art["result"]["isError"], false);
    assert_eq!(got_art["result"]["content"][0]["text"], "# Plan\nHello");

    let (_, text) = post_mcp(
        &url,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "mark_done", "arguments": {} }
        }),
    )
    .await;
    let done_res: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(done_res["result"]["isError"], false);
    let done_text = done_res["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        done_text.to_ascii_lowercase().contains("marked"),
        "unexpected mark_done response: {done_text}"
    );

    // 5. Calling `remember` directly is refused.
    let (_, text) = post_mcp(
        &url,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": { "name": "remember", "arguments": { "fact": "nope" } }
        }),
    )
    .await;
    let refused: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(refused["error"]["code"], -32602);

    // 6. GET → 405, DELETE → 200.
    let client = reqwest::Client::new();
    let get_resp = client.get(&url).bearer_auth(&token).send().await.unwrap();
    assert_eq!(get_resp.status().as_u16(), 405);
    let del_resp = client
        .delete(&url)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status().as_u16(), 200);

    // 7. Unregistering revokes access.
    bridge.unregister(&token);
    let (status, _) = post_mcp(
        &url,
        Some(&token),
        &json!({"jsonrpc":"2.0","id":12,"method":"ping"}),
    )
    .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn bridge_respects_enabled_tools_allowlist() {
    let (_dir, db, space) = open_test_db();
    let bridge = AcpMcpBridge::start().await.unwrap();
    let (token, AcpMcpServer::Http { url, .. }) = bridge.register(RegisteredAcpSession {
        session_id: "acp-sess-filtered".to_string(),
        cwd: space,
        db,
        enabled_tools: vec!["list_board".to_string(), "get_task".to_string()],
    });

    let (_, text) = post_mcp(
        &url,
        Some(&token),
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}),
    )
    .await;
    let list: Value = serde_json::from_str(&text).unwrap();
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(names, vec!["list_board", "get_task"]);

    let (_, text) = post_mcp(
        &url,
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "create_task", "arguments": { "title": "blocked" } }
        }),
    )
    .await;
    let resp: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(resp["error"]["code"], -32602);
}

async fn read_one_http_response<R: AsyncBufReadExt + AsyncReadExt + Unpin>(
    reader: &mut R,
) -> (String, String) {
    let mut status_line = String::new();
    reader.read_line(&mut status_line).await.unwrap();
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap();
            }
        }
    }
    let mut body = vec![0u8; content_length];
    reader.read_exact(&mut body).await.unwrap();
    (status_line, String::from_utf8(body).unwrap())
}

#[tokio::test]
async fn bridge_handles_keep_alive_chunked_and_expect_continue() {
    let (_dir, db, space) = open_test_db();
    let bridge = AcpMcpBridge::start().await.unwrap();
    let (token, _) = bridge.register(RegisteredAcpSession {
        session_id: "acp-sess-raw".to_string(),
        cwd: space,
        db,
        enabled_tools: Vec::new(),
    });

    let stream = TcpStream::connect(("127.0.0.1", bridge.port()))
        .await
        .unwrap();
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    // First request on the socket: chunked body + Expect: 100-continue, keep-alive.
    let body1 = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let req1_head = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nTransfer-Encoding: chunked\r\nExpect: 100-continue\r\n\r\n"
    );
    write_half.write_all(req1_head.as_bytes()).await.unwrap();

    let mut cont_line = String::new();
    reader.read_line(&mut cont_line).await.unwrap();
    assert!(
        cont_line.starts_with("HTTP/1.1 100 Continue"),
        "expected 100 Continue, got {cont_line:?}"
    );
    let mut blank = String::new();
    reader.read_line(&mut blank).await.unwrap();
    assert_eq!(blank, "\r\n");

    let chunked = format!("{:x}\r\n{body1}\r\n0\r\n\r\n", body1.len());
    write_half.write_all(chunked.as_bytes()).await.unwrap();

    let (status1, resp_body1) = read_one_http_response(&mut reader).await;
    assert!(status1.starts_with("HTTP/1.1 200 OK"), "{status1:?}");
    assert!(resp_body1.contains(r#""id":1"#), "{resp_body1:?}");

    // Second request on the SAME keep-alive socket, closing after.
    let body2 = r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#;
    let req2 = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body2}",
        body2.len()
    );
    write_half.write_all(req2.as_bytes()).await.unwrap();

    let (status2, resp_body2) = read_one_http_response(&mut reader).await;
    assert!(status2.starts_with("HTTP/1.1 200 OK"), "{status2:?}");
    assert!(resp_body2.contains(r#""id":2"#), "{resp_body2:?}");
}
