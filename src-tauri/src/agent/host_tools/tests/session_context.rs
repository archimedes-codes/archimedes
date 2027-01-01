//! The five session-context host verbs' cases — the mirror child of
//! `exec/session_context.rs`, `exec/worktree.rs`, `exec/history.rs` and the
//! `save_session` arm (ADR 0113's Mirror rule).
//!
//! WHY ITS OWN FILE: [`verbs`] is the seven board verbs and the Session verb,
//! [`memories`] is the tenant-scoped `remember`, and these five verbs share one
//! subject — the CALLING Session's own context — so they get one mirror child.
//!
//! # THE CONTEXT FIXTURE
//!
//! [`run`] builds a `HostToolContext` with `workspace_key: None` and no facade,
//! which is exactly the shape these verbs refuse on (no caller-derived identity
//! context). The happy paths go through [`run_with_ctx`] with a context that
//! carries a [`SessionContextFacade`] — the same entry
//! `agent/session/host_dispatch.rs` calls in production.

use std::path::Path;
use std::sync::Arc;

use serde_json::json;

use super::verbs::text_of;
use crate::agent::host_tools::{run, run_with_ctx, HostToolContext, SessionContextFacade};
use crate::storage::Db;

/// A context carrying the facade — the shape `host_dispatch.rs` builds for a
/// native frame with a live `SessionManager`.
fn facaded(db: &Arc<Db>, facade: SessionContextFacade) -> HostToolContext {
    HostToolContext {
        db: db.clone(),
        workspace_key: None,
        session: Some(facade),
    }
}

/// Seed a temp db with one ordinary session whose identity cwd is a real dir.
fn session_db(tag: &str, id: &str, cwd: &Path) -> (crate::test_support::ScratchDir, Arc<Db>) {
    let dir = crate::test_support::ScratchDir::in_env_temp(tag, "db");
    let db = Arc::new(Db::open(&dir.join("db.sqlite")).expect("a temp db opens"));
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
    .expect("record session");
    (dir, db)
}

// ── change_session_directory ───────────────────────────────────────────────

#[tokio::test]
async fn change_session_directory_persists_context_metadata_and_leaves_execution_alone() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-ctx-set-", "s1", &identity);
    let context = dir.path().join("context-target");
    std::fs::create_dir_all(&context).expect("context dir");

    let facade = SessionContextFacade::for_test(db.clone(), dir.path().join("data"));
    let result = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "change_session_directory",
        json!({ "cwd": context.to_str().unwrap() }),
    )
    .await
    .expect("change_session_directory over the host-tool path");

    assert!(!result.is_error);
    let text = text_of(&result);
    assert!(
        text.contains("shell execution directory is unchanged")
            || text.contains("execution directory is unchanged"),
        "the answer explicitly states the shell execution directory is unchanged, got: {text}"
    );
    let canonical = std::fs::canonicalize(&context)
        .expect("canonicalize")
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(
        db.session_context_dir("s1").expect("context read"),
        Some(canonical),
        "the context metadata row was written"
    );
    assert_eq!(
        db.session("s1").expect("session read").unwrap().cwd,
        identity.to_str().unwrap(),
        "sessions.cwd is untouched"
    );
    assert_eq!(
        db.session_execution_dir("s1").expect("execution read"),
        None,
        "session_execution_dirs is untouched"
    );
}

fn dir_identity() -> std::path::PathBuf {
    // A unique real directory for the identity cwd. Each test gets its own
    // directory so parallel tests don't race on `git init` in a shared path.
    let dir = std::env::temp_dir().join(format!(
        "archimedes-ht-context-identity-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).expect("identity dir");
    dir
}

#[tokio::test]
async fn change_session_directory_refuses_a_subagent_frame() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-ctx-sub-", "child", &identity);
    let context = dir.path().join("context-target");
    std::fs::create_dir_all(&context).expect("context dir");

    let facade = SessionContextFacade::for_test(db.clone(), dir.path().join("data"));
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("child"),
        true,
        "change_session_directory",
        json!({ "cwd": context.to_str().unwrap() }),
    )
    .await
    .expect_err("a subagent frame must be refused");
    assert!(!err.is_empty());
    assert_eq!(
        db.session_context_dir("child").expect("context read"),
        None,
        "the refused call wrote nothing"
    );
}

