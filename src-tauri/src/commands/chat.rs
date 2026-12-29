//! Chat Client Mode session lifecycle IPC commands.
//!
//! The third narrowed session tenant (ADR 0135) beside the Task Assistant sidecar
//! above and the Mail sidecar it was modelled on (both in `mail/ai.rs`, deleted with the
//! email surface), and it reaches its tenant through the
//! SAME managed `SessionManager` those two do. What differs is only what the wire
//! carries: a Chat Session owns its cwd (`<app_data_dir>/chat-workspace/`), so
//! neither session command takes a path — the tenant decides where it runs, and the
//! IPC layer has no say. `chat_app_data_dir` is `pub(crate)` to `agent::session`
//! for exactly that reason.
//!
//! The error type is chosen by the WIRE, not by convenience, and the rule is the one
//! `task_assistant.rs` states: a session command's failure is a `SessionError`
//! (the frontend's session-start path renders it), while the list command is a
//! history read and answers with `HistoryError` like every other history row.

use std::sync::Arc;

use tauri::State;

use crate::agent::errors::HistoryError;
use crate::agent::{EventSink, SessionError, SessionInfo, SessionManager};
use crate::lever::remote::controller::ActiveTargetState;
use crate::storage::{ChatSessionRecord, Db};

pub(crate) async fn chat_start_session_inner(
    sessions: &SessionManager,
    sink: &Arc<dyn EventSink>,
) -> Result<SessionInfo, SessionError> {
    sessions.start_chat_session(sink).await
}

pub(crate) async fn chat_resume_session_inner(
    sessions: &SessionManager,
    sink: &Arc<dyn EventSink>,
    session_id: &str,
) -> Result<SessionInfo, SessionError> {
    sessions.resume_chat_session(session_id, sink).await
}

pub(crate) fn chat_list_sessions_inner(db: &Db) -> Result<Vec<ChatSessionRecord>, HistoryError> {
    db.list_chat_sessions().map_err(HistoryError::from)
}

pub(crate) async fn chat_ensure_scratchpad_session_inner(
    sessions: &SessionManager,
    sink: &Arc<dyn EventSink>,
) -> Result<SessionInfo, SessionError> {
    sessions.start_chat_scratchpad_session(sink).await
}

pub(crate) async fn chat_promote_scratchpad_session_inner(
    sessions: &SessionManager,
    session_id: &str,
) -> Result<(), SessionError> {
    sessions.promote_chat_scratchpad_session(session_id).await
}

#[tauri::command]
pub async fn chat_start_session(
    sink: State<'_, Arc<dyn EventSink>>,
    sessions: State<'_, Arc<SessionManager>>,
    active: State<'_, Arc<ActiveTargetState>>,
) -> Result<SessionInfo, SessionError> {
    active
        .ensure_local("chat_start_session")
        .map_err(SessionError::Io)?;
    chat_start_session_inner(sessions.inner(), sink.inner()).await
}

#[tauri::command]
pub async fn chat_resume_session(
    sink: State<'_, Arc<dyn EventSink>>,
    sessions: State<'_, Arc<SessionManager>>,
    session_id: String,
) -> Result<SessionInfo, SessionError> {
    chat_resume_session_inner(sessions.inner(), sink.inner(), &session_id).await
}

