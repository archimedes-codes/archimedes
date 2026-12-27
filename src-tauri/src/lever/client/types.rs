//! The WIRE TYPES of the lever edge, and every [`LeverError`] variant with its doc.
//!
//! This is the part every other task imports, and it is kept to one subject on
//! purpose: declarations only, so a caller can read the whole contract in one
//! screen and never has to scroll past a request builder to find out what a
//! response looks like. The `reqwest` builder, the redirect policy and the
//! status→variant mapping live in [`super::http`], which is the sibling that
//! OWNS the wire — every type declared here is named there, and nothing in here
//! makes a request.
//!
//! Split out of the single `lever/client.rs` that carried all three subjects
//! (wire types, HTTP calls, tests) and broke the size ratchet at 1,567 code
//! lines. Pure reorganisation: no signature, no doc and no behaviour moved.
//!
//! ⚠ EVERY FACT HERE IS READ FROM THE LEVER CHECKOUT at `cdc2e46`, and the
//! per-rule source table it came from travels with the module doc in
//! [`super`], because the alternative is a prose table somebody had to
//! transcribe.
//!
//! # THE THREE COUNTER-INTUITIVE BEHAVIOURS IN HERE
//!
//! They are not implementation details, they are the three ways a caller
//! silently mis-reads this API, and each one is written on the type it belongs
//! to rather than filed in a paragraph: [`NotificationOutcome`] (202 is the happy
//! path and 204 means NOTHING WAS QUEUED), [`LeverError::SettingsConflict`] (a
//! 412 is never an empty document), and [`PullPage::next_cursor`] (an opaque
//! echo, never `cursor + 1`).
//!
//! [`PullPage::next_cursor`]: super::types::PullPage::next_cursor

use std::time::Duration;

use serde::{Deserialize, Serialize};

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
///
/// `pub(super)` and not private: the shape check that reads it —
/// [`is_pairing_code_shaped`], the one production item this module hands to a
/// sibling — lives in the `client/tests/` tree, and a child module may not reach
/// a sibling's private item. The widening reaches `client::{http, tests}` and
/// nothing outside `client/`.
pub(super) const PAIRING_CODE_BODY_LEN: usize = 43;

/// A whole pairing code's length: `11 + 43 = 54` characters.
pub const PAIRING_CODE_LEN: usize = PAIRING_CODE_PREFIX.len() + PAIRING_CODE_BODY_LEN;

/// The per-request timeout: 30 s.
///
/// `Client::builder().timeout` bounds ONE request end to end. There are three bare
/// `Client::new()` calls in this repo and they carry no timeout at all — a defect,
/// not a precedent — because a lever host that accepts a connection and never answers
/// would otherwise park a sync loop forever.
///
/// `pub(super)` and not private: [`super::http::build_client`] is the only reader,
/// and a child module may not reach a sibling's private item. The value is
/// untouched, and the widening stops at `client/`.
pub(super) const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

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

/// A successful `POST /v1/sync/snapshots` — EXACTLY FOUR KEYS
/// (`handlers_sync_snapshots.go`'s `syncSnapshotCreateResponse`).
///
/// The four keys are the whole validation contract of the snapshot: [`Self::snapshot_id`]
/// is the only handle the page route accepts, [`Self::base_version`] is the Replace cursor
/// boundary, and [`Self::record_count`] + [`Self::digest`] are what the client re-verifies
/// over the accumulated paged records before any local write. A fifth key would be a
/// contract change, and lever's key-count assertions pin the shape.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SnapshotCreate {
    /// The server-generated opaque handle (32 hex chars). It carries no user-derived or
    /// record-derived information.
    pub snapshot_id: String,
    /// The counter value from the snapshot's consistent view — the top of the last
    /// allocated version block, or 0 when no sequence row exists. After a complete
    /// Replace the desktop advances its cursor to this boundary, never past it.
    pub base_version: i64,
    /// The number of copied rows in the snapshot.
    pub record_count: i64,
    /// The hex SHA-256 over the ordinal-ordered record stream, defined identically in
    /// Go and Rust.
    pub digest: String,
}

