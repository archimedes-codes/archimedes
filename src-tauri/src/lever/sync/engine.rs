//! The ENGINE: one install's corpus, one device credential, one vault key — and the
//! two passes that move between them.
//!
//! This is the sibling a caller holds. The three things it delegates are
//! [`super::seal`] (a row becomes a wire record), [`super::batch`] (two bounds decide
//! when a push goes) and [`super::walk`] (six tables, one page at a time); the pull half
//! is [`super::cursor`], because the cursor is a subject and not a method.
//!
//! ⚠ THE TWO PASSES ARE NOT THE SAME OPERATION AND MUST NOT BE MERGED. [`SyncEngine::seed`]
//! is the FIRST PASS — the whole corpus, pushed, and it does NOT touch the cursor, because
//! the cursor is the PULL's position and a device that has pushed and never pulled has no
//! position to speak of. [`SyncEngine::sync_once`] is a CYCLE — push what the caller names
//! as dirty, then pull every page. A seed that advanced the cursor would mark a corpus as
//! synced that was never pulled, and the next cycle would skip it forever.
//!
//! ⚠ AND THERE IS NO DIRTY SET. 6a shipped a cursor and no dirt table, and a `SCHEMA`
//! change is not this task's to make, so `dirty` is the caller's to supply and is empty on
//! a first cycle. Recorded as the deviation it is rather than papered over with a table
//! nobody asked for.

use crate::lever::client::http::LeverClient;
use crate::lever::client::types::{PullPage, PushRecord};
use base64::Engine as _;

use crate::lever::crypto::{self, VAULT_KEY_SIZE};
use crate::lever::ids;
use crate::lever::schema::{self, RecordKind};
use crate::storage::{ApplyWrite, Db};

use super::apply::apply_pulled;
use super::batch::{PushBatch, SealedRecord, DEFAULT_PUSH_BUDGET};
use super::cursor::{Page, PullSummary, DEFAULT_PULL_LIMIT_BYTES};
use super::seal::{fresh_nonce, open_payload, CorpusRow, SealError};
use super::walk;
use super::{into_push_records, now_millis, SyncError, CORPUS_PAGE_ROWS};

/// How many dirty rows one cycle pushes.
///
/// The same 6a figure the corpus walk pages at, for the same reason: the bound exists so
/// one call cannot allocate the queue, and a cycle that reads the whole dirty set would
/// be the read `LEVER_SYNC_PAGE_ROWS` exists to prevent.
const PUSH_DIRTY_PAGE_ROWS: i64 = 2_000;

/// What ONE [`SyncEngine::sync_once`] cycle did.
///
/// A cycle is four passes and the counts are per pass, because a caller reporting on a
/// sync has to be able to say which of them moved: a cycle that pushed nothing and
/// applied nothing is a different fact from one that pushed nothing and applied a
/// hundred parked records.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncCycle {
    /// How many records the park drain APPLIED — the records whose parent arrived.
    pub parked_drained: usize,
    /// How many records the push SENT. ⚠ **A RECORD THAT WAS NOT SEALED IS NEVER COUNTED
    /// HERE**: `pushed` is the number of ids that went out over the wire, and a row the
    /// engine could not seal was never sent — counting it here is what made a cycle that
    /// pushed nothing report a push.
    pub pushed: usize,
    /// ⚠ **HOW MANY DIRTY MARKERS WERE DROPPED BECAUSE THEIR LOCAL ROW IS GONE** — the only
    /// failure a cycle may acknowledge. Their edit is SPENT (the row they named no longer
    /// exists locally, and nothing can push a row that is not there), so the marker is
    /// cleared and the loss is COUNTED HERE rather than folded into [`Self::pushed`], which
    /// would report a loss as a success.
    pub gone: usize,
    /// ⚠ **HOW MANY DIRTY ROWS WERE LEFT ON THE QUEUE BECAUSE THEY COULD NOT BE SEALED** —
    /// an unparseable record id, or a row whose read answered a page the row may sit past.
    /// The marker STAYS, so the local edit is not lost, and this count is what makes a row
    /// that keeps failing visible instead of silent.
    pub failed: usize,
    /// How many records the pull APPLIED.
    pub applied: usize,
    /// How many records the pull DELETED — successful tombstones whose local row was
    /// removed. A SEPARATE COUNTER AND NOT A SECOND `applied`: a delete writes no row.
    pub deleted: usize,
    /// How many records the pull skipped: a tombstone, a record parked for a missing
    /// parent, or a local row that won a conflict.
    pub skipped: usize,
    /// How many records the pull REFUSED — an unknown `envelope.v`, a blob that will
    /// not open, a row whose shape is not the shape it claims.
    pub refused: usize,
    /// The `record_id`s whose LOCAL row was newer than the pulled one. The local row was
    /// kept and marked dirty, so it goes back out on the next push.
    pub conflicts: Vec<String>,
    /// The cursor the last page named — now stored, and the position the next cycle
    /// starts from.
    pub cursor: i64,
    /// How many pull requests the cycle spent.
    pub pages: usize,
}

/// What sealing ONE dirty row for the push answered — and THE REASON IS THE POINT, because
/// the two failures are different facts and a caller that cannot tell them apart destroys a
/// local edit.
///
/// ⚠ **THE OLD SHAPE WAS A BARE `Option<SealedRecord>`, and its `None` meant two things at
/// once**: "the local row is gone" and "this build could not read or seal the row". The
/// caller cleared the marker on BOTH, so a row the corpus read failed to reach left the
/// durable queue with no record ever sent — and `lever_dirty` has no re-entry path, lever
/// has no delete verb and no GC, so the edit was gone with no server-side repair either.
#[derive(Debug)]
pub(super) enum SealOutcome {
    /// The row was read and sealed; the record is ready to push.
    Sealed(SealedRecord),
    /// ⚠ **THE LOCAL ROW DOES NOT EXIST**, so the marker names a row nothing can push and
    /// its edit is spent. The ONLY answer a cycle may acknowledge, counted as
    /// [`SyncCycle::gone`] rather than as a push so the loss is visible.
    RowGone(String),
    /// ⚠ **THE ROW COULD NOT BE SEALED OR COULD NOT BE REACHED, and the marker STAYS.**
    /// Carries its reason, because "could not be sealed" with no reason is the sentence this
    /// defect hid behind.
    SealFailed(String),
}

/// THE REFUSAL FOR "THE ROW MAY SIT PAST THIS PAGE", spelled once so all six arms say it
/// the same way.
///
/// ⚠ **WHY THIS IS AN ERROR AND NOT AN ABSENCE.** A dirty row is read through a KEYSET read
/// (`WHERE <key> > ? … ORDER BY <key> ASC LIMIT ?`), and a page that came back FULL means
/// the table has more rows behind it. Answering "not found" there would be the old defect
/// with a bigger threshold: a transcript recorded behind 85,816 earlier messages is ordinary
/// data at these sizes — `storage::db`'s own page-bound doc measures the corpus at exactly
/// that — and `RowGone` CLEARS the marker, which on a queue with no re-entry path, against a
/// lever with no delete verb and no GC, is the edit gone forever.
///
/// So the arm refuses, the caller's [`SealOutcome::SealFailed`] keeps the marker, and the row
/// is retried on a later cycle. The cost is a retry against a row that might never resolve;
/// that is the cheaper of the two, and it is why [`SyncCycle::failed`] is a count a caller
/// can see rather than a debuglog line nobody reads.
///
/// The carrier is [`SealError::Json`] because [`SyncError::Seal`] is the arm this module
/// already raises for "the record could not be read", and a new variant for one refusal
/// would be a wider change than the refusal deserves. The sentence carries the KIND and the
/// row count and NOTHING else: no path, no key, no payload.
fn past_the_page(kind: &str, rows: usize) -> SyncError {
    SyncError::Seal(SealError::Json(serde::de::Error::custom(format!(
        "a `{kind}` dirty row's read answered a FULL page ({rows} rows), so the row the record \
         id names may sit past it — the marker is kept rather than dropped, because clearing it \
         would lose a local edit with no route to send it later"
    ))))
}

/// The engine: one install's corpus, one device credential, one vault key.
pub struct SyncEngine<'a> {
    db: &'a Db,
    client: &'a LeverClient,
    /// The AAD's user half — the device's `owner_hint`, the `user_id` every record of
    /// this install is sealed under.
    user_id: &'a str,
    vault_key: [u8; VAULT_KEY_SIZE],
    /// How many rows one corpus page holds. 6a's figure; a test may narrow it.
    page_rows: i64,
}

