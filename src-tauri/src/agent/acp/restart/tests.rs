use super::*;
use std::collections::HashMap;

use crate::agent::acp::client::AcpResponder;
use crate::agent::acp::manager::PendingAcpPermission;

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
    };
    let error = manager
        .restart_execution_directory(request, || Ok(()), |_| {})
        .await
        .unwrap_err();
    assert!(error.to_string().contains("transition"));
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