/// One record on a snapshot page: the ordinal, the id, the WHOLE sealed blob
/// base64-encoded (nonce included), the version and the canonical timestamp.
///
/// `updated_at` is rendered by lever as UTC RFC3339 with exactly six fractional digits
/// and a `Z` suffix — the canonical form the digest is defined over — so the client
/// hashes the exact timestamp string it received with no lossy parser involved.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SnapshotRecord {
    /// The 1-based position in the snapshot's (version, record_id) order. It is the page
    /// cursor: filtering is strictly `ordinal > after_ordinal`.
    pub ordinal: i64,
    /// The client-chosen natural key.
    pub record_id: String,
    /// base64 of the whole stored blob, nonce included. The server never looks inside it.
    pub payload: String,
    /// The row's version at copy time. It is OPAQUE and MAY SKIP.
    pub version: i64,
    /// The canonical UTC RFC3339 rendering with exactly six fractional digits and a `Z`
    /// suffix — the exact string the digest is defined over.
    pub updated_at: String,
}

/// A successful `GET /v1/sync/snapshots/{id}/records` — EXACTLY SEVEN KEYS
/// (`handlers_sync_snapshots.go`'s `syncSnapshotPageResponse`).
///
/// The metadata keys are identical on every page, so a client can tell a complete,
/// authentic read from a torn one by recomputing the digest over the accumulated records
/// and comparing it with [`Self::digest`] and [`Self::record_count`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SnapshotPage {
    /// Echoes the snapshot handle the path named.
    pub snapshot_id: String,
    /// The snapshot's high-water boundary, identical on every page.
    pub base_version: i64,
    /// The snapshot's total record count, identical on every page.
    pub record_count: i64,
    /// The snapshot's validation digest, identical on every page.
    pub digest: String,
    /// The page's rows in ascending ordinal order. It is an ARRAY, never null: a terminal
    /// empty page answers `"records":[]`.
    pub records: Vec<SnapshotRecord>,
    /// The last ordinal ACTUALLY RETURNED, never past it; a terminal empty page returns the
    /// input cursor. The client echoes it back as the next page's exclusive `after_ordinal`.
    pub next_ordinal: i64,
    /// Whether records remain behind the cursor, from the store's over-fetch row — not from
    /// a length comparison against the cap.
    pub has_more: bool,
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
    ///
    /// `pub(super)` and not private: [`super::http`] is the only writer — it reads
    /// the `ETag` header off the response and stores it here, which a child module
    /// may not do to a sibling's private field. Readers go through
    /// [`Self::etag`], which is the accessor the wire contract names. The value,
    /// the `skip`, and the fact that the BODY has no such key are all untouched.
    #[serde(skip)]
    pub(super) etag: Option<String>,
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

