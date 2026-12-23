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
//! * [`RemoteController`] / [`ActiveTargetState`] — the HTTP+SSE client half.
//!   `connect` dials candidate `lan_addrs` in preference order (RFC1918 IPv4 →
//!   IPv6 ULA → link-local), opens `GET /remote/v1/events` on a non-timeout
//!   reqwest client, and spawns an SSE reader that forwards every
//!   [`RemoteEventFrame`] through `TeeEventSink::emit_local_only` DIRECTLY to
//!   the inner sink (the `TauriSink`) — bypassing [`RemoteEventBus`] so a
//!   remote frame never comes back as a local echo. On SSE drop/error the
//!   reader emits `remote-target-disconnected` with `deviceId`/`reason` and
//!   marks the state disconnected. `disconnect` aborts the reader, closes the
//!   TCP connection (triggering the Target's R2 guard), and resets to Local.
//!
//! # WHY DIRECT TO THE SINK AND NOT THE BUS
//!
//! [`RemoteEventBus`] is a LOCAL tap: every frame published to it is this
//! process's own event, echoed back to a local subscriber. A frame that
//! arrives from a TARGET is a REMOTE event — publishing it to the bus would
//! tell every local subscriber "this device emitted it", which is false and
//! would echo the remote frame straight back into the Target's own stream
//! (an infinite loop). So the bridge forwards through
//! [`TeeEventSink::emit_local_only`], which reaches the inner sink (the
//! webview) and stops there — no bus echo, no loop.

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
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

/// The managed state wrapper. Commands take `State<Arc<ActiveTargetState>>`.
pub struct ActiveTargetState {
    inner: Mutex<ActiveTarget>,
}

impl ActiveTargetState {
    /// A fresh state, Local.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(ActiveTarget::Local),
        }
    }

    /// Whether a remote target is currently connected.
    pub fn is_remote(&self) -> bool {
        matches!(
            &*self.inner.lock().unwrap_or_else(|p| p.into_inner()),
            ActiveTarget::Remote(_)
        )
    }

    /// The connected controller, when Remote. `None` when Local.
    pub fn controller(&self) -> Option<RemoteController> {
        match &*self.inner.lock().unwrap_or_else(|p| p.into_inner()) {
            ActiveTarget::Local => None,
            ActiveTarget::Remote(c) => Some(c.as_ref().clone()),
        }
    }

    /// The connected target's summary, when Remote.
    pub fn active_summary(&self) -> Option<RemoteTargetSummary> {
        match &*self.inner.lock().unwrap_or_else(|p| p.into_inner()) {
            ActiveTarget::Local => None,
            ActiveTarget::Remote(c) => Some(c.summary.clone()),
        }
    }

    /// Connect to `target`. Dials the candidate addresses, opens the SSE
    /// stream, spawns the reader, and flips the state to Remote.
    ///
    /// Takes `self: &Arc<Self>` so the SSE reader can hold a weak reference
    /// back to the state (to mark it disconnected when the stream drops)
    /// without creating a reference cycle.
    ///
    /// The `sink` MUST be the `TeeEventSink` (managed as `Arc<TeeEventSink>`
    /// by lib.rs) — the SSE bridge needs `emit_local_only`, which is not on
    /// the `EventSink` trait.
    pub async fn connect(
        self: &Arc<Self>,
        target: RemoteTargetSummary,
        credential: LeverCredential,
        sink: Arc<TeeEventSink>,
    ) -> Result<(), String> {
        let (controller, response) =
            RemoteController::connect(target, credential, sink.clone()).await?;
        let state_weak = Arc::downgrade(self);
        let device_id = controller.summary.device_id.clone();
        let connected = controller.connected.clone();
        let reader_handle = tokio::spawn(read_sse_stream(
            response, sink, connected, device_id, state_weak,
        ));
        *controller.reader.lock().unwrap_or_else(|p| p.into_inner()) = Some(reader_handle);
        *self.inner.lock().unwrap_or_else(|p| p.into_inner()) =
            ActiveTarget::Remote(Box::new(controller));
        Ok(())
    }

    /// Disconnect from the remote target, if any, and reset to Local.
    ///
    /// Aborts the SSE reader (which closes the TCP connection, triggering the
    /// Target's R2 guard) and emits a clean disconnect notice.
    pub fn disconnect(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let ActiveTarget::Remote(controller) = &*guard {
            controller.shutdown();
            if let Some(sink) = controller.sink_inner() {
                sink.emit_local_only(
                    DISCONNECTED_EVENT,
                    serde_json::json!({
                        "deviceId": controller.summary.device_id,
                        "reason": "disconnected by user",
                    }),
                );
            }
        }
        *guard = ActiveTarget::Local;
    }

    /// Mark the state disconnected (called by the SSE reader when the stream
    /// drops). Flips Remote → Local and emits the disconnect notice.
    pub fn mark_disconnected(&self, device_id: &str, reason: &str) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let ActiveTarget::Remote(controller) = &*guard {
            if controller.summary.device_id == device_id {
                controller.shutdown();
                if let Some(sink) = controller.sink_inner() {
                    sink.emit_local_only(
                        DISCONNECTED_EVENT,
                        serde_json::json!({
                            "deviceId": device_id,
                            "reason": reason,
                        }),
                    );
                }
                *guard = ActiveTarget::Local;
            }
        }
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
    /// The base URL the controller dialed (`http://<chosen-addr>`).
    base_url: Url,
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
            let url = Url::parse(&format!("http://{addr}"))
                .map_err(|e| format!("remote: bad address {addr}: {e}"))?;
            // Probe with a short-timeout client: a dead candidate must not
            // park the dial.
            let probe = reqwest::Client::builder()
                .connect_timeout(CANDIDATE_CONNECT_TIMEOUT)
                .timeout(CANDIDATE_CONNECT_TIMEOUT)
                .build()
                .map_err(|e| format!("remote: could not build probe client: {e}"))?;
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
        let stream_client = reqwest::Client::builder()
            .connect_timeout(STREAM_CONNECT_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("remote: could not build stream client: {e}"))?;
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

        let controller = Self {
            summary: target,
            base_url,
            token: credential.token,
            reader: Arc::new(Mutex::new(None)),
            connected: Arc::new(AtomicBool::new(true)),
            sink,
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

    /// A GET to a target route, returning the raw JSON body.
    ///
    /// Used by the command proxy for the read routes (`/remote/v1/spaces`,
    /// `/remote/v1/sessions`, `/remote/v1/sessions/recency`,
    /// `/remote/v1/sessions/{id}/history`).
    pub async fn get_json(&self, path: &str) -> Result<Value, String> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("remote: could not build client: {e}"))?;
        let url = self
            .base_url
            .join(path)
            .map_err(|e| format!("remote: bad path {path}: {e}"))?;
        let response = client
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
    pub async fn post_json(&self, path: &str, body: &Value) -> Result<Value, String> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("remote: could not build client: {e}"))?;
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

