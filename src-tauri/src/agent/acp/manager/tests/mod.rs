use super::*;
use crate::agent::acp::client::AcpResponder;
use crate::agent::acp::restart::AcpRestartRequest;
use serde_json::Value;
use std::collections::HashMap;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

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
            turn_generation: Arc::new(AtomicU64::new(0)),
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
///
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
/// without awaiting the transition guard. The restart primitive is ACTUALLY
/// invoked (not just a flag reread) and must refuse while the turn is active;
/// a fake `session/cancel` response then drives the prompt to
/// `StopReason::Cancelled` and releases the turn claim.
#[tokio::test]
async fn a_blocked_prompt_refuses_restart_and_cancel_interrupts() {
    let mgr = Arc::new(AcpSessionManager::new());
    let (client_read, mut server_write) = tokio::io::duplex(4096);
    let (mut server_read, client_write) = tokio::io::duplex(4096);
    let client = Arc::new(AcpClient::from_io(
        client_read,
        client_write,
        None,
        AcpClientCallbacks::default(),
    ));
    let turn_active = mgr.insert_test_session("session", PathBuf::from("/tmp"), false, client);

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

    // Read the dispatched `session/prompt` request so we know its JSON-RPC id
    // (needed to drive a fake cancel response later).
    let mut reader = BufReader::new(&mut server_read);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let request: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(request["method"], "session/prompt");
    let prompt_id = request["id"].clone();

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(
        turn_active.load(Ordering::SeqCst),
        "the prompt marks the session's turn active"
    );

    // Invoke the ACTUAL restart primitive (test-only guarding entry point).
    // It must refuse while `turn_active` is set — without blocking the
    // prompt and without closing the live session.
    let dir = tempfile::TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let request = AcpRestartRequest {
        session_id: "session".to_string(),
        execution_cwd: PathBuf::from("/tmp"),
        identity_cwd: PathBuf::from("/tmp"),
        expected_instance_id: mgr.instance_id("session"),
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
    let restart = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        mgr.restart_execution_directory(request, |_| Ok(()), |_| {}),
    )
    .await
    .expect("restart refusal must not block behind the prompt")
    .expect_err("restart must be refused while the turn is active");
    assert!(
        restart.to_string().contains("active ACP session"),
        "{restart}"
    );
    assert!(
        mgr.is_live("session"),
        "the refused restart leaves the live session alone"
    );
    assert!(
        turn_active.load(Ordering::SeqCst),
        "the refused restart leaves turn_active set"
    );

    // cancel is fire-and-forget and does not await the transition mutex.
    mgr.cancel("session")
        .expect("cancel sends the notification");
    // The fake server reads the `session/cancel` notification, then drives a
    // cancel response for the in-flight prompt.
    let mut cancel_line = String::new();
    reader.read_line(&mut cancel_line).await.unwrap();
    let cancel: Value = serde_json::from_str(&cancel_line).unwrap();
    assert_eq!(cancel["method"], "session/cancel");
    let cancelled = json!({
        "jsonrpc": "2.0",
        "id": prompt_id,
        "result": { "stopReason": "cancelled" }
    });
    server_write
        .write_all(format!("{cancelled}\n").as_bytes())
        .await
        .unwrap();
    server_write.flush().await.unwrap();

    // The prompt now resolves with StopReason::Cancelled, and the turn claim
    // is released (turn_active == false) so a new turn can start.
    let stop = tokio::time::timeout(std::time::Duration::from_secs(5), prompt)
        .await
        .expect("cancel interrupts the blocked prompt")
        .expect("the prompt task")
        .expect("the cancelled prompt resolves");
    assert_eq!(stop, StopReason::Cancelled);
    assert!(
        !turn_active.load(Ordering::SeqCst),
        "the cancelled turn releases the claim"
    );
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
        let turn_generation = Arc::new(AtomicU64::new(0));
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
                    turn_generation,
                    sink: Arc::new(CaptureSink::default()),
                },
            );
        turn_active
    }
}

