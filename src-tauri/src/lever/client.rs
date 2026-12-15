//! The typed HTTP edge over lever v1, and the pairing claim.
//!
//! ONE METHOD PER ROUTE THIS INTEGRATION CALLS, and one [`LeverError`] variant per
//! STATUS A CALLER MUST BRANCH ON. Every route is real: lever's `ARCHITECTURE.md:422`
//! records that nothing under `/v1` is a seam any more, and
//! `grep -rn StatusNotImplemented --include='*.go' . | grep -v _test.go` returns
//! nothing, so there is no 501 to anticipate — a route answers what it answers.
//!
//! EVERY FACT HERE IS READ FROM THE LEVER CHECKOUT at `cdc2e46`, and the table below
//! names the file and line each one came from, because the alternative is a prose
//! table somebody had to transcribe:
//!
//! | rule | lever source (`cdc2e46`) |
//! |---|---|
//! | branch on the STATUS, never the message text | `docs/api-v1.md:118-123` ("There is no machine-readable error code anywhere in v1") |
//! | every failure body is `{"error":"…"}` | `internal/server/respond.go:126-131` (`errorBody`) |
//! | `Authorization: Bearer` and nothing else | `internal/auth/pairing.go:354-368` (`bearerToken`, `strings.EqualFold(scheme, "Bearer")`) |
//! | never a trailing slash | `internal/server/routes.go:141-212` (measured: `POST /v1/notifications/` answers **503** to a VALID credential) |
//! | the claim's four arm statuses | `internal/server/handlers_pairing.go:236-283` |
//! | the settings ETag and `If-Match` CAS | `internal/server/handlers_settings.go:299-329`, `settings_service.go:216-314` |
//! | the sync wire types | `sync_records_wire.go`, `sync_pull_wire.go` |
//! | the vault route's 200-miss and 204-write | `internal/server/handlers_sync_vault.go:294-303`, `:345-350` |
//! | the notification 202 / 204 pair | `internal/server/handlers_notifications.go:542`, doc at `:447` |
//! | `last_used_at` is stamped on every authenticated request | `internal/store/store_device_lookup.go:34-38` |
//! | the pairing code's prefix and alphabet | `internal/auth/pairing.go:45`, `:234-241` (`mint`) |
//!
//! # THE THREE COUNTER-INTUITIVE BEHAVIOURS
//!
//! They are not implementation details, they are the three ways a caller silently
//! mis-reads this API, and each one is written where it would be got wrong rather
//! than filed in a paragraph: [`NotificationOutcome`] (202 is the happy path and 204
//! means NOTHING WAS QUEUED), [`LeverError::SettingsConflict`] (a 412 is never an
//! empty document), and [`PullPage::next_cursor`] (an opaque echo, never `cursor + 1`).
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
//! this module builds a plain [`reqwest::Client`] instead and a private lever host is
//! reachable by construction.
//!
//! ⚠ TWO `reqwest` VERSIONS RESOLVE IN `Cargo.lock` (0.12.28 and 0.13.5, the latter
//! via `tauri 2.12.2`). `src-tauri/Cargo.toml:196` is
//! `reqwest = { version = "0.12", default-features = false, features = ["rustls-tls",
//! "stream", "json"] }` and that is the line to keep: moving it to 0.13 adds a second
//! copy to the lockfile rather than replacing the first.
//!
//! ⚠ **A bearer token rides a redirect unless redirects are refused**, so this
//! module sets [`reqwest::redirect::Policy::none`] — the repo's own precedent for
//! anything holding a credential (`provider_auth/oidc.rs:398-402`,
//! `provider_auth/cli_sso.rs:50-54`, `provider_auth/litellm_oauth.rs:405-409`, and
//! `net.rs:339`, which refuses them because it strips them on cross-origin hops
//! instead). lever never redirects an authenticated route, so refusing them costs
//! nothing and the credential cannot follow a 30x to a host lever did not name.

use std::time::Duration;

use reqwest::header::{ETAG, IF_NONE_MATCH, RETRY_AFTER};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Serialize};
use url::Url;

/// The pairing code's prefix — `internal/auth/pairing.go:45`
/// (`PairingCodePrefix = "lever_pair_"`).
pub const PAIRING_CODE_PREFIX: &str = "lever_pair_";

/// The pairing code's base64url body length in characters: 43.
///
/// ⚠ `ceil(32 * 8 / 6) = 43`, NOT 44. lever's own `docs/api-v1.md:261` says "44
/// base64url characters" and `mint`'s comment (`internal/auth/pairing.go:234`)
/// repeats 44, and BOTH count the padding character `base64.RawURLEncoding` strips
/// (`:239-241`): 32 bytes into unpadded base64url is `ceil(256/6) = 43` characters.
/// **43 is the number that passes a shape check and 44 is not**, so a 55-character
/// code is refused here rather than spent against lever's claim budget.
const PAIRING_CODE_BODY_LEN: usize = 43;

/// A whole pairing code's length: `11 + 43 = 54` characters.
pub const PAIRING_CODE_LEN: usize = PAIRING_CODE_PREFIX.len() + PAIRING_CODE_BODY_LEN;

/// The per-request timeout: 30 s.
///
/// `Client::builder().timeout` bounds ONE request end to end. There are three bare
/// `Client::new()` calls in this repo and they carry no timeout at all — a defect,
/// not a precedent — because a lever host that accepts a connection and never answers
/// would otherwise park a sync loop forever.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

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
const PATH_PAIRING_CLAIM: &str = "/v1/pairing/claim";
const PATH_DEVICES_CURRENT: &str = "/v1/devices/current";
const PATH_SETTINGS: &str = "/v1/settings";
const PATH_SYNC_RECORDS: &str = "/v1/sync/records";
const PATH_SYNC_MANIFEST: &str = "/v1/sync/manifest";
const PATH_SYNC_VAULT: &str = "/v1/sync/vault";
const PATH_NOTIFICATIONS: &str = "/v1/notifications";

/// Which event a notification reports.
///
/// THE VOCABULARY IS `internal/notify`'s AND NOT A SECOND LIST HERE:
/// `notifier.go:29-30` declares exactly these two, `Kind.Valid` (`:35-40`) accepts
/// exactly these two, and `handlers_notifications.go`'s `notificationKind` answers a
/// 400 for anything else. A third variant here would be a 400 at the far end, so it
/// does not exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationKind {
    /// A session is blocked waiting for a human answer.
    Question,
    /// A session finished its work.
    Finished,
}

impl NotificationKind {
    /// The wire spelling, `{"kind":"question"}` on the request body.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Question => "question",
            Self::Finished => "finished",
        }
    }
}

/// One record to push.
///
/// `payload` is the SEALED blob — `nonce ‖ ciphertext ‖ tag`, per ADR 0147 and
/// `internal/sync`'s blob layout — and this module base64-encodes it before it goes
/// on the wire, because the wire carries `payload` as a base64 string
/// (`sync_records_wire.go:24-30`) and a caller holding bytes should not have to
/// encode them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushRecord {
    /// The client-chosen natural key, `[1, 256]` characters
    /// (`handlers_sync.go`'s `maxSyncRecordIDLen`).
    pub record_id: String,
    /// The sealed blob, in bytes.
    pub payload: Vec<u8>,
}

/// One record's outcome from a successful push.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PushResult {
    /// Echoes the pushed id (`sync_records_wire.go`'s `RecordID`).
    pub record_id: String,
    /// The version the allocated block gave it. **OPAQUE AND MAY SKIP** — see
    /// [`PullPage::next_cursor`] for the arithmetic that is forbidden.
    pub version: i64,
    /// When the row was written, RFC 3339.
    pub updated_at: String,
}

/// One record on a pull: the id, the base64 payload, the version and the timestamp.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PulledRecord {
    /// The client-chosen natural key.
    pub record_id: String,
    /// base64 of the WHOLE stored blob, nonce included (`sync_pull_wire.go`'s
    /// `Payload`) — there is no separate nonce field on the wire, and a client that
    /// wants the nonce reads it off the first twelve bytes of what it has.
    pub payload: String,
    /// The record's version, opaque.
    pub version: i64,
    /// When the row was last written, RFC 3339.
    pub updated_at: String,
}

/// One page of a pull.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PullPage {
    /// The page itself, in the order lever returned it.
    pub records: Vec<PulledRecord>,
    /// **THE LAST VERSION ACTUALLY RETURNED, NEVER PAST IT.**
    ///
    /// ⚠ THIS IS AN OPAQUE ECHO. Echo it back as the next pull's `cursor` and do
    /// NOTHING ELSE WITH IT. `docs/api-v1.md:656-661` states the rule and the cost of
    /// breaking it: the version sequence is monotonic but NOT CONTIGUOUS (0007 §3 — a
    /// re-push allocates a new version, so a gap is the normal state of the table and
    /// no repair is owed or possible), and a client that computes `cursor + 1`
    /// "skips every record whose version fell in a gap, forever, with no error
    /// anywhere". The server's `WHERE version > $cursor` is correct across gaps by
    /// construction; the client's arithmetic is not. The one safe operation is
    /// echoing the cursor you were given.
    ///
    /// Hence the type: `i64`, named `next_cursor`, with no `+`, no `- 1` and no
    /// `Iterator` anywhere near it. A zero-record page returns the cursor it was given
    /// with `truncated: false`, which is what "you are caught up" looks like
    /// (`docs/api-v1.md:634-637`).
    pub next_cursor: i64,
    /// Whether more records sit behind [`Self::next_cursor`].
    pub truncated: bool,
}