impl<'a> SyncEngine<'a> {
    /// An engine over `db`, talking to `client` as `user_id`, sealing under
    /// `vault_key`.
    ///
    /// ⚠ THE VAULT KEY IS AN ARGUMENT AND NOT A FIELD OF ANY STORE, on
    /// [`crate::lever::crypto`]'s stated ground: a type with a field is a thing a logger
    /// can render, and there is no logger in this tree that may hold a password or a key.
    pub fn new(
        db: &'a Db,
        client: &'a LeverClient,
        user_id: &'a str,
        vault_key: [u8; VAULT_KEY_SIZE],
    ) -> Self {
        Self {
            db,
            client,
            user_id,
            vault_key,
            page_rows: CORPUS_PAGE_ROWS,
        }
    }

    /// This install's record-id namespace, which is also the AAD's user half.
    pub fn user_id(&self) -> &str {
        self.user_id
    }

    /// How many rows one corpus page holds.
    pub fn page_rows(&self) -> i64 {
        self.page_rows
    }

    /// Narrow the corpus page. Test-only: the production figure is 6a's.
    #[cfg(test)]
    pub(super) fn with_page_rows(mut self, rows: i64) -> Self {
        self.page_rows = rows;
        self
    }

    /// Seal ONE corpus row into a wire record.
    pub fn seal_row(&self, row: &CorpusRow) -> Result<SealedRecord, SyncError> {
        // ONE id, built once, used as both the wire key and the AAD's second half.
        // Building it twice would be two chances to disagree, and the disagreement is
        // a record that stores under one id and authenticates under another.
        let record_id = row.record_id()?;
        Ok(SealedRecord {
            record_id: record_id.clone(),
            payload: row.seal_under(self.user_id, &self.vault_key, &record_id)?,
        })
    }

    /// Seal and push ONE record ALONE, bypassing the batcher — the SESSION-shaped call,
    /// and now a thin caller of [`Self::push_tombstone_for_parts`].
    ///
    /// The write side of a tombstone: a delete is a record whose payload says it is
    /// deleted and lever has no delete verb ([`schema::tombstone`], ADR 0147 §4). It
    /// travels as its own request because a tombstone must not queue behind the
    /// corpus it deletes.
    ///
    /// ⚠ THE ID IS THE **SESSION'S** AND NOT THE DELETED ROW'S, so this is the door for
    /// "the session is gone", not for "this row is gone". `&["", session_id]` is ADR 0147
    /// §2's `session` row, which makes it the deleted row's own id for `session` ALONE and
    /// a phantom for the other five: a Board delete called through here pushes a record no
    /// row ever used, lever stores it, reports success, and the row stays. Such a delete
    /// wants [`Self::push_tombstone_for_parts`] with the row's OWN parts, and ADR 0150
    /// measures what the old shape cost — one kind of six deleted anything.
    ///
    /// Kept rather than removed because the two calls are not the same question: a session
    /// delete has one id and no row to read parts from, and folding it into the parts form
    /// would make every caller spell `["", session_id]` by hand — which is the hand-written
    /// parts list `push_tombstone_for_parts`'s doc warns about.
    pub async fn push_tombstone(
        &self,
        kind: RecordKind,
        session_id: &str,
    ) -> Result<(), SyncError> {
        self.push_tombstone_for_parts(kind, &["", session_id]).await
    }

    /// ⚠ **THIS METHOD HAS ZERO PRODUCTION CALLERS, AND THE REASON IS A DDL DECISION THIS
    /// BRANCH HAS NOT BEEN GIVEN.** It is recorded here rather than "fixed" with a half-wired
    /// marker, because a `LeverMarker::deleted` field nothing reads is the write-only shape the
    /// findings on this branch keep turning up.
    ///
    /// THE SHAPE OF THE GAP. A delete made on THIS device has to leave as a tombstone, and the
    /// engine's push half reads its queue from `lever_dirty` — a table whose columns are
    /// `(record_id, kind, marked_at)`. There is no column that says "this row is GONE", so a
    /// delete cannot be queued: the row it names is already deleted, `cells_for` answers no row
    /// for it, and the cycle counts it as [`SyncCycle::gone`] and clears the marker — which is
    /// the right answer for a spent EDIT and the wrong one for a delete nobody has sent. So
    /// device B keeps the row and its next cycle pushes it back.
    ///
    /// WHAT THAT COSTS TODAY, measured rather than assumed: **a resurrection on the far side,
    /// not corruption.** `68ea3b35` fixed the PULL half — a tombstone that arrives now deletes
    /// the local row, is counted in [`ApplyOutcome::deleted`], stays out of `landed`, and a
    /// tombstone that acted on nothing is `refused` rather than `skipped` — and a row that is
    /// pushed back is a normal UPSERT, not a bad write. So this is a MISSING FEATURE rather than
    /// data loss, and the honest interim is that the panel says deletes do not propagate.
    ///
    /// WHY NOT THE THREE OBVIOUS REMEDIES:
    ///
    ///   * **A `lever_dirty` column for the deletion.** `kind` already stores a serde spelling
    ///     and `RecordKind` is a closed enum, so a deletion would need a SENTINEL SPELLING — the
    ///     fragile-string trap `lever_dirty.rs`'s header exists to refuse, and the round-trip
    ///     test at `storage/db/tests/lever_dirty.rs` is the pin on it. Rejected.
    ///   * **A separate small table.** Legitimate, and it needs a ledger bump
    ///     (`scripts/file-size-baseline.txt` carries `storage/db/mod.rs` at 832 code lines with
    ///     zero headroom) plus a justification. That is a DDL decision on a database an
    ///     installed user already has, and it is a PRODUCT call about which deletes propagate,
    ///     not an implementation one — see the triage below.
    ///   * **Marking every DELETE site.** The nine sites are not nine user deletes. Of them,
    ///     the ones that ARE "the user deleted this" are `sessions.rs::delete_session` (the
    ///     panel's delete), `stages.rs::delete_stage` (a column delete),
    ///     `messages.rs::rewind_session_messages` (a rewind the user asked for) and
    ///     `scratchpad.rs::claim_scratchpad_session` (an eviction — a delete the user did not ask
    ///     for, though it is a delete of a row the user never asked to keep). The rest are NOT:
    ///     `messages.rs::clear_native_messages` is a RESUME-PATH rewrite whose rows are
    ///     immediately re-inserted, `retention.rs`'s two prunes are an AGE/SWEEP trim that keeps
    ///     each child's newest row, `scratchpad.rs::promote_scratchpad_session` deletes a LINK
    ///     row, and `mod.rs`'s migration `DELETE FROM sessions` reclaims rows from a dropped
    ///     column. Marking those would push tombstones the user never asked for — a delete the
    ///     far side cannot undo, because lever has no delete verb and no GC.
    ///
    /// SO THE SMALLEST HONEST THING IS THIS RECORD: the wire grammar is finished, tested and
    /// ready (ADR 0150, `sync/tests/tombstone.rs`), the PULL half is finished, and the
    /// LOCAL-DELETE half is a feature that needs a DDL decision and a product triage before it
    /// can be built. Building half of it would put an unconsumed field in `LeverMarker` and a
    /// dead verb behind it, which is the trap rather than the fix.
    ///
    /// ⚠ THE DELETE'S RECORD ID IS THE DELETED ROW'S OWN, built from the row's OWN parts —
    /// **and this method normalises NOTHING**.
    ///
    /// THE DEFECT IT REPLACES. A delete is a RECORD, because lever has no delete verb (ADR
    /// 0007 Decision 7), so a tombstone that lands under a `record_id` no row ever used
    /// deletes NOTHING and reports success: lever stores the blob and the row it was meant
    /// to remove stays. `push_tombstone` built `&["", session_id]` for every kind, which is
    /// ADR 0147 §2's `session` row and so the deleted row's own id for `session` ALONE —
    /// for the other five kinds it was a phantom. ADR 0147 §4 accepted that for the three
    /// Board kinds ("a Board delete pushes nothing"); ADR 0150 measures what the acceptance
    /// cost and replaces it with this method.
    ///
    /// THE EQUALITY HOLDS BECAUSE OF THE CALL SITE. `parts` is joined by the same
    /// [`crate::lever::ids::record_id`] the live id was joined by, over the same list, so
    /// the tombstone lands on the row's id **when the caller passes the row's own parts** —
    /// which means the row's cells, read the way `walk.rs` reads them, and NOT a list a
    /// caller typed by hand:
    ///
    /// - `session` → `["", id]` — an empty subject and the id as the sole component;
    /// - `message`, keyed → `[session_id, kind, message_key]`;
    /// - `message`, NULL key → `[session_id, kind, "", row_id]` — FOUR components, the
    ///   third EMPTY and the row's own `id` last, because `record_id` refuses no empty
    ///   component and `walk.rs` appends that id as the tiebreak for exactly the majority
    ///   of prompts that have no key;
    /// - `native_message` → `[session_id, seq]`;
    /// - `task` → `[space_path, id]`;
    /// - `task_artifact` → `["", task_id, key]`, and `stage` → `["", space_path, slug]`.
    ///
    /// A caller that hand-writes a two-component `message` list reintroduces the phantom
    /// row for precisely the NULL-key case above, and nothing here will notice: the refusal
    /// [`crate::lever::ids::record_id`] makes is an EMPTY parts list and no more.
    ///
    /// The envelope's `session_id` is derived from `parts`, never passed in: it is the first
    /// component for the three kinds whose subject IS a session id, the row's own `id` for
    /// `session`, and the EMPTY STRING for the three Board kinds — which is
    /// [`PayloadEnvelope::session_id`]'s rule, and the same answer
    /// [`crate::lever::sync::seal::CorpusRow::session_id`] gives a corpus row of the same
    /// kind. NEVER the user id, which is already the AAD's first half.
    ///
    /// `sync/tests/tombstone.rs` is the pin: a tombstone id equals its live row's id for
    /// all six kinds, `message` under both spellings, read off the wire and opened under
    /// its own AAD.
    pub async fn push_tombstone_for_parts(
        &self,
        kind: RecordKind,
        parts: &[&str],
    ) -> Result<(), SyncError> {
        // ONE id, built once, used as the wire key AND as the AAD's second half — the same
        // discipline `seal_row` follows, and for the same reason: building it twice is two
        // chances to disagree, and the disagreement is a blob authenticated under an id the
        // server never stored.
        let record_id = self.record_id_for(kind, parts)?;
        let plaintext =
            serde_json::to_vec(&schema::tombstone(kind, parts)).map_err(SealError::Json)?;
        let nonce = fresh_nonce();
        let aad = crypto::build_record_aad(self.user_id, &record_id);
        let payload =
            crypto::seal(&self.vault_key, &nonce, &aad, &plaintext).map_err(SealError::Crypto)?;
        self.client
            .push_records(&[PushRecord { record_id, payload }])
            .await?;
        Ok(())
    }

