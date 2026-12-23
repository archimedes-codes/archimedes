//! The presence beat loop for the Target LAN server.
//!
//! When `controlEnabled` is true and the device is paired, this loop:
//!
//! 1. binds `0.0.0.0:0` on the existing tokio runtime (an ephemeral port);
//! 2. enumerates the local RFC1918/ULA/link-local addresses with that port
//!    ([`super::lan_addrs`]);
//! 3. beats every 30 s;
//! 4. when the gate closes or the app shuts down, stops the listener, drops
//!    the streams (triggering R2's disconnect cancellation) and POSTs
//!    `release`.
//!
//! When `controlEnabled` is false, the loop binds NO TCP port and sends NO
//! beats — the opt-in is structural, not a filter on an already-open socket.
//!
//! # THE GATE
//!
//! The loop reads `controlEnabled` from the settings document on every tick,
//! exactly like [`crate::lever::sync_loop`]'s `enabled` gate. A change is
//! noticed on the next tick (up to 30 s), not at the instant of the save —
//! the same trade the sync loop already makes and accepts.

use std::sync::Arc;
use std::time::Duration;

use url::Url;

use crate::agent::debuglog;
use crate::config::load_settings;
use crate::lever::client::http::LeverClient;
use crate::lever::remote::lan_addrs::LanEndpoint;
use crate::lever::remote::server::{serve, ServerState};
use crate::lever::store;

/// How often the loop beats: 30 s.
pub const BEAT_INTERVAL: Duration = Duration::from_secs(30);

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
    config_dir: &std::path::Path,
    credential_dir: &std::path::Path,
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

/// The loop body: gate, bind, beat, repeat. Never returns on its own — only
/// the shutdown token ends it.
async fn run(
    config_dir: std::path::PathBuf,
    credential_dir: std::path::PathBuf,
    state: ServerState,
    shutdown: tokio_util::sync::CancellationToken,
    endpoint: Arc<std::sync::Mutex<Option<LanEndpoint>>>,
) {
    let mut server_handle: Option<tokio::task::JoinHandle<()>> = None;
    let mut beating = false;
    loop {
        // (1) The gate. Read the document FIRST: on a fresh install this is
        // the common path, and it must not touch the disk twice.
        let settings = load_settings(&config_dir);
        let enabled = settings.lever.control_enabled;

        // (2) The credential. Unpaired is a normal state, not a failure.
        let stored = store::load(&store::credential_path_in(&credential_dir));

        let should_run = enabled && stored.is_some() && !shutdown.is_cancelled();

        if should_run && !beating {
            // Bind and start beating.
            let server_shutdown = tokio_util::sync::CancellationToken::new();
            match serve(state.clone(), server_shutdown.clone()).await {
                Ok((ep, handle)) => {
                    *endpoint.lock().unwrap_or_else(|p| p.into_inner()) = Some(ep);
                    server_handle = Some(handle);
                    // Tie the server's shutdown to the loop's.
                    let server_shutdown2 = server_shutdown.clone();
                    let loop_shutdown2 = shutdown.clone();
                    tokio::spawn(async move {
                        tokio::select! {
                            _ = loop_shutdown2.cancelled() => server_shutdown2.cancel(),
                            _ = server_shutdown2.cancelled() => {}
                        }
                    });
                    beating = true;
                    debuglog::log("lever remote: presence beat started");
                }
                Err(e) => {
                    debuglog::log(&format!("lever remote: could not bind the LAN server: {e}"));
                }
            }
        } else if !should_run && beating {
            // The gate closed or the app is shutting down: stop the listener,
            // drop the streams (R2 fires), and POST release.
            if let Some(handle) = server_handle.take() {
                handle.abort();
            }
            *endpoint.lock().unwrap_or_else(|p| p.into_inner()) = None;
            beating = false;
            if let Some(stored) = &stored {
                if let Ok(url) = Url::parse(&stored.base_url) {
                    let client = LeverClient::new(url, stored.token.clone());
                    let _ = client.control_release().await;
                }
            }
            debuglog::log("lever remote: presence beat stopped (gate closed or shutdown)");
        }

        // (3) Beat, if running.
        if beating {
            if let Some(stored) = &stored {
                if let Ok(url) = Url::parse(&stored.base_url) {
                    let client = LeverClient::new(url, stored.token.clone());
                    let ep = endpoint.lock().unwrap_or_else(|p| p.into_inner()).clone();
                    if let Some(ep) = ep {
                        let lan_addrs = ep.lan_addrs_payload();
                        debuglog::log(&format!(
                            "lever remote: beat (will=offline, lan_addrs={:?})",
                            lan_addrs
                        ));
                        // The beat carries the will AND the bound endpoint's LAN
                        // hints: lever's `controlBeatRequest` refuses a beat with
                        // no will, and the LAN hints are what let a controller
                        // discover this target's dial addresses. A beat that
                        // fails to land has NO lease behind it, so the error is
                        // logged rather than silently dropped — the next tick
                        // retries.
                        if let Err(e) = client
                            .control_beat(&crate::lever::client::control::ControlBeatRequest {
                                will: "offline".to_string(),
                                lan_addrs,
                            })
                            .await
                        {
                            debuglog::log(&format!("lever remote: beat failed: {e}"));
                        }
                    }
                }
            }
        }

        // (4) Wait one interval, or until shutdown.
        tokio::select! {
            _ = shutdown.cancelled() => break,
            _ = tokio::time::sleep(BEAT_INTERVAL) => {}
        }
    }
    // Shutdown: stop the listener and release.
    if let Some(handle) = server_handle.take() {
        handle.abort();
    }
    *endpoint.lock().unwrap_or_else(|p| p.into_inner()) = None;
    if let Some(stored) = store::load(&store::credential_path_in(&credential_dir)) {
        if let Ok(url) = Url::parse(&stored.base_url) {
            let client = LeverClient::new(url, stored.token.clone());
            let _ = client.control_release().await;
        }
    }
    debuglog::log("lever remote: presence loop shut down");
}
