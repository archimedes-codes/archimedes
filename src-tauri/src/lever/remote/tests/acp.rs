//! End-to-end ACP permission cancellation through the production SSE stream.
//!
//! This is the R2 integration subject split out of `tests.rs` to keep that
//! file under the repository's code-line gate. The parent module owns the ACP
//! fixture, its child-process entry point, and the shared router fixtures.

use serde_json::json;

use super::{
    acp_router_state, allow_router_requests, recorded_permission_responses, spawn_router,
    start_acp_session,
};
use crate::lever::remote::events::RemoteEventBus;

#[tokio::test]
async fn a_live_acp_session_is_not_stale_without_a_native_worker_entry() {
    let directory = tempfile::tempdir().expect("ACP temp dir");
    let bus = RemoteEventBus::new();
    let (sessions, session_id, _db, _sink, _bus, _workers, _batched) =
        start_acp_session(directory.path(), bus).await;

    assert!(sessions.has_live_session(&session_id).await);
    let _ = sessions.close_session(&session_id).await;
    assert!(!sessions.has_live_session(&session_id).await);
}

#[tokio::test]
async fn disconnect_cancels_the_real_acp_permission_through_session_manager() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let directory = tempfile::tempdir().expect("ACP temp dir");
    let bus = RemoteEventBus::new();
    let (sessions, session_id, db, sink, bus, workers, batched) =
        start_acp_session(directory.path(), bus).await;
    let state = acp_router_state(
        &lever,
        directory.path(),
        sessions.clone(),
        db,
        sink,
        bus,
        workers,
        batched,
    );
    let tracker = state.tracker.clone();
    let (base, client, server) = spawn_router(state).await;

    let response = client
        .get(format!("{base}/remote/v1/events"))
        .header("Authorization", "Bearer caller-token")
        .send()
        .await
        .expect("SSE response");
    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let prompt_sessions = sessions.clone();
    let prompt_session_id = session_id.clone();
    let prompt_task = tokio::spawn(async move {
        prompt_sessions
            .send_prompt(&prompt_session_id, "run the mutating tool".to_string())
            .await
    });

    let mut body = response.bytes_stream();
    let mut received = String::new();
    while !received.contains("permission-request") {
        let chunk = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            futures_util::StreamExt::next(&mut body),
        )
        .await
        .expect("permission frame arrives")
        .expect("SSE chunk")
        .expect("SSE chunk bytes");
        received.push_str(&String::from_utf8_lossy(&chunk));
    }
    assert!(received.contains(&session_id));
    assert!(received.contains("acp-perm-"));

    // A response for an unknown id must not release the real request's claim.
    let failed_answer = client
        .post(format!("{base}/remote/v1/permissions/not-the-request"))
        .header("Authorization", "Bearer caller-token")
        .json(&json!({ "sessionId": session_id, "decision": "allow" }))
        .send()
        .await
        .expect("failed answer sent");
    assert_eq!(failed_answer.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(tracker.stream_count(), 1, "the real claim remains owned");

    drop(body);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let responses = recorded_permission_responses(directory.path());
            if responses.iter().any(|response| {
                response
                    .get("result")
                    .and_then(|result| result.get("outcome"))
                    .and_then(|outcome| outcome.get("outcome"))
                    .and_then(serde_json::Value::as_str)
                    == Some("cancelled")
            }) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("disconnect delivers cancelled to the ACP session");

    let responses = recorded_permission_responses(directory.path());
    assert_eq!(responses.len(), 1, "only the real request is answered");
    assert_eq!(
        responses[0]["result"]["outcome"]["outcome"],
        json!("cancelled")
    );
    assert_eq!(
        prompt_task
            .await
            .expect("prompt task")
            .expect("prompt stop reason"),
        crate::agent::StopReason::Cancelled,
        "the ACP prompt resolves with the exact cancelled outcome"
    );
    let _ = sessions.close_session(&session_id).await;
    server.abort();
}
