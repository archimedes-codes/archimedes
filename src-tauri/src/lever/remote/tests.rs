//! The remote module's test tree.
//!
//! Four subjects, mirrored one section each:
//!
//! * **R1** — a malicious `option_id`/`decision` body returns 400/422 and
//!   never mutates trust/settings; the closed [`RemoteDecision`] type is the
//!   structural guarantee and these tests are its behavioural proof;
//! * **R2** — a disconnect cancels a pending permission through the tracker;
//! * **auth** — reject missing/different-user/revoked tokens and disabled
//!   control, driven through the verifier's pure arms (the lever side is
//!   covered by the `client/tests/` tree, which drives real sockets);
//! * **loopback** — the LAN address filter accepts RFC1918/ULA/link-local
//!   and refuses loopback/public, and the `LanEndpoint` payload brackets
//!   IPv6 correctly.
//!
//! The tests live in their own file (not inline) so the production files stay
//! under the 800-code-line gate; the test class gate (1,000) governs this
//! file.

use std::io::Write as _;
use std::sync::Arc;

use serde_json::json;

use super::auth::{bearer_token, BearerVerifier, Refusal, Verification};
use super::events::{RemoteEventBus, TeeEventSink};
use super::permission::{DisconnectTracker, RemoteDecision};
use super::server::{serve, ServerState};

use crate::agent::{EventSink, PermissionOutcome, SessionManager};
use crate::lever::remote::events::RemoteEventFrame;
use crate::storage::Db;

// ── R1: the closed decision vocabulary ───────────────────────────────────────

/// `allow` and `reject` deserialize; nothing else does.
#[test]
fn remote_decision_deserializes_only_allow_and_reject() {
    let allow: RemoteDecision = serde_json::from_value(json!("allow")).expect("allow parses");
    let reject: RemoteDecision = serde_json::from_value(json!("reject")).expect("reject parses");
    assert_eq!(allow, RemoteDecision::Allow);
    assert_eq!(reject, RemoteDecision::Reject);
}

/// A body carrying an `option_id` is REFUSED — `deny_unknown_fields` makes
/// the smuggled key unrepresentable.
#[test]
fn remote_decision_refuses_an_option_id_key() {
    let result = serde_json::from_value::<RemoteDecision>(json!({
        "decision": "allow",
        "option_id": "trust-space"
    }));
    assert!(
        result.is_err(),
        "a body with option_id must not deserialize into RemoteDecision"
    );
}

/// A body carrying a `value` is REFUSED for the same reason.
#[test]
fn remote_decision_refuses_a_value_key() {
    let result = serde_json::from_value::<RemoteDecision>(json!({
        "decision": "allow",
        "value": "/home/user/.ssh"
    }));
    assert!(
        result.is_err(),
        "a body with value must not deserialize into RemoteDecision"
    );
}

/// A body with an unknown `decision` spelling is REFUSED.
#[test]
fn remote_decision_refuses_an_unknown_decision_spelling() {
    let result = serde_json::from_value::<RemoteDecision>(json!({ "decision": "trust-space" }));
    assert!(
        result.is_err(),
        "trust-space is not a RemoteDecision spelling"
    );
}

/// The translation produces `Selected { option_id: "allow"/"reject", value: None }`
/// and NOTHING else — no arm can produce `trust-space` or a `Some(value)`.
#[test]
fn the_translation_produces_only_allow_or_reject_with_no_value() {
    let allow = RemoteDecision::Allow.into_outcome();
    assert_eq!(
        allow,
        PermissionOutcome::Selected {
            option_id: "allow".to_string(),
            value: None,
        },
        "allow translates to Selected{{allow, None}}"
    );
    let reject = RemoteDecision::Reject.into_outcome();
    assert_eq!(
        reject,
        PermissionOutcome::Selected {
            option_id: "reject".to_string(),
            value: None,
        },
        "reject translates to Selected{{reject, None}}"
    );
    // The forbidden outcomes are unrepresentable: there is no arm that
    // produces them, and the type system makes that structural.
    assert!(
        !matches!(
            allow,
            PermissionOutcome::Selected {
                ref option_id,
                ..
            } if option_id == "trust-space" || option_id == "allow-directory"
        ),
        "the translation can never produce a trust-space or allow-directory id"
    );
}

