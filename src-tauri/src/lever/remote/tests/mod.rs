//! Shared fixtures for the remote module's router, ACP, and authentication
//! tests.
//!
//! The subject-specific permission and authentication tests live in `tests/`.
//! This parent module retains the verifier fixtures they share with the
//! production-router tests.

use std::io::Write as _;
use std::sync::Arc;

use serde_json::json;

use super::auth::BearerVerifier;
use super::events::{RemoteEventBus, TeeEventSink};
use super::permission::DisconnectTracker;
use super::server::{serve, ServerState};

use crate::agent::{EventSink, SessionManager};
use crate::lever::remote::events::RemoteEventFrame;
use crate::lever::remote::tls_identity::TlsIdentity;
use crate::storage::Db;

/// A credential pointing at a wiremock deployment.
pub(super) fn verifier_credential(
    server: &wiremock::MockServer,
    owner: &str,
) -> crate::lever::store::LeverCredential {
    crate::lever::store::LeverCredential {
        base_url: server.uri(),
        token: "local-device-token".to_string(),
        owner_hint: owner.to_string(),
        paired_at: 1,
    }
}

/// The four-key current-device body used by the real client.
pub(super) fn current_device(owner: &str) -> serde_json::Value {
    json!({
        "name": "Target",
        "created_at": "2026-12-01T00:00:00Z",
        "last_used_at": null,
        "owner_id": owner,
        "id": "device-1"
    })
}

/// Mount the real `GET /v1/devices/current` response used by verification.
pub(super) async fn mount_current_device(
    server: &wiremock::MockServer,
    status: u16,
    body: serde_json::Value,
) {
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v1/devices/current"))
        .respond_with(wiremock::ResponseTemplate::new(status).set_body_json(body))
        .mount(server)
        .await;
}

// ── production router: real authentication and gate middleware ───────────────

/// A recording sink used by the real session manager in router tests.
#[derive(Default)]
struct RouterSink {
    events: std::sync::Mutex<Vec<(String, serde_json::Value)>>,
}

impl EventSink for RouterSink {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        self.events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((event.to_string(), payload));
    }
}

/// Build the production-shaped state for a real router/listener test.
async fn router_state(
    lever: &wiremock::MockServer,
    enabled: bool,
) -> (ServerState, Arc<RouterSink>, tempfile::TempDir) {
    let directory = tempfile::tempdir().expect("router temp dir");
    let db = Arc::new(Db::open(&directory.path().join("archimedes.db")).expect("router db"));
    let sink = Arc::new(RouterSink::default());
    let bus = RemoteEventBus::new();
    let tee: Arc<dyn EventSink> = Arc::new(TeeEventSink::new(sink.clone(), bus.clone()));
    let batched = Arc::new(crate::storage::BatchingPersistence::new(db.clone()));
    let persister = Arc::new(crate::agent::TranscriptPersister::new(batched.clone()));
    let (sessions, workers) = crate::agent::SessionManagerBuilder::new(
        directory.path().to_path_buf(),
        db.clone(),
        tee.clone(),
        persister,
    )
    .with_batched(batched.clone())
    .build();
    let credential = verifier_credential(lever, "owner-1");
    crate::lever::store::save(
        &crate::lever::store::credential_path_in(directory.path()),
        &credential,
    )
    .expect("router credential saved");
    let verifier = BearerVerifier::from_managed(&credential, directory.path());
    let state = ServerState {
        sessions,
        workers,
        batched,
        task_dispatch: Arc::new(tokio::sync::Mutex::new(())),
        db,
        device: super::server::RemoteDeviceIdentity::default(),
        sink: tee,
        bus,
        tracker: DisconnectTracker::new(),
        verifier,
        tls_identity: Some(std::sync::Arc::new(
            TlsIdentity::generate().expect("router test TLS identity"),
        )),
        control_enabled: Arc::new(move || enabled),
    };
    (state, sink, directory)
}

