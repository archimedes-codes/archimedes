//! Focused native execution-directory and restart behavior (B3).
//!
//! These are integration tests on purpose: they drive the public
//! `SessionManager::change_execution_directory` facade with the real
//! `WorkerManager` and the `fake_worker` protocol fixture.
//!
//! Covered:
//! - validation (unknown session, missing dir, outside-Space approval)
//!   writes no C1 row and emits no accepted event;
//! - the accepted change restarts the Worker at the requested execution
//!   directory with a fresh incarnation while identity cwd is preserved;
//! - resume and rewind retain the accepted execution directory;
//! - narrowed tenants are refused before any restart.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use archimedes_lib::agent::harness::{CompactionConfig, Model, ModelCatalog};
use archimedes_lib::agent::worker::client::{WorkerError, WorkerHandle};
use archimedes_lib::agent::worker::manager::{WorkerFactory, WorkerManager};
use archimedes_lib::agent::worker::protocol::StartMode;
use archimedes_lib::agent::{EventSink, SessionManager};
use archimedes_lib::storage::Db;
use archimedes_lib::test_support::ScratchDir;
use serde_json::{json, Value};
use tokio::sync::mpsc;

struct FixtureFactory;

impl WorkerFactory for FixtureFactory {
    fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
        WorkerHandle::spawn(Path::new(env!("CARGO_BIN_EXE_fake_worker")))
    }
}

struct FailSecondSpawnFactory {
    calls: AtomicUsize,
}

impl WorkerFactory for FailSecondSpawnFactory {
    fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 1 {
            return Err(WorkerError {
                kind: archimedes_lib::agent::worker::client::WorkerErrorKind::SpawnFailed,
            });
        }
        FixtureFactory.spawn()
    }
}

struct FailAfterFirstSpawnFactory {
    calls: AtomicUsize,
}

impl WorkerFactory for FailAfterFirstSpawnFactory {
    fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) >= 1 {
            return Err(WorkerError {
                kind: archimedes_lib::agent::worker::client::WorkerErrorKind::SpawnFailed,
            });
        }
        FixtureFactory.spawn()
    }
}

struct RecSink {
    tx: mpsc::UnboundedSender<(String, Value)>,
}

impl EventSink for RecSink {
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.tx.send((event.to_string(), payload));
    }
}

fn model(id: &str) -> Model {
    Model {
        id: id.to_string(),
        provider: "fake".to_string(),
        base_url: String::new(),
        api_key: "k".to_string(),
        context_window: 128_000,
        max_output_tokens: None,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: true,
        thinking_levels: vec!["high".to_string()],
        api: Some("openai-completions".to_string()),
    }
}

fn catalog() -> ModelCatalog {
    ModelCatalog {
        models: vec![model("m1")],
        default_model: Some("fake/m1".to_string()),
        compaction: CompactionConfig::default(),
    }
}

fn fixture() -> (ScratchDir, PathBuf, PathBuf) {
    let root = ScratchDir::in_env_temp("native-restart-", "root");
    let identity = root.join("identity");
    let execution = root.join("execution");
    std::fs::create_dir_all(&identity).unwrap();
    std::fs::create_dir_all(&execution).unwrap();
    std::fs::write(
        root.join("settings.json"),
        json!({"sessionNamingEnabled": false}).to_string(),
    )
    .unwrap();
    let identity = std::fs::canonicalize(identity).unwrap();
    let execution = std::fs::canonicalize(execution).unwrap();
    (root, identity, execution)
}

fn manager_with_factory(
    root: &Path,
    sink: &Arc<dyn EventSink>,
    factory: Arc<dyn WorkerFactory>,
) -> (Arc<SessionManager>, Arc<WorkerManager>, Arc<Db>) {
    manager_with_catalog(root, sink, factory, catalog())
}

