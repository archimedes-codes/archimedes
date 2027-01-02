//! Per-Space Task Assistant sidecar sessions.
//!
//! Task Assistant sessions reuse the existing `archimedes-codes-harness` Worker process
//! in the Space's canonical directory with:
//! - a Task Assistant system prompt on `StartMode::Fresh` carrying the Space
//!   path and a compact read-only board snapshot,
//! - a narrowed tool allowlist (`TASK_ASSISTANT_TOOLS`: board & artifact tools,
//!   read-only codebase inspection tools, and web tools — intersected with
//!   `settings.enabled_tools` per ADR 0127 on BOTH Fresh and Resume; no `bash`,
//!   no `write`/`edit`, no `sudo_exec`, no `subagent`, no `codemode`, no `mcp`,
//!   no `ask`, no `mark_done`, no mail tools),
//! - `skip_upsert_space: true` and a marker row in `task_assistant_sessions` so
//!   Task Assistant sessions stay hidden from the main Spaces session list and
//!   cannot cross-resume as coding sessions (or vice versa).

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;
use crate::config::load_settings;
use crate::storage::Db;
use crate::types::SessionInfo;

use super::{SessionManager, SessionStartOverrides};

/// Exact tool allowlist for per-Space Task Assistant sidecar sessions.
///
/// Includes board/artifact tools, read-only codebase inspection (`read`, `find`,
/// `grep`, `ls`), and web search/fetch tools. Deliberately excludes shell and
/// write tools (`bash`, `write`, `edit`, `sudo_exec`), orchestration tools
/// (`subagent`, `codemode`, `mcp`, `ask`, `mark_done`, `manage_todo_list`), and
/// all mail tools.
///
/// `tag_task` is IN, and the reason it can be is that trust is not the axis
/// `MoveAuthor` reasons about: a `Person` is not more trusted than a `Model` for a
/// board write, the model is the intended author of most moves, and what this tenant
/// is refused is a specific affordance (shell, file write, orchestration) rather than
/// the fields of a card. The verb still runs the refusing predicate — a tag has to
/// resolve against a `#` Mention token exactly — so a model that writes `Auth` is
/// refused the same way a command is.
pub const TASK_ASSISTANT_TOOLS: &[&str] = &[
    "list_board",
    "get_task",
    "create_task",
    "edit_task",
    "tag_task",
    "move_task",
    "get_artifact",
    "write_artifact",
    "read",
    "find",
    "grep",
    "ls",
    "web_search",
    "fetch_content",
    "get_search_content",
];

/// Computes the effective Task Assistant tool allowlist per ADR 0127:
/// returns all `TASK_ASSISTANT_TOOLS` when `settings_enabled` is empty,
/// otherwise returns `TASK_ASSISTANT_TOOLS ∩ settings_enabled` in deterministic
/// order.
pub fn effective_task_assistant_tools(settings_enabled: &[String]) -> Vec<String> {
    if settings_enabled.is_empty() {
        return TASK_ASSISTANT_TOOLS
            .iter()
            .map(|tool| (*tool).to_string())
            .collect();
    }
    TASK_ASSISTANT_TOOLS
        .iter()
        .filter(|tool| settings_enabled.iter().any(|allowed| allowed == **tool))
        .map(|tool| (*tool).to_string())
        .collect()
}

/// Builds the system prompt for a fresh Task Assistant sidecar session.
pub(crate) fn build_task_assistant_system_prompt(
    space_path: &str,
    board_snapshot: Option<&str>,
) -> String {
    let mut prompt = String::from(
        "You are Archimedes Task Assistant, a collaborative partner embedded in the Space's \
         Task board.\n\
         \n\
         Your goals:\n\
         1. Help the user brainstorm, scope, refine, and create well-structured tasks/tickets \
         on this Space's board (`create_task`, `edit_task`, `write_artifact`).\n\
         2. Discuss existing tickets, artifacts, board status, priorities, and blockers \
         (`list_board`, `get_task`, `get_artifact`).\n\
         3. Inspect the Space's codebase with read-only tools (`read`, `find`, `grep`, `ls`) \
         whenever grounding tickets in real files, symbols, or architecture will make them \
         clearer and more actionable.\n\
         \n\
         Rules & boundaries:\n\
         - Always pass the exact Space path below as `space_path` when calling `list_board`, \
         `create_task`, or `move_task`.\n\
         - You have read-only access to repository files and no shell or file-editing tools. \
         You cannot run commands or modify code.\n\
         - Keep conversation natural: ask concise clarifying questions directly in chat when \
         requirements are ambiguous, or create/update tickets immediately when the user's \
         intent is clear.\n\
         - For board moves: `move_task` supports backward or sideways moves; forward workflow \
         advancement and archiving are performed by the human on the board.\n\
         - Call `list_board`, `get_task`, or `get_artifact` whenever you need up-to-date details \
         after edits or across turns.\n",
    );
    let _ = writeln!(prompt, "\nActive Space path: {space_path}");
    if let Some(snapshot) = board_snapshot.filter(|s| !s.trim().is_empty()) {
        let _ = writeln!(
            prompt,
            "\nCurrent board snapshot at session start:\n{snapshot}"
        );
    }
    prompt
}

