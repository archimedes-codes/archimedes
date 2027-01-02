//! The session-context and worktree host verbs' cases, plus the `save_session`
//! arm (ADR 0113's Mirror rule). The `get_session_history` cases live in
//! [`session_history`].
//!
//! WHY ITS OWN FILE: [`verbs`] is the seven board verbs and the Session verb,
//! [`memories`] is the tenant-scoped `remember`, and these verbs share one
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
use tokio::sync::mpsc;

use super::session_fixture::{
    details_of, dir_identity, facade_for_test, facaded, record_session, session_db,
};
use super::verbs::text_of;
use crate::agent::events::EventSink;
use crate::agent::host_tools::{run, run_with_ctx, SessionContextFacade};

struct RecordingSink {
    tx: mpsc::UnboundedSender<serde_json::Value>,
}

impl EventSink for RecordingSink {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        self.tx
            .send(json!({ "event": event, "payload": payload }))
            .expect("record emitted event");
    }
}

// ── change_session_directory ───────────────────────────────────────────────

#[tokio::test]
async fn change_session_directory_persists_context_metadata_and_leaves_execution_alone() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-ctx-set-", "s1", &identity);
    let context = dir.path().join("context-target");
    std::fs::create_dir_all(&context).expect("context dir");
    let noncanonical = dir.path().join(".").join("context-target");

    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecordingSink { tx });
    let facade = SessionContextFacade {
        app_data_dir: Some(dir.path().join("data")),
        sink: Some(sink),
        manager: None,
        mail_workspace_cwd_keys: None,
    };
    let result = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "change_session_directory",
        json!({ "cwd": noncanonical.to_str().unwrap() }),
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
        Some(canonical.clone()),
        "the context metadata row was written"
    );
    assert!(
        text.contains(&canonical),
        "the response uses the canonical path: {text}"
    );
    let event = rx.try_recv().expect("context-directory event");
    assert_eq!(event["event"], "session-context-directory");
    assert_eq!(event["payload"]["sessionId"], "s1");
    assert_eq!(event["payload"]["cwd"], canonical);
    assert!(rx.try_recv().is_err(), "the verb emits exactly one event");
    assert_eq!(
        db.session("s1").expect("session read").unwrap().cwd,
        identity.to_str().unwrap(),
        "sessions.cwd is untouched"
    );
}

#[tokio::test]
async fn change_session_directory_refuses_a_regular_file_without_an_event() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-ctx-file-", "s1", &identity);
    let file = dir.path().join("context-file");
    std::fs::write(&file, "not a directory").expect("regular file");
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecordingSink { tx });
    let facade = SessionContextFacade {
        app_data_dir: Some(dir.path().join("data")),
        sink: Some(sink),
        manager: None,
        mail_workspace_cwd_keys: None,
    };

    run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "change_session_directory",
        json!({ "cwd": file.to_str().unwrap() }),
    )
    .await
    .expect_err("a regular file must be refused");

    assert_eq!(db.session_context_dir("s1").expect("context read"), None);
    assert!(rx.try_recv().is_err(), "the refused write emits no event");
}

#[tokio::test]
async fn change_session_directory_refuses_a_subagent_frame() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-ctx-sub-", "child", &identity);
    let context = dir.path().join("context-target");
    std::fs::create_dir_all(&context).expect("context dir");

    let facade = facade_for_test(dir.path().join("data"));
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
    let facade = facade_for_test(_dir.path().join("data"));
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
async fn space_scratchpad_can_use_context_and_worktree_operations() {
    let identity = dir_identity();
    init_git_repo(&identity);
    let (dir, db) = session_db("ht-ctx-space-scratchpad-", "space-sp", &identity);
    // Scratchpad startup skips the Space upsert, so a valid Space Scratchpad
    // need not have a `spaces` row. Do not add one here: this is the production
    // shape the access change must support.
    db.record_scratchpad_session("space-sp", identity.to_str().unwrap())
        .expect("mark Space Scratchpad");
    let context = dir.path().join("context-target");
    std::fs::create_dir_all(&context).expect("context dir");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let facade = facade_for_test(data);

    let changed = run_with_ctx(
        &facaded(&db, facade.clone()),
        Some("space-sp"),
        false,
        "change_session_directory",
        json!({ "cwd": context.to_str().unwrap() }),
    )
    .await
    .expect("a Space Scratchpad may set context metadata");
    assert!(!changed.is_error);
    assert!(db
        .session_context_dir("space-sp")
        .expect("context read")
        .is_some());

    let created = run_with_ctx(
        &facaded(&db, facade.clone()),
        Some("space-sp"),
        false,
        "create_session_worktree",
        json!({ "name": "from-scratchpad", "branch": "feature/scratchpad" }),
    )
    .await
    .expect("a Space Scratchpad may create a worktree");
    let worktree = details_of(&created)["sessionWorktree"].clone();
    assert_eq!(worktree["sessionId"], "space-sp");
    assert_eq!(worktree["branch"], "feature/scratchpad");
    assert!(worktree["cwd"].is_string());

    let listed = run_with_ctx(
        &facaded(&db, facade),
        Some("space-sp"),
        false,
        "list_session_worktrees",
        json!({}),
    )
    .await
    .expect("a Space Scratchpad may list worktrees");
    assert!(!listed.is_error);
    let listed_details = details_of(&listed);
    let entries = listed_details["sessionWorktrees"]
        .as_array()
        .expect("actual worktree entries");
    assert!(entries.len() >= 2);
    let first_path = entries[0]["path"]
        .as_str()
        .expect("worktree path in details");
    let listed_text = text_of(&listed);
    assert!(
        listed_text.contains(first_path),
        "model content must include the returned path, got: {listed_text}"
    );
    assert!(
        listed_text.contains("detached"),
        "model content: {listed_text}"
    );
}

