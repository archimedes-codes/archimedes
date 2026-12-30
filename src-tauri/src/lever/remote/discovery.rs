//! Target discovery and LAN candidate ordering for the remote controller.

use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::lever::client::control::ControlTarget;
use crate::lever::client::http::LeverClient;
use crate::lever::store::{self, LeverCredential};

/// One target the control plane can address, as this controller sees it.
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
pub trait TargetDiscovery: Send + Sync {
    /// List every target the control plane knows about, self filtered out.
    fn list_targets(
        &self,
    ) -> impl std::future::Future<Output = Result<Vec<RemoteTargetSummary>, String>> + Send;
}

struct CachedTargets {
    base_url: String,
    token: String,
    fetched_at: Instant,
    targets: Vec<RemoteTargetSummary>,
}

/// The lever-backed [`TargetDiscovery`].
pub struct LeverTargetDiscovery {
    /// Cached `(base_url, token, device_id)` so re-pairing invalidates automatically.
    own_device_id: Mutex<Option<(String, String, String)>>,
    /// Short-TTL cache of the latest target list so connecting right after opening
    /// the picker avoids a redundant Lever round-trip.
    cached_targets: Mutex<Option<CachedTargets>>,
    /// Shared pooled HTTP client for Lever discovery calls.
    http: reqwest::Client,
    /// The credential dir the discovery reads the token from.
    credential_dir: std::path::PathBuf,
}

impl LeverTargetDiscovery {
    /// A discovery backed by the credential at `credential_dir`.
    pub fn new(credential_dir: std::path::PathBuf) -> Self {
        Self {
            own_device_id: Mutex::new(None),
            cached_targets: Mutex::new(None),
            http: LeverClient::build_default_http_client(),
            credential_dir,
        }
    }

    async fn own_device_id_for(
        &self,
        cred: &LeverCredential,
        client: &LeverClient,
    ) -> Result<String, String> {
        {
            let cached = self.own_device_id.lock().unwrap_or_else(|p| p.into_inner());
            if let Some((base_url, token, id)) = cached.as_ref() {
                if base_url == &cred.base_url && token == &cred.token {
                    return Ok(id.clone());
                }
            }
        }
        let device = client
            .current_device()
            .await
            .map_err(|e| format!("lever: could not read current device: {e}"))?;
        let id = device
            .id
            .ok_or_else(|| "lever: current device answered without an id".to_string())?;
        *self.own_device_id.lock().unwrap_or_else(|p| p.into_inner()) =
            Some((cred.base_url.clone(), cred.token.clone(), id.clone()));
        Ok(id)
    }

    /// Look up one target by device id, reusing a recent discovery snapshot (<10 s)
    /// when available and falling back to a fresh Lever query otherwise.
    pub async fn find_target(&self, device_id: &str) -> Result<RemoteTargetSummary, String> {
        if let Some(cred) = store::load(&store::credential_path_in(&self.credential_dir)) {
            let cached = self
                .cached_targets
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if let Some(entry) = cached.as_ref() {
                if entry.base_url == cred.base_url
                    && entry.token == cred.token
                    && entry.fetched_at.elapsed() < Duration::from_secs(10)
                {
                    if let Some(target) = entry.targets.iter().find(|t| t.device_id == device_id) {
                        return Ok(target.clone());
                    }
                }
            }
        }
        let targets = self.list_targets().await?;
        targets
            .into_iter()
            .find(|t| t.device_id == device_id)
            .ok_or_else(|| format!("remote: target {device_id} not found"))
    }

    /// Invalidate the cached own device id and target list (call after a re-pair).
    pub fn invalidate_cache(&self) {
        *self.own_device_id.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *self
            .cached_targets
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;
    }
}

impl TargetDiscovery for LeverTargetDiscovery {
    async fn list_targets(&self) -> Result<Vec<RemoteTargetSummary>, String> {
        let cred = store::load(&store::credential_path_in(&self.credential_dir))
            .ok_or_else(|| "lever: not paired".to_string())?;
        let url = Url::parse(&cred.base_url).map_err(|e| format!("lever: bad base URL: {e}"))?;
        let client = LeverClient::with_http_client(self.http.clone(), url, cred.token.clone());
        let own_id = self.own_device_id_for(&cred, &client).await?;
        let targets = client
            .control_targets()
            .await
            .map_err(|e| format!("lever: could not list targets: {e}"))?;
        let summaries: Vec<RemoteTargetSummary> = targets
            .into_iter()
            .filter(|t| t.id != own_id)
            .map(summary_from_control_target)
            .collect();
        *self
            .cached_targets
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(CachedTargets {
            base_url: cred.base_url,
            token: cred.token,
            fetched_at: Instant::now(),
            targets: summaries.clone(),
        });
        Ok(summaries)
    }
}

pub(crate) fn summary_from_control_target(t: ControlTarget) -> RemoteTargetSummary {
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

/// Order candidate addresses by preference: RFC1918 IPv4 first, then IPv6 ULA,
/// then link-local (both families), then anything else.
pub(crate) fn order_candidates(addrs: &[String]) -> Vec<String> {
    let mut rfc1918 = Vec::new();
    let mut ula = Vec::new();
    let mut link_local = Vec::new();
    let mut other = Vec::new();
    for addr in addrs {
        let ip_part = if let Some(rest) = addr.strip_prefix('[') {
            match rest.find(']') {
                Some(end) => &rest[..end],
                None => addr.as_str(),
            }
        } else {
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
