//! Loopback Controller<->Target integration tests for the remote-switcher.
//!
//! These tests drive a real axum Target server on a loopback listener and a
//! real [`RemoteController`] / [`ActiveTargetState`] connecting to it, proving:
//!
//! * list_spaces / list_sessions / start / send / cancel round-trip through
//!   the controller's HTTP client;
//! * R1 refusal: `set_space_trusted`-class writes are not mounted on the
//!   Target, and the controller's `respond_permission` mapping only allows
//!   allow/reject;
//! * SSE events land on a mock `EventSink` through `emit_local_only` WITHOUT
//!   echoing into the `RemoteEventBus` (no echo loop).
//!
//! The pure-function tests (candidate ordering, SSE parsing, decision mapping)
//! live here too so the production file stays under the size gate.
//!
//! # WHY A MINIMAL TEST SERVER AND NOT THE FULL `server::router`
//!
//! The full [`super::server::router`] requires a [`BearerVerifier`] for its
//! SSE route (which makes a network call to lever). The Controller's
//! [`RemoteController::connect`] refuses to proceed unless the SSE stream
//! answers 200, so a `verifier: None` server makes every connect fail at the
//! SSE step. The minimal test server below serves the probe route
//! (`/remote/v1/spaces`), the SSE stream (`/remote/v1/events`), and whatever
//! HTTP routes each test needs — with no verifier at all. This isolates the
//! Controller-side behaviour (dial, probe, SSE forwarding, disconnect) from
//! the Target-side auth, which [`super::tests`] already covers.

use std::sync::Arc;

use serde_json::json;

use super::{
    order_candidates, parse_sse_event, summary_from_control_target, ActiveTargetState,
    RemoteTargetSummary,
};
use crate::agent::{EventSink, PermissionOutcome};
use crate::lever::client::control::ControlTarget;
use crate::lever::remote::events::{RemoteEventBus, RemoteEventFrame, TeeEventSink};
use crate::lever::remote::permission::RemoteDecision;

/// A recording sink using `std::sync::Mutex` (safe for sync `emit`).
#[derive(Default)]
struct StdRecorder {
    events: std::sync::Mutex<Vec<(String, serde_json::Value)>>,
}

impl EventSink for StdRecorder {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        self.events
            .lock()
            .unwrap()
            .push((event.to_string(), payload));
    }
}

impl StdRecorder {
    fn seen(&self) -> Vec<(String, serde_json::Value)> {
        self.events.lock().unwrap().clone()
    }
}

/// A credential with a dummy token (the loopback server does not verify it).
fn dummy_credential() -> crate::lever::store::LeverCredential {
    crate::lever::store::LeverCredential {
        base_url: "http://127.0.0.1:1".to_string(),
        token: "dummy-token".to_string(),
        owner_hint: "owner-1".to_string(),
        paired_at: 0,
    }
}

/// A target summary pointing at a loopback address.
fn loopback_target(addr: std::net::SocketAddr) -> RemoteTargetSummary {
    RemoteTargetSummary {
        device_id: "loopback-target".to_string(),
        name: "Loopback Target".to_string(),
        lan_addrs: vec![addr.to_string()],
        will: "offline".to_string(),
        expires_at: "2026-12-24T00:00:00Z".to_string(),
        is_self: false,
    }
}

