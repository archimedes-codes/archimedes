//! Tests for the external ACP session routing (moved from `mod.rs` inline
//! tests to keep the file-size ledger happy — plan §4.9).

mod subagent;
mod subagent_guards;

use super::*;
use crate::agent::harness::{Model, DEFAULT_CONTEXT_WINDOW};
use crate::storage::Db;
use tempfile::TempDir;

fn dummy_model() -> Model {
    Model {
        id: "m1".to_string(),
        provider: "p1".to_string(),
        base_url: "http://localhost".to_string(),
        api_key: String::new(),
        context_window: DEFAULT_CONTEXT_WINDOW,
        max_output_tokens: None,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: false,
        thinking_levels: vec![],
        api: None,
    }
}

#[tokio::test]
async fn prepare_native_after_handoff_requires_parked_flag_and_rejects_chat() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let mut mgr = SessionManager::new(dir.path().to_path_buf());
    mgr.attach_db(Arc::clone(&db));

    // 1. Stopped native session with config_state but parked_native_handoff = false:
    // must NOT attempt resume_native_session (which would fail without WorkerManager).
    mgr.with_session_entry("stopped-native", |s| {
        s.config_state = Some(NativeConfigState {
            model: dummy_model(),
            thinking_level: None,
        });
        s.parked_native_handoff = false;
    });
    assert!(mgr
        .prepare_native_after_handoff("stopped-native")
        .await
        .unwrap()
        .is_none());

    // 2. Chat session with parked_native_handoff = true: defense-in-depth rejects it.
    let chat_info = SessionInfo {
        session_id: "chat-1".to_string(),
        cwd: dir.path().to_path_buf(),
        capabilities: json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    };
    db.record_session(&chat_info).unwrap();
    db.record_chat_session("chat-1").unwrap();
    mgr.with_session_entry("chat-1", |s| {
        s.parked_native_handoff = true;
    });
    let err = mgr
        .prepare_native_after_handoff("chat-1")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Chat sessions"));
}

