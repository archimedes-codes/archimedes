//! The Controller side of the remote-switcher: the ActiveTarget proxy and the
//! SSE-to-TauriSink bridge.
//!
//! This module is the INVERSE of [`super::server`]. The server half lets a
//! controller on the LAN drive THIS device; this half lets THIS device drive a
//! TARGET on the LAN. Three subjects, one file each rule:
//!
//! * [`TargetDiscovery`] — a trait seam for finding targets. The production
//!   impl [`LeverTargetDiscovery`] calls `LeverClient::control_targets` and
//!   filters self using this install's own device id (read from
//!   `GET /v1/devices/current`, cached on startup/pair). A future mDNS impl
//!   slots behind the same trait.
//! * [`RemoteTargetSummary`] — one target the control plane can address:
//!   `device_id`, `name`, `lan_addrs`, `will`, `expires_at`, `is_self`.
//! * [`RemoteController`] / [`ActiveTargetState`] — the pinned HTTPS+SSE client half.
//!   `connect` dials candidate `lan_addrs` in preference order (RFC1918 IPv4 →
//!   IPv6 ULA → link-local), opens `GET /remote/v1/events` on a pinned client with
//!   no total timeout (only a connect timeout), and spawns an SSE reader that validates the installed
//!   device and connection before forwarding frames through
//!   [`TeeEventSink::emit_remote`] DIRECTLY to the inner sink (the `TauriSink`)
//!   — bypassing [`RemoteEventBus`] so a remote frame never comes back as a
//!   local echo. On SSE drop/error the reader emits
//!   `remote-target-disconnected` with `deviceId`/`reason` and marks the state
//!   disconnected. `disconnect` aborts the reader, closes the TCP connection
//!   (triggering the Target's R2 guard), and resets to Local.
//!
//! # WHY DIRECT TO THE SINK AND NOT THE BUS
//!
//! [`RemoteEventBus`] is a LOCAL tap: every frame published to it is this
//! process's own event, echoed back to a local subscriber. A frame that
//! arrives from a TARGET is a REMOTE event — publishing it to the bus would
//! tell every local subscriber "this device emitted it", which is false and
//! would echo the remote frame straight back into the Target's own stream
//! (an infinite loop). The reader therefore calls
//! [`TeeEventSink::emit_remote`], which checks both device and connection IDs
//! under the lifecycle lock before delivering to the current webview.

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::task::JoinHandle;
use url::Url;

use crate::agent::debuglog;
use crate::lever::client::control::ControlTarget;
use crate::lever::client::http::LeverClient;
use crate::lever::remote::events::{RemoteEventFrame, TeeEventSink};
use crate::lever::store::{self, LeverCredential};

/// How long one candidate address gets to accept a connection before the next
/// candidate is tried. Short on purpose: a dead LAN address must not park the
/// connect for the 30 s request timeout.
pub const CANDIDATE_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// The SSE stream's connect timeout. The stream itself carries NO total
/// timeout — it is long-lived by design.
pub const STREAM_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// The event name emitted when the SSE stream drops or errors.
pub const DISCONNECTED_EVENT: &str = "remote-target-disconnected";

/// One target the control plane can address, as this controller sees it.
///
/// Carries everything the connect dial needs (`lan_addrs`) plus the identity
/// fields the presence beat publishes (`will`, `expires_at`). `is_self` marks
/// this install's own row — the discovery filter uses it to drop self before
/// the list reaches the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTargetSummary {
    /// The target's device id on lever.
    pub device_id: String,
    /// The target's human-supplied name.
    pub name: String,
    /// The LAN addresses the target listens on, `ip:port` (IPv6 bracketed).
    pub lan_addrs: Vec<String>,
    /// The target's presence-beat `will` (e.g. `offline`).
    pub will: String,
    /// When the target's presence expires, RFC 3339.
    pub expires_at: String,
    /// Lever's `tls_spki_pin_sha256`, serialized to the renderer as
    /// `tlsSpkiPinSha256` by the enclosing camelCase DTO.
    #[serde(
        default,
        rename = "tlsSpkiPinSha256",
        deserialize_with = "super::super::client::control::deserialize_optional_pin",
        skip_serializing_if = "Option::is_none"
    )]
    pub tls_pin: Option<super::tls_identity::TlsPin>,
    /// Whether this row is THIS install's own device.
    pub is_self: bool,
}

/// The controller's target-discovery seam.
///
/// The production impl is [`LeverTargetDiscovery`]; a future mDNS impl slots
/// behind the same trait. The trait is async because discovery is a network
/// call (`GET /v1/control/targets` + `GET /v1/devices/current`).
pub trait TargetDiscovery: Send + Sync {
    /// List every target the control plane knows about, self filtered out.
    fn list_targets(
        &self,
    ) -> impl std::future::Future<Output = Result<Vec<RemoteTargetSummary>, String>> + Send;
}

