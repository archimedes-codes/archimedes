//! Focused C5 target-local execution-directory tests.

use std::path::Path;

use serde_json::json;

use super::super::execution::{
    change_execution_directory, get_execution_directory, get_session_git_summary,
    resolve_directory_reference, ChangeExecutionDirectoryBody,
};
use super::{allow_router_requests, router_state, spawn_router};
use crate::commands::remote_execution::RemoteDirectoryRef;
use crate::storage::Db;

fn record_session(db: &Db, id: &str, cwd: &Path) {
    db.record_session(&crate::types::SessionInfo {
        session_id: id.to_string(),
        cwd: cwd.to_path_buf(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("session fixture");
}

fn reference(space_sync_key: &str, relative_path: &str) -> RemoteDirectoryRef {
    RemoteDirectoryRef {
        space_sync_key: space_sync_key.to_string(),
        relative_path: relative_path.to_string(),
    }
}

#[test]
fn a_mapped_relative_reference_resolves_inside_the_target_space() {
    let directory = tempfile::tempdir().expect("temp dir");
    let db = Db::open(&directory.path().join("test.db")).expect("db");
    let space = directory.path().join("target-space");
    let nested = space.join("nested/work");
    std::fs::create_dir_all(&nested).expect("target directories");
    db.set_space_sync_key(&space.to_string_lossy(), "git:example.test/repo")
        .expect("sync-key mapping");

    let resolved = resolve_directory_reference(
        &db,
        "target-only-session",
        "nested/work",
        Some("git:example.test/repo"),
    )
    .expect("portable reference resolves");
    assert_eq!(
        resolved,
        nested.canonicalize().expect("canonical target path")
    );

    let space_root = resolve_directory_reference(
        &db,
        "target-only-session",
        "",
        Some("git:example.test/repo"),
    )
    .expect("an empty relative path means the Space root");
    assert_eq!(space_root, space.canonicalize().expect("canonical Space"));
}

#[test]
fn a_target_only_session_derives_its_space_mapping_without_a_controller_row() {
    let directory = tempfile::tempdir().expect("temp dir");
    let db = Db::open(&directory.path().join("test.db")).expect("db");
    let identity = directory.path().join("target-identity");
    let nested = identity.join("nested/work");
    std::fs::create_dir_all(&nested).expect("target directories");
    let id = format!("arch_{}", uuid::Uuid::new_v4());
    record_session(&db, &id, &identity);
    db.set_space_sync_key(&identity.to_string_lossy(), "git:example.test/repo")
        .expect("sync-key mapping");

    let resolved = resolve_directory_reference(&db, &id, "nested/work", None)
        .expect("the Target derives the mapping from its own session row");
    assert_eq!(
        resolved,
        nested.canonicalize().expect("canonical target path")
    );
}

#[test]
fn a_target_only_session_without_a_mapping_keeps_the_explicit_mapping_error() {
    let directory = tempfile::tempdir().expect("temp dir");
    let db = Db::open(&directory.path().join("test.db")).expect("db");
    let identity = directory.path().join("target-identity");
    std::fs::create_dir(&identity).expect("target identity");
    let id = format!("arch_{}", uuid::Uuid::new_v4());
    record_session(&db, &id, &identity);

    let error = resolve_directory_reference(&db, &id, "nested", None)
        .expect_err("an unmapped target Space requires an explicit mapping");
    assert!(error.message.contains("mapping is required"));
}

#[test]
fn absolute_parent_and_unmapped_references_are_rejected() {
    let directory = tempfile::tempdir().expect("temp dir");
    let db = Db::open(&directory.path().join("test.db")).expect("db");
    let space = directory.path().join("target-space");
    std::fs::create_dir(&space).expect("target space");
    db.set_space_sync_key(&space.to_string_lossy(), "git:example.test/repo")
        .expect("sync-key mapping");

    for relative in [
        "/tmp/controller-absolute",
        "../outside",
        "nested/../../outside",
        r"C:\controller\absolute",
        "C:controller-relative-with-drive",
        r"\\server\share\outside",
    ] {
        let error = resolve_directory_reference(
            &db,
            "target-only-session",
            relative,
            Some("git:example.test/repo"),
        )
        .expect_err("unsafe reference must be rejected");
        assert!(error.message.contains("relative"), "{relative}: {error:?}");
    }
    let error = resolve_directory_reference(
        &db,
        "target-only-session",
        "nested",
        Some("git:example.test/unmapped"),
    )
    .expect_err("unmapped keys cannot be interpreted as paths");
    assert!(error.message.contains("mapping is required"));
}

#[tokio::test]
async fn get_and_git_validate_ids_and_report_unknown_or_missing_directories() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, directory) = router_state(&lever, true).await;
    let id = format!("arch_{}", uuid::Uuid::new_v4());
    let identity = directory.path().join("identity");
    std::fs::create_dir(&identity).expect("identity");
    record_session(&state.db, &id, &identity);

    let unknown = get_execution_directory(&state, &format!("arch_{}", uuid::Uuid::new_v4()))
        .await
        .expect_err("unknown id");
    assert!(unknown.message.contains("unknown session"));
    assert_eq!(unknown.status, axum::http::StatusCode::NOT_FOUND);
    let unknown_id = format!("arch_{}", uuid::Uuid::new_v4());
    let missing_change = change_execution_directory(
        &state,
        &unknown_id,
        ChangeExecutionDirectoryBody {
            reference: Some(reference("git:example.test/repo", "nested")),
            relative_path: None,
            approved_outside_space: false,
        },
    )
    .await
    .expect_err("unknown session");
    assert_eq!(missing_change.status, axum::http::StatusCode::NOT_FOUND);
    assert!(get_execution_directory(&state, "session-1").await.is_err());

    let saved = directory.path().join("saved");
    std::fs::create_dir(&saved).expect("saved directory");
    state
        .db
        .set_session_execution_dir(&id, &saved.to_string_lossy())
        .expect("saved execution directory");
    std::fs::remove_dir(&saved).expect("remove saved directory");
    let missing = get_execution_directory(&state, &id)
        .await
        .expect_err("GET also rejects a saved directory that vanished");
    assert!(missing.message.contains("not found"));
    let missing = get_session_git_summary(&state, &id)
        .await
        .expect_err("a saved directory that vanished is explicit");
    assert!(missing.message.contains("not found"));

    let (base, client, server) = spawn_router(state).await;
    let response = client
        .get(format!(
            "{base}/remote/v1/sessions/session-1/execution-directory"
        ))
        .header("Authorization", "Bearer caller-token")
        .send()
        .await
        .expect("invalid-id request");
    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);
    server.abort();
}

