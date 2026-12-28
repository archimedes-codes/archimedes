//! The SNAPSHOT CLIENT AND STAGING LAYER: fetch a complete, authentic, valid Lever corpus
//! snapshot page by page, stage every sealed record to a temporary file outside the
//! repository, and validate every record through the existing `open_payload` pipeline —
//! all BEFORE any local mutation.
//!
//! WHY THIS FILE EXISTS. Replace — the confirmed, destructive local replacement of the
//! synced corpus — cannot write until it has a complete, authentic, valid snapshot.
//! Staging avoids holding the entire corpus in memory and ensures network/JSON/decrypt
//! failures leave local state untouched. The wire contract is lever's atomic snapshot API
//! (`POST /v1/sync/snapshots` + `GET /v1/sync/snapshots/{id}/records`, lever `ec0fb01`),
//! which serves one consistent `REPEATABLE READ` view copied into snapshot storage.
//!
//! # THE VALIDATION CONTRACT
//!
//! 1. **Paged fetch.** Start at `after_ordinal=0`; after each page use `next_ordinal` as the
//!    next exclusive cursor. Reject a non-advancing cursor when records were returned or
//!    `has_more=true` — otherwise the fetch loop spins forever. Request pages until
//!    `has_more=false`.
//! 2. **Metadata stability.** Every page must carry the SAME `snapshot_id`, `base_version`,
//!    `record_count` and `digest` as the creation response. A missing page, changed metadata,
//!    extra/missing records, or a digest mismatch is `lever_snapshot_incomplete`.
//! 3. **Ordinal ordering.** Records within a page must arrive in strictly ascending ordinal
//!    order. A duplicate record id across pages is `lever_snapshot_incomplete`.
//! 4. **Count and digest.** The accumulated record count and canonical SHA-256 digest must
//!    match the creation response. The digest is defined identically in Go and Rust: for each
//!    record in ordinal order, `u32be(len(record_id)) || record_id || u64be(len(payload)) ||
//!    payload || i64be(version) || u32be(len(canonical_timestamp)) || canonical_timestamp`.
//!    The client hashes the exact timestamp string it received — no lossy parser.
//! 5. **Staging.** Each sealed record is written to a temporary file in a
//!    `tempfile::TempDir` outside the repository. Only metadata needed for the subsequent
//!    transaction is retained in memory. The vault key/password is never written to disk and
//!    payload bytes are never logged. Staging is cleaned up on every success/error path.
//! 6. **Validation.** After staging, every record is opened through the existing
//!    `open_payload`/`OpenedRecord` apply pipeline under the current user/vault key. The
//!    seven supported kinds are validated; legacy session/message/native records are skipped
//!    and their local rows preserved. Any unresolved portable `space_sync_key` fails the
//!    entire operation as `lever_snapshot_invalid` with only the unresolved key count.
//!
//! # ERROR TAXONOMY
//!
//! * [`SnapshotError::Unsupported`] — the deployment lacks the snapshot endpoint (404 on
//!   creation). Replace fails with upgrade guidance, never a live pull.
//! * [`SnapshotError::Incomplete`] — a missing page, changed metadata, count/digest mismatch,
//!   out-of-order ordinals, duplicate ids, or a non-advancing cursor. The snapshot was
//!   replaced mid-download or is torn.
//! * [`SnapshotError::Invalid`] — a sealed blob that will not open, an unsupported record
//!   kind, or an unresolved portable `space_sync_key`. The whole operation fails before any
//!   local mutation.

use std::collections::HashSet;
use std::path::PathBuf;

use base64::Engine as _;
use sha2::Digest as _;

use crate::lever::client::http::LeverClient;
use crate::lever::client::types::{LeverError, SnapshotCreate, SnapshotPage, SnapshotRecord};
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::schema::RecordKind;
use crate::lever::sync::seal::open_payload;
use crate::storage::{Db, ReplaceRecord};

/// The payload-byte limit the client asks for on each page — lever's documented 8 MiB
/// bound (`maxSyncSnapshotPageBytes = 8 << 20` in `store_sync_snapshots.go`). The server
/// bounds each page by 256 rows AND 8 MiB with one row of over-fetch; a single record
/// larger than the byte limit is still returned so progress is guaranteed.
pub const STAGING_PAGE_LIMIT_BYTES: i64 = 8 * 1024 * 1024;