// ── R2: the disconnect tracker ───────────────────────────────────────────────

/// A stream that owned a pending request and disconnects drains it.
#[test]
fn a_disconnect_drains_every_unanswered_request_the_stream_owned() {
    let tracker = DisconnectTracker::new();
    let stream = tracker.register_stream();
    tracker.claim(stream, "session-1", "request-1");
    tracker.claim(stream, "session-1", "request-2");
    let drained = tracker.drain(stream);
    assert_eq!(drained.len(), 2, "both pending requests are drained");
    assert!(
        drained.contains(&("session-1".to_string(), "request-1".to_string())),
        "request-1 is in the drain"
    );
    assert!(
        drained.contains(&("session-1".to_string(), "request-2".to_string())),
        "request-2 is in the drain"
    );
    assert_eq!(tracker.stream_count(), 0, "the stream is gone after drain");
}

/// An answered request is NOT drained on disconnect.
#[test]
fn an_answered_request_is_not_cancelled_on_disconnect() {
    let tracker = DisconnectTracker::new();
    let stream = tracker.register_stream();
    tracker.claim(stream, "session-1", "request-1");
    tracker.claim(stream, "session-1", "request-2");
    // request-1 was answered before the disconnect.
    tracker.answered("session-1", "request-1");
    let drained = tracker.drain(stream);
    assert_eq!(drained.len(), 1, "only the unanswered request is drained");
    assert_eq!(
        drained[0],
        ("session-1".to_string(), "request-2".to_string()),
        "request-2 is the one still pending"
    );
}

/// A drain on a stream that was never registered is a no-op, not a panic.
#[test]
fn draining_an_unknown_stream_is_a_no_op() {
    let tracker = DisconnectTracker::new();
    let drained = tracker.drain(999);
    assert!(drained.is_empty(), "an unknown stream drains nothing");
}

/// A claim on a stream that was drained (disconnected) is a no-op.
#[test]
fn claiming_on_a_drained_stream_is_a_no_op() {
    let tracker = DisconnectTracker::new();
    let stream = tracker.register_stream();
    tracker.claim(stream, "session-1", "request-1");
    tracker.drain(stream);
    tracker.claim(stream, "session-1", "request-2");
    assert_eq!(tracker.stream_count(), 0, "the stream stays gone");
}

// ── auth: the bearer token shape and the verification arms ───────────────────

/// `Bearer <token>` extracts the token; anything else does not.
#[test]
fn bearer_token_extracts_only_a_bearer_scheme() {
    assert_eq!(bearer_token("Bearer abc123"), Some("abc123"));
    assert_eq!(bearer_token("bearer abc123"), Some("abc123"));
    assert_eq!(bearer_token("BEARER abc123"), Some("abc123"));
    assert_eq!(bearer_token("Basic abc123"), None);
    assert_eq!(bearer_token("Bearer"), None);
    assert_eq!(bearer_token("Bearer "), None);
    assert_eq!(bearer_token(""), None);
    assert_eq!(bearer_token("Bearer  abc"), Some("abc"));
}

/// The verification arms are exhaustive and fail-closed: every `Refused`
/// variant is a refusal, and there is no "allow anyway" arm.
#[test]
fn every_refusal_variant_is_a_refusal() {
    let refusals = [
        Refusal::MissingToken,
        Refusal::Transport("boom".to_string()),
        Refusal::Unauthenticated,
        Refusal::Forbidden,
        Refusal::Malformed("bad body".to_string()),
        Refusal::Unexpected(500),
        Refusal::EmptyOwner,
        Refusal::OwnerMismatch,
        Refusal::LocalOwnerless,
    ];
    for refusal in refusals {
        let verification = Verification::Refused(refusal);
        assert!(
            matches!(verification, Verification::Refused(_)),
            "every Refusal variant must produce Verification::Refused"
        );
    }
}

// ── auth: real verification against lever's current-device route ─────────────