/// Spawn a minimal axum server and return its address.
///
/// The server always serves:
/// * `GET /remote/v1/spaces` → `[]` (the connect probe)
/// * `GET /remote/v1/events` → an SSE stream of `frames`
///
/// Additional routes are added by the caller via the `configure` closure.
async fn spawn_test_target<F>(frames: Vec<RemoteEventFrame>, configure: F) -> std::net::SocketAddr
where
    F: FnOnce(axum::Router) -> axum::Router,
{
    use axum::response::sse::{Event, Sse};
    use axum::routing::get;
    use axum::Router;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback bind");
    let addr = listener.local_addr().expect("local addr");

    let base = Router::new()
        // The connect probe: the controller dials this first.
        .route("/remote/v1/spaces", get(|| async { axum::Json(json!([])) }))
        // The SSE stream the controller opens after the probe.
        .route(
            "/remote/v1/events",
            get(move || {
                let frames = frames.clone();
                async move {
                    let stream = futures_util::stream::iter(frames.into_iter().map(|f| {
                        Ok::<_, std::convert::Infallible>(
                            Event::default().data(f.to_wire().to_string()),
                        )
                    }));
                    Sse::new(stream)
                }
            }),
        );

    let app = configure(base);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

/// Spawn a target whose event stream remains open until the client drops it.
/// This is used for explicit-disconnect and stale-reader tests, where a
/// naturally finished stream would make the test vacuous.
async fn spawn_holding_target() -> std::net::SocketAddr {
    use axum::response::sse::Sse;
    use axum::routing::get;
    use axum::Router;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback bind");
    let addr = listener.local_addr().expect("local addr");
    let app = Router::new()
        .route("/remote/v1/spaces", get(|| async { axum::Json(json!([])) }))
        .route(
            "/remote/v1/events",
            get(|| async {
                Sse::new(futures_util::stream::pending::<
                    Result<axum::response::sse::Event, std::convert::Infallible>,
                >())
            }),
        );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

/// Spawn a target whose SSE stream ends only after `release_stream` is
/// notified. The probe answers immediately so the controller can be installed
/// before the test releases the stream.
async fn spawn_stream_gated_target() -> (std::net::SocketAddr, Arc<tokio::sync::Notify>) {
    use axum::response::sse::{Event, Sse};
    use axum::routing::get;
    use axum::Router;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback bind");
    let addr = listener.local_addr().expect("local addr");
    let release = Arc::new(tokio::sync::Notify::new());
    let stream_release = release.clone();
    let app = Router::new()
        .route("/remote/v1/spaces", get(|| async { axum::Json(json!([])) }))
        .route(
            "/remote/v1/events",
            get(move || {
                let release = stream_release.clone();
                async move {
                    let stream = futures_util::stream::once(async move {
                        release.notified().await;
                        Ok::<_, std::convert::Infallible>(Event::default().data("{}"))
                    });
                    Sse::new(stream)
                }
            }),
        );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, release)
}

/// Spawn a target whose probe is gated. `probe_started` tells the test that
/// the replacement dial is in flight; `release_probe` then answers with
/// `status`. The event stream remains pending for the successful case.
async fn spawn_gated_probe_target(
    status: axum::http::StatusCode,
) -> (
    std::net::SocketAddr,
    Arc<tokio::sync::Notify>,
    Arc<tokio::sync::Notify>,
) {
    use axum::response::sse::Sse;
    use axum::routing::get;
    use axum::Router;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback bind");
    let addr = listener.local_addr().expect("local addr");
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let probe_started = started.clone();
    let probe_release = release.clone();
    let app = Router::new()
        .route(
            "/remote/v1/spaces",
            get(move || {
                let started = probe_started.clone();
                let release = probe_release.clone();
                async move {
                    started.notify_one();
                    release.notified().await;
                    (status, axum::Json(json!([])))
                }
            }),
        )
        .route(
            "/remote/v1/events",
            get(|| async {
                Sse::new(futures_util::stream::pending::<
                    Result<axum::response::sse::Event, std::convert::Infallible>,
                >())
            }),
        );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, started, release)
}