/// REGRESSION (finding 1): two overlapping prompts on one ACP session must be
/// serialized by an atomic per-session turn claim. The second prompt is
/// REJECTED while the first is still pending — it never reaches
/// `begin_turn()` on the shared accumulator, and no response can clear the
/// shared `turn_active` flag while another turn is active.
#[tokio::test]
async fn overlapping_prompts_are_rejected_while_a_turn_is_active() {
    let mgr = Arc::new(AcpSessionManager::new());
    let (client_read, mut server_write) = tokio::io::duplex(4096);
    let (mut server_read, client_write) = tokio::io::duplex(4096);
    let client = Arc::new(AcpClient::from_io(
        client_read,
        client_write,
        None,
        AcpClientCallbacks::default(),
    ));
    let turn_active = mgr.insert_test_session("session", PathBuf::from("/tmp"), false, client);

    // First prompt: dispatch it and let it pend (the server never answers
    // yet). Read the request so we hold its id.
    let prompt_mgr = Arc::clone(&mgr);
    let first = tokio::spawn(async move {
        prompt_mgr
            .send_prompt(
                "session",
                vec![AcpContentBlock::Text {
                    text: "first".to_string(),
                }],
            )
            .await
    });
    let mut reader = BufReader::new(&mut server_read);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let request: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(request["method"], "session/prompt");
    let first_id = request["id"].clone();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(turn_active.load(Ordering::SeqCst));

    // Second prompt on the SAME session while the first is still pending:
    // it must be REJECTED by the atomic turn claim, not dispatched.
    let second = mgr
        .send_prompt(
            "session",
            vec![AcpContentBlock::Text {
                text: "second".to_string(),
            }],
        )
        .await;
    let err = second.expect_err("overlapping prompt must be rejected");
    assert!(err.to_string().contains("active ACP turn"), "{err}");
    assert!(
        turn_active.load(Ordering::SeqCst),
        "the rejected prompt does not disturb the active turn's claim"
    );

    // The server answers the FIRST prompt. Its completion releases the turn
    // claim (turn_active -> false), allowing a NEW prompt afterwards.
    let done = json!({
        "jsonrpc": "2.0",
        "id": first_id,
        "result": { "stopReason": "end_turn" }
    });
    server_write
        .write_all(format!("{done}\n").as_bytes())
        .await
        .unwrap();
    server_write.flush().await.unwrap();
    let stop = tokio::time::timeout(std::time::Duration::from_secs(5), first)
        .await
        .expect("first prompt resolves")
        .expect("first prompt task")
        .expect("first prompt succeeds");
    assert_eq!(stop, StopReason::EndTurn);
    assert!(
        !turn_active.load(Ordering::SeqCst),
        "the first response releases the turn claim"
    );

    // A fresh prompt can now claim the turn again.
    let prompt_mgr = Arc::clone(&mgr);
    let third = tokio::spawn(async move {
        prompt_mgr
            .send_prompt(
                "session",
                vec![AcpContentBlock::Text {
                    text: "third".to_string(),
                }],
            )
            .await
    });
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let request: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(request["method"], "session/prompt");
    let third_id = request["id"].clone();
    assert!(
        turn_active.load(Ordering::SeqCst),
        "the new prompt claims the turn"
    );
    let done = json!({
        "jsonrpc": "2.0",
        "id": third_id,
        "result": { "stopReason": "end_turn" }
    });
    server_write
        .write_all(format!("{done}\n").as_bytes())
        .await
        .unwrap();
    server_write.flush().await.unwrap();
    let stop = tokio::time::timeout(std::time::Duration::from_secs(5), third)
        .await
        .expect("third prompt resolves")
        .expect("third prompt task")
        .expect("third prompt succeeds");
    assert_eq!(stop, StopReason::EndTurn);
    assert!(!turn_active.load(Ordering::SeqCst));
}

/// REGRESSION (finding 2): aborting a prompt future AFTER dispatch but BEFORE
/// its response settles must still clean up — the turn claim is released
/// (RAII `Drop`) and the pending RPC is deregistered, so the session is not
/// left refusing directory restarts indefinitely. A dropped waiter must not
/// clear a NEWER turn's claim.
#[tokio::test]
async fn aborting_a_dispatched_prompt_releases_the_turn_claim() {
    let mgr = Arc::new(AcpSessionManager::new());
    let (client_read, mut server_write) = tokio::io::duplex(4096);
    let (mut server_read, client_write) = tokio::io::duplex(4096);
    let client = Arc::new(AcpClient::from_io(
        client_read,
        client_write,
        None,
        AcpClientCallbacks::default(),
    ));
    let turn_active = mgr.insert_test_session("session", PathBuf::from("/tmp"), false, client);

    // Dispatch a prompt and let it pend.
    let prompt_mgr = Arc::clone(&mgr);
    let handle = tokio::spawn(async move {
        prompt_mgr
            .send_prompt(
                "session",
                vec![AcpContentBlock::Text {
                    text: "abort me".to_string(),
                }],
            )
            .await
    });
    let mut reader = BufReader::new(&mut server_read);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let request: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(request["method"], "session/prompt");
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(turn_active.load(Ordering::SeqCst));

    // Abort the prompt future after dispatch but before the response.
    handle.abort();
    let _ = handle.await;
    tokio::task::yield_now().await;

    // The aborted waiter's RAII drop released the turn claim.
    assert!(
        !turn_active.load(Ordering::SeqCst),
        "aborting the prompt releases the turn claim"
    );

    // A NEW prompt can now claim the turn (the session is not stuck refusing
    // restarts). Drive it to completion.
    let prompt_mgr = Arc::clone(&mgr);
    let next = tokio::spawn(async move {
        prompt_mgr
            .send_prompt(
                "session",
                vec![AcpContentBlock::Text {
                    text: "next".to_string(),
                }],
            )
            .await
    });
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let request: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(request["method"], "session/prompt");
    let next_id = request["id"].clone();
    assert!(turn_active.load(Ordering::SeqCst));

    // Settle the NEW prompt. (The aborted prompt's pending RPC was
    // deregistered by `AcpResponse::drop`, so its late response — had one
    // arrived — would be ignored by the client's pending map and could not
    // touch this turn's claim.)
    let done = json!({
        "jsonrpc": "2.0",
        "id": next_id,
        "result": { "stopReason": "end_turn" }
    });
    server_write
        .write_all(format!("{done}\n").as_bytes())
        .await
        .unwrap();
    server_write.flush().await.unwrap();
    let stop = tokio::time::timeout(std::time::Duration::from_secs(5), next)
        .await
        .expect("next prompt resolves")
        .expect("next prompt task")
        .expect("next prompt succeeds");
    assert_eq!(stop, StopReason::EndTurn);
    assert!(!turn_active.load(Ordering::SeqCst));
}

