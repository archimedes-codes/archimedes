//! The presence beat loop for the Target LAN server.
//!
//! The loop owns the listener lifecycle, not the route handlers. While
//! `controlEnabled` is true and the managed credential is usable it binds an
//! ephemeral LAN listener and sends the real beat body (including the LAN
//! hints added in `9ad3f14`). Settings and credentials are polled on a short
//! cadence so disabling the feature or revoking a credential stops the listener
//! promptly instead of waiting for the next 30 s beat.
//!
//! A changed credential rebuilds the server state before the listener is
//! restarted. A beat or release error is logged and, for a beat, closes the
//! listener: a failed beat means there is no presence lease behind the open
//! authorization surface.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use url::Url;

use crate::agent::debuglog;
use crate::config::load_settings;
use crate::lever::client::control::ControlBeatRequest;
use crate::lever::client::http::LeverClient;
use crate::lever::remote::auth::BearerVerifier;
use crate::lever::remote::lan_addrs::LanEndpoint;
use crate::lever::remote::permission::DisconnectTracker;
use crate::lever::remote::server::{serve, ServerState};
use crate::lever::remote::task_lifecycle;
use crate::lever::store::{self, LeverCredential};

/// How often the loop beats: 30 s.
pub const BEAT_INTERVAL: Duration = Duration::from_secs(30);

/// How often the loop re-reads settings and the managed credential.
///
/// This is intentionally shorter than the beat interval. The listener and its
/// authorization state must not remain open for a full beat interval after the
/// user disables the feature or replaces/revokes the credential.
pub const CONFIG_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// The presence loop's handle.
///
/// Dropping the handle does NOT stop the loop — the shutdown token does.
pub struct PresenceLoop {
    /// Fires when the loop must stop (gate closed or app shutdown).
    pub shutdown: tokio_util::sync::CancellationToken,
    /// The server's bound endpoint, when the loop is running.
    pub endpoint: Arc<std::sync::Mutex<Option<LanEndpoint>>>,
}

/// Install the presence loop.
///
/// Spawns on the current tokio runtime when there is one, falling back to
/// Tauri's singleton — the same `loop_runtime` discipline
/// [`crate::lever::sync_loop`] uses. Returns `Err` when no runtime exists at
/// all; `lib.rs` logs the reason and the app runs on.
///
/// The loop itself declines to bind when `controlEnabled` is false or the
/// device is unpaired — those are normal states, not errors.
pub fn install(
    config_dir: &Path,
    credential_dir: &Path,
    state: ServerState,
) -> Result<PresenceLoop, String> {
    let handle = loop_runtime().ok_or_else(|| {
        "no tokio runtime is current and Tauri's async runtime has no handle to spawn on, \
         so the presence loop cannot be started"
            .to_string()
    })?;
    let shutdown = tokio_util::sync::CancellationToken::new();
    let endpoint = Arc::new(std::sync::Mutex::new(None));
    let loop_shutdown = shutdown.clone();
    let loop_endpoint = endpoint.clone();
    let config_dir = config_dir.to_path_buf();
    let credential_dir = credential_dir.to_path_buf();
    handle.spawn(async move {
        run(
            config_dir,
            credential_dir,
            state,
            loop_shutdown,
            loop_endpoint,
        )
        .await;
    });
    Ok(PresenceLoop { shutdown, endpoint })
}

/// The runtime the loop is handed: the current one when there is one, Tauri's
/// singleton otherwise, and `None` when there is no runtime at all.
fn loop_runtime() -> Option<tokio::runtime::Handle> {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => Some(handle),
        Err(_) => Some(tauri::async_runtime::handle().inner().clone()),
    }
}

/// One running listener and the credential snapshot it was built with.
struct RunningServer {
    handle: tokio::task::JoinHandle<()>,
    shutdown: tokio_util::sync::CancellationToken,
    tracker: DisconnectTracker,
    credential: LeverCredential,
    tls_pin: super::tls_identity::TlsPin,
    lifecycle: tokio::task::JoinHandle<()>,
}

