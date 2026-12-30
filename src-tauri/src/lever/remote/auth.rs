//! Same-user bearer verification for the Target LAN server.
//!
//! The controller connects to this device's LAN HTTP server with the Lever
//! device bearer token it already holds. This module decides whether that
//! token belongs to the SAME user as this install's stored credential — and
//! nothing else. It is the only authentication on the LAN surface, and it is
//! fail-closed on every arm:
//!
//! * the token is verified against lever with `GET /v1/devices/current`;
//! * the caller's `owner_id` must be non-empty AND equal to the local
//!   credential's `owner_hint`;
//! * a network error, an empty owner, a mismatched owner, a 401 or a 403 is a
//!   **refusal**, never a degradation;
//! * held streams are re-verified on a 30 s timer, and are terminated the
//!   moment `controlEnabled` becomes false or a revocation is detected.
//!
//! ⚠ **A LAN IP IS NEVER IDENTITY.** [`super::lan_addrs`] enumerates interface
//! addresses so the presence beat can tell a controller WHERE to reach this
//! device; it says nothing about WHO is calling. The only identity the server
//! accepts is the bearer token's owner, verified against lever.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use url::Url;

use crate::lever::client::http::LeverClient;
use crate::lever::client::types::LeverError;
use crate::lever::store::LeverCredential;

/// How long a verified same-user bearer token stays cached for LAN HTTP routes.
/// Matches `STREAM_REVERIFY_INTERVAL` so active LAN P2P requests avoid per-call
/// Lever WAN round-trips while preserving the same 30 s revocation window.
pub const VERIFICATION_CACHE_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
struct CachedVerification {
    owner_id: String,
    expires_at: Instant,
}

/// The outcome of one bearer verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verification {
    /// The token belongs to the same user as the local credential.
    Verified {
        /// The owner id lever reported for the caller's device.
        owner_id: String,
    },
    /// The token was refused, for one of the fail-closed reasons below.
    Refused(Refusal),
}

/// Why a bearer token was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The token is missing or not shaped like `Bearer <token>`.
    MissingToken,
    /// lever could not be reached (DNS, connect, or timeout).
    Transport(String),
    /// lever answered 401 — the credential is missing, malformed, unknown or
    /// revoked. A revoked token and a never-minted one are the same answer.
    Unauthenticated,
    /// lever answered 403 — the device is authenticated but has no owner, so
    /// the resource does not exist for this caller.
    Forbidden,
    /// lever answered a body this client cannot read.
    Malformed(String),
    /// lever answered some other status.
    Unexpected(u16),
    /// The caller's `owner_id` was empty — an ownerless device is a refusal,
    /// never a value to compare.
    EmptyOwner,
    /// The caller's `owner_id` did not match the local credential's
    /// `owner_hint` — a DIFFERENT USER is calling.
    OwnerMismatch,
    /// The local credential's `owner_hint` is itself empty — this install was
    /// paired before lever `0c02770` and must be re-paired before any remote
    /// session can be served.
    LocalOwnerless,
}

/// Verifies one bearer token against lever, same-user only.
///
/// Construct one from the stored credential and call [`Self::verify`] with the
/// `Authorization` header value the controller sent. The verifier holds the
/// local credential's `owner_hint` as the one value a match is allowed to
/// equal, and the deployment URL to verify against.
#[derive(Clone)]
pub struct BearerVerifier {
    /// The lever deployment to verify against.
    base_url: Url,
    /// The stored credential this verifier was built from.
    ///
    /// A verifier constructed for the managed credential directory also keeps
    /// this snapshot: a later load that differs (including an absent or
    /// corrupt file) is a revocation, not a reason to keep authorizing with
    /// the old owner hint.
    stored: LeverCredential,
    /// The managed credential directory, when this verifier belongs to the
    /// production Target server. `None` is the pure/test constructor shape.
    credential_dir: Option<std::path::PathBuf>,
    /// Shared pooled HTTP client for Lever verification calls.
    http: reqwest::Client,
    /// Short-TTL cache of verified tokens (keyed by SHA-256 of the raw token).
    /// Only `Verified` outcomes are cached; refusals are never cached.
    cache: Arc<Mutex<HashMap<[u8; 32], CachedVerification>>>,
}