fn manager_with_catalog(
    root: &Path,
    sink: &Arc<dyn EventSink>,
    factory: Arc<dyn WorkerFactory>,
    catalog: ModelCatalog,
) -> (Arc<SessionManager>, Arc<WorkerManager>, Arc<Db>) {
    let db = Arc::new(Db::open(&root.join("archimedes.db")).unwrap());
    let mut sm = SessionManager::new(root.to_path_buf());
    sm.attach_db(db.clone());
    sm.set_catalog(catalog);
    sm.set_sink(sink.clone());
    let sm = Arc::new(sm);
    let wm = {
        let crash_sm = sm.clone();
        let event_sm = sm.clone();
        Arc::new(WorkerManager::new(
            factory,
            Arc::new(move |id, code, pid| crash_sm.handle_crash(&id, code, pid)),
            Arc::new(move |id, subagent, event| event_sm.route_event(&id, subagent, event)),
            Arc::new(|_| None),
        ))
    };
    sm.attach_worker_manager(wm.clone());
    (sm, wm, db)
}

fn manager(
    root: &Path,
    sink: &Arc<dyn EventSink>,
) -> (Arc<SessionManager>, Arc<WorkerManager>, Arc<Db>) {
    manager_with_factory(root, sink, Arc::new(FixtureFactory))
}

/// Fail only the requested directory write, after the replacement Worker has
/// attached. A second SQLite connection is intentional: the test needs to
/// install a trigger without adding a production test-only database API.
fn fail_requested_directory_write(db: &Db, requested: &Path) {
    let connection = rusqlite::Connection::open(db.path()).expect("open trigger connection");
    let requested = requested.to_string_lossy().replace('\'', "''");
    connection
        .execute_batch(&format!(
            "CREATE TRIGGER fail_requested_execution_directory \
             BEFORE INSERT ON session_execution_dirs \
             WHEN NEW.cwd = '{requested}' \
             BEGIN SELECT RAISE(ABORT, 'injected persistence failure'); END;"
        ))
        .expect("install persistence failure trigger");
}

/// Wait for a `session_info` `session-update` frame whose `executionCwd`
/// matches `execution_cwd`. The fake_worker echoes the envelope's `cwd`,
/// `executionCwd` and `incarnation` on every `Start`.
async fn wait_for_start(
    rx: &mut mpsc::UnboundedReceiver<(String, Value)>,
    execution_cwd: &Path,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for a start frame");
        let (event, payload) = tokio::time::timeout(remaining, rx.recv())
            .await
            .expect("sink channel stayed open")
            .expect("a frame arrived");
        if event == "session-update"
            && payload["update"]["sessionUpdate"] == "session_info"
            && payload["update"]["executionCwd"]
                == json!(execution_cwd.to_string_lossy().to_string())
            || (event == "session-update"
                && payload["update"]["sessionUpdate"] == "session_info"
                && payload["update"]["executionCwd"].is_null()
                && payload["update"]["cwd"] == json!(execution_cwd.to_string_lossy().to_string()))
        {
            return payload["update"].clone();
        }
    }
}

