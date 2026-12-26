use super::*;
use std::collections::HashMap;

use crate::agent::acp::client::AcpResponder;
use crate::agent::acp::manager::PendingAcpPermission;
use crate::types::SessionInfo;

fn fixture_spec() -> AcpSpawnSpec {
    AcpSpawnSpec {
        harness_id: "test".to_string(),
        command: std::env::current_exe()
            .expect("test binary")
            .display()
            .to_string(),
        args: vec![
            "--exact".to_string(),
            "agent::acp::restart::tests::fake_acp_child".to_string(),
            "--nocapture".to_string(),
        ],
        env: HashMap::from([("ARCHIMEDES_FAKE_ACP".to_string(), "1".to_string())]),
        auto_approve: false,
    }
}

fn record_session(db: &Db, id: &str, cwd: &Path) {
    db.record_session(&SessionInfo {
        session_id: id.to_string(),
        cwd: cwd.to_path_buf(),
        capabilities: serde_json::json!({ "model": "test/model", "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("session row");
}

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

#[derive(Default)]
struct CaptureSink(StdMutex<Vec<(String, serde_json::Value)>>);

impl EventSink for CaptureSink {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        self.0.lock().unwrap().push((event.to_string(), payload));
    }
}

#[tokio::test]
async fn restart_refuses_while_prompt_guard_is_held() {
    let manager = AcpSessionManager::new();
    let guard = manager.transition_guard("session");
    let _held = guard.lock().await;
    let dir = tempfile::TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let request = AcpRestartRequest {
        session_id: "session".to_string(),
        execution_cwd: PathBuf::from("/tmp"),
        identity_cwd: PathBuf::from("/tmp"),
        expected_instance_id: Some(1),
        spec: AcpSpawnSpec {
            harness_id: "test".to_string(),
            command: "unused".to_string(),
            args: vec![],
            env: HashMap::new(),
            auto_approve: false,
        },
        initial_model_id: "model".to_string(),
        initial_thought_level: None,
        resume_external_id: None,
        enabled_tools: vec![],
        db,
        original_capabilities_json: "{}".to_string(),
        original_external_id: None,
        original_execution_dir: None,
    };
    let error = manager
        .restart_execution_directory(request, |_| Ok(()), |_| {})
        .await
        .unwrap_err();
    assert!(error.to_string().contains("transition"));
}

#[tokio::test]
async fn commit_failure_restores_persisted_and_live_acp_state() {
    let manager = AcpSessionManager::new();
    let dir = tempfile::TempDir::new().unwrap();
    let identity = dir.path().join("identity");
    let original = dir.path().join("original");
    let requested = dir.path().join("requested");
    for path in [&identity, &original, &requested] {
        std::fs::create_dir(path).unwrap();
    }
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    record_session(&db, "session", &identity);
    db.set_session_harness("session", Some("test"), Some("original-external"))
        .unwrap();
    db.set_session_execution_dir("session", original.to_str().unwrap())
        .unwrap();
    let original_caps = db.session("session").unwrap().unwrap().capabilities_json;
    let sink: Arc<dyn EventSink> = Arc::new(CaptureSink::default());
    manager
        .start_session_locked(
            "session",
            &identity,
            &original,
            &fixture_spec(),
            "model",
            None,
            Some("original-external"),
            &[],
            sink,
            Some(db.clone()),
        )
        .await
        .expect("initial ACP session");
    let instance = manager.instance_id("session").unwrap();
    let request = AcpRestartRequest {
        session_id: "session".to_string(),
        execution_cwd: requested,
        identity_cwd: identity,
        expected_instance_id: Some(instance),
        spec: fixture_spec(),
        initial_model_id: "model".to_string(),
        initial_thought_level: None,
        resume_external_id: Some("original-external".to_string()),
        enabled_tools: vec![],
        db: db.clone(),
        original_capabilities_json: original_caps.clone(),
        original_external_id: Some("original-external".to_string()),
        original_execution_dir: Some(original.to_string_lossy().to_string()),
    };

    let error = manager
        .restart_execution_directory(
            request,
            |_| {
                Err(SessionError::Command {
                    error: "injected commit failure".to_string(),
                })
            },
            |_| {},
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("injected commit failure"));
    assert_eq!(
        db.session_execution_dir("session").unwrap(),
        Some(original.to_string_lossy().to_string())
    );
    assert_eq!(
        db.session("session").unwrap().unwrap().capabilities_json,
        original_caps
    );
    assert_eq!(
        db.session_harness("session")
            .unwrap()
            .unwrap()
            .external_session_id,
        Some("original-external".to_string())
    );
    let restored = manager.snapshot("session").expect("restored ACP session");
    assert_ne!(restored.instance_id, instance);
    assert_eq!(restored.external_session_id, "original-external");
    assert_eq!(restored.execution_cwd, original);
    manager.close("session").await;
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
