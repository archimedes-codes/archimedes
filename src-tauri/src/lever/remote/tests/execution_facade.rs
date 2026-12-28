//! Real facade changes through the authenticated Target router.

use serde_json::json;

use super::{acp_router_state, allow_router_requests, spawn_router, start_acp_session};
use crate::lever::remote::events::RemoteEventBus;

#[tokio::test]
async fn a_mapped_change_returns_the_accepted_target_directory_and_emits_once() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let directory = tempfile::tempdir().expect("ACP temp dir");
    let bus = RemoteEventBus::new();
    let (sessions, session_id, db, sink, bus, workers, batched) =
        start_acp_session(directory.path(), bus).await;
    let mut accepted_frames = bus.subscribe();
    let nested = directory.path().join("nested");
    std::fs::create_dir(&nested).expect("nested target directory");
    db.set_space_sync_key(&directory.path().to_string_lossy(), "git:example.test/repo")
        .expect("Space mapping");
    let _ = db.take_dirty_snapshot();
    let state = acp_router_state(
        &lever,
        directory.path(),
        sessions.clone(),
        db.clone(),
        sink,
        bus,
        workers,
        batched,
    );
    let (base, client, server) = spawn_router(state).await;
    let before = db.take_dirty_snapshot().expect("clean fixture dirty set");

    let response = client
        .post(format!(
            "{base}/remote/v1/sessions/{session_id}/execution-directory"
        ))
        .header("Authorization", "Bearer caller-token")
        .json(&json!({
            "reference": {
                "spaceSyncKey": "git:example.test/repo",
                "relativePath": "nested"
            },
            "approvedOutsideSpace": false
        }))
        .send()
        .await
        .expect("change request");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let accepted: crate::commands::remote_execution::RemoteExecutionDirectory =
        response.json().await.expect("accepted DTO");
    assert_eq!(
        accepted.cwd,
        nested
            .canonicalize()
            .expect("canonical target")
            .to_string_lossy()
    );
    assert!(!accepted.outside_space);

    let stored = db
        .session_execution_dir(&session_id)
        .expect("execution row")
        .expect("facade persisted");
    assert_eq!(stored, accepted.cwd);
    assert_eq!(
        db.session(&session_id).expect("session").expect("row").cwd,
        directory
            .path()
            .canonicalize()
            .expect("canonical ACP directory")
            .to_string_lossy()
    );
    assert_eq!(
        db.take_dirty_snapshot().expect("dirty set"),
        before,
        "execution-directory persistence is excluded from Lever dirty rows"
    );
    let mut accepted_events = 0;
    while let Ok(frame) = accepted_frames.try_recv() {
        if frame.kind == "session-execution-directory" {
            accepted_events += 1;
        }
    }
    assert_eq!(
        accepted_events, 1,
        "only the facade emits the accepted event"
    );

    let _ = sessions.close_session(&session_id).await;
    server.abort();
}

#[tokio::test]
async fn stored_acp_directory_change_persists_without_respawning() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let directory = tempfile::tempdir().expect("ACP temp dir");
    let bus = RemoteEventBus::new();
    let (sessions, session_id, db, sink, bus, workers, batched) =
        start_acp_session(directory.path(), bus).await;
    sessions
        .close_session(&session_id)
        .await
        .expect("close ACP session");
    assert!(!sessions.acp_is_live_for_test(&session_id));
    let nested = directory.path().join("nested");
    std::fs::create_dir(&nested).expect("nested target directory");
    db.set_space_sync_key(&directory.path().to_string_lossy(), "git:example.test/repo")
        .expect("Space mapping");
    let state = acp_router_state(
        &lever,
        directory.path(),
        sessions.clone(),
        db.clone(),
        sink,
        bus,
        workers,
        batched,
    );
    let (base, client, server) = spawn_router(state).await;
    let response = client
        .post(format!(
            "{base}/remote/v1/sessions/{session_id}/execution-directory"
        ))
        .header("Authorization", "Bearer caller-token")
        .json(&json!({
            "reference": {
                "spaceSyncKey": "git:example.test/repo",
                "relativePath": "nested"
            },
            "approvedOutsideSpace": false
        }))
        .send()
        .await
        .expect("stored ACP change request");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        db.session_execution_dir(&session_id)
            .expect("execution row"),
        Some(
            nested
                .canonicalize()
                .expect("canonical nested")
                .to_string_lossy()
                .to_string()
        )
    );
    assert!(!sessions.acp_is_live_for_test(&session_id));
    server.abort();
}

#[tokio::test]
async fn a_failed_change_emits_no_accepted_event_or_dirty_row() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let directory = tempfile::tempdir().expect("ACP temp dir");
    let bus = RemoteEventBus::new();
    let (sessions, session_id, db, sink, bus, workers, batched) =
        start_acp_session(directory.path(), bus).await;
    let mut accepted_frames = bus.subscribe();
    let state = acp_router_state(
        &lever,
        directory.path(),
        sessions.clone(),
        db.clone(),
        sink,
        bus,
        workers,
        batched,
    );
    let (base, client, server) = spawn_router(state).await;
    let _ = db.take_dirty_snapshot();
    let before = db.take_dirty_snapshot().expect("clean fixture dirty set");

    let response = client
        .post(format!(
            "{base}/remote/v1/sessions/{session_id}/execution-directory"
        ))
        .header("Authorization", "Bearer caller-token")
        .json(&json!({
            "reference": {
                "spaceSyncKey": "git:example.test/repo",
                "relativePath": "../outside"
            },
            "approvedOutsideSpace": true
        }))
        .send()
        .await
        .expect("invalid change request");
    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(db.session_execution_dir(&session_id).expect("read"), None);
    assert_eq!(db.take_dirty_snapshot().expect("dirty set"), before);
    let mut emitted = false;
    while let Ok(frame) = accepted_frames.try_recv() {
        emitted |= frame.kind == "session-execution-directory";
    }
    assert!(!emitted);

    let _ = sessions.close_session(&session_id).await;
    server.abort();
}
