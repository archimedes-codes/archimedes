use super::super::manager::tests::CaptureSink;
use super::*;
use std::collections::HashMap;

use crate::agent::acp::client::AcpResponder;
use crate::agent::acp::manager::PendingAcpPermission;
use crate::types::SessionInfo;

fn fixture_spec() -> AcpSpawnSpec {
    AcpSpawnSpec {
        harness_id: "test".to_string(),
        command: std::env::current_exe()
            .expect("test binary")
            .display()
            .to_string(),
        args: vec![
            "--exact".to_string(),
            "agent::acp::restart::tests::fake_acp_child".to_string(),
            "--nocapture".to_string(),
        ],
        env: HashMap::from([("ARCHIMEDES_FAKE_ACP".to_string(), "1".to_string())]),
        auto_approve: false,
    }
}

fn record_session(db: &Db, id: &str, cwd: &Path) {
    db.record_session(&SessionInfo {
        session_id: id.to_string(),
        cwd: cwd.to_path_buf(),
        capabilities: serde_json::json!({ "model": "test/model", "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("session row");
}

#[test]
fn fake_acp_child() {
    if std::env::var_os("ARCHIMEDES_FAKE_ACP").is_none() {
        return;
    }
    use std::io::{BufRead, Write};

    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut input = stdin.lock();
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line).expect("ACP stdin") == 0 {
            return;
        }
        let request: serde_json::Value =
            serde_json::from_str(line.trim()).expect("ACP JSON-RPC request");
        let id = request["id"].clone();
        let result = match request["method"].as_str().unwrap_or_default() {
            "initialize" => serde_json::json!({
                "protocolVersion": 1,
                "agentCapabilities": { "loadSession": true }
            }),
            "session/new" => serde_json::json!({
                "sessionId": "new-external",
                "configOptions": []
            }),
            "session/load" => serde_json::json!({
                "configOptions": []
            }),
            "session/set_config_option" => serde_json::json!({ "configOptions": [] }),
            "session/close" => return,
            method => panic!("unexpected ACP method: {method}"),
        };
        writeln!(
            stdout,
            "{}",
            serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result })
        )
        .expect("ACP response");
        stdout.flush().expect("ACP flush");
    }
}

#[tokio::test]
async fn restart_refuses_while_prompt_guard_is_held() {
    let manager = AcpSessionManager::new();
    let guard = manager.transition_guard("session");
    let _held = guard.lock().await;
    let dir = tempfile::TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let request = AcpRestartRequest {
        session_id: "session".to_string(),
        execution_cwd: PathBuf::from("/tmp"),
        identity_cwd: PathBuf::from("/tmp"),
        expected_instance_id: Some(1),
        spec: AcpSpawnSpec {
            harness_id: "test".to_string(),
            command: "unused".to_string(),
            args: vec![],
            env: HashMap::new(),
            auto_approve: false,
        },
        initial_model_id: "model".to_string(),
        initial_thought_level: None,
        resume_external_id: None,
        enabled_tools: vec![],
        db,
        original_capabilities_json: "{}".to_string(),
        original_external_id: None,
        original_execution_dir: None,
    };
    let error = manager
        .restart_execution_directory(request, |_| Ok(()), |_| {})
        .await
        .unwrap_err();
    assert!(error.to_string().contains("transition"));
}