/// The lever-backed [`TargetDiscovery`].
///
/// Calls `LeverClient::control_targets` and filters self using this install's
/// own device id, read from `GET /v1/devices/current` and cached on startup /
/// pair. The cache is a [`Mutex`] because the credential (and therefore the
/// device id) can change when the user re-pairs.
pub struct LeverTargetDiscovery {
    /// The cached own device id, `None` until first read.
    own_device_id: Mutex<Option<String>>,
    /// The credential dir the discovery reads the token from.
    credential_dir: std::path::PathBuf,
}

impl LeverTargetDiscovery {
    /// A discovery backed by the credential at `credential_dir`.
    pub fn new(credential_dir: std::path::PathBuf) -> Self {
        Self {
            own_device_id: Mutex::new(None),
            credential_dir,
        }
    }

    /// The own device id, read from `GET /v1/devices/current` on first use and
    /// cached thereafter. `Err` when unpaired or lever is unreachable.
    async fn own_device_id(&self) -> Result<String, String> {
        {
            let cached = self.own_device_id.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(id) = cached.as_ref() {
                return Ok(id.clone());
            }
        }
        let cred = store::load(&store::credential_path_in(&self.credential_dir))
            .ok_or_else(|| "lever: not paired".to_string())?;
        let url = Url::parse(&cred.base_url).map_err(|e| format!("lever: bad base URL: {e}"))?;
        let client = LeverClient::new(url, cred.token);
        let device = client
            .current_device()
            .await
            .map_err(|e| format!("lever: could not read current device: {e}"))?;
        let id = device
            .id
            .ok_or_else(|| "lever: current device answered without an id".to_string())?;
        *self.own_device_id.lock().unwrap_or_else(|p| p.into_inner()) = Some(id.clone());
        Ok(id)
    }

