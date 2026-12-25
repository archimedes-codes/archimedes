//! Focused tests for Target task dispatch and its lifecycle bookkeeping.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::agent::harness::{Model, ModelCatalog};
use crate::agent::worker::client::{WorkerError, WorkerHandle};
use crate::agent::worker::manager::{WorkerFactory, WorkerManager};
use crate::agent::{EventSink, SessionManager};
use crate::lever::remote::events::{RemoteEventBus, RemoteEventFrame, TeeEventSink};
use crate::lever::remote::server::{RemoteDeviceIdentity, ServerState};
use crate::lever::remote::task_dispatch::{
    dispatch_error_response, move_error, prompt_failed, start_error, RemoteTaskDispatchRequest,
};
use crate::storage::{BatchingPersistence, Db, RemoteTaskSessionRow};

fn dispatch_request(fixture: &DispatchFixture, prompt: &str) -> RemoteTaskDispatchRequest {
    RemoteTaskDispatchRequest {
        task_id: fixture.task_id.clone(),
        space_sync_key: "git:example.com/team/shared".to_string(),
        stage_slug: "research".to_string(),
        prompt: prompt.to_string(),
    }
}

fn remote_row(fixture: &DispatchFixture, session_id: &str, status: &str) -> RemoteTaskSessionRow {
    RemoteTaskSessionRow {
        task_id: fixture.task_id.clone(),
        device_id: "device-b".to_string(),
        device_name: "PC B".to_string(),
        session_id: session_id.to_string(),
        stage_slug: Some("research".to_string()),
        status: status.to_string(),
        updated_at: 1,
    }
}

#[test]
fn dispatch_request_uses_the_camel_case_wire_shape() {
    let request: RemoteTaskDispatchRequest = serde_json::from_value(json!({
        "taskId": "tsk_123",
        "spaceSyncKey": "git:example.com/team/shared",
        "stageSlug": "research",
        "prompt": "Let's work on Research."
    }))
    .expect("the request deserialises");
    assert_eq!(request.task_id, "tsk_123");
    assert_eq!(request.space_sync_key, "git:example.com/team/shared");
    assert_eq!(request.stage_slug, "research");
    assert_eq!(request.prompt, "Let's work on Research.");

    let wire = serde_json::to_value(request).expect("the request serialises");
    assert!(wire.get("taskId").is_some());
    assert!(wire.get("spaceSyncKey").is_some());
    assert!(wire.get("stageSlug").is_some());
}

#[test]
fn an_unmapped_space_is_a_structured_conflict_not_a_generic_error() {
    let response = dispatch_error_response(
        "remote_space_unmapped",
        "This Space is not linked on the target machine.",
    );
    assert_eq!(response.status, axum::http::StatusCode::CONFLICT);
    let body: Value = serde_json::from_slice(&response.body).expect("JSON error body");
    assert_eq!(body["kind"], "remote_space_unmapped");
    assert!(body["message"]
        .as_str()
        .is_some_and(|message| message.contains("not linked")));
}

#[test]
fn a_missing_task_is_a_structured_not_found() {
    let response = dispatch_error_response(
        "remote_task_not_found",
        "The Task is not available on the target machine.",
    );
    assert_eq!(response.status, axum::http::StatusCode::NOT_FOUND);
    let body: Value = serde_json::from_slice(&response.body).expect("JSON error body");
    assert_eq!(body["kind"], "remote_task_not_found");
}

#[test]
fn invalid_moves_and_storage_failures_have_distinct_statuses() {
    let invalid = dispatch_error_response("remote_invalid_move", "invalid stage");
    assert_eq!(invalid.status, axum::http::StatusCode::BAD_REQUEST);
    let storage = dispatch_error_response("remote_storage_error", "database unavailable");
    assert_eq!(
        storage.status,
        axum::http::StatusCode::INTERNAL_SERVER_ERROR
    );
    let already_running = dispatch_error_response(
        "remote_task_already_running",
        "This Task already has a running session on this device.",
    );
    assert_eq!(already_running.status, axum::http::StatusCode::CONFLICT);
    let body: Value = serde_json::from_slice(&already_running.body).expect("JSON error body");
    assert_eq!(body["kind"], "remote_task_already_running");
    // The sync-pending error is a distinct 503, not a generic 400.
    let sync_pending = dispatch_error_response(
        super::task_dispatch::SYNC_PENDING_ERROR_KIND,
        "The Task is not yet visible on the target machine; the board may still be syncing.",
    );
    assert_eq!(
        sync_pending.status,
        axum::http::StatusCode::SERVICE_UNAVAILABLE
    );
    let body: Value = serde_json::from_slice(&sync_pending.body).expect("JSON error body");
    assert_eq!(body["kind"], "remote_sync_pending");
}