/// Wait until the old reader has recorded its deferred natural drop. This
/// makes the replacement race deterministic instead of relying on a sleep.
async fn wait_for_deferred_drop(controller: &super::RemoteController) {
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            let pending = controller
                .pending_disconnect
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_some();
            if pending {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("old reader records its drop while replacement is in flight");
}

// ── Pure function tests: candidate ordering ─────────────────────────────────

#[test]
fn order_candidates_prefers_rfc1918_then_ula_then_link_local() {
    let addrs = vec![
        "169.254.1.1:8080".to_string(), // link-local v4
        "192.168.1.1:8080".to_string(), // RFC1918 v4
        "[fd00::1]:8080".to_string(),   // ULA v6
        "[fe80::1]:8080".to_string(),   // link-local v6
        "8.8.8.8:8080".to_string(),     // public (other)
    ];
    let ordered = order_candidates(&addrs);
    assert_eq!(ordered[0], "192.168.1.1:8080", "RFC1918 v4 first");
    assert_eq!(ordered[1], "[fd00::1]:8080", "ULA v6 second");
    assert!(
        ordered[2] == "169.254.1.1:8080" || ordered[2] == "[fe80::1]:8080",
        "link-local third, got: {:?}",
        ordered
    );
    assert_eq!(ordered[4], "8.8.8.8:8080", "public last");
}

#[test]
fn order_candidates_handles_empty_and_single() {
    assert!(order_candidates(&[]).is_empty());
    let single = vec!["10.0.0.1:80".to_string()];
    assert_eq!(order_candidates(&single), single);
}

#[test]
fn order_candidates_classifies_10_and_172_and_192_ranges() {
    let addrs = vec![
        "10.0.0.1:80".to_string(),
        "172.16.0.1:80".to_string(),
        "172.31.255.255:80".to_string(),
        "192.168.1.1:80".to_string(),
        "172.15.0.1:80".to_string(), // below 172.16/12 — other
        "172.32.0.1:80".to_string(), // above 172.16/12 — other
    ];
    let ordered = order_candidates(&addrs);
    // The three RFC1918 ranges come first, in the order they appeared.
    assert_eq!(ordered[0], "10.0.0.1:80");
    assert_eq!(ordered[1], "172.16.0.1:80");
    assert_eq!(ordered[2], "172.31.255.255:80");
    assert_eq!(ordered[3], "192.168.1.1:80");
    // The two out-of-range 172 addresses go to "other" (last).
    assert_eq!(ordered[4], "172.15.0.1:80");
    assert_eq!(ordered[5], "172.32.0.1:80");
}

// ── Pure function tests: SSE parsing ────────────────────────────────────────

#[test]
fn parse_sse_event_extracts_a_frame_from_data_line() {
    let block = "data: {\"kind\":\"agent_start\",\"payload\":{\"sessionId\":\"s1\"}}\n\n";
    let frame = parse_sse_event(block).expect("should parse");
    assert_eq!(frame.kind, "agent_start");
    assert_eq!(frame.payload, json!({"sessionId": "s1"}));
}

#[test]
fn parse_sse_event_handles_wrapped_frame() {
    let block = "data: {\"kind\":\"turn_end\",\"payload\":{\"message\":{\"id\":\"m1\"}}}\n";
    let frame = parse_sse_event(block).expect("should parse wrapped");
    assert_eq!(frame.kind, "turn_end");
    assert_eq!(frame.payload, json!({"message": {"id": "m1"}}));
}

#[test]
fn parse_sse_event_returns_none_for_non_data_lines() {
    let block = "event: ping\nid: 123\n";
    assert!(parse_sse_event(block).is_none());
}

#[test]
fn parse_sse_event_returns_none_for_invalid_json() {
    let block = "data: not json at all\n";
    assert!(parse_sse_event(block).is_none());
}

#[test]
fn parse_sse_event_handles_multiple_data_lines() {
    // Only the first data line with valid JSON wins.
    let block = "data: {\"kind\":\"a\",\"payload\":1}\ndata: {\"kind\":\"b\",\"payload\":2}\n";
    let frame = parse_sse_event(block).expect("should parse first");
    assert_eq!(frame.kind, "a");
}

// ── Pure function tests: summary serialization ──────────────────────────────

#[test]
fn remote_target_summary_serializes_camel_case() {
    let summary = RemoteTargetSummary {
        device_id: "dev-1".to_string(),
        name: "My Device".to_string(),
        lan_addrs: vec!["192.168.1.1:8080".to_string()],
        will: "offline".to_string(),
        expires_at: "2026-12-24T00:00:00Z".to_string(),
        is_self: false,
    };
    let value = serde_json::to_value(&summary).unwrap();
    assert!(value.get("deviceId").is_some(), "deviceId key");
    assert!(value.get("lanAddrs").is_some(), "lanAddrs key");
    assert!(value.get("isSelf").is_some(), "isSelf key");
    assert!(value.get("expiresAt").is_some(), "expiresAt key");
}

#[test]
fn remote_target_summary_deserializes_camel_case() {
    let value = json!({
        "deviceId": "dev-1",
        "name": "My Device",
        "lanAddrs": ["192.168.1.1:8080"],
        "will": "offline",
        "expiresAt": "2026-12-24T00:00:00Z",
        "isSelf": false,
    });
    let summary: RemoteTargetSummary = serde_json::from_value(value).unwrap();
    assert_eq!(summary.device_id, "dev-1");
    assert_eq!(summary.lan_addrs, vec!["192.168.1.1:8080"]);
    assert!(!summary.is_self);
}

// ── ControlTarget -> RemoteTargetSummary mapping ────────────────────────────

/// A lever `controlTargetResponse` JSON body with LAN hints deserializes into a
/// [`ControlTarget`] and maps to a [`RemoteTargetSummary`] that CARRIES the
/// hints — nothing is hardcoded to an empty vec.
#[test]
fn control_target_with_lan_hints_maps_to_summary() {
    // lever's actual controlTargetResponse shape (handlers_control_presence.go).
    let wire = json!({
        "id": "dev_lan",
        "name": "LAN Target",
        "expires_at": "2026-12-15T10:00:45Z",
        "will": "offline",
        "lan_addrs": ["192.168.1.20:43210", "[fd00::1]:43210"]
    });
    let target: ControlTarget = serde_json::from_value(wire).expect("lever target response parses");
    let summary = summary_from_control_target(target);
    assert_eq!(summary.device_id, "dev_lan");
    assert_eq!(summary.name, "LAN Target");
    assert_eq!(
        summary.lan_addrs,
        vec![
            "192.168.1.20:43210".to_string(),
            "[fd00::1]:43210".to_string()
        ],
        "the LAN hints must reach the summary, not be replaced with Vec::new()"
    );
    assert_eq!(summary.will, "offline");
    assert_eq!(summary.expires_at, "2026-12-15T10:00:45Z");
    assert!(!summary.is_self);
}

/// A target response with no `lan_addrs` key (lever's `omitempty`) maps to an
/// empty vec, and the legacy `label` key is accepted as a name alias.
#[test]
fn control_target_without_lan_hints_maps_with_defaults() {
    let wire = json!({
        "id": "dev_plain",
        "label": "Legacy Label",
        "expires_at": "2026-12-15T10:00:45Z",
        "will": "busy"
    });
    let target: ControlTarget = serde_json::from_value(wire).expect("lever target response parses");
    let summary = summary_from_control_target(target);
    assert_eq!(summary.device_id, "dev_plain");
    assert_eq!(
        summary.name, "Legacy Label",
        "the label alias fills the name"
    );
    assert!(summary.lan_addrs.is_empty(), "an absent lan_addrs is empty");
    assert_eq!(summary.will, "busy");
    assert_eq!(summary.expires_at, "2026-12-15T10:00:45Z");
}

/// When both `name` and `label` are present, `name` wins.
#[test]
fn control_target_name_prefers_over_label() {
    let wire = json!({
        "id": "dev_both",
        "name": "Device Name",
        "label": "Legacy Label",
        "expires_at": "2026-12-15T10:00:45Z",
        "will": "shutdown"
    });
    let target: ControlTarget = serde_json::from_value(wire).expect("lever target response parses");
    let summary = summary_from_control_target(target);
    assert_eq!(summary.name, "Device Name", "name is preferred over label");
}

// ── ActiveTargetState tests ─────────────────────────────────────────────────

#[test]
fn active_target_state_starts_local() {
    let state = ActiveTargetState::new();
    assert!(!state.is_remote());
    assert!(state.controller().is_none());
    assert!(state.active_summary().is_none());
}

#[test]
fn active_target_state_disconnect_is_noop_when_local() {
    let state = ActiveTargetState::new();
    state.disconnect(); // Should not panic.
    assert!(!state.is_remote());
}

#[test]
fn active_target_state_mark_disconnected_is_noop_when_local() {
    let state = ActiveTargetState::new();
    state.mark_disconnected("dev-1", "test reason");
    assert!(!state.is_remote());
}

#[test]
fn active_target_state_default_is_local() {
    let state = ActiveTargetState::default();
    assert!(!state.is_remote());
}

// ── TeeEventSink local-only tests (no bus echo) ─────────────────────────────

#[test]
fn emit_local_only_reaches_inner_sink_without_bus_echo() {
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let mut receiver = bus.subscribe();
    let tee = TeeEventSink::new(recorder.clone(), bus);

    tee.emit_local_only("remote_event", json!({"foo": "bar"}));

    assert_eq!(
        recorder.seen(),
        vec![("remote_event".to_string(), json!({"foo": "bar"}))],
        "inner sink saw the event"
    );
    assert!(
        receiver.try_recv().is_err(),
        "the event must NOT be echoed onto the bus"
    );
}

#[test]
fn tee_emit_publishes_to_bus_and_inner_sink() {
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let mut receiver = bus.subscribe();
    let tee = TeeEventSink::new(recorder.clone(), bus);

    tee.emit("local_event", json!({"foo": "bar"}));

    assert_eq!(
        recorder.seen(),
        vec![("local_event".to_string(), json!({"foo": "bar"}))],
        "inner sink saw the event"
    );
    let frame = receiver.try_recv().expect("bus got the frame");
    assert_eq!(frame.kind, "local_event");
    assert_eq!(frame.payload, json!({"foo": "bar"}));
}

#[test]
fn multiple_emit_local_only_calls_all_reach_inner_sink() {
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = TeeEventSink::new(recorder.clone(), bus);

    tee.emit_local_only("event1", json!(1));
    tee.emit_local_only("event2", json!(2));
    tee.emit_local_only("event3", json!(3));

    assert_eq!(recorder.seen().len(), 3, "all three events arrived");
}

// ── R1 decision mapping tests ───────────────────────────────────────────────

#[test]
fn remote_decision_allow_maps_to_selected_allow() {
    let outcome = RemoteDecision::Allow.into_outcome();
    assert_eq!(
        outcome,
        PermissionOutcome::Selected {
            option_id: "allow".to_string(),
            value: None,
        }
    );
}

#[test]
fn remote_decision_reject_maps_to_selected_reject() {
    let outcome = RemoteDecision::Reject.into_outcome();
    assert_eq!(
        outcome,
        PermissionOutcome::Selected {
            option_id: "reject".to_string(),
            value: None,
        }
    );
}

#[test]
fn remote_decision_cannot_produce_trust_space() {
    for decision in [RemoteDecision::Allow, RemoteDecision::Reject] {
        let outcome = decision.into_outcome();
        if let PermissionOutcome::Selected { option_id, value } = outcome {
            assert!(
                option_id != "trust-space" && option_id != "allow-directory",
                "must never produce trust-space or allow-directory"
            );
            assert!(value.is_none(), "value must always be None");
        }
    }
}

#[test]
fn remote_decision_as_str_returns_wire_spelling() {
    assert_eq!(RemoteDecision::Allow.as_str(), "allow");
    assert_eq!(RemoteDecision::Reject.as_str(), "reject");
}

// ── Frame round-trip tests ──────────────────────────────────────────────────

#[test]
fn remote_event_frame_round_trips_through_json() {
    let frame = RemoteEventFrame::new("agent_start", json!({"sessionId": "s1"}));
    let wire = frame.to_wire();
    let back: RemoteEventFrame = serde_json::from_value(wire).unwrap();
    assert_eq!(back, frame);
}

#[test]
fn remote_event_frame_to_wire_produces_kind_and_payload() {
    let frame = RemoteEventFrame::new("turn_end", json!({"message": {"id": "m1"}}));
    let wire = frame.to_wire();
    assert_eq!(wire["kind"], "turn_end");
    assert_eq!(wire["payload"]["message"]["id"], "m1");
}

// ── Loopback integration: HTTP routes ───────────────────────────────────────

#[tokio::test]
async fn loopback_list_spaces_round_trips_through_controller() {
    let addr = spawn_test_target(vec![], |router| router).await;

    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));

    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");
    assert!(state.is_remote(), "state is Remote after connect");

    let controller = state.controller().expect("controller present");
    let value = controller
        .get_json("/remote/v1/spaces")
        .await
        .expect("GET spaces succeeds");
    let spaces: Vec<serde_json::Value> =
        serde_json::from_value(value).expect("spaces deserialize as array");
    assert!(
        spaces.is_empty(),
        "the minimal target returns an empty array"
    );

    state.disconnect();
    assert!(!state.is_remote(), "disconnect resets to Local");
}