/// The whole-snapshot deadline: 10 minutes. A multi-page download of a large corpus can
/// legitimately take longer than the 30 s per-request timeout — this bound is for the
/// COMPLETE operation, not any single request. The per-request timeout remains
/// [`REQUEST_TIMEOUT`](crate::lever::client::types::REQUEST_TIMEOUT) (30 s), which bounds
/// each individual HTTP call.
const WHOLE_SNAPSHOT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(600);

/// What went wrong while fetching, staging or validating a snapshot.
///
/// ⚠ **NO PAYLOAD BYTES, VAULT KEY OR PASSWORD APPEAR IN THESE VARIANTS.** The variants
/// carry only counts, reasons and lever's fixed messages — never the sealed corpus.
#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    /// The deployment does not serve the snapshot endpoint (404 on creation). Replace must
    /// fail with actionable upgrade guidance — "update your lever deployment" — and NEVER
    /// fall back to a client-side cursor-0 replay, which lever explicitly rejects.
    #[error("this lever deployment does not serve the snapshot endpoint; update lever to a version that has it")]
    Unsupported(String),

    /// The snapshot is incomplete or torn: a missing page (404 mid-download — unknown,
    /// foreign or replaced), changed metadata on a later page, an accumulated count or
    /// digest that does not match the creation response, out-of-order ordinals, a duplicate
    /// record id, or a non-advancing cursor. The staging is discarded and Replace retries
    /// only by creating a fresh snapshot — always before any local mutation.
    #[error("the sync snapshot is incomplete or was replaced mid-download: {0}")]
    Incomplete(String),

    /// A record is invalid: a sealed blob that will not open under the current vault key,
    /// an unsupported record kind, or an unresolved portable `space_sync_key`. The whole
    /// operation fails before any local mutation.
    #[error("the sync snapshot contains an invalid record: {0}")]
    Invalid(String),

    /// A transport or protocol failure that is neither "unsupported" nor "incomplete" —
    /// e.g. the connection dropped, the body was not JSON lever's contract says it is.
    #[error("the snapshot could not be fetched: {0}")]
    Transport(String),
}

/// One record staged to a temporary file, with only the metadata needed for the subsequent
/// transaction retained in memory.
///
/// ⚠ **THE SEALED PAYLOAD LIVES ON DISK, NOT IN MEMORY.** The whole corpus is never buffered
/// in memory; each record's sealed blob is written to a file in the staging `TempDir` as it
/// arrives, and only the record id, ordinal, version and timestamp travel in memory.
#[derive(Debug, Clone)]
pub struct StagedRecord {
    /// The record id (the AAD's second half).
    pub record_id: String,
    /// The 1-based ordinal in the snapshot's (version, record_id) order.
    pub ordinal: i64,
    /// The row's version at copy time. Opaque and may skip.
    pub version: i64,
    /// The canonical timestamp string the digest is defined over.
    pub updated_at: String,
    /// The path of the temporary file holding the sealed blob.
    pub staged_path: PathBuf,
}

/// A complete, validated snapshot staged to temporary files.
///
/// The `TempDir` guard owns the staging directory and cleans it up on drop — every
/// success/error path. The records hold paths into that directory; they must not outlive
/// the guard.
///
/// ⚠ **NO `Debug` IMPL ON PURPOSE.** `StagedRecord::staged_path` and the record ids name
/// local temporary files and corpus identities; a derived `Debug` would let a test failure
/// or a log line print them. Every assertion on this type below uses an explicit `match`
/// on the error variant instead of `expect_err`'s `Debug`-bound formatting, so staged
/// payloads and paths never reach test output.
pub struct StagedSnapshot {
    /// The creation response's metadata.
    pub snapshot_id: String,
    /// The snapshot's high-water boundary — the Replace cursor boundary.
    pub base_version: i64,
    /// The snapshot's total record count.
    pub record_count: i64,
    /// The snapshot's validation digest.
    pub digest: String,
    /// How many snapshot pages were fetched, including the terminal empty page.
    pub pages: usize,
    /// Every record staged to a temporary file, in ordinal order.
    pub records: Vec<StagedRecord>,
    /// The staging directory guard. Drops clean up every temporary file.
    _staging: tempfile::TempDir,
}