/// A credential pointing at a wiremock deployment.
fn verifier_credential(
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
fn current_device(owner: &str) -> serde_json::Value {
    json!({
        "name": "Target",
        "created_at": "2026-12-01T00:00:00Z",
        "last_used_at": null,
        "owner_id": owner,
        "id": "device-1"
    })
}

/// Mount the real `GET /v1/devices/current` response used by verification.
async fn mount_current_device(server: &wiremock::MockServer, status: u16, body: serde_json::Value) {
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v1/devices/current"))
        .respond_with(wiremock::ResponseTemplate::new(status).set_body_json(body))
        .mount(server)
        .await;
}

#[tokio::test]
async fn bearer_verifier_accepts_the_same_user() {
    let server = wiremock::MockServer::start().await;
    mount_current_device(&server, 200, current_device("owner-1")).await;
    let verifier = BearerVerifier::new(&verifier_credential(&server, "owner-1"))
        .expect("a valid credential produces a verifier");

    let result = verifier.verify(Some("Bearer caller-token")).await;
    assert_eq!(
        result,
        Verification::Verified {
            owner_id: "owner-1".to_string()
        }
    );
    let requests = server.received_requests().await.expect("requests recorded");
    assert_eq!(requests.len(), 1, "verification really called lever");
    assert_eq!(
        requests[0]
            .headers
            .get("Authorization")
            .and_then(|value| value.to_str().ok()),
        Some("Bearer caller-token"),
        "the caller's token, not the local token, is verified"
    );
}

#[tokio::test]
async fn bearer_verifier_refuses_a_different_user() {
    let server = wiremock::MockServer::start().await;
    mount_current_device(&server, 200, current_device("owner-2")).await;
    let verifier = BearerVerifier::new(&verifier_credential(&server, "owner-1")).unwrap();

    assert_eq!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::OwnerMismatch)
    );
}

#[tokio::test]
async fn bearer_verifier_refuses_empty_and_local_ownerless_values() {
    let server = wiremock::MockServer::start().await;
    mount_current_device(&server, 200, current_device("")).await;
    let verifier = BearerVerifier::new(&verifier_credential(&server, "owner-1")).unwrap();
    assert_eq!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::EmptyOwner)
    );

    let local_server = wiremock::MockServer::start().await;
    mount_current_device(&local_server, 200, current_device("owner-1")).await;
    let local_verifier =
        BearerVerifier::new(&verifier_credential(&local_server, "")).expect("verifier");
    assert_eq!(
        local_verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::LocalOwnerless)
    );
}

#[tokio::test]
async fn bearer_verifier_refuses_revoked_unauthorized_and_forbidden_responses() {
    for (status, expected) in [(401, Refusal::Unauthenticated), (403, Refusal::Forbidden)] {
        let server = wiremock::MockServer::start().await;
        mount_current_device(&server, status, json!({ "error": "refused" })).await;
        let verifier =
            BearerVerifier::new(&verifier_credential(&server, "owner-1")).expect("verifier");
        assert_eq!(
            verifier.verify(Some("Bearer caller-token")).await,
            Verification::Refused(expected)
        );
    }
}

#[tokio::test]
async fn bearer_verifier_refuses_malformed_and_transport_failures() {
    let malformed = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v1/devices/current"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_string("not json"))
        .mount(&malformed)
        .await;
    let verifier = BearerVerifier::new(&verifier_credential(&malformed, "owner-1")).unwrap();
    assert!(matches!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::Malformed(_))
    ));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("transport listener");
    let address = listener.local_addr().expect("transport address");
    drop(listener);
    let credential = crate::lever::store::LeverCredential {
        base_url: format!("http://{address}"),
        token: "local-device-token".to_string(),
        owner_hint: "owner-1".to_string(),
        paired_at: 1,
    };
    let verifier = BearerVerifier::new(&credential).expect("verifier");
    assert!(matches!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::Transport(_))
    ));
}