/// Start the real router on a loopback listener and return its base URL,
/// pinned HTTPS client, and server task.
async fn spawn_router(
    state: ServerState,
) -> (String, reqwest::Client, tokio::task::JoinHandle<()>) {
    let pin = state
        .tls_identity
        .as_ref()
        .expect("router TLS identity")
        .pin();
    let shutdown = tokio_util::sync::CancellationToken::new();
    let (endpoint, handle) = serve(state, shutdown)
        .await
        .expect("production server starts");
    let base = format!("https://127.0.0.1:{}", endpoint.port);
    let client = crate::lever::remote::pinned_client::build_pinned_client(
        pin,
        std::time::Duration::from_secs(2),
        None,
    )
    .expect("router pinned client");
    (base, client, handle)
}

/// Mount the same-user current-device response used by router requests.
async fn allow_router_requests(lever: &wiremock::MockServer) {
    mount_current_device(lever, 200, current_device("owner-1")).await;
}

#[tokio::test]
async fn every_remote_route_refuses_a_missing_bearer_before_the_handler() {
    let lever = wiremock::MockServer::start().await;
    let (state, _sink, _directory) = router_state(&lever, true).await;
    let (base, client, server) = spawn_router(state).await;

    for (method, path, body) in remote_route_cases() {
        let response = send_route_case(&client, &base, method, path, body).await;
        assert_eq!(
            response.status(),
            reqwest::StatusCode::UNAUTHORIZED,
            "{path} must not be reachable without authentication"
        );
    }
    server.abort();
}

#[tokio::test]
async fn the_control_gate_refuses_even_a_verified_bearer_on_every_route() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, _directory) = router_state(&lever, false).await;
    let (base, client, server) = spawn_router(state).await;

    for (method, path, body) in remote_route_cases() {
        let mut request = client.request(method, format!("{base}{path}"));
        request = request.header("Authorization", "Bearer caller-token");
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.expect("request sent");
        assert_eq!(
            response.status(),
            reqwest::StatusCode::FORBIDDEN,
            "{path} must be refused while the control gate is off"
        );
    }
    assert_eq!(
        lever
            .received_requests()
            .await
            .expect("recorded requests")
            .len(),
        0,
        "the gate runs before bearer verification on every route"
    );
    server.abort();
}

#[tokio::test]
async fn dispatch_route_reports_an_unmapped_space_without_starting_a_session() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, _directory) = router_state(&lever, true).await;
    let (base, client, server) = spawn_router(state).await;

    let response = client
        .post(format!("{base}/remote/v1/tasks/dispatch"))
        .header("Authorization", "Bearer caller-token")
        .json(&json!({
            "taskId": "tsk_missing",
            "spaceSyncKey": "git:example.com/team/missing",
            "stageSlug": "research",
            "prompt": "work"
        }))
        .send()
        .await
        .expect("dispatch request sent");
    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    let body: serde_json::Value = response.json().await.expect("error JSON");
    assert_eq!(body["kind"], "remote_space_unmapped");
    assert!(body["message"]
        .as_str()
        .is_some_and(|m| m.contains("not linked")));
    server.abort();
}

#[tokio::test]
async fn a_same_user_bearer_reaches_the_real_read_route() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, _directory) = router_state(&lever, true).await;
    let (base, client, server) = spawn_router(state).await;

    let response = client
        .get(format!("{base}/remote/v1/spaces"))
        .header("Authorization", "Bearer caller-token")
        .send()
        .await
        .expect("request sent");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response
            .json::<serde_json::Value>()
            .await
            .expect("json body"),
        json!([])
    );
    server.abort();
}

