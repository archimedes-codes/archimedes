//! Loopback HTTP-route integration tests for the remote controller.

use std::sync::Arc;

use serde_json::json;

use super::super::ActiveTargetState;
use super::{dummy_credential, loopback_target, spawn_test_target, StdRecorder};
use crate::commands::remote_execution::{
    proxy_change_execution_directory, proxy_get_execution_directory, proxy_get_session_git_summary,
    RemoteDirectoryRef,
};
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
async fn loopback_execution_proxies_send_portable_references_and_empty_git_bodies() {
    use axum::routing::{get, post};
    use std::sync::{Arc, Mutex};

    let session_id = format!("arch_{}", uuid::Uuid::new_v4());
    let seen = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
    let seen_for_change = seen.clone();
    let seen_for_git = seen.clone();
    let response_session_id = session_id.clone();
    let response_session_id_for_get = response_session_id.clone();
    let response_session_id_for_change = response_session_id.clone();
    let response_session_id_for_git = response_session_id.clone();
    let addr = spawn_test_target(vec![], move |router| {
        router
            .route(
                "/remote/v1/sessions/{id}/execution-directory",
                get(move || {
                    let id = response_session_id_for_get.clone();
                    async move {
                        axum::Json(json!({
                            "sessionId": id,
                            "cwd": "/target/accepted",
                            "outsideSpace": false
                        }))
                    }
                })
                .post(move |axum::Json(body): axum::Json<serde_json::Value>| {
                    let seen = seen_for_change.clone();
                    async move {
                        seen.lock().unwrap().push(body);
                        axum::Json(json!({
                            "sessionId": response_session_id_for_change,
                            "cwd": "/target/accepted",
                            "outsideSpace": false
                        }))
                    }
                }),
            )
            .route(
                "/remote/v1/sessions/{id}/git-summary",
                post(move |axum::Json(body): axum::Json<serde_json::Value>| {
                    let seen = seen_for_git.clone();
                    async move {
                        seen.lock().unwrap().push(body);
                        axum::Json(json!({
                            "sessionId": response_session_id_for_git,
                            "cwd": "/target/accepted",
                            "summary": null
                        }))
                    }
                }),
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

    let directory = proxy_get_execution_directory(&controller, &session_id)
        .await
        .expect("GET execution directory");
    assert_eq!(directory.cwd, "/target/accepted");
    let reference = RemoteDirectoryRef {
        space_sync_key: "git:example.test/repo".to_string(),
        relative_path: "nested".to_string(),
    };
    let changed = proxy_change_execution_directory(&controller, &session_id, &reference, false)
        .await
        .expect("POST change");
    assert_eq!(changed.session_id, session_id);
    let summary = proxy_get_session_git_summary(&controller, &session_id)
        .await
        .expect("POST git summary");
    assert_eq!(summary.session_id, session_id);

    let bodies = seen.lock().unwrap().clone();
    assert_eq!(bodies.len(), 2);
    assert_eq!(
        bodies[0],
        json!({
            "reference": {
                "spaceSyncKey": "git:example.test/repo",
                "relativePath": "nested"
            },
            "approvedOutsideSpace": false
        })
    );
    assert!(!bodies[0].to_string().contains("/target/accepted"));
    assert_eq!(
        bodies[1],
        json!({}),
        "the Git route sends an explicit empty JSON body"
    );
    state.disconnect();
}

#[tokio::test]
async fn loopback_invalid_session_id_is_rejected_before_any_request() {
    let addr = spawn_test_target(vec![], |router| router).await;
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder, bus));
    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");
    let controller = state.controller().expect("controller present");
    let error = proxy_get_execution_directory(&controller, "session-1")
        .await
        .expect_err("invalid ids never become URLs");
    assert!(matches!(
        error,
        crate::commands::remote_execution::RemoteExecutionError::Command { ref message }
            if message.contains("invalid remote session id")
    ));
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