impl BearerVerifier {
    /// A verifier for a stored credential.
    ///
    /// `None` when the stored base URL is not a valid URL — the same fold
    /// [`crate::lever::sync_loop::SyncLoop::client_for`] makes, so the sync
    /// loop and this verifier can never disagree about whether a credential
    /// is usable.
    pub fn new(stored: &LeverCredential) -> Option<Self> {
        let url = Url::parse(&stored.base_url).ok()?;
        Some(Self {
            base_url: url,
            stored: stored.clone(),
            credential_dir: None,
            http: LeverClient::build_default_http_client(),
            cache: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// The local credential's owner hint this verifier compares against.
    pub fn owner_hint(&self) -> &str {
        &self.stored.owner_hint
    }

    /// Bind this verifier to the managed credential directory.
    ///
    /// Production uses this constructor so a credential replacement is a
    /// revocation at the next verification, not a stale authorization that
    /// survives until the presence loop's next 30 s tick.
    pub fn from_managed(
        stored: &LeverCredential,
        credential_dir: &std::path::Path,
    ) -> Option<Self> {
        let mut verifier = Self::new(stored)?;
        verifier.credential_dir = Some(credential_dir.to_path_buf());
        Some(verifier)
    }

    /// The credential this verifier was built from, or `None` when the
    /// managed file has since changed, disappeared, or become unreadable.
    fn current_stored(&self) -> Option<LeverCredential> {
        match &self.credential_dir {
            Some(dir) => {
                let current =
                    crate::lever::store::load(&crate::lever::store::credential_path_in(dir))?;
                (current == self.stored).then_some(current)
            }
            None => Some(self.stored.clone()),
        }
    }

    /// Whether the managed credential still exactly matches this verifier's
    /// snapshot. A replaced, deleted, or corrupt credential is not current.
    pub(crate) fn is_current(&self) -> bool {
        self.current_stored().is_some()
    }

    /// Verify one `Authorization` header value.
    ///
    /// The header must be `Bearer <token>` (lever matches the scheme
    /// case-insensitively, `internal/auth/pairing.go:362-368`). The token is
    /// presented to lever as a client built FROM THE CALLER'S TOKEN, so
    /// `GET /v1/devices/current` answers for the CALLER's device — not for
    /// this install. lever's response `owner_id` is then compared to the local
    /// `owner_hint`.
    ///
    /// Every failure arm is a [`Verification::Refused`]; there is no arm that
    /// degrades to "allow anyway".
    pub async fn verify(&self, authorization: Option<&str>) -> Verification {
        self.verify_inner(authorization, true).await
    }

    /// Verify one `Authorization` header value directly against lever,
    /// bypassing the short-TTL cache. Used by periodic SSE re-verification so
    /// a revocation is detected on schedule and immediately evicts the cache.
    pub async fn verify_uncached(&self, authorization: Option<&str>) -> Verification {
        self.verify_inner(authorization, false).await
    }

    async fn verify_inner(&self, authorization: Option<&str>, allow_cache: bool) -> Verification {
        // A managed verifier is only valid for the exact credential snapshot it
        // was built from. If re-pairing replaced the file (or revocation removed
        // it), refuse before contacting lever with the old owner hint.
        let Some(stored) = self.current_stored() else {
            return Verification::Refused(Refusal::Unauthenticated);
        };
        let Some(header) = authorization else {
            return Verification::Refused(Refusal::MissingToken);
        };
        let Some(token) = bearer_token(header) else {
            return Verification::Refused(Refusal::MissingToken);
        };
        let token_key: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        if allow_cache {
            let now = Instant::now();
            let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(entry) = cache.get(&token_key) {
                if entry.expires_at > now
                    && !stored.owner_hint.is_empty()
                    && entry.owner_id == stored.owner_hint
                {
                    return Verification::Verified {
                        owner_id: entry.owner_id.clone(),
                    };
                }
            }
        }
        // A client built from the CALLER's token (reusing our pooled HTTP client):
        // this is the only way `GET /v1/devices/current` answers for the caller's
        // device rather than for this install.
        let caller = LeverClient::with_http_client(
            self.http.clone(),
            self.base_url.clone(),
            token.to_string(),
        );
        let outcome = match caller.current_device().await {
            Ok(device) => {
                if device.owner_id.is_empty() {
                    Verification::Refused(Refusal::EmptyOwner)
                } else if stored.owner_hint.is_empty() {
                    Verification::Refused(Refusal::LocalOwnerless)
                } else if device.owner_id != stored.owner_hint {
                    Verification::Refused(Refusal::OwnerMismatch)
                } else {
                    Verification::Verified {
                        owner_id: device.owner_id,
                    }
                }
            }
            Err(LeverError::Transport(e)) => {
                Verification::Refused(Refusal::Transport(e.to_string()))
            }
            Err(LeverError::Unauthenticated { .. }) => {
                Verification::Refused(Refusal::Unauthenticated)
            }
            Err(LeverError::Forbidden { .. }) => Verification::Refused(Refusal::Forbidden),
            Err(LeverError::MalformedBody(e)) => Verification::Refused(Refusal::Malformed(e)),
            Err(LeverError::Unexpected(403, _)) => Verification::Refused(Refusal::Forbidden),
            Err(LeverError::Unexpected(status, _)) => {
                Verification::Refused(Refusal::Unexpected(status))
            }
            Err(_) => Verification::Refused(Refusal::Unexpected(0)),
        };
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        match &outcome {
            Verification::Verified { owner_id } => {
                cache.insert(
                    token_key,
                    CachedVerification {
                        owner_id: owner_id.clone(),
                        expires_at: Instant::now() + VERIFICATION_CACHE_TTL,
                    },
                );
            }
            Verification::Refused(_) => {
                cache.remove(&token_key);
            }
        }
        outcome
    }
}

/// Extract the token from a `Bearer <token>` header value.
///
/// lever matches the scheme case-insensitively and requires exactly one
/// space; anything else — a missing scheme, a query-string token, a second
/// header — is not a credential this server will read.
///
/// `pub(crate)` so the remote module's tests can pin the shape check.
pub(crate) fn bearer_token(header: &str) -> Option<&str> {
    let (scheme, token) = header.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    Some(token)
}