#[tokio::test]
async fn archive_route_archives_and_unarchives_a_target_session() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, _directory) = router_state(&lever, true).await;
    let db = state.db.clone();
    db.record_session(&crate::types::SessionInfo {
        session_id: "arch-session".to_string(),
        cwd: std::path::PathBuf::from("/tmp"),
        capabilities: json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("session fixture");
    let (base, client, server) = spawn_router(state).await;

    let res: serde_json::Value = client
        .post(format!("{base}/remote/v1/sessions/archive"))
        .header("Authorization", "Bearer caller-token")
        .json(&json!({ "sessionId": "arch-session", "archived": true }))
        .send()
        .await
        .expect("archive request sent")
        .error_for_status()
        .expect("archive succeeds")
        .json()
        .await
        .expect("archive json");
    assert_eq!(res, json!({ "archived": true }));
    assert!(
        db.session("arch-session")
            .expect("db read")
            .expect("row exists")
            .archived,
        "session is archived on the target DB"
    );

    let res: serde_json::Value = client
        .post(format!("{base}/remote/v1/sessions/archive"))
        .header("Authorization", "Bearer caller-token")
        .json(&json!({ "sessionId": "arch-session", "archived": false }))
        .send()
        .await
        .expect("unarchive request sent")
        .error_for_status()
        .expect("unarchive succeeds")
        .json()
        .await
        .expect("unarchive json");
    assert_eq!(res, json!({ "archived": true }));
    assert!(
        !db.session("arch-session")
            .expect("db read")
            .expect("row exists")
            .archived,
        "session is unarchived on the target DB"
    );
    server.abort();
}

#[tokio::test]
async fn history_route_honours_limit_and_before_id_paging() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, _directory) = router_state(&lever, true).await;
    let db = state.db.clone();
    db.record_session(&crate::types::SessionInfo {
        session_id: "paged-session".to_string(),
        cwd: std::path::PathBuf::from("/tmp"),
        capabilities: json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("session fixture");
    db.record_messages_batch(&[
        ("paged-session", "agent-text", Some("m0"), "{}"),
        ("paged-session", "agent-text", Some("m1"), "{}"),
        ("paged-session", "agent-text", Some("m2"), "{}"),
        ("paged-session", "agent-text", Some("m3"), "{}"),
        ("paged-session", "agent-text", Some("m4"), "{}"),
    ])
    .expect("message fixtures");
    let (base, client, server) = spawn_router(state).await;

    let first: crate::commands::history::HistoryPage = client
        .get(format!(
            "{base}/remote/v1/sessions/paged-session/history?limit=2"
        ))
        .header("Authorization", "Bearer caller-token")
        .send()
        .await
        .expect("first history page")
        .error_for_status()
        .expect("first page succeeds")
        .json()
        .await
        .expect("first page JSON");
    assert_eq!(first.rows.len(), 2, "the route applies `limit=2`");
    assert!(first.has_more, "older rows remain after the first page");
    let cursor = first.rows[0].id;

    let second: crate::commands::history::HistoryPage = client
        .get(format!(
            "{base}/remote/v1/sessions/paged-session/history?limit=2&before_id={cursor}"
        ))
        .header("Authorization", "Bearer caller-token")
        .send()
        .await
        .expect("second history page")
        .error_for_status()
        .expect("second page succeeds")
        .json()
        .await
        .expect("second page JSON");
    assert_eq!(
        second.rows.len(),
        2,
        "the older page also honours the limit"
    );
    assert!(
        second.rows.iter().all(|row| row.id < cursor),
        "`before_id` selects strictly older rows"
    );
    assert!(
        first.rows.iter().all(|first_row| second
            .rows
            .iter()
            .all(|second_row| second_row.id != first_row.id)),
        "the two pages do not overlap"
    );
    assert!(
        second.todos.is_none(),
        "a cursor page omits first-page todos"
    );
    server.abort();
}

#[tokio::test]
async fn a_real_sse_permission_frame_is_claimed_and_disconnect_drains_it() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, _directory) = router_state(&lever, true).await;
    let tracker = state.tracker.clone();
    let bus = state.bus.clone();
    let (base, client, server) = spawn_router(state).await;

    let response = client
        .get(format!("{base}/remote/v1/events"))
        .header("Authorization", "Bearer caller-token")
        .send()
        .await
        .expect("SSE response");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(tracker.stream_count(), 1, "one live stream ordinal");

    bus.publish(RemoteEventFrame::new(
        "permission-request",
        json!({ "sessionId": "session-1", "requestId": "request-1" }),
    ));

    let mut body = response.bytes_stream();
    let mut received = String::new();
    while !received.contains("request-1") {
        let chunk = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            futures_util::StreamExt::next(&mut body),
        )
        .await
        .expect("SSE frame arrives")
        .expect("SSE chunk")
        .expect("SSE chunk bytes");
        received.push_str(&String::from_utf8_lossy(&chunk));
    }
    assert!(received.contains("permission-request"));
    assert_eq!(tracker.stream_count(), 1, "the claim belongs to the stream");

    drop(body);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while tracker.stream_count() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("disconnect drains the stream guard");
    assert_eq!(tracker.stream_count(), 0, "the stream guard is gone");
    server.abort();
}