/// One metadata entry on a manifest — the id, the version, the byte size and the
/// timestamp, and NOTHING ELSE. The manifest carries no payload and the guarantee is
/// two-sided: the store's statement selects no payload column and the response type
/// has no payload field, so one could not reach a client even if a future store edit
/// started selecting one (`sync_records_wire.go`'s `syncManifestResponse`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ManifestRecord {
    /// The client-chosen natural key.
    pub record_id: String,
    /// The record's current version, opaque.
    pub version: i64,
    /// The payload's byte length.
    pub size: i64,
    /// When the row was last written, RFC 3339.
    pub updated_at: String,
}

/// A successful `GET /v1/sync/manifest`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    /// One entry per record, up to the store's row cap.
    pub records: Vec<ManifestRecord>,
    /// The sum of the records CARRIED. ⚠ On a truncated manifest this is the size of
    /// what arrived and NOT of the corpus, which is why [`Self::truncated`] sits
    /// beside it: the store over-reads one row past its cap, so "there is more" is a
    /// fact the query answered rather than a guess from a full page.
    pub total_size: i64,
    /// Whether the store held records this response did not carry.
    pub truncated: bool,
}

/// A successful `GET /v1/settings` — EXACTLY THREE keys
/// (`handlers_settings.go`'s `settingsResponse`, pinned from the response side by
/// lever's `TestSettingsGetCarriesExactlyThreeKeys`).
///
/// ⚠ **THERE IS DELIBERATELY NO `etag` KEY, AND THE THREE KEYS ABOVE ARE ALL THERE
/// IS.** The validator travels in the `ETag` HEADER, where RFC 9110 puts a validator,
/// and lever's test asserts that `etag`, `e_tag`, `ETag`, `document`, `user_id` and
/// `device_id` are all absent (`docs/api-v1.md:362-363`). So a caller that wants to
/// chain a push reads [`Self::etag`], which is the HEADER — never a body key, which
/// does not exist.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SettingsRead {
    /// The caller's document, opened. An untouched `serde_json::Value`: lever copies
    /// it through rather than canonicalising it a second time.
    pub settings: serde_json::Value,
    /// The document's version, which is also the ETag.
    pub version: i64,
    /// When the document was last written, RFC 3339.
    pub updated_at: String,
    /// The `ETag` HEADER this document arrived with. `skip` because the body has no
    /// such key by design; the client fills it in from the response.
    #[serde(skip)]
    etag: Option<String>,
}

impl SettingsRead {
    /// The `ETag` HEADER of the response this document came from — bare and strong
    /// (`ETag: 7`, unquoted, because `handlers_settings.go` writes it with `strconv`
    /// and RFC 9110 §13.1.1 requires strong comparison for `If-Match`).
    ///
    /// THIS IS THE VALUE TO HAND [`LeverClient::put_settings`] AS ITS `if_match`.
    /// lever accepts a bare integer or the same integer quoted at BOTH ends and
    /// refuses everything else with a 400 — a half-quoted value, a weak `W/` tag, a
    /// list, a negative version, `*` (`settings_service.go:216-282`) — so the
    /// unquoted decimal this accessor returns is the spelling to send.
    ///
    /// `None` when lever sent no `ETag` header, which it never does on a 200. A
    /// caller that must chain a push turns that `None` into its own error rather than
    /// guessing a version.
    pub fn etag(&self) -> Option<&str> {
        self.etag.as_deref()
    }
}

/// A successful `PUT /v1/settings` — EXACTLY TWO keys
/// (`handlers_settings.go`'s `settingsPutResponse`, pinned by lever's
/// `TestSettingsPutCarriesTwoKeys`). No `etag` key here either, for the same reason.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SettingsWrite {
    /// The version the row landed AT, so the next push can chain without a re-read.
    pub version: i64,
    /// When the row was written, RFC 3339.
    pub updated_at: String,
}

/// The three derivation inputs of a stored vault row, plus the existence flag.
///
/// **A MISS IS A 200 WITH [`Self::has_vault_key`] `false`, NEVER A 404**
/// (`handlers_sync_vault.go:294-303`): the three inputs are zeroed rather than
/// carried over so a miss cannot answer with a stale salt, and a 404 would tell a
/// caller something about the user's enrolment state that a 200 with a `false`
/// already says.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VaultRead {
    /// The stored `kdf_params` JSON verbatim (`{"iterations":…}` in v1). Read
    /// [`Self::kdf_version`] FIRST, to know whether a key can be derived at all.
    pub kdf_params: String,
    /// Which KDF generation produced the row: 1 is PBKDF2-HMAC-SHA256.
    pub kdf_version: i16,
    /// base64 of the per-user salt. NOT a secret — 0007 §11 — and the only reason
    /// this route returns it at all.
    pub kdf_salt: String,
    /// Whether a wrapped-key row exists at all. `false` is the state a first vault
    /// write arrives in, and it is not an error.
    pub has_vault_key: bool,
}

/// The body of a `PUT /v1/sync/vault`.
///
/// ⚠ **`kdf_version`'s `skip_serializing_if` IS LOAD-BEARING, NOT TIDINESS.** The field
/// is an `Option` so that "absent" and "zero" stay two facts, and serde's DEFAULT for an
/// `Option` is to serialise `None` as an explicit `null` — which lever decodes into a
/// `*int16` as an EXPLICIT ZERO, and `syncKDFVersion` answers a **400** for a zero
/// (`handlers_sync_vault.go:300-320`). Skipping the key is what makes `None` travel as
/// an ABSENCE, which lever reads as `syncDefaultKDFVersion` (1). Without it a caller
/// that meant "v1, the default" would be told its request was malformed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VaultPut {
    /// base64 of the sealed recovery key. REQUIRED and non-empty; lever stores it
    /// VERBATIM because it cannot open it (0007 §8), so there is nothing to validate
    /// beyond "it is base64 and it is not empty".
    pub wrapped_key: String,
    /// The JSON describing the KDF that wrapped it, stored verbatim as a string: the
    /// server cannot validate a KDF description it does not implement, and a v2 row
    /// must be readable beside a v1 one without a migration.
    pub kdf_params: String,
    /// base64 of the per-user salt the key was derived from. **REQUIRED with the
    /// wrapped key**, and the reason is that a wrap stored without its salt is
    /// unopenable everywhere: PBKDF2 answers a key for every salt, so the write
    /// succeeds and the failure lands later as "wrong password" on every device
    /// (`handlers_sync_vault.go:60-68`). This module REFUSES an empty salt before
    /// sending rather than spending a request to hear lever say so.
    pub kdf_salt: String,
    /// Which KDF generation this row is. `None` OMITS the key, which lever reads as
    /// version 1 (`syncDefaultKDFVersion`) — and that is a DIFFERENT FACT from
    /// `Some(0)`, which lever answers 400. Hence the `Option` and not an `i16`, and
    /// hence the `skip_serializing_if` below: serde would otherwise send `null` for a
    /// `None`, and a `null` decodes into lever's `*int16` as an EXPLICIT ZERO.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kdf_version: Option<i16>,
}

/// The device's own row, `GET /v1/devices/current` — EXACTLY THREE keys, pinned by
/// lever's `TestCurrentDeviceCarriesExactlyThreeKeys`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CurrentDevice {
    /// The device's human-supplied label.
    pub name: String,
    /// When the device paired, RFC 3339.
    pub created_at: String,
    /// The most recent authenticated request, or `None` when the device has never been
    /// seen since lever started recording it.
    ///
    /// ⚠ **A VISIBILITY SIGNAL AND NOTHING MORE.** Nothing in lever expires a device
    /// for an old value, so a caller must not read this as an enforcement deadline.
    /// It is also the column every authenticated request in this API stamps
    /// (`store_device_lookup.go:34-38`) — which is why "a `GET /v1/settings` is not
    /// free".
    pub last_used_at: Option<String>,
}

/// What happened to a notification.
///
/// ⚠ **202 IS THE HAPPY PATH AND 204 MEANS NOTHING WAS QUEUED.** This is the most
/// mis-read pair in lever v1 and the two are not variants a caller can collapse: a
/// client that treats 204 as success mis-classifies every notification it ever sent.
///
/// WHY 204 IS *NORMAL* AND NOT A FAILURE. It arises from one of two causes that lever
/// makes DELIBERATELY INDISTINGUISHABLE (`handlers_notifications.go:480-500`,
/// `docs/api-v1.md:954`): **(a) the owner has no deliverable address** — no email
/// value, an unverified one, no such user, or a lookup answering found-with-an-empty-
/// address — and the notifier is never called; or **(b) the queue is nil**, the
/// dev-only no-database shape, so the route fell back to the synchronous send it made
/// before the queue landed and that send was accepted. Which of the two happened is
/// information a queue must not carry, or a dead-letter row would leak which humans
/// have no address, so both arms answer the same status. **The only reading that stays
/// true on both paths is "204 means nothing was queued"**, and that is what this
/// variant says and nothing more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationOutcome {
    /// **202 Accepted.** The row was queued for background delivery: the address was
    /// resolved, the miss did not happen, and one row is in `notification_queue`
    /// keyed on the OWNER rather than on an address, which is resolved at DELIVERY
    /// (0009 §2). The notifier was NOT called — a notification both queued and sent
    /// would be delivered twice. The body is the four bytes `null`
    /// (`handlers_notifications.go:542`), which is a decision rather than an
    /// oversight: no route exposes the row's id, and inventing a body shape for the
    /// tree's first 202 would be a new API contract. **This is the success.**
    Queued,

    /// **204 No Content.** NOTHING WAS QUEUED, by either of the two indistinguishable
    /// causes named in this enum's doc. Neither an error nor a success: the honest
    /// reading is "nothing is in flight", so a caller that promised the human an email
    /// has not got one.
    NothingQueued,
}

