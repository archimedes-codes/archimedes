//! The lever control plane's LOCAL event path and its Target LAN server.
//!
//! This module is the desktop side of lever's control plane (ADR 0012's push
//! channel carries control sessions, not settings). It has THREE halves, and
//! they are deliberately separate:
//!
//! * [`RemoteEventFrame`] — one frame of the remote event stream, the wire shape
//!   lever's control stream carries.
//! * [`RemoteEventBus`] — a tokio `broadcast` channel of those frames, so a
//!   later controller bridge can SUBSCRIBE without blocking the event path.
//! * [`TeeEventSink`] — an [`EventSink`] decorator that taps local events onto
//!   the bus in both modes and forwards them to the webview only in Local.
//! * **The Target LAN server** — an opt-in axum HTTPS+SSE server (`server.rs`)
//!   that lets a controller on the same LAN drive this device's sessions, with
//!   R1/R2 permission enforcement (`permission.rs`), same-user bearer
//!   verification (`auth.rs`), LAN address enumeration (`lan_addrs.rs`) and a
//!   presence beat loop (`presence_loop.rs`). The listener has no plaintext
//!   fallback: it requires a persisted TLS identity and publishes the matching
//!   SPKI pin in each presence beat.
//!
//! # WHY A TEE AND NOT A REPLACE
//!
//! The session router emits every `RpcEvent` through one [`EventSink`]. Replacing
//! that sink with a bus-only sink would silence the Local webview. In Local the
//! tee keeps the existing webview path and adds the bus as a second destination;
//! in Remote it keeps the local bus tap but suppresses the inner webview delivery.
//! The Target's SSE frames enter through the separate connection-checked path.
//!
//! # WHY NON-BLOCKING
//!
//! [`EventSink::emit`] is `&self` and synchronous, and it sits on the session
//! router's hot path. A bus send that could block (a full channel, a slow
//! subscriber) would stall every session event in the app. tokio's `broadcast`
//! send is non-blocking by construction — it never waits for a receiver — so the
//! tee's bus half can never slow the UI down. A subscriber that is too slow simply
//! misses frames (`broadcast::error::RecvError::Lagged`), which is the correct
//! behaviour for a observability channel: it is a best-effort tap, not a queue.
//!
//! # THE LOCAL-ONLY RULE
//!
//! Everything in the event half is LOCAL to this process. No frame is ever sent to lever
//! from this module — the control routes that WOULD send live in
//! [`crate::lever::client::control`], and they are gated behind
//! `LeverSettings::control_enabled`. A frame that arrives here from the bus is
//! this device's own event, echoed back to a local subscriber; it is not a remote
//! echo and it never leaves the process.
//!
//! # THE TARGET LAN SERVER
//!
//! The server half (`server.rs` and its siblings) is the OPT-IN inverse: it
//! listens on the LAN so a controller can reach THIS device. It is gated behind
//! the same `controlEnabled` flag, binds an ephemeral port only when the gate is
//! on and the device is paired, and tears down (listener, streams, release) the
//! moment the gate closes. Authentication is same-user bearer verification
//! against lever — never a LAN IP.

pub mod auth;
pub mod controller;
pub mod discovery;
pub mod events;
pub mod execution;
pub mod lan_addrs;
pub mod pending_requests;
pub mod permission;
pub mod pinned_client;
pub mod presence_loop;
pub mod server;
pub mod server_events;
mod session_archive;
pub mod session_transfer;
pub mod task_dispatch;
pub mod task_lifecycle;
pub mod tls_identity;
pub mod tls_listener;

pub use controller::{
    ActiveTarget, ActiveTargetState, LeverTargetDiscovery, RemoteController, RemoteTargetSummary,
    TargetDiscovery,
};
pub use events::{RemoteEventBus, RemoteEventFrame, TeeEventSink};
pub use permission::{DisconnectTracker, RemoteDecision};