/// REGRESSION (finding 2, ownership): a dropped waiter must not clear a
/// NEWER turn's claim. We claim turn A, drop its claim without settling
/// (simulating an aborted waiter whose response never arrives), then claim
/// turn B. Dropping A's (stale) claim object afterwards must leave B's
/// `turn_active` set.
#[test]
fn a_stale_claim_drop_does_not_clear_a_newer_turn() {
    let turn_active = Arc::new(AtomicBool::new(false));
    let generation = Arc::new(AtomicU64::new(0));

    // Claim turn A and release it (normal settlement).
    let claim_a = AcpTurnClaim::try_claim(&turn_active, &generation).expect("claim A");
    assert!(turn_active.load(Ordering::SeqCst));
    claim_a.release();
    assert!(!turn_active.load(Ordering::SeqCst));

    // Turn B claims the now-free session.
    let claim_b = AcpTurnClaim::try_claim(&turn_active, &generation).expect("claim B");
    assert!(turn_active.load(Ordering::SeqCst));

    // A's claim is spent; releasing it again (its generation has already
    // advanced past A's) must NOT clear B's flag. `release` is
    // generation-checked, so the second release is a no-op for the flag.
    claim_a.release();
    assert!(
        turn_active.load(Ordering::SeqCst),
        "a stale release must not clear the newer turn's claim"
    );

    // B releases normally.
    drop(claim_b);
    assert!(!turn_active.load(Ordering::SeqCst));
}

#[tokio::test]
async fn elicitation_is_never_auto_approved_and_drains_on_close() {
    let mgr = AcpSessionManager::new();
    let capture_sink = Arc::new(CaptureSink::default());
    let sink: Arc<dyn EventSink> = capture_sink.clone();
    let cb = mgr.build_callbacks(
        "sess-ask",
        1,
        true, // auto_approve applies to permissions only, NEVER human questions
        Arc::new(StdMutex::new(AcpTurnAccumulator::default())),
        Arc::new(AtomicBool::new(false)),
        Arc::new(StdMutex::new(None)),
        sink,
        None,
    );

    let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let responder = AcpResponder::new_for_test(json!("elic-1"), out_tx);
    (cb.on_request)(
        "elicitation/create".to_string(),
        json!({
            "mode": "form",
            "message": "Confirm choice",
            "requestedSchema": {
                "type": "object",
                "properties": {
                    "q1": {
                        "type": "string",
                        "title": "Proceed?",
                        "oneOf": [
                            { "const": "1", "title": "Yes" },
                            { "const": "2", "title": "No" }
                        ]
                    }
                }
            }
        }),
        responder,
    );

    // Must emit `interactive-request` (`method: "ask"`) and NOT auto-reply.
    assert!(
        out_rx.try_recv().is_err(),
        "elicitation must not auto-approve"
    );
    assert!(mgr.has_pending_elicitation("sess-ask", 1));
    let events = capture_sink.0.lock().unwrap().clone();
    let ask_req_id = events
        .iter()
        .find(|(e, _)| e == "interactive-request")
        .map(|(_, p)| p["requestId"].as_str().unwrap().to_string())
        .expect("interactive-request emitted");

    // Draining the instance cancels the pending elicitation and closes the card.
    let drained = drain_elicitations(&mgr.pending_elicitations, "sess-ask", 1);
    assert_eq!(drained, vec![ask_req_id.clone()]);
    assert!(!mgr.has_pending_elicitation("sess-ask", 1));

    let reply_line = out_rx.try_recv().expect("cancel response sent");
    let reply: Value = serde_json::from_str(&reply_line).unwrap();
    assert_eq!(reply["id"], "elic-1");
    assert_eq!(reply["result"], json!({ "action": "cancel" }));

    let events_after = capture_sink.0.lock().unwrap().clone();
    assert!(events_after.iter().any(|(e, p)| {
        e == "interactive-request-close"
            && p["sessionId"] == "sess-ask"
            && p["requestId"] == ask_req_id
    }));
}