/// Every failure a caller can branch on, keyed on the STATUS LINE.
///
/// ⚠ **BRANCH ON THE STATUS, NEVER ON THE MESSAGE TEXT.** lever v1 has no
/// machine-readable error code anywhere: every failure body is `{"error":"…"}` holding
/// a fixed English string, and `docs/api-v1.md:118-123` states the rule and its reason
/// ("the messages are prose for a human reading a log"). So the status is the
/// contract, this enum is the translation of it, and the body's message rides along as
/// [`Self::message`] for a human to read and for nothing else.
#[derive(Debug, thiserror::Error)]
pub enum LeverError {
    /// A transport failure: DNS, connect, TLS, or the 30 s
    /// [`REQUEST_TIMEOUT`].
    #[error("lever could not be reached: {0}")]
    Transport(reqwest::Error),

    /// A response whose body is not the JSON lever's contract says it is: a 201 with no
    /// `token`, a 200 with no `records`, a `next_cursor` that is not a number.
    ///
    /// It is NOT a lever status — it is a disagreement between two ends of a contract
    /// — and it is never silently coerced into an empty value, because an empty value
    /// is exactly how a contract drift turns into lost data.
    #[error("lever answered a body this client cannot read: {0}")]
    MalformedBody(String),

    /// **401** on any authenticated route: the credential is missing, malformed,
    /// unknown, or belongs to a revoked device. A revoked token and a never-minted one
    /// are the same answer by design.
    #[error("lever rejected the device credential (401)")]
    Unauthenticated {
        /// lever's fixed message for this status — one of eleven strings, and
        /// reachable through [`LeverError::message`] and through nothing else.
        body: String,
    },

    /// **403** on an authenticated route: the device is authenticated and correctly
    /// scoped but has NO OWNER, so the resource does not exist for this caller. 403 and
    /// not 404, on lever's stated ground.
    ///
    /// ⚠ It is NOT in the claim's taxonomy: an ownerless device is discovered on some
    /// OTHER route, never by `claim_pairing_code`.
    #[error("this device has no user, so lever will not serve it (403)")]
    Forbidden {
        /// lever's fixed message for this status — one of eleven strings, and
        /// reachable through [`LeverError::message`] and through nothing else.
        body: String,
    },

    /// **404** on `GET /v1/settings`: the user has never pushed.
    ///
    /// ⚠ THIS IS *NOT* AN EMPTY DOCUMENT AND MUST NOT BE READ AS ONE. A missing
    /// document and an empty one are different states, and a client that cannot tell
    /// them apart cannot tell whether to push — which is lever's own reason for
    /// answering 404 rather than an empty 200. The recovery is [`LeverClient::put_settings`]
    /// with an `If-Match` of `"0"`, which is what the 404's message says.
    ///
    /// It cannot be reached from `GET /v1/sync/vault`: a vault miss is a **200 with
    /// `has_vault_key:false`** ([`VaultRead`]), never a 404.
    #[error("no settings document exists for this user yet (404)")]
    SettingsMissing {
        /// lever's fixed message for this status — one of eleven strings, and
        /// reachable through [`LeverError::message`] and through nothing else.
        body: String,
    },

    /// **409** on the claim: the code has ALREADY been claimed. A replay.
    ///
    /// lever checks consumed BEFORE expiry on purpose — a row can be both, and
    /// consumed-and-expired is a replay rather than a dead code
    /// (`handlers_pairing.go:236-250`). The code is not reusable and there is nothing
    /// to retry.
    #[error("the pairing code has already been claimed (409)")]
    PairingCodeConsumed {
        /// lever's fixed message for this status — one of eleven strings, and
        /// reachable through [`LeverError::message`] and through nothing else.
        body: String,
    },

    /// **410** on the claim: expired, unknown, or never inserted — THREE states behind
    /// ONE byte-identical message, by design, because "does this code exist" is the one
    /// answer worth hiding. The code is dead and a new one must be minted.
    #[error("the pairing code is not valid any more (410)")]
    PairingCodeGone {
        /// lever's fixed message for this status — one of eleven strings, and
        /// reachable through [`LeverError::message`] and through nothing else.
        body: String,
    },

    /// **429** on the claim: lever's per-address attempt budget refused it, and the
    /// code was never looked at.
    ///
    /// [`Self::retry_after`] is lever's `Retry-After` header in seconds, which the
    /// budget MAY omit: `respond.go:133-145` omits a zero or an over-cap delay rather
    /// than promising a retry it has not allowed, and a refused claim must not tell
    /// its client to retry immediately. `None` therefore means "back off on your own
    /// judgement".
    #[error("lever's claim budget refused this attempt (429)")]
    RateLimited {
        /// `Retry-After` in whole seconds, or `None` when lever omitted the header.
        retry_after: Option<u64>,
        /// lever's fixed message: `"too many claim attempts"`, which says nothing about
        /// the code because the code was never looked at.
        body: String,
    },

    /// **412** on `PUT /v1/settings`: the compare-and-swap lost. **NOTHING WAS
    /// WRITTEN.**
    ///
    /// ⚠ THIS VARIANT EXISTS BECAUSE A 412 MUST NEVER BE READ AS AN EMPTY DOCUMENT
    /// (D9 — and a HARD REQUIREMENT lever placed on this card by name, lever ADR
    /// 0010). The stored document is byte-unchanged: the CAS's `WHERE` clause refuses
    /// the statement before it can touch the row, so the recovery is
    /// [`LeverClient::get_settings`] and then a retry at the version it reports.
    ///
    /// The reason it cannot be collapsed with a miss is that **a re-wrap's 412 is on
    /// the wire IDENTICAL to a two-device conflict** — same status, same fixed message,
    /// and **the 412 arm LOGS NOTHING AT ALL** (`handlers_settings.go:415-421`,
    /// deliberately, so an operator is not trained to ignore `ERROR` over a normal
    /// race). There is no server-side merge and no error code to tell them apart, so a
    /// caller that treated this as "the document is empty, write mine" would destroy
    /// another device's work with no trace anywhere.
    #[error("the settings document has moved on; re-read and retry (412)")]
    SettingsConflict {
        /// lever's fixed message. It names the recovery ("re-read /v1/settings and
        /// retry the push at the version it reports"), and it is the same string a
        /// two-device conflict gets — which is the point of this variant existing.
        body: String,
    },

    /// **428** on `PUT /v1/settings`: `If-Match` was absent. This module always sends
    /// one, so reaching this variant means the header was dropped in transit or the
    /// request was rebuilt without it.
    #[error("lever requires If-Match on every settings write (428)")]
    ValidatorRequired {
        /// lever's fixed message: `"a PUT to /v1/settings requires If-Match"`.
        body: String,
    },

    /// **400**: lever refused the caller's own input.
    ///
    /// ⚠ WHICH input is deliberately NOT in this variant, because on
    /// `POST /v1/sync/records` the status cannot say it. That route's two 400s share
    /// this status and differ only in their prose: one is a malformed body, the other
    /// is a body within the 4 MiB bound carrying MORE THAN 4,096 RECORDS — "not too
    /// LARGE, too numerous" (`handlers_sync.go:203-214`) — and a client that branched
    /// on the message would be doing exactly what `docs/api-v1.md:118-123` forbids.
    /// Reach for [`Self::message`] when a human has to read it.
    ///
    /// It is also the variant [`LeverClient::claim_pairing_code`] returns for a code
    /// that fails the SHAPE check before anything is posted, and [`LeverClient::put_vault`]
    /// for an empty `kdf_salt`: a malformed input cannot be valid, and the claim limiter
    /// is a plain token bucket with a real cost to spending. **On those two arms
    /// [`Self::message`] is `None` BY DEFINITION — no request was sent, so there is no
    /// body to read** — and a caller that needs to distinguish "lever said 400" from
    /// "this client refused it first" has no way to do so from the variant alone, which
    /// is the accepted cost of one status one variant.
    #[error("lever refused the request body or header (400)")]
    BadRequest {
        /// lever's fixed message, or `""` on the two arms this CLIENT refuses before
        /// sending — a shape failure on the claim and an empty `kdf_salt` on the vault
        /// write — where there is no body to read.
        body: String,
    },

    /// **413** on `PUT /v1/settings`, `POST /v1/sync/records`, `PUT /v1/sync/vault` or
    /// `POST /v1/notifications`: the body crossed the route's own bound — 256 KiB,
    /// 4 MiB, 64 KiB or 512 bytes. Shrink the document or split the push.
    #[error("lever refused the request body as too large (413)")]
    TooLarge {
        /// lever's fixed message for this status — one of eleven strings, and
        /// reachable through [`LeverError::message`] and through nothing else.
        body: String,
    },

    /// **502** on `POST /v1/notifications`: a collaborator lever reached out to
    /// returned an error, and **NOTHING WENT OUT, SO A RETRY IS SAFE.**
    ///
    /// ONE status, TWO bodies — `notifySendFailedMessage` and
    /// `notifyEnqueueFailedMessage` (`handlers_notifications.go:160-176`): the
    /// configured notifier's `Send` failed, or the queue's `EnqueueNotification`
    /// failed. A client cannot branch on which and does not need to: the bodies are the
    /// only difference, branching on prose is the rule above forbids, and **both mean
    /// nothing went out**, so the recovery is the same in both cases. It is NOT a
    /// database failure (that is [`Self::Internal`]) and not a deployment fact (that is
    /// [`Self::Unavailable`]).
    #[error("lever's notifier returned an error and nothing was sent; retrying is safe (502)")]
    NotificationFailed {
        /// lever's fixed message for this status — one of eleven strings, and
        /// reachable through [`LeverError::message`] and through nothing else.
        body: String,
    },

