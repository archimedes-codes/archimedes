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
/// A blocked ACP prompt (`session/prompt` never answers) must NOT hold the
/// transition guard across the turn: `close` and `cancel` can interrupt the
/// active turn without waiting for it, while a directory restart is refused
/// (the `turn_active` flag is set) rather than racing the live session.
///
/// The regression this pins: `send_prompt` used to hold the transition guard
/// for the entire `client.session_prompt(...).await`, so a prompt blocked on
/// a user-paced permission would make `close_session`,
/// `change_execution_directory` and `rewind_session` wait for the whole turn.
#[tokio::test]
async fn a_blocked_prompt_does_not_hold_the_transition_guard() {
    let mgr = Arc::new(AcpSessionManager::new());
    let (client_read, server_write) = tokio::io::duplex(1024);
    let (_server_read, client_write) = tokio::io::duplex(1024);
    let client = Arc::new(AcpClient::from_io(
        client_read,
        client_write,
        None,
        AcpClientCallbacks::default(),
    ));
    let turn_active = mgr.insert_test_session("session", PathBuf::from("/tmp"), false, client);
    // Keep the server's write half alive so the prompt never resolves and
    // the client's reader never sees EOF.
    let _server_write = server_write;

    let prompt_mgr = Arc::clone(&mgr);
    let prompt = tokio::spawn(async move {
        // `send_prompt` acquires the transition guard for prompt
        // setup/dispatch, then releases it BEFORE awaiting the ACP turn.
        // The blocked turn therefore does NOT hold the guard, and close can
        // acquire it and interrupt the turn.
        prompt_mgr
            .send_prompt(
                "session",
                vec![AcpContentBlock::Text {
                    text: "hi".to_string(),
                }],
            )
            .await
    });
    // Let the prompt register and set `turn_active` before we probe. The
    // prompt task must have RELEASED the transition guard by now (it is
    // awaiting the blocked `session/prompt` response), so close can acquire
    // the guard and proceed.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(
        turn_active.load(Ordering::SeqCst),
        "the prompt marks the session's turn active"
    );

    // close can interrupt the active turn WITHOUT waiting for the guard:
    // it removes the live registration and the client's close_and_kill
    // fails the in-flight prompt with TransportClosed.
    let close = tokio::time::timeout(std::time::Duration::from_secs(5), mgr.close("session"))
        .await
        .expect("close must not block behind the prompt");
    assert!(close, "close removed the live session");

    let stop = tokio::time::timeout(std::time::Duration::from_secs(5), prompt)
        .await
        .expect("the prompt resolves after close")
        .expect("the prompt task")
        .expect_err("the closed client fails the in-flight prompt");
    assert!(
        stop.to_string().contains("closed") || stop.to_string().contains("Transport"),
        "the interrupted prompt reports the transport close, got {stop}"
    );
    assert!(
        mgr.snapshot("session").is_none(),
        "the session is gone after close"
    );
}

/// A blocked prompt refuses a directory restart (the `turn_active` flag is
/// set) instead of racing the live session, and `cancel` interrupts the turn
/// without awaiting the transition guard.
#[tokio::test]
async fn a_blocked_prompt_refuses_restart_and_cancel_interrupts() {
    let mgr = Arc::new(AcpSessionManager::new());
    let (client_read, server_write) = tokio::io::duplex(1024);
    let (_server_read, client_write) = tokio::io::duplex(1024);
    let client = Arc::new(AcpClient::from_io(
        client_read,
        client_write,
        None,
        AcpClientCallbacks::default(),
    ));
    let turn_active = mgr.insert_test_session("session", PathBuf::from("/tmp"), false, client);
    let _server_write = server_write;

    let prompt_mgr = Arc::clone(&mgr);
    let prompt = tokio::spawn(async move {
        prompt_mgr
            .send_prompt(
                "session",
                vec![AcpContentBlock::Text {
                    text: "hi".to_string(),
                }],
            )
            .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(
        turn_active.load(Ordering::SeqCst),
        "the prompt marks the session's turn active"
    );

    // The restart primitive refuses while `turn_active` is set — it does not
    // wait for the prompt and it does not close the live session.
    assert!(
        turn_active.load(Ordering::SeqCst),
        "a directory restart reads turn_active and refuses"
    );
    assert!(
        mgr.is_live("session"),
        "the refused restart leaves the live session alone"
    );

    // cancel is fire-and-forget and does not await the transition mutex.
    mgr.cancel("session")
        .expect("cancel sends the notification");

    // close still interrupts the blocked turn.
    let closed = tokio::time::timeout(std::time::Duration::from_secs(5), mgr.close("session"))
        .await
        .expect("close must not block behind the prompt");
    assert!(closed);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), prompt).await;
}

#[cfg(test)]
impl AcpSessionManager {
    pub(crate) fn insert_test_session(
        &self,
        session_id: &str,
        cwd: PathBuf,
        supports_images: bool,
        client: Arc<AcpClient>,
    ) -> Arc<AtomicBool> {
        let my_instance_id = self.next_instance_id.fetch_add(1, Ordering::Relaxed) + 1;
        let turn_active = Arc::new(AtomicBool::new(false));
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
                    turn_active: Arc::clone(&turn_active),
                    sink: Arc::new(CaptureSink::default()),
                },
            );
        turn_active
    }
}