    /// Invalidate the cached own device id (call after a re-pair).
    pub fn invalidate_cache(&self) {
        *self.own_device_id.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

impl TargetDiscovery for LeverTargetDiscovery {
    async fn list_targets(&self) -> Result<Vec<RemoteTargetSummary>, String> {
        let own_id = self.own_device_id().await?;
        let cred = store::load(&store::credential_path_in(&self.credential_dir))
            .ok_or_else(|| "lever: not paired".to_string())?;
        let url = Url::parse(&cred.base_url).map_err(|e| format!("lever: bad base URL: {e}"))?;
        let client = LeverClient::new(url, cred.token);
        let targets = client
            .control_targets()
            .await
            .map_err(|e| format!("lever: could not list targets: {e}"))?;
        Ok(targets
            .into_iter()
            .filter(|t| t.id != own_id)
            .map(summary_from_control_target)
            .collect())
    }
}

/// Build a [`RemoteTargetSummary`] from a lever [`ControlTarget`].
///
/// lever's `controlTargetResponse` carries `id`, `name`, `expires_at`, `will`,
/// and the optional `lan_addrs` LAN hints — every field the summary needs. The
/// name prefers lever's `name` (the device name resolved at the target's last
/// beat) over the legacy `label` alias, and falls back to the id when neither
/// is present. `lan_addrs`, `will` and `expires_at` come straight off the wire;
/// nothing is hardcoded, so a target that declared LAN hints reaches the
/// controller's dial list.
fn summary_from_control_target(t: ControlTarget) -> RemoteTargetSummary {
    RemoteTargetSummary {
        device_id: t.id.clone(),
        name: t.name.or(t.label).unwrap_or_else(|| t.id.clone()),
        lan_addrs: t.lan_addrs,
        will: t.will,
        expires_at: t.expires_at,
        tls_pin: t.tls_pin,
        is_self: false,
    }
}

/// The active-target state: Local or connected to one Remote target.
///
/// Managed as Tauri state (`Arc<ActiveTargetState>`) so every command can
/// read it without an `AppHandle` parameter. The state is a
/// [`Mutex`]-guarded enum; the connected half holds the live
/// [`RemoteController`].
pub enum ActiveTarget {
    /// This device drives its own sessions (the default, and the state every
    /// command falls back to when no remote is connected).
    Local,
    /// This device drives a REMOTE target's sessions through the LAN
    /// controller. Every proxied command forwards to the target.
    ///
    /// Boxed: `RemoteController` carries several `Arc` fields and a `Url`,
    /// which makes the variant ~264 bytes against `Local`'s 0 — clippy's
    /// `large_enum_variant` lint. The box is invisible to callers.
    Remote(Box<RemoteController>),
}

/// The lifecycle state protected by one mutex. `operation` is incremented for
/// every connect/disconnect request, and `connecting` names the operation whose
/// network work is still in flight. A reader that ends during a replacement
/// records its drop instead of emitting an event that could clear the new target.
struct Lifecycle {
    target: ActiveTarget,
    operation: u64,
    connecting: Option<u64>,
    /// Number of controllers ever installed. The legacy device-only
    /// `mark_disconnected` API is valid only for the first one; later readers
    /// must use the connection-id-checked path.
    installed_count: u64,
}

/// The managed state wrapper. Commands take `State<Arc<ActiveTargetState>>`.
///
/// All lifecycle transitions use the same mutex. Connect reserves an operation
/// before discovery/network I/O; installation rechecks that operation while
/// holding the mutex. Thus a disconnect or a newer connect invalidates a late
/// result, and a reader cannot complete between installation and notification.
pub struct ActiveTargetState {
    lifecycle: Mutex<Lifecycle>,
    next_connection: AtomicU64,
}

impl ActiveTargetState {
    /// A fresh state, Local.
    pub fn new() -> Self {
        Self {
            lifecycle: Mutex::new(Lifecycle {
                target: ActiveTarget::Local,
                operation: 0,
                connecting: None,
                installed_count: 0,
            }),
            next_connection: AtomicU64::new(1),
        }
    }

    /// Refuse a local mutation while this device is proxying a Remote target.
    ///
    /// The target's route table intentionally does not mount policy or local
    /// registry writes. Commands call this before touching their local `Db`;
    /// Local returns `Ok(())` and is otherwise unchanged.
    pub fn ensure_local(&self, command: &str) -> Result<(), String> {
        if self.is_remote() {
            return Err(format!(
                "R1/read-only: {command} is not available on a remote target; \
                 disconnect to mutate this device's local data"
            ));
        }
        Ok(())
    }

    /// Whether a remote target is currently connected.
    pub fn is_remote(&self) -> bool {
        matches!(&self.lock().target, ActiveTarget::Remote(_))
    }

    /// Run `emit` only while this state is Local.
    ///
    /// The lock is held across the callback so a target switch cannot occur
    /// between the check and webview delivery. The callback is a best-effort
    /// sink emit and does not re-enter the lifecycle mutex.
    pub fn with_local<T>(&self, emit: impl FnOnce() -> T) -> Option<T> {
        let lifecycle = self.lock();
        matches!(&lifecycle.target, ActiveTarget::Local).then(emit)
    }

    /// Check and emit while holding the lifecycle lock.
    ///
    /// The lock is held across the inner `emit` so a target switch cannot slip
    /// between the identity check and delivery. The sink is best-effort and does
    /// not call back into `ActiveTargetState`, so this does not re-enter the
    /// lifecycle mutex.
    pub fn with_current_connection<T>(
        &self,
        device_id: &str,
        connection_id: u64,
        emit: impl FnOnce() -> T,
    ) -> Option<T> {
        let lifecycle = self.lock();
        let current = match &lifecycle.target {
            ActiveTarget::Remote(controller) => {
                controller.summary.device_id == device_id
                    && controller.connection_id == connection_id
            }
            ActiveTarget::Local => false,
        };
        current.then(emit)
    }

    /// Whether `device_id` and `connection_id` still name the installed target.
    ///
    /// Both parts are checked: device ids can be reused across connections, and
    /// a reader from an older connection must not publish into a newer
    /// workspace even when the user reconnected to the same device.
    pub fn is_current_connection(&self, device_id: &str, connection_id: u64) -> bool {
        self.with_current_connection(device_id, connection_id, || ())
            .is_some()
    }

    /// The connected controller, when Remote. `None` when Local.
    pub fn controller(&self) -> Option<RemoteController> {
        match &self.lock().target {
            ActiveTarget::Local => None,
            ActiveTarget::Remote(c) => Some(c.as_ref().clone()),
        }
    }

    /// The connected target's summary, when Remote.
    pub fn active_summary(&self) -> Option<RemoteTargetSummary> {
        match &self.lock().target {
            ActiveTarget::Local => None,
            ActiveTarget::Remote(c) => Some(c.summary.clone()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Lifecycle> {
        self.lifecycle.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Reserve the next connect operation epoch before discovery/network I/O.
    pub(crate) fn begin_connect(&self) -> u64 {
        let mut lifecycle = self.lock();
        lifecycle.operation += 1;
        let operation = lifecycle.operation;
        lifecycle.connecting = Some(operation);
        operation
    }

    /// Connect to `target`, install its controller, and start its SSE reader.
    ///
    /// Reservation is deliberately eager: this is a regular function returning
    /// a future, so creating the future (without polling it) also invalidates
    /// an earlier disconnect. The async block only performs dialing and
    /// installation; all existing `.connect(...).await` call sites are unchanged.
    pub fn connect(
        self: &Arc<Self>,
        target: RemoteTargetSummary,
        credential: LeverCredential,
        sink: Arc<TeeEventSink>,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send {
        let operation = self.begin_connect();
        let state = self.clone();
        async move {
            state
                .connect_with_operation(target, credential, sink, operation)
                .await
        }
    }

    /// Connect using an epoch reserved before the command's discovery phase.
    pub(crate) async fn connect_with_operation(
        self: &Arc<Self>,
        target: RemoteTargetSummary,
        credential: LeverCredential,
        sink: Arc<TeeEventSink>,
        operation: u64,
    ) -> Result<(), String> {
        let (mut controller, response) =
            match RemoteController::connect(target, credential, sink.clone()).await {
                Ok(connected) => connected,
                Err(error) => {
                    self.connect_failed(operation);
                    return Err(error);
                }
            };
        let connection_id = self.next_connection.fetch_add(1, Ordering::SeqCst);
        controller.connection_id = connection_id;
        let state_weak = Arc::downgrade(self);
        let device_id = controller.summary.device_id.clone();
        let connected = controller.connected.clone();

        let previous = {
            let mut lifecycle = self.lock();
            if lifecycle.operation != operation || lifecycle.connecting != Some(operation) {
                drop(lifecycle);
                controller.shutdown();
                return Err(
                    "remote: connect superseded by disconnect or another connect".to_string(),
                );
            }
            let previous = std::mem::replace(
                &mut lifecycle.target,
                ActiveTarget::Remote(Box::new(controller.clone())),
            );
            lifecycle.installed_count += 1;
            // Spawn while holding the lifecycle mutex. An immediate EOF then
            // either completes this exact connection or observes a newer one.
            let reader_handle = tokio::spawn(read_sse_stream(
                response,
                sink,
                connected,
                device_id,
                connection_id,
                state_weak,
            ));
            *controller.reader.lock().unwrap_or_else(|p| p.into_inner()) = Some(reader_handle);
            lifecycle.connecting = None;
            previous
        };
        if let ActiveTarget::Remote(old) = previous {
            // A successful replacement is an intentional handoff, not a
            // disconnect notification. The renderer treats that event as a
            // request to return to Local, which would clear the new target.
            old.discard_pending_disconnect();
            old.shutdown();
        }
        Ok(())
    }

    /// Resolve a failed or cancelled connect without disturbing a newer
    /// operation. If the previous target's reader ended during this attempt,
    /// its deferred real drop is emitted exactly once and the state returns to
    /// Local. Otherwise the previous target remains installed.
    pub(crate) fn connect_failed(&self, operation: u64) {
        let mut lifecycle = self.lock();
        if lifecycle.operation != operation || lifecycle.connecting != Some(operation) {
            return;
        }
        lifecycle.connecting = None;
        let current = match &lifecycle.target {
            ActiveTarget::Remote(controller) if !controller.connected.load(Ordering::SeqCst) => {
                Some(controller.clone())
            }
            _ => None,
        };
        if let Some(controller) = current {
            if let Some(reason) = controller.take_pending_disconnect() {
                lifecycle.operation += 1;
                lifecycle.target = ActiveTarget::Local;
                controller.shutdown();
                controller.emit_disconnect(&reason);
            }
        }
    }

    /// Disconnect from the remote target, if any, and reset to Local.
    ///
    /// The operation increment invalidates an in-flight connect. Removing the
    /// installed controller, aborting its reader, and emitting its one notice
    /// happen under the lifecycle mutex, so no stale reader can follow them.
    pub fn disconnect(&self) {
        let mut lifecycle = self.lock();
        lifecycle.operation += 1;
        lifecycle.connecting = None;
        let previous = std::mem::replace(&mut lifecycle.target, ActiveTarget::Local);
        if let ActiveTarget::Remote(controller) = previous {
            controller.shutdown();
            controller.emit_disconnect("disconnected by user");
        }
    }

    /// Mark the state disconnected (called by the SSE reader when the stream
    /// drops). The connection id makes a stale reader a no-op.
    ///
    /// The device-only form is retained for compatibility with the original
    /// Rust API. It is safe only while this is the first and only connection
    /// ever installed; after a replacement it is deliberately a no-op because
    /// a stale device id could otherwise clear the newer target.
    pub fn mark_disconnected(&self, device_id: &str, reason: &str) {
        self.mark_disconnected_for(0, device_id, reason);
    }

    /// Mark one particular connection disconnected. `connection_id == 0` is
    /// the compatibility form used by callers that do not have an id.
    fn mark_disconnected_for(&self, connection_id: u64, device_id: &str, reason: &str) {
        let mut lifecycle = self.lock();
        let current = match &lifecycle.target {
            ActiveTarget::Remote(controller)
                if controller.summary.device_id == device_id
                    && ((connection_id == 0 && lifecycle.installed_count == 1)
                        || (connection_id != 0 && controller.connection_id == connection_id)) =>
            {
                controller.clone()
            }
            _ => return,
        };
        if lifecycle.connecting.is_some() {
            // A replacement connect is in flight. Record the real drop on the
            // old controller; successful installation suppresses this stale
            // device event, and a failed connect resolves it exactly once.
            current.record_pending_disconnect(reason);
            return;
        }
        lifecycle.operation += 1;
        lifecycle.connecting = None;
        lifecycle.target = ActiveTarget::Local;
        current.shutdown();
        current.emit_disconnect(reason);
    }
}

impl Default for ActiveTargetState {
    fn default() -> Self {
        Self::new()
    }
}

/// The HTTP+SSE client half: one connection to one target.
///
/// Cloning is cheap (the inner state is an `Arc`). The clone shares the SSE
/// reader handle and the base URL, so `shutdown` on any clone stops the one
/// real connection.
#[derive(Clone)]
pub struct RemoteController {
    /// The target this controller is connected to.
    pub summary: RemoteTargetSummary,
    /// The identity of this installed connection. A reader carries the same
    /// value so it cannot mark a later connection disconnected.
    connection_id: u64,
    /// The base URL the controller dialed (`https://<chosen-addr>`).
    base_url: Url,
    /// The short-request pinned client used by get/post JSON calls.
    client: reqwest::Client,
    /// The long-request pinned client used by the prompt route and other calls
    /// that must not carry a total timeout.
    long_client: reqwest::Client,
    /// The bearer token (this install's own lever token).
    token: String,
    /// The SSE reader task handle. `None` when the stream is not open.
    reader: Arc<Mutex<Option<JoinHandle<()>>>>,
    /// Whether the controller is still connected.
    connected: Arc<AtomicBool>,
    /// The tee sink the SSE reader forwards frames through. Kept so
    /// `disconnect` can emit the disconnect notice through the same
    /// local-only path.
    sink: Arc<TeeEventSink>,
    /// Set by the first disconnect path for this exact connection. This is
    /// what makes natural EOF and explicit disconnect idempotent with each
    /// other, including when their tasks race.
    disconnect_notified: Arc<AtomicBool>,
    /// Natural EOF received while a replacement connect is in flight.
    pending_disconnect: Arc<Mutex<Option<String>>>,
}

/// The raw response from a controller request. The status is retained so a
/// command can map an unknown remote session without parsing error prose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteControllerResponse {
    pub status: reqwest::StatusCode,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteControllerError {
    Transport { message: String },
}

impl RemoteController {
    /// Connect to `target`: dial the candidate `lan_addrs` in preference
    /// order, open `GET /remote/v1/events`, and return the controller plus
    /// the live SSE response (to be handed to the reader spawn).
    ///
    /// The dial tries each candidate with a short per-candidate connect
    /// timeout ([`CANDIDATE_CONNECT_TIMEOUT`]); the first that accepts wins.
    /// The SSE stream itself uses a non-timeout reqwest client (only a connect
    /// timeout), because a total timeout would kill a healthy stream.
    pub async fn connect(
        target: RemoteTargetSummary,
        credential: LeverCredential,
        sink: Arc<TeeEventSink>,
    ) -> Result<(Self, reqwest::Response), String> {
        let pin = target
            .tls_pin
            .clone()
            .ok_or_else(|| "remote: target has no TLS SPKI pin; refusing to connect".to_string())?;
        if !pin.is_supported() {
            return Err("remote: target TLS pin is malformed or unsupported".to_string());
        }
        if target.lan_addrs.is_empty() {
            return Err(format!(
                "remote: target {} has no LAN addresses to dial",
                target.device_id
            ));
        }
        let ordered = order_candidates(&target.lan_addrs);
        let mut last_err = String::new();
        let mut connected_base: Option<Url> = None;
        for addr in &ordered {
            let url = Url::parse(&format!("https://{addr}"))
                .map_err(|e| format!("remote: bad address {addr}: {e}"))?;
            // The probe uses the same pin verifier as every later request. A
            // plaintext peer, wrong key, or bad handshake fails before reqwest
            // can send the Authorization header.
            let probe = super::pinned_client::build_pinned_client(
                pin.clone(),
                CANDIDATE_CONNECT_TIMEOUT,
                Some(CANDIDATE_CONNECT_TIMEOUT),
            )?;
            let probe_url = url
                .join("/remote/v1/spaces")
                .map_err(|e| format!("remote: bad probe URL: {e}"))?;
            match probe
                .get(probe_url)
                .header("Authorization", format!("Bearer {}", credential.token))
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    connected_base = Some(url);
                    break;
                }
                Ok(resp) => {
                    last_err = format!("remote: {addr} answered {}", resp.status());
                }
                Err(e) => {
                    last_err = format!("remote: {addr} unreachable: {e}");
                }
            }
        }
        let base_url = connected_base.ok_or_else(|| {
            format!(
                "remote: no candidate address accepted a connection for target {} ({last_err})",
                target.device_id
            )
        })?;

        // Open the SSE stream on a NON-TIMEOUT client (connect timeout only).
        // Redirects are REFUSED: a bearer token rides a redirect, and reqwest's
        // default (`limited(10)`) would let a 30x from any host in the chain
        // carry this device's credential somewhere the target did not name.
        // lever and the LAN target never redirect an authenticated route, so
        // refusing them costs nothing — the same policy
        // [`crate::lever::client::http::build_streaming_client`] applies.
        let stream_client =
            super::pinned_client::build_pinned_client(pin.clone(), STREAM_CONNECT_TIMEOUT, None)?;
        let events_url = base_url
            .join("/remote/v1/events")
            .map_err(|e| format!("remote: bad events URL: {e}"))?;
        let response = stream_client
            .get(events_url)
            .header("Authorization", format!("Bearer {}", credential.token))
            .send()
            .await
            .map_err(|e| format!("remote: could not open event stream: {e}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "remote: event stream answered {}",
                response.status()
            ));
        }

        let client = super::pinned_client::build_pinned_client(
            pin.clone(),
            CANDIDATE_CONNECT_TIMEOUT,
            Some(Duration::from_secs(30)),
        )?;
        let long_client =
            super::pinned_client::build_pinned_client(pin.clone(), STREAM_CONNECT_TIMEOUT, None)?;
        let controller = Self {
            summary: target,
            connection_id: 0,
            base_url,
            client,
            long_client,
            token: credential.token,
            reader: Arc::new(Mutex::new(None)),
            connected: Arc::new(AtomicBool::new(true)),
            sink,
            disconnect_notified: Arc::new(AtomicBool::new(false)),
            pending_disconnect: Arc::new(Mutex::new(None)),
        };
        Ok((controller, response))
    }

    /// Abort the SSE reader and mark disconnected. Dropping the response
    /// closes the TCP connection, which triggers the Target's R2 guard.
    pub fn shutdown(&self) {
        self.connected.store(false, Ordering::SeqCst);
        if let Some(handle) = self.reader.lock().unwrap_or_else(|p| p.into_inner()).take() {
            handle.abort();
        }
    }

    /// The tee sink, for emitting a disconnect notice through the local-only
    /// path.
    pub fn sink_inner(&self) -> Option<Arc<TeeEventSink>> {
        Some(self.sink.clone())
    }

    /// The base URL this controller dialed.
    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    /// The bearer token this controller carries.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Whether the controller is still connected.
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    /// Record a natural drop that arrived while a replacement connect was in
    /// flight. The connect path either suppresses it or resolves it on failure.
    fn record_pending_disconnect(&self, reason: &str) {
        *self
            .pending_disconnect
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(reason.to_string());
    }

    /// Discard a deferred old-target event after a successful replacement.
    fn discard_pending_disconnect(&self) {
        self.pending_disconnect
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
    }

    /// Take the deferred reason so a failed connect can emit it exactly once.
    fn take_pending_disconnect(&self) -> Option<String> {
        self.pending_disconnect
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }

    /// Emit the notice for a connection that has actually left the active
    /// target. The controller's `disconnect_notified` flag makes repeated
    /// reader/disconnect paths idempotent.
    fn emit_disconnect(&self, reason: &str) {
        if self.disconnect_notified.swap(true, Ordering::SeqCst) {
            return;
        }
        self.sink.emit_local_only(
            DISCONNECTED_EVENT,
            serde_json::json!({
                "deviceId": self.summary.device_id,
                "reason": reason,
            }),
        );
    }

    /// A bounded request that retains the HTTP status and raw body. Used by
    /// execution-directory proxies, which need typed unknown-session errors.
    pub async fn execution_request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<RemoteControllerResponse, RemoteControllerError> {
        let client = super::pinned_client::build_pinned_client(
            self.summary
                .tls_pin
                .clone()
                .ok_or_else(|| RemoteControllerError::Transport {
                    message: "remote: target has no TLS SPKI pin".to_string(),
                })?,
            CANDIDATE_CONNECT_TIMEOUT,
            Some(Duration::from_secs(30)),
        )
        .map_err(|message| RemoteControllerError::Transport { message })?;
        self.request_with_client(&client, method, path, body).await
    }

    /// A long-running request that retains status and body. Git probes may run
    /// repository commands and therefore do not use the finite request bound.
    pub async fn post_json_long_response(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<RemoteControllerResponse, RemoteControllerError> {
        self.request_with_client(&self.long_client, reqwest::Method::POST, path, Some(body))
            .await
    }

    async fn request_with_client(
        &self,
        client: &reqwest::Client,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<RemoteControllerResponse, RemoteControllerError> {
        let url = self
            .base_url
            .join(path)
            .map_err(|error| RemoteControllerError::Transport {
                message: format!("remote: bad path {path}: {error}"),
            })?;
        let mut request = client
            .request(method.clone(), url)
            .header("Authorization", format!("Bearer {}", self.token));
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request
            .send()
            .await
            .map_err(|error| RemoteControllerError::Transport {
                message: format!("remote: {method} {path} failed: {error}"),
            })?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|error| RemoteControllerError::Transport {
                message: format!("remote: {method} {path} body failed: {error}"),
            })?;
        Ok(RemoteControllerResponse { status, body: text })
    }

    /// A GET to a target route, returning the raw JSON body.
    ///
    /// Used by the command proxy for the read routes (`/remote/v1/spaces`,
    /// `/remote/v1/sessions`, `/remote/v1/sessions/recency`,
    /// `/remote/v1/sessions/{id}/history`).
    pub async fn get_json(&self, path: &str) -> Result<Value, String> {
        let url = self
            .base_url
            .join(path)
            .map_err(|e| format!("remote: bad path {path}: {e}"))?;
        let response = self
            .client
            .get(url)
            .header("Authorization", format!("Bearer {}", self.token))
            .send()
            .await
            .map_err(|e| format!("remote: GET {path} failed: {e}"))?;
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|e| format!("remote: GET {path} body failed: {e}"))?;
        if !status.is_success() {
            return Err(format!("remote: GET {path} answered {status}: {body}"));
        }
        serde_json::from_str(&body).map_err(|e| format!("remote: GET {path} bad JSON: {e}"))
    }

    /// A POST to a target route with a JSON body, returning the raw JSON body.
    ///
    /// Used by the command proxy for the write routes (`/remote/v1/sessions/*`,
    /// `/remote/v1/permissions/{id}`, `/remote/v1/interactive/{id}`).
    ///
    /// The 30 s total timeout fits the short routes (start, close, cancel,
    /// permission answers, config). It does NOT fit `/remote/v1/sessions/prompt`:
    /// that route awaits the whole agent turn, which routinely exceeds 30 s
    /// (and a permission question left open for 30 s would otherwise fail the
    /// controller while work is still active on the target). Such routes use
    /// [`post_json_long`](Self::post_json_long), which carries no total
    /// timeout — only the transport's own connect timeout.
    pub async fn post_json(&self, path: &str, body: &Value) -> Result<Value, String> {
        self.post_json_with(&self.client, path, body).await
    }

    /// A POST to a target route that waits for a LONG-RUNNING operation (the
    /// prompt route: the response arrives only when the agent turn ends).
    ///
    /// Deliberately NO total `.timeout()`: a total timeout would kill the
    /// request while the target is still working, leaving the renderer to mark
    /// the turn complete and unlock the composer while the turn is live. The
    /// client keeps reqwest's default connect timeout; the stream/SSE path
    /// ([`connect`]) follows the same no-total-timeout policy for a
    /// long-lived response.
    pub async fn post_json_long(&self, path: &str, body: &Value) -> Result<Value, String> {
        self.post_json_with(&self.long_client, path, body).await
    }

    /// The shared POST body: send `body` as JSON and return the parsed reply.
    async fn post_json_with(
        &self,
        client: &reqwest::Client,
        path: &str,
        body: &Value,
    ) -> Result<Value, String> {
        let url = self
            .base_url
            .join(path)
            .map_err(|e| format!("remote: bad path {path}: {e}"))?;
        let response = client
            .post(url)
            .header("Authorization", format!("Bearer {}", self.token))
            .json(body)
            .send()
            .await
            .map_err(|e| format!("remote: POST {path} failed: {e}"))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| format!("remote: POST {path} body failed: {e}"))?;
        if !status.is_success() {
            return Err(format!("remote: POST {path} answered {status}: {text}"));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|e| format!("remote: POST {path} bad JSON: {e}"))
    }
}

/// Order candidate addresses by preference: RFC1918 IPv4 first, then IPv6 ULA,
/// then link-local (both families), then anything else. The order mirrors the
/// advertisement filter in [`super::lan_addrs`].
fn order_candidates(addrs: &[String]) -> Vec<String> {
    let mut rfc1918 = Vec::new();
    let mut ula = Vec::new();
    let mut link_local = Vec::new();
    let mut other = Vec::new();
    for addr in addrs {
        // Extract the IP part, handling both `ip:port` (IPv4) and
        // `[ipv6]:port` (bracketed IPv6) forms.
        let ip_part = if let Some(rest) = addr.strip_prefix('[') {
            // Bracketed IPv6: `[fd00::1]:8080` → `fd00::1`
            match rest.find(']') {
                Some(end) => &rest[..end],
                None => addr.as_str(),
            }
        } else {
            // IPv4 with port: `192.168.1.1:8080` → `192.168.1.1`
            // (split on the LAST colon, not the first, to be safe)
            match addr.rfind(':') {
                Some(colon) => &addr[..colon],
                None => addr.as_str(),
            }
        };
        let Ok(ip) = ip_part.parse::<IpAddr>() else {
            other.push(addr.clone());
            continue;
        };
        match ip {
            IpAddr::V4(v4) => {
                let o = v4.octets();
                if o[0] == 10
                    || (o[0] == 172 && (16..=31).contains(&o[1]))
                    || (o[0] == 192 && o[1] == 168)
                {
                    rfc1918.push(addr.clone());
                } else if o[0] == 169 && o[1] == 254 {
                    link_local.push(addr.clone());
                } else {
                    other.push(addr.clone());
                }
            }
            IpAddr::V6(v6) => {
                let s = v6.segments();
                if s[0] & 0xfe00 == 0xfc00 {
                    ula.push(addr.clone());
                } else if s[0] & 0xffc0 == 0xfe80 {
                    link_local.push(addr.clone());
                } else {
                    other.push(addr.clone());
                }
            }
        }
    }
    rfc1918.extend(ula);
    rfc1918.extend(link_local);
    rfc1918.extend(other);
    rfc1918
}

/// The maximum bytes buffered for ONE incomplete SSE event before the stream
/// is closed. A well-formed frame is a few hundred bytes at most; a faulty or
/// hostile target that never emits the blank-line delimiter would otherwise
/// grow this buffer for the lifetime of the stream and exhaust memory.
pub const SSE_MAX_EVENT_BYTES: usize = 64 * 1024;

/// Read the SSE stream to the end, forwarding every frame through
/// `emit_local_only`. On drop/error, ask the state to mark this exact
/// connection disconnected. The reader does not emit directly: only the
/// Remote-to-Local transition in `ActiveTargetState` does, so an explicit
/// disconnect and a natural EOF cannot both emit the event.
///
/// BYTES ARE BUFFERED, NOT DECODED PER CHUNK. TCP chunks can end partway
/// through a multi-byte UTF-8 character; decoding each chunk separately with
/// `from_utf8_lossy` would insert replacement characters and corrupt streamed
/// text and paths. The raw bytes accumulate until a complete event (delimited
/// by a blank line) is available, and only THEN is the event decoded. The
/// incomplete-event buffer is capped at [`SSE_MAX_EVENT_BYTES`]: exceeding it
/// closes the stream rather than letting memory grow without bound.
async fn read_sse_stream(
    response: reqwest::Response,
    sink: Arc<TeeEventSink>,
    connected: Arc<AtomicBool>,
    device_id: String,
    connection_id: u64,
    state_weak: std::sync::Weak<ActiveTargetState>,
) {
    use futures_util::StreamExt;

    let mut buffer: Vec<u8> = Vec::new();
    let mut stream = response.bytes_stream();
    let mut reason = String::from("stream ended");
    while let Some(chunk) = stream.next().await {
        match chunk {
            Ok(bytes) => {
                buffer.extend_from_slice(&bytes);
                // Parse complete SSE events (delimited by a blank line).
                // Decode each COMPLETE event only — never a partial chunk.
                while let Some(pos) = find_double_newline(&buffer) {
                    let event_bytes: Vec<u8> = buffer.drain(..pos + 2).collect();
                    let event = String::from_utf8_lossy(&event_bytes[..pos]).into_owned();
                    if let Some(frame) = parse_sse_event(&event) {
                        sink.emit_remote(&device_id, connection_id, &frame.kind, frame.payload);
                    }
                }
                if buffer.len() > SSE_MAX_EVENT_BYTES {
                    reason = format!(
                        "stream error: incomplete event exceeds {SSE_MAX_EVENT_BYTES} bytes"
                    );
                    break;
                }
            }
            Err(e) => {
                reason = format!("stream error: {e}");
                break;
            }
        }
    }
    connected.store(false, Ordering::SeqCst);
    // The state transition owns the one disconnect notice. If this reader is
    // stale (explicit disconnect or a newer connection), the match fails and
    // neither the state nor the event bus is touched.
    if let Some(state) = state_weak.upgrade() {
        state.mark_disconnected_for(connection_id, &device_id, &reason);
    }
    debuglog::log(&format!(
        "lever remote: SSE stream to {device_id} closed ({reason})"
    ));
}

/// Find the first SSE event delimiter (`\n\n`) in a raw byte buffer, returning
/// the byte offset of the delimiter's start. Works on bytes so a delimiter is
/// never split across a multi-byte character boundary.
fn find_double_newline(buffer: &[u8]) -> Option<usize> {
    buffer.windows(2).position(|window| window == b"\n\n")
}

/// Parse one SSE event block into a [`RemoteEventFrame`], if it carries a
/// `data:` line with a JSON frame.
fn parse_sse_event(block: &str) -> Option<RemoteEventFrame> {
    for line in block.lines() {
        if let Some(data) = line.strip_prefix("data:") {
            let data = data.trim();
            if let Ok(frame) = serde_json::from_str::<RemoteEventFrame>(data) {
                return Some(frame);
            }
            // The frame might be wrapped: `{"kind":..., "payload":...}`.
            if let Ok(value) = serde_json::from_str::<Value>(data) {
                if let (Some(kind), Some(payload)) = (value.get("kind"), value.get("payload")) {
                    if let Some(kind) = kind.as_str() {
                        return Some(RemoteEventFrame::new(kind, payload.clone()));
                    }
                }
            }
        }
    }
    None
}

// The test tree is declared here and not in a sibling: a child module may not
// declare a sibling's module, and `controller_tests/tests/mod.rs` is the mirror
// of this production file. `#[cfg(test)]` keeps it out of every non-test build.
#[cfg(test)]
#[path = "controller_tests/tests/mod.rs"]
mod controller_tests;
