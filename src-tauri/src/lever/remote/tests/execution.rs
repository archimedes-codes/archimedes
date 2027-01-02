//! Target-local Git-summary route tests.

use std::path::Path;

use serde_json::json;

use super::super::execution::get_session_git_summary;
use super::{allow_router_requests, router_state};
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

fn init_repo(dir: &Path) {
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-b", "main"]);
    std::fs::write(dir.join("tracked.txt"), "base\n").expect("tracked file");
    git(&["add", "tracked.txt"]);
    git(&["commit", "-m", "initial"]);
}

#[tokio::test]
async fn git_summary_uses_the_target_identity_cwd() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, directory) = router_state(&lever, true).await;
    let id = format!("arch_{}", uuid::Uuid::new_v4());
    let identity = directory.path().join("identity");
    let nested = identity.join("nested");
    std::fs::create_dir_all(&nested).expect("repository directories");
    init_repo(&identity);
    std::fs::write(identity.join("tracked.txt"), "changed\n").expect("unstaged change");
    record_session(&state.db, &id, &identity);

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
        identity
            .canonicalize()
            .expect("canonical identity")
            .to_string_lossy()
    );
}

#[tokio::test]
async fn git_summary_prefers_stored_context_directory_worktree_over_identity_cwd() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, directory) = router_state(&lever, true).await;
    let id = format!("arch_{}", uuid::Uuid::new_v4());
    let identity = directory.path().join("identity");
    let wt_dir = directory.path().join("remote-wt");
    std::fs::create_dir_all(&identity).expect("identity dir");
    init_repo(&identity);
    let status = std::process::Command::new("git")
        .args([
            "worktree",
            "add",
            "-b",
            "feat/remote-wt",
            wt_dir.to_str().expect("wt path"),
        ])
        .current_dir(&identity)
        .status()
        .expect("git worktree add");
    assert!(status.success(), "git worktree add failed");

    record_session(&state.db, &id, &identity);
    state
        .db
        .set_session_context_dir(&id, wt_dir.to_str().expect("wt str"))
        .expect("set context dir");

    let response = get_session_git_summary(&state, &id)
        .await
        .expect("target Git summary from context worktree");
    let summary = response.summary.expect("worktree summary");
    let canonical_wt = wt_dir
        .canonicalize()
        .expect("canonical wt")
        .to_string_lossy()
        .into_owned();
    assert!(summary.is_worktree);
    assert_eq!(summary.worktree_name.as_deref(), Some("remote-wt"));
    assert_eq!(summary.branch, "feat/remote-wt");
    assert_eq!(summary.repo_root, canonical_wt);
    assert_eq!(response.cwd, canonical_wt);

    // If the context worktree is later removed from disk, fall back to identity.
    std::fs::remove_dir_all(&wt_dir).expect("remove worktree dir");
    let fallback = get_session_git_summary(&state, &id)
        .await
        .expect("fallback to identity summary");
    let fallback_summary = fallback.summary.expect("identity summary");
    assert!(!fallback_summary.is_worktree);
    assert_eq!(fallback_summary.branch, "main");
    assert_eq!(
        fallback.cwd,
        identity
            .canonicalize()
            .expect("canonical identity")
            .to_string_lossy()
    );
}

#[tokio::test]
async fn git_summary_reports_unknown_sessions_and_invalid_ids() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, _directory) = router_state(&lever, true).await;

    let unknown = get_session_git_summary(&state, &format!("arch_{}", uuid::Uuid::new_v4()))
        .await
        .expect_err("unknown id");
    assert!(unknown.message.contains("unknown session"));
    assert_eq!(unknown.status, axum::http::StatusCode::NOT_FOUND);
    assert!(get_session_git_summary(&state, "session-1").await.is_err());
}
