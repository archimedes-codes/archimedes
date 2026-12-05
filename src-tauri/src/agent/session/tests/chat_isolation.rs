//! The Chat tenant's cross-resume isolation (ADR 0133), and the guard pair that
//! makes it true.
//!
//! The two resume paths apply OPPOSITE overrides, so each one resuming the other's
//! Session is a full inversion of the tenant: the coding path would hand a Chat
//! Session `bash`, `write`, `edit` and `codemode` and register `chat-workspace/` as
//! a Space (the directory the Chat Session's `Sandboxed` reads were confined TO
//! becomes a Space root), and the Chat path would rewrite a real coding Session's
//! `cwd` into `chat-workspace/` - `establish_worker_session` writes the resume `cwd`
//! through `Db::record_session`, whose `ON CONFLICT` arm is `cwd = excluded.cwd` -
//! and narrow it to the Chat allowlist. One id is enough for either, which is why
//! neither direction is allowed to fall through.
//!
//! THE TWO TESTS A MARKER-ONLY GUARD COULD NOT PASS are the ones about a missing
//! marker. The marker row is written AFTER the Worker exists (`chat_session.rs`
//! states the order), so a crash between `establish_worker_session` and
//! `record_chat_session` leaves a genuine Chat Session with no `chat_sessions` row.
//! Read from the coding side, that row is a Chat Session that must stay hidden and
//! unresumable, and its `cwd` is the only evidence left; read from the Chat side it
//! is a Chat Session that must STILL resume as Chat. Both directions therefore take
//! the `cwd` as a second marker, exactly as `mail_session.rs` does for its two.
//!
//! WHY A CHILD FILE: `tests/mod.rs` is ledgered at 3326 code lines with one line of
//! slack (ADR 0112's ratchet), so these pins land as ADR 0113's mirror child - the
//! shape `file_policy.rs` and `parent_link.rs` beside this file already use.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use super::{build_worker_manager, native_test_catalog, temp_config_dir, SessionManager};
use crate::agent::EventSink;
use crate::storage::Db;
use crate::test_support::ScratchDir;
use crate::types::SessionInfo;

/// A no-op sink - nothing here asserts on emitted frames; the load-bearing
/// observations are the `sessions` row's `cwd`, the `spaces` table, and the refusal.
struct NoopSink;

impl EventSink for NoopSink {
    fn emit(&self, _event: &str, _payload: Value) {}
}

/// The Chat fixture: `build_worker_manager` (the `tests/mod.rs` helper - a real
/// `Db`, the `fake_worker` factory, the `fake/m1` catalog) plus ONE thing, the app
/// data dir the Chat tenant joins `chat-workspace/` onto.
///
/// The late-wire is the same write `SessionManagerBuilder::with_chat_workspace`
/// performs for `lib.rs`, and it deliberately does NOT create `chat-workspace/` -
/// the start path must be what creates it, or a start path that never called
/// `create_dir_all` would stay green.
struct ChatEnv {
    /// The fixture root (the config dir + `archimedes.db`). Declared FIRST so it
    /// drops LAST - the `Db`'s SQLite file lives inside it.
    _dir: ScratchDir,
    /// The stand-in app data dir; the workspace lives inside it.
    app_data: ScratchDir,
    manager: Arc<SessionManager>,
    db: Arc<Db>,
    sink: Arc<dyn EventSink>,
}

fn chat_env() -> ChatEnv {
    let dir = temp_config_dir();
    let app_data = ScratchDir::in_env_temp("chat-session-", "appdata");
    let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
    let (manager, _wm, db) = build_worker_manager(&dir, native_test_catalog(), &sink);
    manager.attach_chat_workspace(app_data.path().to_path_buf());
    ChatEnv {
        _dir: dir,
        app_data,
        manager,
        db,
        sink,
    }
}

