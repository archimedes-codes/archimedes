//! The WRITE-BACK: a pulled record becomes a row in this machine's corpus.
//!
//! This is the defect the pull had and this file closes: `open_payload` →
//! [`OpenedRecord`] had ZERO non-test callers, so a pull downloaded the corpus,
//! advanced the cursor, and threw every record away — permanently, because the pull
//! is forward-only and the cursor had already moved past them.
//!
//! ⚠ THE ORDER IS **KIND** ORDER AND NOT SERVER VERSION ORDER: `sessions` →
//! `messages` → `native_messages` → `stages` → `tasks` → `task_artifacts`. The
//! constraint is real and not a preference: `create_task` ERRORS on an absent
//! `stage_slug`, `messages` and `native_messages` carry `REFERENCES sessions(id)`
//! with the `foreign_keys` pragma live, and `task_artifacts` keys on a `task_id` that
//! must exist. Sorting by version would put a message before its session and every
//! such record would be a constraint error.
//!
//! ⚠ A RECORD WHOSE PARENT IS MISSING IS PARKED, NOT REFUSED AND NOT DROPPED. The pull
//! is strictly forward-only (`pull_pages` persists `next_cursor` on `Ok`), so a record
//! parked during cycle N is never re-requested by cycle N+1 — "left for a later cycle"
//! with nowhere to live is the same permanent loss as dropping it, which is why
//! `lever_parked` exists at all. The drain runs FIRST on every cycle, before the dirty
//! set is touched, and each parked row's SEALED blob is re-opened and handed back
//! through this same path.
//!
//! ⚠ THE PARK HOLDS THE SEALED BLOB AND NEVER AN [`OpenedRecord`]. Re-sealing would
//! rebuild the AAD from a DIFFERENT `record_id` and store a row that authenticates
//! under an id the server never saw — undecryptable by the only reader that can read
//! it. The blob travels verbatim and is re-opened on the drain.
//!
//! THE CONFLICT RULE IS DECISION 3, and it applies to TWO KINDS ONLY. `tasks` and
//! `task_artifacts` have `updated_at` on both sides, so lever's RFC 3339 stamp is
//! parsed into epoch millis and compared: an OLDER pull keeps the local row, appends
//! to `conflicts`, and marks the local version dirty so it goes back out. The other
//! four kinds have NO local `updated_at` — `sessions`, `messages` and
//! `native_messages` carry `created_at` only, and `stages` carries NEITHER — so they
//! are last-write-wins with NO conflict entry, and that is a fact about the columns
//! rather than a policy choice. See [`rfc3339_to_epoch_millis`] for the parse's
//! failure arm, which is stated there and is the difference between "no conflict" and
//! "every local edit conflicts forever".

use base64::Engine as _;

use crate::lever::client::types::PulledRecord;
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::schema::RecordKind;
use crate::storage::{ApplyWrite, Db};

use super::seal::{open_payload, SealError};
use super::SyncError;

/// How one batch of pulled records landed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplyOutcome {
    /// Records that reached a corpus table.
    pub applied: usize,
    /// TOMBSTONES WHOSE DELETE LANDED, their ids listed in [`Self::deleted_records`].
    ///
    /// ⚠ A SEPARATE COUNTER AND NOT A SECOND `applied`, because the two are different
    /// facts and a caller reports them differently: a delete writes no row, and its id
    /// has to be kept out of the set that landed (see `apply_pulled`'s `landed` block).
    ///
    /// AND A TOMBSTONE IS NEVER "NOTHING TO DO" — the difference is a resurrection.
    /// lever has no delete verb, so a delete travels as a record whose payload says so
    /// (ADR 0147 §4), and a pull that only OBSERVED one left the row here, in the dirty
    /// queue, to be pushed back under its original `record_id` on the next cycle. A
    /// tombstone that acted on NOTHING is `refused`, so the residue is visible rather
    /// than silently undone.
    pub deleted: usize,
    /// The record ids whose local row a tombstone DELETED.
    ///
    /// Kept apart from the counts for one reason: `apply_pulled` clears `lever_dirty` for
    /// everything it LANDED, and a delete's row is already GONE — there is no local
    /// version to push and nothing to acknowledge.
    pub deleted_records: Vec<String>,
    /// Records that are not new rows and not deletes: a row whose parent is not here
    /// yet, which is therefore PARKED rather than refused.
    pub skipped: usize,
    /// Records this build could not read: an unknown `envelope.v` (ADR 0147 §3 —
    /// refused, never guessed), a blob that will not open, or a row whose shape is not
    /// the shape it claims. A refusal is LOUD and the pull continues past it.
    pub refused: usize,
    /// Records whose local row was NEWER, as `record_id`s. The local row was kept and
    /// marked dirty, so the local version goes back out on the next push.
    pub conflicts: Vec<String>,
}