fn format_board_snapshot(db: &Db, space_path: &str) -> Option<String> {
    let stages = db.list_stages(space_path).ok()?;
    let tasks = db.list_tasks(space_path).ok()?;
    if stages.is_empty() && tasks.is_empty() {
        return None;
    }
    let mut out = String::new();
    if !stages.is_empty() {
        out.push_str("Stages (in order): ");
        let names: Vec<String> = stages
            .iter()
            .map(|s| format!("{} (`{}`)", s.label, s.slug))
            .collect();
        out.push_str(&names.join(", "));
        out.push('\n');
    }
    if tasks.is_empty() {
        out.push_str("Tasks: none yet.");
    } else {
        let _ = writeln!(out, "Tasks ({} total):", tasks.len());
        for task in tasks.iter().take(40) {
            let _ = writeln!(
                out,
                "- #{} [{}] {} — {}",
                task.number, task.stage_slug, task.id, task.title
            );
        }
        if tasks.len() > 40 {
            let _ = writeln!(
                out,
                "... and {} more (call `list_board` for all)",
                tasks.len() - 40
            );
        }
    }
    Some(out.trim_end().to_string())
}

impl SessionManager {
    /// Starts a fresh per-Space Task Assistant sidecar session in `space_path`.
    pub async fn start_task_assistant_session(
        &self,
        space_path: PathBuf,
        sink: &Arc<dyn EventSink>,
    ) -> Result<SessionInfo, SessionError> {
        let cwd = std::fs::canonicalize(&space_path).map_err(|_| SessionError::FolderMissing {
            path: space_path.display().to_string(),
        })?;
        let cwd_str = cwd.display().to_string();
        let db = self.driver.db.clone().ok_or_else(|| {
            SessionError::Io("Task Assistant requires an attached database".to_string())
        })?;
        let snapshot = {
            let db = db.clone();
            let space = cwd_str.clone();
            tauri::async_runtime::spawn_blocking(move || format_board_snapshot(&db, &space))
                .await
                .map_err(|join| SessionError::Io(join.to_string()))?
        };
        let settings = load_settings(&self.config_dir);
        let prompt = build_task_assistant_system_prompt(&cwd_str, snapshot.as_deref());
        let overrides = SessionStartOverrides {
            system_prompt: Some(prompt),
            enabled_tools: Some(effective_task_assistant_tools(&settings.enabled_tools)),
            subagent_enabled: false,
            skip_upsert_space: true,
            // The Task Assistant keeps the user's file policy (its allowlist
            // carries no file tool).
            file_policy: None,
            ..SessionStartOverrides::default_main()
        };
        let info = self
            .establish_worker_session(cwd, None, overrides, sink)
            .await?;

        let session_id = info.session_id.clone();
        tauri::async_runtime::spawn_blocking(move || -> Result<(), SessionError> {
            db.record_task_assistant_session(&session_id, &cwd_str)
                .map_err(|e| SessionError::Io(format!("record task assistant session: {e}")))
        })
        .await
        .map_err(|join| SessionError::Io(join.to_string()))??;

        Ok(info)
    }