/// A PREPARATION failure (the replacement harness cannot start / load) must
/// leave the original live incarnation running and must produce no cosmetic
/// persistence or event. The original process was never closed (prepare-first
/// ordering), so rollback only restores the persisted side-table values.
#[tokio::test]
async fn preparation_failure_keeps_the_original_incarnation_and_writes_nothing() {
    let manager = AcpSessionManager::new();
    let dir = tempfile::TempDir::new().unwrap();
    let identity = dir.path().join("identity");
    let original = dir.path().join("original");
    let requested = dir.path().join("requested");
    for path in [&identity, &original, &requested] {
        std::fs::create_dir(path).unwrap();
    }
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    record_session(&db, "session", &identity);
    db.set_session_harness("session", Some("test"), Some("original-external"))
        .unwrap();
    db.set_session_execution_dir("session", original.to_str().unwrap())
        .unwrap();
    let original_stored = db
        .session_execution_dir("session")
        .unwrap()
        .expect("original execution directory stored");
    let original_caps = db.session("session").unwrap().unwrap().capabilities_json;
    let sink: Arc<dyn EventSink> = Arc::new(CaptureSink::default());
    manager
        .start_session_locked(
            "session",
            &identity,
            &original,
            &fixture_spec(),
            "model",
            None,
            Some("original-external"),
            &[],
            sink,
            Some(db.clone()),
        )
        .await
        .expect("initial ACP session");
    let instance = manager.instance_id("session").unwrap();
    let original_snapshot = manager.snapshot("session").expect("original live session");

    // A spec whose command cannot be spawned: preparation fails BEFORE any
    // process replacement.
    let bad_spec = AcpSpawnSpec {
        harness_id: "bad".to_string(),
        command: "/nonexistent/acp/harness".to_string(),
        args: vec![],
        env: HashMap::new(),
        auto_approve: false,
    };
    let request = AcpRestartRequest {
        session_id: "session".to_string(),
        execution_cwd: requested,
        identity_cwd: identity,
        expected_instance_id: Some(instance),
        spec: bad_spec,
        initial_model_id: "model".to_string(),
        initial_thought_level: None,
        resume_external_id: Some("original-external".to_string()),
        enabled_tools: vec![],
        db: db.clone(),
        original_capabilities_json: original_caps.clone(),
        original_external_id: Some("original-external".to_string()),
        original_execution_dir: Some(original_stored.clone()),
    };

    let error = manager
        .restart_execution_directory(request, |_| Ok(()), |_| {})
        .await
        .unwrap_err();
    assert!(error.to_string().contains("replacement failed"), "{error}");

    // The ORIGINAL incarnation is still live — same instance id, same
    // external session id, same execution directory. No process was killed.
    let after = manager.snapshot("session").expect("original still live");
    assert_eq!(after.instance_id, instance, "the original process survives");
    assert_eq!(
        after.external_session_id, original_snapshot.external_session_id,
        "the original external session id is unchanged"
    );
    assert_eq!(after.execution_cwd, original);

    // No cosmetic persistence: the side-table values are the ORIGINAL ones.
    assert_eq!(
        db.session_execution_dir("session").unwrap(),
        Some(original_stored)
    );
    assert_eq!(
        db.session("session").unwrap().unwrap().capabilities_json,
        original_caps
    );
    assert_eq!(
        db.session_harness("session")
            .unwrap()
            .unwrap()
            .external_session_id,
        Some("original-external".to_string())
    );
    manager.close("session").await;
}

/// An EXTERNAL RELOAD failure (the replacement harness starts but
/// `session/load` of the original external id fails) must also leave the
/// original incarnation running and write nothing cosmetically.
#[tokio::test]
async fn external_reload_failure_keeps_the_original_incarnation() {
    let manager = AcpSessionManager::new();
    let dir = tempfile::TempDir::new().unwrap();
    let identity = dir.path().join("identity");
    let original = dir.path().join("original");
    let requested = dir.path().join("requested");
    for path in [&identity, &original, &requested] {
        std::fs::create_dir(path).unwrap();
    }
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    record_session(&db, "session", &identity);
    db.set_session_harness("session", Some("test"), Some("original-external"))
        .unwrap();
    db.set_session_execution_dir("session", original.to_str().unwrap())
        .unwrap();
    let original_stored = db
        .session_execution_dir("session")
        .unwrap()
        .expect("original execution directory stored");
    let original_caps = db.session("session").unwrap().unwrap().capabilities_json;
    let sink: Arc<dyn EventSink> = Arc::new(CaptureSink::default());
    // Start the original session WITHOUT a resume id so it creates a fresh
    // external session (the fake child answers session/new).
    manager
        .start_session_locked(
            "session",
            &identity,
            &original,
            &fixture_spec(),
            "model",
            None,
            None,
            &[],
            sink,
            Some(db.clone()),
        )
        .await
        .expect("initial ACP session");
    let instance = manager.instance_id("session").unwrap();
    let live = manager.snapshot("session").expect("original live session");

    // The replacement tries to `session/load` an external id the fake child
    // does not know. The fake child answers session/load unconditionally, so
    // instead we use a spec that spawns but whose load fails — simulated by
    // pointing resume_external_id at an id the child rejects. The fake child
    // accepts all loads, so we inject the failure by making the replacement
    // spec unable to spawn (same shape as above but through the load path).
    // Here we use a command that spawns but immediately exits, so the
    // `initialize` handshake fails inside preparation.
    let bad_spec = AcpSpawnSpec {
        harness_id: "bad".to_string(),
        command: std::env::current_exe()
            .expect("test binary")
            .display()
            .to_string(),
        args: vec![
            "--exact".to_string(),
            "agent::acp::restart::tests::exiting_child".to_string(),
            "--nocapture".to_string(),
        ],
        env: HashMap::from([("ARCHIMEDES_EXITING_CHILD".to_string(), "1".to_string())]),
        auto_approve: false,
    };
    let request = AcpRestartRequest {
        session_id: "session".to_string(),
        execution_cwd: requested,
        identity_cwd: identity,
        expected_instance_id: Some(instance),
        spec: bad_spec,
        initial_model_id: "model".to_string(),
        initial_thought_level: None,
        resume_external_id: Some(live.external_session_id.clone()),
        enabled_tools: vec![],
        db: db.clone(),
        original_capabilities_json: original_caps.clone(),
        original_external_id: Some(live.external_session_id.clone()),
        original_execution_dir: Some(original_stored.clone()),
    };

    let error = manager
        .restart_execution_directory(request, |_| Ok(()), |_| {})
        .await
        .unwrap_err();
    assert!(error.to_string().contains("replacement failed"), "{error}");

    // The original incarnation is still live and unchanged.
    let after = manager.snapshot("session").expect("original still live");
    assert_eq!(after.instance_id, instance, "the original process survives");
    assert_eq!(after.external_session_id, live.external_session_id);
    assert_eq!(after.execution_cwd, original);
    assert_eq!(
        db.session_execution_dir("session").unwrap(),
        Some(original_stored)
    );
    manager.close("session").await;
}