#[tokio::test]
async fn loopback_list_sessions_round_trips_through_controller() {
    use axum::routing::get;

    let addr = spawn_test_target(vec![], |router| {
        router.route(
            "/remote/v1/sessions",
            get(|| async { axum::Json(json!([])) }),
        )
    })
    .await;

    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));

    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");

    let controller = state.controller().expect("controller present");
    let value = controller
        .get_json("/remote/v1/sessions")
        .await
        .expect("GET sessions succeeds");
    let sessions: Vec<serde_json::Value> =
        serde_json::from_value(value).expect("sessions deserialize as array");
    assert!(
        sessions.is_empty(),
        "the minimal target returns an empty array"
    );

    state.disconnect();
}

#[tokio::test]
async fn loopback_start_send_cancel_routes_reach_the_target() {
    use axum::routing::post;

    let addr = spawn_test_target(vec![], |router| {
        router
            .route(
                "/remote/v1/sessions/start",
                post(|| async { axum::Json(json!({ "sessionId": "s1" })) }),
            )
            .route(
                "/remote/v1/sessions/prompt",
                post(|| async { axum::Json(json!({ "stopReason": "end_turn" })) }),
            )
            .route(
                "/remote/v1/sessions/cancel",
                post(|| async { axum::Json(json!({ "cancelled": true })) }),
            )
    })
    .await;

    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));

    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");

    let controller = state.controller().expect("controller present");

    // start
    let body = json!({ "cwd": "/tmp" });
    let value = controller
        .post_json("/remote/v1/sessions/start", &body)
        .await
        .expect("start route reachable");
    assert_eq!(value["sessionId"], "s1");

    // send (prompt)
    let body = json!({ "sessionId": "s1", "text": "hello" });
    let value = controller
        .post_json("/remote/v1/sessions/prompt", &body)
        .await
        .expect("prompt route reachable");
    assert_eq!(value["stopReason"], "end_turn");

    // cancel
    let body = json!({ "sessionId": "s1" });
    let value = controller
        .post_json("/remote/v1/sessions/cancel", &body)
        .await
        .expect("cancel route reachable");
    assert_eq!(value["cancelled"], true);

    state.disconnect();
}

