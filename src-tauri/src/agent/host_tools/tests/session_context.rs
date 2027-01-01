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
use tokio::sync::mpsc;

use super::verbs::text_of;
use crate::agent::events::EventSink;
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

fn record_session(db: &Db, id: &str, cwd: &Path, subagent: bool) {
    db.record_session(&crate::types::SessionInfo {
        session_id: id.to_string(),
        cwd: cwd.to_path_buf(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: subagent,
    })
    .expect("record session");
}

fn details_of(result: &crate::agent::tools::ToolResult) -> serde_json::Value {
    result.details.clone().expect("structured details")
}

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
    assert_eq!(
        db.session_execution_dir("s1").expect("execution read"),
        None,
        "session_execution_dirs is untouched"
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
    let facade = SessionContextFacade::for_test(db.clone(), data);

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
    let listed_details = details_of(&listed);
    let entries = listed_details["sessionWorktrees"]
        .as_array()
        .expect("actual worktree entries");
    assert!(entries.len() >= 2);
    assert!(entries.iter().any(|entry| entry["path"].as_str().is_some()));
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
    let chat_facade = SessionContextFacade::for_test(db.clone(), data.clone());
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
    let history = details_of(&result)["sessionHistory"].clone();
    assert_eq!(history["sessionId"], "s2");
    let rows = history["rows"].as_array().expect("actual transcript rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["messageKey"], "msg-3");
    assert_eq!(rows[0]["payload"], "{\"text\":\"msg-3\"}");
    assert!(history["hasMore"].as_bool().expect("hasMore"));
    assert!(history["nextCursor"].is_number());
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
    let history = details_of(&result)["sessionHistory"].clone();
    let rows = history["rows"].as_array().expect("actual transcript rows");
    assert_eq!(rows.len(), 3);
    let keys: Vec<&str> = rows
        .iter()
        .map(|row| row["messageKey"].as_str().expect("message key"))
        .collect();
    assert_eq!(keys, ["msg-7", "msg-8", "msg-9"]);
    assert!(history["hasMore"].as_bool().expect("hasMore"));
    assert_eq!(history["nextCursor"], rows[0]["id"]);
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
    let first_history = details_of(&first)["sessionHistory"].clone();
    let first_rows = first_history["rows"].as_array().expect("first page rows");
    assert_eq!(first_rows.len(), 3);
    assert_eq!(first_rows[0]["messageKey"], "msg-7");
    assert_eq!(first_rows[2]["messageKey"], "msg-9");
    assert_eq!(first_history["nextCursor"], first_rows[0]["id"]);
    assert!(first_history["hasMore"].as_bool().expect("hasMore"));

    let second = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "limit": 3, "before_id": first_history["nextCursor"] }),
    )
    .await
    .expect("second page");
    assert!(!second.is_error);
    let second_history = details_of(&second)["sessionHistory"].clone();
    let second_rows = second_history["rows"].as_array().expect("second page rows");
    assert_eq!(second_rows.len(), 3);
    assert_eq!(second_rows[0]["messageKey"], "msg-4");
    assert_eq!(second_rows[2]["messageKey"], "msg-6");
    assert_eq!(second_history["nextCursor"], second_rows[0]["id"]);
}

// ── save_session ──────────────────────────────────────────────────────────

#[tokio::test]
async fn get_session_history_start_windows_forward_and_reports_next_start() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-hist-start-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    record_session(&db, "s2", &identity, false);
    for i in 0..5 {
        db.record_message("s2", "agent-text", Some(&format!("msg-{i}")), "{}")
            .expect("record message");
    }
    let facade = SessionContextFacade::for_test(db.clone(), data);
    let result = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "start": 1, "limit": 2 }),
    )
    .await
    .expect("forward window");
    let history = details_of(&result)["sessionHistory"].clone();
    let rows = history["rows"].as_array().expect("window rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["messageKey"], "msg-1");
    assert_eq!(rows[1]["messageKey"], "msg-2");
    assert_eq!(history["nextStart"], 3);
    assert!(history["nextCursor"].is_null());
    assert!(history["hasMore"].as_bool().expect("hasMore"));
}