/// Compute the canonical SHA-256 digest over a sequence of snapshot records, in the order
/// given. The definition is identical in Go and Rust: for each record in ordinal order,
/// concatenate `u32be(len(record_id)) || record_id UTF-8 || u64be(len(payload)) || raw
/// payload bytes || i64be(version) || u32be(len(canonical_timestamp)) || canonical_timestamp
/// UTF-8`. SHA-256 over that stream, hex encoded.
///
/// ⚠ **THE CLIENT HASHES THE EXACT TIMESTAMP STRING IT RECEIVED** — `updated_at` is rendered
/// by lever as UTC RFC3339 with exactly six fractional digits and a `Z` suffix, the canonical
/// form the digest is defined over, so no lossy timestamp parser is involved.
pub fn snapshot_digest(records: &[SnapshotRecord]) -> String {
    let mut hasher = sha2::Sha256::new();
    for record in records {
        let record_id = record.record_id.as_bytes();
        hasher.update((record_id.len() as u32).to_be_bytes());
        hasher.update(record_id);

        let payload = base64::engine::general_purpose::STANDARD
            .decode(&record.payload)
            .unwrap_or_default();
        hasher.update((payload.len() as u64).to_be_bytes());
        hasher.update(&payload);

        hasher.update(record.version.to_be_bytes());

        let ts = record.updated_at.as_bytes();
        hasher.update((ts.len() as u32).to_be_bytes());
        hasher.update(ts);
    }
    format!("{:x}", hasher.finalize())
}