    /// Resumes an existing per-Space Task Assistant sidecar session, re-applying
    /// `TASK_ASSISTANT_TOOLS` and `skip_upsert_space` on `StartMode::Resume`.
    ///
    /// Refuses any session not recorded in `task_assistant_sessions`.
    pub async fn resume_task_assistant_session(
        &self,
        session_id: &str,
        sink: &Arc<dyn EventSink>,
    ) -> Result<SessionInfo, SessionError> {
        let db = self.driver.db.clone().ok_or_else(|| {
            SessionError::Io("Task Assistant requires an attached database".to_string())
        })?;
        let id = session_id.to_string();
        let space_path = tauri::async_runtime::spawn_blocking(move || {
            db.task_assistant_session_space(&id)
                .map_err(|e| SessionError::Io(format!("read task assistant session: {e}")))
        })
        .await
        .map_err(|join| SessionError::Io(join.to_string()))??
        .ok_or_else(|| SessionError::Command {
            error: format!(
                "session `{session_id}` is not a Task Assistant session and cannot be resumed \
                 in the Task Assistant — resume it as a coding session"
            ),
        })?;
        let cwd = std::fs::canonicalize(&space_path).map_err(|_| SessionError::FolderMissing {
            path: space_path.clone(),
        })?;
        let settings = load_settings(&self.config_dir);
        let overrides = SessionStartOverrides {
            system_prompt: None,
            enabled_tools: Some(effective_task_assistant_tools(&settings.enabled_tools)),
            subagent_enabled: false,
            skip_upsert_space: true,
            // The resume re-applies exactly what the start applied.
            file_policy: None,
            ..SessionStartOverrides::default_main()
        };
        self.resume_worker_session(session_id, cwd, overrides, sink)
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Arc;

    use serde_json::Value;
    use tempfile::TempDir;

    use super::*;
    use crate::agent::harness::{tool_specs, Model, ModelCatalog};
    use crate::agent::host_tools::host_tool_specs;
    use crate::agent::worker::client::{WorkerError, WorkerHandle};
    use crate::agent::worker::manager::{WorkerFactory, WorkerManager};
    use crate::agent::worker::protocol::StartMode;
    use crate::config::Settings;
    use crate::storage::Db;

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

    fn test_catalog() -> ModelCatalog {
        ModelCatalog {
            models: vec![Model {
                id: "m1".to_string(),
                provider: "fake".to_string(),
                base_url: "http://fake".to_string(),
                api_key: "k".to_string(),
                context_window: 128_000,
                max_output_tokens: None,
                cost_per_mtok_in: 0.0,
                cost_per_mtok_out: 0.0,
                supports_tools: true,
                supports_thinking: false,
                thinking_levels: Vec::new(),
                api: Some("openai-completions".to_string()),
            }],
            default_model: Some("fake/m1".to_string()),
            compaction: crate::agent::harness::catalog::CompactionConfig::default(),
        }
    }

    struct TestEnv {
        _dir: TempDir,
        config_dir: PathBuf,
        manager: Arc<SessionManager>,
        wm: Arc<WorkerManager>,
        db: Arc<Db>,
        sink: Arc<dyn EventSink>,
    }

    fn setup_env() -> TestEnv {
        let dir = TempDir::new().expect("tempdir");
        let config_dir = dir.path().join("config");
        std::fs::create_dir_all(&config_dir).unwrap();
        let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).expect("db"));
        let sink: Arc<dyn EventSink> = Arc::new(NoopSink);

        let mut sm = SessionManager::new(config_dir.clone());
        sm.attach_db(db.clone());
        sm.set_catalog(test_catalog());
        sm.set_sink(sink.clone());
        let manager = Arc::new(sm);
        let wm = {
            let m = manager.clone();
            let m2 = manager.clone();
            Arc::new(WorkerManager::new(
                Arc::new(FixtureFactory),
                Arc::new(move |s, c, p| m.handle_crash(&s, c, p)),
                Arc::new(move |s, b, e| m2.route_event(&s, b, e)),
                Arc::new(|_s| None),
            ))
        };
        manager.attach_worker_manager(wm.clone());