// ── R2 end-to-end: a real ACP session and the production SSE stream ─────────

/// Write one JSON-RPC response to the ACP fixture's stdout.
fn fixture_respond(stdout: &mut std::io::Stdout, id: serde_json::Value, result: serde_json::Value) {
    let response = serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    });
    writeln!(stdout, "{response}").expect("fixture response");
    stdout.flush().expect("fixture flush");
}

/// The test binary re-enters itself as a tiny ACP harness for the R2 test.
/// The environment flag is set only by the child process spawned by
/// `ExternalHarnessConfig`; the parent test never takes this branch.
fn remote_acp_fixture_main() {
    use std::io::{BufRead, Write};

    let log_path = std::env::var("REMOTE_ACP_LOG").expect("fixture log path");
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut input = stdin.lock();
    let mut line = String::new();

    loop {
        line.clear();
        if input.read_line(&mut line).expect("fixture stdin") == 0 {
            return;
        }
        let request: serde_json::Value =
            serde_json::from_str(line.trim()).expect("fixture JSON-RPC request");
        let method = request["method"].as_str().unwrap_or_default();
        let id = request["id"].clone();

        match method {
            "initialize" => fixture_respond(
                &mut stdout,
                id,
                serde_json::json!({
                    "protocolVersion": 1,
                    "agentCapabilities": {},
                }),
            ),
            "session/new" => fixture_respond(
                &mut stdout,
                id,
                serde_json::json!({
                    "sessionId": "external-session",
                    "configOptions": [
                        {
                            "id": "model",
                            "name": "Model",
                            "category": "model",
                            "type": "select",
                            "currentValue": "fixture-model",
                            "options": [{"value": "fixture-model", "name": "Fixture"}]
                        },
                        {
                            "id": "thought_level",
                            "name": "Thinking",
                            "category": "thought_level",
                            "type": "select",
                            "currentValue": "",
                            "options": []
                        }
                    ]
                }),
            ),
            "session/set_config_option" => {
                fixture_respond(&mut stdout, id, serde_json::json!({ "configOptions": [] }))
            }
            "session/prompt" => {
                let permission = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 9001,
                    "method": "session/request_permission",
                    "params": {
                        "sessionId": "external-session",
                        "toolCall": {"title": "Allow remote write?"},
                        "options": [
                            {"optionId": "allow", "name": "Allow", "kind": "allow"},
                            {"optionId": "reject", "name": "Block", "kind": "reject"}
                        ]
                    }
                });
                writeln!(stdout, "{permission}").expect("fixture permission request");
                stdout.flush().expect("fixture flush");

                line.clear();
                if input.read_line(&mut line).expect("fixture answer") == 0 {
                    return;
                }
                let answer: serde_json::Value =
                    serde_json::from_str(line.trim()).expect("fixture permission answer");
                let outcome = answer["result"]["outcome"]["outcome"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                fixture_respond(
                    &mut stdout,
                    id,
                    serde_json::json!({ "stopReason": outcome }),
                );
                let mut log = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&log_path)
                    .expect("fixture log");
                writeln!(log, "{answer}").expect("fixture answer recorded");
            }
            "session/close" => return,
            other => panic!("unexpected ACP method in fixture: {other}"),
        }
    }
}