/// Apply `records`, in KIND ORDER, to `db`.
///
/// THE ONE ENTRY POINT, and it is called TWICE per cycle by the engine: once with the
/// page as it lands, and once by the park drain with the rows that re-opened.
///
/// ⚠ THE ARGUMENTS ARE `(db, user_id, vault_key)` AND NOT AN ENGINTE, and the reason is
/// a borrow one rather than a taste one: `SyncEngine<'a>` holds `db: &'a Db`, so
/// passing the engine through would borrow `db` twice through two lifetimes the
/// compiler cannot unify at the call. The three values are exactly what the engine
/// would have handed over, and the engine's own call site reads
/// `apply_pulled(self.db, self.user_id, &self.vault_key, page.records)`.
///
/// ⚠ THE RETURNED `conflicts` ARE THE LOCAL VERSIONS THE PULL LOST TO, and marking
/// them dirty is what makes that recoverable: the next push carries the local row, so
/// a conflict costs a round trip rather than an edit.
pub fn apply_pulled(
    db: &Db,
    user_id: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    records: &[PulledRecord],
) -> Result<ApplyOutcome, SyncError> {
    let mut opened: Vec<OpenedRecord> = Vec::with_capacity(records.len());
    let mut parked_ids: Vec<String> = Vec::new();
    let mut outcome = ApplyOutcome::default();
    for record in records {
        match open_sealed(user_id, vault_key, record) {
            Ok(Opened::Record(row)) => opened.push(*row),
            Ok(Opened::Tombstone) => {
                // ⚠ THE DELETE HAPPENS HERE AND NOT IN A LATER PASS, and the reason is
                // the one this whole function exists for: the row this tombstone names is
                // a LIVE LOCAL ROW on this device, it is in the dirty queue, and a pull
                // that only observed the delete left it there to be pushed back under its
                // original `record_id` — resurrecting the record for every device.
                //
                // THE RESIDUE IS `refused` AND NOT `skipped`, because a tombstone whose
                // row was already gone, or whose id names no row this build can key, has
                // done nothing: counting it as a landed delete would clear a dirty row
                // for a record the pull merely watched.
                match db.apply_tombstone(&record.record_id) {
                    Ok(ApplyWrite::Deleted { record_id }) => {
                        outcome.deleted += 1;
                        outcome.deleted_records.push(record_id);
                    }
                    Ok(other) => {
                        crate::agent::debuglog::log(&format!(
                            "lever: tombstone {} acted on nothing — {other:?} — THE RESIDUE \
                             IS HERE ON PURPOSE: a delete that landed nowhere is a refusal, not \
                             a skip",
                            record.record_id
                        ));
                        outcome.refused += 1;
                    }
                    Err(error) => {
                        crate::agent::debuglog::log(&format!(
                            "lever: tombstone {} could not be applied — {error} — the row it \
                             names is STILL HERE and its queue row is untouched",
                            record.record_id
                        ));
                        outcome.refused += 1;
                    }
                }
            }
            Err(reason) => {
                crate::agent::debuglog::log(&format!(
                    "lever: record {} was refused on the way in — {reason}",
                    record.record_id
                ));
                outcome.refused += 1;
            }
        }
    }
    // ⚠ KIND ORDER, NOT VERSION ORDER — see this file's header for the three
    // constraints that make it a requirement.
    for kind in KIND_ORDER {
        let batch: Vec<&OpenedRecord> = opened.iter().filter(|row| row.kind == kind).collect();
        if batch.is_empty() {
            continue;
        }
        for row in batch {
            match land(db, row) {
                Ok(ApplyWrite::Written { .. }) => outcome.applied += 1,
                // UNREACHABLE TODAY — a tombstone carries no cells and is deleted in the
                // OPEN loop above — and answered rather than ignored, because the writer
                // that returns it is the same verb the open loop calls and a new arm that
                // silently counted as "written" would be the resurrection again.
                Ok(ApplyWrite::Deleted { record_id }) => {
                    outcome.deleted += 1;
                    outcome.deleted_records.push(record_id);
                }
                Ok(ApplyWrite::Conflict { record_id, .. }) => {
                    // THE LOCAL ROW WON, and the recovery is a MARK: the local version
                    // goes back out on the next push, so the conflict resolves by
                    // round trip rather than by an edit nobody made.
                    mark_local_dirty(db, row, &record_id);
                    outcome.conflicts.push(record_id);
                    outcome.skipped += 1;
                }
                Ok(ApplyWrite::Rejected(reason)) => {
                    // The writer refused the row's own shape — a key column absent or of
                    // the wrong type. Loud, and the pull continues.
                    crate::agent::debuglog::log(&format!(
                        "lever: record {} was refused by its own writer — {reason} — the row \
                         is untouched and its queue row is untouched",
                        row.record_id
                    ));
                    outcome.refused += 1;
                }
                Ok(ApplyWrite::Parked) => {
                    // NOT a refusal: the parent is not here YET. The SEALED blob is
                    // parked verbatim and the drain re-opens it when the parent lands.
                    let payload = row.payload.clone();
                    let parked = db.park(
                        &row.record_id,
                        row.kind,
                        &payload,
                        "the parent row had not arrived when this record did",
                    );
                    if parked.is_err() {
                        // A park that fails is a record this cycle cannot keep, and
                        // saying so is the difference between a lost record and a
                        // logged one. It is NOT counted as refused: the record was
                        // read and understood, and the loss is the park's.
                        crate::agent::debuglog::log(&format!(
                            "lever: record {} could not be parked and is LOST for this \
                             cycle — {parked:?}",
                            row.record_id
                        ));
                    }
                    parked_ids.push(row.record_id.clone());
                    outcome.skipped += 1;
                }
                Err(error) => {
                    crate::agent::debuglog::log(&format!(
                        "lever: record {} could not be written — {error}",
                        row.record_id
                    ));
                    outcome.refused += 1;
                }
            }
        }
    }
    // THE QUEUE'S OTHER END, and it is EXACTLY THE APPLIED SET — no more. `apply_pulled`
    // never selects `lever_dirty`; it only tells the queue what it finished with, and
    // the rule is that a record leaves the queue only once it has LANDDED:
    //
    // - a record that LANDED is cleared, which is the whole point;
    // - a record that was REFUSED stays dirty, so a later cycle tries it again;
    // - a record that was PARKED stays dirty TOO, and that is deliberate: the parked row
    //   is what the drain re-opens, and the dirty row is what makes the record visible to
    //   a push as well. Clearing it here would leave a record the pull understands and
    //   the queue has forgotten — the same permanent loss the park exists to prevent, on
    //   the other side of the queue.
    // - a CONFLICT is cleared, because the local row won and the pulled copy is spent;
    //   the LOCAL version was marked dirty above, so it goes back out.
    //
    // ⚠ AND A TOMBSTONE IS NOT IN THIS SET AT ALL, because it never reaches `opened`: a
    // delete is handled in the OPEN loop above the kind pass, and its row is GONE — there
    // is no local version to push and nothing to acknowledge. That absence is the
    // difference between a delete that landed and one that was observed: a tombstone
    // that acted on nothing is `refused`, stays dirty, and leaves the residue visible.
    let landed: Vec<&str> = opened
        .iter()
        .filter(|row| {
            !outcome
                .conflicts
                .iter()
                .any(|record_id| record_id == &row.record_id)
                && !parked_ids
                    .iter()
                    .any(|record_id| record_id == &row.record_id)
        })
        .map(|row| row.record_id.as_str())
        .collect();
    db.clear_dirty(&landed)?;
    Ok(outcome)
}