/// The loop body: poll configuration, start/stop the listener, and beat.
/// Only the shutdown token ends the loop itself.
async fn run(
    config_dir: PathBuf,
    credential_dir: PathBuf,
    state: ServerState,
    shutdown: tokio_util::sync::CancellationToken,
    endpoint: Arc<std::sync::Mutex<Option<LanEndpoint>>>,
) {
    let mut running: Option<RunningServer> = None;
    let mut running_credential: Option<LeverCredential> = None;
    let mut next_beat = tokio::time::Instant::now();
    let mut next_start = tokio::time::Instant::now();

    loop {
        let settings = load_settings(&config_dir);
        let enabled = settings.lever.control_enabled;
        let stored = store::load(&store::credential_path_in(&credential_dir));
        let verifier = stored.as_ref().and_then(|credential| {
            credential_usable(credential)
                .then(|| BearerVerifier::from_managed(credential, &credential_dir))
                .flatten()
        });

        if shutdown.is_cancelled() || !enabled || stored.is_none() || verifier.is_none() {
            stop_server(&mut running, &endpoint).await;
            running_credential = None;
            next_beat = tokio::time::Instant::now();
            next_start = tokio::time::Instant::now();
        } else if let Some(credential) = stored {
            if running
                .as_ref()
                .is_some_and(|current| current.handle.is_finished())
            {
                // A listener that exited on its own is not a healthy presence
                // lease. Drop it, release with the credential that owned it,
                // and use the normal bounded restart cooldown.
                stop_server(&mut running, &endpoint).await;
                next_start = tokio::time::Instant::now() + BEAT_INTERVAL;
                next_beat = tokio::time::Instant::now() + BEAT_INTERVAL;
            }
            let credential_changed = running_credential
                .as_ref()
                .is_some_and(|current| current != &credential);
            if credential_changed {
                // The old verifier must not remain reachable after re-pairing.
                // Restart and beat immediately: inheriting the previous
                // listener's cooldown would leave the new credential without a
                // presence lease for up to another beat interval. Keep the
                // snapshot even after stop_server clears `running`, so a new
                // credential does not inherit the old listener's cooldown.
                stop_server(&mut running, &endpoint).await;
                next_start = tokio::time::Instant::now();
                next_beat = tokio::time::Instant::now();
            }
            running_credential = Some(credential.clone());

            if running.is_none() && tokio::time::Instant::now() >= next_start {
                let mut next_state = state.clone();
                let device = match current_device_identity(&credential).await {
                    Ok(device) => device,
                    Err(error) => {
                        debuglog::log(&format!("lever remote: {error}"));
                        next_start = tokio::time::Instant::now() + BEAT_INTERVAL;
                        continue;
                    }
                };
                next_state.device = device;
                next_state.verifier = verifier.clone();
                let gate_config_dir = config_dir.clone();
                let gate_credential_dir = credential_dir.clone();
                let gate_verifier = verifier.clone();
                next_state.control_enabled = Arc::new(move || {
                    load_settings(&gate_config_dir).lever.control_enabled
                        && store::load(&store::credential_path_in(&gate_credential_dir))
                            .is_some_and(|credential| credential_usable(&credential))
                        && gate_verifier
                            .as_ref()
                            .is_none_or(|verifier| verifier.is_current())
                });
                let server_shutdown = tokio_util::sync::CancellationToken::new();
                let tracker = DisconnectTracker::new();
                next_state.tracker = tracker.clone();
                let tls_pin = match next_state
                    .tls_identity
                    .as_ref()
                    .map(|identity| identity.pin())
                {
                    Some(pin) => pin,
                    None => {
                        debuglog::log("lever remote: cannot beat without a Target TLS identity");
                        next_start = tokio::time::Instant::now() + BEAT_INTERVAL;
                        continue;
                    }
                };
                match serve(next_state.clone(), server_shutdown.clone()).await {
                    Ok((ep, handle)) => {
                        let lifecycle = task_lifecycle::install(
                            &next_state.bus,
                            next_state.db.clone(),
                            next_state.device.device_id.clone(),
                            server_shutdown.clone(),
                        );
                        *endpoint.lock().unwrap_or_else(|p| p.into_inner()) = Some(ep);
                        running = Some(RunningServer {
                            handle,
                            shutdown: server_shutdown,
                            tracker,
                            credential: credential.clone(),
                            tls_pin,
                            lifecycle,
                        });
                        debuglog::log("lever remote: presence beat started");
                    }
                    Err(e) => {
                        debuglog::log(&format!("lever remote: could not bind the LAN server: {e}"));
                        // A bind failure has no listener to close, but it still
                        // needs a bounded retry cooldown. Otherwise a persistent
                        // bind error becomes a tight one-second retry loop.
                        next_start = tokio::time::Instant::now() + BEAT_INTERVAL;
                    }
                }
            }

            if running.is_some() && tokio::time::Instant::now() >= next_beat {
                let beat_credential = running_credential.clone();
                let beat_pin = running.as_ref().map(|server| server.tls_pin.clone());
                if let (Some(credential), Some(tls_pin)) = (beat_credential, beat_pin) {
                    if let Err(error) = beat(&endpoint, &credential, tls_pin).await {
                        debuglog::log(&format!("lever remote: beat failed: {error}"));
                        // No valid beat means no presence lease. Keep the LAN
                        // surface closed for a bounded cooldown before trying
                        // again, rather than rebinding into a busy loop.
                        stop_server(&mut running, &endpoint).await;
                        next_start = tokio::time::Instant::now() + BEAT_INTERVAL;
                    }
                }
                next_beat = tokio::time::Instant::now() + BEAT_INTERVAL;
            }
        }

        tokio::select! {
            _ = shutdown.cancelled() => break,
            _ = tokio::time::sleep(CONFIG_POLL_INTERVAL) => {}
        }
    }

    stop_server(&mut running, &endpoint).await;
    debuglog::log("lever remote: presence loop shut down");
}