/// Fetch, stage and validate a complete Lever corpus snapshot.
///
/// This is the entry point Replace calls before any local mutation. It:
///
/// 1. Creates a snapshot (`POST /v1/sync/snapshots`);
/// 2. Fetches every page (`GET /v1/sync/snapshots/{id}/records`), starting at
///    `after_ordinal=0` and using `next_ordinal` as the next exclusive cursor;
/// 3. Validates every page's metadata against the creation response;
/// 4. Stages each sealed record to a temporary file in a `TempDir`;
/// 5. Validates the accumulated count and canonical SHA-256 digest;
/// 6. Opens every staged record through the existing `open_payload` pipeline under the
///    current user/vault key, validating the seven supported kinds and skipping legacy
///    session/message/native records.
///
/// A portable `space_sync_key` is resolved against the local `space_sync_links` via
/// `db`: only keys with NO local mapping are unresolved (reported by count only, never
/// the key itself). A valid linked portable Space stages and validates normally.
///
/// ⚠ **NO LOCAL CORPUS WRITE OCCURS UNTIL THIS RETURNS `Ok`.** Every error path leaves the
/// local database untouched and cleans up the staging directory. A 404 mid-download (unknown,
/// foreign or replaced snapshot) is `SnapshotError::Incomplete` — never a live pull.
pub async fn fetch_and_stage_snapshot(
    db: &Db,
    client: &LeverClient,
    vault_key: &[u8; VAULT_KEY_SIZE],
    user_id: &str,
) -> Result<StagedSnapshot, SnapshotError> {
    let deadline = tokio::time::Instant::now() + WHOLE_SNAPSHOT_DEADLINE;

    // (1) CREATE THE SNAPSHOT.
    let created = tokio::time::timeout_at(deadline, client.create_snapshot())
        .await
        .map_err(|_| {
            SnapshotError::Transport(
                "the snapshot creation request exceeded the whole-snapshot deadline".into(),
            )
        })?
        .map_err(map_create_error)?;

    // (2) FETCH EVERY PAGE, STAGING EACH RECORD AS IT ARRIVES.
    let staging = tempfile::TempDir::new().map_err(|e| {
        SnapshotError::Transport(format!("could not create a staging directory: {e}"))
    })?;

    let mut staged: Vec<StagedRecord> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut space_sync_keys: HashSet<String> = HashSet::new();
    // The SHA-256 hasher is fed INCREMENTALLY as each record arrives — the whole
    // corpus is NEVER buffered in memory. Only the staged metadata (record id,
    // ordinal, version, timestamp, staging path) travels in memory; the sealed
    // payload bytes live on disk in the staging TempDir.
    let mut hasher = sha2::Sha256::new();
    let mut after_ordinal: i64 = 0;
    let mut pages = 0usize;

    loop {
        let page = tokio::time::timeout_at(
            deadline,
            client.snapshot_page(
                &created.snapshot_id,
                after_ordinal,
                STAGING_PAGE_LIMIT_BYTES,
            ),
        )
        .await
        .map_err(|_| {
            SnapshotError::Transport(
                "a snapshot page request exceeded the whole-snapshot deadline".into(),
            )
        })?
        .map_err(map_page_error)?;
        pages += 1;

        // Validate the page metadata against the creation response.
        validate_page_metadata(&created, &page)?;

        // Validate ordinal ordering within the page and check for duplicate ids.
        let mut last_ordinal = after_ordinal;
        for record in &page.records {
            if record.ordinal <= last_ordinal {
                return Err(SnapshotError::Incomplete(format!(
                    "records within a page must arrive in strictly ascending ordinal order \
                     (got ordinal {} after {})",
                    record.ordinal, last_ordinal
                )));
            }
            last_ordinal = record.ordinal;
            if !seen_ids.insert(record.record_id.clone()) {
                return Err(SnapshotError::Incomplete(
                    "a record id appears more than once in the snapshot".into(),
                ));
            }
        }

        // Stage each record to a temporary file, feeding the digest hasher as it
        // arrives. The payload bytes are decoded once, written to disk, and fed to
        // the hasher — they are NOT retained in memory.
        for record in &page.records {
            let payload = base64::engine::general_purpose::STANDARD
                .decode(&record.payload)
                .map_err(|e| {
                    SnapshotError::Invalid(format!("a record payload is not valid base64: {e}"))
                })?;
            let staged_path = staging
                .path()
                .join(format!("record-{}.bin", record.ordinal));
            std::fs::write(&staged_path, &payload)
                .map_err(|e| SnapshotError::Transport(format!("could not stage a record: {e}")))?;

            // Feed the canonical digest stream INCREMENTALLY: record id, payload,
            // version, timestamp — in ordinal order, exactly as the Go store folds.
            let record_id = record.record_id.as_bytes();
            hasher.update((record_id.len() as u32).to_be_bytes());
            hasher.update(record_id);
            hasher.update((payload.len() as u64).to_be_bytes());
            hasher.update(&payload);
            hasher.update(record.version.to_be_bytes());
            let ts = record.updated_at.as_bytes();
            hasher.update((ts.len() as u32).to_be_bytes());
            hasher.update(ts);

            // Collect portable keys only for supported synced kinds. Legacy records are
            // skipped during validation and must not make an otherwise valid snapshot
            // fail because an old payload carried an unresolved portable key.
            if let Some(key) =
                opened_space_sync_key(&payload, &record.record_id, vault_key, user_id)
            {
                let kind = open_payload(user_id, &record.record_id, vault_key, &payload)
                    .map(|opened| opened.kind)
                    .ok();
                if kind.is_some_and(|kind| {
                    matches!(
                        kind,
                        RecordKind::Stage
                            | RecordKind::WorkflowAction
                            | RecordKind::WorkflowEdge
                            | RecordKind::Task
                            | RecordKind::TaskArtifact
                            | RecordKind::SpaceConfig
                            | RecordKind::RemoteTaskSession
                    )
                }) {
                    space_sync_keys.insert(key);
                }
            }

            staged.push(StagedRecord {
                record_id: record.record_id.clone(),
                ordinal: record.ordinal,
                version: record.version,
                updated_at: record.updated_at.clone(),
                staged_path,
            });
        }

        // Cursor arithmetic: a non-advancing cursor when records were returned or
        // has_more=true is a torn page sequence — reject it rather than spin forever.
        if (!page.records.is_empty() || page.has_more) && page.next_ordinal <= after_ordinal {
            return Err(SnapshotError::Incomplete(format!(
                "a page returned records or has_more=true but next_ordinal ({}) did not \
                 advance past the input cursor ({})",
                page.next_ordinal, after_ordinal
            )));
        }

        after_ordinal = page.next_ordinal;
        if !page.has_more {
            break;
        }
    }

    // (5) VALIDATE THE ACCUMULATED COUNT AND DIGEST.
    if staged.len() as i64 != created.record_count {
        return Err(SnapshotError::Incomplete(format!(
            "the accumulated record count ({}) does not match the creation response's \
             record_count ({})",
            staged.len(),
            created.record_count
        )));
    }
    let computed_digest = format!("{:x}", hasher.finalize());
    if computed_digest != created.digest {
        return Err(SnapshotError::Incomplete(
            "the accumulated records' SHA-256 digest does not match the creation response's \
             digest"
                .into(),
        ));
    }

    // (6) OPEN AND VALIDATE EVERY STAGED RECORD THROUGH THE EXISTING PIPELINE.
    validate_staged_records(db, &staged, vault_key, user_id, &space_sync_keys)?;

    Ok(StagedSnapshot {
        snapshot_id: created.snapshot_id,
        base_version: created.base_version,
        record_count: created.record_count,
        digest: created.digest,
        pages,
        records: staged,
        _staging: staging,
    })
}

