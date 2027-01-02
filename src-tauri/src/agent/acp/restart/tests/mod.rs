use super::super::manager::tests::CaptureSink;
use super::*;
use crate::agent::acp::client::AcpResponder;
use crate::agent::acp::manager::PendingAcpPermission;

#[test]
fn fake_acp_child() {
    if std::env::var_os("ARCHIMEDES_FAKE_ACP").is_none() {
        return;
    }
    use std::io::{BufRead, Write};

    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut input = stdin.lock();
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line).expect("ACP stdin") == 0 {
            return;
        }
        let request: serde_json::Value =
            serde_json::from_str(line.trim()).expect("ACP JSON-RPC request");
        let id = request["id"].clone();
        let result = match request["method"].as_str().unwrap_or_default() {
            "initialize" => serde_json::json!({
                "protocolVersion": 1,
                "agentCapabilities": { "loadSession": true }
            }),
            "session/new" => serde_json::json!({
                "sessionId": "new-external",
                "configOptions": []
            }),
            "session/load" => serde_json::json!({
                "configOptions": []
            }),
            "session/set_config_option" => serde_json::json!({ "configOptions": [] }),
            "session/close" => return,
            method => panic!("unexpected ACP method: {method}"),
        };
        writeln!(
            stdout,
            "{}",
            serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result })
        )
        .expect("ACP response");
        stdout.flush().expect("ACP flush");
    }
}

#[tokio::test]
async fn close_waits_for_the_transition_guard() {
    let manager = AcpSessionManager::new();
    let guard = manager.transition_guard("session");
    let held = guard.lock().await;
    let manager = Arc::new(manager);
    let close_manager = Arc::clone(&manager);
    let close = tokio::spawn(async move { close_manager.close("session").await });
    tokio::task::yield_now().await;
    assert!(!close.is_finished());
    drop(held);
    assert!(!close.await.unwrap());
}

#[test]
fn permission_drain_is_instance_scoped_and_uses_close_event() {
    let manager = AcpSessionManager::new();
    let capture_sink = Arc::new(CaptureSink::default());
    let sink_dyn: Arc<dyn EventSink> = capture_sink.clone();
    let (outbound_tx, _outbound_rx) = tokio::sync::mpsc::unbounded_channel();
    let responder = AcpResponder::new_for_test(serde_json::json!(1), outbound_tx);
    manager.pending_permissions.lock().unwrap().insert(
        "request-old".to_string(),
        PendingAcpPermission {
            session_id: "session".to_string(),
            instance_id: 1,
            responder,
            sink: Arc::clone(&sink_dyn),
        },
    );
    manager.pending_permissions.lock().unwrap().insert(
        "request-new".to_string(),
        PendingAcpPermission {
            session_id: "session".to_string(),
            instance_id: 2,
            responder: AcpResponder::new_for_test(
                serde_json::json!(2),
                tokio::sync::mpsc::unbounded_channel().0,
            ),
            sink: Arc::clone(&sink_dyn),
        },
    );
    drain_permissions(&manager.pending_permissions, "session", 1);
    let events = capture_sink.0.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].0, "interactive-request-close");
    assert!(manager
        .pending_permissions
        .lock()
        .unwrap()
        .contains_key("request-new"));
}
