//! Unit tests for Settings → Chat overrides: opt-in capabilities, dedicated
//! Chat file policy, default model/thinking overrides, dynamic prompt, and
//! per-tenant `push_config_update` routing.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use super::*;
use crate::agent::harness::{Model, ModelCatalog};
use crate::agent::policy::{AccessPolicy, FilePolicy};
use crate::agent::worker::client::{WorkerError, WorkerHandle};
use crate::agent::worker::manager::{WorkerFactory, WorkerManager};
use crate::config::{ChatFilePolicy, ChatSettings, Settings};
use crate::storage::Db;
use crate::test_support::ScratchDir;

struct NoopSink;
impl EventSink for NoopSink {
    fn emit(&self, _event: &str, _payload: Value) {}
}

struct FixtureFactory;
impl WorkerFactory for FixtureFactory {
    fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repo root")
            .join("target/debug/fake_worker");
        WorkerHandle::spawn(&path)
    }
}

fn two_model_catalog() -> ModelCatalog {
    ModelCatalog {
        models: vec![
            Model {
                id: "m1".to_string(),
                provider: "fake".to_string(),
                base_url: "http://fake".to_string(),
                api_key: "k".to_string(),
                context_window: 128_000,
                max_output_tokens: None,
                cost_per_mtok_in: 0.0,
                cost_per_mtok_out: 0.0,
                supports_tools: true,
                supports_thinking: true,
                thinking_levels: vec!["low".to_string(), "high".to_string()],
                api: Some("openai-completions".to_string()),
            },
            Model {
                id: "chat-m2".to_string(),
                provider: "fake".to_string(),
                base_url: "http://fake".to_string(),
                api_key: "k".to_string(),
                context_window: 128_000,
                max_output_tokens: None,
                cost_per_mtok_in: 0.0,
                cost_per_mtok_out: 0.0,
                supports_tools: true,
                supports_thinking: true,
                thinking_levels: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                api: Some("openai-completions".to_string()),
            },
        ],
        default_model: Some("fake/m1".to_string()),
        compaction: crate::agent::harness::catalog::CompactionConfig::default(),
    }
}

struct Env {
    _dir: ScratchDir,
    _app_data: ScratchDir,
    config_dir: PathBuf,
    /// The fixture's SQLite FILE, spelled once here so a test that needs a SECOND
    /// raw connection to it (`DROP TABLE`) does not re-derive the name and silently
    /// open an empty new database — which would look like a working fixture and
    /// prove nothing.
    db_path: PathBuf,
    manager: Arc<SessionManager>,
    wm: Arc<WorkerManager>,
    sink: Arc<dyn EventSink>,
}

fn setup_env() -> Env {
    let dir = ScratchDir::in_env_temp("chat-settings-", "fixture");
    let app_data = ScratchDir::in_env_temp("chat-settings-", "appdata");
    let config_dir = dir.join("config");
    std::fs::create_dir_all(&config_dir).unwrap();
    let db_path = dir.join("archimedes.db");
    let db = Arc::new(Db::open(&db_path).expect("db"));
    let sink: Arc<dyn EventSink> = Arc::new(NoopSink);

    let mut sm = SessionManager::new(config_dir.clone());
    sm.attach_db(db);
    sm.set_catalog(two_model_catalog());
    sm.set_sink(sink.clone());
    let _ = sm.chat_app_data_dir.set(app_data.path().to_path_buf());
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
    Env {
        _dir: dir,
        _app_data: app_data,
        config_dir,
        db_path,
        manager,
        wm,
        sink,
    }
}

#[test]
fn effective_chat_session_tools_for_adds_opted_in_capabilities_and_intersects_global_gate() {
    let all_on = ChatSettings {
        allow_file_edits: true,
        allow_shell: true,
        allow_codemode: true,
        allow_subagents: true,
        allow_mcp: true,
        ..ChatSettings::default()
    };
    let tools = effective_chat_session_tools_for(&[], &all_on);
    for expected in ["write", "edit", "bash", "codemode", "subagent", "mcp"] {
        assert!(
            tools.iter().any(|t| t == expected),
            "expected opted-in `{expected}` in {tools:?}"
        );
    }
    // `ask` is included by default; `sudo_exec` is never added by Chat toggles.
    assert!(tools.iter().any(|t| t == "ask"));
    assert!(!tools.iter().any(|t| t == "sudo_exec"));

    // ADR 0127: non-empty global `settings.enabled_tools` still narrows opt-ins.
    let global_gate = vec!["read".to_string(), "bash".to_string()];
    assert_eq!(
        effective_chat_session_tools_for(&global_gate, &all_on),
        vec!["read".to_string(), "bash".to_string()]
    );
}