#[tokio::test]
async fn get_session_history_refuses_conflicting_paging_modes() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-hist-modes-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    record_session(&db, "s2", &identity, false);
    let facade = SessionContextFacade::for_test(db.clone(), data);
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "tail": 2, "before_id": 10 }),
    )
    .await
    .expect_err("conflicting modes must be refused");
    assert!(err.contains("choose one history mode"));
}

#[tokio::test]
async fn get_session_history_rejects_conflicting_aliases_and_invalid_cursors() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-hist-alias-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    record_session(&db, "s2", &identity, false);
    for i in 0..5 {
        db.record_message("s2", "agent-text", Some(&format!("msg-{i}")), "{}")
            .expect("record message");
    }
    let facade = SessionContextFacade::for_test(db.clone(), data);

    for params in [
        json!({ "session_id": "s2", "before_id": 10, "end": 11 }),
        json!({ "session_id": "s2", "end": 10, "before": 11 }),
        json!({ "session_id": "s2", "start": 1, "offset": 2 }),
        json!({ "session_id": "s2", "before_id": 0 }),
        json!({ "session_id": "s2", "end": -1 }),
    ] {
        let err = run_with_ctx(
            &facaded(&db, facade.clone()),
            Some("s1"),
            false,
            "get_session_history",
            params.clone(),
        )
        .await
        .expect_err("conflicting aliases and non-positive cursors must be refused");
        assert!(!err.is_empty(), "params: {params}");
    }
}

#[tokio::test]
async fn get_session_history_treats_null_aliases_as_absent() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-hist-null-alias-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    record_session(&db, "s2", &identity, false);
    for i in 0..5 {
        db.record_message("s2", "agent-text", Some(&format!("msg-{i}")), "{}")
            .expect("record message");
    }
    let facade = SessionContextFacade::for_test(db.clone(), data);

    let before = run_with_ctx(
        &facaded(&db, facade.clone()),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "before_id": null, "end": null, "before": 3, "limit": 2 }),
    )
    .await
    .expect("a null primary and first alias fall through to the remaining alias");
    let before_details = details_of(&before);
    let before_rows = before_details["sessionHistory"]["rows"]
        .as_array()
        .expect("before rows");
    assert_eq!(before_rows.len(), 2);
    assert_eq!(before_rows[0]["messageKey"], "msg-0");
    assert_eq!(before_rows[1]["messageKey"], "msg-1");

    let forward = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "start": null, "offset": 1, "limit": 2 }),
    )
    .await
    .expect("a null primary falls through to the remaining offset alias");
    let forward_details = details_of(&forward);
    let forward_rows = forward_details["sessionHistory"]["rows"]
        .as_array()
        .expect("forward rows");
    assert_eq!(forward_rows.len(), 2);
    assert_eq!(forward_rows[0]["messageKey"], "msg-1");
    assert_eq!(forward_rows[1]["messageKey"], "msg-2");
}

#[tokio::test]
async fn get_session_history_omits_continuation_metadata_on_terminal_pages() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-hist-terminal-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    record_session(&db, "s2", &identity, false);
    for i in 0..5 {
        db.record_message("s2", "agent-text", Some(&format!("msg-{i}")), "{}")
            .expect("record message");
    }
    let facade = SessionContextFacade::for_test(db.clone(), data);

    for params in [
        json!({ "session_id": "s2", "limit": 2, "before_id": 3 }),
        json!({ "session_id": "s2", "tail": 5 }),
        json!({ "session_id": "s2", "start": 3, "limit": 2 }),
    ] {
        let result = run_with_ctx(
            &facaded(&db, facade.clone()),
            Some("s1"),
            false,
            "get_session_history",
            params.clone(),
        )
        .await
        .expect("terminal page");
        let history = details_of(&result)["sessionHistory"].clone();
        assert_eq!(history["hasMore"], false, "params: {params}");
        assert!(
            history["nextCursor"].is_null(),
            "params: {params}, history: {history}"
        );
        assert!(
            history["nextStart"].is_null(),
            "params: {params}, history: {history}"
        );
    }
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
        .find_space(identity.to_str().unwrap())
        .expect("space read")
        .is_some());

    let event = rx.try_recv().expect("session-saved event");
    assert_eq!(event["event"], "session-saved");
    assert_eq!(event["payload"]["sessionId"], "space-sp");
    assert_eq!(
        event["payload"]["spacePath"].as_str(),
        Some(identity.to_string_lossy().as_ref())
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