/// Map a creation-route error to a [`SnapshotError`].
fn map_create_error(error: LeverError) -> SnapshotError {
    match error {
        LeverError::SnapshotUnsupported { .. } => {
            SnapshotError::Unsupported("the deployment lacks the snapshot endpoint".into())
        }
        LeverError::SnapshotNotFound { .. } => {
            SnapshotError::Incomplete("the snapshot was not found at creation".into())
        }
        LeverError::Transport(e) => SnapshotError::Transport(e.to_string()),
        other => SnapshotError::Transport(other.to_string()),
    }
}

/// Map a page-route error to a [`SnapshotError`].
fn map_page_error(error: LeverError) -> SnapshotError {
    match error {
        // A 404 mid-download means the snapshot was replaced or is unknown/foreign. This is
        // INCOMPLETE — never a live pull, never an empty corpus.
        LeverError::SnapshotNotFound { .. } => SnapshotError::Incomplete(
            "the snapshot was replaced or is unknown/foreign mid-download (404)".into(),
        ),
        LeverError::SnapshotUnsupported { .. } => {
            SnapshotError::Unsupported("the deployment lacks the snapshot endpoint".into())
        }
        LeverError::Transport(e) => SnapshotError::Transport(e.to_string()),
        other => SnapshotError::Transport(other.to_string()),
    }
}

/// Validate that a page's metadata matches the creation response exactly.
fn validate_page_metadata(
    created: &SnapshotCreate,
    page: &SnapshotPage,
) -> Result<(), SnapshotError> {
    if page.snapshot_id != created.snapshot_id {
        return Err(SnapshotError::Incomplete(
            "a page echoed a different snapshot_id".into(),
        ));
    }
    if page.base_version != created.base_version {
        return Err(SnapshotError::Incomplete(
            "a page carried a different base_version".into(),
        ));
    }
    if page.record_count != created.record_count {
        return Err(SnapshotError::Incomplete(
            "a page carried a different record_count".into(),
        ));
    }
    if page.digest != created.digest {
        return Err(SnapshotError::Incomplete(
            "a page carried a different digest — the snapshot changed underneath the reader".into(),
        ));
    }
    Ok(())
}

/// Open one staged payload just far enough to read its portable `space_sync_key`, if the
/// row carries one. Returns `None` for a blob that will not open (the later validation
/// pass reports that as `Invalid`) or for a row without the key. The key is collected
/// during staging so the validation pass can report only the unresolved COUNT.
fn opened_space_sync_key(
    payload: &[u8],
    record_id: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    user_id: &str,
) -> Option<String> {
    let opened = open_payload(user_id, record_id, vault_key, payload).ok()?;
    opened
        .row
        .as_object()
        .and_then(|obj| obj.get("space_sync_key"))
        .and_then(|v| v.as_str())
        .map(String::from)
}

