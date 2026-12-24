//! Task Assistant sidecar session lifecycle IPC commands.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::State;

use crate::agent::errors::HistoryError;
use crate::agent::{EventSink, SessionError, SessionInfo, SessionManager};
use crate::lever::remote::controller::ActiveTargetState;
use crate::storage::{Db, TaskAssistantSessionRecord};

pub(crate) async fn task_assistant_start_session_inner(
    sessions: &SessionManager,
    sink: &Arc<dyn EventSink>,
    space_path: String,
) -> Result<SessionInfo, SessionError> {
    sessions
        .start_task_assistant_session(PathBuf::from(space_path), sink)
        .await
}

pub(crate) async fn task_assistant_resume_session_inner(
    sessions: &SessionManager,
    sink: &Arc<dyn EventSink>,
    session_id: &str,
) -> Result<SessionInfo, SessionError> {
    sessions
        .resume_task_assistant_session(session_id, sink)
        .await
}

pub(crate) fn task_assistant_list_sessions_inner(
    db: &Db,
    space_path: &str,
) -> Result<Vec<TaskAssistantSessionRecord>, HistoryError> {
    db.list_task_assistant_sessions(space_path)
        .map_err(HistoryError::from)
}

#[tauri::command]
pub async fn task_assistant_start_session(
    sink: State<'_, Arc<dyn EventSink>>,
    sessions: State<'_, Arc<SessionManager>>,
    active: State<'_, Arc<ActiveTargetState>>,
    space_path: String,
) -> Result<SessionInfo, SessionError> {
    active
        .ensure_local("task_assistant_start_session")
        .map_err(SessionError::Io)?;
    task_assistant_start_session_inner(sessions.inner(), sink.inner(), space_path).await
}

#[tauri::command]
pub async fn task_assistant_resume_session(
    sink: State<'_, Arc<dyn EventSink>>,
    sessions: State<'_, Arc<SessionManager>>,
    session_id: String,
) -> Result<SessionInfo, SessionError> {
    task_assistant_resume_session_inner(sessions.inner(), sink.inner(), &session_id).await
}

#[tauri::command]
pub async fn task_assistant_list_sessions(
    db: State<'_, Arc<Db>>,
    space_path: String,
) -> Result<Vec<TaskAssistantSessionRecord>, HistoryError> {
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        task_assistant_list_sessions_inner(&db, &space_path)
    })
    .await
    .map_err(|e| HistoryError::Io(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Arc;

    use serde_json::Value;
    use tempfile::TempDir;

    use super::*;
    use crate::agent::harness::{Model, ModelCatalog};
    use crate::agent::worker::client::{WorkerError, WorkerHandle};
    use crate::agent::worker::manager::{WorkerFactory, WorkerManager};
    use crate::commands::history::session_recency_rows_filtered;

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

    /// The lifecycle plus the filter parity, across ALL THREE narrowed tenants this
    /// fixture can reach: the Task Assistant sidecar it owns and a Chat Session
    /// started through the same managed `SessionManager`.
    ///
    /// WHY THE SURVIVING SET IS PINNED TO EXACTLY ONE ROW: `assert_eq!(listed_ids,
    /// recency_ids)` compares two sets, and two EMPTY sets are equal — a filter that
    /// hid everything would satisfy it. The `len() == 1` arm is what gives the
    /// equality its content: the coding row survives, the tenant rows do not.
    #[tokio::test]
    async fn task_assistant_lifecycle_and_recency_filtering_parity() {
        let dir = TempDir::new().expect("tempdir");
        let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).unwrap());
        let sink: Arc<dyn EventSink> = Arc::new(NoopSink);

        let mut sm = SessionManager::new(dir.path().to_path_buf());
        sm.attach_db(db.clone());
        // The Chat tenant's parent dir (ADR 0135): `chat-workspace/` is joined onto
        // it by the tenant, so this fixture hands over the parent — the same value
        // `lib.rs` passes to `with_chat_workspace`.
        sm.attach_chat_workspace(dir.path().to_path_buf());
        sm.set_catalog(ModelCatalog {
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
        });
        sm.set_sink(sink.clone());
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

        let space_dir = TempDir::new().unwrap();
        let space_str = space_dir.path().display().to_string();

        let coding = sm
            .start_session(space_dir.path().to_path_buf(), &sink)
            .await
            .unwrap();
        let assistant = task_assistant_start_session_inner(&sm, &sink, space_str.clone())
            .await
            .unwrap();

        let listed_ta = task_assistant_list_sessions_inner(&db, &space_str).unwrap();
        assert_eq!(listed_ta.len(), 1);
        assert_eq!(listed_ta[0].session_id, assistant.session_id);

        // Equal-key-set parity between list_sessions(true) and session_recency_rows_filtered.
        // The Chat Session is started AFTER this first snapshot so the same three
        // ids — coding, Task Assistant, Chat — are what the two reads below compare.
        let chat = crate::commands::chat::chat_start_session_inner(&sm, &sink)
            .await
            .expect("a Chat session starts in the fixture's chat workspace");

        let listed_ids: HashSet<String> = sm
            .list_sessions(true)
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.session_id)
            .collect();
        let recency_ids: HashSet<String> = session_recency_rows_filtered(
            &db,
            sm.chat_workspace_cwd_keys().as_deref(),
            sm.mail_workspace_cwd_keys().as_deref(),
        )
        .unwrap()
        .into_iter()
        .map(|r| r.session_id)
        .collect();
        assert_eq!(listed_ids, recency_ids);
        assert!(listed_ids.contains(&coding.session_id));
        assert!(!listed_ids.contains(&assistant.session_id));
        assert!(!listed_ids.contains(&chat.session_id));
        assert_eq!(
            listed_ids.len(),
            1,
            "the surviving set is exactly the coding row — the equality above is also \
             true of two empty sets, so this is the arm that makes it mean anything: \
             {listed_ids:?}"
        );
        let _ = sm.close_session(&chat.session_id).await;

        sm.close_session(&assistant.session_id).await.unwrap();
        let resumed = task_assistant_resume_session_inner(&sm, &sink, &assistant.session_id)
            .await
            .unwrap();
        assert_eq!(resumed.session_id, assistant.session_id);

        let _ = sm.close_session(&assistant.session_id).await;
        let _ = sm.close_session(&coding.session_id).await;
    }
}