#[tauri::command]
pub async fn chat_list_sessions(
    db: State<'_, Arc<Db>>,
) -> Result<Vec<ChatSessionRecord>, HistoryError> {
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || chat_list_sessions_inner(&db))
        .await
        .map_err(|e| HistoryError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn chat_ensure_scratchpad_session(
    sink: State<'_, Arc<dyn EventSink>>,
    sessions: State<'_, Arc<SessionManager>>,
    active: State<'_, Arc<ActiveTargetState>>,
) -> Result<SessionInfo, SessionError> {
    active
        .ensure_local("chat_ensure_scratchpad_session")
        .map_err(SessionError::Io)?;
    chat_ensure_scratchpad_session_inner(sessions.inner(), sink.inner()).await
}

#[tauri::command]
pub async fn chat_promote_scratchpad_session(
    sessions: State<'_, Arc<SessionManager>>,
    session_id: String,
) -> Result<(), SessionError> {
    chat_promote_scratchpad_session_inner(sessions.inner(), &session_id).await
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::Arc;

    use serde_json::Value;
    use tempfile::TempDir;

    use super::*;
    use crate::agent::harness::{Model, ModelCatalog};
    use crate::agent::worker::client::{WorkerError, WorkerHandle};
    use crate::agent::worker::manager::{WorkerFactory, WorkerManager};
    use crate::commands::history::session_recency_rows_filtered;
    use crate::types::SessionInfo;

    struct NoopSink;
    impl EventSink for NoopSink {
        fn emit(&self, _event: &str, _payload: Value) {}
    }

    struct FixtureFactory;
    impl WorkerFactory for FixtureFactory {
        fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
            let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .expect("repo root")
                .join("target/debug/fake_worker");
            WorkerHandle::spawn(&path)
        }
    }

    /// The single `fake/m1` catalog the other command fixtures use (`base_url`
    /// `http://fake` never resolves, so the best-effort metadata refresh degrades to
    /// the static entry and no test here can reach the network).
    fn chat_test_catalog() -> ModelCatalog {
        ModelCatalog {
            models: vec![Model {
                id: "m1".into(),
                provider: "fake".into(),
                base_url: "http://fake".into(),
                api_key: "sk-test".into(),
                context_window: 128_000,
                max_output_tokens: None,
                cost_per_mtok_in: 0.0,
                cost_per_mtok_out: 0.0,
                supports_tools: true,
                supports_thinking: false,
                thinking_levels: vec![],
                api: Some("openai-completions".into()),
            }],
            default_model: Some("fake/m1".into()),
            compaction: crate::agent::harness::catalog::CompactionConfig::default(),
        }
    }

    struct ChatEnv {
        /// Declared FIRST so it drops LAST — the `Db`'s file lives inside it.
        _dir: TempDir,
        sm: Arc<SessionManager>,
        db: Arc<Db>,
        sink: Arc<dyn EventSink>,
    }

    /// A `SessionManager` wired the way `lib.rs` wires production: the `Db`, the
    /// catalog, the `fake_worker` factory, and the app data dir the Chat tenant joins
    /// `chat-workspace/` onto. The workspace itself is NOT pre-created — the start
    /// path must be what creates it.
    fn chat_env() -> ChatEnv {
        let dir = TempDir::new().expect("tempdir");
        let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).unwrap());
        let sink: Arc<dyn EventSink> = Arc::new(NoopSink);

        let mut sm = SessionManager::new(dir.path().to_path_buf());
        sm.attach_db(db.clone());
        sm.set_catalog(chat_test_catalog());
        sm.set_sink(sink.clone());
        sm.attach_chat_workspace(dir.path().to_path_buf());
        let sm = Arc::new(sm);
        let wm = {
            let m = sm.clone();
            let m2 = sm.clone();
            Arc::new(WorkerManager::new(
                Arc::new(FixtureFactory),
                Arc::new(move |s, c, p| m.on_worker_crash(&s, c, p)),
                Arc::new(move |s, b, e| m2.on_worker_event(&s, b, e)),
                Arc::new(|_s| None),
            ))
        };
        sm.attach_worker_manager(wm);
        ChatEnv {
            _dir: dir,
            sm,
            db,
            sink,
        }
    }

    /// A stored row with a chosen `cwd` and NO marker — the crash-window shape.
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

    /// THE THIRD PARITY TEST (the Mail and Task Assistant files carry the other two).
    ///
    /// A Chat Session present in the database must be absent from BOTH reads, and the
    /// two key sets must be identical — the frontend keys the sidebar off
    /// `list_sessions` and the ordering off `session_recency`, so a Chat row that
    /// reaches either one is a row `storedSessionRows.ts` files into the store and
    /// Settings → Detached sessions offers a **Reopen Space** button for, against an
    /// internal app-data directory.
    ///
    /// `listed_ids.len() == 1` is the arm that gives the equality its content: two
    /// EMPTY sets are equal, so a filter that hid everything would pass the equality
    /// alone. Here exactly the coding row survives.
    #[tokio::test]
    async fn chat_lifecycle_and_recency_filtering_parity() {
        let env = chat_env();
        let space_dir = TempDir::new().unwrap();

        let coding = env
            .sm
            .start_session(space_dir.path().to_path_buf(), &env.sink)
            .await
            .unwrap();
        let chat = chat_start_session_inner(&env.sm, &env.sink)
            .await
            .expect("chat_start_session_inner");

        // The Chat tenant's own list answers it — the exclusion is from the SPACES
        // list, not from the database.
        let listed_chat = chat_list_sessions_inner(&env.db).unwrap();
        assert_eq!(listed_chat.len(), 1);
        assert_eq!(listed_chat[0].session_id, chat.session_id);

        let listed_ids: HashSet<String> = env
            .sm
            .list_sessions(true)
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.session_id)
            .collect();
        let recency_ids: HashSet<String> = session_recency_rows_filtered(
            &env.db,
            env.sm.chat_workspace_cwd_keys().as_deref(),
            env.sm.mail_workspace_cwd_keys().as_deref(),
        )
        .unwrap()
        .into_iter()
        .map(|r| r.session_id)
        .collect();

        assert_eq!(listed_ids, recency_ids);
        assert!(listed_ids.contains(&coding.session_id));
        assert!(!listed_ids.contains(&chat.session_id));
        assert_eq!(
            listed_ids.len(),
            1,
            "the surviving set is exactly the coding row — the equality above is also \
             true of two empty sets, so this is the arm that makes it mean anything: \
             {listed_ids:?}"
        );
        assert!(
            env.db.list_spaces().unwrap().iter().all(|space| space.path
                != std::fs::canonicalize(env._dir.path().join("chat-workspace"))
                    .unwrap()
                    .display()
                    .to_string()),
            "starting a Chat session must never register the chat workspace as a Space"
        );

        // And the Chat session is resumable by its OWN path.
        env.sm.close_session(&chat.session_id).await.unwrap();
        let resumed = chat_resume_session_inner(&env.sm, &env.sink, &chat.session_id)
            .await
            .expect("the Chat session resumes through the Chat path");
        assert_eq!(resumed.session_id, chat.session_id);

        let _ = env.sm.close_session(&chat.session_id).await;
        let _ = env.sm.close_session(&coding.session_id).await;
    }

    /// THE LOAD-BEARING BACKSTOP: a Chat row whose `chat_sessions` marker was never
    /// written must STILL be hidden, because `chat-workspace/` matches no
    /// `spaces.path` — the frontend's `s.cwd === spacePath` membership test would put
    /// it in no Space, and `storedSessionRows.ts` (which filters on nothing but
    /// `archived` and live ids) files it into `historySessions` anyway, where Settings
    /// → Detached sessions offers Reopen and **Clear all** bulk-deletes it.
    ///
    /// This is the property ADR 0132's Mail `cwd` backstop pinned on the Mail side
    /// (`mail_workspace_cwd_hides_a_session_whose_sidecar_marker_was_never_written`,
    /// deleted with the email surface); the same property on the surviving mail rows is
    /// pinned by
    /// `agent/session/tests/chat_isolation.rs::a_mail_workspace_row_is_hidden_from_the_list_read_by_the_mail_leg`,
    /// and it is the reason `list_sessions` and the recency read each run BOTH markers
    /// rather than reading one id set.
    #[tokio::test]
    async fn chat_workspace_cwd_hides_a_session_whose_marker_was_never_written() {
        let env = chat_env();

        // The workspace must EXIST for a row to carry its cwd, and the start path is
        // what creates it — so start one Chat session, then drop its row.
        let chat = chat_start_session_inner(&env.sm, &env.sink)
            .await
            .expect("the start path creates and canonicalizes the workspace");
        let workspace = chat.cwd.clone();
        env.sm.close_session(&chat.session_id).await.unwrap();
        seed_row(&env, "orphaned_chat_row", workspace.clone());

        // The premise: NO marker, so an id-only filter would let the row through.
        assert!(
            !env.db
                .chat_session_ids()
                .unwrap()
                .contains("orphaned_chat_row"),
            "the fixture must model the crash window, not the normal path"
        );
        seed_row(
            &env,
            "ordinary_coding_row",
            std::fs::canonicalize(TempDir::new().unwrap().path()).unwrap(),
        );

        let listed: Vec<String> = env
            .sm
            .list_sessions(true)
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.session_id)
            .collect();
        assert!(
            !listed.contains(&"orphaned_chat_row".to_string()),
            "a chat-workspace row with no marker must still be hidden: {listed:?}"
        );
        assert!(
            listed.contains(&"ordinary_coding_row".to_string()),
            "the backstop is a chat-workspace test, not a blanket hide: {listed:?}"
        );

        // The same answer from the recency read — the two surfaces must agree, since
        // the frontend keys the list off one and the ordering off the other.
        let recency: Vec<String> = session_recency_rows_filtered(
            &env.db,
            env.sm.chat_workspace_cwd_keys().as_deref(),
            env.sm.mail_workspace_cwd_keys().as_deref(),
        )
        .unwrap()
        .into_iter()
        .map(|r| r.session_id)
        .collect();
        assert!(
            !recency.contains(&"orphaned_chat_row".to_string()),
            "the recency read must drop the unmarked chat-workspace row too: {recency:?}"
        );
        assert!(recency.contains(&"ordinary_coding_row".to_string()));
    }

    /// The fail-OPEN arm: with no app data dir wired (every fixture that never calls
    /// `attach_chat_workspace`, and nothing in production), the chat filter excludes
    /// NOBODY. A filter that read "the workspace is unknown" as "exclude everything"
    /// would empty the Spaces sidebar — the exact inversion of what a tenant filter is
    /// for.
    #[tokio::test]
    async fn an_unwired_chat_workspace_excludes_nobody() {
        let dir = TempDir::new().expect("tempdir");
        let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).unwrap());
        let mut sm = SessionManager::new(dir.path().to_path_buf());
        sm.attach_db(db.clone());
        db.record_session(&SessionInfo {
            session_id: "ordinary_coding_row".to_string(),
            cwd: dir.path().to_path_buf(),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("record session");

        assert_eq!(
            sm.chat_workspace_cwd_keys(),
            None,
            "no app data dir wired means no chat workspace to exclude"
        );
        let ids: Vec<String> = session_recency_rows_filtered(
            &db,
            sm.chat_workspace_cwd_keys().as_deref(),
            sm.mail_workspace_cwd_keys().as_deref(),
        )
        .expect("the read succeeds")
        .into_iter()
        .map(|r| r.session_id)
        .collect();
        assert_eq!(
            ids,
            vec!["ordinary_coding_row".to_string()],
            "an unwired chat tenant excludes nobody"
        );
    }

    #[tokio::test]
    async fn chat_scratchpad_ensure_reattach_promote_and_clear_isolation() {
        let env = chat_env();

        let first = chat_ensure_scratchpad_session_inner(&env.sm, &env.sink)
            .await
            .expect("ensure chat scratchpad");
        // Hidden from both Chats list and Spaces list.
        assert!(chat_list_sessions_inner(&env.db).unwrap().is_empty());
        assert!(env.sm.list_sessions(true).await.unwrap().is_empty());

        // Closing and re-entering re-attaches the SAME session id.
        env.sm.close_session(&first.session_id).await.unwrap();
        let reattached = chat_ensure_scratchpad_session_inner(&env.sm, &env.sink)
            .await
            .expect("reattach chat scratchpad");
        assert_eq!(reattached.session_id, first.session_id);

        // Promoting moves it into chat_list_sessions while keeping it out of Spaces.
        chat_promote_scratchpad_session_inner(&env.sm, &first.session_id)
            .await
            .expect("promote chat scratchpad");
        let listed = chat_list_sessions_inner(&env.db).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].session_id, first.session_id);
        assert!(env.sm.list_sessions(true).await.unwrap().is_empty());
        assert!(env.db.list_spaces().unwrap().is_empty());

        let _ = env.sm.close_session(&first.session_id).await;
    }

    #[tokio::test]
    async fn clear_scratchpad_session_closes_live_worker_promptly_without_hitting_exit_timeout() {
        let env = chat_env();

        let live = chat_ensure_scratchpad_session_inner(&env.sm, &env.sink)
            .await
            .expect("ensure live chat scratchpad");

        let started = std::time::Instant::now();
        env.sm
            .clear_scratchpad_session(&live.session_id)
            .await
            .expect("clear live scratchpad");
        let elapsed = started.elapsed();

        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "clear_scratchpad_session took {elapsed:?} — it must close the live worker BEFORE awaiting handle.exited()"
        );
        assert!(env.db.session(&live.session_id).unwrap().is_none());
    }
}