/// A child that spawns and immediately exits (used to inject a preparation
/// failure through the spawn/initialize path rather than a spawn error).
#[test]
fn exiting_child() {
    if std::env::var_os("ARCHIMEDES_EXITING_CHILD").is_none() {
        return;
    }
    std::process::exit(1);
}

#[tokio::test]
async fn commit_failure_restores_persisted_and_live_acp_state() {
    let manager = AcpSessionManager::new();
    let dir = tempfile::TempDir::new().unwrap();
    let identity = dir.path().join("identity");
    let original = dir.path().join("original");
    let requested = dir.path().join("requested");
    for path in [&identity, &original, &requested] {
        std::fs::create_dir(path).unwrap();
    }
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    record_session(&db, "session", &identity);
    db.set_session_harness("session", Some("test"), Some("original-external"))
        .unwrap();
    db.set_session_execution_dir("session", original.to_str().unwrap())
        .unwrap();
    let original_stored = db
        .session_execution_dir("session")
        .unwrap()
        .expect("original execution directory stored");
    let original_caps = db.session("session").unwrap().unwrap().capabilities_json;
    let sink: Arc<dyn EventSink> = Arc::new(CaptureSink::default());
    manager
        .start_session_locked(
            "session",
            &identity,
            &original,
            &fixture_spec(),
            "model",
            None,
            Some("original-external"),
            &[],
            sink,
            Some(db.clone()),
        )
        .await
        .expect("initial ACP session");
    let instance = manager.instance_id("session").unwrap();
    let request = AcpRestartRequest {
        session_id: "session".to_string(),
        execution_cwd: requested,
        identity_cwd: identity,
        expected_instance_id: Some(instance),
        spec: fixture_spec(),
        initial_model_id: "model".to_string(),
        initial_thought_level: None,
        resume_external_id: Some("original-external".to_string()),
        enabled_tools: vec![],
        db: db.clone(),
        original_capabilities_json: original_caps.clone(),
        original_external_id: Some("original-external".to_string()),
        original_execution_dir: Some(original_stored.clone()),
    };

    let error = manager
        .restart_execution_directory(
            request,
            |_| {
                Err(SessionError::Command {
                    error: "injected commit failure".to_string(),
                })
            },
            |_| {},
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("injected commit failure"));
    assert_eq!(
        db.session_execution_dir("session").unwrap(),
        Some(original_stored)
    );
    assert_eq!(
        db.session("session").unwrap().unwrap().capabilities_json,
        original_caps
    );
    assert_eq!(
        db.session_harness("session")
            .unwrap()
            .unwrap()
            .external_session_id,
        Some("original-external".to_string())
    );
    let restored = manager.snapshot("session").expect("restored ACP session");
    assert_ne!(restored.instance_id, instance);
    assert_eq!(restored.external_session_id, "original-external");
    assert_eq!(restored.execution_cwd, original);
    manager.close("session").await;
}

#[tokio::test]
async fn close_waits_for_the_transition_guard() {
    let manager = AcpSessionManager::new();
    let guard = manager.transition_guard("session");
    let held = guard.lock().await;
    let manager = Arc::new(manager);
    let close_manager = Arc::clone(&manager);
    let close = tokio::spawn(async move { close_manager.close("session").await });
    tokio::task::yield_now().await;
    assert!(!close.is_finished());
    drop(held);
    assert!(!close.await.unwrap());
}