/// A stored row with a chosen `cwd` and NO tenant marker - the shape a crash
/// between the Worker start and the marker write leaves behind.
fn seed_row(env: &ChatEnv, id: &str, cwd: PathBuf) {
    env.db
        .record_session(&SessionInfo {
            session_id: id.to_string(),
            cwd,
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("the seeded row writes");
}

/// The coding resume refuses a Chat Session, and refuses it BEFORE anything is
/// written: `chat-workspace/` must not become a Space, and the Chat row's `cwd`
/// must survive.
#[tokio::test]
async fn coding_resume_refuses_a_chat_session() {
    let env = chat_env();
    let space_dir = ScratchDir::in_env_temp("chat-session-", "space");

    let chat = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("start_chat_session");
    let coding = env
        .manager
        .start_session(space_dir.path().to_path_buf(), &env.sink)
        .await
        .expect("start_session");
    env.manager.close_session(&chat.session_id).await.unwrap();
    env.manager.close_session(&coding.session_id).await.unwrap();

    let err = env
        .manager
        .resume_session(&chat.session_id, space_dir.path().to_path_buf(), &env.sink)
        .await
        .expect_err("a Chat Session must not resume with the coding toolset");
    let message = err.to_string();
    assert!(
        message.contains(&chat.session_id),
        "the refusal names the id it refused: {message}"
    );
    assert!(
        message.contains("Chat Session"),
        "the refusal says which tenant the id belongs to: {message}"
    );

    // The coding resume registers the Space it resumes INTO, so the assertion is
    // specifically that the chat workspace is NOT among them.
    let workspace = std::fs::canonicalize(env.app_data.path().join("chat-workspace")).unwrap();
    let spaces = env.db.list_spaces().unwrap();
    assert!(
        spaces
            .iter()
            .all(|row| Path::new(&row.path) != workspace.as_path()),
        "the refused resume must not register the chat workspace as a Space: {spaces:?}"
    );
    assert_eq!(
        env.db
            .session(&chat.session_id)
            .unwrap()
            .expect("the chat row survives")
            .cwd,
        workspace.display().to_string(),
        "a refused coding resume must not move the Chat Session's cwd"
    );

    // The guard is not a blanket refusal: the ordinary coding resume still works.
    let resumed = env
        .manager
        .resume_session(
            &coding.session_id,
            space_dir.path().to_path_buf(),
            &env.sink,
        )
        .await
        .expect("a coding Session still resumes through the coding path");
    assert_eq!(resumed.session_id, coding.session_id);

    let _ = env.manager.close_session(&chat.session_id).await;
    let _ = env.manager.close_session(&coding.session_id).await;
}

/// The coding path ALSO refuses a Chat Session whose marker never landed - the
/// `cwd` backstop, and the reason the guard cannot read `chat_sessions` alone. A
/// Chat Session the coding path can resume is a Chat Session with `bash`.
#[tokio::test]
async fn coding_resume_refuses_an_unmarked_chat_session_by_its_cwd() {
    let env = chat_env();
    let space_dir = ScratchDir::in_env_temp("chat-session-", "space");

    // Create the workspace the way the start path does, then seed a row that IS in
    // it and carries NO marker.
    let chat = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("start_chat_session creates and canonicalizes the workspace");
    let workspace = chat.cwd.clone();
    env.manager.close_session(&chat.session_id).await.unwrap();
    seed_row(&env, "unmarked_chat_row", workspace.clone());

    assert!(
        !env.db
            .chat_session_ids()
            .unwrap()
            .contains("unmarked_chat_row"),
        "the fixture must model the crash window, not the normal path"
    );

    let err = env
        .manager
        .resume_session(
            "unmarked_chat_row",
            space_dir.path().to_path_buf(),
            &env.sink,
        )
        .await
        .expect_err("a chat-workspace row with no marker must not resume as coding");
    assert!(
        err.to_string().contains("unmarked_chat_row"),
        "the refusal names the id: {err}"
    );
    assert_eq!(
        env.db
            .session("unmarked_chat_row")
            .unwrap()
            .expect("the row survives")
            .cwd,
        workspace.display().to_string(),
        "the refused resume wrote nothing"
    );
}

/// The mirror direction: the Chat resume refuses a coding Session, and the coding
/// row's `cwd` survives the refusal (the `record_session` clobber the guard exists
/// to prevent). A row carrying NEITHER marker is refused too - the guard accepts
/// either marker, not any row.
#[tokio::test]
async fn chat_resume_refuses_a_coding_session() {
    let env = chat_env();
    let space_dir = ScratchDir::in_env_temp("chat-session-", "space");

    let coding = env
        .manager
        .start_session(space_dir.path().to_path_buf(), &env.sink)
        .await
        .expect("start_session");
    env.manager.close_session(&coding.session_id).await.unwrap();

    let err = env
        .manager
        .resume_chat_session(&coding.session_id, &env.sink)
        .await
        .expect_err("a coding Session must not resume in the chat workspace");
    assert!(
        err.to_string().contains(&coding.session_id),
        "the refusal names the id it refused: {err}"
    );
    assert_eq!(
        env.db
            .session(&coding.session_id)
            .unwrap()
            .expect("the coding row survives")
            .cwd,
        std::fs::canonicalize(space_dir.path())
            .unwrap()
            .display()
            .to_string(),
        "a refused Chat resume must not move the coding Session's cwd"
    );

    // A row that belongs to NO tenant is refused as well.
    let nowhere = ScratchDir::in_env_temp("chat-session-", "nowhere");
    seed_row(&env, "unmarked_coding_row", nowhere.path().to_path_buf());
    assert!(env
        .manager
        .resume_chat_session("unmarked_coding_row", &env.sink)
        .await
        .expect_err("a row with neither marker is not a Chat Session")
        .to_string()
        .contains("unmarked_coding_row"));
}

/// Guard B's other half: a Chat Session with NO `chat_sessions` row but a stored
/// `cwd` that IS the chat workspace still resumes as Chat. This is the
/// `mail_workspace_cwd_hides_a_session_whose_sidecar_marker_was_never_written`
/// property read from the resume side, and it is the reason
/// `assert_is_chat_session` accepts either marker rather than only the table.
#[tokio::test]
async fn chat_resume_accepts_a_chat_session_with_no_marker_row_but_a_chat_cwd() {
    let env = chat_env();

    // The workspace has to EXIST for a Chat row to carry its cwd, and the start
    // path is what creates it.
    let chat = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("start_chat_session creates the workspace");
    let workspace = chat.cwd.clone();
    env.manager.close_session(&chat.session_id).await.unwrap();

    // The crash-window row: the `cwd` the start path would have written, no marker.
    seed_row(&env, "unmarked_chat_row", workspace.clone());
    assert!(
        !env.db
            .chat_session_ids()
            .unwrap()
            .contains("unmarked_chat_row"),
        "the premise: the marker write is the thing that never landed"
    );

    let resumed = env
        .manager
        .resume_chat_session("unmarked_chat_row", &env.sink)
        .await
        .expect("the chat-workspace cwd is the second marker - the session resumes as Chat");
    assert_eq!(resumed.session_id, "unmarked_chat_row");
    assert_eq!(
        resumed.cwd, workspace,
        "and it resumes in the chat workspace, not somewhere else"
    );
    assert!(
        env.db.list_spaces().unwrap().is_empty(),
        "resuming a Chat session must never register the chat workspace as a Space"
    );

    let _ = env.manager.close_session("unmarked_chat_row").await;
}