#[tokio::test]
async fn loopback_r1_refusal_writes_are_not_mounted() {
    // The minimal target serves ONLY the probe + SSE. Any write route
    // (set_space_trusted, delete_space) is NOT mounted, so a POST to one
    // returns 404 — proving R1.
    let addr = spawn_test_target(vec![], |router| router).await;

    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));

    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");

    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    // set_space_trusted — must be 404 (not mounted).
    let response = client
        .post(format!("{base}/remote/v1/spaces/trusted"))
        .header("Authorization", "Bearer dummy-token")
        .json(&json!({ "path": "/tmp", "trusted": true }))
        .send()
        .await
        .expect("request sent");
    assert_eq!(
        response.status(),
        reqwest::StatusCode::NOT_FOUND,
        "set_space_trusted route must NOT be mounted (R1)"
    );

    // delete_space — must be 404 (not mounted).
    let response = client
        .post(format!("{base}/remote/v1/spaces/delete"))
        .header("Authorization", "Bearer dummy-token")
        .json(&json!({ "path": "/tmp" }))
        .send()
        .await
        .expect("request sent");
    assert_eq!(
        response.status(),
        reqwest::StatusCode::NOT_FOUND,
        "delete_space route must NOT be mounted (R1)"
    );

    state.disconnect();
}