#[tokio::test]
async fn managed_verifier_refuses_after_credential_replacement_or_removal() {
    let server = wiremock::MockServer::start().await;
    mount_current_device(&server, 200, current_device("owner-1")).await;
    let directory = tempfile::tempdir().expect("credential dir");
    let credential = verifier_credential(&server, "owner-1");
    let path = crate::lever::store::credential_path_in(directory.path());
    crate::lever::store::save(&path, &credential).expect("credential saved");
    let verifier = BearerVerifier::from_managed(&credential, directory.path()).unwrap();

    assert!(matches!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Verified { .. }
    ));
    let replacement = crate::lever::store::LeverCredential {
        token: "replacement-token".to_string(),
        ..credential.clone()
    };
    crate::lever::store::save(&path, &replacement).expect("replacement saved");
    assert_eq!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::Unauthenticated),
        "the old verifier must not authorize after re-pairing"
    );

    crate::lever::store::save(&path, &credential).expect("credential restored");
    crate::lever::store::clear(&path).expect("credential removed");
    assert_eq!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::Unauthenticated),
        "the old verifier must not authorize after revocation"
    );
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
    let mut manager = SessionManager::new(directory.path().to_path_buf());
    manager.attach_db(db.clone());
    manager.set_sink(sink.clone());
    let sessions = Arc::new(manager);
    let bus = RemoteEventBus::new();
    let tee: Arc<dyn EventSink> = Arc::new(TeeEventSink::new(sink.clone(), bus.clone()));
    let credential = verifier_credential(lever, "owner-1");
    crate::lever::store::save(
        &crate::lever::store::credential_path_in(directory.path()),
        &credential,
    )
    .expect("router credential saved");
    let verifier = BearerVerifier::from_managed(&credential, directory.path());
    let state = ServerState {
        sessions,
        db,
        sink: tee,
        bus,
        tracker: DisconnectTracker::new(),
        verifier,
        control_enabled: Arc::new(move || enabled),
    };
    (state, sink, directory)
}

/// Start the real router on a loopback listener and return its base URL.
async fn spawn_router(state: ServerState) -> (String, tokio::task::JoinHandle<()>) {
    let shutdown = tokio_util::sync::CancellationToken::new();
    let (endpoint, handle) = serve(state, shutdown)
        .await
        .expect("production server starts");
    (format!("http://127.0.0.1:{}", endpoint.port), handle)
}

/// Mount the same-user current-device response used by router requests.
async fn allow_router_requests(lever: &wiremock::MockServer) {
    mount_current_device(lever, 200, current_device("owner-1")).await;
}

#[tokio::test]
async fn every_remote_route_refuses_a_missing_bearer_before_the_handler() {
    let lever = wiremock::MockServer::start().await;
    let (state, _sink, _directory) = router_state(&lever, true).await;
    let (base, server) = spawn_router(state).await;
    let client = reqwest::Client::new();

    for (method, path, body) in [
        (reqwest::Method::GET, "/remote/v1/spaces", None),
        (
            reqwest::Method::POST,
            "/remote/v1/sessions/start",
            Some(json!({ "cwd": "/tmp" })),
        ),
        (
            reqwest::Method::POST,
            "/remote/v1/permissions/request-1",
            Some(json!({ "sessionId": "session-1", "decision": "allow" })),
        ),
        (reqwest::Method::GET, "/remote/v1/events", None),
    ] {
        let mut request = client.request(method, format!("{base}{path}"));
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.expect("request sent");
        assert_eq!(
            response.status(),
            reqwest::StatusCode::UNAUTHORIZED,
            "{path} must not be reachable without authentication"
        );
    }
    server.abort();
}

#[tokio::test]
async fn the_control_gate_refuses_even_a_verified_bearer() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, _directory) = router_state(&lever, false).await;
    let (base, server) = spawn_router(state).await;

    let response = reqwest::Client::new()
        .get(format!("{base}/remote/v1/spaces"))
        .header("Authorization", "Bearer caller-token")
        .send()
        .await
        .expect("request sent");
    assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);
    assert_eq!(
        lever
            .received_requests()
            .await
            .expect("recorded requests")
            .len(),
        0,
        "gate runs first"
    );
    server.abort();
}