    /// Build a record id for `kind` from the parts ADR 0147 §2's table gives.
    pub fn record_id_for(&self, kind: RecordKind, parts: &[&str]) -> Result<String, SyncError> {
        Ok(ids::record_id(kind, parts).map_err(SealError::Id)?)
    }

    /// THE FIRST PASS: seal the whole corpus and push it in byte-bounded batches.
    ///
    /// Every row is pushed, which is correct and not cheap — there is no dirty set to
    /// consult yet — and a re-run is idempotent because `record_id` IS lever's
    /// primary key: re-pushing an id replaces that record.
    ///
    /// THE CURSOR IS NOT TOUCHED HERE. It is the PULL's cursor, and a device that
    /// has pushed and never pulled has no position to speak of.
    ///
    /// Returns how many records were pushed, which is the corpus size a caller can
    /// report.
    pub async fn seed(&self) -> Result<usize, SyncError> {
        let mut pushed = 0usize;
        let mut batch = PushBatch::with_budget(DEFAULT_PUSH_BUDGET);
        let mut walk = self.corpus();
        while let Some(page) = walk.next()? {
            for row in &page {
                pushed += 1;
                let sealed = self.seal_row(row)?;
                // ⚠ THE FLUSHED BATCH IS THE ONLY THING SENT. `push`'s second
                // alternative is the crossing record, which the batcher is STILL HOLDING
                // — handing it back in with `batch.push(kept)` appended a second copy of
                // a record the batch already had, so every boundary put one id on the
                // wire twice. See `PushBatch::push`'s doc for what that cost and
                // `a_multi_batch_push_sends_every_record_id_exactly_once` for the
                // measurement.
                if let Some((flushed, _kept)) = batch.push(sealed) {
                    self.client
                        .push_records(&into_push_records(flushed))
                        .await?;
                }
            }
        }
        if let Some(flushed) = batch.take() {
            self.client
                .push_records(&into_push_records(flushed))
                .await?;
        }
        Ok(pushed)
    }

    /// One sync cycle: drain the park, push what is dirty, then pull every page and
    /// APPLY each one as it lands.
    ///
    /// ⚠ THE PARK DRAINS FIRST AND `lever_dirty` IS READ HERE, and both halves are the
    /// reason this method exists rather than a caller composing them. The park is
    /// forward-only-unblocked: a record parked in cycle N is never re-requested by the
    /// server, so the ONLY thing that will ever apply it is this drain — and it runs
    /// before the push so a parent that landed on the previous cycle unblocks its
    /// children before anything new arrives. `take_dirty` is the queue's other end and
    /// `clear_dirty` is its acknowledgement, so a cycle that pushed nothing still
    /// acknowledges what it pushed.
    ///
    /// A cycle that pushed nothing and pulled nothing is still one that persisted the
    /// cursor it was given: the cursor is what makes a re-run cheap.
    pub async fn sync_once(&self) -> Result<SyncCycle, SyncError> {
        // (1) THE PARK, FIRST. Every cycle, before anything else.
        let mut cycle = SyncCycle::default();
        cycle.parked_drained += self.drain_park().await?;
        // (2) THE DIRTY SET. ONE page is sealed and pushed; the ids that landed are
        // cleared, and a push that failed leaves them dirty for the next cycle.
        //
        // ⚠ **THE ONE ROW A CYCLE MAY DROP IS A ROW WHOSE LOCAL ROW IS GONE.** `lever_dirty`
        // is a durable queue whose ONLY re-entry path is this pass, and lever has no delete
        // verb and no GC — so a marker cleared for a row that was merely NOT PUSHABLE is a
        // local edit that is gone forever, with no server-side repair either. The old shape
        // pushed every unsealable id into `landed`, cleared it and counted it as `pushed`,
        // which is why a row the corpus read could not find left this device silently and
        // why a cycle that sent nothing could still report a push.
        //
        // ⚠ AND ONE CYCLE PUSHES ONE PAGE, and the second pass the old code ran here —
        // `take_dirty(0)`, which clamps to ONE row — is what starved the pull. When that
        // one row was a RETAINED marker (a `SealFailed` row is never added to `landed`),
        // `dirty.len() == 1` never broke the loop, and the loop — which holds NO await
        // point except a push it never reaches — spun forever with the pull after it never
        // run. The queue is durable and `marked_at`-ordered, so the next cycle re-reads the
        // same head: nothing is lost by stopping here, and the cycle's own pull is not lost
        // by staying.
        let dirty = self.db.take_dirty(PUSH_DIRTY_PAGE_ROWS)?;
        if !dirty.is_empty() {
            let mut batch = PushBatch::with_budget(DEFAULT_PUSH_BUDGET);
            let mut landed: Vec<String> = Vec::with_capacity(dirty.len());
            let mut failed = 0usize;
            let mut gone = 0usize;
            for (record_id, kind) in &dirty {
                match self.seal_row_for_push(record_id, *kind) {
                    SealOutcome::Sealed(sealed) => {
                        if let Some((flushed, _kept)) = batch.push(sealed) {
                            self.client
                                .push_records(&into_push_records(flushed))
                                .await?;
                        }
                        landed.push(record_id.clone());
                    }
                    // ⚠ THE ROW IS GONE: its edit is spent, so the marker is acknowledged and
                    // the loss is COUNTED rather than reported as a push.
                    SealOutcome::RowGone(reason) => {
                        crate::agent::debuglog::log(&format!(
                            "lever: dirty row `{record_id}` names no local row ({reason}) — the \
                             edit is spent, so the marker is cleared and counted as gone"
                        ));
                        landed.push(record_id.clone());
                        gone += 1;
                    }
                    // ⚠ THE ROW STAYS DIRTY: not cleared, not counted as pushed, and its
                    // marker is left exactly as it is, so the local edit is still on this
                    // device and the next cycle retries it.
                    //
                    // ⚠ AND IT CANNOT STARVE THE ROWS BEHIND IT, which is the concern the old
                    // comment had and the old remedy got wrong. `take_dirty` reads
                    // `ORDER BY marked_at ASC, record_id ASC`, so a marker left alone is
                    // retried on the NEXT cycle rather than again inside THIS one: the rows
                    // behind it are reached by this cycle's own page, and a row that fails is
                    // deferred by one cycle rather than dropped.
                    SealOutcome::SealFailed(reason) => {
                        crate::agent::debuglog::log(&format!(
                            "lever: dirty row `{record_id}` could not be sealed ({reason}) — it \
                             stays dirty and is retried on the next cycle"
                        ));
                        failed += 1;
                    }
                }
            }
            if let Some(flushed) = batch.take() {
                self.client
                    .push_records(&into_push_records(flushed))
                    .await?;
            }
            let ids: Vec<&str> = landed.iter().map(String::as_str).collect();
            self.db.clear_dirty(&ids)?;
            // ⚠ THE COUNTS ARE PER FACT, and `pushed` counts ONLY what was SENT — a row
            // acknowledged because its local row is gone is `gone`, not a push.
            cycle.pushed += landed.len() - gone;
            cycle.gone += gone;
            cycle.failed += failed;
        }
        // (3) THE PULL, and every page is APPLIED inside the callback — see
        // `pull_pages` for why the records leave there and not in a summary.
        let summary = self
            .pull_pages(DEFAULT_PULL_LIMIT_BYTES, |page| {
                let outcome = apply_pulled(self.db, self.user_id, &self.vault_key, page.records)?;
                cycle.applied += outcome.applied;
                cycle.deleted += outcome.deleted;
                cycle.skipped += outcome.skipped;
                cycle.refused += outcome.refused;
                cycle.conflicts.extend(outcome.conflicts);
                Ok(outcome.applied)
            })
            .await?;
        cycle.cursor = summary.cursor;
        cycle.pages = summary.pages;
        Ok(cycle)
    }

