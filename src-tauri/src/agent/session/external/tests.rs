//! Tests for the external ACP session routing (moved from `mod.rs` inline
//! tests to keep the file-size ledger happy — plan §4.9).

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