/// The apply order: parents before children, and the six kinds in dependency order.
const KIND_ORDER: [RecordKind; 6] = [
    RecordKind::Session,
    RecordKind::Message,
    RecordKind::NativeMessage,
    RecordKind::Stage,
    RecordKind::Task,
    RecordKind::TaskArtifact,
];

/// One record that came off the wire and opened.
struct OpenedRecord {
    record_id: String,
    kind: RecordKind,
    cells: Vec<(String, serde_json::Value)>,
    /// lever's `updated_at`, parsed into epoch millis — `i64::MAX` when it did not
    /// parse, which reads as "newer than anything" so the record APPLIES (see
    /// [`rfc3339_to_epoch_millis`]'s failure arm, which states why the other direction
    /// is the one that loses).
    updated_at: i64,
    /// THE SEALED BLOB AS THE WIRE SENT IT, base64 and verbatim, kept only so a
    /// record whose parent is missing can be PARKED without re-sealing it.
    ///
    /// ⚠ RE-SEALING WOULD BE THE BUG: the AAD's second half is the `record_id`, so a
    /// re-sealed blob authenticates under an id the server never saw and the parked row
    /// would be undecryptable by the only reader that can read it.
    payload: String,
}

/// What [`open_sealed`] answered with: a row, or a tombstone that has no row.
enum Opened {
    Record(Box<OpenedRecord>),
    Tombstone,
}