        TestEnv {
            _dir: dir,
            config_dir,
            manager,
            wm,
            db,
            sink,
        }
    }

    #[test]
    fn every_task_assistant_tool_exists_and_excludes_forbidden_verbs() {
        let mut surface: HashSet<String> = tool_specs().into_iter().map(|s| s.name).collect();
        surface.extend(host_tool_specs().into_iter().map(|s| s.name));

        for tool in TASK_ASSISTANT_TOOLS {
            assert!(
                surface.contains(*tool),
                "TASK_ASSISTANT_TOOLS entry `{tool}` does not exist in tool_specs() ++ host_tool_specs()"
            );
        }
        // `search_mail` and `save_mail_draft` are NOT on this list any more: the verbs
        // no longer exist, so `!TASK_ASSISTANT_TOOLS.contains(&…)` is true for a reason
        // that has nothing to do with the tenant and the assertion would prove nothing.
        // Every entry below is a verb that still exists and could be re-added.
        for forbidden in [
            "bash",
            "write",
            "edit",
            "sudo_exec",
            "subagent",
            "codemode",
            "mcp",
            "ask",
            "mark_session_done",
            "manage_todo_list",
        ] {
            assert!(
                !TASK_ASSISTANT_TOOLS.contains(&forbidden),
                "TASK_ASSISTANT_TOOLS must never include `{forbidden}`"
            );
        }
    }

    #[test]
    fn effective_task_assistant_tools_intersects_with_settings_per_adr_0127() {
        assert_eq!(
            effective_task_assistant_tools(&[]),
            TASK_ASSISTANT_TOOLS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        let restricted = vec![
            "create_task".to_string(),
            "read".to_string(),
            "bash".to_string(),
            "edit".to_string(),
        ];
        assert_eq!(
            effective_task_assistant_tools(&restricted),
            vec!["create_task".to_string(), "read".to_string()]
        );
    }

    #[test]
    fn task_assistant_system_prompt_includes_space_path_and_board_snapshot() {
        let prompt = build_task_assistant_system_prompt(
            "/tmp/my-repo",
            Some("Stages (in order): Backlog (`backlog`), Done (`done`)"),
        );
        assert!(prompt.contains("/tmp/my-repo"));
        assert!(prompt.contains("Backlog (`backlog`)"));
        assert!(prompt.contains("create_task"));
        assert!(prompt.contains("read-only"));
    }

    #[tokio::test]
    async fn start_resume_isolation_and_cross_resume_guards() {
        let env = setup_env();
        let space_dir = TempDir::new().unwrap();
        let canonical_space = std::fs::canonicalize(space_dir.path()).unwrap();
        let canonical_str = canonical_space.display().to_string();

        // Seed board + a card so the initial system prompt includes a snapshot.
        env.db.get_board(&canonical_str).unwrap();
        env.db
            .create_task(&canonical_str, "Fix login race", None, Some("backlog"))
            .unwrap();

        let settings = Settings {
            enabled_tools: vec![
                "list_board".to_string(),
                "create_task".to_string(),
                "read".to_string(),
                "bash".to_string(),
                "write".to_string(),
            ],
            ..Settings::default()
        };
        crate::config::write_settings(&env.config_dir, &settings).unwrap();

        let info = env
            .manager
            .start_task_assistant_session(space_dir.path().to_path_buf(), &env.sink)
            .await
            .expect("start_task_assistant_session succeeds");

        assert_eq!(info.cwd, canonical_space);
        assert!(
            env.db.list_spaces().unwrap().is_empty(),
            "Task Assistant start must not call db.upsert_space"
        );

        let fresh_env = env
            .wm
            .test_env_for(&info.session_id)
            .expect("fresh task assistant worker env");
        assert_eq!(fresh_env.mode, StartMode::Fresh);
        assert!(!fresh_env.subagent_enabled);
        assert!(!fresh_env.trusted);
        assert!(fresh_env
            .system_prompt
            .as_deref()
            .is_some_and(|p| p.contains("Fix login race") && p.contains(&canonical_str)));
        assert_eq!(
            fresh_env.enabled_tools,
            Some(vec![
                "list_board".to_string(),
                "create_task".to_string(),
                "read".to_string(),
            ])
        );

        // Start a normal coding session in the same Space and confirm listing isolation.
        let coding = env
            .manager
            .start_session(space_dir.path().to_path_buf(), &env.sink)
            .await
            .expect("normal coding session");

        let listed = env.manager.list_sessions(true).await.unwrap();
        let listed_ids: Vec<&str> = listed.iter().map(|s| s.session_id.as_str()).collect();
        assert!(listed_ids.contains(&coding.session_id.as_str()));
        assert!(
            !listed_ids.contains(&info.session_id.as_str()),
            "Task Assistant session must be excluded from list_sessions"
        );

        env.manager.close_session(&info.session_id).await.unwrap();
        env.manager.close_session(&coding.session_id).await.unwrap();

        // Cross-resume guard: coding resume refuses Task Assistant session.
        let err = env
            .manager
            .resume_session(&info.session_id, space_dir.path().to_path_buf(), &env.sink)
            .await
            .expect_err("coding resume must refuse a Task Assistant session");
        assert!(err
            .to_string()
            .to_ascii_lowercase()
            .contains("task assistant"));

        // Cross-resume guard: Task Assistant resume refuses coding session.
        let err = env
            .manager
            .resume_task_assistant_session(&coding.session_id, &env.sink)
            .await
            .expect_err("Task Assistant resume must refuse a coding session");
        assert!(err.to_string().contains(&coding.session_id));

        // Legitimate Task Assistant resume succeeds and re-applies narrowed tools.
        let resumed = env
            .manager
            .resume_task_assistant_session(&info.session_id, &env.sink)
            .await
            .expect("resume_task_assistant_session succeeds");
        assert_eq!(resumed.session_id, info.session_id);
        assert_eq!(resumed.cwd, canonical_space);

        let resume_env = env
            .wm
            .test_env_for(&info.session_id)
            .expect("resumed task assistant worker env");
        assert_eq!(resume_env.mode, StartMode::Resume);
        assert!(!resume_env.subagent_enabled);
        assert!(resume_env.system_prompt.is_none());
        assert_eq!(
            resume_env.enabled_tools,
            Some(vec![
                "list_board".to_string(),
                "create_task".to_string(),
                "read".to_string(),
            ])
        );

        let _ = env.manager.close_session(&info.session_id).await;
    }
}