#[tokio::test]
async fn git_summary_returns_the_verbatim_target_repository_summary() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, directory) = router_state(&lever, true).await;
    let id = format!("arch_{}", uuid::Uuid::new_v4());
    let identity = directory.path().join("identity");
    let nested = identity.join("nested");
    std::fs::create_dir_all(&nested).expect("repository directories");
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(&identity)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-b", "main"]);
    std::fs::write(identity.join("tracked.txt"), "base\n").expect("tracked file");
    git(&["add", "tracked.txt"]);
    git(&["commit", "-m", "initial"]);
    std::fs::write(identity.join("tracked.txt"), "changed\n").expect("unstaged change");
    record_session(&state.db, &id, &identity);
    state
        .db
        .set_session_execution_dir(&id, &nested.to_string_lossy())
        .expect("nested execution directory");

    let response = get_session_git_summary(&state, &id)
        .await
        .expect("target Git summary");
    let summary = response.summary.expect("repository summary");
    assert_eq!(summary.branch, "main");
    assert_eq!(
        summary.repo_root,
        identity
            .canonicalize()
            .expect("canonical repo")
            .to_string_lossy()
    );
    assert_eq!(summary.unstaged.files, 1);
    assert_eq!(
        response.cwd,
        nested
            .canonicalize()
            .expect("canonical nested")
            .to_string_lossy()
    );
}

#[tokio::test]
async fn change_rejects_a_controller_absolute_path_without_touching_the_target() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, sink, directory) = router_state(&lever, true).await;
    let id = format!("arch_{}", uuid::Uuid::new_v4());
    let identity = directory.path().join("identity");
    let nested = identity.join("nested");
    std::fs::create_dir_all(&nested).expect("identity directories");
    record_session(&state.db, &id, &identity);
    state
        .db
        .set_space_sync_key(&identity.to_string_lossy(), "git:example.test/repo")
        .expect("mapping");

    let before = state.db.take_dirty_snapshot().expect("clean dirty set");
    let controller_absolute = directory.path().join("controller-absolute");
    std::fs::create_dir(&controller_absolute).expect("controller-only directory exists");
    let body = ChangeExecutionDirectoryBody {
        reference: Some(reference(
            "git:example.test/repo",
            controller_absolute.to_str().expect("absolute test path"),
        )),
        relative_path: None,
        approved_outside_space: false,
    };
    let error = change_execution_directory(&state, &id, body)
        .await
        .expect_err("absolute controller path is not a target path");
    assert!(error.message.contains("relative"));
    assert!(sink
        .events
        .lock()
        .unwrap()
        .iter()
        .all(|(event, _)| event != "session-execution-directory"));
    assert_eq!(
        state.db.take_dirty_snapshot().expect("dirty set"),
        before,
        "a rejected change does not dirty Lever rows"
    );
}

#[tokio::test]
async fn unapproved_outside_space_change_preserves_approval_required_kind_on_wire() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, directory) = router_state(&lever, true).await;
    let id = format!("arch_{}", uuid::Uuid::new_v4());
    let identity = directory.path().join("identity-space");
    let other_space = directory.path().join("other-space");
    std::fs::create_dir(&identity).expect("identity space");
    std::fs::create_dir(&other_space).expect("other space");
    record_session(&state.db, &id, &identity);
    state
        .db
        .set_space_sync_key(&other_space.to_string_lossy(), "git:example.test/other")
        .expect("other space mapping");

    let (base, client, server) = spawn_router(state).await;
    let response = client
        .post(format!(
            "{base}/remote/v1/sessions/{id}/execution-directory"
        ))
        .header("Authorization", "Bearer caller-token")
        .json(&serde_json::json!({
            "reference": {
                "spaceSyncKey": "git:example.test/other",
                "relativePath": "",
            },
            "approvedOutsideSpace": false,
        }))
        .send()
        .await
        .expect("outside-space change request");
    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);
    let body: serde_json::Value = response.json().await.expect("error json");
    assert_eq!(body["kind"].as_str(), Some("approval_required"));
    assert!(
        body["error"].as_str().is_some_and(|s| !s.is_empty()),
        "error message must remain present: {body}"
    );
    server.abort();
}