/// The wrapped vault-key bundle returned by `GET /v1/sync/vault/key`.
///
/// Unlike [`VaultRead`], this route is the device-authenticated delivery route for
/// an already-enrolled vault. The wrapped key remains ciphertext: it is returned so
/// the local password can unwrap the same random [`VAULT_KEY_SIZE`](crate::lever::crypto::VAULT_KEY_SIZE)
/// key another device enrolled, never to expose key material on a metadata route.
#[derive(Debug, Clone, Deserialize)]
pub struct VaultKeyRead {
    #[serde(default)]
    pub wrapped_key: Option<String>,
    #[serde(default)]
    pub kdf_params: String,
    #[serde(default)]
    pub kdf_version: i16,
    #[serde(default)]
    pub kdf_salt: String,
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

/// The device's own row, `GET /v1/devices/current` — **FOUR** keys since lever's
/// `0c02770`, and the fourth is the one this install cannot work without.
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
    /// The `users.id` of the human who owns this device, or `""` when the device is
    /// **unowned** (lever `0c02770`; `internal/server/handlers_devices.go`'s
    /// `currentDeviceResponse.OwnerID`, populated from `auth.Device.UserID` and never
    /// from a second query).
    ///
    /// ⚠ **IT IS NOT A DISPLAY HINT, it is the AAD's user half.** `SyncEngine`'s
    /// `user_id` field doc says outright that it is "the AAD's user half … the
    /// `user_id` every record of this install is sealed under" (`sync/engine.rs:37-40`)
    /// and [`open_payload`] rebuilds the AAD from it (`sync/seal.rs:452`). A device
    /// name written here would seal device A under one AAD and device B under another,
    /// so each would overwrite the other's records on every push and neither could open
    /// the other's blob — with no server-side repair, because lever has no delete verb
    /// and no GC.
    ///
    /// ⚠ **`""` IS A REFUSAL, NOT A VALUE.** A caller that pairs MUST refuse to write a
    /// credential when this is empty (`commands/lever.rs`'s `LeverPairError::Ownerless`):
    /// an empty AAD's user half is fail-closed (every record fails to open), a device
    /// name would be fail-silent (they open, and they are the wrong records).
    ///
    /// ⚠ AND IT IS **REQUIRED**, not optional: the route answers the key since lever
    /// `0c02770`, so a body without it is an OLDER lever and the pairing this install is
    /// doing cannot succeed against it. A `String` and not an `Option<String>` is the
    /// honest shape — a missing key is a `MalformedBody` from `serde`, which is a failed
    /// pairing rather than a device that happens to be unowned.
    pub owner_id: String,
    /// The device's own id on lever, or `None` when the route predates it.
    ///
    /// ⚠ **OPTIONAL WITH A SERDE DEFAULT, SO OLD FIXTURES STILL DESERIALIZE.** lever
    /// added the `id` key after `0c02770`; a body from an older lever — or a test
    /// fixture written before the key existed — has no `id`, and must still parse.
    /// A `#[serde(default)]` on an `Option<String>` is the honest shape: "absent"
    /// and "present but null" are the same fact here (the device has no id this
    /// client can read), and a missing key is NOT a contract disagreement the way
    /// a missing `owner_id` is — `owner_id` is the AAD's user half and a missing
    /// one is a failed pairing, whereas `id` is a convenience handle.
    #[serde(default)]
    pub id: Option<String>,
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

    /// **404** on `GET /v1/sync/snapshots/{id}/records`: the snapshot id is unknown,
    /// belongs to another owner, or was replaced by a newer snapshot — ONE answer for all
    /// three, because the store's owner predicate makes "not yours" and "not found"
    /// indistinguishable so the route cannot enumerate another tenant's snapshots.
    ///
    /// ⚠ THIS IS *NOT* PERMISSION TO FALL BACK TO A LIVE PULL. A 404 mid-download means the
    /// snapshot was replaced underneath the reader; the desktop discards its staging and
    /// retries only by creating a fresh snapshot, always before any local mutation. A
    /// client that treated this as "no records" would Replace an empty corpus — the exact
    /// data loss the snapshot API exists to prevent.
    #[error("the sync snapshot was not found (404) — it may have been replaced")]
    SnapshotNotFound {
        /// lever's fixed message for this status.
        body: String,
    },

    /// **404** on `POST /v1/sync/snapshots`: the deployment does not have the snapshot
    /// endpoint registered at all (chi answers 404 for an unregistered pattern). This is
    /// a DIFFERENT fact from [`Self::SnapshotNotFound`]: there is no snapshot to look up,
    /// the route itself is missing.
    ///
    /// ⚠ Replace must fail here with actionable upgrade guidance — "update your lever
    /// deployment" — and NEVER fall back to a client-side cursor-0 replay, which lever
    /// explicitly rejects because independent pull pages read a moving target.
    #[error("this lever deployment does not serve the snapshot endpoint (404) — update lever to a version that has it")]
    SnapshotUnsupported {
        /// lever's fixed message for this status, or `""` when the 404 came from the
        /// router rather than a handler.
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
            | Self::Unavailable { body }
            | Self::SnapshotNotFound { body }
            | Self::SnapshotUnsupported { body } => Some(body.as_str()),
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