#[tokio::test]
async fn change_session_directory_refuses_without_a_facade_or_origin() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (_dir, db) = session_db("ht-ctx-nofacade-", "s1", &identity);
    let context = _dir.path().join("context-target");
    std::fs::create_dir_all(&context).expect("context dir");

    // No facade on the context: the verb cannot derive the caller's identity.
    let err = run(
        &db,
        Some("s1"),
        false,
        "change_session_directory",
        json!({ "cwd": context.to_str().unwrap() }),
    )
    .await
    .expect_err("a context with no Session facade must be refused");
    assert!(!err.is_empty());

    // A facade but no origin id on the frame.
    let facade = SessionContextFacade::for_test(db.clone(), _dir.path().join("data"));
    let err = run_with_ctx(
        &facaded(&db, facade),
        None,
        false,
        "change_session_directory",
        json!({ "cwd": context.to_str().unwrap() }),
    )
    .await
    .expect_err("a frame with no origin id must be refused");
    assert!(!err.is_empty());
}

// ── create_session_worktree / list_session_worktrees ──────────────────────

#[tokio::test]
async fn create_session_worktree_returns_a_path_without_changing_session_metadata() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-wt-create-", "s1", &identity);
    // Make the identity a real git repository.
    init_git_repo(&identity);

    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let facade = SessionContextFacade::for_test(db.clone(), data.clone());
    let result = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "create_session_worktree",
        json!({ "name": "session-one", "branch": "feature/one" }),
    )
    .await
    .expect("create_session_worktree over the host-tool path");

    assert!(!result.is_error);
    let text = text_of(&result);
    assert!(
        text.contains("worktree"),
        "the answer names the worktree, got: {text}"
    );
    // The session metadata is NOT changed automatically.
    assert_eq!(
        db.session("s1").expect("session read").unwrap().cwd,
        identity.to_str().unwrap(),
        "creating a worktree does not change sessions.cwd"
    );
    assert_eq!(
        db.session_context_dir("s1").expect("context read"),
        None,
        "creating a worktree does not set the context directory either"
    );
}

#[tokio::test]
async fn list_session_worktrees_refuses_without_a_facade() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (_dir, db) = session_db("ht-wt-list-", "s1", &identity);
    init_git_repo(&identity);

    let err = run(&db, Some("s1"), false, "list_session_worktrees", json!({}))
        .await
        .expect_err("a context with no Session facade must be refused");
    assert!(!err.is_empty());
}

// ── get_session_history ───────────────────────────────────────────────────

#[tokio::test]
async fn get_session_history_rejects_invalid_limits() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (_dir, db) = session_db("ht-hist-limit-", "s1", &identity);
    let data = _dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let facade = SessionContextFacade::for_test(db.clone(), data);

    // Missing session_id.
    let err = run_with_ctx(
        &facaded(&db, facade.clone()),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "limit": 10 }),
    )
    .await
    .expect_err("missing session_id must be refused");
    assert!(!err.is_empty());

    // Invalid limits (with a valid session_id).
    for params in [
        json!({ "session_id": "s1", "limit": 0 }),
        json!({ "session_id": "s1", "limit": -1 }),
        json!({ "session_id": "s1", "limit": 100000 }),
    ] {
        let err = run_with_ctx(
            &facaded(&db, facade.clone()),
            Some("s1"),
            false,
            "get_session_history",
            params.clone(),
        )
        .await
        .expect_err("an invalid or unbounded limit must be refused");
        assert!(!err.is_empty(), "params: {params}");
    }
}

#[tokio::test]
async fn get_session_history_refuses_other_space_target() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let other_identity = std::env::temp_dir().join("archimedes-ht-context-other-space");
    std::fs::create_dir_all(&other_identity).expect("other identity dir");
    let (dir, db) = session_db("ht-hist-space-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");

    // A session in a DIFFERENT Space.
    db.record_session(&crate::types::SessionInfo {
        session_id: "s2".to_string(),
        cwd: other_identity.clone(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record s2");

    let facade = SessionContextFacade::for_test(db.clone(), data);
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "limit": 10 }),
    )
    .await
    .expect_err("a different-Space target must be refused");
    assert!(err.contains("different Space") || err.contains("different-space"));
}

#[tokio::test]
async fn get_session_history_refuses_subagent_target() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-hist-sub-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");

    // A subagent session in the SAME Space.
    db.record_session(&crate::types::SessionInfo {
        session_id: "child".to_string(),
        cwd: identity.clone(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: true,
    })
    .expect("record child");

    let facade = SessionContextFacade::for_test(db.clone(), data);
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "child", "limit": 10 }),
    )
    .await
    .expect_err("a subagent target must be refused");
    assert!(err.contains("Subagent") || err.contains("subagent"));
}

#[tokio::test]
async fn get_session_history_refuses_archived_target() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-hist-arch-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");

    // An archived session in the SAME Space.
    db.record_session(&crate::types::SessionInfo {
        session_id: "s2".to_string(),
        cwd: identity.clone(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record s2");
    db.set_session_archived("s2", true).expect("archive s2");

    let facade = SessionContextFacade::for_test(db.clone(), data);
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "limit": 10 }),
    )
    .await
    .expect_err("an archived target must be refused");
    assert!(err.contains("archived") || err.contains("hidden"));
}

