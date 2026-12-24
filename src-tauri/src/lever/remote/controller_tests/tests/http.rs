//! Loopback HTTP-route integration tests for the remote controller.

use std::sync::Arc;

use serde_json::json;

use super::super::ActiveTargetState;
use super::{dummy_credential, loopback_target, spawn_test_target, StdRecorder};
use crate::lever::remote::events::{RemoteEventBus, TeeEventSink};

#[tokio::test]
async fn loopback_list_spaces_round_trips_through_controller() {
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

    let controller = state.controller().expect("controller present");
    let value = controller
        .get_json("/remote/v1/spaces")
        .await
        .expect("GET spaces succeeds");
    let spaces: Vec<serde_json::Value> =
        serde_json::from_value(value).expect("spaces deserialize as array");
    assert!(
        spaces.is_empty(),
        "the minimal target returns an empty array"
    );

    state.disconnect();
    assert!(!state.is_remote(), "disconnect resets to Local");
}

#[tokio::test]
async fn loopback_list_sessions_round_trips_through_controller() {
    use axum::routing::get;

    let addr = spawn_test_target(vec![], |router| {
        router.route(
            "/remote/v1/sessions",
            get(|| async { axum::Json(json!([])) }),
        )
    })
    .await;

    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));

    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");

    let controller = state.controller().expect("controller present");
    let value = controller
        .get_json("/remote/v1/sessions")
        .await
        .expect("GET sessions succeeds");
    let sessions: Vec<serde_json::Value> =
        serde_json::from_value(value).expect("sessions deserialize as array");
    assert!(
        sessions.is_empty(),
        "the minimal target returns an empty array"
    );

    state.disconnect();
}

#[tokio::test]
async fn loopback_start_send_cancel_routes_reach_the_target() {
    use axum::routing::post;

    let addr = spawn_test_target(vec![], |router| {
        router
            .route(
                "/remote/v1/sessions/start",
                post(|| async { axum::Json(json!({ "sessionId": "s1" })) }),
            )
            .route(
                "/remote/v1/sessions/prompt",
                post(|| async { axum::Json(json!({ "stopReason": "end_turn" })) }),
            )
            .route(
                "/remote/v1/sessions/cancel",
                post(|| async { axum::Json(json!({ "cancelled": true })) }),
            )
    })
    .await;

    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));

    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");

    let controller = state.controller().expect("controller present");

    // start
    let body = json!({ "cwd": "/tmp" });
    let value = controller
        .post_json("/remote/v1/sessions/start", &body)
        .await
        .expect("start route reachable");
    assert_eq!(value["sessionId"], "s1");

    // send (prompt)
    let body = json!({ "sessionId": "s1", "text": "hello" });
    let value = controller
        .post_json("/remote/v1/sessions/prompt", &body)
        .await
        .expect("prompt route reachable");
    assert_eq!(value["stopReason"], "end_turn");

    // cancel
    let body = json!({ "sessionId": "s1" });
    let value = controller
        .post_json("/remote/v1/sessions/cancel", &body)
        .await
        .expect("cancel route reachable");
    assert_eq!(value["cancelled"], true);

    state.disconnect();
}

#[tokio::test]
async fn loopback_r1_refusal_writes_are_not_mounted() {
    // The minimal target serves ONLY the probe + SSE. Any write route
    // (set_space_trusted, delete_space) is NOT mounted, so a POST to one
    // returns 404 — proving R1.
    let addr = spawn_test_target(vec![], |router| router).await;
    let pin = addr.pin.clone();
    let target_addr = addr.addr;

    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));

    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");

    let client = crate::lever::remote::pinned_client::build_pinned_client(
        pin,
        std::time::Duration::from_secs(2),
        None,
    )
    .expect("pinned loopback client");
    let base = format!("https://{target_addr}");

    // set_space_trusted — must be 404 (not mounted).
    let response = client
        .post(format!("{base}/remote/v1/spaces/trusted"))
        .header("Authorization", "Bearer dummy-token")
        .json(&json!({ "path": "/tmp", "trusted": true }))
        .send()
        .await
        .expect("request sent");
    assert_eq!(
        response.status(),
        reqwest::StatusCode::NOT_FOUND,
        "set_space_trusted route must NOT be mounted (R1)"
    );

    // delete_space — must be 404 (not mounted).
    let response = client
        .post(format!("{base}/remote/v1/spaces/delete"))
        .header("Authorization", "Bearer dummy-token")
        .json(&json!({ "path": "/tmp" }))
        .send()
        .await
        .expect("request sent");
    assert_eq!(
        response.status(),
        reqwest::StatusCode::NOT_FOUND,
        "delete_space route must NOT be mounted (R1)"
    );

    state.disconnect();
}
