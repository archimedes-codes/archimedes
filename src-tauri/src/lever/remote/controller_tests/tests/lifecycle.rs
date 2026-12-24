//! Connection lifecycle race tests.
//!
//! These are the controller lifecycle subject split out of the parent test
//! file so the production-classified file stays under the repository size
//! gate. Shared loopback fixtures and recorders remain in the parent module.

use std::sync::Arc;

use tauri::Manager;

use super::{
    dummy_credential, loopback_target, spawn_gated_probe_target, spawn_holding_target,
    spawn_stream_gated_target, wait_for_deferred_drop, StdRecorder,
};
use crate::lever::remote::controller::ActiveTargetState;
use crate::lever::remote::events::{
    emit_local_attention, with_local, RemoteEventBus, TeeEventSink,
};
use tauri::Listener;

#[tokio::test]
async fn local_guard_allows_local_and_suppresses_remote_delivery() {
    let ctx = tauri::test::mock_context(tauri::test::noop_assets());
    let app = tauri::test::mock_builder()
        .build(ctx)
        .expect("mock app builds");
    let state = Arc::new(ActiveTargetState::new());
    app.manage(state.clone());
    let handle = app.handle().clone();
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = events.clone();
    let _listener = handle.listen("attention-alert-clicked", move |event| {
        seen.lock().unwrap().push(event.payload().to_string());
    });

    assert_eq!(with_local(&handle, || 1), Some(1));
    emit_local_attention(
        &handle,
        "attention-alert-clicked",
        serde_json::json!({ "token": "local" }),
    );
    assert_eq!(events.lock().unwrap().len(), 1);

    let addr = spawn_holding_target().await;
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder, bus));
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("remote connection for delivery guard");

    assert_eq!(with_local(&handle, || 2), None);
    emit_local_attention(
        &handle,
        "attention-alert-clicked",
        serde_json::json!({ "token": "remote" }),
    );
    assert_eq!(events.lock().unwrap().len(), 1);
    state.disconnect();
}

#[tokio::test]
async fn a_second_connect_replaces_the_live_controller_without_a_stale_event() {
    let first = spawn_holding_target().await;
    let second = spawn_holding_target().await;
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));
    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(first), dummy_credential(), tee.clone())
        .await
        .expect("first connect");
    let old = state.controller().expect("first controller");

    state
        .connect(loopback_target(second), dummy_credential(), tee)
        .await
        .expect("replacement connect succeeds");
    assert!(state.is_remote(), "the replacement remains installed");
    assert!(!old.is_connected(), "replacement stops the old reader");
    assert!(
        recorder
            .seen()
            .iter()
            .all(|(kind, _)| kind != "remote-target-disconnected"),
        "replacement does not emit an event that clears the new target"
    );
    state.disconnect();
}

#[tokio::test]
async fn local_mutation_guard_refuses_remote_and_allows_local() {
    let state = ActiveTargetState::new();
    assert!(
        state.ensure_local("reorder_sessions").is_ok(),
        "Local behavior is unchanged"
    );

    let addr = spawn_holding_target().await;
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder, bus));
    let state = Arc::new(state);
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("remote connection for guard test");

    for command in [
        "set_session_archived",
        "delete_session",
        "reorder_sessions",
        "reorder_spaces",
        "delete_space",
        "set_space_trusted",
        "rewind_session",
        "start_task_session",
        "chat_start_session",
        "chat_ensure_scratchpad_session",
        "scratchpad_ensure_session",
        "task_assistant_start_session",
    ] {
        let error = state
            .ensure_local(command)
            .expect_err("Remote local mutations are refused");
        assert!(
            error.contains("R1/read-only") && error.contains(command),
            "the refusal names the command and remote/read-only policy: {error}"
        );
    }
    state.disconnect();
}

#[tokio::test]
async fn replacement_suppresses_an_old_readers_deferred_drop() {
    let (first, release_first) = spawn_stream_gated_target().await;
    let (second, probe_started, release_probe) =
        spawn_gated_probe_target(axum::http::StatusCode::OK).await;
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));
    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(first), dummy_credential(), tee.clone())
        .await
        .expect("first connect");
    let old = state.controller().expect("first controller");

    let replacement = {
        let state = state.clone();
        tokio::spawn(async move {
            state
                .connect(loopback_target(second), dummy_credential(), tee)
                .await
        })
    };
    tokio::time::timeout(std::time::Duration::from_secs(2), probe_started.notified())
        .await
        .expect("replacement probe starts");
    release_first.notify_one();
    wait_for_deferred_drop(&old).await;
    assert!(
        state.is_remote(),
        "the old target remains until replacement"
    );
    release_probe.notify_one();
    replacement
        .await
        .expect("replacement task")
        .expect("replacement succeeds");

    assert!(state.is_remote(), "the new target remains installed");
    assert!(
        recorder
            .seen()
            .iter()
            .all(|(kind, _)| kind != "remote-target-disconnected"),
        "the old target's event cannot clear the replacement"
    );
    state.disconnect();
}