    /// Seal ONE dirty row for the push, or say WHY it could not be.
    ///
    /// THE ROW IS READ THROUGH THE SAME SIX READ-ALLS THE WALK PAGES ON, so a dirty row
    /// and a seeded row seal IDENTICALLY — and that identity is the whole claim, because
    /// a second spelling of the row→record conversion here would be a record id that
    /// disagrees with the one the walk pushes, which on lever's `(user_id, record_id)`
    /// primary key is two records for one row.
    ///
    /// ⚠ **AND THE FAILURE CARRIES ITS REASON, because the two failures are not the same
    /// fact and the caller treats them differently.** [`SealOutcome::RowGone`] is a row that
    /// no longer exists locally, whose edit is therefore spent and whose marker may be
    /// cleared; [`SealOutcome::SealFailed`] is a row that exists — or whose existence this
    /// build could not establish — and whose marker MUST NOT be cleared, because
    /// `lever_dirty` has no re-entry path and lever has no delete verb and no GC. A bare
    /// `Option` could not say which of the two it was answering, and the caller cleared
    /// both.
    fn seal_row_for_push(&self, record_id: &str, kind: RecordKind) -> SealOutcome {
        let parts = match ids::split_record_id(record_id) {
            Ok(parts) => parts,
            Err(error) => {
                return SealOutcome::SealFailed(format!("the record id is malformed ({error})"));
            }
        };
        let cells = match self.cells_for(kind, &parts) {
            Ok(cells) => cells,
            // ⚠ THE READ FAILED, AND THAT IS NOT THE ROW BEING GONE: a read that could not
            // run leaves the marker alone, because "the read failed" and "the row was
            // deleted" are the two facts this distinction exists to keep apart.
            Err(error) => {
                return SealOutcome::SealFailed(format!("the corpus read failed ({error})"));
            }
        };
        let Some(cells) = cells else {
            return SealOutcome::RowGone(
                "the corpus read answered no row for the record id's key".to_string(),
            );
        };
        let row = super::seal::CorpusRow::of(kind, parts.components.clone(), cells);
        match self.seal_row(&row) {
            Ok(sealed) => SealOutcome::Sealed(sealed),
            Err(error) => SealOutcome::SealFailed(format!("the row would not seal ({error})")),
        }
    }

    /// One dirty row's cells, read by its primary key through the reader for its kind.
    ///
    /// ⚠ **THE PAGE STARTS BEFORE THE ROW AND THE ROW IS MATCHED INSIDE IT, and the reason is
    /// that these six reads are KEYSET reads and not lookups.** Every one of them is
    /// `WHERE <key> > ? … ORDER BY <key> ASC LIMIT ?`, so a caller that passed the row's OWN
    /// key as the `after` value asked for the rows that sort AFTER it, and a one-row page
    /// answered with a NEIGHBOUR that a post-filter then rejected. Four of the six kinds were
    /// marked with a key that is not the empty string — `session`, `message`,
    /// `native_message` and `task` — so for those the row a dirty marker named could
    /// essentially never be found; that read as "the row is gone", which cleared the marker,
    /// and the local edit was lost with no server-side repair.
    ///
    /// ⚠ **AND A MARKER'S SUBJECT IS NOT ALWAYS THE ROW'S KEY**, which is the second half of
    /// the same defect and the one a page-size fix would not have caught: a `session` marker
    /// is `parts = ["", id]`, a `stage` marker is `["", space_path, slug]` and a
    /// `task_artifact` marker is `["", task_id, key]` (ADR 0147 §2), so for those three the
    /// SUBJECT is the EMPTY STRING and the key is in the COMPONENTS. The old code compared
    /// the read's key against `subject` for `session` and `stage` and against `first`/`second`
    /// for the rest — four different rules, three of them wrong.
    ///
    /// THE SPELLINGS NOW, each the read's own surface and no new verb in `storage/db`:
    ///
    ///   * **`sessions`, `messages`, `tasks`** are paged from the head of the table —
    ///     `None`, `0`, `""` — because a marker for `session` carries no position at all, and
    ///     a `task`'s id is a `tsk_<uuid>` whose place in the ordering is not derivable from
    ///     the marker;
    ///   * **the three composite-key kinds** are paged from the smallest key their own kind
    ///     can name — `(task_id, "")` for an artifact and `(space_path, "")` for a stage, both
    ///     read off the COMPONENTS — and for `native_messages` from `(subject, i64::MIN)`,
    ///     which is before every seq the table holds, `seq = 0` included;
    ///   * **`messages` matches on the row's own cells**, because its record id carries
    ///     `(session, kind, message_key)` and, for the NULL-key majority, the row's own rowid.
    ///
    /// `Ok(None)` IS "THE READ REACHED ITS OWN END AND THE ROW IS NOT IN IT" — the one answer
    /// that may be read as the row being gone. `Err` IS "THE ROW MAY SIT PAST A FULL PAGE" or
    /// "THE READ COULD NOT RUN", and the caller keeps the marker on that arm.
    fn cells_for(
        &self,
        kind: RecordKind,
        parts: &ids::RecordIdParts,
    ) -> Result<Option<Vec<(String, serde_json::Value)>>, SyncError> {
        let subject = parts.subject.as_str();
        let first = parts.components.first().map(String::as_str).unwrap_or("");
        let second = parts.components.get(1).map(String::as_str).unwrap_or("");
        let cells_of = |rows: Vec<(String, Vec<(String, serde_json::Value)>)>| {
            rows.into_iter().next().map(|(_, cells)| cells)
        };
        match kind {
            // ⚠ PAGED FROM THE HEAD OF THE TABLE AND MATCHED ON `first`: a `session` marker's
            // subject is the EMPTY STRING and its id is the sole COMPONENT.
            RecordKind::Session => {
                let rows = self.db.sessions_page_for_sync(None, self.page_rows)?;
                if rows.len() >= self.page_rows as usize {
                    return Err(past_the_page("session", rows.len()));
                }
                Ok(cells_of(
                    rows.into_iter().filter(|(id, _)| id == first).collect(),
                ))
            }
            RecordKind::Message => {
                // `message_key` is NULLABLE, so the pair is compared as OPTIONS: a row whose
                // key is absent is the row `walk.rs` names with its own rowid, and comparing
                // `""` against `None` would miss it.
                let wanted_key: Option<&str> = if second.is_empty() {
                    None
                } else {
                    Some(second)
                };
                let rows = self.db.messages_page_for_sync(0, self.page_rows)?;
                if rows.len() >= self.page_rows as usize {
                    return Err(past_the_page("message", rows.len()));
                }
                Ok(cells_of(
                    rows.into_iter()
                        .map(|(id, cells)| (id.to_string(), cells))
                        .filter(|(_, cells)| {
                            let session = cells
                                .iter()
                                .find(|(name, _)| name == "session_id")
                                .and_then(|(_, value)| value.as_str());
                            let message_kind = cells
                                .iter()
                                .find(|(name, _)| name == "kind")
                                .and_then(|(_, value)| value.as_str());
                            let message_key = cells
                                .iter()
                                .find(|(name, _)| name == "message_key")
                                .and_then(|(_, value)| value.as_str());
                            session == Some(subject)
                                && message_kind == Some(first)
                                && message_key == wanted_key
                                && (wanted_key.is_some()
                                    || cells
                                        .iter()
                                        .find(|(name, _)| name == "id")
                                        .and_then(|(_, value)| value.as_i64())
                                        .map(|row_id| row_id.to_string())
                                        .as_deref()
                                        == parts.components.get(2).map(String::as_str))
                        })
                        .collect(),
                ))
            }
            // ⚠ PAGED FROM `(subject, i64::MIN)` AND NOT FROM `seq - 1`, which is the one
            // spelling that CANNOT reach a row at seq 0: the read's second disjunct is
            // `session_id = ?1 AND seq > ?2`, so at seq 0 the derived keyset is `seq > -1`
            // over a column whose values start at zero, and no page size makes the row
            // reachable. `i64::MIN` is at or before every seq a marker can name, so the page
            // starts before the row at EVERY seq — which is what "fetch exactly this row" has
            // to mean over a keyset read whose equality the read cannot express.
            RecordKind::NativeMessage => {
                let Some(wanted_seq) = first.parse::<i64>().ok() else {
                    // ⚠ A SEQ THAT IS NOT A NUMBER IS A MALFORMED ID, and the answer may NOT
                    // be `Ok(None)`: that reads as "the row is gone", which clears a marker
                    // whose row may well exist. The refusal is the caller's `SealFailed`, and
                    // the sentence names the part that would not parse rather than the id.
                    return Err(SyncError::Seal(SealError::Json(serde::de::Error::custom(
                        "a `native_message` record id's seq component is not a number",
                    ))));
                };
                let rows =
                    self.db
                        .native_messages_page_for_sync(subject, i64::MIN, self.page_rows)?;
                // ⚠ A SHORT PAGE IS THE SUBJECT'S RUN ENDING INSIDE IT, and that is what
                // makes `Ok(None)` an honest "the row is not here" rather than "this build
                // did not look far enough".
                if rows.len() >= self.page_rows as usize {
                    return Err(past_the_page("native_message", rows.len()));
                }
                Ok(cells_of(
                    rows.into_iter()
                        .filter(|((session, seq), _)| session == subject && *seq == wanted_seq)
                        .map(|((_, _), cells)| (String::new(), cells))
                        .collect(),
                ))
            }
            // ⚠ PAGED FROM THE HEAD OF THE TABLE: a `task` marker's subject is the Space's
            // path and its id is a `tsk_<uuid>`, whose place in the ordering is not derivable
            // from the marker at all.
            RecordKind::Task => {
                let rows = self.db.tasks_page_for_sync("", self.page_rows)?;
                if rows.len() >= self.page_rows as usize {
                    return Err(past_the_page("task", rows.len()));
                }
                Ok(cells_of(
                    rows.into_iter().filter(|(id, _)| id == first).collect(),
                ))
            }
            // ⚠ `(first, "")`: the predecessor of `(task_id, key)` on that composite key is
            // the same card with the EMPTY key — before every real key of this card, and
            // after every other card's.
            RecordKind::TaskArtifact => {
                let rows = self
                    .db
                    .task_artifacts_page_for_sync(first, "", self.page_rows)?;
                if rows.len() >= self.page_rows as usize {
                    return Err(past_the_page("task_artifact", rows.len()));
                }
                Ok(cells_of(
                    rows.into_iter()
                        .filter(|((task, key), _)| task == first && key == second)
                        .map(|((_, _), cells)| (String::new(), cells))
                        .collect(),
                ))
            }
            // ⚠ `(first, "")` AND NOT `(subject, first)`: a `stage` marker's subject is the
            // EMPTY STRING and BOTH key columns are components, so the predecessor of
            // `(space_path, slug)` is `(space_path, "")` — before every real slug of this
            // Space. The old call passed `(subject, slug)`, which is the row ITSELF as an
            // exclusive bound, so the read answered the next stage in the table.
            RecordKind::Stage => {
                let rows = self.db.stages_page_for_sync(first, "", self.page_rows)?;
                if rows.len() >= self.page_rows as usize {
                    return Err(past_the_page("stage", rows.len()));
                }
                Ok(cells_of(
                    rows.into_iter()
                        .filter(|((space, slug), _)| space == first && slug == second)
                        .map(|((_, _), cells)| (String::new(), cells))
                        .collect(),
                ))
            }
        }
    }