/// Open one sealed blob, or say why it could not be opened.
///
/// THE TOMBSTONE ARM IS WHY THIS IS NOT A `Result<Opened, _>`: lever has no delete
/// verb, so a delete travels as a record whose payload says `{"deleted": true}`
/// (ADR 0147 §4). It OPENS — the crypto and the envelope are real — and there is no
/// row to write, so it is `skipped` and not `applied`. Counting it as `refused` would
/// put a delete the server sent deliberately next to a blob this build cannot read,
/// and the two want different answers from a human.
fn open_sealed(
    user_id: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    record: &PulledRecord,
) -> Result<Opened, String> {
    let blob = base64::engine::general_purpose::STANDARD
        .decode(record.payload.as_str())
        .map_err(|error| format!("the payload is not base64 ({error})"))?;
    let opened = open_payload(user_id, &record.record_id, vault_key, &blob).map_err(seal_reason)?;
    let deleted = opened
        .row
        .get("deleted")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    if deleted {
        return Ok(Opened::Tombstone);
    }
    let cells = match opened.row.as_object() {
        Some(map) => map
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        None => return Err("the envelope's `row` is not an object".to_string()),
    };
    Ok(Opened::Record(Box::new(OpenedRecord {
        record_id: opened.record_id,
        kind: opened.kind,
        cells,
        updated_at: rfc3339_to_epoch_millis(&record.updated_at),
        payload: record.payload.clone(),
    })))
}

/// Land one opened record through the writer for its kind.
fn land(db: &Db, row: &OpenedRecord) -> Result<ApplyWrite, SyncError> {
    match row.kind {
        RecordKind::Session => db.apply_session(&row.cells).map_err(SyncError::from),
        RecordKind::Message => db.apply_message(&row.cells).map_err(SyncError::from),
        RecordKind::NativeMessage => db.apply_native_message(&row.cells).map_err(SyncError::from),
        RecordKind::Stage => db.apply_stage(&row.cells).map_err(SyncError::from),
        RecordKind::Task => db
            .apply_task(&row.cells, row.updated_at)
            .map_err(SyncError::from),
        RecordKind::TaskArtifact => db
            .apply_task_artifact(&row.cells, row.updated_at)
            .map_err(SyncError::from),
    }
}

/// Mark the LOCAL version of a conflicting row dirty, so it goes back out.
///
/// ⚠ THE MARKER IS BUILT BY [`crate::storage::LeverMarker::of`] AND NOT BY A STRUCT
/// LITERAL, for the reason the marker's own doc gives: a literal here is a SECOND
/// spelling of what a marker means, and every field added to it is a field this site
/// silently gets wrong (it would not compile once, and that is the only reason this
/// sentence is worth reading). The record id is the WRITER's, which is why
/// `apply_task` / `apply_task_artifact` now build it through `task_record_id` /
/// `artifact_record_id`: a marker under an id `split_record_id` reads as an unknown
/// kind is refused, and the local version never goes back out — the opposite of what
/// this function's name promises.
fn mark_local_dirty(db: &Db, row: &OpenedRecord, record_id: &str) {
    let _ = db.mark_dirty(&crate::storage::LeverMarker::of(record_id, row.kind));
}