#[tokio::test]
async fn failed_replacement_resolves_the_old_targets_drop_exactly_once() {
    let (first, release_first) = spawn_stream_gated_target().await;
    let (second, probe_started, release_probe) =
        spawn_gated_probe_target(axum::http::StatusCode::INTERNAL_SERVER_ERROR).await;
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));
    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(first), dummy_credential(), tee.clone())
        .await
        .expect("first connect");
    let old = state.controller().expect("first controller");

    let replacement = {
        let state = state.clone();
        tokio::spawn(async move {
            state
                .connect(loopback_target(second), dummy_credential(), tee)
                .await
        })
    };
    tokio::time::timeout(std::time::Duration::from_secs(2), probe_started.notified())
        .await
        .expect("replacement probe starts");
    release_first.notify_one();
    wait_for_deferred_drop(&old).await;
    release_probe.notify_one();
    let result = replacement.await.expect("replacement task");
    assert!(result.is_err(), "the gated probe refuses the replacement");

    assert!(
        !state.is_remote(),
        "the dropped old target returns to Local"
    );
    state.disconnect();
    let disconnected: Vec<_> = recorder
        .seen()
        .into_iter()
        .filter(|(kind, _)| kind == "remote-target-disconnected")
        .collect();
    assert_eq!(
        disconnected.len(),
        1,
        "the deferred natural drop is emitted exactly once"
    );
    assert_eq!(disconnected[0].1["reason"], "stream ended");
}

#[tokio::test]
async fn a_stale_reader_cannot_clear_or_emit_for_a_newer_connection() {
    let first = spawn_holding_target().await;
    let second = spawn_holding_target().await;
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));
    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(first), dummy_credential(), tee.clone())
        .await
        .expect("first connect");
    let old = state.controller().expect("first controller");
    let old_id = old.connection_id;

    state.disconnect();
    state
        .connect(loopback_target(second), dummy_credential(), tee)
        .await
        .expect("new connection after explicit disconnect");

    state.mark_disconnected_for(old_id, "loopback-target", "stale reader");
    // The legacy device-only entry point must not clear a newer connection
    // either; the production reader uses the ID-checked path above.
    state.mark_disconnected("loopback-target", "stale device event");
    assert!(
        state.is_remote(),
        "a stale reader or legacy device event cannot clear the newer target"
    );
    let disconnected: Vec<_> = recorder
        .seen()
        .into_iter()
        .filter(|(kind, _)| kind == "remote-target-disconnected")
        .collect();
    assert_eq!(
        disconnected.len(),
        1,
        "only the explicit old disconnect emits; the stale reader does not"
    );
    state.disconnect();
}

#[tokio::test]
async fn an_unpolled_connect_cannot_install_after_disconnect() {
    let addr = spawn_holding_target().await;
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));
    let state = Arc::new(ActiveTargetState::new());

    // Reservation happens when `connect` is called, not when this future is
    // first polled. A disconnect in this window must win.
    let pending = state.connect(loopback_target(addr), dummy_credential(), tee);
    state.disconnect();
    let result = pending.await;
    assert!(
        result.is_err(),
        "an unpolled connect must be invalidated by disconnect: {result:?}"
    );
    assert!(
        !state.is_remote(),
        "disconnect wins before the future is polled"
    );
    assert!(
        recorder
            .seen()
            .iter()
            .all(|(kind, _)| kind != "remote-target-disconnected"),
        "a connect invalidated before installation emits no drop event"
    );
}

#[tokio::test]
async fn disconnect_invalidates_an_inflight_connect() {
    let addr = spawn_holding_target().await;
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));
    let state = Arc::new(ActiveTargetState::new());
    let connecting = {
        let state = state.clone();
        tokio::spawn(async move {
            state
                .connect(loopback_target(addr), dummy_credential(), tee)
                .await
        })
    };
    tokio::task::yield_now().await;
    state.disconnect();
    let result = connecting.await.expect("connect task");
    assert!(
        result.is_err(),
        "the late connect must not install after disconnect: {result:?}"
    );
    assert!(!state.is_remote(), "disconnect wins over the late connect");
    assert!(
        recorder
            .seen()
            .iter()
            .all(|(kind, _)| kind != "remote-target-disconnected"),
        "a connect cancelled before installation emits no drop event"
    );
}
