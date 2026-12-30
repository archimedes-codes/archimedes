//! The HTTP CALLS of the lever edge: one method per route, the `reqwest` builder,
//! the redirect policy, and the status→[`LeverError`] mapping.
//!
//! This sibling OWNS the wire. Every type it names is declared in [`super::types`],
//! which is why nothing here re-states a response shape — a caller reading the
//! taxonomy of a route reads the method's doc here, and a caller reading what a
//! response IS reads [`super::types`]. The route-path constants live here rather
//! than beside the types because a path is only ever a thing this sibling spends,
//! and the pin that guards them
//! (`every_path_constant_has_no_trailing_slash`) sits in [`super::tests`].
//!
//! Split out of the single `lever/client.rs` that carried all three subjects
//! (wire types, HTTP calls, tests) and broke the size ratchet at 1,567 code
//! lines. Pure reorganisation: no signature, no doc and no behaviour moved.
//!
//! # WHY THIS IS NOT `net.rs::safe_fetch`
//!
//! `crates/archimedes-codes-harness-web/src/net.rs` guards a public-internet fetcher
//! against SSRF, and its `is_blocked_ip` refuses `10.0.0.0/8`, `172.16.0.0/12`,
//! `192.168.0.0/16`, `fc00::/7` and `fe80::/10` (`net.rs:16-38`) — which is CORRECT
//! for a public fetcher and WRONG for a lever host, because a deployment on a laptop
//! is `127.0.0.1` or a box on the LAN. That is the design argument, and it is decided
//! on the design rather than on a measurement: `safe_fetch` would refuse the most
//! common lever deployment there is. ⚠ **UNVERIFIED as a measurement — the range set
//! was READ here, not driven against a request, so a revisit should measure it.** So
//! this sibling builds a plain [`reqwest::Client`] instead and a private lever host is
//! reachable by construction.
//!
//! ⚠ TWO `reqwest` VERSIONS RESOLVE IN `Cargo.lock` (0.12.28 and 0.13.5, the latter
//! via `tauri 2.12.2`). `src-tauri/Cargo.toml:196` is
//! `reqwest = { version = "0.12", default-features = false, features = ["rustls-tls",
//! "stream", "json"] }` and that is the line to keep: moving it to 0.13 adds a second
//! copy to the lockfile rather than replacing the first.
//!
//! ⚠ **A bearer token rides a redirect unless redirects are refused**, so [`build_client`]
//! sets [`reqwest::redirect::Policy::none`] — the repo's own precedent for anything
//! holding a credential (`provider_auth/oidc.rs:398-402`, `provider_auth/cli_sso.rs:50-54`,
//! `provider_auth/litellm_oauth.rs:405-409`, and `net.rs:339`, which refuses them because
//! it strips them on cross-origin hops instead). lever never redirects an authenticated
//! route, so refusing them costs nothing and the credential cannot follow a 30x to a
//! host lever did not name.

use reqwest::header::{ETAG, IF_NONE_MATCH, RETRY_AFTER};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Serialize};
use url::Url;

use super::types::{
    CurrentDevice, LeverError, Manifest, NotificationKind, NotificationOutcome, PullPage,
    PushRecord, PushResult, SettingsRead, SettingsWrite, SnapshotCreate, SnapshotPage,
    VaultKeyRead, VaultPut, VaultRead, PAIRING_CODE_LEN, PAIRING_CODE_PREFIX, REQUEST_TIMEOUT,
};