/// Read the SSE stream to the end, forwarding every frame through
/// `emit_local_only`. On drop/error, emit `remote-target-disconnected` and
/// mark the state disconnected via the weak reference.
async fn read_sse_stream(
    response: reqwest::Response,
    sink: Arc<TeeEventSink>,
    connected: Arc<AtomicBool>,
    device_id: String,
    state_weak: std::sync::Weak<ActiveTargetState>,
) {
    use futures_util::StreamExt;

    let mut buffer = String::new();
    let mut stream = response.bytes_stream();
    let mut reason = String::from("stream ended");
    while let Some(chunk) = stream.next().await {
        match chunk {
            Ok(bytes) => {
                buffer.push_str(&String::from_utf8_lossy(&bytes));
                // Parse complete SSE events (delimited by a blank line).
                while let Some(pos) = buffer.find("\n\n") {
                    let event = buffer[..pos].to_string();
                    buffer = buffer[pos + 2..].to_string();
                    if let Some(frame) = parse_sse_event(&event) {
                        sink.emit_local_only(&frame.kind, frame.payload);
                    }
                }
            }
            Err(e) => {
                reason = format!("stream error: {e}");
                break;
            }
        }
    }
    connected.store(false, Ordering::SeqCst);
    // Emit the disconnect notice through the local-only path (no bus echo).
    sink.emit_local_only(
        DISCONNECTED_EVENT,
        serde_json::json!({
            "deviceId": device_id,
            "reason": reason,
        }),
    );
    // If the state is still held somewhere, mark it disconnected so the
    // command proxy falls back to Local.
    if let Some(state) = state_weak.upgrade() {
        state.mark_disconnected(&device_id, &reason);
    }
    debuglog::log(&format!(
        "lever remote: SSE stream to {device_id} closed ({reason})"
    ));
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
// declare a sibling's module, and `controller_tests.rs` is the mirror of this
// production file. `#[cfg(test)]` keeps it out of every non-test build.
#[cfg(test)]
#[path = "controller_tests.rs"]
mod controller_tests;