#[tokio::test]
async fn narrowed_tenants_are_refused_by_context_and_worktree_operations() {
    let identity = dir_identity();
    init_git_repo(&identity);
    let (dir, db) = session_db("ht-ctx-narrowed-", "chat", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let context = dir.path().join("context-target");
    std::fs::create_dir_all(&context).expect("context dir");

    db.record_chat_session("chat").expect("mark Chat");
    let chat_facade = facade_for_test(data.clone());
    for (tool, params) in [
        (
            "change_session_directory",
            json!({ "cwd": context.to_str().unwrap() }),
        ),
        (
            "create_session_worktree",
            json!({ "name": "chat", "branch": "feature/chat" }),
        ),
        ("list_session_worktrees", json!({})),
    ] {
        let err = run_with_ctx(
            &facaded(&db, chat_facade.clone()),
            Some("chat"),
            false,
            tool,
            params,
        )
        .await
        .expect_err("Chat callers remain narrowed");
        assert!(err.contains("narrowed") || err.contains("Chat"));
    }

    record_session(&db, "assistant", &identity, false);
    db.record_task_assistant_session("assistant", identity.to_str().unwrap())
        .expect("mark Task Assistant");
    let err = run_with_ctx(
        &facaded(&db, chat_facade.clone()),
        Some("assistant"),
        false,
        "list_session_worktrees",
        json!({}),
    )
    .await
    .expect_err("Task Assistant callers remain narrowed");
    assert!(!err.is_empty());

    record_session(&db, "mail", &identity, false);
    let mail_workspace = data.join("mail-workspace");
    std::fs::create_dir_all(&mail_workspace).expect("mail workspace");
    record_session(&db, "mail", &mail_workspace, false);
    let facade = SessionContextFacade {
        app_data_dir: Some(data.clone()),
        sink: None,
        manager: None,
        mail_workspace_cwd_keys: Some(vec![mail_workspace.to_string_lossy().to_string()]),
    };
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("mail"),
        false,
        "list_session_worktrees",
        json!({}),
    )
    .await
    .expect_err("Mail workspace callers remain narrowed");
    assert!(!err.is_empty());

    record_session(&db, "child", &identity, true);
    let err = run_with_ctx(
        &facaded(&db, chat_facade),
        Some("child"),
        true,
        "list_session_worktrees",
        json!({}),
    )
    .await
    .expect_err("true subagent frames remain refused");
    assert!(err.contains("Subagent"));
}

#[tokio::test]
async fn scratchpad_marker_without_workspace_evidence_is_refused() {
    let identity = dir_identity();
    init_git_repo(&identity);
    let (_dir, db) = session_db("ht-ctx-ambiguous-scratchpad-", "unknown-sp", &identity);
    db.record_scratchpad_session("unknown-sp", identity.to_str().unwrap())
        .expect("mark an ambiguous Scratchpad");

    let facade = SessionContextFacade {
        app_data_dir: None,
        sink: None,
        manager: None,
        mail_workspace_cwd_keys: None,
    };
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("unknown-sp"),
        false,
        "list_session_worktrees",
        json!({}),
    )
    .await
    .expect_err("an unverifiable Scratchpad must not be treated as a Space Scratchpad");
    assert!(err.contains("ambiguous") || err.contains("unverifiable"));
}