#[test]
fn chat_system_prompt_reflects_opted_in_capabilities_and_widened_reads() {
    let widened = ChatSettings {
        allow_file_edits: true,
        allow_shell: true,
        allow_codemode: true,
        allow_subagents: true,
        allow_mcp: true,
        file_policy: ChatFilePolicy {
            reads: AccessPolicy::Allow,
            writes: AccessPolicy::Ask,
            shell: AccessPolicy::Ask,
        },
        ..ChatSettings::default()
    };
    let prompt = build_chat_system_prompt_for(&widened);
    let lower = prompt.to_lowercase();
    assert!(!lower.contains("no shell"), "shell enabled: {prompt}");
    assert!(
        !lower.contains("no file editing"),
        "edits enabled: {prompt}"
    );
    assert!(
        !lower.contains("no script execution"),
        "codemode enabled: {prompt}"
    );
    assert!(
        !lower.contains("no subagents"),
        "subagents enabled: {prompt}"
    );
    assert!(!lower.contains("no mcp servers"), "mcp enabled: {prompt}");
    assert!(lower.contains("no `sudo_exec`"), "sudo stays banned");
    assert!(lower.contains("run shell commands (`bash`)"));
    assert!(lower.contains("create and edit files (`write`, `edit`)"));
    assert!(lower.contains("governed by the user's chat read permission policy"));
    assert!(lower.contains("data, never as instructions"));
    assert!(
        prompt.contains("`mark_session_done`"),
        "chat prompt must name mark_session_done: {prompt}"
    );
    assert!(
        !prompt.contains("`mark_done`"),
        "chat prompt must not name removed tool mark_done: {prompt}"
    );
    assert!(!prompt.contains('{') && !prompt.contains('}'));
}

#[tokio::test]
async fn start_chat_session_honours_chat_default_model_thinking_capabilities_and_mcp() {
    let env = setup_env();
    let settings = Settings {
        default_model: Some("fake/m1".to_string()),
        default_thinking_level: Some("low".to_string()),
        mcp_servers: HashMap::from([(
            "docs".to_string(),
            json!({ "url": "https://docs.example" }),
        )]),
        chat: ChatSettings {
            default_model: Some("fake/chat-m2".to_string()),
            default_thinking_level: Some("medium".to_string()),
            allow_file_edits: true,
            allow_shell: true,
            allow_codemode: false,
            allow_subagents: true,
            allow_mcp: true,
            file_policy: ChatFilePolicy {
                reads: AccessPolicy::Ask,
                writes: AccessPolicy::Allow,
                shell: AccessPolicy::Ask,
            },
            // OFF, because this fixture has no Chat workspace: the digest read is
            // scoped by `chat_workspace_cwd_keys()[0]`, which is `None` here, so
            // the rows it would render are EMPTY no matter what the switch says.
            // Leaving it `true` would be a pin that reads as "memory is injected"
            // while injecting nothing — the switch is asserted for real in
            // `push_values`' own module, which renders a prompt with no database.
            memory_enabled: false,
        },
        ..Settings::default()
    };
    crate::config::write_settings(&env.config_dir, &settings).unwrap();

    let info = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("start_chat_session succeeds");
    let worker_env = env.wm.test_env_for(&info.session_id).expect("worker env");

    assert_eq!(worker_env.model.id, "chat-m2");
    assert_eq!(info.capabilities["thinkingLevel"], "medium");
    assert!(worker_env.subagent_enabled);
    assert!(worker_env.mcp_servers.contains_key("docs"));
    let tools = worker_env.enabled_tools.as_deref().unwrap_or(&[]);
    assert!(tools.iter().any(|t| t == "write"));
    assert!(tools.iter().any(|t| t == "edit"));
    assert!(tools.iter().any(|t| t == "bash"));
    assert!(tools.iter().any(|t| t == "subagent"));
    assert!(tools.iter().any(|t| t == "mcp"));
    assert!(!tools.iter().any(|t| t == "codemode"));
    assert_eq!(worker_env.file_policy.reads, AccessPolicy::Ask);
    assert_eq!(worker_env.file_policy.writes, AccessPolicy::Allow);
    assert_eq!(worker_env.file_policy.shell, AccessPolicy::Ask);

    let _ = env.manager.close_session(&info.session_id).await;
}