#[tokio::test]
async fn try_close_external_respects_parked_flag_and_ignores_stopped_native() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let mut mgr = SessionManager::new(dir.path().to_path_buf());
    mgr.attach_db(Arc::clone(&db));

    mgr.with_session_entry("stopped-native", |s| {
        s.config_state = Some(NativeConfigState {
            model: dummy_model(),
            thinking_level: None,
        });
    });
    assert!(!mgr.try_close_external("stopped-native").await);

    mgr.with_session_entry("parked-native", |s| {
        s.config_state = Some(NativeConfigState {
            model: dummy_model(),
            thinking_level: None,
        });
        s.parked_native_handoff = true;
    });
    assert!(mgr.try_close_external("parked-native").await);
    assert_eq!(
        mgr.with_session("parked-native", |s| (
            s.config_state.is_some(),
            s.parked_native_handoff
        )),
        Some((false, false))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn external_facade_releases_the_guard_while_a_prompt_is_blocked() {
    use crate::agent::acp::client::{AcpClient, AcpClientCallbacks};
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let dir = TempDir::new().unwrap();
    let space = dir.path().join("space");
    let requested = dir.path().join("requested");
    std::fs::create_dir_all(&space).unwrap();
    std::fs::create_dir_all(&requested).unwrap();
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let session_id = "ext-blocked-facade";
    db.record_session(&SessionInfo {
        session_id: session_id.to_string(),
        cwd: space.clone(),
        capabilities: json!({ "model": "test-acp/m1", "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .unwrap();
    db.set_session_harness(session_id, Some("test-acp"), Some("ext-session"))
        .unwrap();

    let mut catalog = crate::agent::harness::ModelCatalog::default();
    catalog.models.push(Model {
        id: "m1".to_string(),
        provider: "test-acp".to_string(),
        base_url: "acp://test-acp".to_string(),
        api_key: String::new(),
        context_window: DEFAULT_CONTEXT_WINDOW,
        max_output_tokens: None,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: false,
        thinking_levels: vec![],
        api: Some("openai-completions".to_string()),
    });
    std::fs::write(
        dir.path().join("settings.json"),
        serde_json::to_string(&json!({
            "defaultModel": "test-acp/m1",
            "sessionNamingEnabled": false,
            "externalHarnesses": [{
                "id": "test-acp",
                "name": "Test ACP",
                "command": "/nonexistent/acp/harness",
                "enabled": true,
                "models": ["m1"]
            }]
        }))
        .unwrap(),
    )
    .unwrap();

    let (client_read, server_write) = tokio::io::duplex(4096);
    let (mut client_to_server_read, client_write) = tokio::io::duplex(4096);
    let client = Arc::new(AcpClient::from_io(
        client_read,
        client_write,
        None,
        AcpClientCallbacks::default(),
    ));
    let mut mgr = SessionManager::new(dir.path().to_path_buf());
    mgr.attach_db(Arc::clone(&db));
    mgr.set_catalog(catalog);
    let turn_active = mgr
        .acp_manager
        .insert_test_session(session_id, space.clone(), false, client);
    let mgr = Arc::new(mgr);

    let prompt_manager = Arc::clone(&mgr);
    let prompt = tokio::spawn(async move {
        prompt_manager
            .send_prompt_with_images(session_id, "blocked".to_string(), Vec::new())
            .await
    });

    let mut reader = BufReader::new(&mut client_to_server_read);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let request: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(request["method"], "session/prompt");
    let prompt_id = request["id"].clone();
    assert!(
        turn_active.load(Ordering::SeqCst),
        "the facade prompt marks the ACP turn active"
    );

    let restart_manager = Arc::clone(&mgr);
    let restart = tokio::spawn(async move {
        restart_manager
            .change_execution_directory(session_id, &requested, true, &sink_for_test())
            .await
    });
    let restart_error = tokio::time::timeout(Duration::from_secs(2), restart)
        .await
        .expect("directory restart must not wait for the blocked prompt")
        .unwrap()
        .unwrap_err();
    assert!(
        restart_error.to_string().contains("active ACP session"),
        "{restart_error}"
    );
    assert!(mgr.acp_manager.is_live(session_id));
    assert!(
        turn_active.load(Ordering::SeqCst),
        "the refused restart leaves turn_active set"
    );

    let mut server_write = server_write;
    mgr.cancel_session(session_id).await.unwrap();
    let mut cancel_line = String::new();
    reader.read_line(&mut cancel_line).await.unwrap();
    let cancel: Value = serde_json::from_str(&cancel_line).unwrap();
    assert_eq!(cancel["method"], "session/cancel");
    let cancelled = json!({
        "jsonrpc": "2.0",
        "id": prompt_id,
        "result": { "stopReason": "cancelled" }
    });
    server_write
        .write_all(format!("{cancelled}\n").as_bytes())
        .await
        .unwrap();
    server_write.flush().await.unwrap();
    let stop = tokio::time::timeout(Duration::from_secs(5), prompt)
        .await
        .expect("cancel interrupts the facade prompt")
        .unwrap()
        .unwrap();
    assert_eq!(stop, StopReason::Cancelled);
    assert!(!turn_active.load(Ordering::SeqCst));

    // Start a second blocked prompt through the same public facade. Close must
    // acquire the released guard and fail its pending response through the
    // client transport, rather than waiting for the ACP turn to answer.
    let prompt_manager = Arc::clone(&mgr);
    let prompt = tokio::spawn(async move {
        prompt_manager
            .send_prompt_with_images(session_id, "blocked again".to_string(), Vec::new())
            .await
    });
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let request: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(request["method"], "session/prompt");
    assert!(turn_active.load(Ordering::SeqCst));

    let close_manager = Arc::clone(&mgr);
    let close = tokio::spawn(async move { close_manager.close_session(session_id).await });
    tokio::time::timeout(Duration::from_secs(5), close)
        .await
        .expect("close must not wait for the blocked prompt")
        .unwrap()
        .unwrap();
    let prompt_result = tokio::time::timeout(Duration::from_secs(5), prompt)
        .await
        .expect("close interrupts the facade prompt")
        .unwrap();
    assert!(prompt_result.is_err(), "{prompt_result:?}");
    assert!(!turn_active.load(Ordering::SeqCst));
    drop(server_write);
}

fn sink_for_test() -> Arc<dyn EventSink> {
    struct NullSink;
    impl EventSink for NullSink {
        fn emit(&self, _event: &str, _payload: Value) {}
    }
    Arc::new(NullSink)
}

#[tokio::test]
async fn try_send_prompt_external_clears_ready_on_accepted_prompt_only() {
    use crate::agent::acp::client::{AcpClient, AcpClientCallbacks};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let dir = TempDir::new().unwrap();
    let space = dir.path().join("space");
    std::fs::create_dir_all(&space).unwrap();
    let space_str = space.to_string_lossy().to_string();

    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let mut mgr = SessionManager::new(dir.path().to_path_buf());
    mgr.attach_db(Arc::clone(&db));

    let session_id = "ext-ready-1";
    db.record_session(&SessionInfo {
        session_id: session_id.to_string(),
        cwd: space.clone(),
        capabilities: json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .unwrap();
    let task = db
        .create_task(&space_str, "ACP done mark task", None, Some("research"))
        .unwrap();
    db.link_session(&task.id, session_id, Some("research"))
        .unwrap();
    assert!(db
        .set_session_ready(session_id, Some(true), Some("approved"))
        .unwrap());

    // Wire a live duplex-backed ACP client with `supports_images = false`.
    let (server_to_client_read, mut server_to_client_write) = tokio::io::duplex(4096);
    let (client_to_server_read, client_to_server_write) = tokio::io::duplex(4096);
    let client = Arc::new(AcpClient::from_io(
        server_to_client_read,
        client_to_server_write,
        None,
        AcpClientCallbacks::default(),
    ));
    mgr.acp_manager
        .insert_test_session(session_id, space.clone(), false, client);

    let is_card_ready = || {
        db.get_board(&space_str)
            .unwrap()
            .into_iter()
            .flat_map(|col| col.tasks)
            .find(|c| c.task.id == task.id)
            .unwrap()
            .ready
    };
    assert!(is_card_ready(), "precondition: ready mark must start true");

    // 1. A rejected external prompt (unsupported image) must NOT clear the done mark.
    let img = ImagePayload {
        name: "shot.png".to_string(),
        mime_type: "image/png".to_string(),
        data: "aGVsbG8=".to_string(),
        size_bytes: 5,
    };
    let err = mgr
        .send_prompt_with_images(session_id, "look at this".to_string(), vec![img])
        .await
        .unwrap_err();
    assert!(matches!(err, SessionError::InvalidPrompt { .. }), "{err:?}");
    assert!(
        is_card_ready(),
        "rejected external prompt must leave saved ready mark intact"
    );

    // 2. An accepted external prompt must clear the saved ready mark before dispatch.
    let server_task = tokio::spawn(async move {
        let mut reader = BufReader::new(client_to_server_read);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let req: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(req["method"], "session/prompt");
        let resp = json!({
            "jsonrpc": "2.0",
            "id": req["id"],
            "result": { "stopReason": "end_turn" }
        });
        server_to_client_write
            .write_all(format!("{resp}\n").as_bytes())
            .await
            .unwrap();
        server_to_client_write.flush().await.unwrap();
    });

    let stop = mgr
        .send_prompt_with_images(session_id, "continue work".to_string(), Vec::new())
        .await
        .unwrap();
    assert_eq!(stop, StopReason::EndTurn);
    server_task.await.unwrap();

    assert!(
        !is_card_ready(),
        "accepted external prompt must clear saved ready mark"
    );
    let advice = db.workflow_advance_advice(session_id, None, None).unwrap();
    assert_eq!(
        advice.reason, "unclaimed",
        "cleared ready mark must read as unclaimed"
    );
}

#[test]
fn parse_external_capabilities_accepts_objects_and_rejects_malformed_or_non_object() {
    let parsed = parse_external_capabilities("s-ok", r#"{"model":"test-acp/m1"}"#).unwrap();
    assert_eq!(
        parsed.get("model").and_then(Value::as_str),
        Some("test-acp/m1")
    );

    let syntax_err = parse_external_capabilities("s-syntax", "{not-json").unwrap_err();
    assert!(
        matches!(syntax_err, SessionError::Io(ref msg) if msg.contains("s-syntax")),
        "{syntax_err:?}"
    );

    for raw in ["null", "[]", "42", "\"text\"", "true"] {
        let err = parse_external_capabilities("s-nonobj", raw).unwrap_err();
        assert!(
            matches!(err, SessionError::Io(ref msg) if msg.contains("s-nonobj")),
            "raw={raw} -> {err:?}"
        );
    }
}

fn acp_model(provider: &str, id: &str) -> Model {
    Model {
        id: id.to_string(),
        provider: provider.to_string(),
        base_url: format!("acp://{provider}"),
        api_key: String::new(),
        context_window: DEFAULT_CONTEXT_WINDOW,
        max_output_tokens: None,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: true,
        thinking_levels: vec!["low".to_string(), "high".to_string()],
        api: Some("openai-completions".to_string()),
    }
}

fn fake_acp_settings_json(harness_id: &str, command: &str, args: Vec<&str>) -> String {
    serde_json::to_string(&json!({
        "defaultModel": format!("{harness_id}/m1"),
        "sessionNamingEnabled": false,
        "externalHarnesses": [{
            "id": harness_id,
            "name": "Test ACP",
            "command": command,
            "args": args,
            "env": { "ARCHIMEDES_FAKE_ACP": "1" },
            "enabled": true,
            "models": ["m1"]
        }]
    }))
    .unwrap()
}

struct RecordingSink {
    events: std::sync::Mutex<Vec<(String, Value)>>,
}

impl RecordingSink {
    fn new() -> Self {
        Self {
            events: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn clear(&self) {
        self.events.lock().unwrap().clear();
    }

    fn snapshot(&self) -> Vec<(String, Value)> {
        self.events.lock().unwrap().clone()
    }
}

impl EventSink for RecordingSink {
    fn emit(&self, event: &str, payload: Value) {
        self.events
            .lock()
            .unwrap()
            .push((event.to_string(), payload));
    }
}

fn record_test_session(db: &Db, id: &str, cwd: &Path, capabilities: Value) {
    db.record_session(&SessionInfo {
        session_id: id.to_string(),
        cwd: cwd.to_path_buf(),
        capabilities,
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .unwrap();
}

struct LiveAcpEnv {
    dir: TempDir,
    space: PathBuf,
    requested: PathBuf,
    db: Arc<Db>,
    mgr: SessionManager,
    sink_rec: Arc<RecordingSink>,
    sink: Arc<dyn EventSink>,
}

fn setup_live_acp_env() -> LiveAcpEnv {
    let dir = TempDir::new().unwrap();
    let space = dir.path().join("space");
    let requested = dir.path().join("requested");
    std::fs::create_dir_all(&space).unwrap();
    std::fs::create_dir_all(&requested).unwrap();
    let space = std::fs::canonicalize(space).unwrap();
    let requested = std::fs::canonicalize(requested).unwrap();

    let exe = std::env::current_exe().unwrap().display().to_string();
    std::fs::write(
        dir.path().join("settings.json"),
        fake_acp_settings_json(
            "test-acp",
            &exe,
            vec![
                "--exact",
                "agent::acp::restart::tests::fake_acp_child",
                "--nocapture",
            ],
        ),
    )
    .unwrap();

    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let mut catalog = crate::agent::harness::ModelCatalog::default();
    catalog.models.push(acp_model("test-acp", "m1"));
    catalog.default_model = Some("test-acp/m1".to_string());

    let sink_rec = Arc::new(RecordingSink::new());
    let sink: Arc<dyn EventSink> = sink_rec.clone();
    let mut mgr = SessionManager::new(dir.path().to_path_buf());
    mgr.attach_db(Arc::clone(&db));
    mgr.set_catalog(catalog);
    mgr.set_sink(Arc::clone(&sink));
    LiveAcpEnv {
        dir,
        space,
        requested,
        db,
        mgr,
        sink_rec,
        sink,
    }
}

#[tokio::test]
async fn external_capabilities_errors_fail_closed_across_resume_restart_and_config() {
    let dir = TempDir::new().unwrap();
    let space = dir.path().join("space");
    let requested = dir.path().join("requested");
    std::fs::create_dir_all(&space).unwrap();
    std::fs::create_dir_all(&requested).unwrap();

    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let mut catalog = crate::agent::harness::ModelCatalog::default();
    catalog.models.push(acp_model("test-acp", "m1"));
    std::fs::write(
        dir.path().join("settings.json"),
        fake_acp_settings_json("test-acp", "/nonexistent/acp/harness", vec![]),
    )
    .unwrap();

    let mut mgr = SessionManager::new(dir.path().to_path_buf());
    mgr.attach_db(Arc::clone(&db));
    mgr.set_catalog(catalog);
    let sink = sink_for_test();

    for (session_id, bad_json) in [("bad-syntax", "{broken"), ("bad-array", "[]")] {
        record_test_session(&db, session_id, &space, json!({}));
        db.set_session_harness(session_id, Some("test-acp"), Some("ext-1"))
            .unwrap();
        db.update_session_capabilities(session_id, bad_json)
            .unwrap();

        let resume_err = mgr
            .try_resume_external_session_locked(session_id, &sink)
            .await
            .unwrap_err();
        assert!(matches!(resume_err, SessionError::Io(_)), "{resume_err:?}");

        let restart_err = mgr
            .restart_external_execution_directory(session_id, &requested, &space)
            .await
            .unwrap_err();
        assert!(
            matches!(restart_err, SessionError::Io(_)),
            "{restart_err:?}"
        );

        let model_err = mgr
            .try_set_config_option_external(session_id, "model", "test-acp/m1", &sink)
            .await
            .unwrap_err();
        assert!(matches!(model_err, SessionError::Io(_)), "{model_err:?}");

        let thought_err = mgr
            .try_set_config_option_external(session_id, "thought_level", "high", &sink)
            .await
            .unwrap_err();
        assert!(
            matches!(thought_err, SessionError::Io(_)),
            "{thought_err:?}"
        );
    }
}

#[test]
fn mark_and_clear_pending_handoff_preserve_malformed_capabilities_column() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let mut mgr = SessionManager::new(dir.path().to_path_buf());
    mgr.attach_db(Arc::clone(&db));

    let bad_id = "bad-caps-handoff";
    record_test_session(&db, bad_id, dir.path(), json!({}));
    db.update_session_capabilities(bad_id, "{corrupt").unwrap();

    mgr.mark_pending_handoff(bad_id);
    assert!(mgr.pending_handoffs.lock().unwrap().contains(bad_id));
    assert_eq!(
        db.session(bad_id).unwrap().unwrap().capabilities_json,
        "{corrupt"
    );

    assert!(mgr.clear_pending_handoff(bad_id));
    assert!(!mgr.pending_handoffs.lock().unwrap().contains(bad_id));
    assert_eq!(
        db.session(bad_id).unwrap().unwrap().capabilities_json,
        "{corrupt"
    );

    let good_id = "good-caps-handoff";
    record_test_session(&db, good_id, dir.path(), json!({ "model": "test-acp/m1" }));
    mgr.mark_pending_handoff(good_id);
    let marked: Value =
        serde_json::from_str(&db.session(good_id).unwrap().unwrap().capabilities_json).unwrap();
    assert_eq!(marked["pendingHandoff"], json!(true));
    assert_eq!(marked["model"], json!("test-acp/m1"));

    assert!(mgr.clear_pending_handoff(good_id));
    let cleared: Value =
        serde_json::from_str(&db.session(good_id).unwrap().unwrap().capabilities_json).unwrap();
    assert!(cleared.get("pendingHandoff").is_none());
    assert_eq!(cleared["model"], json!("test-acp/m1"));
}

#[tokio::test]
async fn native_pending_handoffs_parity_and_prepare_native_after_handoff() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let mut mgr = SessionManager::new(dir.path().to_path_buf());
    mgr.attach_db(Arc::clone(&db));

    let sid = "native-handoff-parity";
    record_test_session(&db, sid, dir.path(), json!({ "model": "p1/m1" }));
    db.record_message(sid, "user", None, r#"{"text":"Check build"}"#)
        .unwrap();
    db.record_message(sid, "agent-text", Some("m1"), r#"{"text":"Build green"}"#)
        .unwrap();

    // 1. In-memory + persisted pendingHandoff consumed once by prepare_native_after_handoff.
    mgr.mark_pending_handoff(sid);
    assert!(mgr.pending_handoffs.lock().unwrap().contains(sid));
    let preamble = mgr
        .prepare_native_after_handoff(sid)
        .await
        .unwrap()
        .unwrap();
    assert!(preamble.contains("User: Check build"));
    assert!(preamble.contains("Assistant: Build green"));
    assert!(!mgr.pending_handoffs.lock().unwrap().contains(sid));
    let after_caps: Value =
        serde_json::from_str(&db.session(sid).unwrap().unwrap().capabilities_json).unwrap();
    assert!(after_caps.get("pendingHandoff").is_none());
    assert!(mgr
        .prepare_native_after_handoff(sid)
        .await
        .unwrap()
        .is_none());

    // 2. Persisted-only pendingHandoff (empty in-memory set, e.g. after reload).
    db.update_session_capabilities(
        sid,
        &json!({ "model": "p1/m1", "pendingHandoff": true }).to_string(),
    )
    .unwrap();
    assert!(!mgr.pending_handoffs.lock().unwrap().contains(sid));
    let preamble = mgr
        .prepare_native_after_handoff(sid)
        .await
        .unwrap()
        .unwrap();
    assert!(preamble.contains("User: Check build"));
    let cleared_caps: Value =
        serde_json::from_str(&db.session(sid).unwrap().unwrap().capabilities_json).unwrap();
    assert!(cleared_caps.get("pendingHandoff").is_none());

    // 3. In-memory-only pendingHandoff with malformed DB column still emits
    // preamble without clobbering the malformed DB column.
    db.update_session_capabilities(sid, "not-json").unwrap();
    mgr.mark_pending_handoff(sid);
    let preamble = mgr
        .prepare_native_after_handoff(sid)
        .await
        .unwrap()
        .unwrap();
    assert!(preamble.contains("Assistant: Build green"));
    assert!(!mgr.pending_handoffs.lock().unwrap().contains(sid));
    assert_eq!(
        db.session(sid).unwrap().unwrap().capabilities_json,
        "not-json"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn live_acp_change_execution_directory_succeeds_and_updates_state() {
    let LiveAcpEnv {
        dir: _dir,
        space,
        requested,
        db,
        mgr,
        sink_rec,
        sink,
    } = setup_live_acp_env();

    let info = mgr.start_session(space.clone(), &sink).await.unwrap();
    let old_instance = mgr.acp_manager.instance_id(&info.session_id).unwrap();
    sink_rec.clear();

    let accepted = mgr
        .change_execution_directory(&info.session_id, &requested, true, &sink)
        .await
        .expect("live ACP directory change succeeds");
    assert_eq!(accepted, requested);

    let live = mgr.acp_manager.snapshot(&info.session_id).unwrap();
    assert_ne!(live.instance_id, old_instance);
    assert_eq!(live.execution_cwd, requested);
    assert_eq!(live.identity_cwd, space);

    assert_eq!(
        db.session_execution_dir(&info.session_id).unwrap(),
        Some(requested.to_string_lossy().to_string())
    );
    assert_eq!(
        db.session(&info.session_id).unwrap().unwrap().cwd,
        space.to_string_lossy().to_string()
    );
    let dir_ctx = mgr
        .with_session(&info.session_id, |s| s.directory.clone())
        .flatten()
        .unwrap();
    assert_eq!(dir_ctx.identity_cwd, space);
    assert_eq!(dir_ctx.execution_cwd, requested);

    let dir_events: Vec<_> = sink_rec
        .snapshot()
        .into_iter()
        .filter(|(ev, _)| ev == "session-execution-directory")
        .collect();
    assert_eq!(dir_events.len(), 1);
    assert_eq!(
        dir_events[0].1,
        json!({
            "sessionId": info.session_id,
            "cwd": requested.to_string_lossy().to_string(),
            "outsideSpace": true,
        })
    );

    mgr.close_session(&info.session_id).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn live_acp_change_execution_directory_failure_rolls_back_state() {
    let LiveAcpEnv {
        dir,
        space,
        requested,
        db,
        mgr,
        sink_rec,
        sink,
    } = setup_live_acp_env();

    let info = mgr.start_session(space.clone(), &sink).await.unwrap();
    let old_snapshot = mgr.acp_manager.snapshot(&info.session_id).unwrap();
    mgr.mark_pending_handoff(&info.session_id);
    let old_caps = db
        .session(&info.session_id)
        .unwrap()
        .unwrap()
        .capabilities_json;

    std::fs::write(
        dir.path().join("settings.json"),
        fake_acp_settings_json("test-acp", "/nonexistent/acp/harness", vec![]),
    )
    .unwrap();
    sink_rec.clear();

    let err = mgr
        .change_execution_directory(&info.session_id, &requested, true, &sink)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("replacement failed"), "{err}");

    let after = mgr.acp_manager.snapshot(&info.session_id).unwrap();
    assert_eq!(after.instance_id, old_snapshot.instance_id);
    assert_eq!(after.external_session_id, old_snapshot.external_session_id);
    assert_eq!(after.execution_cwd, space);

    assert_eq!(db.session_execution_dir(&info.session_id).unwrap(), None);
    assert_eq!(
        db.session(&info.session_id)
            .unwrap()
            .unwrap()
            .capabilities_json,
        old_caps
    );
    assert!(mgr
        .pending_handoffs
        .lock()
        .unwrap()
        .contains(&info.session_id));
    let dir_ctx = mgr
        .with_session(&info.session_id, |s| s.directory.clone())
        .flatten()
        .unwrap();
    assert_eq!(dir_ctx.identity_cwd, space);
    assert_eq!(dir_ctx.execution_cwd, space);
    assert!(sink_rec
        .snapshot()
        .iter()
        .all(|(ev, _)| ev != "session-execution-directory"));

    mgr.close_session(&info.session_id).await.unwrap();
}

#[tokio::test]
async fn space_scratchpad_allows_external_harness_while_chat_remains_blocked() {
    let dir = TempDir::new().unwrap();
    let space = dir.path().join("space");
    std::fs::create_dir_all(&space).unwrap();

    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let mut mgr = SessionManager::new(dir.path().to_path_buf());
    mgr.attach_db(Arc::clone(&db));

    // A Space Scratchpad ("New Session") is unrestricted and may bind an
    // external ACP harness.
    record_test_session(&db, "s-space-pad", &space, json!({}));
    db.record_scratchpad_session("s-space-pad", &space.to_string_lossy())
        .unwrap();
    mgr.assert_unrestricted_for_external_harness("s-space-pad")
        .await
        .expect("space scratchpad should allow external harness");

    // A Chat session remains blocked because Chat enforces restricted policies.
    record_test_session(&db, "s-chat", &space, json!({}));
    db.record_chat_session("s-chat").unwrap();
    let err = mgr
        .assert_unrestricted_for_external_harness("s-chat")
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("not supported in Chat sessions"),
        "{err}"
    );
}