/// Install the Target LAN presence loop from the app's managed state.
///
/// This is the ONE function `lib.rs`'s `.setup()` calls — the whole state
/// gathering (session manager, database, sink, bus, directories) lives here so
/// `lib.rs` stays within its size baseline. Returns `Err` when no tokio runtime
/// is available; the caller logs the reason and the app runs on.
///
/// The loop itself declines to bind when `controlEnabled` is false or the
/// device is unpaired — those are normal states, not errors.
pub fn install_presence<R: tauri::Runtime>(app: &tauri::App<R>) -> Result<(), String> {
    use std::sync::Arc;
    use tauri::Manager;

    let sessions = app
        .state::<Arc<crate::agent::SessionManager>>()
        .inner()
        .clone();
    let workers = app
        .state::<Arc<crate::agent::worker::manager::WorkerManager>>()
        .inner()
        .clone();
    let batched = app
        .state::<Arc<crate::storage::BatchingPersistence>>()
        .inner()
        .clone();
    // The session manager owns the settings document's config directory. Taking
    // it from managed state keeps the Target gate on exactly the same document
    // as session start/resume, including in headless tests.
    let config_dir = sessions.config_dir().clone();
    let credential_dir = app
        .state::<Arc<crate::commands::lever::LeverCredentialDir>>()
        .inner()
        .0
        .clone();

    let db = app.state::<Arc<crate::storage::Db>>().inner().clone();
    let sink = app
        .state::<Arc<dyn crate::agent::EventSink>>()
        .inner()
        .clone();
    let bus = app.state::<Arc<RemoteEventBus>>().inner().clone();
    let stored =
        crate::lever::store::load(&crate::lever::store::credential_path_in(&credential_dir));
    let tls_identity = tls_identity::TlsIdentity::load_or_create(&credential_dir)
        .map(|(identity, _)| std::sync::Arc::new(identity))
        .map_err(|error| format!("lever remote: {error}"))?;
    let verifier = stored.as_ref().and_then(|credential| {
        presence_loop::credential_usable(credential)
            .then(|| auth::BearerVerifier::from_managed(credential, &credential_dir))
            .flatten()
    });
    let gate_config_dir = config_dir.clone();
    let gate_credential_dir = credential_dir.clone();
    let gate_verifier = verifier.clone();
    let state = server::ServerState {
        sessions,
        workers,
        batched,
        task_dispatch: Arc::new(tokio::sync::Mutex::new(())),
        db,
        device: server::RemoteDeviceIdentity::default(),
        sink,
        bus: (*bus).clone(),
        tracker: DisconnectTracker::new(),
        verifier,
        tls_identity: Some(tls_identity),
        control_enabled: Arc::new(move || {
            crate::config::load_settings(&gate_config_dir)
                .lever
                .control_enabled
                && crate::lever::store::load(&crate::lever::store::credential_path_in(
                    &gate_credential_dir,
                ))
                .is_some_and(|credential| presence_loop::credential_usable(&credential))
                && gate_verifier
                    .as_ref()
                    .is_none_or(|verifier| verifier.is_current())
        }),
    };
    presence_loop::install(&config_dir, &credential_dir, state).map(|_| ())
}

/// Manage the remote controller's state entries in `init_dir_deps`.
///
/// This is the ONE function `lib.rs` calls to wire up the event bus, the event
/// sink tee, the ActiveTarget state, and the tee's concrete-type entry. It
/// keeps `lib.rs` within its size baseline (720 code lines) by moving the
/// wiring here.
///
/// Manages:
/// * `Arc<RemoteEventBus>` — the local event bus.
/// * `Arc<dyn EventSink>` — the tee as the trait object (the existing commands
///   resolve this).
/// * `Arc<TeeEventSink>` — the tee under its concrete type, so the remote
///   controller can retrieve it for connection-checked SSE delivery and
///   lifecycle notices (not both operations are on the `EventSink` trait).
/// * `Arc<ActiveTargetState>` — the active-target state, Local by default.
///   Managed here (not in `run().setup()`) so the headless IPC tests
///   (`tests/ipc.rs`) can resolve it without panicking.
///
/// Returns the managed `Arc<dyn EventSink>` tee, so `init_dir_deps` can hand
/// the SAME sink to `SessionManagerBuilder` without a second lookup.
pub fn manage_controller_state<R: tauri::Runtime>(
    app: &tauri::App<R>,
) -> std::sync::Arc<dyn crate::agent::EventSink> {
    use std::sync::Arc;
    use tauri::Manager;
    let bus = Arc::new(RemoteEventBus::new());
    app.manage(bus.clone());
    let inner: Arc<dyn crate::agent::EventSink> =
        Arc::new(crate::commands::sessions::TauriSink(app.handle().clone()));
    let active_target = Arc::new(controller::ActiveTargetState::new());
    app.manage(active_target.clone());
    let tee = Arc::new(TeeEventSink::new(inner, (*bus).clone()).with_active_target(&active_target));
    let sink: Arc<dyn crate::agent::EventSink> = tee.clone();
    app.manage(sink.clone());
    app.manage(tee);
    sink
}