#[tokio::test]
async fn chat_scratchpad_is_not_treated_as_a_space_scratchpad() {
    let identity = dir_identity();
    init_git_repo(&identity);
    let (dir, db) = session_db("ht-ctx-chat-scratchpad-", "chat-sp", &identity);
    let data = dir.path().join("data");
    let chat_workspace = data.join("chat-workspace");
    std::fs::create_dir_all(&chat_workspace).expect("chat workspace");
    record_session(&db, "chat-sp", &chat_workspace, false);
    db.record_scratchpad_session("chat-sp", chat_workspace.to_str().unwrap())
        .expect("mark Chat Scratchpad");
    let facade = SessionContextFacade {
        app_data_dir: Some(data),
        sink: None,
        manager: None,
        mail_workspace_cwd_keys: None,
    };
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("chat-sp"),
        false,
        "list_session_worktrees",
        json!({}),
    )
    .await
    .expect_err("a Scratchpad marker without a registered Space is not enough");
    assert!(!err.is_empty());
}

#[tokio::test]
async fn chat_scratchpad_is_refused_even_when_its_marker_path_is_registered() {
    let identity = dir_identity();
    init_git_repo(&identity);
    let (dir, db) = session_db("ht-ctx-chat-scratchpad-registered-", "chat-sp", &identity);
    let data = dir.path().join("data");
    let chat_workspace = data.join("chat-workspace");
    std::fs::create_dir_all(&chat_workspace).expect("chat workspace");
    record_session(&db, "chat-sp", &chat_workspace, false);
    db.upsert_space(chat_workspace.to_str().unwrap(), true)
        .expect("a misleading registered path does not make this a Space Scratchpad");
    db.record_scratchpad_session("chat-sp", chat_workspace.to_str().unwrap())
        .expect("mark Chat Scratchpad");
    let facade = SessionContextFacade {
        app_data_dir: Some(data),
        sink: None,
        manager: None,
        mail_workspace_cwd_keys: None,
    };
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("chat-sp"),
        false,
        "list_session_worktrees",
        json!({}),
    )
    .await
    .expect_err("Chat workspace evidence wins over marker evidence");
    assert!(!err.is_empty());
}

#[tokio::test]
async fn create_session_worktree_updates_context_directory_and_emits_event() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-wt-create-", "s1", &identity);
    // Make the identity a real git repository.
    init_git_repo(&identity);

    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecordingSink { tx });
    let facade = SessionContextFacade {
        app_data_dir: Some(data.clone()),
        sink: Some(sink),
        manager: None,
        mail_workspace_cwd_keys: None,
    };
    let result = run_with_ctx(
        &facaded(&db, facade.clone()),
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
    let worktree_cwd = details_of(&result)["sessionWorktree"]["cwd"]
        .as_str()
        .expect("worktree cwd in details")
        .to_string();
    let canonical = std::fs::canonicalize(&worktree_cwd)
        .expect("canonical worktree path")
        .to_string_lossy()
        .into_owned();
    // sessions.cwd stays untouched; the metadata-only context directory updates automatically.
    assert_eq!(
        db.session("s1").expect("session read").unwrap().cwd,
        identity.to_str().unwrap(),
        "creating a worktree does not change sessions.cwd"
    );
    assert_eq!(
        db.session_context_dir("s1").expect("context read"),
        Some(canonical.clone()),
        "creating a worktree updates the session context directory"
    );
    let event = rx.try_recv().expect("context-directory event");
    assert_eq!(event["event"], "session-context-directory");
    assert_eq!(event["payload"]["sessionId"], "s1");
    assert_eq!(event["payload"]["cwd"], canonical);
    assert!(rx.try_recv().is_err(), "exactly one context event emitted");

    // Reusing the same worktree after switching context back also updates context & emits.
    db.clear_session_context_dir("s1").expect("clear context");
    let reused = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "create_session_worktree",
        json!({ "name": "session-one", "branch": "feature/one" }),
    )
    .await
    .expect("reuse worktree");
    assert_eq!(details_of(&reused)["sessionWorktree"]["created"], false);
    assert_eq!(
        db.session_context_dir("s1")
            .expect("context read after reuse"),
        Some(canonical.clone())
    );
    let reuse_event = rx.try_recv().expect("reuse context-directory event");
    assert_eq!(reuse_event["event"], "session-context-directory");
    assert_eq!(reuse_event["payload"]["sessionId"], "s1");
    assert_eq!(reuse_event["payload"]["cwd"], canonical);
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