#[test]
fn operational_move_and_start_failures_are_server_errors() {
    let response = move_error(crate::agent::TasksError::Other(
        "dispatch blocking task failed".to_string(),
    ));
    assert_eq!(
        response.status,
        axum::http::StatusCode::INTERNAL_SERVER_ERROR
    );

    let response = start_error(crate::agent::SessionError::Command {
        error: "worker spawn failed".to_string(),
    });
    assert_eq!(
        response.status,
        axum::http::StatusCode::INTERNAL_SERVER_ERROR
    );

    let response = start_error(crate::agent::SessionError::FolderMissing {
        path: "/missing".to_string(),
    });
    assert_eq!(response.status, axum::http::StatusCode::BAD_REQUEST);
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

    fn events(&self) -> Vec<(String, Value)> {
        self.events.lock().expect("event log").clone()
    }
}

impl EventSink for RecordingSink {
    fn emit(&self, event: &str, payload: Value) {
        self.events
            .lock()
            .expect("event log")
            .push((event.to_string(), payload));
    }
}

struct FakeWorkerFactory;

impl WorkerFactory for FakeWorkerFactory {
    fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
        WorkerHandle::spawn(&fixture_path())
    }
}

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .join("target/debug/fake_worker")
}

fn test_catalog() -> ModelCatalog {
    ModelCatalog {
        models: vec![Model {
            id: "m1".to_string(),
            provider: "fake".to_string(),
            base_url: String::new(),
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

struct DispatchFixture {
    _dir: crate::test_support::ScratchDir,
    state: ServerState,
    db: Arc<Db>,
    sink: Arc<RecordingSink>,
    wm: Arc<WorkerManager>,
    lifecycle: tokio::task::JoinHandle<()>,
    lifecycle_shutdown: tokio_util::sync::CancellationToken,
    task_id: String,
    space: String,
}

fn dispatch_fixture() -> DispatchFixture {
    let dir = crate::test_support::ScratchDir::in_env_temp("remote-dispatch-", "scratch");
    let db = Arc::new(Db::open(&dir.join("archimedes.db")).expect("test db"));
    let space_path = dir.join("space");
    std::fs::create_dir(&space_path).expect("space directory");
    // Use the CANONICAL path — `upsert_space`/`set_space_sync_key` store the
    // canonical key, and dispatch compares against it.
    let space = std::fs::canonicalize(&space_path)
        .expect("canonicalize space")
        .display()
        .to_string();
    db.upsert_space(&space, true).expect("space row");
    db.set_space_sync_key(&space, "git:example.com/team/shared")
        .expect("space sync key");
    let task = db
        .create_task(&space, "Remote dispatch", None, Some("research"))
        .expect("task row");

    let sink = Arc::new(RecordingSink::new());
    let bus = RemoteEventBus::new();
    let tee: Arc<dyn EventSink> = Arc::new(TeeEventSink::new(sink.clone(), bus.clone()));
    let batched = Arc::new(BatchingPersistence::with_interval(
        db.clone(),
        Duration::from_secs(3600),
    ));
    let mut manager = SessionManager::new(dir.to_path_buf());
    manager.attach_db(db.clone());
    manager.set_catalog(test_catalog());
    manager.set_sink(tee.clone());
    let manager = Arc::new(manager);
    let wm = {
        let manager = manager.clone();
        let events = manager.clone();
        Arc::new(WorkerManager::new(
            Arc::new(FakeWorkerFactory),
            Arc::new(
                move |session_id: String, code: Option<i32>, pid: Option<u32>| {
                    manager.on_worker_crash(&session_id, code, pid);
                },
            ),
            Arc::new(
                move |session_id: String,
                      is_subagent: bool,
                      event: crate::agent::worker::client::WorkerInboundEvent| {
                    events.on_worker_event(&session_id, is_subagent, event);
                },
            ),
            Arc::new(|_session_id: &str| None),
        ))
    };
    manager.attach_worker_manager(wm.clone());
    let sessions = manager;
    let state = ServerState {
        sessions,
        db: db.clone(),
        device: RemoteDeviceIdentity {
            device_id: "device-b".to_string(),
            device_name: "PC B".to_string(),
        },
        sink: tee,
        bus: bus.clone(),
        tracker: Default::default(),
        verifier: None,
        tls_identity: None,
        control_enabled: Arc::new(|| true),
        workers: wm.clone(),
        batched,
        task_dispatch: Arc::new(tokio::sync::Mutex::new(())),
    };
    let lifecycle_shutdown = tokio_util::sync::CancellationToken::new();
    let lifecycle = crate::lever::remote::task_lifecycle::install(
        &bus,
        db.clone(),
        "device-b".to_string(),
        lifecycle_shutdown.clone(),
    );
    DispatchFixture {
        _dir: dir,
        state,
        db,
        sink,
        wm,
        lifecycle,
        lifecycle_shutdown,
        task_id: task.id,
        space,
    }
}

impl Drop for DispatchFixture {
    fn drop(&mut self) {
        self.lifecycle_shutdown.cancel();
        self.lifecycle.abort();
    }
}

#[tokio::test]
async fn lifecycle_events_update_only_rows_owned_by_this_target() {
    let fixture = dispatch_fixture();
    let own = RemoteTaskSessionRow {
        task_id: fixture.task_id.clone(),
        device_id: "device-b".to_string(),
        device_name: "PC B".to_string(),
        session_id: "arch_own".to_string(),
        stage_slug: Some("research".to_string()),
        status: "running".to_string(),
        updated_at: 1,
    };
    let mut other = own.clone();
    other.device_id = "device-c".to_string();
    other.session_id = "arch_other".to_string();
    fixture
        .db
        .upsert_remote_task_session(&own)
        .expect("own remote row");
    fixture
        .db
        .upsert_remote_task_session(&other)
        .expect("other device row");
    let before = fixture.db.take_dirty_snapshot().expect("dirty snapshot");
    fixture
        .db
        .clear_dirty_versions(&before)
        .expect("clear fixtures");

    crate::lever::remote::task_lifecycle::apply_event(
        &fixture.db,
        "device-b",
        &RemoteEventFrame::new("session-closed", json!({ "sessionId": "arch_own" })),
    )
    .await
    .expect("lifecycle event applied");

    let rows = fixture
        .db
        .list_remote_task_sessions_for_space(&fixture.space)
        .expect("remote rows");
    let own_row = rows
        .iter()
        .find(|row| row.session_id == "arch_own")
        .expect("own row");
    let other_row = rows
        .iter()
        .find(|row| row.session_id == "arch_other")
        .expect("other row");
    assert_eq!(own_row.status, "closed");
    assert_eq!(other_row.status, "running");
    let dirty = fixture.db.take_dirty_snapshot().expect("dirty rows");
    assert!(dirty
        .iter()
        .any(|entry| entry.kind == crate::lever::schema::RecordKind::RemoteTaskSession));
}

#[tokio::test]
async fn dispatch_starts_links_and_sends_a_real_fake_worker_prompt() {
    let fixture = dispatch_fixture();
    let request = dispatch_request(&fixture, "Work on the remote dispatch test.");

    let lever = wiremock::MockServer::start().await;
    super::tests::mount_current_device(&lever, 200, super::tests::current_device("owner-1")).await;
    let credential = crate::lever::store::LeverCredential {
        base_url: lever.uri(),
        token: "target-token".to_string(),
        owner_hint: "owner-1".to_string(),
        paired_at: 1,
    };
    crate::lever::store::save(
        &crate::lever::store::credential_path_in(fixture._dir.path()),
        &credential,
    )
    .expect("managed credential");
    let identity =
        crate::lever::remote::tls_identity::TlsIdentity::generate().expect("test TLS identity");
    let pin = identity.pin();
    let mut state = fixture.state.clone();
    state.tls_identity = Some(Arc::new(identity));
    state.verifier =
        crate::lever::remote::auth::BearerVerifier::from_managed(&credential, fixture._dir.path());
    let shutdown = tokio_util::sync::CancellationToken::new();
    let (endpoint, server) = crate::lever::remote::server::serve(state, shutdown.clone())
        .await
        .expect("production server starts");
    let client = crate::lever::remote::pinned_client::build_pinned_client(
        pin,
        Duration::from_secs(2),
        Some(Duration::from_secs(10)),
    )
    .expect("pinned client");
    let response = client
        .post(format!(
            "https://127.0.0.1:{}/remote/v1/tasks/dispatch",
            endpoint.port
        ))
        .header("Authorization", "Bearer caller-token")
        .json(&request)
        .send()
        .await
        .expect("dispatch request sent")
        .error_for_status()
        .expect("dispatch succeeds")
        .json::<RemoteTaskSessionRow>()
        .await
        .expect("dispatch response is a remote link");
    shutdown.cancel();
    server.abort();
    assert_eq!(response.device_id, "device-b");
    assert_eq!(response.device_name, "PC B");
    assert_eq!(response.stage_slug.as_deref(), Some("research"));
    assert_eq!(response.status, "running");

    let links = fixture
        .db
        .task_sessions(&fixture.task_id)
        .expect("task links");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].session_id, response.session_id);
    assert_eq!(links[0].stage_slug.as_deref(), Some("research"));
    let rows = fixture
        .db
        .list_remote_task_sessions_for_space(&fixture.space)
        .expect("remote rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].session_id, response.session_id);

    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if fixture.sink.events().iter().any(|(event, payload)| {
                event == "session-update"
                    && payload.get("sessionId").and_then(Value::as_str)
                        == Some(response.session_id.as_str())
                    && payload
                        .get("update")
                        .and_then(|update| update.get("sessionUpdate"))
                        .and_then(Value::as_str)
                        == Some("agent_message_chunk")
            }) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the fake worker emitted the dispatched prompt");

    assert!(fixture.wm.test_is_attached(&response.session_id));
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let rows = fixture
                .db
                .list_remote_task_sessions_for_space(&fixture.space)
                .expect("remote rows");
            if rows[0].status == "settled" {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the dispatched prompt settled the remote row");
    let dirty = fixture.db.take_dirty_snapshot().expect("dirty rows");
    assert!(dirty
        .iter()
        .any(|entry| entry.kind == crate::lever::schema::RecordKind::RemoteTaskSession));
    fixture
        .state
        .sessions
        .close_session(&response.session_id)
        .await
        .expect("close dispatched session");
}

#[tokio::test]
async fn dispatch_rejects_a_second_live_session_for_the_same_task_and_device() {
    let fixture = dispatch_fixture();
    // Start a REAL live session for the task so the `running` row is genuine.
    let info = crate::commands::tasks::start_task_session_inner(
        &fixture.state.sessions,
        fixture.db.clone(),
        &fixture.state.sink,
        PathBuf::from(&fixture.space),
        fixture.task_id.clone(),
        Some("research".to_string()),
    )
    .await
    .expect("the live session starts");
    let session_id = info.session_id.clone();
    fixture
        .db
        .upsert_remote_task_session(&remote_row(&fixture, &session_id, "running"))
        .expect("running remote row");
    assert!(fixture.wm.test_is_attached(&session_id));

    let error = super::task_dispatch::dispatch_for_test(
        fixture.state.clone(),
        dispatch_request(&fixture, "Start another session."),
    )
    .await
    .expect_err("a second live session must not start");

    assert_eq!(error.status, axum::http::StatusCode::CONFLICT);
    let body: Value = serde_json::from_slice(&error.body).expect("JSON error body");
    assert_eq!(body["kind"], "remote_task_already_running");
    assert_eq!(
        fixture
            .db
            .list_remote_task_sessions_for_space(&fixture.space)
            .expect("remote rows")
            .len(),
        1,
        "the rejected dispatch writes no second link"
    );

    fixture
        .state
        .sessions
        .close_session(&session_id)
        .await
        .expect("close the live session");
}

#[tokio::test]
async fn settled_closed_and_stalled_rows_do_not_block_a_new_dispatch() {
    let fixture = dispatch_fixture();
    for (index, status) in ["settled", "closed", "stalled"].into_iter().enumerate() {
        let mut row = remote_row(&fixture, &format!("arch_{status}"), status);
        row.device_id = format!("device-{index}");
        fixture
            .db
            .upsert_remote_task_session(&row)
            .expect("settled remote row");
    }

    let row = super::task_dispatch::dispatch_for_test(
        fixture.state.clone(),
        dispatch_request(&fixture, "Start after the earlier sessions ended."),
    )
    .await
    .expect("settled, closed and stalled rows do not block dispatch");

    assert_eq!(row.status, "running");
    assert!(fixture.wm.test_is_attached(&row.session_id));
    fixture
        .state
        .sessions
        .close_session(&row.session_id)
        .await
        .expect("close dispatched session");
}

#[tokio::test]
async fn dispatch_closes_the_new_session_when_the_remote_link_write_fails() {
    let fixture = dispatch_fixture();
    let connection = rusqlite::Connection::open(fixture.db.path()).expect("fixture connection");
    connection
        .execute_batch(
            "CREATE TRIGGER fail_remote_link_insert
             BEFORE INSERT ON remote_task_sessions
             BEGIN
               SELECT RAISE(ABORT, 'injected remote link failure');
             END;",
        )
        .expect("install the link-write failure trigger");

    let error = super::task_dispatch::dispatch_for_test(
        fixture.state.clone(),
        dispatch_request(&fixture, "Start and then fail the link write."),
    )
    .await
    .expect_err("the remote link write must fail");

    assert_eq!(error.status, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
    let body: Value = serde_json::from_slice(&error.body).expect("JSON error body");
    assert_eq!(body["kind"], "remote_storage_error");
    assert!(body["message"]
        .as_str()
        .is_some_and(|message| message.contains("injected remote link failure")));

    let links = fixture
        .db
        .task_sessions(&fixture.task_id)
        .expect("the local task link was written before the remote link");
    assert_eq!(links.len(), 1);
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            if fixture.state.sessions.session_count().await == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the newly started session finishes closing after the link failure");
    assert_eq!(fixture.state.sessions.session_count().await, 0);
    assert!(fixture
        .db
        .list_remote_task_sessions_for_space(&fixture.space)
        .expect("remote rows")
        .is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_failed_prompt_without_a_real_close_does_not_publish_synthetic_closed() {
    let fixture = dispatch_fixture();
    let mut lifecycle = fixture.state.bus.subscribe_lifecycle();
    let failure = tokio::spawn({
        let manager = fixture.state.sessions.clone();
        let workers = fixture.wm.clone();
        let bus = fixture.state.bus.clone();
        let db = fixture.db.clone();
        async move {
            prompt_failed(
                &manager,
                &workers,
                &bus,
                &db,
                "device-b",
                "arch_missing",
                crate::agent::SessionError::UnknownSession {
                    id: "arch_missing".to_string(),
                },
            )
            .await;
        }
    });

    tokio::time::advance(Duration::from_secs(3)).await;
    failure.await.expect("prompt failure cleanup completes");

    let mut frames = Vec::new();
    while let Ok(frame) = lifecycle.try_recv() {
        frames.push(frame);
    }
    assert_eq!(frames.len(), 1, "only the stalled projection is published");
    assert_eq!(frames[0].kind, "session-stalled");
    assert_eq!(
        frames[0].payload.get("sessionId").and_then(Value::as_str),
        Some("arch_missing")
    );
}

#[tokio::test]
async fn a_failed_dispatched_prompt_closes_the_new_session_before_stalling_its_row() {
    let fixture = dispatch_fixture();
    let info = crate::commands::tasks::start_task_session_inner(
        &fixture.state.sessions,
        fixture.db.clone(),
        &fixture.state.sink,
        PathBuf::from(&fixture.space),
        fixture.task_id.clone(),
        Some("research".to_string()),
    )
    .await
    .expect("the session starts before its prompt");
    let session_id = info.session_id;
    let row = remote_row(&fixture, &session_id, "running");
    fixture
        .db
        .upsert_remote_task_session(&row)
        .expect("running remote row");
    assert!(fixture.wm.test_is_attached(&session_id));

    prompt_failed(
        &fixture.state.sessions,
        &fixture.wm,
        &fixture.state.bus,
        &fixture.db,
        "device-b",
        &session_id,
        crate::agent::SessionError::Command {
            error: "injected prompt failure".to_string(),
        },
    )
    .await;

    assert!(
        !fixture.wm.test_is_attached(&session_id),
        "the failed dispatch must not strand its live Worker"
    );
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            let rows = fixture
                .db
                .list_remote_task_sessions_for_space(&fixture.space)
                .expect("remote rows");
            if rows.len() == 1 && rows[0].session_id == session_id {
                assert_eq!(rows[0].status, "stalled");
                tokio::time::sleep(Duration::from_millis(100)).await;
                let rows = fixture
                    .db
                    .list_remote_task_sessions_for_space(&fixture.space)
                    .expect("remote rows after close");
                assert_eq!(
                    rows[0].status, "stalled",
                    "the close event must not overwrite the failure projection"
                );
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the failed prompt projects the row as stalled");
}

/// A stale saved `running` row whose session is NOT live must not block a new
/// dispatch: the guard reconciles against live session/worker state and marks
/// the stale row `stalled` (through the existing dirty status writer) instead
/// of refusing forever. A genuinely live session still excludes a second one.
#[tokio::test]
async fn a_stale_running_row_with_no_live_session_is_reconciled_not_blocking() {
    let fixture = dispatch_fixture();
    // A saved `running` row whose session id has NO live session and NO live
    // worker — the app crashed or the worker died without a lifecycle event.
    fixture
        .db
        .upsert_remote_task_session(&remote_row(&fixture, "arch_stale", "running"))
        .expect("stale running row");
    assert_eq!(fixture.state.sessions.session_count().await, 0);
    assert!(!fixture.wm.test_is_attached("arch_stale"));

    // Clear the dirty queue so the reconciliation's own mark is observable.
    let before = fixture.db.take_dirty_snapshot().expect("dirty snapshot");
    fixture
        .db
        .clear_dirty_versions(&before)
        .expect("clear fixtures");

    let row = super::task_dispatch::dispatch_for_test(
        fixture.state.clone(),
        dispatch_request(&fixture, "Start after the stale row."),
    )
    .await
    .expect("a stale running row must not block a new dispatch");

    assert_eq!(row.status, "running");
    assert!(fixture.wm.test_is_attached(&row.session_id));

    // The stale row was reconciled to `stalled` through the dirty status writer.
    let rows = fixture
        .db
        .list_remote_task_sessions_for_space(&fixture.space)
        .expect("remote rows");
    let stale = rows
        .iter()
        .find(|r| r.session_id == "arch_stale")
        .expect("the stale row still exists");
    assert_eq!(stale.status, "stalled", "the stale row is reconciled");
    let dirty = fixture.db.take_dirty_snapshot().expect("dirty rows");
    assert!(
        dirty
            .iter()
            .any(|entry| entry.kind == crate::lever::schema::RecordKind::RemoteTaskSession),
        "the reconciliation is marked dirty for sync"
    );

    fixture
        .state
        .sessions
        .close_session(&row.session_id)
        .await
        .expect("close dispatched session");
}

/// A crashed Worker retains its session `live` row and registry entry, but its
/// saved `running` row must not block a replacement dispatch.
#[tokio::test]
async fn a_crashed_worker_with_retained_entries_is_reconciled_and_allows_dispatch() {
    let fixture = dispatch_fixture();
    // Start a real live session for the task and link it as `running`.
    let info = crate::commands::tasks::start_task_session_inner(
        &fixture.state.sessions,
        fixture.db.clone(),
        &fixture.state.sink,
        PathBuf::from(&fixture.space),
        fixture.task_id.clone(),
        Some("research".to_string()),
    )
    .await
    .expect("the live session starts");
    let session_id = info.session_id.clone();
    fixture
        .db
        .upsert_remote_task_session(&remote_row(&fixture, &session_id, "running"))
        .expect("running remote row before the crash");
    assert!(fixture.wm.test_is_attached(&session_id));
    assert!(fixture.state.sessions.has_live_session(&session_id).await);

    // Drive the real Worker through its crash scenario. The crash handler
    // intentionally retains both the session's `live` row and the worker
    // registry entry; only process liveness can distinguish this from a live
    // session after the exit has been observed.
    fixture
        .state
        .sessions
        .send_prompt(&session_id, "__crash__".to_string())
        .await
        .expect("the crash prompt reaches the worker");
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if fixture.state.sessions.stalled_info(&session_id).is_some()
                && !fixture.state.sessions.has_live_session(&session_id).await
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the crashed worker exits and its retained entries are reconciled");
    assert!(
        fixture.wm.test_is_attached(&session_id),
        "the crash path retains the worker registry entry"
    );

    // Model the crash after a renderer restart / missed lifecycle projection:
    // the durable row is still `running` even though the process is gone.
    fixture
        .db
        .upsert_remote_task_session(&remote_row(&fixture, &session_id, "running"))
        .expect("restore the stale running row");

    let row = super::task_dispatch::dispatch_for_test(
        fixture.state.clone(),
        dispatch_request(&fixture, "Start after the crashed worker."),
    )
    .await
    .expect("a crashed worker with retained entries must not block dispatch");

    assert_ne!(row.session_id, session_id);
    assert!(fixture.wm.test_is_attached(&row.session_id));
    let rows = fixture
        .db
        .list_remote_task_sessions_for_space(&fixture.space)
        .expect("remote rows");
    let stale = rows
        .iter()
        .find(|candidate| candidate.session_id == session_id)
        .expect("the crashed row remains as reconciliation evidence");
    assert_eq!(stale.status, "stalled");

    fixture
        .state
        .sessions
        .close_session(&row.session_id)
        .await
        .expect("close the replacement session");
}

/// A genuinely LIVE session for the same task and device still excludes a
/// second dispatch — process liveness must not weaken that guard.
#[tokio::test]
async fn a_live_session_still_excludes_a_second_dispatch() {
    let fixture = dispatch_fixture();
    let info = crate::commands::tasks::start_task_session_inner(
        &fixture.state.sessions,
        fixture.db.clone(),
        &fixture.state.sink,
        PathBuf::from(&fixture.space),
        fixture.task_id.clone(),
        Some("research".to_string()),
    )
    .await
    .expect("the live session starts");
    let session_id = info.session_id.clone();
    fixture
        .db
        .upsert_remote_task_session(&remote_row(&fixture, &session_id, "running"))
        .expect("running remote row");
    assert!(fixture.wm.test_is_attached(&session_id));
    assert!(fixture.state.sessions.has_live_session(&session_id).await);

    let error = super::task_dispatch::dispatch_for_test(
        fixture.state.clone(),
        dispatch_request(&fixture, "Start another session."),
    )
    .await
    .expect_err("a live session must still block a second dispatch");

    assert_eq!(error.status, axum::http::StatusCode::CONFLICT);
    let body: Value = serde_json::from_slice(&error.body).expect("JSON error body");
    assert_eq!(body["kind"], "remote_task_already_running");

    fixture
        .state
        .sessions
        .close_session(&session_id)
        .await
        .expect("close the live session");
}

/// The dispatch's Space-path comparison is canonical-safe: a task stored under
/// a NON-canonical spelling of the linked Space (e.g. a path with `..` or a
/// symlink) still resolves to the mapped Space instead of returning
/// `remote_task_not_found`.
#[tokio::test]
async fn dispatch_matches_the_task_despite_a_non_canonical_stored_space_path() {
    let fixture = dispatch_fixture();
    // Build a task whose stored space_path is a NON-canonical spelling of the
    // same directory: `<space>/sub/../` resolves to the space but is stored raw.
    // Start from the original temp-directory spelling, not `fixture.space`:
    // on Windows canonicalization produces a `\\?\\` verbatim path, where a
    // trailing `..` is not resolved like a normal path component.
    let sub = fixture._dir.path().join("space").join("sub");
    std::fs::create_dir_all(&sub).expect("sub directory");
    let raw_path = sub.join("..");
    let raw_spelling = raw_path.display().to_string();
    assert_ne!(
        raw_spelling, fixture.space,
        "the stored spelling must be genuinely non-canonical"
    );
    assert_eq!(
        std::fs::canonicalize(&raw_spelling).expect("canonicalize raw spelling"),
        std::fs::canonicalize(&fixture.space).expect("canonicalize linked space"),
        "the raw spelling and linked Space must resolve to the same directory"
    );
    fixture
        .db
        .create_stage(&raw_spelling, "research", "Research", None)
        .expect("raw research stage");
    fixture
        .db
        .create_stage(&raw_spelling, "doing", "Doing", None)
        .expect("raw doing stage");
    // The tasks table stores whatever path the caller passed; simulate a legacy
    // or raw-spelled row by inserting directly through a second connection.
    {
        let conn = rusqlite::Connection::open(fixture.db.path()).expect("fixture connection");
        conn.execute(
            "INSERT INTO tasks (id, space_path, number, title, body, spec_path, stage_slug, sort_order, created_at, updated_at)
             VALUES ('tsk_raw_spelling', ?1, 99, 'Raw spelling card', NULL, NULL, 'research', 99, 1, 1)",
            [&raw_spelling],
        )
        .expect("raw-spelled task row");
    }

    let request = RemoteTaskDispatchRequest {
        task_id: "tsk_raw_spelling".to_string(),
        space_sync_key: "git:example.com/team/shared".to_string(),
        stage_slug: "doing".to_string(),
        prompt: "Work on the raw-spelled card.".to_string(),
    };
    let row = super::task_dispatch::dispatch_for_test(fixture.state.clone(), request)
        .await
        .expect("the raw-spelled task still dispatches into the mapped Space");
    assert_eq!(row.task_id, "tsk_raw_spelling");
    assert_eq!(row.stage_slug.as_deref(), Some("doing"));
    assert_eq!(
        fixture
            .db
            .get_task("tsk_raw_spelling")
            .expect("raw task")
            .expect("stored raw task")
            .stage_slug,
        "doing",
        "the dispatch moves the task through the stored raw Space key"
    );

    fixture
        .state
        .sessions
        .close_session(&row.session_id)
        .await
        .expect("close the first dispatched session");

    fixture
        .db
        .upsert_remote_task_session(&RemoteTaskSessionRow {
            task_id: "tsk_raw_spelling".to_string(),
            device_id: "device-b".to_string(),
            device_name: "PC B".to_string(),
            session_id: "arch_raw_stale".to_string(),
            stage_slug: Some("research".to_string()),
            status: "running".to_string(),
            updated_at: 1,
        })
        .expect("stale raw-path running row");
    let second = super::task_dispatch::dispatch_for_test(
        fixture.state.clone(),
        RemoteTaskDispatchRequest {
            task_id: "tsk_raw_spelling".to_string(),
            space_sync_key: "git:example.com/team/shared".to_string(),
            stage_slug: "research".to_string(),
            prompt: "Reconcile the stale raw-path row.".to_string(),
        },
    )
    .await
    .expect("the stale raw-path running row does not block another dispatch");
    assert_ne!(second.session_id, row.session_id);
    assert_eq!(
        fixture
            .db
            .list_remote_task_sessions_for_device_session("device-b", "arch_raw_stale")
            .expect("stale raw row")
            .first()
            .map(|candidate| candidate.status.as_str()),
        Some("stalled")
    );

    fixture
        .state
        .sessions
        .close_session(&second.session_id)
        .await
        .expect("close the second dispatched session");
}