// ── the pairing code's shape check ────────────────────────────────────────────
//
// It lives HERE and not in `types.rs` because its ONE production caller is
// `claim_pairing_code`, three methods below — and not in the `client/tests/` tree
// either, because a `#[cfg(test)]` module cannot be imported by production code
// (`rustc`: "found an item that was configured out"). So this is the seam between
// the client that OWNS calling it and the tree that PINS it: `http.rs` declares it,
// `tests/types.rs` reaches it through `super::http`, and the two pins that read it
// sit beside it rather than behind a `pub` widening.
//
/// Whether `code` is shaped like a minted pairing code. See [`PAIRING_CODE_BODY_LEN`].
pub(super) fn is_pairing_code_shaped(code: &str) -> bool {
    if code.len() != PAIRING_CODE_LEN || !code.starts_with(PAIRING_CODE_PREFIX) {
        return false;
    }
    code[PAIRING_CODE_PREFIX.len()..]
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// ── the route paths ───────────────────────────────────────────────────────────
//
// ⚠ **EVERY ONE OF THESE ENDS IN NO SLASH, AND THAT IS A CORRECTNESS RULE AND NOT A
// STYLE RULE.** lever's `internal/server/routes.go:141-212` measured what the
// trailing form does on this tree's own router, and the answer is not a 404:
// `POST /v1/notifications/` matches no registered pattern, `Find` returns the path
// itself, `routeScopes` has no such key, and `RequireDeviceToken` refuses with
// **503 `{"error":"route scope is not declared"}` TO A PERFECTLY VALID CREDENTIAL.**
// `routeSettings` (`routes.go:303-341`) and `routeSync` (`:359-385`) are FLAT
// patterns for exactly that reason, so the spelling a client sends has to be the
// spelling chi walked.
//
// `tests::every_path_constant_has_no_trailing_slash` is the pin, because a trailing
// slash introduced later is invisible in review and surfaces as a 503 that looks like
// a broken deployment.
pub(super) const PATH_PAIRING_CLAIM: &str = "/v1/pairing/claim";
pub(super) const PATH_DEVICES_CURRENT: &str = "/v1/devices/current";
pub(super) const PATH_SETTINGS: &str = "/v1/settings";
pub(super) const PATH_SYNC_RECORDS: &str = "/v1/sync/records";
pub(super) const PATH_SYNC_MANIFEST: &str = "/v1/sync/manifest";
pub(super) const PATH_SYNC_VAULT: &str = "/v1/sync/vault";
pub(super) const PATH_SYNC_VAULT_KEY: &str = "/v1/sync/vault/key";
/// The snapshot creation route, `POST /v1/sync/snapshots`. FLAT, no trailing slash —
/// the same 503-to-a-valid-credential rule applies as every route above.
pub(super) const PATH_SYNC_SNAPSHOTS: &str = "/v1/sync/snapshots";
/// The snapshot page route's path TEMPLATE, `GET /v1/sync/snapshots/{id}/records`.
/// The `{id}` placeholder is substituted with the snapshot id at request build time —
/// the literal placeholder must never reach the wire.
pub(super) const PATH_SYNC_SNAPSHOT_RECORDS: &str = "/v1/sync/snapshots/{id}/records";
pub(super) const PATH_NOTIFICATIONS: &str = "/v1/notifications";

// ── the control-plane routes ──────────────────────────────────────────────────
//
// These are FLAT paths with NO trailing slash, exactly like the routes above —
// the same 503-to-a-valid-credential rule applies. They live HERE (the sibling
// that owns the wire's route table) rather than in `control.rs` because
// `tests/types.rs`'s `every_path_constant_has_no_trailing_slash` reads them from
// `http`, and a path constant is a thing the WIRE sibling spends, not a thing the
// control sibling declares. The control METHODS that use them live in
// [`super::control`].
pub(super) const PATH_CONTROL_BEAT: &str = "/v1/control/beat";
pub(super) const PATH_CONTROL_RELEASE: &str = "/v1/control/release";
pub(super) const PATH_CONTROL_TARGETS: &str = "/v1/control/targets";
pub(super) const PATH_CONTROL_STREAM: &str = "/v1/control/stream";
pub(super) const PATH_CONTROL_COMMANDS: &str = "/v1/control/commands";
pub(super) const PATH_CONTROL_RECENT_COMMANDS: &str = "/v1/control/commands/recent";

/// The typed edge over lever v1.
///
/// Construct it from a stored credential's two halves
/// ([`crate::lever::store::LeverCredential`]) and call one method per route. Every
/// authenticated method stamps `Authorization: Bearer <token>` and NOTHING else —
/// lever reads no other header and matches the scheme case-insensitively
/// (`internal/auth/pairing.go:362-368`) — and every one of them also stamps
/// `devices.last_used_at`, so **a `GET /v1/settings` is NOT FREE**: there is no
/// read-only request in this API, and a poll loop is a write loop against one column.
#[derive(Clone)]
pub struct LeverClient {
    pub(super) http: Client,
    pub(super) base_url: Url,
    pub(super) token: String,
}

impl LeverClient {
    /// A client for the deployment at `base_url`, authenticated as `token`.
    ///
    /// `base_url` is a [`Url`] and not a `&str` on purpose: it is what makes a
    /// route path APPEND predictably rather than be parsed as a string, and it
    /// preserves a deployment's own path prefix (`https://example.test/lever`).
    pub fn new(base_url: Url, token: String) -> Self {
        Self::with_http_client(build_client(), base_url, token)
    }

    /// A client reusing an existing pooled `reqwest::Client`.
    pub fn with_http_client(http: Client, base_url: Url, token: String) -> Self {
        Self {
            http,
            base_url,
            token,
        }
    }

    /// Build a default pooled `reqwest::Client` with the lever timeout and no-redirect policy.
    pub fn build_default_http_client() -> Client {
        build_client()
    }

    /// This client's base URL, for a caller that has to show where it is pointed.
    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    // ── the claim ─────────────────────────────────────────────────────────────

    /// Claim a pairing code and return the device token it buys — **201**.
    ///
    /// ⚠ **THE CODE IS THE CREDENTIAL, so this is the ONE route with no `&self` and no
    /// bearer header.** There is nothing to authenticate with yet: the token this
    /// returns IS the credential every other method carries, so a [`LeverClient`]
    /// cannot exist before this call. Hence an associated function and not a method.
    ///
    /// ⚠ **DEVIATION FROM THE CARD'S SIGNATURE, AND IT IS ONE ARGUMENT.** The plan
    /// spells it `claim_pairing_code(code: &str)`, which has no way to say WHICH
    /// deployment to claim from: this module holds no global base URL, and the one
    /// that exists is the [`crate::lever::store::LeverCredential::base_url`] a caller
    /// already has in hand. So the deployment is the first parameter.
    ///
    /// The code's SHAPE is checked before anything is posted: [`PAIRING_CODE_PREFIX`]
    /// plus 43 unpadded URL-safe base64 characters, [`PAIRING_CODE_LEN`] in total,
    /// alphabet `A–Z a–z 0–9 - _`. A malformed code cannot be valid, and the claim
    /// limiter is a plain token bucket with a real cost to spending, so spending one
    /// attempt to discover a typo is the expensive way to find it out.
    ///
    /// The taxonomy: **201** `{"token":…}` · **400** [`LeverError::BadRequest`] ·
    /// **409** [`LeverError::PairingCodeConsumed`] (checked BEFORE expiry, because
    /// consumed-and-expired is a replay) · **410** [`LeverError::PairingCodeGone`] ·
    /// **429** [`LeverError::RateLimited`] · **500** [`LeverError::Internal`] ·
    /// **503** [`LeverError::Unavailable`]. **There is no 403 here** — an ownerless
    /// device is discovered on some other route.
    pub async fn claim_pairing_code(base_url: &Url, code: &str) -> Result<String, LeverError> {
        if !is_pairing_code_shaped(code) {
            return Err(LeverError::BadRequest {
                body: String::new(),
            });
        }
        // A plain client, because there is no token to carry and no credential to lose
        // down a redirect. The route is unauthenticated by design; it is also the one
        // route an unauthenticated client can reach.
        let response = build_client()
            .post(join(base_url, PATH_PAIRING_CLAIM))
            .json(&ClaimRequest {
                code: code.to_string(),
            })
            .send()
            .await
            .map_err(LeverError::Transport)?;

        let status = response.status();
        // `Retry-After` is read BEFORE the body consumes the response: a 429 is the
        // one arm on this route whose failure carries a header a caller needs.
        let retry_after = retry_after_seconds(&response);
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::CREATED => {
                let claimed: ClaimResponse =
                    serde_json::from_slice(&body).map_err(|e| malformed("claim", e))?;
                if claimed.token.is_empty() {
                    return Err(LeverError::MalformedBody(
                        "POST /v1/pairing/claim answered 201 with an empty token".into(),
                    ));
                }
                Ok(claimed.token)
            }
            StatusCode::BAD_REQUEST => Err(LeverError::BadRequest { body: message }),
            StatusCode::CONFLICT => Err(LeverError::PairingCodeConsumed { body: message }),
            StatusCode::GONE => Err(LeverError::PairingCodeGone { body: message }),
            StatusCode::TOO_MANY_REQUESTS => Err(LeverError::RateLimited {
                retry_after,
                body: message,
            }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    // ── settings ──────────────────────────────────────────────────────────────

    /// Read the caller's settings document.
    ///
    /// `None` means lever answered **304 Not Modified**: the `If-None-Match` this
    /// caller sent already carried the document's version, so the copy it holds IS the
    /// current one and there is no body to read. A 304 is a SUCCESS, not a failure, and
    /// it is not an error variant because there is nothing wrong to branch on.
    ///
    /// `if_none_match` is `None` for an unconditional read. The spelling rule is
    /// lever's own and it is deliberately NOT a full RFC 9110 §13.2.2 matcher: only a
    /// strong tag equal to the current version counts, `*` does not, and a list does
    /// not (`settings_service.go:284-314`) — an exotic header is IGNORED and answers
    /// 200 with the current document, which is the safe direction to fail, because the
    /// alternative would be a 304 for a document the caller never saw.
    ///
    /// The taxonomy: **200** [`SettingsRead`] · **304** `None` · **401**
    /// [`LeverError::Unauthenticated`] · **403** [`LeverError::Forbidden`] (ownerless) ·
    /// **404** [`LeverError::SettingsMissing`] (never pushed — NOT empty) · **500**
    /// [`LeverError::Internal`] · **503** [`LeverError::Unavailable`]. **No 412 and no
    /// 428 on this route**: the CAS is a write-side rule.
    pub async fn get_settings(
        &self,
        if_none_match: Option<&str>,
    ) -> Result<Option<SettingsRead>, LeverError> {
        let mut builder = self.get(PATH_SETTINGS);
        if let Some(tag) = if_none_match {
            builder = builder.header(IF_NONE_MATCH, tag);
        }
        let response = builder.send().await.map_err(LeverError::Transport)?;

        let status = response.status();
        // The ETag is read BEFORE the body consumes the response, and it is a HEADER:
        // a 304 carries no body and no Content-Type at all (RFC 9110 §8.6), and a 200
        // carries no `etag` key either way.
        let etag = header_string(&response, &ETAG);
        if status == StatusCode::NOT_MODIFIED {
            return Ok(None);
        }
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::OK => {
                let mut read: SettingsRead =
                    serde_json::from_slice(&body).map_err(|e| malformed("settings", e))?;
                read.etag = etag;
                Ok(Some(read))
            }
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::NOT_FOUND => Err(LeverError::SettingsMissing { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    /// Write the caller's settings document under lever's compare-and-swap — **200**.
    ///
    /// ⚠ `if_match` IS REQUIRED AND MUST BE THE **BARE INTEGER**: `"7"`, not `"W/7"`,
    /// not `'"7"'`, not `"7, 8"`, not `"-1"`, not `"*"`. lever accepts a bare integer
    /// or the same integer quoted at BOTH ends and answers a **400** for everything
    /// else, because RFC 9110 §12.3's third option — ignore a malformed `If-Match` —
    /// would turn this into an unconditional write, which is the exact thing the
    /// required-validator rule exists to prevent (`settings_service.go:216-282`).
    /// [`SettingsRead::etag`] hands back the bare spelling. A FIRST push uses `"0"`,
    /// which creates the row at version 1.
    ///
    /// The body must be a JSON OBJECT: `jsonb` would happily store an array or a
    /// scalar and such a document would round-trip forever, so lever refuses one at
    /// the boundary with a 400 and this module sends what it is given rather than
    /// guessing.
    ///
    /// The taxonomy: **200** [`SettingsWrite`] · **400** [`LeverError::BadRequest`] ·
    /// **401** [`LeverError::Unauthenticated`] · **403** [`LeverError::Forbidden`] ·
    /// **412** [`LeverError::SettingsConflict`] (**stale — nothing was written**) ·
    /// **413** [`LeverError::TooLarge`] · **428** [`LeverError::ValidatorRequired`] ·
    /// **500** [`LeverError::Internal`] · **503** [`LeverError::Unavailable`].
    /// **No 409**: lever already spends 409 on credential replay and the error body has
    /// no code field to tell the two apart, which is why a stale write is a 412.
    pub async fn put_settings(
        &self,
        body: &serde_json::Value,
        if_match: &str,
    ) -> Result<SettingsWrite, LeverError> {
        let response = self
            .put(PATH_SETTINGS)
            .header("If-Match", if_match)
            .json(body)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::OK => {
                serde_json::from_slice(&body).map_err(|e| malformed("settings PUT", e))
            }
            StatusCode::BAD_REQUEST => Err(LeverError::BadRequest { body: message }),
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::PRECONDITION_FAILED => Err(LeverError::SettingsConflict { body: message }),
            StatusCode::PAYLOAD_TOO_LARGE => Err(LeverError::TooLarge { body: message }),
            StatusCode::PRECONDITION_REQUIRED => {
                Err(LeverError::ValidatorRequired { body: message })
            }
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    // ── total sync ────────────────────────────────────────────────────────────

    /// Push sealed records — **200**, `{"records":[…]}`.
    ///
    /// Each `payload` is base64-encoded here from the bytes handed in, because the wire
    /// carries the whole sealed blob as a base64 string and the server stores it
    /// VERBATIM: nothing is re-framed on the way through, so a pull hands back byte for
    /// byte what went out.
    ///
    /// The taxonomy: **200** `Vec<[PushResult]>` · **400**
    /// [`LeverError::BadRequest`] — which covers BOTH a malformed body and a body
    /// within 4 MiB carrying more than 4,096 RECORDS, and the status cannot tell those
    /// apart · **401** [`LeverError::Unauthenticated`] · **403**
    /// [`LeverError::Forbidden`] · **413** [`LeverError::TooLarge`] (over 4 MiB) ·
    /// **500** [`LeverError::Internal`] · **503** [`LeverError::Unavailable`].
    /// **No 404, no 412, no 428 and no 429**: a push creates, there is nothing to be
    /// stale against, and the route has no limiter.
    pub async fn push_records(
        &self,
        records: &[PushRecord],
    ) -> Result<Vec<PushResult>, LeverError> {
        let body: Vec<WirePushRecord> = records
            .iter()
            .map(|record| WirePushRecord {
                record_id: record.record_id.clone(),
                payload: base64_encode(&record.payload),
            })
            .collect();
        let response = self
            .post(PATH_SYNC_RECORDS)
            .json(&body)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::OK => {
                let pushed: PushResponse =
                    serde_json::from_slice(&body).map_err(|e| malformed("push", e))?;
                Ok(pushed.records)
            }
            StatusCode::BAD_REQUEST => Err(LeverError::BadRequest { body: message }),
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::PAYLOAD_TOO_LARGE => Err(LeverError::TooLarge { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    /// Pull one page of records from `cursor` — **200**.
    ///
    /// `cursor` is sent EXACTLY AS GIVEN: it is an opaque version echo
    /// ([`PullPage::next_cursor`]), and this module performs no arithmetic on it — no
    /// clamp, no `+ 1`, no floor. lever clamps an out-of-range value on ITS side
    /// (`sync_pull_clamps.go`: the cursor's floor is 0 and `limit_bytes`' is 1, and the
    /// two floors differ on purpose), and pre-clamping here would teach this client to
    /// clamp wrongly against a rule it cannot see.
    ///
    /// The taxonomy: **200** [`PullPage`] · **400** [`LeverError::BadRequest`] (a
    /// non-integer cursor or `limit_bytes`; an out-of-range one is clamped, never
    /// refused) · **401** [`LeverError::Unauthenticated`] · **403**
    /// [`LeverError::Forbidden`] · **500** [`LeverError::Internal`] · **503**
    /// [`LeverError::Unavailable`]. An empty page is a 200 meaning "caught up", never a
    /// 404 — there is no 404 on any of the five sync routes.
    pub async fn pull_records(
        &self,
        cursor: i64,
        limit_bytes: i64,
    ) -> Result<PullPage, LeverError> {
        let response = self
            .get(PATH_SYNC_RECORDS)
            .query(&[("cursor", cursor), ("limit_bytes", limit_bytes)])
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::OK => serde_json::from_slice(&body).map_err(|e| malformed("pull", e)),
            StatusCode::BAD_REQUEST => Err(LeverError::BadRequest { body: message }),
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    // ── the atomic corpus snapshot ────────────────────────────────────────────

    /// Create (or replace) the authenticated owner's atomic corpus snapshot — **200**.
    ///
    /// The route takes NO input: the owner comes from the credential and nowhere else, and
    /// a body sent with the request is ignored. Creation copies one consistent
    /// `REPEATABLE READ` view of the owner's whole visible corpus into snapshot storage and
    /// commits before the response is written, so a client-side cursor-0 replay is never
    /// needed — this route pair is lever's answer to it.
    ///
    /// ⚠ **A 404 HERE MEANS THE DEPLOYMENT LACKS THE ENDPOINT**, not that a snapshot is
    /// missing. chi answers 404 for an unregistered pattern, so a deployment built before
    /// the snapshot API landed is indistinguishable from one where the route was removed.
    /// The client maps it to [`LeverError::SnapshotUnsupported`] so Replace can fail with
    /// actionable upgrade guidance — and NEVER fall back to a live pull.
    ///
    /// The taxonomy: **200** [`SnapshotCreate`] · **401** [`LeverError::Unauthenticated`] ·
    /// **403** [`LeverError::Forbidden`] · **404** [`LeverError::SnapshotUnsupported`] ·
    /// **500** [`LeverError::Internal`] · **503** [`LeverError::Unavailable`].
    pub async fn create_snapshot(&self) -> Result<SnapshotCreate, LeverError> {
        let response = self
            .post(PATH_SYNC_SNAPSHOTS)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::OK => {
                serde_json::from_slice(&body).map_err(|e| malformed("snapshot create", e))
            }
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::NOT_FOUND => Err(LeverError::SnapshotUnsupported { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    /// Read one bounded keyset page of a snapshot — **200**.
    ///
    /// `after_ordinal` is sent EXACTLY AS GIVEN: it is the last ordinal actually returned
    /// by the previous page, used as the next page's exclusive cursor. The initial cursor
    /// is 0. lever filters strictly `ordinal > after_ordinal`, ordered by ordinal, and a
    /// terminal empty page returns the input cursor with `has_more=false`.
    ///
    /// `limit_bytes` is the payload-byte bound the caller asks for. lever bounds each page
    /// by 256 rows AND 8 MiB of payload with one row of over-fetch; a single record larger
    /// than the byte limit is still returned so progress is guaranteed. The client does not
    /// second-guess the server's bound — it passes the value through and validates the
    /// page's metadata on receipt.
    ///
    /// ⚠ **A 404 IS ONE ANSWER FOR UNKNOWN, FOREIGN AND REPLACED** — the store's owner
    /// predicate makes the three indistinguishable. The client maps it to
    /// [`LeverError::SnapshotNotFound`], which the staging layer treats as a replaced
    /// snapshot: discard staging, create a fresh snapshot, and never fall back to a live
    /// pull.
    ///
    /// The taxonomy: **200** [`SnapshotPage`] · **400** [`LeverError::BadRequest`] (a
    /// non-integer or negative cursor; the value is never echoed) · **401**
    /// [`LeverError::Unauthenticated`] · **403** [`LeverError::Forbidden`] · **404**
    /// [`LeverError::SnapshotNotFound`] · **500** [`LeverError::Internal`] · **503**
    /// [`LeverError::Unavailable`].
    pub async fn snapshot_page(
        &self,
        snapshot_id: &str,
        after_ordinal: i64,
        limit_bytes: i64,
    ) -> Result<SnapshotPage, LeverError> {
        let path = PATH_SYNC_SNAPSHOT_RECORDS.replace("{id}", snapshot_id);
        let response = self
            .get(&path)
            .query(&[
                ("after_ordinal", after_ordinal),
                ("limit_bytes", limit_bytes),
            ])
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::OK => {
                serde_json::from_slice(&body).map_err(|e| malformed("snapshot page", e))
            }
            StatusCode::BAD_REQUEST => Err(LeverError::BadRequest { body: message }),
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::NOT_FOUND => Err(LeverError::SnapshotNotFound { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    /// Read the record manifest — **200**. It takes NO input, so there is **no 400** on
    /// this route and no variant for one.
    ///
    /// The taxonomy: **200** [`Manifest`] · **401** [`LeverError::Unauthenticated`] ·
    /// **403** [`LeverError::Forbidden`] · **500** [`LeverError::Internal`] · **503**
    /// [`LeverError::Unavailable`].
    pub async fn manifest(&self) -> Result<Manifest, LeverError> {
        let response = self
            .get(PATH_SYNC_MANIFEST)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::OK => serde_json::from_slice(&body).map_err(|e| malformed("manifest", e)),
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    /// Read the caller's vault-key derivation inputs — **200**.
    ///
    /// ⚠ **A MISS IS A 200 WITH `has_vault_key:false`, NEVER A 404** — so there is no
    /// 404 arm here and no [`LeverError::SettingsMissing`], which is a settings-only
    /// status. The response never carries the wrapped key: the server holds something
    /// it cannot open, and a GET that delivered it would widen that trade silently.
    ///
    /// The taxonomy: **200** [`VaultRead`] · **401** [`LeverError::Unauthenticated`] ·
    /// **403** [`LeverError::Forbidden`] · **500** [`LeverError::Internal`] · **503**
    /// [`LeverError::Unavailable`].
    pub async fn get_vault(&self) -> Result<VaultRead, LeverError> {
        let response = self
            .get(PATH_SYNC_VAULT)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::OK => serde_json::from_slice(&body).map_err(|e| malformed("vault GET", e)),
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    /// Read the wrapped vault key and its KDF inputs for an enrolled owner — **200**.
    ///
    /// This is the delivery half of vault unlock. The response may carry
    /// `wrapped_key`; it is ciphertext and is never logged. A miss remains a 200
    /// with `has_vault_key: false`, matching the metadata route.
    pub async fn get_vault_key(&self) -> Result<VaultKeyRead, LeverError> {
        let response = self
            .get(PATH_SYNC_VAULT_KEY)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::OK => {
                serde_json::from_slice(&body).map_err(|e| malformed("vault key GET", e))
            }
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    /// Write the wrapped recovery key — **204, no body**.
    ///
    /// An empty `kdf_salt` is refused HERE rather than posted: a wrap stored without
    /// its salt is unopenable everywhere and PBKDF2 answers a key for every salt, so
    /// the write would SUCCEED and the failure would land later as "wrong password" on
    /// every device. lever answers that with its own 400 (`syncVaultSaltRequiredMessage`);
    /// not spending the request is strictly better, and the refusal is the same fact.
    ///
    /// The taxonomy: **204** `Ok(())` · **400** [`LeverError::BadRequest`] (four
    /// distinct messages behind this one status — an absent `wrapped_key`, the
    /// required-salt one, a `kdf_version` outside `[1, 32767]`, and a malformed body) ·
    /// **401** [`LeverError::Unauthenticated`] · **403** [`LeverError::Forbidden`] ·
    /// **413** [`LeverError::TooLarge`] (over 64 KiB) · **500**
    /// [`LeverError::Internal`] · **503** [`LeverError::Unavailable`].
    pub async fn put_vault(&self, req: &VaultPut) -> Result<(), LeverError> {
        if req.kdf_salt.is_empty() {
            return Err(LeverError::BadRequest {
                body: String::new(),
            });
        }
        let response = self
            .put(PATH_SYNC_VAULT)
            .json(req)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::NO_CONTENT => Ok(()),
            StatusCode::BAD_REQUEST => Err(LeverError::BadRequest { body: message }),
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::PAYLOAD_TOO_LARGE => Err(LeverError::TooLarge { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    // ── notifications and the device's own row ────────────────────────────────

    /// Ask lever to notify the authenticated device's owner — **202** or **204**.
    ///
    /// ⚠ **202 IS THE SUCCESS AND 204 MEANS NOTHING WAS QUEUED.** See
    /// [`NotificationOutcome`] for the two indistinguishable causes behind the 204 and
    /// for why the only reading that stays true on both paths is the one this enum
    /// gives it. The request body carries ONE key and nothing else: lever runs
    /// `DisallowUnknownFields`, so a `to`, a `subject` or a `session_id` is a 400 —
    /// and a device-composed body under lever's own `From:` would be phishing relay by
    /// construction, which is why the prose is lever's and the kind is the only thing
    /// the device chooses.
    ///
    /// The taxonomy: **202** [`NotificationOutcome::Queued`] (body is the four bytes
    /// `null`) · **204** [`NotificationOutcome::NothingQueued`] · **400**
    /// [`LeverError::BadRequest`] · **401** [`LeverError::Unauthenticated`] · **403**
    /// [`LeverError::Forbidden`] · **413** [`LeverError::TooLarge`] (over 512 bytes) ·
    /// **500** [`LeverError::Internal`] · **502** [`LeverError::NotificationFailed`]
    /// (two bodies, one meaning: nothing went out, retry is safe) · **503**
    /// [`LeverError::Unavailable`].
    pub async fn post_notification(
        &self,
        kind: NotificationKind,
    ) -> Result<NotificationOutcome, LeverError> {
        let response = self
            .post(PATH_NOTIFICATIONS)
            .json(&NotificationRequest {
                kind: kind.as_str().to_string(),
            })
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::ACCEPTED => Ok(NotificationOutcome::Queued),
            StatusCode::NO_CONTENT => Ok(NotificationOutcome::NothingQueued),
            StatusCode::BAD_REQUEST => Err(LeverError::BadRequest { body: message }),
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::FORBIDDEN => Err(LeverError::Forbidden { body: message }),
            StatusCode::PAYLOAD_TOO_LARGE => Err(LeverError::TooLarge { body: message }),
            StatusCode::BAD_GATEWAY => Err(LeverError::NotificationFailed { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    /// Read this device's own row — **200**, exactly four keys since lever `0c02770`.
    ///
    /// The fourth, [`CurrentDevice::owner_id`], is the AAD's user half and the reason a
    /// client that cannot read this route cannot sync; the three that were here before
    /// (`name`, `created_at`, `last_used_at`) are cosmetic beside it.
    ///
    /// The device id comes from lever's request context and never from a URL, so there
    /// is nothing to authorise and **no 403 on this route**. The taxonomy: **200**
    /// [`CurrentDevice`] · **401** [`LeverError::Unauthenticated`] · **500**
    /// [`LeverError::Internal`] · **503** [`LeverError::Unavailable`].
    ///
    /// `DELETE /v1/devices/current` — retiring this device — is deliberately NOT here:
    /// this integration never revokes itself, and a method nobody calls is a method
    /// whose 401/500/503 arms nobody tests.
    pub async fn current_device(&self) -> Result<CurrentDevice, LeverError> {
        let response = self
            .get(PATH_DEVICES_CURRENT)
            .send()
            .await
            .map_err(LeverError::Transport)?;
        let status = response.status();
        let body = read_body(response).await?;
        let message = error_message(&body);

        match status {
            StatusCode::OK => {
                serde_json::from_slice(&body).map_err(|e| malformed("devices/current", e))
            }
            StatusCode::UNAUTHORIZED => Err(LeverError::Unauthenticated { body: message }),
            StatusCode::INTERNAL_SERVER_ERROR => Err(LeverError::Internal { body: message }),
            StatusCode::SERVICE_UNAVAILABLE => Err(LeverError::Unavailable { body: message }),
            other => Err(unexpected(other, message)),
        }
    }

    // ── the three private helpers every authenticated request goes through ────

    /// `GET` on `path` against this client's base URL, carrying the bearer token.
    pub(super) fn get(&self, path: &str) -> RequestBuilder {
        self.authorised(Method::GET, path)
    }

    /// `PUT` on `path`, carrying the bearer token.
    pub(super) fn put(&self, path: &str) -> RequestBuilder {
        self.authorised(Method::PUT, path)
    }

    /// `POST` on `path`, carrying the bearer token.
    pub(super) fn post(&self, path: &str) -> RequestBuilder {
        self.authorised(Method::POST, path)
    }

    /// One authenticated request builder.
    ///
    /// ⚠ `Authorization: Bearer <token>` AND NOTHING ELSE. lever reads no other header
    /// (`internal/auth/pairing.go:362-368`), so a token in a query parameter or a
    /// second header is not merely ignored — it is a token in a URL, and lever's request
    /// logger keeps the path out of the journal precisely so one cannot reach it.
    pub(super) fn authorised(&self, method: Method, path: &str) -> RequestBuilder {
        let url = join(&self.base_url, path);
        let token = format!("Bearer {}", self.token);
        self.http
            .request(method, url)
            .header("Authorization", token)
    }
}

/// A `reqwest::Client` with a timeout and no redirects.
///
/// ⚠ `Policy::none()` is not a hedge: reqwest's DEFAULT is `limited(10)`, and a bearer
/// token rides a redirect, so the default would let a 30x from any host in the chain
/// carry this device's credential somewhere lever did not name. lever never redirects
/// an authenticated route, so refusing them costs nothing. A failed build falls back to
/// `Client::default()` — which has NO timeout, so this is the one line in the module
/// where a silent fallback is worse than a panic, and it is unreachable in practice
/// because the only thing `build` can fail on here is a TLS backend that is not
/// compiled in, which would fail every other client in the process first.
fn build_client() -> Client {
    Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_default()
}

/// The CONNECT timeout for the control plane's streaming client: 15 s.
///
/// A control stream is LONG-LIVED — it stays open for the life of the session and
/// carries frames as they arrive. A TOTAL timeout on it would kill a healthy stream
/// after 30 s, which is exactly the failure the streaming client exists to avoid.
/// So the streaming client carries NO total timeout at all, and the only bound is
/// the CONNECT timeout: 15 s to establish the connection, then the stream is open
/// until lever closes it or the process does.
pub(super) const STREAM_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// A `reqwest::Client` for the control plane's LONG-LIVED stream.
///
/// ⚠ **NO TOTAL TIMEOUT, BY DESIGN.** [`build_client`] carries the 30 s
/// [`REQUEST_TIMEOUT`] because a sync request that never answers would park a loop
/// forever. A control STREAM is the opposite shape: it is SUPPOSED to stay open and
/// carry frames for as long as the session lives. A total timeout on it would kill
/// a healthy stream at 30 s — the exact failure this client exists to prevent. So
/// the only bound here is the CONNECT timeout ([`STREAM_CONNECT_TIMEOUT`]): 15 s to
/// establish the connection, then the stream is open until lever closes it.
///
/// Redirects are refused exactly as in [`build_client`]: a bearer token rides a
/// redirect, and lever never redirects an authenticated route.
pub(super) fn build_streaming_client() -> Client {
    Client::builder()
        .connect_timeout(STREAM_CONNECT_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_default()
}

/// `base` with one route path appended, preserving a base URL's own path prefix.
///
/// `trim_end_matches('/')` on the BASE is what makes a caller-supplied
/// `https://host/lever/` behave like `https://host/lever` — the no-trailing-slash rule
/// is lever's router's, and a base URL is the one place a caller can still get it wrong
/// without editing this file.
pub(super) fn join(base: &Url, path: &str) -> Url {
    let mut url = base.clone();
    url.set_query(None);
    url.set_fragment(None);
    let mut trimmed = url.path().trim_end_matches('/').to_string();
    trimmed.push_str(path);
    url.set_path(&trimmed);
    url
}

/// Read a response body into bytes.
///
/// A body that cannot be read at all is a transport failure and not a malformed body:
/// the status has already been classified by the caller at this point, and a truncated
/// body is the same class of event as a dropped connection.
pub(super) async fn read_body(response: Response) -> Result<Vec<u8>, LeverError> {
    response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(LeverError::Transport)
}

/// The `{"error":"…"}` message of a failure body, or `""` when there is none.
///
/// The result is for [`LeverError::message`] and for a log line, and NOTHING branches
/// on it: lever v1 has no machine-readable code, so the message is prose
/// (`docs/api-v1.md:118-123`).
pub(super) fn error_message(body: &[u8]) -> String {
    serde_json::from_slice::<ErrorBody>(body)
        .map(|parsed| parsed.error)
        .unwrap_or_default()
}

/// `Retry-After` in whole seconds, or `None`.
///
/// lever's `respondRetryAfter` OMITS the header for a zero or an over-cap delay
/// (`respond.go:133-145`), and a refused claim must not tell its client to retry
/// immediately, so a missing header is a legal answer and not a bug.
fn retry_after_seconds(response: &Response) -> Option<u64> {
    response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
}

/// The `ETag` header as a `String`, or `None`.
fn header_string(response: &Response, name: &reqwest::header::HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

/// An unexpected status, carrying the status and whatever message arrived with it.
pub(super) fn unexpected(status: StatusCode, message: String) -> LeverError {
    LeverError::Unexpected(status.as_u16(), message)
}

/// A body that is not the shape the status promises.
pub(super) fn malformed(route: &str, error: serde_json::Error) -> LeverError {
    LeverError::MalformedBody(format!("{route}: {error}"))
}
/// The body of `POST /v1/pairing/claim`. ONE field: the device name is supplied at mint
/// time and a claim cannot override it, so lever refuses an unknown key
/// (`dec.DisallowUnknownFields()`).
#[derive(Debug, Serialize)]
struct ClaimRequest {
    code: String,
}

/// A successful claim's body. ONE key, and the token is shown exactly once: only its
/// SHA-256 hash is stored, so a client that loses it must pair again.
#[derive(Debug, Deserialize)]
struct ClaimResponse {
    token: String,
}

/// One record on the wire, `payload` base64'd.
#[derive(Debug, Serialize)]
struct WirePushRecord {
    record_id: String,
    payload: String,
}

/// A successful push's body: `{"records":[…]}`, in the input's order.
#[derive(Debug, Deserialize)]
struct PushResponse {
    records: Vec<PushResult>,
}

/// The body of `POST /v1/notifications`: ONE key.
#[derive(Debug, Serialize)]
struct NotificationRequest {
    kind: String,
}

/// Every failure body lever sends, the one shape there is (`respond.go:126-131`).
#[derive(Debug, Deserialize)]
struct ErrorBody {
    error: String,
}

/// base64 of a sealed blob, for the push wire's `payload`.
fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