    /// One sync cycle: push what the caller names as dirty, then pull every page.
    ///
    /// `dirty` is what the CALLER names, and it is the shape the batcher's own test
    /// drives — a caller that has already sealed its own records. The production cycle
    /// is [`Self::sync_once`], which reads the dirty set itself.
    pub async fn sync_once_with(&self, dirty: &[SealedRecord]) -> Result<PullSummary, SyncError> {
        let mut batch = PushBatch::with_budget(DEFAULT_PUSH_BUDGET);
        for record in dirty {
            // ⚠ THE SAME RULE AS `seed`'s SITE: the crossing record stays in the batch
            // the batcher is holding, so it is NOT pushed back in here. See
            // `PushBatch::push`'s doc.
            if let Some((flushed, _kept)) = batch.push(record.clone()) {
                self.client
                    .push_records(&into_push_records(flushed))
                    .await?;
            }
        }
        if let Some(flushed) = batch.take() {
            self.client
                .push_records(&into_push_records(flushed))
                .await?;
        }
        self.pull_pages(DEFAULT_PULL_LIMIT_BYTES, |_| Ok(0)).await
    }

    /// Pull every page from the stored cursor, HANDING EACH PAGE OVER AS IT LANDS.
    ///
    /// ⚠ THE ORDER OF THE THREE OPERATIONS IS THE WHOLE POINT, and it is
    /// hand-over → persist-on-`Ok` → advance-the-local-cursor, in that order:
    ///
    /// 1. **Hand the page to `on_page` FIRST.** The caller applies it while the stored
    ///    cursor is still the one BEFORE this page. That is what makes an error on
    ///    page 3 lose nothing: pages 1–2 were applied AND their cursors were stored,
    ///    so the next cycle resumes behind page 3 and re-fetches it. The old
    ///    accumulate-then-return shape lost pages 1–2 permanently, because their
    ///    cursor had moved and the pull is forward-only.
    /// 2. **Persist only on `Ok`.** A page the callback refused is not acknowledged, so
    ///    its records come back on the next cycle rather than being skipped.
    /// 3. **Only then advance the local `cursor`.** The echo guard compares the received
    ///    value against the STORED one ([`super::cursor::is_caught_up_echo`]), so
    ///    advancing before the write would have it compare against a value it just
    ///    wrote — the guard would pass on a rewind and lever's `4fe8eb0` would be
    ///    reproduced on the client.
    ///
    /// ⚠ `on_page` IS **NOT ASYNC** AND CANNOT BE. It runs SQLite writes, which are
    /// synchronous, and the bound is `FnMut`, not a future: a callback that needed to
    /// await would have to hold the page's borrow across an await point, and the page
    /// borrows the loop's own local `PullPage`.
    ///
    /// ⚠ THE PERSISTED VALUE IS THE RECEIVED VALUE AND NOTHING ELSE. There is no `+ 1`,
    /// no clamp, no floor and no `max`. The one exception is
    /// [`super::cursor::is_caught_up_echo`], and it is not arithmetic: it refuses to move
    /// a stored cursor BACKWARDS on a page that carried no records.
    ///
    /// `limit_bytes` is a CEILING, NOT A PROMISE — "a single record whose payload is
    /// larger than the bound is still returned" — so a page may exceed it and that is not
    /// a bug to retry. An out-of-range value is clamped by LEVER and not refused, so this
    /// module neither clamps nor validates one.
    pub async fn pull_pages<F>(
        &self,
        limit_bytes: i64,
        mut on_page: F,
    ) -> Result<PullSummary, SyncError>
    where
        // THE BOUND IS SPELLED OUT RATHER THAN INFERRED, for the reason the plan names:
        // the higher-ranked `for<'p> FnMut(Page<'p>) -> Result<usize, SyncError>` is what
        // makes a callback that borrows NOTHING from the page legal, and letting inference
        // pick the spelling produces an error whose fix is to write it this way anyway.
        F: FnMut(Page<'_>) -> Result<usize, SyncError>,
    {
        // THE STARTING POSITION IS THE STORED CURSOR, AND `None` IS ZERO: a first
        // pairing "starts from the beginning and is never an error". Zero here is the
        // absence of a position, not an interpretation of one.
        let stored = self.db.lever_sync_state(self.user_id)?;
        let mut cursor = stored.as_ref().map_or(0, |(version, _)| *version);
        let mut pages = 0usize;
        let mut applied = 0usize;

        loop {
            let page: PullPage = self.client.pull_records(cursor, limit_bytes).await?;
            // ⚠ AN ECHO, NOT A COMPUTATION. `received` is stored exactly as it arrived
            // and is the value the next request is given.
            let received = page.next_cursor;
            let carried = !page.records.is_empty();
            // (1) HAND THE PAGE OVER, while the stored cursor is still the old one.
            let landed = on_page(Page {
                records: &page.records,
                next_cursor: received,
                truncated: page.truncated,
            })?;
            applied += landed;
            // (2) PERSIST, and only because the callback said `Ok`. ⚠ THE PERSIST IS A
            // COMPARE-AND-SET, and the reason is the stale-pass rewind: two overlapping
            // passes each read the stored cursor once at the top, and the older one's
            // carried page used to store its older `next_cursor` over the newer one the
            // newer pass had already written — the stored cursor went BACKWARD and the
            // next pass re-pulled the range between the two, blind-overwriting the four
            // kinds with no conflict rule. The verb refuses to move the row backward, so
            // the local position below still moves (this pass's own view) while the
            // STORED position can only ever advance.
            if carried || !super::cursor::is_caught_up_echo(received, cursor) {
                self.db
                    .advance_lever_sync_state(self.user_id, received, now_millis())?;
                // (3) … and only now does the local position move.
                cursor = received;
            } else {
                // Caught up, and the server named a cursor behind the stored one.
                // Store NOTHING: the stored position is the last one that ever
                // returned a record, and "no records" is not news about it.
                crate::agent::debuglog::log(&format!(
                    "lever: caught-up page named cursor {received}, behind the stored {cursor} — \
                     the rewind is refused (lever 4fe8eb0)"
                ));
            }
            pages += 1;
            if !page.truncated {
                break;
            }
        }

        Ok(PullSummary {
            cursor,
            pages,
            applied,
        })
    }

    /// Drain the park: re-open every parked row and apply the ones whose parent has
    /// arrived, bounding the re-opens past the cap by retiring the row, never deleting it.
    ///
    /// THE FOUR RULES, in the order they run, because each is a way this fails silently:
    ///
    /// 1. **The blob is re-opened, never re-sealed.** A parked row holds the SEALED
    ///    bytes verbatim; re-sealing would rebuild the AAD from a different `record_id`
    ///    and store a row that authenticates under an id the server never saw.
    /// 2. **The drain runs FIRST, every cycle, before `take_dirty`.** The pull is
    ///    forward-only, so nothing else will ever hand these rows back.
    /// 3. **⚠ `attempts` bounds the RE-OPEN, never the row's existence.** A parent that
    ///    never arrives is a permanent row and a permanent re-open cost per cycle without
    ///    a cap, so a row past [`crate::storage::PARK_ATTEMPT_CAP`] is RETIRED — logged,
    ///    and LEFT WHERE IT IS: the pull cursor has passed it, so the parked row is the
    ///    only local copy of a record lever will never re-send.
    /// 4. **A row is cleared only after it is APPLIED**, and a clear failure keeps the
    ///    row — the same discipline as `clear_dirty`, because every writer is an UPSERT
    ///    on its table's own key, so a re-apply is idempotent.
    ///
    /// An UNOPENABLE blob is dropped and logged: it is not a record with a missing
    /// parent, it is a record this build cannot read at all, and retrying it every cycle
    /// would be a permanent cost with no path to success.
    pub async fn drain_park(&self) -> Result<usize, SyncError> {
        let parked = self.db.take_parked()?;
        if parked.is_empty() {
            return Ok(0);
        }
        // THE RE-OPENED ROWS GO BACK THROUGH `apply_pulled`, which is the same path a
        // fresh page takes — so a drained record lands with the same kind order, the same
        // never-write columns and the same conflict rule as one that arrived today.
        let mut applied = 0usize;
        for (record_id, kind, payload) in parked {
            let attempts = self.db.parked_attempts(&record_id)?.unwrap_or(0);
            // THE CAP ARM RETIRES AND DOES NOT DELETE: `retire_parked_row` LOGS the
            // record's cap and leaves the row where it is, so the row a parent may still
            // arrive for is the row a later cycle or a re-seed can apply. No bump here —
            // the count already sits AT the cap, and re-bumping would push a retired row
            // further past it every cycle.
            if attempts >= crate::storage::PARK_ATTEMPT_CAP {
                self.db.retire_parked_row(&record_id, attempts)?;
                continue;
            }
            let blob = match base64::engine::general_purpose::STANDARD.decode(payload.as_str()) {
                Ok(blob) => blob,
                Err(error) => {
                    crate::agent::debuglog::log(&format!(
                        "lever: parked record `{record_id}` held a payload that is not base64 \
                         ({error}) — dropped rather than retried forever"
                    ));
                    self.db.drop_parked(&record_id, attempts)?;
                    continue;
                }
            };
            let opened = match open_payload(self.user_id, &record_id, &self.vault_key, &blob) {
                Ok(opened) => opened,
                Err(error) => {
                    crate::agent::debuglog::log(&format!(
                        "lever: parked record `{record_id}` could not be opened ({error}) — \
                         dropped rather than retried forever"
                    ));
                    self.db.drop_parked(&record_id, attempts)?;
                    continue;
                }
            };
            let deleted = opened
                .row
                .get("deleted")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            if deleted {
                // A tombstone that was parked has nothing to wait for: it is skipped and
                // cleared, and it never comes back.
                self.db.clear_parked(&[record_id.as_str()])?;
                continue;
            }
            let cells: Vec<(String, serde_json::Value)> = match opened.row.as_object() {
                Some(map) => map
                    .iter()
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect(),
                None => {
                    self.db.drop_parked(&record_id, attempts)?;
                    continue;
                }
            };
            // ⚠ THE STORED `kind` IS **LOAD-BEARING** AND NOT DECORATION, and this is the
            // line that makes that a fact rather than a comment. `take_parked` reads the
            // column and `storage/db/tests/lever_dirty.rs` pins its round-trip, so it was
            // never write-only at the table — but this drain used to compute `let _ = kind;`
            // and dispatch on `opened.kind`, which is the trap the finding was about: a
            // future reader would conclude the column is decoration and stop maintaining it.
            //
            // THE TWO KINDS ARE THE SAME VALUE ON EVERY ROW THIS TREE WRITES — `park` takes
            // the kind and spells it into the column, and `CorpusRow`'s kind is the one the
            // envelope carries — so the check costs nothing today. What it buys is the row a
            // FUTURE writer produces by misspelling one of the two: a `task` payload parked
            // under `session`'s kind would otherwise be applied as a `task` because the
            // payload said so, writing a card into `tasks` from a row whose own table said
            // `sessions`.
            //
            // THE REFUSAL IS A `drop_parked`, and the reason is bounded rather than
            // permanent: the disagreement is IN the row, so no parent can ever arrive to fix
            // it and retrying every cycle is a permanent cost with no path to success. That
            // is the arm `drop_parked`'s doc already names — "a shape its own writer
            // refuses" — and the log carries the id and both spellings, never the blob.
            let stored = serde_json::to_string(&kind).unwrap_or_else(|_| "?".to_string());
            let opened_kind =
                serde_json::to_string(&opened.kind).unwrap_or_else(|_| "?".to_string());
            if stored != opened_kind {
                crate::agent::debuglog::log(&format!(
                    "lever: parked record `{record_id}` was REFUSED — its `kind` column says \
                     `{stored}` and the payload it opens says `{opened_kind}`, so this build \
                     cannot say which table the row belongs to; dropped rather than applied \
                     under the other kind"
                ));
                self.db.drop_parked(&record_id, attempts)?;
                continue;
            }
            let write = match opened.kind {
                RecordKind::Session => self.db.apply_session(&cells),
                RecordKind::Message => self.db.apply_message(&cells),
                RecordKind::NativeMessage => self.db.apply_native_message(&cells),
                RecordKind::Stage => self.db.apply_stage(&cells),
                RecordKind::Task | RecordKind::TaskArtifact => {
                    // THE PARK CARRIES NO WIRE `updated_at`, so the conflict comparison has no
                    // clock to compare against and the sentinel is the arm
                    // [`crate::lever::sync::apply::rfc3339_to_epoch_millis`]'s OWN failure arm
                    // reaches: **`i64::MAX`, "newer than anything", which APPLIES.**
                    //
                    // ⚠ AND THE SYMMETRY A COMMENT HERE USED TO CLAIM **DOES NOT EXIST**. It
                    // read "`i64::MIN` … reached by not having a stamp at all", which is the
                    // opposite of what `i64::MIN` means to the comparison every writer in this
                    // file makes — `pulled < local` (`storage/db/lever_apply.rs`, both the
                    // `task` and the `task_artifact` arm). `i64::MIN` reads as INFINITELY OLD,
                    // so it loses to EVERY local stamp ever written: the record is reported as
                    // a CONFLICT, the local row is marked dirty and pushed back out, and the
                    // queue never drains. A reader following that sentence would reintroduce
                    // exactly the stuck-queue outcome this repo's plan forbids, which is why
                    // the sentinel is named here and the reason is spelled at both ends.
                    //
                    // `i64::MAX` is bounded in a way `i64::MIN` is not: it applies the record,
                    // which is one wrong write the next pull can repair, rather than a record
                    // that conflicts forever.
                    let conflict_clock = i64::MAX;
                    if opened.kind == RecordKind::Task {
                        self.db.apply_task(&cells, conflict_clock)
                    } else {
                        self.db.apply_task_artifact(&cells, conflict_clock)
                    }
                }
            };
            match write {
                Ok(ApplyWrite::Written { .. }) => {
                    applied += 1;
                    self.db.clear_parked(&[record_id.as_str()])?;
                }
                Ok(ApplyWrite::Conflict { .. }) => {
                    // The local row won; the parked copy is spent.
                    self.db.clear_parked(&[record_id.as_str()])?;
                }
                // ⚠ THE ROW THE PARKED RECORD NAMED IS GONE LOCALLY, so the parked copy is
                // SPENT rather than parked: there is no row to write into and waiting for a
                // parent again can never succeed. Cleared, which is what a `RowGone` answer
                // means everywhere else in this file.
                Ok(ApplyWrite::Deleted { .. }) => {
                    self.db.clear_parked(&[record_id.as_str()])?;
                }
                Ok(ApplyWrite::Parked) => {
                    // STILL no parent. One more attempt, and the row stays.
                    //
                    // ⚠ THE ID IS NO LONGER COLLECTED, and the reason is that the count below
                    // is "how many rows APPLIED" rather than "how many are still waiting", so a
                    // vector of the waiting ones had no reader. `bump_parked_attempts` is the
                    // whole of this arm: the row stays parked, its attempt count moves, and the
                    // cap retires it from the re-open set once it reaches
                    // [`crate::storage::PARK_ATTEMPT_CAP`].
                    self.db.bump_parked_attempts(&record_id)?;
                }
                Ok(ApplyWrite::Rejected(reason)) => {
                    crate::agent::debuglog::log(&format!(
                        "lever: parked record `{record_id}` was refused ({reason}) — dropped"
                    ));
                    self.db.drop_parked(&record_id, attempts)?;
                }
                // ⚠ A TRANSIENT WRITE FAILURE RETAINS THE ROW AND BUOYS ITS COUNT — and
                // the old shape's `drop_parked` here was permanent loss on a transient
                // fault: disk full and SQLITE_BUSY are not facts about the record, the
                // write can succeed next cycle, and the pull cursor has already passed
                // it, so this row was the ONLY local copy. The bump is what makes the
                // cap reachable, so a row whose write fails EVERY cycle still retires
                // at the cap instead of re-opening forever — the pairing retention owes.
                Err(error) => {
                    crate::agent::debuglog::log(&format!("lever: parked record `{record_id}` could not be written ({error}) — RETAINED and re-tried next cycle: a write failure is not a fact about the record, and the pull cursor has passed it, so this row is the only local copy"));
                    self.db.bump_parked_attempts(&record_id)?;
                }
            }
        }
        // ⚠ **THE COUNT IS THE ROWS THAT APPLIED, AND NOT THE ROWS STILL WAITING FOR A
        // PARENT** — and the difference is a finding of its own, because the old shape
        // returned `still_missing.len()`, which is the OPPOSITE number: it reported every
        // record the drain LANDED as nothing and every record still parked as progress.
        //
        // The two are different facts and a caller reports them differently: a row whose
        // parent ARRIVED is a record this cycle LANDED, and a row whose parent has NOT is a
        // record still waiting. A `0` here with a full park means the drain did nothing; a
        // `1` with an empty park and a written row means it did — which is the only pair of
        // figures that says which.
        //
        // `parked_drained` on [`SyncCycle`] is documented as "how many records the park drain
        // APPLIED", so this is the count that word means. A row that was REFUSED, DROPPED or
        // cleared because its local row is gone is not an application either, and it is not
        // counted here: the count is the `Written` arm and nothing else.
        Ok(applied)
    }

    /// Walk the six corpus tables, keyset-paged, ONE PAGE AT A TIME — see [`walk`].
    ///
    /// A page iterator and not a row iterator, because the memory bound is the point, and
    /// the tables are walked in dependency order: `sessions` first, because its id is the
    /// subject of two other kinds' record ids and the `session_id` of the two message
    /// tables.
    fn corpus(&self) -> walk::CorpusWalk<'_> {
        walk::CorpusWalk::new(self.db, self.page_rows)
    }
}