/// Parse lever's RFC 3339 `updated_at` into EPOCH MILLIS, the unit every `*_at`
/// column in `archimedes.db` uses.
///
/// ⚠ THE FAILURE ARM IS `i64::MAX` — "NO CONFLICT" — and it is the other
/// direction that would be a disaster. Every comparison in `apply_task` /
/// `apply_task_artifact` is `pulled < local`, so a stamp this build cannot read has to
/// land on the side that APPLIES: `i64::MAX` reads as "newer than anything", the record
/// applies and the local row is overwritten — one wrong write, recoverable by the next
/// pull.
///
/// ⚠ AND THE SYMMETRY THIS PARAGRAPH USED TO CLAIM **DOES NOT EXIST**. It read
/// "`i64::MIN` reads as not older than anything and the record applies", which is the
/// opposite of what `i64::MIN` means to `pulled < local`: it reads as INFINITELY OLD, so
/// every local edit of that record becomes a permanent conflict, the record is marked
/// dirty forever, and the queue never drains. A future reader following that sentence
/// would reintroduce exactly the stuck-queue outcome this plan forbids, which is why the
/// sentinel is named here as `i64::MAX` and the reason is spelled out at both ends.
///
/// THE PARSE IS HAND-ROLLED AND NOT A DEPENDENCY, because this repo adds no new
/// dependency and `chrono`/`time` are not direct ones. It accepts the shape lever
/// actually emits — a date, a `T`, a time with a fractional part, and either `Z` or a
/// `±HH:MM` offset — and refuses everything else through the arm above rather than
/// guessing at a timezone.
pub fn rfc3339_to_epoch_millis(stamp: &str) -> i64 {
    // ⚠ `i64::MAX`, AND THE DIRECTION IS THE WHOLE ANSWER. Every comparison in
    // `apply_task` / `apply_task_artifact` is `pulled < local`, so a stamp this build
    // cannot read has to land on the side that APPLIES:
    //
    // - `i64::MAX` reads as "newer than anything", the record applies, and the local row
    //   is overwritten — one wrong write, recoverable by the next pull;
    // - `i64::MIN` reads as "older than anything", so EVERY local edit of that record
    //   becomes a permanent conflict, the record is marked dirty forever, and the queue
    //   never drains.
    //
    // The first is a bounded loss and the second is a stuck queue with no diagnostic, so
    // the parse's failure arm is the former. `db/lever_apply.rs` states the same rule at
    // its own conflict arms, reached by a park carrying no wire stamp at all.
    parse(stamp).unwrap_or(i64::MAX)
}

/// The parse itself, as an `Option`, so every refusal is ONE `unwrap_or` at the
/// boundary above rather than a `?` in a function that returns `i64`.
fn parse(stamp: &str) -> Option<i64> {
    let bytes = stamp.as_bytes();
    // `YYYY-MM-DDTHH:MM:SS` is 19 bytes and the shortest form accepted; a shorter one
    // cannot carry a date, a `T` and a clock.
    if bytes.len() < 20 {
        return None;
    }
    let (date, rest) = stamp.split_once(['T', 't'])?;
    let (year, month, day) = split_three(date, '-')?;
    let (time, offset) = match rest.split_once(['Z', 'z']) {
        Some((time, "")) => (time, 0),
        // A `Z` with anything behind it is not a UTC designator.
        Some(_) => return None,
        // No designator at all: treated as UTC rather than refused, because a naive
        // local stamp is still a stamp and the alternative is "no conflict" for a record
        // whose server wrote a local time.
        None => match rest.rsplit_once(['+', '-']) {
            Some((time, offset)) if offset.len() == 5 => (time, parse_offset(offset)?),
            _ => (rest, 0),
        },
    };
    let (hour, minute, second) = split_clock(time)?;
    let days = days_from_civil(year, month, day)?;
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    Some(seconds * 1_000 - offset * 60_000)
}