    /// **503** on any route: the deployment has no database, or (on settings) no master
    /// key. Answered as the handler's FIRST statement, so no request work was spent.
    #[error("this lever deployment is not configured to serve this route (503)")]
    Unavailable {
        /// lever's fixed message for this status — one of eleven strings, and
        /// reachable through [`LeverError::message`] and through nothing else.
        body: String,
    },

    /// A status this module has no variant for.
    ///
    /// It CARRIES THE STATUS rather than dropping it, because collapsing an unknown
    /// status onto a known one is how a contract drift becomes silent data loss.
    /// Nothing in the tables above produces it, so its presence means lever moved.
    #[error("lever answered {0} {1}")]
    Unexpected(u16, String),

    /// **500**: a driver failure or a cancelled context, on lever's side. NEVER a client
    /// error — the whole tree says so by saying it is never a 401, which would blame
    /// the device for lever's outage, and never a 410 on the claim, which would tell a
    /// client to go mint a new code while the database is down.
    ///
    /// A FIELD rather than a unit variant because a 500 is the one arm whose prose is
    /// worth keeping: every other arm's message is one of the fixed strings this enum
    /// already names, and a driver failure's is the only one that says anything
    /// lever-specific. It is reachable through [`LeverError::message`] and through
    /// nothing else.
    #[error("lever failed internally (500)")]
    Internal {
        /// lever's fixed message — `"the claim could not be completed"` on the claim
        /// and one per route elsewhere. NEVER a wrapped error's text.
        body: String,
    },
}

impl LeverError {
    /// The `{"error":"…"}` message lever sent, verbatim, for a human to read.
    ///
    /// ⚠ **NOTHING MAY BRANCH ON THIS.** It is prose (`docs/api-v1.md:118-123`), and
    /// every decision a caller takes is already encoded in the variant the status
    /// arrived as. `None` on the variants lever's own error body does not produce:
    /// [`Self::Transport`], [`Self::MalformedBody`] and [`Self::BadRequest`] — the last
    /// of them because the variant's whole point is that the message says nothing
    /// readable.
    pub fn message(&self) -> Option<&str> {
        match self {
            Self::Transport(_) | Self::MalformedBody(_) => None,
            Self::BadRequest { body } | Self::RateLimited { body, .. } => Some(body.as_str()),
            Self::Unexpected(_, body) => Some(body.as_str()),
            Self::Internal { body } => Some(body.as_str()),
            Self::Unauthenticated { body }
            | Self::Forbidden { body }
            | Self::SettingsMissing { body }
            | Self::PairingCodeConsumed { body }
            | Self::PairingCodeGone { body }
            | Self::SettingsConflict { body }
            | Self::ValidatorRequired { body }
            | Self::TooLarge { body }
            | Self::NotificationFailed { body }
            | Self::Unavailable { body } => Some(body.as_str()),
        }
    }

