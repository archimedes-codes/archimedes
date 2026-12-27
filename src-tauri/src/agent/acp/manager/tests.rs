use super::*;
use serde_json::Value;

/// The recording sink shared by the manager tests and by the ACP restart
/// tests (`super::super::restart::tests`), which import it from here.
#[derive(Default)]
pub(crate) struct CaptureSink(pub(crate) StdMutex<Vec<(String, Value)>>);

impl EventSink for CaptureSink {
    fn emit(&self, event: &str, payload: Value) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((event.to_string(), payload));
    }
}

#[tokio::test]
async fn expected_close_suppresses_callbacks_and_scopes_on_exit_by_instance_id() {
    let mgr = AcpSessionManager::new();
    let capture_sink = Arc::new(CaptureSink::default());
    let sink: Arc<dyn EventSink> = capture_sink.clone();
    let expected_old = Arc::new(AtomicBool::new(true));
    let cb_old = mgr.build_callbacks(
        "sess-1",
        1,
        false,
        Arc::new(StdMutex::new(AcpTurnAccumulator::default())),
        Arc::clone(&expected_old),
        Arc::new(StdMutex::new(None)),
        sink.clone(),
        None,
    );

    let (r1, _w1) = tokio::io::duplex(64);
    let (_r2, w2) = tokio::io::duplex(64);
    let client_new = Arc::new(AcpClient::from_io(
        r1,
        w2,
        None,
        AcpClientCallbacks::default(),
    ));
    mgr.sessions.lock().unwrap().insert(
        "sess-1".to_string(),
        LiveAcpSession {
            instance_id: 2,
            harness_id: "h".to_string(),
            external_session_id: "ext-2".to_string(),
            identity_cwd: PathBuf::from("/tmp"),
            execution_cwd: PathBuf::from("/tmp"),
            supports_images: false,
            model_option_id: "model".to_string(),
            thought_option_id: "thought_level".to_string(),
            client: client_new,
            accumulator: Arc::new(StdMutex::new(AcpTurnAccumulator::default())),
            expected_close: Arc::new(AtomicBool::new(false)),
            mcp_token: Arc::new(StdMutex::new(None)),
            turn_active: Arc::new(AtomicBool::new(false)),
            sink: Arc::clone(&sink),
        },
    );

    (cb_old.on_notification)(
        "session/update".to_string(),
        json!({ "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "stale" } } }),
    );
    assert!(capture_sink.0.lock().unwrap().is_empty());

    let expected_new = Arc::new(AtomicBool::new(false));
    let cb_new = mgr.build_callbacks(
        "sess-1",
        2,
        false,
        Arc::new(StdMutex::new(AcpTurnAccumulator::default())),
        Arc::clone(&expected_new),
        Arc::new(StdMutex::new(None)),
        sink.clone(),
        None,
    );
    (cb_new.on_notification)(
        "session/update".to_string(),
        json!({ "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "fresh" } } }),
    );
    assert_eq!(capture_sink.0.lock().unwrap().len(), 1);
}

#[test]
fn gated_sink_drops_events_after_close() {
    let inner = Arc::new(CaptureSink::default());
    let closed = Arc::new(AtomicBool::new(false));
    let gated = GatedEventSink {
        inner: Arc::clone(&inner) as Arc<dyn EventSink>,
        closed: Arc::clone(&closed),
    };
    gated.emit("session-update", json!({ "n": 1 }));
    closed.store(true, Ordering::SeqCst);
    gated.emit("session-update", json!({ "n": 2 }));
    assert_eq!(inner.0.lock().unwrap().len(), 1);
}

/// The test-only constructor for a live ACP session row. Kept OUT of the
/// production `impl AcpSessionManager` block: the layering census refuses a
/// `#[cfg(test)]` attribute met at brace depth 1 (inside an `impl`), and this
/// `#[cfg(test)] mod tests` sits at depth 0 like every other test module in
/// `agent/`. The row is built field-by-field so the helper does not widen any
/// production visibility.
/// The test-only constructor for a live ACP session row. Kept OUT of the
/// production `impl AcpSessionManager` block: the layering census refuses a
/// `#[cfg(test)]` attribute met at brace depth 1 (inside an `impl`), and this
/// `#[cfg(test)] mod tests` sits at depth 0 like every other test module in
/// `agent/`. The row is built field-by-field so the helper does not widen any
/// production visibility.
#[cfg(test)]
impl AcpSessionManager {
    pub(crate) fn insert_test_session(
        &self,
        session_id: &str,
        cwd: PathBuf,
        supports_images: bool,
        client: Arc<AcpClient>,
    ) {
        let my_instance_id = self.next_instance_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                session_id.to_string(),
                LiveAcpSession {
                    instance_id: my_instance_id,
                    harness_id: "test-acp".to_string(),
                    external_session_id: format!("ext-{session_id}"),
                    identity_cwd: cwd.clone(),
                    execution_cwd: cwd,
                    supports_images,
                    model_option_id: "model".to_string(),
                    thought_option_id: "thought_level".to_string(),
                    client,
                    accumulator: Arc::new(StdMutex::new(AcpTurnAccumulator::default())),
                    expected_close: Arc::new(AtomicBool::new(false)),
                    mcp_token: Arc::new(StdMutex::new(None)),
                    turn_active: Arc::new(AtomicBool::new(false)),
                    sink: Arc::new(CaptureSink::default()),
                },
            );
    }
}