#[cfg(test)]
mod tests {
    //! The ENGINE's tests: `seed` walks all six tables and pushes every row, in one
    //! batch, under the record ids ADR 0147 §2 fixes.
    use super::*;
    use crate::types::SessionInfo;
    use rand::Rng as _;
    use url::Url;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const USER: &str = "user-0123456789abcdef";

    /// A key that is not the all-zero key, so a seal that ignored it would still fail
    /// every open.
    fn test_key() -> [u8; VAULT_KEY_SIZE] {
        let mut key = [0u8; VAULT_KEY_SIZE];
        rand::rng().fill(&mut key);
        key
    }

    /// A client pointed at `server`, carrying a device token.
    fn client(server: &MockServer) -> LeverClient {
        LeverClient::new(
            Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
            "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
        )
    }

    /// Write one row into each of the six corpus tables, plus a second session so the
    /// page bound is exercised.
    fn seed_corpus(db: &Db) {
        // A CUSTOM SPACE, and not the repo's own path: `create_task` seeds a default
        // stage set for the Space it is given, so pointing the fixture at a real
        // checkout would read THAT Space's board and make the corpus a function of
        // whoever ran the test.
        let space = "/home/tester/Coding/lever-sync-fixture";
        for id in ["arch_seed", "arch_second"] {
            db.record_session(&SessionInfo {
                session_id: id.to_string(),
                cwd: space.into(),
                capabilities: serde_json::json!({}),
                config_options: None,
                archived: false,
                title: None,
                context_usage: None,
                cost_usd: None,
                is_subagent: false,
            })
            .expect("a session writes");
        }
        db.record_message("arch_seed", "agent-text", Some("k1"), "{}")
            .expect("a message writes");
        db.insert_native_message("arch_seed", 7, "assistant", "{}")
            .expect("a native message writes");
        let task = db
            .create_task(space, "First card", None, None)
            .expect("a task writes");
        db.write_artifact(&task.id, "plan", "# Plan")
            .expect("an artifact writes");
        // `create_task` SEEDS the default stage set, so `doing` is already there and a
        // second write of it is a `StageSlugTaken`. A custom slug is the fixture.
        db.create_stage(space, "triage", "Triage", None)
            .expect("a stage writes");
    }