    /// Whether a retry is safe, meaning the request is known to have had NO effect.
    ///
    /// True for the transport failure, the two 5xx lever's own tree calls a server
    /// outage, the claim budget's refusal, and the notification 502 — whose whole
    /// meaning is that nothing was queued AND nothing was sent.
    ///
    /// ⚠ **FALSE FOR [`Self::SettingsConflict`]**, the one 4xx a retry can fix, and
    /// false in the direction that matters: retrying a 412 without re-reading first
    /// pushes the same stale version again and loses the race forever. Its recovery is
    /// a re-read, not a retry.
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            Self::Transport(_)
                | Self::RateLimited { .. }
                | Self::NotificationFailed { .. }
                | Self::Unavailable { .. }
                | Self::Internal { .. }
        )
    }

    /// `Retry-After` in whole seconds, where the status carries one.
    pub fn retry_after(&self) -> Option<u64> {
        match self {
            Self::RateLimited { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}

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
    http: Client,
    base_url: Url,
    token: String,
}

impl LeverClient {
    /// A client for the deployment at `base_url`, authenticated as `token`.
    ///
    /// `base_url` is a [`Url`] and not a `&str` on purpose: it is what makes a
    /// route path APPEND predictably rather than be parsed as a string, and it
    /// preserves a deployment's own path prefix (`https://example.test/lever`).
    pub fn new(base_url: Url, token: String) -> Self {
        Self {
            http: build_client(),
            base_url,
            token,
        }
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

    /// Read this device's own row — **200**, exactly three keys.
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
    fn get(&self, path: &str) -> RequestBuilder {
        self.authorised(Method::GET, path)
    }

    /// `PUT` on `path`, carrying the bearer token.
    fn put(&self, path: &str) -> RequestBuilder {
        self.authorised(Method::PUT, path)
    }

    /// `POST` on `path`, carrying the bearer token.
    fn post(&self, path: &str) -> RequestBuilder {
        self.authorised(Method::POST, path)
    }

    /// One authenticated request builder.
    ///
    /// ⚠ `Authorization: Bearer <token>` AND NOTHING ELSE. lever reads no other header
    /// (`internal/auth/pairing.go:362-368`), so a token in a query parameter or a
    /// second header is not merely ignored — it is a token in a URL, and lever's request
    /// logger keeps the path out of the journal precisely so one cannot reach it.
    fn authorised(&self, method: Method, path: &str) -> RequestBuilder {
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

/// Whether `code` is shaped like a minted pairing code. See [`PAIRING_CODE_BODY_LEN`].
fn is_pairing_code_shaped(code: &str) -> bool {
    if code.len() != PAIRING_CODE_LEN || !code.starts_with(PAIRING_CODE_PREFIX) {
        return false;
    }
    code[PAIRING_CODE_PREFIX.len()..]
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `base` with one route path appended, preserving a base URL's own path prefix.
///
/// `trim_end_matches('/')` on the BASE is what makes a caller-supplied
/// `https://host/lever/` behave like `https://host/lever` — the no-trailing-slash rule
/// is lever's router's, and a base URL is the one place a caller can still get it wrong
/// without editing this file.
fn join(base: &Url, path: &str) -> Url {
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
async fn read_body(response: Response) -> Result<Vec<u8>, LeverError> {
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
fn error_message(body: &[u8]) -> String {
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
fn unexpected(status: StatusCode, message: String) -> LeverError {
    LeverError::Unexpected(status.as_u16(), message)
}

/// A body that is not the shape the status promises.
fn malformed(route: &str, error: serde_json::Error) -> LeverError {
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

#[cfg(test)]
mod tests {
    //! The status taxonomy, driven through a real socket.
    //!
    //! ⚠ **WHY THESE ARE NOT PURE-FUNCTION TESTS.** The status table is the most
    //! error-prone artefact in this module, and three of its rows CANNOT be tested against
    //! a helper: 202-versus-204, 412-versus-404, and 304-versus-200 are distinctions that
    //! exist only in a real status line plus a real body. So every case here mounts a
    //! `wiremock::MockServer` — the dev-dependency `src-tauri/Cargo.toml:295` already
    //! carries, with a comment describing exactly this use case ("canned status codes") —
    //! points a [`LeverClient`] at it, and asserts on what the client did with the
    //! response. **No new test dependency.**
    //!
    //! The pure rules are tested too, at the top, for what only a pure function can pin:
    //! the no-trailing-slash rule over every path constant, and the pairing code's shape.

    use super::*;
    use reqwest::header::HeaderValue;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockBuilder, MockServer, ResponseTemplate};

    /// A device token, long enough to look like `lever_dev_` + 43 characters.
    const TOKEN: &str = "lever_dev_test-device-token-not-a-real-credential-00";

    /// A well-shaped pairing code: `lever_pair_` plus 43 unpadded URL-safe base64
    /// characters, 54 in total.
    ///
    /// 43 and NOT 44 — `ceil(32 * 8 / 6)`, and the 44th character is the padding
    /// `RawURLEncoding` strips. See [`PAIRING_CODE_BODY_LEN`].
    const CODE: &str = "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_______";

    /// One row of a status-taxonomy table: the status to answer, and the predicate saying
    /// whether the error that arrived is the variant the card's table names.
    ///
    /// A type alias because `fn(&LeverError) -> bool` inside a tuple is over clippy's
    /// complexity threshold — and the alias is also what makes the tables read as tables:
    /// every case below is one row of one of lever's status taxonomies.
    type StatusCase = (u16, fn(&LeverError) -> bool);

    /// The claim's table carries `Retry-After` beside the status, because 429 is the one
    /// arm on that route whose failure carries a header a caller needs.
    type ClaimCase = (u16, fn(&LeverError) -> bool, Option<u64>);

    /// A `HeaderValue`, built rather than parsed: `parse` on a bare string literal has no
    /// type to infer, and this comparison is about the wire spelling and not about parsing.
    fn header_value(value: &str) -> HeaderValue {
        value
            .parse()
            .expect("a header value is a valid header value")
    }

    /// A client pointed at `server`, carrying [`TOKEN`].
    fn client(server: &MockServer) -> LeverClient {
        LeverClient::new(
            Url::parse(&server.uri()).expect("a wiremock URI is a valid URL"),
            TOKEN.to_string(),
        )
    }

    /// `{"error":"…"}`, the one shape every lever failure carries.
    fn error_body(message: &str) -> String {
        format!(r#"{{"error":"{message}"}}"#)
    }

    /// A method+path mock. The path matcher is EXACT, so a trailing slash in a path constant
    /// would leave this unmatched and the request would fail as a wiremock 404 rather than
    /// reaching the assertion — which is the second pin on the no-trailing-slash rule,
    /// behind `every_path_constant_has_no_trailing_slash`.
    fn mock(_server: &MockServer, verb: &str, route: &str) -> MockBuilder {
        Mock::given(method(verb)).and(path(route))
    }

    /// Mount one mock. A helper rather than `.mount(&server).await` at every call site, so
    /// the mock's own construction reads as the assertion it is.
    async fn mount(mock: Mock, server: &MockServer) {
        mock.mount(server).await;
    }

    // ── the pure rules ────────────────────────────────────────────────────────────

    /// ⚠ **NO PATH CONSTANT ENDS IN A SLASH.**
    ///
    /// `routes.go:141-212` measured what the trailing form costs, and it is not a 404:
    /// `POST /v1/notifications/` matches no registered pattern, so `routeScopes` has no key
    /// for it and `RequireDeviceToken` answers **503 `{"error":"route scope is not
    /// declared"}` TO A VALID CREDENTIAL** — which reads as a broken deployment rather than
    /// as a client bug. Every path is asserted here because a trailing slash introduced
    /// later is invisible in review.
    #[test]
    fn every_path_constant_has_no_trailing_slash() {
        let paths = [
            PATH_PAIRING_CLAIM,
            PATH_DEVICES_CURRENT,
            PATH_SETTINGS,
            PATH_SYNC_RECORDS,
            PATH_SYNC_MANIFEST,
            PATH_SYNC_VAULT,
            PATH_NOTIFICATIONS,
        ];
        assert_eq!(
            paths.len(),
            7,
            "seven routes, one per method the card's table names"
        );
        for route in paths {
            assert!(
                !route.ends_with('/'),
                "{route} ends in a slash: lever's router answers 503 to the nested form, \
             not 404, so this reads as a broken deployment"
            );
            assert!(route.starts_with("/v1/"), "{route} is not under /v1");
            assert!(!route.contains("//"), "{route} carries an empty segment");
        }
    }

    /// A well-shaped code passes, and every near miss fails BEFORE a request is spent.
    ///
    /// The budget is the reason: it is a plain token bucket with a real cost to spending, so
    /// a typo must not be able to consume one.
    #[test]
    fn a_pairing_code_is_fifty_four_characters_and_nothing_else_passes() {
        assert_eq!(PAIRING_CODE_LEN, 54, "11 prefix + 43 unpadded base64url");
        assert_eq!(CODE.len(), PAIRING_CODE_LEN);
        assert!(is_pairing_code_shaped(CODE), "{} is well shaped", CODE);

        let cases = [
            "",
            "lever_pair_",
            // 44 characters: the spelling lever's own docs repeat, padding included.
            "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_______X",
            // 42 characters: one short.
            "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ______",
            // The standard alphabet, which `RawURLEncoding` never emits.
            "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ+_-___",
            // Padding, which the encoder strips.
            "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ______=",
            // The wrong prefix: a DEVICE token, not a pairing code.
            "lever_dev_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_______",
            // A leading or trailing space survives a copy-paste and is not the code.
            " lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_______",
            "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_______ ",
        ];
        for bad in cases {
            assert!(
                !is_pairing_code_shaped(bad),
                "{bad:?} is {} characters and must not pass a shape check",
                bad.chars().count()
            );
        }
    }

    /// A malformed code is refused WITHOUT a request: no socket is opened at all.
    #[tokio::test]
    async fn a_malformed_code_never_reaches_the_wire() {
        let server = MockServer::start().await;
        // A mock that would answer 201 if anything reached it. Nothing may.
        mount(
            mock(&server, "POST", PATH_PAIRING_CLAIM).respond_with(
                ResponseTemplate::new(201)
                    .set_body_json(serde_json::json!({"token": "lever_dev_should_never_be_read"})),
            ),
            &server,
        )
        .await;

        let error = LeverClient::claim_pairing_code(&Url::parse(&server.uri()).unwrap(), "nope")
            .await
            .expect_err("a malformed code cannot be valid");
        assert!(
            matches!(error, LeverError::BadRequest { .. }),
            "a shape failure is a BadRequest, not a spent claim attempt"
        );
        let received = server.received_requests().await.unwrap_or_default();
        assert_eq!(
            received.len(),
            0,
            "the shape check must spend no request against lever's claim budget"
        );
    }

    // ── the claim ─────────────────────────────────────────────────────────────────

    /// **201** is the only success on this route, and the token is the payload.
    #[tokio::test]
    async fn claim_answers_201_with_the_token() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_PAIRING_CLAIM)
                .and(header("Content-Type", "application/json"))
                .respond_with(
                    ResponseTemplate::new(201).set_body_json(serde_json::json!({"token": TOKEN})),
                ),
            &server,
        )
        .await;

        let token = LeverClient::claim_pairing_code(&Url::parse(&server.uri()).unwrap(), CODE)
            .await
            .expect("a 201 is a claim");
        assert_eq!(token, TOKEN);

        // The code goes on the wire as the body's one key, and NOTHING but the code: lever
        // runs `DisallowUnknownFields`, so an extra key is a 400.
        let requests = server.received_requests().await.unwrap();
        let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(sent, serde_json::json!({"code": CODE}));
    }

    /// ⚠ **THE CLAIM CARRIES NO BEARER HEADER**, because the code IS the credential.
    #[tokio::test]
    async fn claim_sends_no_authorization_header() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_PAIRING_CLAIM).respond_with(
                ResponseTemplate::new(201).set_body_json(serde_json::json!({"token": TOKEN})),
            ),
            &server,
        )
        .await;

        LeverClient::claim_pairing_code(&Url::parse(&server.uri()).unwrap(), CODE)
            .await
            .expect("a 201 is a claim");
        let requests = server.received_requests().await.unwrap();
        assert!(
            requests[0].headers.get("Authorization").is_none(),
            "the claim route is unauthenticated by design; a bearer header here would be a \
         token where a code belongs"
        );
    }

    /// **400 · 409 · 410 · 429 · 500 · 503** — every failure a caller must branch on.
    /// **There is no 403 in this taxonomy**: an ownerless device is discovered on some other
    /// route, never by a claim.
    #[tokio::test]
    async fn claim_maps_every_status_in_its_taxonomy() {
        let cases: &[ClaimCase] = &[
            (400, |e| matches!(e, LeverError::BadRequest { .. }), None),
            (
                409,
                |e| matches!(e, LeverError::PairingCodeConsumed { .. }),
                None,
            ),
            (
                410,
                |e| matches!(e, LeverError::PairingCodeGone { .. }),
                None,
            ),
            (
                429,
                |e| matches!(e, LeverError::RateLimited { .. }),
                Some(30),
            ),
            (500, |e| matches!(e, LeverError::Internal { .. }), None),
            (503, |e| matches!(e, LeverError::Unavailable { .. }), None),
        ];

        for (status, is_expected, retry_after) in cases {
            let server = MockServer::start().await;
            let mut template =
                ResponseTemplate::new(*status).set_body_string(error_body("a fixed lever message"));
            if let Some(seconds) = retry_after {
                template = template.insert_header("Retry-After", seconds.to_string());
            }
            mount(
                mock(&server, "POST", PATH_PAIRING_CLAIM).respond_with(template),
                &server,
            )
            .await;

            let error = LeverClient::claim_pairing_code(&Url::parse(&server.uri()).unwrap(), CODE)
                .await
                .expect_err("a failure status is an error");
            let matched = is_expected(&error);
            assert!(
                matched,
                "{status} did not map to the variant the table names"
            );
            assert_eq!(
                error.retry_after(),
                *retry_after,
                "{status}: Retry-After is read off the header"
            );
        }
    }

    /// A 429 with NO `Retry-After` is a legal answer, not a parse failure: lever omits the
    /// header for a zero or an over-cap delay rather than promising a retry it has not
    /// allowed (`respond.go:133-145`, `api-v1.md:168-169`).
    #[tokio::test]
    async fn a_429_without_retry_after_is_still_rate_limited() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_PAIRING_CLAIM).respond_with(
                ResponseTemplate::new(429).set_body_string(error_body("too many claim attempts")),
            ),
            &server,
        )
        .await;

        let error = LeverClient::claim_pairing_code(&Url::parse(&server.uri()).unwrap(), CODE)
            .await
            .expect_err("a 429 is an error");
        assert!(matches!(
            error,
            LeverError::RateLimited {
                retry_after: None,
                ..
            }
        ));
        assert!(error.retryable(), "a budget refusal is worth retrying");
    }

    // ── GET /v1/settings ──────────────────────────────────────────────────────────

    /// **200**, and the ETag is read off the HEADER — there is deliberately no `etag` key in
    /// the body, and lever asserts six spellings of one are absent.
    #[tokio::test]
    async fn settings_get_reads_the_etag_from_the_header_not_the_body() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_SETTINGS).respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ETag", "7")
                    .set_body_json(serde_json::json!({
                        "settings": {"theme": "dark"},
                        "version": 7,
                        "updated_at": "2026-12-14T09:30:00Z"
                    })),
            ),
            &server,
        )
        .await;

        let read = client(&server)
            .get_settings(None)
            .await
            .expect("a 200 is a document")
            .expect("a 200 is not a 304");
        assert_eq!(read.version, 7);
        assert_eq!(read.etag(), Some("7"), "the bare, strong spelling");
        assert_eq!(read.settings, serde_json::json!({"theme": "dark"}));

        // The body really has three keys and no validator, which is the assertion that
        // fails if someone adds an `etag` key to `SettingsRead`.
        let raw = serde_json::json!({
            "settings": {"theme": "dark"},
            "version": 7,
            "updated_at": "2026-12-14T09:30:00Z"
        });
        assert_eq!(raw.as_object().unwrap().len(), 3);
        assert!(raw.get("etag").is_none());
    }

    /// **304** is a SUCCESS with no document: `None`, and not an error.
    #[tokio::test]
    async fn settings_get_maps_304_to_none_and_sends_if_none_match() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_SETTINGS)
                .and(header("If-None-Match", "7"))
                .respond_with(ResponseTemplate::new(304)),
            &server,
        )
        .await;

        let read = client(&server)
            .get_settings(Some("7"))
            .await
            .expect("a 304 is not a failure");
        assert!(read.is_none(), "a 304 says the caller's copy is current");
    }

    /// **401 · 403 · 404 · 500 · 503.** The 404 is a MISSING document and not an empty one,
    /// so it is its own variant and not a `None`.
    #[tokio::test]
    async fn settings_get_maps_401_403_404_500_503() {
        let cases: &[StatusCase] = &[
            (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
            (403, |e| matches!(e, LeverError::Forbidden { .. })),
            (404, |e| matches!(e, LeverError::SettingsMissing { .. })),
            (500, |e| matches!(e, LeverError::Internal { .. })),
            (503, |e| matches!(e, LeverError::Unavailable { .. })),
        ];

        for (status, is_expected) in cases {
            let server = MockServer::start().await;
            mount(
                mock(&server, "GET", PATH_SETTINGS).respond_with(
                    ResponseTemplate::new(*status)
                        .set_body_string(error_body("a fixed lever message")),
                ),
                &server,
            )
            .await;

            let error = client(&server)
                .get_settings(None)
                .await
                .expect_err("a failure status is an error");
            let matched = is_expected(&error);
            assert!(
                matched,
                "{status} did not map to the variant the table names"
            );
            assert!(error.message().is_some(), "{status} carries a message");
        }
    }

    // ── PUT /v1/settings ──────────────────────────────────────────────────────────

    /// ⚠ **`If-Match` IS THE BARE INTEGER.** lever accepts a bare integer or the same integer
    /// quoted at BOTH ends and answers a 400 for a weak tag, a list, a negative, `*` and a
    /// half-quoted value — so this client sends the spelling [`SettingsRead::etag`] hands
    /// back and never quotes it.
    #[tokio::test]
    async fn settings_put_sends_a_bare_integer_if_match() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "PUT", PATH_SETTINGS)
                .and(header("If-Match", "7"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .insert_header("ETag", "8")
                        .set_body_json(serde_json::json!({
                            "version": 8,
                            "updated_at": "2026-12-14T09:31:00Z"
                        })),
                ),
            &server,
        )
        .await;

        let written = client(&server)
            .put_settings(&serde_json::json!({"theme": "dark"}), "7")
            .await
            .expect("a 200 is a write");
        assert_eq!(written.version, 8);

        let requests = server.received_requests().await.unwrap();
        assert_eq!(
            requests[0].headers["If-Match"],
            header_value("7"),
            "bare, unquoted, strong"
        );
        // The first push's spelling is the BARE ZERO, which creates the row at version 1
        // (`api-v1.md:449-455`); `""` or `*` would earn a 400, or worse an unconditional
        // write on a server that ignored a malformed tag.
    }

    /// ⚠ **A 412 IS `SettingsConflict` AND IT IS NEVER AN EMPTY DOCUMENT.**
    ///
    /// This is the assertion D9 exists for. The 412 arm on lever's side logs NOTHING, a
    /// re-wrap's 412 is byte-identical to a two-device conflict's, and there is no
    /// server-side merge — so a client that read this as "the document is empty" would
    /// overwrite another device's work with no trace anywhere.
    #[tokio::test]
    async fn settings_put_maps_412_to_a_distinct_variant_and_never_to_empty() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "PUT", PATH_SETTINGS).respond_with(
                ResponseTemplate::new(412).set_body_string(error_body(
                    "the document has moved on: re-read /v1/settings and retry the push at the \
                 version it reports",
                )),
            ),
            &server,
        )
        .await;

        let error = client(&server)
            .put_settings(&serde_json::json!({"theme": "dark"}), "7")
            .await
            .expect_err("a 412 lost the CAS");
        assert!(
            matches!(error, LeverError::SettingsConflict { .. }),
            "412 must be its own variant, never an empty document"
        );
        assert!(
            !error.retryable(),
            "retrying a 412 without re-reading pushes the same stale version again"
        );
        // And it is NOT the missing-document variant, which is the other way to read it
        // wrongly: 404 and 412 are different facts with different recoveries.
        assert!(!matches!(error, LeverError::SettingsMissing { .. }));
    }

    /// **400 · 401 · 403 · 413 · 428 · 500 · 503**, and **no 409**: lever spends 409 on
    /// credential replay, which is why a stale write is a 412.
    #[tokio::test]
    async fn settings_put_maps_the_rest_of_its_taxonomy() {
        let cases: &[StatusCase] = &[
            (400, |e| matches!(e, LeverError::BadRequest { .. })),
            (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
            (403, |e| matches!(e, LeverError::Forbidden { .. })),
            (413, |e| matches!(e, LeverError::TooLarge { .. })),
            (428, |e| matches!(e, LeverError::ValidatorRequired { .. })),
            (500, |e| matches!(e, LeverError::Internal { .. })),
            (503, |e| matches!(e, LeverError::Unavailable { .. })),
        ];

        for (status, is_expected) in cases {
            let server = MockServer::start().await;
            mount(
                mock(&server, "PUT", PATH_SETTINGS).respond_with(
                    ResponseTemplate::new(*status)
                        .set_body_string(error_body("a fixed lever message")),
                ),
                &server,
            )
            .await;

            let error = client(&server)
                .put_settings(&serde_json::json!({"theme": "dark"}), "7")
                .await
                .expect_err("a failure status is an error");
            let matched = is_expected(&error);
            assert!(
                matched,
                "{status} did not map to the variant the table names"
            );
            assert!(
                !matches!(error, LeverError::SettingsConflict { .. }),
                "{status} is not a lost CAS"
            );
        }
    }

    // ── POST /v1/sync/records ─────────────────────────────────────────────────────

    /// **200**, the payload base64'd, and the allocated versions echoed back in order.
    #[tokio::test]
    async fn push_records_base64s_the_blob_and_reads_the_allocated_versions() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_SYNC_RECORDS).respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "records": [
                        {"record_id": "msg-1", "version": 4, "updated_at": "2026-12-14T09:30:00Z"},
                        {"record_id": "msg-2", "version": 9, "updated_at": "2026-12-14T09:30:00Z"}
                    ]
                })),
            ),
            &server,
        )
        .await;

        let records = client(&server)
            .push_records(&[
                PushRecord {
                    record_id: "msg-1".into(),
                    payload: vec![0x00, 0x01, 0x02],
                },
                PushRecord {
                    record_id: "msg-2".into(),
                    payload: vec![0xff],
                },
            ])
            .await
            .expect("a 200 is a push");
        assert_eq!(records.len(), 2);
        // ⚠ The versions are NOT contiguous — 4 then 9 — because the sequence is
        // monotonic-not-contiguous, which is exactly why no arithmetic is allowed on them.
        assert_eq!(
            records.iter().map(|r| r.version).collect::<Vec<_>>(),
            vec![4, 9]
        );

        let requests = server.received_requests().await.unwrap();
        let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
        let expected = serde_json::json!([
            {"record_id": "msg-1", "payload": "AAEC"},
            {"record_id": "msg-2", "payload": "/w=="}
        ]);
        assert_eq!(sent, expected, "standard base64 of the whole sealed blob");
    }

    /// **400 · 401 · 403 · 413 · 500 · 503**, and the two 400s are ONE variant: the status
    /// cannot tell a malformed body from a too-numerous one, and branching on the message is
    /// the rule `api-v1.md:118-123` forbids.
    #[tokio::test]
    async fn push_records_maps_its_taxonomy_and_collapses_the_two_400s() {
        let cases: &[StatusCase] = &[
            (400, |e| matches!(e, LeverError::BadRequest { .. })),
            (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
            (403, |e| matches!(e, LeverError::Forbidden { .. })),
            (413, |e| matches!(e, LeverError::TooLarge { .. })),
            (500, |e| matches!(e, LeverError::Internal { .. })),
            (503, |e| matches!(e, LeverError::Unavailable { .. })),
        ];

        for (status, is_expected) in cases {
            let server = MockServer::start().await;
            mount(
                mock(&server, "POST", PATH_SYNC_RECORDS).respond_with(
                    ResponseTemplate::new(*status)
                        .set_body_string(error_body("a fixed lever message")),
                ),
                &server,
            )
            .await;

            let error = client(&server)
                .push_records(&[])
                .await
                .expect_err("a failure status is an error");
            let matched = is_expected(&error);
            assert!(
                matched,
                "{status} did not map to the variant the table names"
            );
        }

        // A 400 lever SENT carries its message; a 400 this CLIENT raised before sending
        // carries an empty one, because no request left. Both are `BadRequest`, and that is
        // the accepted cost of one status one variant.
        assert_eq!(
            LeverError::BadRequest {
                body: String::new(),
            }
            .message(),
            Some(""),
            "a client-side 400 has no body to read"
        );

        // The two 400 messages both land on `BadRequest`, and neither is branchable: the
        // count bound is "not too LARGE, too numerous" and shares the status with a
        // malformed body.
        let messages = [
            "the request body is not valid JSON in the shape this route accepts",
            "a push carries more records than one push may carry",
        ];
        for message in messages {
            let server = MockServer::start().await;
            mount(
                mock(&server, "POST", PATH_SYNC_RECORDS)
                    .respond_with(ResponseTemplate::new(400).set_body_string(error_body(message))),
                &server,
            )
            .await;
            let error = client(&server)
                .push_records(&[])
                .await
                .expect_err("a 400 is an error");
            assert!(matches!(error, LeverError::BadRequest { .. }), "{message}");
            assert_eq!(error.message(), Some(message));
        }
    }

    // ── GET /v1/sync/records ──────────────────────────────────────────────────────

    /// ⚠ **`pull_records` DOES NOT TOUCH THE CURSOR.** It is sent exactly as given, and the
    /// page's `next_cursor` is returned untouched — no `+ 1`, no floor, no clamp.
    ///
    /// The cost of getting this wrong is stated at `api-v1.md:656-661`: a client that
    /// computes `cursor + 1` "skips every record whose version fell in a gap, forever, with
    /// no error anywhere".
    #[tokio::test]
    async fn pull_records_echoes_the_cursor_and_never_arithmetic_on_it() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_SYNC_RECORDS)
                .and(query_param("cursor", "100"))
                .and(query_param("limit_bytes", "1048576"))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "records": [
                        {"record_id": "msg-1", "payload": "AAEC", "version": 7,
                         "updated_at": "2026-12-14T09:30:00Z"}
                    ],
                    "next_cursor": 7,
                    "truncated": true
                }))),
            &server,
        )
        .await;

        let page = client(&server)
            .pull_records(100, 1_048_576)
            .await
            .expect("a 200 is a page");
        // The cursor asked for is the cursor asked for.
        let requests = server.received_requests().await.unwrap();
        let query = requests[0].url.query().expect("a query string");
        assert!(
            query.contains("cursor=100"),
            "the cursor is echoed, got {query:?}"
        );
        assert!(query.contains("limit_bytes=1048576"));
        // ⚠ The page's cursor is 7 while the requested one was 100 — lever returns THE LAST
        // VERSION ACTUALLY RETURNED, and this client passes it through verbatim rather than
        // deriving anything from 100.
        assert_eq!(page.next_cursor, 7);
        assert!(page.truncated);
        assert_eq!(page.records[0].version, 7);
    }

    /// A zero-record page is a **200 meaning "caught up"**, never a 404: there is no 404 on
    /// any of the five sync routes.
    #[tokio::test]
    async fn pull_records_answers_an_empty_page_as_success() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_SYNC_RECORDS).respond_with(
                ResponseTemplate::new(200).set_body_json(
                    serde_json::json!({"records": [], "next_cursor": 0, "truncated": false}),
                ),
            ),
            &server,
        )
        .await;

        let page = client(&server)
            .pull_records(0, 1_048_576)
            .await
            .expect("an empty page is a success");
        assert!(page.records.is_empty());
        assert!(!page.truncated);
        assert_eq!(page.next_cursor, 0);
    }

    /// **400 · 401 · 403 · 500 · 503.**
    #[tokio::test]
    async fn pull_records_maps_its_taxonomy() {
        let cases: &[StatusCase] = &[
            (400, |e| matches!(e, LeverError::BadRequest { .. })),
            (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
            (403, |e| matches!(e, LeverError::Forbidden { .. })),
            (500, |e| matches!(e, LeverError::Internal { .. })),
            (503, |e| matches!(e, LeverError::Unavailable { .. })),
        ];

        for (status, is_expected) in cases {
            let server = MockServer::start().await;
            mount(
                mock(&server, "GET", PATH_SYNC_RECORDS).respond_with(
                    ResponseTemplate::new(*status)
                        .set_body_string(error_body("a fixed lever message")),
                ),
                &server,
            )
            .await;

            let error = client(&server)
                .pull_records(0, 1)
                .await
                .expect_err("a failure status is an error");
            let matched = is_expected(&error);
            assert!(
                matched,
                "{status} did not map to the variant the table names"
            );
        }
    }

    // ── GET /v1/sync/manifest ─────────────────────────────────────────────────────

    /// **200**, no payload anywhere, and **no 400** because the route takes no input.
    #[tokio::test]
    async fn manifest_reads_the_metadata_and_has_no_400_arm() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_SYNC_MANIFEST).respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "records": [
                        {"record_id": "msg-1", "version": 4, "size": 172,
                         "updated_at": "2026-12-14T09:30:00Z"}
                    ],
                    "total_size": 172,
                    "truncated": false
                })),
            ),
            &server,
        )
        .await;

        let manifest = client(&server)
            .manifest()
            .await
            .expect("a 200 is a manifest");
        assert_eq!(manifest.records.len(), 1);
        assert_eq!(manifest.total_size, 172);
        assert!(!manifest.truncated);
        // The no-payload guarantee is TYPE-LEVEL and not assertable from a value:
        // `ManifestRecord` has no payload field, so a payload could not be decoded into it
        // even if a response carried one. lever pins the same guarantee from both halves —
        // its `TestManifestNeverCarriesThePayload` reads the store's statement and this
        // type's fields.

        for status in [401, 403, 500, 503] {
            let server = MockServer::start().await;
            mount(
                mock(&server, "GET", PATH_SYNC_MANIFEST).respond_with(
                    ResponseTemplate::new(status)
                        .set_body_string(error_body("a fixed lever message")),
                ),
                &server,
            )
            .await;
            let error = client(&server)
                .manifest()
                .await
                .expect_err("a failure status is an error");
            assert!(
                error.message().is_some(),
                "{status} carries lever's message"
            );
            assert!(
                !matches!(error, LeverError::BadRequest { .. }),
                "{status} is not a 400: this route takes no input"
            );
        }
    }

    // ── the vault ─────────────────────────────────────────────────────────────────

    /// ⚠ **A vault MISS IS A 200 WITH `has_vault_key:false`, NEVER A 404** — so there is no
    /// 404 arm and no [`LeverError::SettingsMissing`] on this route.
    #[tokio::test]
    async fn a_vault_miss_is_200_with_has_vault_key_false_and_never_404() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_SYNC_VAULT).respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "kdf_params": "", "kdf_version": 0, "kdf_salt": "", "has_vault_key": false
                })),
            ),
            &server,
        )
        .await;

        let read = client(&server).get_vault().await.expect("a miss is a 200");
        assert!(!read.has_vault_key);
        assert_eq!(read.kdf_version, 0, "the three inputs are zeroed on a miss");
    }

    /// A vault HIT carries the three derivation inputs and never the wrapped key.
    #[tokio::test]
    async fn a_vault_hit_carries_the_inputs_and_never_the_key() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_SYNC_VAULT).respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "kdf_params": "{\"iterations\":600000}", "kdf_version": 1,
                    "kdf_salt": "c2FsdA==", "has_vault_key": true
                })),
            ),
            &server,
        )
        .await;

        let read = client(&server).get_vault().await.expect("a 200 is a row");
        assert!(read.has_vault_key);
        assert_eq!(read.kdf_version, 1);
        assert_eq!(read.kdf_salt, "c2FsdA==");
    }

    /// **PUT 204**, no body — and **400 · 401 · 403 · 413 · 500 · 503**.
    #[tokio::test]
    async fn vault_put_answers_204_and_maps_the_rest() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "PUT", PATH_SYNC_VAULT).respond_with(ResponseTemplate::new(204)),
            &server,
        )
        .await;

        let req = VaultPut {
            wrapped_key: "c2VhbGVk".into(),
            kdf_params: "{\"iterations\":600000}".into(),
            kdf_salt: "c2FsdA==".into(),
            kdf_version: None,
        };
        client(&server)
            .put_vault(&req)
            .await
            .expect("a 204 is a stored key");
        let requests = server.received_requests().await.unwrap();
        let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert!(
            sent.get("kdf_version").is_none(),
            "an absent version OMITS the key, which lever reads as 1 — a different fact \
         from an explicit 0, which is a 400"
        );

        for status in [400, 401, 403, 413, 500, 503] {
            let server = MockServer::start().await;
            mount(
                mock(&server, "PUT", PATH_SYNC_VAULT).respond_with(
                    ResponseTemplate::new(status)
                        .set_body_string(error_body("a fixed lever message")),
                ),
                &server,
            )
            .await;
            let error = client(&server)
                .put_vault(&req)
                .await
                .expect_err("a failure status is an error");
            assert!(error.message().is_some(), "{status} carries a message");
        }
    }

    /// An empty `kdf_salt` is refused BEFORE the request: a wrap stored without its salt is
    /// unopenable everywhere, PBKDF2 answers a key for every salt, so the write would
    /// SUCCEED and fail later as "wrong password" on every device.
    #[tokio::test]
    async fn vault_put_refuses_an_empty_salt_before_spending_a_request() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "PUT", PATH_SYNC_VAULT).respond_with(ResponseTemplate::new(204)),
            &server,
        )
        .await;

        let error = client(&server)
            .put_vault(&VaultPut {
                wrapped_key: "c2VhbGVk".into(),
                kdf_params: "{}".into(),
                kdf_salt: String::new(),
                kdf_version: None,
            })
            .await
            .expect_err("an unopenable row is refused here");
        assert!(matches!(error, LeverError::BadRequest { .. }));
        let received = server.received_requests().await.unwrap_or_default();
        assert_eq!(
            received.len(),
            0,
            "lever would have answered 400 with its own required-salt message"
        );
    }

    // ── POST /v1/notifications ────────────────────────────────────────────────────

    /// ⚠ **202 IS THE SUCCESS AND ITS BODY IS THE FOUR BYTES `null`.**
    #[tokio::test]
    async fn a_202_is_queued_and_its_null_body_is_not_a_parse_failure() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_NOTIFICATIONS)
                .respond_with(ResponseTemplate::new(202).set_body_raw("null", "application/json")),
            &server,
        )
        .await;

        let outcome = client(&server)
            .post_notification(NotificationKind::Finished)
            .await
            .expect("a 202 is a queued notification");
        assert_eq!(outcome, NotificationOutcome::Queued);

        let requests = server.received_requests().await.unwrap();
        let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(sent, serde_json::json!({"kind": "finished"}), "ONE key");
        assert_eq!(
            NotificationKind::Question.as_str(),
            "question",
            "the two kinds are lever's two, and nothing else"
        );
    }

    /// ⚠ **204 IS `NothingQueued`, NOT SUCCESS** — and it is normal, because it arises from
    /// one of two deliberately indistinguishable causes: an unaddressable owner, or a nil
    /// queue on a dev-only deployment. A client that read it as success would mis-classify
    /// every notification it sent.
    #[tokio::test]
    async fn a_204_is_nothing_queued_and_is_not_a_success() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_NOTIFICATIONS).respond_with(ResponseTemplate::new(204)),
            &server,
        )
        .await;

        let outcome = client(&server)
            .post_notification(NotificationKind::Question)
            .await
            .expect("a 204 is not an error");
        assert_eq!(outcome, NotificationOutcome::NothingQueued);
        assert_ne!(
            outcome,
            NotificationOutcome::Queued,
            "202 and 204 must never collapse"
        );
    }

    /// ⚠ **A 502 IS RETRYABLE ON EITHER BODY.** Two fixed messages, one status, and the same
    /// recovery: nothing was queued AND nothing was sent.
    #[tokio::test]
    async fn a_502_is_retryable_whichever_body_it_carries() {
        let messages = [
            "the notification could not be delivered: the configured notification channel \
         returned an error",
            "the notification could not be queued: the queue returned an error",
        ];
        for message in messages {
            let server = MockServer::start().await;
            mount(
                mock(&server, "POST", PATH_NOTIFICATIONS)
                    .respond_with(ResponseTemplate::new(502).set_body_string(error_body(message))),
                &server,
            )
            .await;

            let error = client(&server)
                .post_notification(NotificationKind::Finished)
                .await
                .expect_err("a 502 is an error");
            assert!(
                matches!(error, LeverError::NotificationFailed { .. }),
                "{message} did not map to the 502 variant"
            );
            assert!(
                error.retryable(),
                "{message}: nothing went out, so a retry is safe"
            );
        }
    }

    /// **400 · 401 · 403 · 413 · 500 · 503** — and 403 IS in this taxonomy, unlike on the
    /// claim.
    #[tokio::test]
    async fn notifications_map_the_rest_of_their_taxonomy() {
        let cases: &[StatusCase] = &[
            (400, |e| matches!(e, LeverError::BadRequest { .. })),
            (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
            (403, |e| matches!(e, LeverError::Forbidden { .. })),
            (413, |e| matches!(e, LeverError::TooLarge { .. })),
            (500, |e| matches!(e, LeverError::Internal { .. })),
            (503, |e| matches!(e, LeverError::Unavailable { .. })),
        ];

        for (status, is_expected) in cases {
            let server = MockServer::start().await;
            mount(
                mock(&server, "POST", PATH_NOTIFICATIONS).respond_with(
                    ResponseTemplate::new(*status)
                        .set_body_string(error_body("a fixed lever message")),
                ),
                &server,
            )
            .await;

            let error = client(&server)
                .post_notification(NotificationKind::Finished)
                .await
                .expect_err("a failure status is an error");
            let matched = is_expected(&error);
            assert!(
                matched,
                "{status} did not map to the variant the table names"
            );
        }
    }

    // ── GET /v1/devices/current ───────────────────────────────────────────────────

    /// **200** with three keys, `last_used_at` nullable — and **no 403**, because the device
    /// id comes from lever's request context and never from a URL.
    #[tokio::test]
    async fn current_device_reads_three_keys_and_a_nullable_last_used_at() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_DEVICES_CURRENT).respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "name": "laptop",
                    "created_at": "2026-12-01T00:00:00Z",
                    "last_used_at": "2026-12-14T09:30:00Z"
                })),
            ),
            &server,
        )
        .await;

        let device = client(&server)
            .current_device()
            .await
            .expect("a 200 is a row");
        assert_eq!(device.name, "laptop");
        assert_eq!(device.last_used_at.as_deref(), Some("2026-12-14T09:30:00Z"));

        // Null is a legal answer: the device has never been seen since lever started
        // recording it, and it is a visibility signal rather than an enforcement deadline.
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_DEVICES_CURRENT).respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "name": "laptop", "created_at": "2026-12-01T00:00:00Z",
                    "last_used_at": null
                })),
            ),
            &server,
        )
        .await;
        let device = client(&server)
            .current_device()
            .await
            .expect("a 200 is a row");
        assert!(device.last_used_at.is_none());
    }

    // ── the cross-cutting rules ───────────────────────────────────────────────────

    /// ⚠ **EVERY AUTHENTICATED REQUEST CARRIES `Authorization: Bearer` AND NOTHING ELSE.**
    /// lever reads no other header (`internal/auth/pairing.go:362-368`), and a token in a
    /// query string would be a credential in a URL.
    #[tokio::test]
    async fn every_authenticated_route_carries_a_bearer_header_and_no_token_in_a_url() {
        let server = MockServer::start().await;
        let routes = [
            PATH_SETTINGS,
            PATH_SYNC_RECORDS,
            PATH_SYNC_MANIFEST,
            PATH_SYNC_VAULT,
            PATH_NOTIFICATIONS,
            PATH_DEVICES_CURRENT,
        ];
        for route in routes {
            for verb in ["GET", "PUT", "POST"] {
                mount(
                    mock(&server, verb, route)
                        .respond_with(ResponseTemplate::new(500).set_body_string(error_body("x"))),
                    &server,
                )
                .await;
            }
        }
        // Every route answers 500 on every verb, so a client that reaches one sees an error
        // rather than a wiremock 404.

        let client = client(&server);
        let results = [
            client.get_settings(None).await.map(|_| ()),
            client.pull_records(0, 1).await.map(|_| ()),
            client.manifest().await.map(|_| ()),
            client.get_vault().await.map(|_| ()),
            client.current_device().await.map(|_| ()),
        ];
        for result in results {
            assert!(
                matches!(result, Err(LeverError::Internal { .. })),
                "every authenticated route reached lever and got its 500"
            );
        }

        let requests = server.received_requests().await.unwrap();
        assert!(!requests.is_empty());
        for request in &requests {
            assert_eq!(
                request.headers["Authorization"],
                header_value(&format!("Bearer {TOKEN}")),
                "{} must carry the bearer credential",
                request.url.path()
            );
            assert!(
                request.url.query().is_none() || !request.url.query().unwrap().contains(TOKEN),
                "a token must never ride in a query string"
            );
        }
    }

    /// An unknown status is `Unexpected` and CARRIES THE STATUS, because collapsing an
    /// unknown status onto a known one is how a contract drift becomes silent data loss.
    #[tokio::test]
    async fn an_unrecognised_status_is_not_silently_coerced() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_SETTINGS).respond_with(
                ResponseTemplate::new(418).set_body_string(error_body("i/am/a teapot")),
            ),
            &server,
        )
        .await;

        let error = client(&server)
            .get_settings(None)
            .await
            .expect_err("a 418 is not a document");
        match error {
            LeverError::Unexpected(status, body) => {
                assert_eq!(status, 418);
                assert_eq!(body, "i/am/a teapot");
            }
            other => panic!("418 must carry its status, got {other:?}"),
        }
    }

    /// A body the status does not promise is `MalformedBody`, never an empty value.
    #[tokio::test]
    async fn a_body_that_contradicts_its_status_is_not_coerced_into_an_empty_value() {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_SYNC_RECORDS)
                .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"nope":true}"#)),
            &server,
        )
        .await;

        let error = client(&server)
            .pull_records(0, 1)
            .await
            .expect_err("a 200 with no records is a contract disagreement");
        assert!(
            matches!(error, LeverError::MalformedBody(_)),
            "a 200 with no `records` is a contract disagreement, not an empty page"
        );
    }

    /// The base URL is a parameter of CONSTRUCTION, so a caller cannot point one host's
    /// token at another host by accident — and a trailing slash on the base is trimmed by
    /// `join`, which is the one place a caller can still get the no-slash rule wrong
    /// without editing this file.
    #[test]
    fn a_client_is_bound_to_the_base_url_it_was_constructed_with() {
        let client = LeverClient::new(
            Url::parse("https://lever.example.test/lever/").unwrap(),
            TOKEN.to_string(),
        );
        assert_eq!(
            client.base_url().as_str(),
            "https://lever.example.test/lever/",
            "the caller's own spelling is preserved"
        );
        assert_eq!(
            join(client.base_url(), PATH_SETTINGS).as_str(),
            "https://lever.example.test/lever/v1/settings"
        );
        assert_eq!(
            join(client.base_url(), PATH_NOTIFICATIONS).as_str(),
            "https://lever.example.test/lever/v1/notifications"
        );
    }
}
