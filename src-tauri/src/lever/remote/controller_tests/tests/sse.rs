//! Loopback SSE bridge and stream-disconnect integration tests.

use std::sync::Arc;

use serde_json::json;

use super::super::ActiveTargetState;
use super::{
    dummy_credential, loopback_target, spawn_holding_target, spawn_test_target, StdRecorder,
};
use crate::lever::remote::events::{RemoteEventBus, RemoteEventFrame, TeeEventSink};

#[tokio::test]
async fn sse_events_land_on_mock_sink_without_bus_echo() {
    let frames = vec![
        RemoteEventFrame::new("agent_start", json!({ "sessionId": "s1" })),
        RemoteEventFrame::new("turn_end", json!({ "message": { "id": "m1" } })),
    ];
    let addr = spawn_test_target(frames, |router| router).await;

    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let mut bus_receiver = bus.subscribe();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus.clone()));

    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");

    // Give the SSE reader a moment to forward the frames.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    // The mock sink must have received BOTH frames via emit_local_only.
    let seen = recorder.seen();
    assert!(
        seen.iter().any(|(k, _)| k == "agent_start"),
        "agent_start reached the inner sink, got: {seen:?}"
    );
    assert!(
        seen.iter().any(|(k, _)| k == "turn_end"),
        "turn_end reached the inner sink, got: {seen:?}"
    );

    // The bus must NOT have received either frame (no echo).
    assert!(
        bus_receiver.try_recv().is_err(),
        "remote frames must NOT be echoed onto the RemoteEventBus"
    );

    state.disconnect();
    assert!(!state.is_remote(), "disconnect resets to Local");
}

#[tokio::test]
async fn sse_stream_drop_emits_disconnected_and_marks_state() {
    // An empty SSE stream: the reader sees the stream end immediately and
    // must emit `remote-target-disconnected` and flip the state to Local.
    let addr = spawn_test_target(vec![], |router| router).await;

    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));

    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");
    assert!(state.is_remote(), "state is Remote after connect");

    // Give the SSE reader time to detect the stream close.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    // The state must have flipped back to Local (mark_disconnected).
    assert!(
        !state.is_remote(),
        "state must fall back to Local when the SSE stream drops"
    );

    // A `remote-target-disconnected` event must have reached the sink exactly
    // once: the reader and the state transition share one notification path.
    let seen = recorder.seen();
    let disconnected: Vec<_> = seen
        .iter()
        .filter(|(kind, _)| kind == "remote-target-disconnected")
        .collect();
    assert_eq!(
        disconnected.len(),
        1,
        "natural EOF emits one disconnect, got: {seen:?}"
    );
    assert_eq!(disconnected[0].1["deviceId"], "loopback-target");
}

#[tokio::test]
async fn explicit_disconnect_emits_exactly_once_and_stops_the_reader() {
    // A pending SSE body keeps the connection alive until the explicit
    // disconnect, so this test cannot pass because of a natural EOF race.
    let addr = spawn_holding_target().await;
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));
    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");
    let controller = state.controller().expect("controller present");

    state.disconnect();
    state.disconnect();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    assert!(!state.is_remote());
    assert!(!controller.is_connected(), "the reader was shut down");
    let disconnected: Vec<_> = recorder
        .seen()
        .into_iter()
        .filter(|(kind, _)| kind == "remote-target-disconnected")
        .collect();
    assert_eq!(
        disconnected.len(),
        1,
        "explicit disconnect emits once, even when repeated"
    );
    assert_eq!(disconnected[0].1["reason"], "disconnected by user");
}