    /// THE WIRE'S ACTUAL RECORD IDS ACROSS A MULTI-BATCH PUSH — the count claim, and the
    /// one that decides whether the batch boundary costs a record.
    ///
    /// ⚠ `push`'s doc comment and its code disagree, and this test exists because the
    /// disagreement is only visible at the CALLER. `PushBatch::push` flushes the held
    /// batch, then `self.batch.push(record.clone())` KEEPS the crossing record and
    /// returns `Some((flushed, record))` — so the crossing record is ALREADY in the new
    /// batch. Both of `seed`'s and `sync_once`'s call sites then call `batch.push(kept)` a
    /// second time, so the crossing record is handed back a record the batcher still holds.
    /// The batcher's own tests never exercise either caller — they assert `batch.len() == 1`
    /// after a boundary and stop — so nothing reddened.
    ///
    /// THE MEASUREMENT IS THE REQUEST BODY, per call site, because the two paths share the
    /// batcher and a single combined count could not say which one duplicated. `seed` is
    /// driven through a real corpus seeded with `seed_corpus` at a page bound of 2 — the
    /// same fixture its sibling test uses, so its non-vacuity is the same figure that test
    /// computes. `sync_once` is driven with an eight-record `dirty` list this test wrote,
    /// which is the half whose claim can be exact: the input set is known, so "every
    /// sealed id arrived exactly once" is an equality rather than a comparison against
    /// whatever a walk happened to read.
    ///
    /// ⚠ A BOUNDARY IS ONLY PROVEN IF ONE HAPPENED. Each half asserts its own POST count
    /// against a single-request batch first: a corpus or a `dirty` list small enough to go
    /// out in one request would make the whole test vacuous, and the first spelling of
    /// this test reddened on an EMPTY corpus (`[]` sent ids, zero requests) rather than on
    /// the duplication it was written to see.
    #[tokio::test]
    async fn a_multi_batch_push_sends_every_record_id_exactly_once() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/sync/records"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [],
            })))
            .mount(&server)
            .await;
        Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/v1/sync/records"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [], "next_cursor": 0, "truncated": false,
            })))
            .mount(&server)
            .await;

        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
        seed_corpus(&db);
        let lever = client(&server);

        // ── `seed`'s call site ──────────────────────────────────────────────────
        let page = 2;
        let expected = db.sessions_page_for_sync(None, page).unwrap().len()
            + db.messages_page_for_sync(0, page).unwrap().len()
            + db.native_messages_page_for_sync("", 0, page).unwrap().len()
            + db.tasks_page_for_sync("", page).unwrap().len()
            + db.task_artifacts_page_for_sync("", "", page).unwrap().len()
            + db.stages_page_for_sync("", "", page).unwrap().len();
        let engine = SyncEngine::new(&db, &lever, USER, test_key()).with_page_rows(page);
        let pushed = engine.seed().await.expect("the seed pushes");
        let seed_ids = pushed_ids(&server.received_requests().await.expect("requests"));
        assert!(
            seed_ids.len() >= 2,
            "THE NON-VACUITY WITNESS for `seed`: the corpus really is big enough to cross \
             the byte bound, so at least two requests went out. {expected} rows are in the \
             corpus, {pushed} were sealed, {} ids went out.",
            seed_ids.len()
        );

        // ── `sync_once`'s call site ─────────────────────────────────────────────
        // Eight records under a budget ONE cannot reach, so every record after the first
        // crosses a boundary and there are seven of them to duplicate across.
        let dirty: Vec<SealedRecord> = (0..8)
            .map(|index| SealedRecord {
                record_id: format!(
                    "message{d}arch_multi_batch{d}agent-text{d}k{index}",
                    d = ids::RECORD_ID_DELIMITER
                ),
                payload: vec![index as u8 + 1; 64],
            })
            .collect();
        let dirty_ids: Vec<String> = dirty
            .iter()
            .map(|record| record.record_id.clone())
            .collect();
        let before = server.received_requests().await.expect("requests").len();
        let engine2 = SyncEngine::new(&db, &lever, USER, test_key()).with_page_rows(page);
        engine2
            .sync_once_with(&dirty)
            .await
            .expect("the cycle pushes");
        let cycle_ids = pushed_ids(&server.received_requests().await.expect("requests")[before..]);
        assert!(
            cycle_ids.len() >= 2,
            "THE NON-VACUITY WITNESS for `sync_once`: eight records under an unreachable \
             budget crossed the bound, so more than one request went out. {} ids went out.",
            cycle_ids.len()
        );

        assert_eq!(
            cycle_ids.len(),
            dirty.len(),
            "the wire carried EXACTLY the {} sealed records and nothing more — {} went out. \
             Sent: {cycle_ids:?}\nSealed: {dirty_ids:?}",
            dirty.len(),
            cycle_ids.len(),
        );
        let mut unique = cycle_ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(
            unique.len(),
            cycle_ids.len(),
            "no record_id went out TWICE: a boundary must neither cost a record nor send \
             one twice — {cycle_ids:?}"
        );
        assert_eq!(
            unique,
            {
                let mut want = dirty_ids.clone();
                want.sort();
                want
            },
            "every sealed id arrived exactly once, and the set is the sealed set"
        );
    }

    /// Every `record_id` in every request body, in arrival order — the wire as lever
    /// would see it.
    fn pushed_ids(requests: &[wiremock::Request]) -> Vec<String> {
        requests
            .iter()
            .filter(|request| request.method.as_str() == "POST")
            .flat_map(|request| {
                let body: serde_json::Value = serde_json::from_slice(&request.body).expect("json");
                body.as_array()
                    .expect("an array")
                    .iter()
                    .map(|record| record["record_id"].as_str().expect("an id").to_string())
                    .collect::<Vec<String>>()
            })
            .collect()
    }

    /// `seed` walks all six tables, seals every row, and pushes it in ONE batch because
    /// the fixture is tiny — under the record ids ADR 0147 §2 fixes.
    #[tokio::test]
    async fn seed_pushes_every_row_of_all_six_tables() {
        let server = MockServer::start().await;
        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
        seed_corpus(&db);

        Mock::given(method("POST"))
            .and(path("/v1/sync/records"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [],
            })))
            .mount(&server)
            .await;

        let lever = client(&server);
        let engine = SyncEngine::new(&db, &lever, USER, test_key()).with_page_rows(2);
        // THE FIGURE IS SUMMED OVER **THE SAME PAGE BOUND THE WALK USES**, and that is
        // not a detail: the readers clamp their limit, so a probe that asked for 100 and
        // a walk that pages at 2 would count different corpora. The first spelling of
        // this assertion summed at 100 and reddened against a walk that had (correctly)
        // walked the smaller figure — the walk was right and the probe was not.
        let page = engine.page_rows();
        // ⚠ `stages` IS PAGED, NOT READ IN ONE GO, and the probe has to say so. The
        // fixture's Space carries `create_task`'s FIVE default stages plus the custom
        // `triage` = SIX rows, and the bound is 2, so the stage table takes three pages.
        // A single-page probe read 2 and the walk used to return 2 as well — the two
        // agreed, and both were wrong, which is why this test never reddened on the
        // truncation. Draining the table to exhaustion is the honest figure: it counts
        // the table's ROWS rather than its first page.
        let stage_rows = {
            let mut after = (String::new(), String::new());
            let mut total = 0usize;
            loop {
                let rows = db
                    .stages_page_for_sync(&after.0, &after.1, page)
                    .expect("the stage reader pages");
                total += rows.len();
                let short = rows.len() < page as usize;
                if let Some(((space_path, slug), _)) = rows.last() {
                    after = (space_path.clone(), slug.clone());
                }
                if short {
                    break;
                }
            }
            total
        };
        let expected = db.sessions_page_for_sync(None, page).unwrap().len()
            + db.messages_page_for_sync(0, page).unwrap().len()
            + db.native_messages_page_for_sync("", 0, page).unwrap().len()
            + db.tasks_page_for_sync("", page).unwrap().len()
            + db.task_artifacts_page_for_sync("", "", page).unwrap().len()
            + stage_rows;
        assert!(
            expected >= 6,
            "the fixture has at least one row in each of the six tables: {expected}"
        );
        assert!(
            stage_rows
                > db.stages_page_for_sync("", "", page)
                    .expect("the stage reader pages")
                    .len(),
            "THE PREMISE for the drain above: the stage table really is MORE THAN ONE PAGE \
             at this bound, so a first-page figure and a whole-table figure differ — and \
             the walk has to return the second"
        );
        let pushed = engine.seed().await.expect("the seed pushes");
        assert_eq!(
            pushed, expected,
            "every row of all six tables, counted by the readers at the walk's own bound"
        );
        let received = server.received_requests().await.expect("requests");
        assert_eq!(received.len(), 1, "one batch, because the corpus is tiny");
        let body: serde_json::Value = serde_json::from_slice(&received[0].body).expect("json");
        let ids: Vec<String> = body
            .as_array()
            .expect("an array")
            .iter()
            .map(|record| record["record_id"].as_str().expect("an id").to_string())
            .collect();
        let session_id = format!(
            "session{}{}arch_seed",
            ids::RECORD_ID_DELIMITER,
            ids::RECORD_ID_DELIMITER
        );
        assert!(
            ids.contains(&session_id),
            "the session's id is ADR §2's three-part form: {ids:?}"
        );
        let message_id = format!(
            "message{}arch_seed{}agent-text{}k1",
            ids::RECORD_ID_DELIMITER,
            ids::RECORD_ID_DELIMITER,
            ids::RECORD_ID_DELIMITER
        );
        assert!(
            ids.contains(&message_id),
            "the message's id is the FOUR-part form: {ids:?}"
        );
        assert!(
            ids.iter().any(|id| id.starts_with("task_artifact")),
            "and the artifact's is the composite-key form: {ids:?}"
        );
        // The corpus is pushed and NOTHING is pulled, so no cursor exists to speak of.
        assert_eq!(
            db.lever_sync_state(USER).expect("reads"),
            None,
            "a seed does not advance the PULL's cursor"
        );
    }
}