/// `HH:MM:SS` plus an optional fractional part, as `(hour, minute, second)`.
fn split_clock(time: &str) -> Option<(i64, i64, i64)> {
    let head = time.split('.').next().unwrap_or(time);
    let mut parts = head.split(':');
    let hour = parts.next().and_then(|part| part.parse::<i64>().ok())?;
    let minute = parts.next().and_then(|part| part.parse::<i64>().ok())?;
    let second = parts.next().and_then(|part| part.parse::<i64>().ok())?;
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some((hour, minute, second))
}

/// `±HH:MM` as MINUTES behind UTC, or `None` for anything else.
fn parse_offset(offset: &str) -> Option<i64> {
    let (hours, minutes) = offset.split_once(':')?;
    let hours = hours.parse::<i64>().ok()?;
    let minutes = minutes.parse::<i64>().ok()?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    Some(hours * 60 + minutes)
}

/// `YYYY-MM-DD` as three numbers, or `None`.
fn split_three(date: &str, separator: char) -> Option<(i64, i64, i64)> {
    let mut parts = date.split(separator);
    let year = parts.next().and_then(|part| part.parse::<i64>().ok())?;
    let month = parts.next().and_then(|part| part.parse::<i64>().ok())?;
    let day = parts.next().and_then(|part| part.parse::<i64>().ok())?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some((year, month, day))
}

/// Days from 1970-01-01 to `y-m-d` — Howard Hinnant's `days_from_civil`, the
/// calendar arithmetic a timestamp parse needs and the one thing a hand-rolled parse
/// cannot get right by counting.
fn days_from_civil(year: i64, month: i64, day: i64) -> Option<i64> {
    let year = if month <= 2 { year - 1 } else { year };
    let era = div_floor(year, 400);
    let year_of_era = year - era * 400;
    let month_shifted = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_shifted + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

/// Euclidean division, so a negative year floors the same way the algorithm needs.
fn div_floor(numerator: i64, denominator: i64) -> i64 {
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    if (remainder < 0) != (denominator < 0) {
        quotient - 1
    } else {
        quotient
    }
}
/// Why a blob could not be opened, as the sentence the log line carries.
///
/// ⚠ THE FOUR ARMS ARE ONE FACT SEEN FROM FOUR SIDES — not ours, not this record's,
/// not intact, or not a version this build knows — and
/// [`SealError`]'s `Crypto` arm deliberately does not say which. The sentence therefore
/// names the arm it came from and nothing more, because inventing a distinction the
/// crypto layer refuses to make would be the guess this refusal exists to prevent.
fn seal_reason(error: SealError) -> String {
    match error {
        SealError::UnknownSchemaVersion(version) => format!(
            "the payload arrived at schema version {version} and this build knows only \
             {KNOWN} — refused, not guessed",
            KNOWN = crate::lever::schema::PAYLOAD_SCHEMA_VERSION
        ),
        other => other.to_string(),
    }
}

// ── the tests ─────────────────────────────────────────────────────────────────
//
// THE TEST TREE IS A `tests/` MIRROR, and that is ADR 0112's own arithmetic rather
// than a preference: this file crossed a share of the 800-code-line production gate the
// moment the drain landed, and a cut-at-`#[cfg(test)]` ratchet can be satisfied by
// MOVING code into the test module — so the sanctioned answer to that red is a
// `tests/` child, which classifies as the TEST class in its own right under its own
// 1,000 gate. `seal.rs` is the in-unit precedent, attaching `tests/seal.rs` by
// `#[path]` for exactly this reason.

#[cfg(test)]
#[path = "tests/apply.rs"]
mod apply_tests;

// THE READ SIDE OF THE TOMBSTONE IS ITS OWN CHILD, on ADR 0113's subject rule and for the
// same reason `tests/seal.rs` and `tests/apply.rs` are: the DELETE arm is six kinds, both
// `message` spellings and a full cycle that proves a deleted row does not come back, which
// is a fixture and not an assertion beside the write-back's. `tests/tombstone.rs` (attached
// by `engine.rs`) pins the WRITE side's grammar; this one pins what the read side DOES with
// the id it receives.
#[cfg(test)]
#[path = "tests/tombstone_read.rs"]
mod tombstone_read_tests;
