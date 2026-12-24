//! Shared loopback fixtures for the controller integration tests.
//!
//! The subject-specific tests live in `controller_tests/tests/`. This parent
//! module retains only the recorder and minimal Target servers they share.

use std::sync::Arc;

use serde_json::json;

use super::RemoteTargetSummary;
use crate::agent::EventSink;
use crate::lever::remote::events::RemoteEventFrame;

/// A recording sink using `std::sync::Mutex` (safe for sync `emit`).
#[derive(Default)]
pub(super) struct StdRecorder {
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
    pub(super) fn seen(&self) -> Vec<(String, serde_json::Value)> {
        self.events.lock().unwrap().clone()
    }
}

/// A credential with a dummy token (the loopback server does not verify it).
pub(super) fn dummy_credential() -> crate::lever::store::LeverCredential {
    crate::lever::store::LeverCredential {
        base_url: "http://127.0.0.1:1".to_string(),
        token: "dummy-token".to_string(),
        owner_hint: "owner-1".to_string(),
        paired_at: 0,
    }
}

/// A target summary pointing at a loopback address.
pub(super) fn loopback_target(addr: std::net::SocketAddr) -> RemoteTargetSummary {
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
pub(super) async fn spawn_test_target<F>(
    frames: Vec<RemoteEventFrame>,
    configure: F,
) -> std::net::SocketAddr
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
pub(super) async fn spawn_holding_target() -> std::net::SocketAddr {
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
pub(super) async fn spawn_stream_gated_target() -> (std::net::SocketAddr, Arc<tokio::sync::Notify>)
{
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
pub(super) async fn spawn_gated_probe_target(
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
pub(super) async fn wait_for_deferred_drop(controller: &super::RemoteController) {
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

// The test tree is declared here and not in a sibling: a child module may not
// declare a sibling's module, and `controller_tests.rs` is the mirror of this
// production file. `#[cfg(test)]` keeps it out of every non-test build.
#[cfg(test)]
#[path = "controller_tests/tests/discovery.rs"]
mod discovery_tests;
#[cfg(test)]
#[path = "controller_tests/tests/events.rs"]
mod event_tests;
#[cfg(test)]
#[path = "controller_tests/tests/http.rs"]
mod http_tests;
#[cfg(test)]
#[path = "controller_tests/tests/lifecycle.rs"]
mod lifecycle_tests;
#[cfg(test)]
#[path = "controller_tests/tests/permission.rs"]
mod permission_tests;
#[cfg(test)]
#[path = "controller_tests/tests/sse.rs"]
mod sse_tests;
#[cfg(test)]
#[path = "controller_tests/tests/state.rs"]
mod state_tests;
#[cfg(test)]
#[path = "controller_tests/tests/wire.rs"]
mod wire_tests;