// THE DIRTY ROW'S JOURNEY'S TESTS LIVE IN `tests/dirty_push.rs`, attached by the `#[path]`
// below — the same shape `tombstone.rs` uses and for the same measured reason: this file is
// at its production gate with its inline tests counted in.
//
// ⚠ THE SUBJECT IS THE ONE THIS FILE DECIDES: a dirty row is found by its PRIMARY KEY
// through six keyset read-alls, and a marker whose row cannot be sealed stays on the queue.
// Both halves are claims about `cells_for` and `sync_once` and nothing else.
#[cfg(test)]
#[path = "tests/dirty_push.rs"]
mod dirty_push_tests;

// THE PARK DRAIN'S ARM DISCIPLINE lives in `tests/park_drain.rs`, attached by the
// `#[path]` below — the same shape and the same reason: which VERB a parked row's
// failure calls (the cap arm, the transient-write arm, the permanent arms) is a subject
// of its own, and its fixtures are engine fixtures.
#[cfg(test)]
#[path = "tests/park_drain.rs"]
mod park_drain_tests;

// THE TOMBSTONE GRAMMAR'S TESTS (ADR 0150) LIVE IN `tests/tombstone.rs`, attached by the
// `#[path]` below — the shape `seal.rs` and `apply.rs` use for the same reason. `engine.rs`
// is 698 code lines against a production gate of 800 with its inline tests counted in (it
// was 688 before this task), and a six-kind fixture that drives `CorpusWalk` plus its
// per-kind assertions is not a small addition; ADR 0113's subject rule puts a separate
// subject in a separate file, and the in-unit precedent is this same `#[path]` shape.
//
// ⚠ THE SUBJECT IS THE ONE THIS FILE'S `push_tombstone_for_parts` DECIDES: a delete's
// record id is the DELETED ROW'S OWN id, for all six kinds and under BOTH `message`
// spellings. `push_tombstone` above is the thin session-shaped caller and its doc points at
// the file that pins what the widened form has to keep holding.
#[cfg(test)]
#[path = "tests/tombstone.rs"]
mod tombstone_tests;