#[tokio::test]
async fn save_session_refuses_loaded_subagent_row_even_with_an_ordinary_frame() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-save-loaded-sub-", "child-row", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    record_session(&db, "child-row", &identity, true);
    db.record_scratchpad_session("child-row", identity.to_str().unwrap())
        .expect("mark Scratchpad to reach the loaded-row guard");

    let mut manager = crate::agent::session::SessionManager::new(dir.path().to_path_buf());
    manager.attach_db(db.clone());
    manager.set_app_data_dir(data.clone());
    manager.attach_chat_workspace(data.clone());
    let facade = SessionContextFacade {
        app_data_dir: Some(data),
        sink: None,
        manager: Some(Arc::new(manager)),
        mail_workspace_cwd_keys: None,
    };

    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("child-row"),
        false,
        "save_session",
        json!({}),
    )
    .await
    .expect_err("the persisted row must refuse even when the frame says ordinary");
    assert!(
        err.contains("Subagent") || err.contains("subagent"),
        "{err}"
    );
}

#[tokio::test]
async fn save_session_promotes_only_a_space_scratchpad_and_emits_once() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-save-promote-", "space-sp", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    db.record_scratchpad_session("space-sp", identity.to_str().unwrap())
        .expect("mark Space Scratchpad");
    // `space_key` canonicalizes on write; on Windows and symlinked macOS temp
    // dirs that stored key differs from the raw fixture path.
    let expected_space = std::fs::canonicalize(identity.path())
        .expect("canonical identity")
        .display()
        .to_string();

    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecordingSink { tx });
    let mut manager = crate::agent::session::SessionManager::new(dir.path().to_path_buf());
    manager.attach_db(db.clone());
    manager.set_sink(sink.clone());
    manager.set_app_data_dir(data.clone());
    manager.attach_chat_workspace(data.clone());
    let manager = Arc::new(manager);
    let facade = SessionContextFacade {
        app_data_dir: Some(data.clone()),
        sink: Some(sink.clone()),
        manager: Some(manager.clone()),
        mail_workspace_cwd_keys: None,
    };

    let result = run_with_ctx(
        &facaded(&db, facade.clone()),
        Some("space-sp"),
        false,
        "save_session",
        json!({}),
    )
    .await
    .expect("a verified Space Scratchpad can be saved");
    assert!(!result.is_error);
    assert!(db
        .scratchpad_session_space("space-sp")
        .expect("marker read")
        .is_none());
    assert!(db
        .find_space(&expected_space)
        .expect("space read")
        .is_some());

    let event = rx.try_recv().expect("session-saved event");
    assert_eq!(event["event"], "session-saved");
    assert_eq!(event["payload"]["sessionId"], "space-sp");
    assert_eq!(
        event["payload"]["spacePath"].as_str(),
        Some(expected_space.as_str())
    );
    assert!(rx.try_recv().is_err(), "promotion emits exactly one event");

    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("space-sp"),
        false,
        "save_session",
        json!({}),
    )
    .await
    .expect_err("an already promoted session is not a Scratchpad again");
    assert!(err.contains("not a Space Scratchpad"));
}

#[tokio::test]
async fn save_session_refuses_chat_scratchpad_without_promoting_it() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-save-chat-", "chat-sp", &identity);
    let data = dir.path().join("data");
    let chat_workspace = data.join("chat-workspace");
    std::fs::create_dir_all(&chat_workspace).expect("chat workspace");
    record_session(&db, "chat-sp", &chat_workspace, false);
    db.record_scratchpad_session("chat-sp", chat_workspace.to_str().unwrap())
        .expect("mark Chat Scratchpad");
    let mut manager = crate::agent::session::SessionManager::new(dir.path().to_path_buf());
    manager.attach_db(db.clone());
    manager.set_app_data_dir(data.clone());
    manager.attach_chat_workspace(data.clone());
    let facade = SessionContextFacade {
        app_data_dir: Some(data),
        sink: None,
        manager: Some(Arc::new(manager)),
        mail_workspace_cwd_keys: None,
    };

    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("chat-sp"),
        false,
        "save_session",
        json!({}),
    )
    .await
    .expect_err("Chat Scratchpad uses its own promotion lifecycle");
    assert!(err.contains("Chat"));
    assert!(db
        .scratchpad_session_space("chat-sp")
        .expect("marker read")
        .is_some());
}

#[tokio::test]
async fn save_session_refuses_a_non_scratchpad_caller() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (_dir, db) = session_db("ht-save-normal-", "s1", &identity);
    let data = _dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let facade = facade_for_test(data);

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