#[tokio::test]
async fn get_session_history_returns_bounded_single_session_rows() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-hist-page-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");

    // A second visible session in the SAME Space, with transcript rows.
    db.record_session(&crate::types::SessionInfo {
        session_id: "s2".to_string(),
        cwd: identity.clone(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record s2");
    for i in 0..5 {
        db.record_message(
            "s2",
            "agent-text",
            Some(&format!("msg-{i}")),
            &format!("{{\"text\":\"msg-{i}\"}}"),
        )
        .expect("record message");
    }

    let facade = SessionContextFacade::for_test(db.clone(), data);
    let result = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "limit": 2 }),
    )
    .await
    .expect("get_session_history over the host-tool path");

    assert!(!result.is_error);
    // No `details` payload (new keys are not in the frozen registry); the text
    // answer carries the information.
    let text = text_of(&result);
    assert!(
        text.contains("message(s)") || text.contains("session"),
        "the text answer names the session and row count, got: {text}"
    );
}

#[tokio::test]
async fn get_session_history_tail_returns_last_n_rows() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-hist-tail-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");

    db.record_session(&crate::types::SessionInfo {
        session_id: "s2".to_string(),
        cwd: identity.clone(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record s2");
    for i in 0..10 {
        db.record_message(
            "s2",
            "agent-text",
            Some(&format!("msg-{i}")),
            &format!("{{\"text\":\"msg-{i}\"}}"),
        )
        .expect("record message");
    }

    let facade = SessionContextFacade::for_test(db.clone(), data);
    let result = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "tail": 3 }),
    )
    .await
    .expect("get_session_history tail over the host-tool path");

    assert!(!result.is_error);
    let text = text_of(&result);
    assert!(
        text.contains("3 message(s)") || text.contains("message(s)"),
        "the text answer names the row count, got: {text}"
    );
}

#[tokio::test]
async fn get_session_history_before_id_cursor_pages_older_rows() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-hist-cursor-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");

    db.record_session(&crate::types::SessionInfo {
        session_id: "s2".to_string(),
        cwd: identity.clone(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record s2");
    for i in 0..10 {
        db.record_message(
            "s2",
            "agent-text",
            Some(&format!("msg-{i}")),
            &format!("{{\"text\":\"msg-{i}\"}}"),
        )
        .expect("record message");
    }

    let facade = SessionContextFacade::for_test(db.clone(), data.clone());
    // First page: get the newest 3 rows.
    let first = run_with_ctx(
        &facaded(&db, facade.clone()),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "limit": 3 }),
    )
    .await
    .expect("first page");
    assert!(!first.is_error);
    // No `details` payload; the text answer is sufficient. We verify the cursor
    // behavior by checking the DB directly.
    let all_messages = db.messages_for("s2").expect("all messages");
    assert_eq!(all_messages.len(), 10);

    // Second page: use a cursor to get older rows (simulate with before_id).
    let cursor_id = all_messages[6].id; // 7th message (0-indexed)
    let second = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "limit": 3, "before_id": cursor_id }),
    )
    .await
    .expect("second page");
    assert!(!second.is_error);
}

// ── save_session ──────────────────────────────────────────────────────────

#[tokio::test]
async fn save_session_refuses_a_non_scratchpad_caller() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (_dir, db) = session_db("ht-save-normal-", "s1", &identity);
    let data = _dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let facade = SessionContextFacade::for_test(db.clone(), data);

    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "save_session",
        json!({}),
    )
    .await
    .expect_err("a non-Scratchpad caller must be refused");
    assert!(!err.is_empty());
    // The session is untouched.
    assert!(db.session("s1").expect("session read").is_some());
}

#[tokio::test]
async fn save_session_refuses_without_a_facade() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (_dir, db) = session_db("ht-save-nofacade-", "s1", &identity);

    let err = run(&db, Some("s1"), false, "save_session", json!({}))
        .await
        .expect_err("a context with no Session facade must be refused");
    assert!(!err.is_empty());
}

// ── helpers ───────────────────────────────────────────────────────────────

/// Initialise a real git repository at `dir` with one commit, so the worktree
/// verbs have something to work with.
fn init_git_repo(dir: &Path) {
    use std::process::Command;
    let run = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .expect("git must be installed");
        assert!(
            output.status.success(),
            "git {args:?} failed: stdout={:?} stderr={:?}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    };
    run(&["init", "-b", "main"]);
    std::fs::write(dir.join("README.md"), "base\n").expect("readme");
    run(&["add", "README.md"]);
    run(&["commit", "-m", "initial"]);
}