/// Drain every pending frame from the sink channel (best-effort).
fn drain(rx: &mut mpsc::UnboundedReceiver<(String, Value)>) {
    while rx.try_recv().is_ok() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn facade_validates_session_directory_and_approval_without_writes_or_events() {
    let (_root, identity, execution) = fixture();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
    let (sm, _wm, db) = manager(_root.path(), &sink);

    let err = sm
        .change_execution_directory("missing", &execution, false, &sink)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        archimedes_lib::agent::SessionError::UnknownSession { .. }
    ));

    let info = sm.start_session(identity.clone(), &sink).await.unwrap();
    // Drain the start session_info frame (identity cwd) before the
    // validation assertions, so the channel only carries what the
    // change_execution_directory call itself emits.
    wait_for_start(&mut rx, &identity).await;
    drain(&mut rx);
    let missing = _root.path().join("missing");
    let err = sm
        .change_execution_directory(&info.session_id, &missing, false, &sink)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        archimedes_lib::agent::SessionError::FolderMissing { .. }
    ));

    let err = sm
        .change_execution_directory(&info.session_id, &execution, false, &sink)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        archimedes_lib::agent::SessionError::ApprovalRequired { .. }
    ));
    assert_eq!(db.session_execution_dir(&info.session_id).unwrap(), None);
    assert!(
        rx.try_recv().is_err(),
        "validation failures emit no accepted event"
    );

    let accepted = sm
        .change_execution_directory(&info.session_id, &execution, true, &sink)
        .await
        .unwrap();
    assert_eq!(accepted, execution);
    assert_eq!(
        db.session_execution_dir(&info.session_id).unwrap(),
        Some(execution.to_string_lossy().to_string())
    );
    assert_eq!(
        db.session(&info.session_id).unwrap().unwrap().cwd,
        identity.to_string_lossy().to_string()
    );

    // The accepted event is the only frame emitted by the change call
    // itself (the restart's own session_info frame may race in).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let (event, payload) = loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for accepted event");
        let (event, payload) = tokio::time::timeout(remaining, rx.recv())
            .await
            .expect("sink channel stayed open")
            .expect("a frame arrived");
        if event == "session-execution-directory" {
            break (event, payload);
        }
    };
    assert_eq!(event, "session-execution-directory");
    assert_eq!(
        payload,
        json!({
            "sessionId": info.session_id,
            "cwd": execution.to_string_lossy().to_string(),
            "outsideSpace": true
        })
    );
    drain(&mut rx);
    assert!(
        rx.try_recv().is_err(),
        "exactly one accepted event is emitted"
    );
    let _ = sm.close_session(&info.session_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_restart_uses_requested_execution_directory_and_preserves_identity() {
    let (_root, identity, execution) = fixture();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
    let (sm, wm, db) = manager(_root.path(), &sink);

    let info = sm.start_session(identity.clone(), &sink).await.unwrap();
    let first = wait_for_start(&mut rx, &identity).await;
    let first_incarnation = first["incarnation"].as_str().unwrap().to_string();

    let accepted = sm
        .change_execution_directory(&info.session_id, &execution, true, &sink)
        .await
        .unwrap();
    assert_eq!(accepted, execution);
    let second = wait_for_start(&mut rx, &execution).await;
    assert_eq!(second["cwd"], json!(identity.to_string_lossy().to_string()));
    assert_ne!(
        second["incarnation"].as_str(),
        Some(first_incarnation.as_str())
    );
    assert!(wm.test_is_attached(&info.session_id));

    let env = wm.test_env_for(&info.session_id).unwrap();
    assert_eq!(env.cwd, identity.to_string_lossy().to_string());
    assert_eq!(
        env.execution_cwd.as_deref(),
        Some(execution.to_string_lossy().as_ref())
    );
    assert_eq!(
        db.session(&info.session_id).unwrap().unwrap().cwd,
        identity.to_string_lossy().to_string()
    );
    let _ = sm.close_session(&info.session_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resume_and_rewind_retain_the_accepted_execution_directory() {
    let (_root, identity, execution) = fixture();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
    let (sm, _wm, db) = manager(_root.path(), &sink);

    let info = sm.start_session(identity.clone(), &sink).await.unwrap();
    wait_for_start(&mut rx, &identity).await;
    sm.change_execution_directory(&info.session_id, &execution, true, &sink)
        .await
        .unwrap();
    wait_for_start(&mut rx, &execution).await;
    drain(&mut rx);

    sm.send_prompt(&info.session_id, "hello".to_string())
        .await
        .unwrap();
    sm.close_session(&info.session_id).await.unwrap();
    drain(&mut rx);

    let resumed = sm
        .resume_session(&info.session_id, identity.clone(), &sink)
        .await
        .unwrap();
    assert_eq!(resumed.cwd, identity);
    let resumed_start = wait_for_start(&mut rx, &execution).await;
    assert_eq!(
        resumed_start["systemPrompt"], Value::Null,
        "the fake worker echoes the envelope; the real Worker rebuild test lives in worker/execution.rs"
    );
    drain(&mut rx);

    sm.rewind_session(&info.session_id, 1, &sink).await.unwrap();
    wait_for_start(&mut rx, &execution).await;
    assert_eq!(
        db.session_execution_dir(&info.session_id).unwrap(),
        Some(execution.to_string_lossy().to_string())
    );
    let _ = sm.close_session(&info.session_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_replacement_rolls_back_worker_directory_and_transcript() {
    let (root, identity, execution) = fixture();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
    let factory = Arc::new(FailSecondSpawnFactory {
        calls: AtomicUsize::new(0),
    });
    let (sm, wm, db) = manager_with_factory(root.path(), &sink, factory);
    let info = sm.start_session(identity.clone(), &sink).await.unwrap();
    let first = wait_for_start(&mut rx, &identity).await;
    db.record_message(
        &info.session_id,
        "user",
        None,
        r#"{"role":"user","content":"preserved"}"#,
    )
    .unwrap();
    let transcript_before = db.messages_for(&info.session_id).unwrap();
    drain(&mut rx);

    let error = sm
        .change_execution_directory(&info.session_id, &execution, true, &sink)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("spawn failed"), "{error}");
    assert_eq!(
        db.session_execution_dir(&info.session_id).unwrap(),
        None,
        "a failed replacement does not persist the requested directory"
    );
    assert_eq!(
        db.messages_for(&info.session_id).unwrap(),
        transcript_before
    );
    assert_eq!(
        db.session(&info.session_id).unwrap().unwrap().cwd,
        identity.to_string_lossy().to_string()
    );
    assert!(wm.test_is_attached(&info.session_id), "rollback reattaches");
    let restored = wait_for_start(&mut rx, &identity).await;
    assert_ne!(
        restored["incarnation"].as_str(),
        first["incarnation"].as_str()
    );
    assert!(rx.try_recv().is_err(), "rollback emits no accepted event");
    let _ = sm.close_session(&info.session_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn persistence_failure_after_replacement_rolls_back_and_preserves_transcript() {
    let (root, identity, execution) = fixture();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
    let (sm, wm, db) = manager(root.path(), &sink);
    let info = sm.start_session(identity.clone(), &sink).await.unwrap();
    let first = wait_for_start(&mut rx, &identity).await;
    db.record_message(
        &info.session_id,
        "user",
        None,
        r#"{"role":"user","content":"preserved"}"#,
    )
    .unwrap();
    let transcript_before = db.messages_for(&info.session_id).unwrap();
    fail_requested_directory_write(&db, &execution);
    drain(&mut rx);

    let error = sm
        .change_execution_directory(&info.session_id, &execution, true, &sink)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("injected persistence failure"),
        "{error}"
    );
    assert!(wm.test_is_attached(&info.session_id), "rollback reattaches");
    assert_eq!(db.session_execution_dir(&info.session_id).unwrap(), None);
    assert_eq!(
        db.messages_for(&info.session_id).unwrap(),
        transcript_before
    );
    assert_eq!(
        db.session(&info.session_id).unwrap().unwrap().cwd,
        identity.to_string_lossy().to_string()
    );
    let restored = wait_for_start(&mut rx, &identity).await;
    assert_ne!(
        restored["incarnation"].as_str(),
        first["incarnation"].as_str()
    );
    assert!(rx.try_recv().is_err(), "rollback emits no accepted event");
    let _ = sm.close_session(&info.session_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transcript_preflight_failure_preserves_the_original_worker() {
    let (root, identity, execution) = fixture();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
    let (sm, wm, db) = manager(root.path(), &sink);
    let info = sm.start_session(identity.clone(), &sink).await.unwrap();
    let first = wait_for_start(&mut rx, &identity).await;
    let original_handle = wm.handle_for(&info.session_id).expect("original worker");
    db.insert_native_message(&info.session_id, 0, "user", "not-json")
        .unwrap();
    drain(&mut rx);

    let error = sm
        .change_execution_directory(&info.session_id, &execution, true, &sink)
        .await
        .unwrap_err();
    assert!(matches!(error, archimedes_lib::agent::SessionError::Io(_)));
    assert!(wm.test_is_attached(&info.session_id));
    assert_eq!(
        wm.handle_for(&info.session_id).and_then(|h| h.pid()),
        original_handle.pid()
    );
    assert_eq!(
        wm.test_env_for(&info.session_id).unwrap().incarnation,
        first["incarnation"].as_str().unwrap()
    );
    assert_eq!(db.session_execution_dir(&info.session_id).unwrap(), None);
    let _ = sm.close_session(&info.session_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stored_native_directory_change_persists_without_starting_a_worker() {
    let (root, identity, execution) = fixture();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
    let (sm, wm, db) = manager(root.path(), &sink);
    let info = sm.start_session(identity.clone(), &sink).await.unwrap();
    wait_for_start(&mut rx, &identity).await;
    sm.close_session(&info.session_id).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for session-closed");
        let (event, _) = tokio::time::timeout(remaining, rx.recv())
            .await
            .expect("sink channel stayed open")
            .expect("a frame arrived");
        if event == "session-closed" {
            break;
        }
    }
    drain(&mut rx);

    sm.change_execution_directory(&info.session_id, &execution, true, &sink)
        .await
        .unwrap();
    assert_eq!(
        db.session_execution_dir(&info.session_id).unwrap(),
        Some(execution.to_string_lossy().to_string())
    );
    assert!(!wm.test_is_attached(&info.session_id));
    let (event, payload) = rx.try_recv().expect("one accepted directory event");
    assert_eq!(event, "session-execution-directory");
    assert_eq!(payload["sessionId"], json!(info.session_id));
    assert_eq!(
        payload["cwd"],
        json!(execution.to_string_lossy().to_string())
    );
    assert!(rx.try_recv().is_err(), "no additional start or event");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn directory_change_is_refused_while_a_turn_is_active() {
    let (_root, identity, execution) = fixture();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
    let (sm, _wm, db) = manager(_root.path(), &sink);

    let info = sm.start_session(identity.clone(), &sink).await.unwrap();
    wait_for_start(&mut rx, &identity).await;
    drain(&mut rx);

    let prompt_manager = sm.clone();
    let prompt_session = info.session_id.clone();
    let prompt = tokio::spawn(async move {
        prompt_manager
            .send_prompt(&prompt_session, "__slow__".to_string())
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;

    let error = sm
        .change_execution_directory(&info.session_id, &execution, true, &sink)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("cannot change execution directory during a turn"),
        "{error}"
    );
    assert_eq!(db.session_execution_dir(&info.session_id).unwrap(), None);

    sm.close_session(&info.session_id).await.unwrap();
    let stop = tokio::time::timeout(Duration::from_secs(5), prompt)
        .await
        .expect("the active prompt settles after close")
        .expect("the prompt task")
        .expect("the close resolves the prompt");
    assert_eq!(stop, archimedes_lib::agent::StopReason::Cancelled);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_replacement_envelope_reflects_current_persisted_state() {
    let (root, identity, execution) = fixture();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });

    // The catalog carries BOTH models from the start so the persisted
    // model/thinking change can resolve against the effective catalog.
    let mut initial_catalog = catalog();
    initial_catalog.models.push(model("m2"));
    let (sm, wm, db) = manager_with_catalog(
        root.path(),
        &sink,
        Arc::new(FixtureFactory),
        initial_catalog,
    );

    let info = sm.start_session(identity.clone(), &sink).await.unwrap();
    wait_for_start(&mut rx, &identity).await;

    // Change the model + thinking + cost in the PERSISTED state AFTER the
    // session started. The restart must build the replacement envelope from
    // THIS current state, not from the old StartEnv's start-time snapshot.
    let new_caps = json!({
        "model": "fake/m2",
        "thinkingLevel": "high",
        "loadSession": true
    });
    db.update_session_capabilities(&info.session_id, &new_caps.to_string())
        .unwrap();
    db.record_session_cost(&info.session_id, 12.5).unwrap();
    drain(&mut rx);

    let accepted = sm
        .change_execution_directory(&info.session_id, &execution, true, &sink)
        .await
        .unwrap();
    assert_eq!(accepted, execution);
    wait_for_start(&mut rx, &execution).await;

    let env = wm.test_env_for(&info.session_id).unwrap();
    assert_eq!(
        env.model.id, "m2",
        "the replacement envelope carries the CURRENT persisted model, not the start-time one"
    );
    assert_eq!(
        env.thinking.as_deref(),
        Some("high"),
        "the replacement envelope carries the CURRENT persisted thinking level"
    );
    assert_eq!(
        env.cost_usd,
        Some(12.5),
        "the replacement envelope carries the CURRENT persisted cost seed"
    );
    assert_eq!(
        env.cwd,
        identity.to_string_lossy().to_string(),
        "identity cwd is preserved"
    );
    assert_eq!(
        env.execution_cwd.as_deref(),
        Some(execution.to_string_lossy().as_ref()),
        "the accepted execution directory rides the envelope"
    );
    assert_eq!(env.mode, StartMode::Resume);
    let _ = sm.close_session(&info.session_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn narrowed_tenant_directory_change_is_refused_before_restart() {
    let (root, identity, execution) = fixture();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
    let (sm, wm, db) = manager(root.path(), &sink);

    // Scratchpad marker refusal
    let scratchpad = sm.start_session(identity.clone(), &sink).await.unwrap();
    let first = wait_for_start(&mut rx, &identity).await;
    let orig_pid = wm.handle_for(&scratchpad.session_id).and_then(|h| h.pid());
    db.record_scratchpad_session(&scratchpad.session_id, identity.to_string_lossy().as_ref())
        .unwrap();
    drain(&mut rx);
    let err = sm
        .change_execution_directory(&scratchpad.session_id, &execution, true, &sink)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        archimedes_lib::agent::SessionError::Command { .. }
    ));
    assert_eq!(
        db.session_execution_dir(&scratchpad.session_id).unwrap(),
        None
    );
    assert_eq!(
        wm.handle_for(&scratchpad.session_id).and_then(|h| h.pid()),
        orig_pid
    );
    assert_eq!(
        wm.test_env_for(&scratchpad.session_id).unwrap().incarnation,
        first["incarnation"].as_str().unwrap()
    );
    assert!(rx.try_recv().is_err());
    let _ = sm.close_session(&scratchpad.session_id).await;
    drain(&mut rx);

    // Chat marker refusal
    let chat = sm.start_session(identity.clone(), &sink).await.unwrap();
    let first = wait_for_start(&mut rx, &identity).await;
    let orig_pid = wm.handle_for(&chat.session_id).and_then(|h| h.pid());
    db.record_chat_session(&chat.session_id).unwrap();
    drain(&mut rx);
    let err = sm
        .change_execution_directory(&chat.session_id, &execution, true, &sink)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        archimedes_lib::agent::SessionError::Command { .. }
    ));
    assert_eq!(db.session_execution_dir(&chat.session_id).unwrap(), None);
    assert_eq!(
        wm.handle_for(&chat.session_id).and_then(|h| h.pid()),
        orig_pid
    );
    assert_eq!(
        wm.test_env_for(&chat.session_id).unwrap().incarnation,
        first["incarnation"].as_str().unwrap()
    );
    assert!(rx.try_recv().is_err());
    let _ = sm.close_session(&chat.session_id).await;
    drain(&mut rx);

    // Task Assistant marker refusal
    let ta = sm.start_session(identity.clone(), &sink).await.unwrap();
    let first = wait_for_start(&mut rx, &identity).await;
    let orig_pid = wm.handle_for(&ta.session_id).and_then(|h| h.pid());
    db.record_task_assistant_session(&ta.session_id, identity.to_string_lossy().as_ref())
        .unwrap();
    drain(&mut rx);
    let err = sm
        .change_execution_directory(&ta.session_id, &execution, true, &sink)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        archimedes_lib::agent::SessionError::Command { .. }
    ));
    assert_eq!(db.session_execution_dir(&ta.session_id).unwrap(), None);
    assert_eq!(
        wm.handle_for(&ta.session_id).and_then(|h| h.pid()),
        orig_pid
    );
    assert_eq!(
        wm.test_env_for(&ta.session_id).unwrap().incarnation,
        first["incarnation"].as_str().unwrap()
    );
    assert!(rx.try_recv().is_err());
    let _ = sm.close_session(&ta.session_id).await;
    drain(&mut rx);

    // Chat workspace `cwd` backstop refusal (session row exists in
    // `<app_data>/chat-workspace` WITHOUT any `chat_sessions` marker row).
    let app_data = root.path().join("app_data");
    let chat_ws = app_data.join("chat-workspace");
    std::fs::create_dir_all(&chat_ws).unwrap();
    let chat_ws = std::fs::canonicalize(chat_ws).unwrap();
    sm.attach_chat_workspace(app_data);

    let unlabelled_chat = sm.start_session(chat_ws.clone(), &sink).await.unwrap();
    let first = wait_for_start(&mut rx, &chat_ws).await;
    let orig_pid = wm
        .handle_for(&unlabelled_chat.session_id)
        .and_then(|h| h.pid());
    assert!(!db
        .chat_session_ids()
        .unwrap()
        .contains(&unlabelled_chat.session_id));
    drain(&mut rx);
    let err = sm
        .change_execution_directory(&unlabelled_chat.session_id, &execution, true, &sink)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        archimedes_lib::agent::SessionError::Command { .. }
    ));
    assert_eq!(
        db.session_execution_dir(&unlabelled_chat.session_id)
            .unwrap(),
        None
    );
    assert_eq!(
        wm.handle_for(&unlabelled_chat.session_id)
            .and_then(|h| h.pid()),
        orig_pid
    );
    assert_eq!(
        wm.test_env_for(&unlabelled_chat.session_id)
            .unwrap()
            .incarnation,
        first["incarnation"].as_str().unwrap()
    );
    assert!(rx.try_recv().is_err());
    let _ = sm.close_session(&unlabelled_chat.session_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn marker_read_failure_fails_closed_without_restart_write_or_event() {
    for table in [
        "chat_sessions",
        "scratchpad_sessions",
        "task_assistant_sessions",
    ] {
        let (root, identity, execution) = fixture();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
        let (sm, wm, db) = manager(root.path(), &sink);

        let info = sm.start_session(identity.clone(), &sink).await.unwrap();
        let first = wait_for_start(&mut rx, &identity).await;
        let orig_pid = wm.handle_for(&info.session_id).and_then(|h| h.pid());
        drain(&mut rx);

        let raw_conn = rusqlite::Connection::open(db.path()).expect("open raw connection");
        raw_conn
            .execute_batch(&format!("DROP TABLE {table};"))
            .expect("drop marker table");
        drop(raw_conn);

        let err = sm
            .change_execution_directory(&info.session_id, &execution, true, &sink)
            .await
            .unwrap_err();
        assert!(
            matches!(err, archimedes_lib::agent::SessionError::Io(_)),
            "dropping {table} must fail closed with SessionError::Io, got {err:?}"
        );
        assert!(wm.test_is_attached(&info.session_id));
        assert_eq!(
            wm.handle_for(&info.session_id).and_then(|h| h.pid()),
            orig_pid,
            "dropping {table} must leave original Worker untouched"
        );
        assert_eq!(
            wm.test_env_for(&info.session_id).unwrap().incarnation,
            first["incarnation"].as_str().unwrap()
        );
        assert_eq!(
            db.session_execution_dir(&info.session_id).unwrap(),
            None,
            "dropping {table} must not persist session_execution_dirs"
        );
        assert!(
            rx.try_recv().is_err(),
            "dropping {table} must emit 0 session-execution-directory events"
        );
        let _ = sm.close_session(&info.session_id).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_restart_preserves_pending_handoff_until_next_prompt() {
    let (root, identity, execution) = fixture();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
    let (sm, wm, db) = manager(root.path(), &sink);

    let info = sm.start_session(identity.clone(), &sink).await.unwrap();
    wait_for_start(&mut rx, &identity).await;
    db.record_message(&info.session_id, "user", None, r#"{"text":"prior ask"}"#)
        .unwrap();
    db.record_message(
        &info.session_id,
        "agent-text",
        Some("m1"),
        r#"{"text":"prior answer"}"#,
    )
    .unwrap();
    db.update_session_capabilities(
        &info.session_id,
        &json!({
            "model": "fake/m1",
            "loadSession": true,
            "pendingHandoff": true
        })
        .to_string(),
    )
    .unwrap();
    drain(&mut rx);

    let accepted = sm
        .change_execution_directory(&info.session_id, &execution, true, &sink)
        .await
        .unwrap();
    assert_eq!(accepted, execution);
    wait_for_start(&mut rx, &execution).await;
    assert!(wm.test_is_attached(&info.session_id));

    let after_restart: Value = serde_json::from_str(
        &db.session(&info.session_id)
            .unwrap()
            .unwrap()
            .capabilities_json,
    )
    .unwrap();
    assert_eq!(
        after_restart["pendingHandoff"],
        json!(true),
        "restart must preserve pendingHandoff until the next prompt"
    );

    sm.send_prompt(&info.session_id, "follow up".to_string())
        .await
        .unwrap();
    let after_prompt: Value = serde_json::from_str(
        &db.session(&info.session_id)
            .unwrap()
            .unwrap()
            .capabilities_json,
    )
    .unwrap();
    assert!(
        after_prompt.get("pendingHandoff").is_none(),
        "next prompt must consume pendingHandoff"
    );
    let _ = sm.close_session(&info.session_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_restart_rollback_preserves_pending_handoff_and_prior_execution_dir() {
    let (root, identity, execution) = fixture();
    let prior_dir = root.path().join("prior");
    std::fs::create_dir_all(&prior_dir).unwrap();
    let prior_dir = std::fs::canonicalize(prior_dir).unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
    let (sm, wm, db) = manager(root.path(), &sink);

    let info = sm.start_session(identity.clone(), &sink).await.unwrap();
    wait_for_start(&mut rx, &identity).await;

    // Establish a pre-existing Some(prior_dir) execution directory.
    sm.change_execution_directory(&info.session_id, &prior_dir, true, &sink)
        .await
        .unwrap();
    wait_for_start(&mut rx, &prior_dir).await;
    assert_eq!(
        db.session_execution_dir(&info.session_id).unwrap(),
        Some(prior_dir.to_string_lossy().to_string())
    );

    db.record_message(&info.session_id, "user", None, r#"{"text":"prior turn"}"#)
        .unwrap();
    db.update_session_capabilities(
        &info.session_id,
        &json!({
            "model": "fake/m1",
            "loadSession": true,
            "pendingHandoff": true
        })
        .to_string(),
    )
    .unwrap();
    fail_requested_directory_write(&db, &execution);
    drain(&mut rx);

    let err = sm
        .change_execution_directory(&info.session_id, &execution, true, &sink)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("injected persistence failure"),
        "{err}"
    );

    assert_eq!(
        db.session_execution_dir(&info.session_id).unwrap(),
        Some(prior_dir.to_string_lossy().to_string()),
        "rollback must restore pre-existing Some(prior_dir)"
    );
    let restored = wait_for_start(&mut rx, &prior_dir).await;
    assert_eq!(
        restored["executionCwd"],
        json!(prior_dir.to_string_lossy().to_string())
    );
    assert_eq!(
        wm.test_env_for(&info.session_id)
            .unwrap()
            .execution_cwd
            .as_deref(),
        Some(prior_dir.to_string_lossy().as_ref())
    );
    assert!(rx.try_recv().is_err(), "rollback emits no accepted event");

    let after_rollback: Value = serde_json::from_str(
        &db.session(&info.session_id)
            .unwrap()
            .unwrap()
            .capabilities_json,
    )
    .unwrap();
    assert_eq!(
        after_rollback["pendingHandoff"],
        json!(true),
        "rollback must preserve pendingHandoff"
    );

    // Next prompt still consumes the preserved pendingHandoff cleanly.
    sm.send_prompt(&info.session_id, "after rollback".to_string())
        .await
        .unwrap();
    let after_prompt: Value = serde_json::from_str(
        &db.session(&info.session_id)
            .unwrap()
            .unwrap()
            .capabilities_json,
    )
    .unwrap();
    assert!(after_prompt.get("pendingHandoff").is_none());
    let _ = sm.close_session(&info.session_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_restart_reports_combined_error_when_rollback_also_fails() {
    let (root, identity, execution) = fixture();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(RecSink { tx });
    let factory = Arc::new(FailAfterFirstSpawnFactory {
        calls: AtomicUsize::new(0),
    });
    let (sm, _wm, db) = manager_with_factory(root.path(), &sink, factory);

    let info = sm.start_session(identity.clone(), &sink).await.unwrap();
    wait_for_start(&mut rx, &identity).await;
    drain(&mut rx);

    let err = sm
        .change_execution_directory(&info.session_id, &execution, true, &sink)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        matches!(err, archimedes_lib::agent::SessionError::Command { .. }),
        "{err:?}"
    );
    assert!(
        msg.contains("replacement failed") && msg.contains("rollback failed"),
        "expected combined replacement + rollback error, got: {msg}"
    );
    assert_eq!(db.session_execution_dir(&info.session_id).unwrap(), None);
    assert!(rx.try_recv().is_err(), "double failure emits no event");
}