/// Read the Target's Lever device identity. `owner_hint` is the user id used for
/// sync sealing, not the device id used by discovery and remote Task links.
async fn current_device_identity(
    credential: &LeverCredential,
) -> Result<super::server::RemoteDeviceIdentity, String> {
    let url = Url::parse(&credential.base_url)
        .map_err(|error| format!("lever: bad base URL: {error}"))?;
    let client = LeverClient::new(url, credential.token.clone());
    let device = client
        .current_device()
        .await
        .map_err(|error| format!("lever: could not read current device: {error}"))?;
    let device_id = device
        .id
        .ok_or_else(|| "lever: current device answered without an id".to_string())?;
    Ok(super::server::RemoteDeviceIdentity {
        device_id,
        device_name: device.name,
    })
}

/// Whether a stored credential is usable to open the Target LAN surface.
///
/// The pure `BearerVerifier::new` constructor remains available for tests that
/// explicitly exercise ownerless responses; production refuses an incomplete
/// credential before binding a socket.
pub(crate) fn credential_usable(credential: &LeverCredential) -> bool {
    Url::parse(&credential.base_url).is_ok()
        && !credential.token.is_empty()
        && !credential.owner_hint.is_empty()
}

/// Stop the listener, drop its streams (which triggers R2), and make a
/// best-effort release using the credential that owned the lease.
async fn stop_server(
    running: &mut Option<RunningServer>,
    endpoint: &Arc<std::sync::Mutex<Option<LanEndpoint>>>,
) {
    if let Some(current) = running.take() {
        current.shutdown.cancel();
        current.lifecycle.abort();
        current.handle.abort();
        current.tracker.cancel_streams();
        *endpoint.lock().unwrap_or_else(|p| p.into_inner()) = None;
        if let Ok(url) = Url::parse(&current.credential.base_url) {
            let client = LeverClient::new(url, current.credential.token.clone());
            if let Err(error) = client.control_release().await {
                debuglog::log(&format!("lever remote: release failed: {error}"));
            }
        }
    } else {
        *endpoint.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

/// Lever accepts at most eight LAN hints per beat. Prefer the same address
/// families the controller tries first, retain stable ordering within each
/// class, and truncate before serializing. Sending every interface address can
/// make Lever reject the whole beat and close the listener.
fn bounded_lan_addrs(addrs: Vec<std::net::IpAddr>) -> Vec<std::net::IpAddr> {
    const MAX_LAN_ADDRS: usize = 8;
    let mut preferred: Vec<_> = addrs
        .into_iter()
        .map(|addr| (super::lan_addrs::lan_addr_preference(&addr), addr))
        .collect();
    preferred.sort_by_key(|(preference, _)| *preference);
    preferred
        .into_iter()
        .map(|(_, addr)| addr)
        .take(MAX_LAN_ADDRS)
        .collect()
}

/// Build the current endpoint for one beat. The enumeration is injected so the
/// wire payload can be tested without depending on this host's interfaces.
fn beat_endpoint(snapshot: &LanEndpoint, addrs: Vec<std::net::IpAddr>) -> LanEndpoint {
    LanEndpoint {
        port: snapshot.port,
        addrs: bounded_lan_addrs(addrs),
    }
}

/// Send the real presence beat, preserving the LAN hints carried by `9ad3f14`.
///
/// THE ADDRESSES ARE RE-ENUMERATED FOR EVERY BEAT, not captured at listener
/// start. The bound PORT stays fixed (the listener owns it), but the interface
/// addresses are read fresh from the OS on each beat: an app that starts
/// before Wi-Fi connects, or a laptop that changes networks, would otherwise
/// keep publishing an empty or stale address list indefinitely, and other
/// devices could not reach the target until remote control was restarted.
async fn beat(
    endpoint: &Arc<std::sync::Mutex<Option<LanEndpoint>>>,
    credential: &LeverCredential,
    tls_pin: super::tls_identity::TlsPin,
) -> Result<(), String> {
    beat_with_addrs(
        endpoint,
        credential,
        tls_pin,
        super::lan_addrs::local_advertisable_addrs(),
    )
    .await
}

/// Send one beat with an explicit address enumeration. Production supplies the
/// OS enumeration; tests supply a deterministic set and inspect the wire body.
async fn beat_with_addrs(
    endpoint: &Arc<std::sync::Mutex<Option<LanEndpoint>>>,
    credential: &LeverCredential,
    tls_pin: super::tls_identity::TlsPin,
    addrs: Vec<std::net::IpAddr>,
) -> Result<(), String> {
    let url = Url::parse(&credential.base_url)
        .map_err(|error| format!("invalid lever base URL: {error}"))?;
    let client = LeverClient::new(url, credential.token.clone());
    let snapshot = endpoint.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let Some(snapshot) = snapshot else {
        return Err("listener endpoint is not available".to_string());
    };
    // Re-enumerate the advertisable addresses for THIS beat, keeping the
    // bound port. A network change between beats is picked up on the next
    // beat rather than requiring a remote-control restart.
    let current = beat_endpoint(&snapshot, addrs);
    // Publish the refreshed endpoint back so a reader of the shared state
    // sees the current addresses too.
    *endpoint.lock().unwrap_or_else(|p| p.into_inner()) = Some(current.clone());
    let lan_addrs = current.lan_addrs_payload();
    debuglog::log(&format!(
        "lever remote: beat (will=offline, lan_addrs={:?})",
        lan_addrs
    ));
    client
        .control_beat(&ControlBeatRequest {
            will: "offline".to_string(),
            lan_addrs,
            tls_pin: Some(tls_pin),
        })
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::agent::EventSink;
    use crate::lever::remote::events::{RemoteEventBus, TeeEventSink};
    use crate::storage::Db;

    #[test]
    fn beat_addresses_prefer_controller_candidates_before_the_cap() {
        let addrs = vec![
            "169.254.1.1".parse().unwrap(),
            "fd00::1".parse().unwrap(),
            "192.168.1.20".parse().unwrap(),
            "10.0.0.2".parse().unwrap(),
        ];
        let bounded = bounded_lan_addrs(addrs);
        assert_eq!(
            bounded,
            vec![
                "192.168.1.20".parse::<std::net::IpAddr>().unwrap(),
                "10.0.0.2".parse::<std::net::IpAddr>().unwrap(),
                "fd00::1".parse::<std::net::IpAddr>().unwrap(),
                "169.254.1.1".parse::<std::net::IpAddr>().unwrap(),
            ]
        );
    }

    #[test]
    fn beat_addresses_are_capped_at_levers_limit() {
        let addrs = (0..12)
            .map(|index| std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, index + 1)))
            .collect();
        let bounded = bounded_lan_addrs(addrs);
        assert_eq!(bounded.len(), 8);
        assert_eq!(
            bounded[0],
            "192.168.1.1".parse::<std::net::IpAddr>().unwrap()
        );
        assert_eq!(
            bounded[7],
            "192.168.1.8".parse::<std::net::IpAddr>().unwrap()
        );
    }

    #[tokio::test]
    async fn beat_sends_at_most_eight_preferred_lan_addresses() {
        let lever = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .and(wiremock::matchers::path("/v1/control/beat"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
                "expires_at": "2026-12-24T00:00:00Z",
                "will": "offline"
            })))
            .expect(1)
            .mount(&lever)
            .await;

        let endpoint = Arc::new(std::sync::Mutex::new(Some(LanEndpoint {
            port: 43210,
            addrs: Vec::new(),
        })));
        let identity =
            super::super::tls_identity::TlsIdentity::generate().expect("test TLS identity");
        let credential = credential(&lever, "token");
        let addrs = (0..12)
            .map(|index| std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, index + 1)))
            .collect();

        beat_with_addrs(&endpoint, &credential, identity.pin(), addrs)
            .await
            .expect("bounded beat is accepted");

        let requests = lever.received_requests().await.expect("recorded beat");
        assert_eq!(requests.len(), 1);
        let body: serde_json::Value =
            serde_json::from_slice(&requests[0].body).expect("beat JSON body");
        let lan_addrs = body["lan_addrs"].as_array().expect("LAN address payload");
        assert_eq!(lan_addrs.len(), 8);
        assert_eq!(lan_addrs[0], "192.168.1.1:43210");
        assert_eq!(lan_addrs[7], "192.168.1.8:43210");
        assert!(lan_addrs.iter().all(|address| address.as_str().is_some()));
        lever.verify().await;
    }

    struct NoopSink;

    impl EventSink for NoopSink {
        fn emit(&self, _event: &str, _payload: serde_json::Value) {}
    }

    fn credential(server: &wiremock::MockServer, token: &str) -> LeverCredential {
        LeverCredential {
            base_url: server.uri(),
            token: token.to_string(),
            owner_hint: "owner-1".to_string(),
            paired_at: 1,
        }
    }

    fn test_state(directory: &std::path::Path) -> ServerState {
        let db = Arc::new(Db::open(&directory.join("archimedes.db")).expect("test db"));
        let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
        let bus = RemoteEventBus::new();
        let tee: Arc<dyn EventSink> = Arc::new(TeeEventSink::new(sink.clone(), bus.clone()));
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
        ServerState {
            sessions,
            workers,
            batched,
            task_dispatch: Arc::new(tokio::sync::Mutex::new(())),
            db,
            device: crate::lever::remote::server::RemoteDeviceIdentity::default(),
            sink: tee,
            bus,
            tracker: DisconnectTracker::new(),
            verifier: None,
            tls_identity: Some(std::sync::Arc::new(
                super::super::tls_identity::TlsIdentity::generate().expect("test TLS identity"),
            )),
            control_enabled: Arc::new(|| true),
        }
    }

    async fn wait_for_endpoint(
        endpoint: &Arc<std::sync::Mutex<Option<LanEndpoint>>>,
        present: bool,
    ) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let current = endpoint.lock().unwrap_or_else(|p| p.into_inner()).is_some();
                if current == present {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("presence loop reaches the expected listener state");
    }

    async fn wait_for_beat(lever: &wiremock::MockServer, token: &str) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let requests = lever.received_requests().await.unwrap_or_default();
                let matched = requests.iter().any(|request| {
                    request.url.path() == "/v1/control/beat"
                        && request
                            .headers
                            .get("authorization")
                            .and_then(|value| value.to_str().ok())
                            == Some(format!("Bearer {token}").as_str())
                });
                if matched {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("presence loop sends the expected bearer beat");
    }

    #[tokio::test]
    async fn current_device_identity_uses_the_lever_device_not_the_owner() {
        let lever = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/v1/devices/current"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
                "name": "Workstation B",
                "created_at": "2026-12-01T00:00:00Z",
                "last_used_at": null,
                "owner_id": "owner-1",
                "id": "device-b"
            })))
            .mount(&lever)
            .await;
        let identity = current_device_identity(&credential(&lever, "token"))
            .await
            .expect("device identity resolves");
        assert_eq!(identity.device_id, "device-b");
        assert_eq!(identity.device_name, "Workstation B");
        lever.verify().await;
    }

    #[tokio::test]
    async fn credential_change_after_failed_beat_restarts_and_releases_cleanly() {
        let lever = wiremock::MockServer::start().await;
        let old = credential(&lever, "old-token");
        let new = credential(&lever, "new-token");
        let config = tempfile::tempdir().expect("config directory");
        let credentials = tempfile::tempdir().expect("credential directory");
        let mut settings = crate::config::load_settings(config.path());
        settings.lever.control_enabled = true;
        crate::config::write_settings(config.path(), &settings).expect("settings written");
        let path = store::credential_path_in(credentials.path());
        store::save(&path, &old).expect("old credential saved");

        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/v1/devices/current"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
                "name": "Test Workstation",
                "created_at": "2026-12-01T00:00:00Z",
                "last_used_at": null,
                "owner_id": "owner-1",
                "id": "device-test"
            })))
            .mount(&lever)
            .await;

        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .and(wiremock::matchers::path("/v1/control/beat"))
            .and(wiremock::matchers::header(
                "authorization",
                "Bearer old-token",
            ))
            .respond_with(wiremock::ResponseTemplate::new(503))
            .expect(1)
            .mount(&lever)
            .await;
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .and(wiremock::matchers::path("/v1/control/beat"))
            .and(wiremock::matchers::header(
                "authorization",
                "Bearer new-token",
            ))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
                "expires_at": "2026-12-24T00:00:00Z",
                "will": "offline"
            })))
            .expect(1)
            .mount(&lever)
            .await;
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .and(wiremock::matchers::path("/v1/control/release"))
            .and(wiremock::matchers::header(
                "authorization",
                "Bearer new-token",
            ))
            .respond_with(wiremock::ResponseTemplate::new(204))
            .expect(1)
            .mount(&lever)
            .await;

        let state = test_state(config.path());
        let loop_shutdown = tokio_util::sync::CancellationToken::new();
        let endpoint = Arc::new(std::sync::Mutex::new(None));
        let task = tokio::spawn(run(
            config.path().to_path_buf(),
            credentials.path().to_path_buf(),
            state,
            loop_shutdown.clone(),
            endpoint.clone(),
        ));

        wait_for_beat(&lever, "old-token").await;
        wait_for_endpoint(&endpoint, false).await;

        store::save(&path, &new).expect("replacement credential saved");
        wait_for_beat(&lever, "new-token").await;
        wait_for_endpoint(&endpoint, true).await;

        settings.lever.control_enabled = false;
        crate::config::write_settings(config.path(), &settings).expect("settings disabled");
        wait_for_endpoint(&endpoint, false).await;
        loop_shutdown.cancel();
        task.await.expect("presence loop exits");
        lever.verify().await;
    }
}