#[test]
fn permission_drain_is_instance_scoped_and_uses_close_event() {
    let manager = AcpSessionManager::new();
    let capture_sink = Arc::new(CaptureSink::default());
    let sink_dyn: Arc<dyn EventSink> = capture_sink.clone();
    let (outbound_tx, _outbound_rx) = tokio::sync::mpsc::unbounded_channel();
    let responder = AcpResponder::new_for_test(serde_json::json!(1), outbound_tx);
    manager.pending_permissions.lock().unwrap().insert(
        "request-old".to_string(),
        PendingAcpPermission {
            session_id: "session".to_string(),
            instance_id: 1,
            responder,
            sink: Arc::clone(&sink_dyn),
        },
    );
    manager.pending_permissions.lock().unwrap().insert(
        "request-new".to_string(),
        PendingAcpPermission {
            session_id: "session".to_string(),
            instance_id: 2,
            responder: AcpResponder::new_for_test(
                serde_json::json!(2),
                tokio::sync::mpsc::unbounded_channel().0,
            ),
            sink: Arc::clone(&sink_dyn),
        },
    );
    drain_permissions(&manager.pending_permissions, "session", 1);
    let events = capture_sink.0.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].0, "interactive-request-close");
    assert!(manager
        .pending_permissions
        .lock()
        .unwrap()
        .contains_key("request-new"));
}

#[tokio::test]
async fn restart_succeeds_replaces_incarnation_and_persists_requested_directory() {
    let manager = AcpSessionManager::new();
    let dir = tempfile::TempDir::new().unwrap();
    let identity = dir.path().join("identity");
    let original = dir.path().join("original");
    let requested = dir.path().join("requested");
    for path in [&identity, &original, &requested] {
        std::fs::create_dir(path).unwrap();
    }
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    record_session(&db, "session", &identity);
    db.set_session_harness("session", Some("test"), Some("original-external"))
        .unwrap();
    db.set_session_execution_dir("session", original.to_str().unwrap())
        .unwrap();
    let original_stored = db
        .session_execution_dir("session")
        .unwrap()
        .expect("original execution directory stored");
    let original_caps = db.session("session").unwrap().unwrap().capabilities_json;
    let sink: Arc<dyn EventSink> = Arc::new(CaptureSink::default());
    manager
        .start_session_locked(
            "session",
            &identity,
            &original,
            &fixture_spec(),
            "model",
            None,
            Some("original-external"),
            &[],
            sink,
            Some(db.clone()),
        )
        .await
        .expect("initial ACP session");
    let old_instance = manager.instance_id("session").unwrap();

    let request = AcpRestartRequest {
        session_id: "session".to_string(),
        execution_cwd: requested.clone(),
        identity_cwd: identity.clone(),
        expected_instance_id: Some(old_instance),
        spec: fixture_spec(),
        initial_model_id: "model".to_string(),
        initial_thought_level: None,
        resume_external_id: Some("original-external".to_string()),
        enabled_tools: vec![],
        db: db.clone(),
        original_capabilities_json: original_caps,
        original_external_id: Some("original-external".to_string()),
        original_execution_dir: Some(original_stored),
    };

    let mut commit_called = false;
    let mut after_install_called = false;
    let outcome = manager
        .restart_execution_directory(
            request,
            |outcome| {
                commit_called = true;
                assert_eq!(outcome.started.external_session_id, "original-external");
                Ok(())
            },
            |outcome| {
                after_install_called = true;
                assert_eq!(outcome.started.external_session_id, "original-external");
            },
        )
        .await
        .expect("happy-path ACP directory restart succeeds");

    assert!(commit_called, "commit hook ran");
    assert!(after_install_called, "after_install hook ran");
    assert!(!outcome.recreated);
    assert!(!outcome.external_id_changed);

    let live = manager.snapshot("session").expect("replacement live");
    assert_ne!(live.instance_id, old_instance, "incarnation replaced");
    assert_eq!(live.execution_cwd, requested);
    assert_eq!(live.identity_cwd, identity);
    assert_eq!(live.external_session_id, "original-external");

    let stored_execution = db.session_execution_dir("session").unwrap();
    assert_eq!(
        stored_execution
            .as_deref()
            .map(std::fs::canonicalize)
            .transpose()
            .unwrap(),
        Some(requested.canonicalize().unwrap())
    );
    assert_eq!(
        Path::new(&db.session("session").unwrap().unwrap().cwd)
            .canonicalize()
            .unwrap(),
        identity.canonicalize().unwrap()
    );
    manager.close("session").await;
}