/// Start a real ACP session through the production `SessionManager` path.
async fn start_acp_session(
    directory: &std::path::Path,
    bus: RemoteEventBus,
) -> (
    Arc<SessionManager>,
    String,
    Arc<Db>,
    Arc<dyn EventSink>,
    RemoteEventBus,
    Arc<crate::agent::worker::manager::WorkerManager>,
    Arc<crate::storage::BatchingPersistence>,
) {
    let log = directory.join("permission-responses.jsonl");
    let mut settings = crate::config::load_settings(directory);
    settings.default_model = Some("fixture/fixture-model".to_string());
    settings.external_harnesses = vec![crate::config::ExternalHarnessConfig {
        id: "fixture".to_string(),
        name: "Fixture".to_string(),
        command: std::env::current_exe()
            .expect("test binary path")
            .display()
            .to_string(),
        args: vec![
            "--exact".to_string(),
            "lever::remote::tests::remote_acp_fixture_child".to_string(),
            "--nocapture".to_string(),
        ],
        env: std::collections::HashMap::from([
            ("REMOTE_ACP_FIXTURE".to_string(), "1".to_string()),
            ("REMOTE_ACP_LOG".to_string(), log.display().to_string()),
        ]),
        enabled: true,
        auto_approve: false,
        models: vec!["fixture-model".to_string()],
    }];
    crate::config::write_settings(directory, &settings).expect("fixture settings written");

    let db = Arc::new(Db::open(&directory.join("archimedes.db")).expect("ACP db"));
    let recorder = Arc::new(RouterSink::default());
    let tee: Arc<dyn EventSink> = Arc::new(TeeEventSink::new(recorder, bus.clone()));
    let batched = Arc::new(crate::storage::BatchingPersistence::new(db.clone()));
    let persister = Arc::new(crate::agent::TranscriptPersister::new(batched.clone()));
    let (sessions, workers) = crate::agent::SessionManagerBuilder::new(
        directory.to_path_buf(),
        db.clone(),
        tee.clone(),
        persister,
    )
    .with_batched(batched.clone())
    .build();
    let info = sessions
        .start_session(directory.to_path_buf(), &tee)
        .await
        .expect("the ACP session starts through the production path");
    (sessions, info.session_id, db, tee, bus, workers, batched)
}

/// Build router state around an existing ACP session and its event tee.
#[allow(clippy::too_many_arguments)]
// The fixture carries the complete SessionManager/WorkerManager/Db/sink bundle;
// grouping it would hide which production handles the router test is exercising.
fn acp_router_state(
    lever: &wiremock::MockServer,
    directory: &std::path::Path,
    sessions: Arc<SessionManager>,
    db: Arc<Db>,
    sink: Arc<dyn EventSink>,
    bus: RemoteEventBus,
    workers: Arc<crate::agent::worker::manager::WorkerManager>,
    batched: Arc<crate::storage::BatchingPersistence>,
) -> ServerState {
    let credential = verifier_credential(lever, "owner-1");
    crate::lever::store::save(
        &crate::lever::store::credential_path_in(directory),
        &credential,
    )
    .expect("router credential saved");
    let verifier = BearerVerifier::from_managed(&credential, directory);
    ServerState {
        sessions,
        workers,
        batched,
        task_dispatch: Arc::new(tokio::sync::Mutex::new(())),
        db,
        device: super::server::RemoteDeviceIdentity::default(),
        sink,
        bus,
        tracker: DisconnectTracker::new(),
        verifier,
        tls_identity: Some(std::sync::Arc::new(
            TlsIdentity::generate().expect("ACP test TLS identity"),
        )),
        control_enabled: Arc::new(|| true),
    }
}

/// The ACP child re-enters this exact test with `REMOTE_ACP_FIXTURE=1`.
/// In the parent test process it is an immediate no-op.
#[test]
fn remote_acp_fixture_child() {
    if std::env::var_os("REMOTE_ACP_FIXTURE").is_some() {
        remote_acp_fixture_main();
    }
}

/// Read the permission responses recorded by the temporary ACP harness.
fn recorded_permission_responses(directory: &std::path::Path) -> Vec<serde_json::Value> {
    let path = directory.join("permission-responses.jsonl");
    let Ok(contents) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    contents
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("recorded JSON-RPC response"))
        .collect()
}

use self::router::{remote_route_cases, send_route_case};

#[cfg(test)]
#[path = "auth.rs"]
mod auth_tests;
#[cfg(test)]
#[path = "permission.rs"]
mod permission_tests;
#[cfg(test)]
#[path = "router.rs"]
mod router;

#[cfg(test)]
#[path = "acp.rs"]
mod acp_tests;
#[cfg(test)]
#[path = "execution_facade.rs"]
mod execution_facade_tests;
#[cfg(test)]
#[path = "execution.rs"]
mod execution_tests;