// The test tree is declared here and not in any sibling: a child module may not
// declare a sibling's module, and `tests.rs` is the mirror of this whole
// `remote/` unit rather than of any one production sibling. `#[cfg(test)]`
// keeps it out of every non-test build.
#[cfg(test)]
#[path = "tests/task_dispatch.rs"]
mod task_dispatch_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod lan_tests {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::lan_addrs::{is_advertisable, is_advertisable_v4, is_advertisable_v6, LanEndpoint};

    #[test]
    fn rfc1918_ipv4_is_advertisable_but_loopback_and_public_are_not() {
        assert!(is_advertisable_v4(Ipv4Addr::new(10, 0, 0, 1)), "10/8");
        assert!(
            is_advertisable_v4(Ipv4Addr::new(172, 16, 0, 1)),
            "172.16/12"
        );
        assert!(
            is_advertisable_v4(Ipv4Addr::new(172, 31, 255, 255)),
            "172.31/12"
        );
        assert!(
            is_advertisable_v4(Ipv4Addr::new(192, 168, 1, 1)),
            "192.168/16"
        );
        assert!(
            is_advertisable_v4(Ipv4Addr::new(169, 254, 1, 1)),
            "169.254/16 link-local"
        );
        assert!(
            !is_advertisable_v4(Ipv4Addr::new(127, 0, 0, 1)),
            "loopback refused"
        );
        assert!(
            !is_advertisable_v4(Ipv4Addr::new(8, 8, 8, 8)),
            "public refused"
        );
        assert!(
            !is_advertisable_v4(Ipv4Addr::new(172, 15, 0, 1)),
            "172.15 is below the range"
        );
        assert!(
            !is_advertisable_v4(Ipv4Addr::new(172, 32, 0, 1)),
            "172.32 is above the range"
        );
    }

    #[test]
    fn ula_and_link_local_ipv6_are_advertisable_but_loopback_and_global_are_not() {
        assert!(
            is_advertisable_v6("fc00::1".parse::<Ipv6Addr>().unwrap()),
            "ULA fc00::/7"
        );
        assert!(
            is_advertisable_v6("fd12::1".parse::<Ipv6Addr>().unwrap()),
            "ULA fd00::/8"
        );
        assert!(
            is_advertisable_v6("fe80::1".parse::<Ipv6Addr>().unwrap()),
            "link-local fe80::/10"
        );
        assert!(
            !is_advertisable_v6(Ipv6Addr::LOCALHOST),
            "loopback ::1 refused"
        );
        assert!(
            !is_advertisable_v6("2001:db8::1".parse::<Ipv6Addr>().unwrap()),
            "global unicast refused"
        );
    }

    #[test]
    fn the_family_dispatch_matches_the_two_family_filters() {
        let cases: Vec<(IpAddr, bool)> = vec![
            (IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), true),
            (IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), false),
            (IpAddr::V6("fd00::1".parse::<Ipv6Addr>().unwrap()), true),
            (IpAddr::V6(Ipv6Addr::LOCALHOST), false),
        ];
        for (addr, expected) in cases {
            assert_eq!(
                is_advertisable(addr),
                expected,
                "{addr} should be advertisable={expected}"
            );
        }
    }

    #[test]
    fn the_lan_addrs_payload_formats_ipv4_and_ipv6_correctly() {
        let endpoint = LanEndpoint {
            port: 43210,
            addrs: vec![
                IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)),
                IpAddr::V6("fd00::1".parse::<Ipv6Addr>().unwrap()),
            ],
        };
        assert_eq!(
            endpoint.lan_addrs_payload(),
            vec![
                "192.168.1.20:43210".to_string(),
                "[fd00::1]:43210".to_string()
            ],
            "IPv4 is ip:port, IPv6 is [ip]:port"
        );
    }
}