/// Open and validate every staged record through the existing `open_payload` pipeline.
///
/// The seven supported kinds are validated; legacy session/message/native records are
/// skipped and their local rows preserved. Any record that will not open, any unsupported
/// kind, or any portable `space_sync_key` with NO local `space_sync_links` mapping fails
/// the entire operation as [`SnapshotError::Invalid`] — before any local mutation. Only
/// the unresolved COUNT is reported, never a key itself.
fn validate_staged_records(
    db: &Db,
    staged: &[StagedRecord],
    vault_key: &[u8; VAULT_KEY_SIZE],
    user_id: &str,
    space_sync_keys: &HashSet<String>,
) -> Result<(), SnapshotError> {
    let mut portable_scopes = space_sync_keys.clone();

    for record in staged {
        let blob = std::fs::read(&record.staged_path).map_err(|e| {
            SnapshotError::Transport(format!("could not read a staged record: {e}"))
        })?;
        let opened = open_payload(user_id, &record.record_id, vault_key, &blob).map_err(|e| {
            SnapshotError::Invalid(format!(
                "a sealed record could not be opened under the current vault key: {e}"
            ))
        })?;

        if matches!(
            opened.kind,
            RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage
        ) {
            continue;
        }
        if !matches!(
            opened.kind,
            RecordKind::Stage
                | RecordKind::WorkflowAction
                | RecordKind::WorkflowEdge
                | RecordKind::Task
                | RecordKind::TaskArtifact
                | RecordKind::SpaceConfig
                | RecordKind::RemoteTaskSession
        ) {
            return Err(SnapshotError::Invalid(
                "a record has an unsupported kind".into(),
            ));
        }

        let cells: Vec<(String, serde_json::Value)> = opened
            .row
            .as_object()
            .ok_or_else(|| SnapshotError::Invalid("the envelope's `row` is not an object".into()))?
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let deleted = cells
            .iter()
            .find(|(name, _)| name == "deleted")
            .and_then(|(_, value)| value.as_bool())
            .unwrap_or(false);
        let replace_record = ReplaceRecord {
            record_id: record.record_id.clone(),
            kind: opened.kind,
            cells: cells.clone(),
            deleted,
        };
        db.validate_replace_record(&replace_record)
            .map_err(|error| SnapshotError::Invalid(error.to_string()))?;

        let parts = crate::lever::ids::split_record_id(&record.record_id)
            .map_err(|_| SnapshotError::Invalid("a record id is malformed".into()))?;
        if parts.kind != opened.kind || !valid_record_id_shape(opened.kind, &parts.components) {
            return Err(SnapshotError::Invalid(
                "a record id does not match its kind and key shape".into(),
            ));
        }

        let payload_key = cell_text(&cells, "space_sync_key");

        match opened.kind {
            RecordKind::Task => {
                let scope = payload_key
                    .map(str::to_string)
                    .or_else(|| (!parts.subject.is_empty()).then(|| parts.subject.clone()));
                let Some(scope) = scope else {
                    return Err(SnapshotError::Invalid(
                        "a Task record has no Space scope".into(),
                    ));
                };
                if payload_key.is_none() && !looks_like_legacy_path(&scope) {
                    portable_scopes.insert(scope);
                }
            }
            RecordKind::Stage | RecordKind::SpaceConfig => {
                let scope = payload_key.map(str::to_string).or_else(|| {
                    parts
                        .components
                        .first()
                        .filter(|scope| !scope.is_empty())
                        .cloned()
                });
                let Some(scope) = scope else {
                    return Err(SnapshotError::Invalid(
                        "a scoped record has no Space scope".into(),
                    ));
                };
                if payload_key.is_none() && !looks_like_legacy_path(&scope) {
                    portable_scopes.insert(scope);
                }
            }
            RecordKind::WorkflowAction | RecordKind::WorkflowEdge => {
                if let Some(key) = payload_key {
                    portable_scopes.insert(key.to_string());
                } else if !deleted {
                    let path = cell_text(&cells, "space_path").ok_or_else(|| {
                        SnapshotError::Invalid("a workflow record has no Space scope".into())
                    })?;
                    if !looks_like_legacy_path(path) {
                        portable_scopes.insert(path.to_string());
                    }
                }
            }
            RecordKind::TaskArtifact | RecordKind::RemoteTaskSession => {
                let task_id = cell_text(&cells, "task_id")
                    .map(str::to_string)
                    .or_else(|| parts.components.first().cloned());
                if task_id.as_deref().is_none_or(str::is_empty) {
                    return Err(SnapshotError::Invalid(
                        "a child record has no parent Task".into(),
                    ));
                }
                if let Some(key) = payload_key {
                    portable_scopes.insert(key.to_string());
                }
            }
            _ => unreachable!(),
        }
    }

    let mut unresolved = 0usize;
    for scope in portable_scopes {
        let linked = db
            .local_space_path_for_sync_key(&scope)
            .map_err(|e| SnapshotError::Transport(format!("could not resolve a scope: {e}")))?;
        if linked.is_none() {
            unresolved += 1;
        }
    }
    if unresolved > 0 {
        return Err(SnapshotError::Invalid(format!(
            "{} portable Space scope(s) could not be resolved to a local Space; link the \
             required Spaces before Replace",
            unresolved
        )));
    }

    Ok(())
}

fn valid_record_id_shape(kind: RecordKind, components: &[String]) -> bool {
    match kind {
        RecordKind::Task
        | RecordKind::SpaceConfig
        | RecordKind::WorkflowAction
        | RecordKind::WorkflowEdge => components.len() == 1 && !components[0].is_empty(),
        RecordKind::Stage => {
            components.len() == 2 && !components[0].is_empty() && !components[1].is_empty()
        }
        RecordKind::TaskArtifact => {
            components.len() == 2 && components.iter().all(|part| !part.is_empty())
        }
        RecordKind::RemoteTaskSession => {
            components.len() == 3 && components.iter().all(|part| !part.is_empty())
        }
        _ => false,
    }
}

fn cell_text<'a>(cells: &'a [(String, serde_json::Value)], name: &str) -> Option<&'a str> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_str())
}

fn looks_like_legacy_path(scope: &str) -> bool {
    scope.starts_with('/') || scope.starts_with("\\\\") || scope.contains(":\\") || scope == "C:"
}