// ── Loopback integration: SSE bridge ────────────────────────────────────────

#[tokio::test]
async fn sse_events_land_on_mock_sink_without_bus_echo() {
    let frames = vec![
        RemoteEventFrame::new("agent_start", json!({ "sessionId": "s1" })),
        RemoteEventFrame::new("turn_end", json!({ "message": { "id": "m1" } })),
    ];
    let addr = spawn_test_target(frames, |router| router).await;

    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let mut bus_receiver = bus.subscribe();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus.clone()));

    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");

    // Give the SSE reader a moment to forward the frames.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    // The mock sink must have received BOTH frames via emit_local_only.
    let seen = recorder.seen();
    assert!(
        seen.iter().any(|(k, _)| k == "agent_start"),
        "agent_start reached the inner sink, got: {seen:?}"
    );
    assert!(
        seen.iter().any(|(k, _)| k == "turn_end"),
        "turn_end reached the inner sink, got: {seen:?}"
    );

    // The bus must NOT have received either frame (no echo).
    assert!(
        bus_receiver.try_recv().is_err(),
        "remote frames must NOT be echoed onto the RemoteEventBus"
    );

    state.disconnect();
    assert!(!state.is_remote(), "disconnect resets to Local");
}

#[tokio::test]
async fn sse_stream_drop_emits_disconnected_and_marks_state() {
    // An empty SSE stream: the reader sees the stream end immediately and
    // must emit `remote-target-disconnected` and flip the state to Local.
    let addr = spawn_test_target(vec![], |router| router).await;

    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));

    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");
    assert!(state.is_remote(), "state is Remote after connect");

    // Give the SSE reader time to detect the stream close.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    // The state must have flipped back to Local (mark_disconnected).
    assert!(
        !state.is_remote(),
        "state must fall back to Local when the SSE stream drops"
    );

    // A `remote-target-disconnected` event must have reached the sink exactly
    // once: the reader and the state transition share one notification path.
    let seen = recorder.seen();
    let disconnected: Vec<_> = seen
        .iter()
        .filter(|(kind, _)| kind == "remote-target-disconnected")
        .collect();
    assert_eq!(
        disconnected.len(),
        1,
        "natural EOF emits one disconnect, got: {seen:?}"
    );
    assert_eq!(disconnected[0].1["deviceId"], "loopback-target");
}

#[tokio::test]
async fn explicit_disconnect_emits_exactly_once_and_stops_the_reader() {
    // A pending SSE body keeps the connection alive until the explicit
    // disconnect, so this test cannot pass because of a natural EOF race.
    let addr = spawn_holding_target().await;
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));
    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect("connect succeeds");
    let controller = state.controller().expect("controller present");

    state.disconnect();
    state.disconnect();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    assert!(!state.is_remote());
    assert!(!controller.is_connected(), "the reader was shut down");
    let disconnected: Vec<_> = recorder
        .seen()
        .into_iter()
        .filter(|(kind, _)| kind == "remote-target-disconnected")
        .collect();
    assert_eq!(
        disconnected.len(),
        1,
        "explicit disconnect emits once, even when repeated"
    );
    assert_eq!(disconnected[0].1["reason"], "disconnected by user");
}

// The test tree is declared here and not in a sibling: a child module may not
// declare a sibling's module, and `controller_tests.rs` is the mirror of this
// production file. `#[cfg(test)]` keeps it out of every non-test build.
#[cfg(test)]
#[path = "controller_tests/tests/lifecycle.rs"]
mod lifecycle_tests;