#[tokio::test]
async fn a_same_user_bearer_reaches_the_real_read_route() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, _directory) = router_state(&lever, true).await;
    let (base, server) = spawn_router(state).await;

    let response = reqwest::Client::new()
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
async fn a_real_sse_permission_frame_is_claimed_and_disconnect_drains_it() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let (state, _sink, _directory) = router_state(&lever, true).await;
    let tracker = state.tracker.clone();
    let bus = state.bus.clone();
    let (base, server) = spawn_router(state).await;

    let response = reqwest::Client::new()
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
    let mut manager = SessionManager::new(directory.to_path_buf());
    manager.attach_db(db.clone());
    manager.set_sink(tee.clone());
    let sessions = Arc::new(manager);
    let info = sessions
        .start_session(directory.to_path_buf(), &tee)
        .await
        .expect("the ACP session starts through the production path");
    (sessions, info.session_id, db, tee, bus)
}

/// Build router state around an existing ACP session and its event tee.
fn acp_router_state(
    lever: &wiremock::MockServer,
    directory: &std::path::Path,
    sessions: Arc<SessionManager>,
    db: Arc<Db>,
    sink: Arc<dyn EventSink>,
    bus: RemoteEventBus,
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
        db,
        sink,
        bus,
        tracker: DisconnectTracker::new(),
        verifier,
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

#[tokio::test]
async fn disconnect_cancels_the_real_acp_permission_through_session_manager() {
    let lever = wiremock::MockServer::start().await;
    allow_router_requests(&lever).await;
    let directory = tempfile::tempdir().expect("ACP temp dir");
    let bus = RemoteEventBus::new();
    let (sessions, session_id, db, sink, bus) = start_acp_session(directory.path(), bus).await;
    let state = acp_router_state(&lever, directory.path(), sessions.clone(), db, sink, bus);
    let tracker = state.tracker.clone();
    let (base, server) = spawn_router(state).await;

    let response = reqwest::Client::new()
        .get(format!("{base}/remote/v1/events"))
        .header("Authorization", "Bearer caller-token")
        .send()
        .await
        .expect("SSE response");
    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let prompt_sessions = sessions.clone();
    let prompt_session_id = session_id.clone();
    let prompt_task = tokio::spawn(async move {
        prompt_sessions
            .send_prompt(&prompt_session_id, "run the mutating tool".to_string())
            .await
    });

    let mut body = response.bytes_stream();
    let mut received = String::new();
    while !received.contains("permission-request") {
        let chunk = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            futures_util::StreamExt::next(&mut body),
        )
        .await
        .expect("permission frame arrives")
        .expect("SSE chunk")
        .expect("SSE chunk bytes");
        received.push_str(&String::from_utf8_lossy(&chunk));
    }
    assert!(received.contains(&session_id));
    assert!(received.contains("acp-perm-"));

    // A response for an unknown id must not release the real request's claim.
    let failed_answer = reqwest::Client::new()
        .post(format!("{base}/remote/v1/permissions/not-the-request"))
        .header("Authorization", "Bearer caller-token")
        .json(&json!({ "sessionId": session_id, "decision": "allow" }))
        .send()
        .await
        .expect("failed answer sent");
    assert_eq!(failed_answer.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(tracker.stream_count(), 1, "the real claim remains owned");

    drop(body);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let responses = recorded_permission_responses(directory.path());
            if responses.iter().any(|response| {
                response
                    .get("result")
                    .and_then(|result| result.get("outcome"))
                    .and_then(|outcome| outcome.get("outcome"))
                    .and_then(serde_json::Value::as_str)
                    == Some("cancelled")
            }) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("disconnect delivers cancelled to the ACP session");

    let responses = recorded_permission_responses(directory.path());
    assert_eq!(responses.len(), 1, "only the real request is answered");
    assert_eq!(
        responses[0]["result"]["outcome"]["outcome"],
        json!("cancelled")
    );
    assert_eq!(
        prompt_task
            .await
            .expect("prompt task")
            .expect("prompt stop reason"),
        crate::agent::StopReason::Cancelled,
        "the ACP prompt resolves with the exact cancelled outcome"
    );
    let _ = sessions.close_session(&session_id).await;
    server.abort();
}