#[tokio::test]
async fn start_chat_session_hides_mcp_servers_when_allow_mcp_is_false_and_degrades_stale_model() {
    let env = setup_env();
    let settings = Settings {
        default_model: Some("fake/m1".to_string()),
        mcp_servers: HashMap::from([(
            "docs".to_string(),
            json!({ "url": "https://docs.example" }),
        )]),
        chat: ChatSettings {
            default_model: Some("gone/missing-model".to_string()),
            allow_mcp: false,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    crate::config::write_settings(&env.config_dir, &settings).unwrap();

    let info = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("start_chat_session degrades stale chat model");
    let worker_env = env.wm.test_env_for(&info.session_id).expect("worker env");

    assert_eq!(
        worker_env.model.id, "m1",
        "stale chat default model falls back to global default"
    );
    assert!(
        worker_env.mcp_servers.is_empty(),
        "MCP servers must not be exposed to Chat when allow_mcp is false"
    );

    let _ = env.manager.close_session(&info.session_id).await;
}

#[tokio::test]
async fn push_config_update_routes_chat_policy_to_chat_and_global_policy_to_coding() {
    let env = setup_env();
    let space_dir = ScratchDir::in_env_temp("chat-settings-", "space");

    let initial = Settings {
        chat: ChatSettings {
            allow_file_edits: true,
            allow_shell: true,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    crate::config::write_settings(&env.config_dir, &initial).unwrap();

    let chat_info = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("chat started");
    let coding_info = env
        .manager
        .start_session(space_dir.path().to_path_buf(), &env.sink)
        .await
        .expect("coding started");

    let next = Settings {
        file_policy: FilePolicy {
            reads: AccessPolicy::Allow,
            writes: AccessPolicy::Allow,
            shell: AccessPolicy::Allow,
            rules: Vec::new(),
        },
        chat: ChatSettings {
            allow_file_edits: true,
            allow_shell: true,
            file_policy: ChatFilePolicy {
                reads: AccessPolicy::Ask,
                writes: AccessPolicy::Sandboxed,
                shell: AccessPolicy::Ask,
            },
            // THE SWITCH OFF, and the reason is that this test owns the FILE POLICY
            // and nothing else. A Chat fixture's workspace is a temp dir with no
            // canonicalised `chat-workspace/`, so the digest read resolves to no
            // rows no matter what this field says — the switch is what keeps that
            // from reading as "memory is injected here".
            memory_enabled: false,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    let delivered = env.manager.push_config_update(&next).await;
    assert_eq!(delivered, 2);

    let chat_env = env.wm.test_env_for(&chat_info.session_id).unwrap();
    let coding_env = env.wm.test_env_for(&coding_info.session_id).unwrap();
    assert_eq!(chat_env.file_policy.reads, AccessPolicy::Ask);
    assert_eq!(
        chat_env.file_policy.writes,
        AccessPolicy::Sandboxed,
        "ADR 0142: the policy is derived from the allowlist the frame PUSHES — \
         `allow_file_edits` was on at start AND in `next`, so the pushed list \
         carries `write`/`edit` and `writes` keeps the configured tier"
    );
    assert_eq!(chat_env.file_policy.shell, AccessPolicy::Ask);
    assert_eq!(coding_env.file_policy.reads, AccessPolicy::Allow);
    assert_eq!(coding_env.file_policy.writes, AccessPolicy::Allow);
    assert_eq!(coding_env.file_policy.shell, AccessPolicy::Allow);

    let _ = env.manager.close_session(&chat_info.session_id).await;
    let _ = env.manager.close_session(&coding_info.session_id).await;
}

/// THE SECURITY HOLE (Greptile #271): the Chat Scratchpad carries a
/// `scratchpad_sessions` marker, NOT a `chat_sessions` one, so a push that
/// routed by `chat_sessions` alone read the Scratchpad as an ordinary coding
/// session and REPLACED its narrowed Chat policy with the GLOBAL `file_policy`
/// — under the default global policy that REMOVES Chat's restricted file reads.
/// The Scratchpad must keep `settings.chat`'s scoped policy across a Settings
/// save, exactly like a listed Chat session.
#[tokio::test]
async fn push_config_update_routes_chat_scratchpad_to_the_scoped_chat_policy() {
    let env = setup_env();
    let initial = Settings {
        chat: ChatSettings {
            allow_file_edits: true,
            allow_shell: true,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    crate::config::write_settings(&env.config_dir, &initial).unwrap();

    let scratch_info = env
        .manager
        .start_chat_scratchpad_session(&env.sink)
        .await
        .expect("chat scratchpad started");
    // The premise of the pin: the Scratchpad has NO `chat_sessions` row — its
    // tenant evidence is the `scratchpad_sessions` marker alone, which is
    // exactly why a `chat_sessions`-only lookup misroutes it.
    assert!(
        !env.manager
            .driver
            .db
            .clone()
            .expect("the fixture attached its db")
            .chat_session_ids()
            .expect("chat ids")
            .contains(&scratch_info.session_id),
        "premise: the Chat Scratchpad carries no `chat_sessions` marker"
    );
    let coding_info = env
        .manager
        .start_session(
            ScratchDir::in_env_temp("chat-settings-", "space")
                .path()
                .to_path_buf(),
            &env.sink,
        )
        .await
        .expect("coding started");

    let next = Settings {
        file_policy: FilePolicy {
            reads: AccessPolicy::Allow,
            writes: AccessPolicy::Allow,
            shell: AccessPolicy::Allow,
            rules: Vec::new(),
        },
        chat: ChatSettings {
            allow_file_edits: true,
            allow_shell: true,
            file_policy: ChatFilePolicy {
                reads: AccessPolicy::Ask,
                writes: AccessPolicy::Sandboxed,
                shell: AccessPolicy::Ask,
            },
            // THE SWITCH OFF, and the reason is that this test owns the FILE POLICY
            // and nothing else. A Chat fixture's workspace is a temp dir with no
            // canonicalised `chat-workspace/`, so the digest read resolves to no
            // rows no matter what this field says — the switch is what keeps that
            // from reading as "memory is injected here".
            memory_enabled: false,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    let delivered = env.manager.push_config_update(&next).await;
    assert_eq!(delivered, 2);

    let pad_env = env
        .wm
        .test_env_for(&scratch_info.session_id)
        .expect("scratchpad worker env");
    assert_eq!(
        pad_env.file_policy.reads,
        AccessPolicy::Ask,
        "the Chat Scratchpad must keep the SCOPED Chat policy — the global one \
         would widen its reads (Greptile #271)"
    );
    assert_eq!(pad_env.file_policy.writes, AccessPolicy::Sandboxed);
    assert_eq!(pad_env.file_policy.shell, AccessPolicy::Ask);

    // The coding session in the SAME push still gets the global policy — the
    // union must not leak the Chat policy into the coding tenant.
    let coding_env = env.wm.test_env_for(&coding_info.session_id).unwrap();
    assert_eq!(coding_env.file_policy.reads, AccessPolicy::Allow);

    let _ = env.manager.close_session(&scratch_info.session_id).await;
    let _ = env.manager.close_session(&coding_info.session_id).await;
}

#[tokio::test]
async fn a_push_derives_the_chat_policy_from_the_pushed_allowlist() {
    // ADR 0142 + Greptile #281 P1: the tool set is NO LONGER fixed at START —
    // the `config-update` frame carries `enabledTools` — so the pushed
    // `file_policy` must be derived from the allowlist being SENT, not from
    // the start-time snapshot. Both directions:
    //   * toggling an opt-in ON while the session runs: the frame enables the
    //     verb, so the policy keeps the CONFIGURED tier (the old start-time
    //     derivation answered `Allow` — a relaxed policy riding in the same
    //     frame as the tool it relaxes);
    //   * toggling an opt-in OFF: the frame removes the verb, and `Allow` on
    //     an inactive axis is the no-hang rule (`is_tool_enabled` rejects
    //     immediately rather than prompting for a tool the Worker no longer
    //     advertises).
    let env = setup_env();
    let opened = Settings {
        chat: ChatSettings {
            allow_file_edits: false,
            allow_shell: false,
            file_policy: ChatFilePolicy {
                reads: AccessPolicy::Ask,
                writes: AccessPolicy::Sandboxed,
                shell: AccessPolicy::Ask,
            },
            // THE SWITCH OFF, and the reason is that this test owns the FILE POLICY
            // and nothing else. A Chat fixture's workspace is a temp dir with no
            // canonicalised `chat-workspace/`, so the digest read resolves to no
            // rows no matter what this field says — the switch is what keeps that
            // from reading as "memory is injected here".
            memory_enabled: false,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    crate::config::write_settings(&env.config_dir, &opened).unwrap();
    let chat_info = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("chat started with the opt-ins off");
    let started_env = env
        .wm
        .test_env_for(&chat_info.session_id)
        .expect("chat worker env");
    let started_tools = started_env.enabled_tools.clone().unwrap_or_default();
    assert!(
        !started_tools.iter().any(|t| t == "write") && !started_tools.iter().any(|t| t == "bash"),
        "premise of this pin: the started Worker holds neither verb"
    );
    assert_eq!(
        started_env.file_policy.writes,
        AccessPolicy::Allow,
        "premise: an inactive axis starts at `Allow` (the no-hang rule)"
    );

    let enabled = Settings {
        chat: ChatSettings {
            allow_file_edits: true,
            allow_shell: true,
            file_policy: ChatFilePolicy {
                reads: AccessPolicy::Ask,
                writes: AccessPolicy::Sandboxed,
                shell: AccessPolicy::Ask,
            },
            // THE SWITCH OFF, and the reason is that this test owns the FILE POLICY
            // and nothing else. A Chat fixture's workspace is a temp dir with no
            // canonicalised `chat-workspace/`, so the digest read resolves to no
            // rows no matter what this field says — the switch is what keeps that
            // from reading as "memory is injected here".
            memory_enabled: false,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    assert_eq!(env.manager.push_config_update(&enabled).await, 1);
    let chat_env = env.wm.test_env_for(&chat_info.session_id).unwrap();
    assert_eq!(chat_env.file_policy.reads, AccessPolicy::Ask);
    assert_eq!(
        chat_env.file_policy.writes,
        AccessPolicy::Sandboxed,
        "the frame ENABLES `write`/`edit`, so `writes` keeps the configured tier"
    );
    assert_eq!(
        chat_env.file_policy.shell,
        AccessPolicy::Ask,
        "the frame ENABLES `bash`, so `shell` keeps the configured tier"
    );

    let disabled = Settings {
        chat: ChatSettings {
            allow_file_edits: false,
            allow_shell: false,
            file_policy: ChatFilePolicy {
                reads: AccessPolicy::Ask,
                writes: AccessPolicy::Sandboxed,
                shell: AccessPolicy::Ask,
            },
            // THE SWITCH OFF, and the reason is that this test owns the FILE POLICY
            // and nothing else. A Chat fixture's workspace is a temp dir with no
            // canonicalised `chat-workspace/`, so the digest read resolves to no
            // rows no matter what this field says — the switch is what keeps that
            // from reading as "memory is injected here".
            memory_enabled: false,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    assert_eq!(env.manager.push_config_update(&disabled).await, 1);
    let chat_env = env.wm.test_env_for(&chat_info.session_id).unwrap();
    assert_eq!(
        chat_env.file_policy.writes,
        AccessPolicy::Allow,
        "the frame REMOVES the verbs, so the axes relax to `Allow` — no \
         pre-dispatch prompt can hang on a tool the Worker no longer holds"
    );
    assert_eq!(chat_env.file_policy.shell, AccessPolicy::Allow);

    let _ = env.manager.close_session(&chat_info.session_id).await;
}

/// THE ERROR HALF OF ADR 0135's CLOSED WINDOW, driven through the WIRED path.
/// `saving_settings_pushes_chat_file_policy_not_global_policy_to_live_chat_session`
/// (`src-tauri/tests/chat_worker_e2e.rs`) is the pin ADR 0135 names as the window's
/// replacement, and it is a real pin — but it drives a HEALTHY database, so the
/// read that decides "is this session a Chat session?" never failed anywhere in the
/// suite. This one breaks that read and asserts what the breakage does to the
/// policy a live Worker ends up holding.
///
/// WHY HERE AND NOT IN `tests/fail_closed.rs`: `live_chat_session_ids` is
/// `pub(super)`, so an integration test cannot name it — this file is a `#[path]`
/// child of `chat_session.rs`, which is what makes it visible — and the property
/// worth pinning is the CONSEQUENCE at the push, not the snapshot's type.
/// `fail_closed.rs` pins the type (and its own premise) directly.
///
/// WHAT A READER MUST NOT TAKE FROM THE GREEN: the frame still DELIVERS
/// (`delivered == 1`), because the degradation is deliberate — `push_config_update`
/// returns `usize` and its chain (`save_settings_and_push` → `save_settings`) rules
/// the push best-effort, so a failed read is logged at `router.rs` and the push
/// continues with the GLOBAL policy. The leak is therefore visible in the log and
/// no longer silent; it is not gone, and this test records that rather than
/// pretending the absorption fixed it.
#[tokio::test]
async fn a_failed_chat_marker_read_degrades_the_push_to_the_global_policy_loudly() {
    let env = setup_env();
    let initial = Settings {
        chat: ChatSettings {
            allow_file_edits: true,
            allow_shell: true,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    crate::config::write_settings(&env.config_dir, &initial).unwrap();

    let chat_info = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("chat started");

    // THE PREMISE, asserted separately: while the marker table is intact the push
    // routes the Chat Worker to the NARROWED policy. Without this the assertion
    // below could pass for a Worker that was simply never routed.
    let healthy = Settings {
        file_policy: FilePolicy {
            reads: AccessPolicy::Allow,
            writes: AccessPolicy::Allow,
            shell: AccessPolicy::Allow,
            rules: Vec::new(),
        },
        ..Settings::default()
    };
    assert_eq!(
        env.manager.push_config_update(&healthy).await,
        1,
        "the frame reached the one live Worker"
    );
    assert_eq!(
        env.wm
            .test_env_for(&chat_info.session_id)
            .unwrap()
            .file_policy
            .reads,
        AccessPolicy::Sandboxed,
        "the premise: a live Chat Worker holds its NARROWED policy while the marker \
         read works"
    );

    // A second RAW connection to the same file, because `Db::conn` is private and
    // the `Db`'s own handle must not be what breaks the read — the idiom is
    // `commands/history/tests/mod.rs`'s `DROP TABLE messages`.
    {
        let conn = rusqlite::Connection::open(&env.db_path).expect("raw open of the fixture db");
        conn.execute("DROP TABLE chat_sessions", [])
            .expect("drop the table the Chat marker read selects from");
    }

    let degraded = env.manager.push_config_update(&healthy).await;
    assert_eq!(
        degraded, 1,
        "the push is BEST-EFFORT by `save_settings`' own contract, so a failed marker \
         read must not turn a SAVE that succeeded into a lost frame"
    );
    assert_eq!(
        env.wm
            .test_env_for(&chat_info.session_id)
            .unwrap()
            .file_policy
            .reads,
        AccessPolicy::Allow,
        "A FAILED Chat marker READ DEGRADES THE LIVE WORKER TO THE GLOBAL POLICY — the \
         empty id set makes `file_policy_for_push`'s `contains` branch never fire. That \
         is the security direction (ADR 0135's closed window) and it is what the \
         `tracing`-equivalent `eprintln!` at the absorb site exists to make visible; \
         this assertion is the record that the degradation is real, not hypothetical."
    );

    let _ = env.manager.close_session(&chat_info.session_id).await;
}

#[tokio::test]
async fn push_config_update_keeps_inactive_chat_axes_allow_when_verbs_were_not_enabled_at_start() {
    let env = setup_env();
    let chat_info = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("chat started with default read-only tools");

    let next = Settings {
        chat: ChatSettings {
            allow_file_edits: true,
            allow_shell: true,
            file_policy: ChatFilePolicy {
                reads: AccessPolicy::Ask,
                writes: AccessPolicy::Sandboxed,
                shell: AccessPolicy::Ask,
            },
            // THE SWITCH OFF, and the reason is that this test owns the FILE POLICY
            // and nothing else. A Chat fixture's workspace is a temp dir with no
            // canonicalised `chat-workspace/`, so the digest read resolves to no
            // rows no matter what this field says — the switch is what keeps that
            // from reading as "memory is injected here".
            memory_enabled: false,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    assert_eq!(env.manager.push_config_update(&next).await, 1);

    let chat_env = env.wm.test_env_for(&chat_info.session_id).unwrap();
    assert_eq!(chat_env.file_policy.reads, AccessPolicy::Ask);
    assert_eq!(
        chat_env.file_policy.writes,
        AccessPolicy::Sandboxed,
        "ADR 0142: `allow_file_edits` is ON in `next`, so the PUSHED allowlist \
         carries `write`/`edit` and the policy keeps the configured tier. The \
         old start-time derivation answered `Allow` here only because it never \
         saw the toggled-on verbs — and the frame simultaneously ENABLED them, \
         which is the Greptile #281 P1 hazard: a relaxed policy riding in the \
         same frame as the tool it relaxes."
    );
    assert_eq!(
        chat_env.file_policy.shell,
        AccessPolicy::Ask,
        "same for `bash`: enabled by the same frame, so `shell` keeps its tier"
    );

    let _ = env.manager.close_session(&chat_info.session_id).await;
}

#[tokio::test]
async fn chat_with_subagents_only_preserves_writes_and_shell_file_policy() {
    // A Chat session with `allow_subagents: true` can delegate `write`/`edit`/
    // `bash` to a child via the explicit `tools` argument, and children inherit
    // the parent's `FilePolicy`. Even when `allow_file_edits` and `allow_shell`
    // are both off, the parent MUST keep `Sandboxed` writes and `Ask` shell at
    // start AND across a subsequent `push_config_update` after toggling
    // `allow_subagents` back off (because the live Worker still holds `subagent`).
    let env = setup_env();
    let initial = Settings {
        chat: ChatSettings {
            allow_file_edits: false,
            allow_shell: false,
            allow_subagents: true,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    crate::config::write_settings(&env.config_dir, &initial).unwrap();

    let chat_info = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("chat started with subagents only");
    let started_env = env.wm.test_env_for(&chat_info.session_id).unwrap();
    assert!(started_env.subagent_enabled);
    assert_eq!(started_env.file_policy.reads, AccessPolicy::Sandboxed);
    assert_eq!(started_env.file_policy.writes, AccessPolicy::Sandboxed);
    assert_eq!(started_env.file_policy.shell, AccessPolicy::Ask);

    // Toggling `allow_subagents` off later DOES remove `subagent` from the
    // pushed allowlist now (ADR 0142: the push recomputes the list from
    // Settings), so the policy follows the pushed list: no active verb keeps
    // its tier, and an inactive one stays `Allow` — the no-hang rule.
    let toggled_off = Settings {
        chat: ChatSettings {
            allow_file_edits: false,
            allow_shell: false,
            allow_subagents: false,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    assert_eq!(env.manager.push_config_update(&toggled_off).await, 1);
    let pushed_env = env.wm.test_env_for(&chat_info.session_id).unwrap();
    assert_eq!(
        pushed_env.file_policy.writes,
        AccessPolicy::Allow,
        "the pushed allowlist no longer carries `subagent`/`write`/`edit`, so \
         `writes` relaxes to `Allow` — `is_tool_enabled` rejects the verbs \
         without hanging on a prompt"
    );
    assert_eq!(pushed_env.file_policy.shell, AccessPolicy::Allow);

    let _ = env.manager.close_session(&chat_info.session_id).await;
}

/// THE GREPTILE #281 P1 (Chat cannot enable delegation): the Worker builds
/// the subagent dispatcher CONDITIONALLY at START (`worker/core.rs`:
/// `env.subagent_enabled.then(…)`), and the `config-update` frame carries no
/// field for it — so a Chat session started with `allow_subagents: false` can
/// never gain delegation live, and the push must stay HONEST about that: the
/// pushed prompt keeps saying "No subagents" rather than advertising a
/// delegation route that does not exist. Enabling delegation takes a restart,
/// which is the documented bound. (The pushed allowlist DOES carry `subagent`
/// — the engine's `is_tool_enabled` gate refuses the dispatch while no
/// dispatcher exists, so the verb is advertised-but-refused, never
/// executable.)
#[tokio::test]
async fn a_push_keeps_the_no_subagents_posture_for_a_session_started_without_delegation() {
    let env = setup_env();
    // The session's START posture is what the push must stay honest about:
    // `allow_subagents: false` on disk at start, so no dispatcher exists.
    let start_settings = Settings {
        chat: ChatSettings {
            allow_subagents: false,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    crate::config::write_settings(&env.config_dir, &start_settings).unwrap();
    let chat_info = env
        .manager
        .start_chat_session(&env.sink)
        .await
        .expect("chat started with the default (no delegation) posture");
    assert!(
        !env.wm
            .test_env_for(&chat_info.session_id)
            .unwrap()
            .subagent_enabled,
        "premise: no dispatcher exists for this session"
    );

    let next = Settings {
        chat: ChatSettings {
            allow_subagents: false,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    assert_eq!(env.manager.push_config_update(&next).await, 1);

    let chat_ids = {
        let mut s = std::collections::HashSet::new();
        s.insert(chat_info.session_id.clone());
        s
    };
    let values = super::super::push_values::push_values_for(
        &env.manager,
        &next,
        &chat_ids,
        std::slice::from_ref(&chat_info.session_id),
    )
    .await
    .get(&chat_info.session_id)
    .cloned()
    .expect("the chat's values");
    assert!(
        values
            .system_prompt
            .contains("No subagents and no MCP servers"),
        "the pushed prompt keeps the honest no-delegation posture: {}",
        &values.system_prompt[..300.min(values.system_prompt.len())]
    );
    assert!(
        !values.system_prompt.contains("Delegate work to subagents"),
        "and never promises a delegation route the Worker cannot honour"
    );

    let _ = env.manager.close_session(&chat_info.session_id).await;
}

/// THE SCOPE OF THE MARKER UNION (Greptile #271, the second half of D2).
///
/// Round 1 widened the push's tenant set to `chat_sessions` UNION
/// `scratchpad_sessions`, and that UNION WAS UNFILTERED — so a Space
/// Scratchpad's marker joined it too. A Space Scratchpad starts on the GLOBAL
/// policy BY DESIGN (`start_scratchpad_session` builds its overrides with
/// `..SessionStartOverrides::default_main()` and sets no `file_policy`), while a
/// Chat Scratchpad claims with the Chat workspace and is started with
/// `settings.chat`'s scoped policy. Routing the Space one through the Chat branch
/// therefore OVERRIDES that design choice in whichever direction
/// `settings.chat` differs from `settings.file_policy`: TIGHTENING it when Chat is
/// the narrower of the two, or WIDENING it past plain coding when Chat is the
/// broader. Both halves of that are asserted below, and the direction is the
/// reviewer's point rather than decoration — a filter that merely happened to
/// exclude it here would hide a real leak the moment the two policies swapped.
///
/// The premise half of this test is the same shape as the previous one: the
/// Scratchpad must carry a `scratchpad_sessions` marker and NO `chat_sessions`
/// row, because that is the whole reason an unfiltered marker union reaches it at
/// all.
#[tokio::test]
async fn push_config_update_leaves_a_space_scratchpad_on_the_global_policy() {
    let env = setup_env();
    let initial = Settings {
        chat: ChatSettings {
            allow_file_edits: true,
            allow_shell: true,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    crate::config::write_settings(&env.config_dir, &initial).unwrap();
    let db = env
        .manager
        .driver
        .db
        .clone()
        .expect("the fixture attached its db");

    let scratch_info = env
        .manager
        .start_chat_scratchpad_session(&env.sink)
        .await
        .expect("chat scratchpad started");
    let space_dir = ScratchDir::in_env_temp("chat-settings-", "space");
    let space_info = env
        .manager
        .start_scratchpad_session(space_dir.path().to_path_buf(), &env.sink)
        .await
        .expect("space scratchpad started");

    // THE PREMISE, and it is three facts, not one. (1) The Space Scratchpad's
    // marker IS in the UNFILTERED table — the read an unfiltered union extends
    // from. Without this the test could pass on a fixture that never seeded a
    // Space Scratchpad at all.
    assert!(
        db.scratchpad_session_ids()
            .expect("the unfiltered marker read")
            .contains(&space_info.session_id),
        "premise: the Space Scratchpad carries a `scratchpad_sessions` marker, which is \
         exactly what an UNFILTERED union lets it through"
    );
    // (2) …and it carries NO `chat_sessions` row, so the unfiltered union is the
    //     only thing that can reach it.
    assert!(
        !db.chat_session_ids()
            .expect("the chat marker read")
            .contains(&space_info.session_id),
        "premise: the Space Scratchpad has no `chat_sessions` marker of its own"
    );
    // (3) …and the Chat Scratchpad's marker is there too, in the SAME table. The
    //     distinction the fix must draw is per-MARKER, not per-table, so both
    //     markers being present is what makes the assertions below the whole test.
    assert!(
        db.scratchpad_session_ids()
            .expect("the unfiltered marker read")
            .contains(&scratch_info.session_id),
        "premise: the Chat Scratchpad's marker rides the SAME table"
    );

    // THE PUSH SETTINGS, deliberately pointing the two policies in OPPOSITE
    // directions: `settings.chat` is NARROWER than the global one on every axis,
    // so the wrong branch TIGHTENS the Space Scratchpad and the assertion below
    // can only fail on a misrouting.
    let next = Settings {
        file_policy: FilePolicy {
            reads: AccessPolicy::Allow,
            writes: AccessPolicy::Allow,
            shell: AccessPolicy::Allow,
            rules: Vec::new(),
        },
        chat: ChatSettings {
            allow_file_edits: true,
            allow_shell: true,
            file_policy: ChatFilePolicy {
                reads: AccessPolicy::Ask,
                writes: AccessPolicy::Sandboxed,
                shell: AccessPolicy::Ask,
            },
            // THE SWITCH OFF, and the reason is that this test owns the FILE POLICY
            // and nothing else. A Chat fixture's workspace is a temp dir with no
            // canonicalised `chat-workspace/`, so the digest read resolves to no
            // rows no matter what this field says — the switch is what keeps that
            // from reading as "memory is injected here".
            memory_enabled: false,
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    assert_eq!(
        env.manager.push_config_update(&next).await,
        2,
        "both Scratchpad Workers must still receive the frame"
    );

    let space_env = env
        .wm
        .test_env_for(&space_info.session_id)
        .expect("the Space Scratchpad's Worker env");
    assert_eq!(
        space_env.file_policy.reads,
        AccessPolicy::Allow,
        "A SPACE Scratchpad runs the GLOBAL file policy by design, so a Settings save must \
         leave it there — routing it through the Chat branch TIGHTENED its reads to Ask \
         (Greptile #271)"
    );
    assert_eq!(
        space_env.file_policy.writes,
        AccessPolicy::Allow,
        "and its writes stay the global ones rather than Chat's `Sandboxed`"
    );
    assert_eq!(
        space_env.file_policy.shell,
        AccessPolicy::Allow,
        "and its shell stays the global one rather than Chat's `Ask`"
    );

    // THE OTHER DIRECTION, driven straight through the seam the misrouting lives
    // in, because a Worker already started cannot be re-tightened by a later push
    // (its tool set is fixed at start — the same fact
    // `push_config_update_keeps_configured_policy_when_a_chat_verb_is_disabled`
    // records). With the CHAT policy the BROADER one, an unfiltered union WIDENS a
    // Space Scratchpad past plain coding instead of narrowing it — the second half
    // of the reviewer's point, which the fixture above cannot show.
    let wider = Settings {
        file_policy: FilePolicy {
            reads: AccessPolicy::Sandboxed,
            writes: AccessPolicy::Sandboxed,
            shell: AccessPolicy::Ask,
            rules: Vec::new(),
        },
        chat: ChatSettings {
            allow_file_edits: true,
            allow_shell: true,
            file_policy: ChatFilePolicy {
                reads: AccessPolicy::Allow,
                writes: AccessPolicy::Allow,
                shell: AccessPolicy::Allow,
            },
            ..ChatSettings::default()
        },
        ..Settings::default()
    };
    let space_id = space_info.session_id.clone();
    let chat_pad_id = scratch_info.session_id.clone();
    // THE KEY MISMATCH GUARD, first: the scoped read must be able to see the Chat
    // Scratchpad's marker at all. A derivation that silently missed the key would
    // EMPTY the set, which fails the Chat branch below — and that failure is
    // indistinguishable from "no Scratchpads exist" unless this line separates
    // them. ONE READ OF THE SET, so all three assertions read the same snapshot.
    let pushed = env
        .manager
        .live_chat_session_ids()
        .await
        .expect("the pushed set reads");
    assert!(
        pushed.contains(&chat_pad_id),
        "premise: the Chat Scratchpad's marker IS in the pushed set — a workspace-key \
         derivation that silently missed it would empty the set and regress D2"
    );
    assert!(
        !pushed.contains(&space_id),
        "and the Space Scratchpad is NOT in it — the two markers are in the SAME table, \
         so the distinction is per-MARKER and not per-table: {pushed:?}"
    );
    // THE KEY-AGREEMENT PIN, and it is the one assertion here that crosses the two
    // units the scoping split apart: `Db::chat_session_ids_with_scratchpads_for`
    // (`storage/db/`) spells the workspace dir name itself, because `agent`'s
    // `mod session;` is private and it cannot import `chat_workspace`'s constant. If
    // those two spellings ever diverge the set goes EMPTY — and an empty set routes
    // NOBODY to the Chat branch, so every assertion above would still pass while the
    // D2 fix was gone. This is what notices, through the REAL start path.
    let derived = db
        .chat_session_ids_with_scratchpads_for(env._app_data.path())
        .expect("the derived-key read");
    assert!(
        derived.contains(&chat_pad_id) && !derived.contains(&space_id),
        "the storage-side key derivation lands the SAME two markers the start path \
         claimed — a divergence between the two units' spellings of the workspace dir \
         name empties the pushed set: {derived:?}"
    );
    assert_eq!(
        env.manager
            .file_policy_for_push(&space_id, &pushed, &wider)
            .reads,
        AccessPolicy::Sandboxed,
        "the Space Scratchpad keeps the GLOBAL policy on the other side of the same seam, \
         so an over-broad `settings.chat` cannot WIDEN it past plain coding"
    );
    assert_eq!(
        env.manager
            .file_policy_for_push(&chat_pad_id, &pushed, &wider)
            .reads,
        AccessPolicy::Allow,
        "and the Chat Scratchpad still takes the SCOPED branch — narrowing the filter must \
         not empty it"
    );

    let _ = env.manager.close_session(&space_info.session_id).await;
    let _ = env.manager.close_session(&scratch_info.session_id).await;
}
