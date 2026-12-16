//! The BATCHER: two independent bounds, and the byte one is the one that binds.
//!
//! `maxSyncPushBytes` (4 MiB, `handlers_sync.go:112`) answers **413** and
//! `maxSyncRecordsPerPush` (4 096, `:157`) answers **400** with a message saying "not too
//! large, too numerous". Both are applied here, because hitting the wrong one produces the
//! wrong status — and the BYTE bound is the one that binds in practice: lever's own
//! arithmetic at `:147` puts the byte cap at ~1,700 records for this corpus, so a batch is
//! sized by ACCUMULATED SEALED BYTES and never by record count.
//!
//! ⚠ THE SIZE IS MEASURED IN THE **ENCODED** FORM, because the bound is on the request
//! BODY: base64 inflates a payload by 4/3 and the record ids and JSON punctuation ride on
//! top. Sizing against the raw blob length would send a body over the bound and eat a 413,
//! so [`PushBatch::bytes`] counts what lever's own `http.MaxBytesReader` measures.

use crate::lever::client::http::LeverClient;
use crate::lever::client::types::{PushRecord, PushResult};

use super::SyncError;

/// How many records ONE push may carry — lever's `maxSyncRecordsPerPush`
/// (`handlers_sync.go:157`), which answers **400** and not 413.
///
/// ⚠ IT NEVER BINDS IN PRACTICE, on lever's own measurement: its comment at `:147` puts the
/// 4 MiB byte cap at ~1,700 records for this corpus, so a batch sized by bytes crosses
/// 4 096 only if its records are absurdly small. Both bounds are applied because the two
/// failures differ — a byte overrun is a 413 and a count overrun is a 400 — and a batcher
/// that knew only one of them would answer the wrong one.
pub const PUSH_MAX_RECORDS: usize = 4_096;

/// How many BYTES one push body may carry — lever's `maxSyncPushBytes`
/// (`handlers_sync.go:112`), which answers **413**.
///
/// ⚠ A CEILING ON THE *BODY*, not on the record: the body is a JSON array of
/// `{"record_id": …, "payload": "<base64>"}`, so base64 inflates the payload by 4/3 and the
/// ids and punctuation ride on top. Sizing a batch against the RAW blob length would send a
/// body over the bound and eat a 413, so [`PushBatch::bytes`] counts the ENCODED form — the
/// byte count lever's own `http.MaxBytesReader` measures. The 4/3 is priced into
/// [`DEFAULT_PUSH_BUDGET`] rather than into this constant, so the two figures a reader
/// compares are like for like.
pub const PUSH_MAX_BYTES: usize = 4 * 1024 * 1024;

/// The byte ceiling ONE PUSH is batched against: 3 MiB.
///
/// [`PUSH_MAX_BYTES`] minus what the envelope costs. base64's 4/3 is the whole of the
/// arithmetic that matters — 3 MiB of blob is exactly 4 MiB of payload text — and the record
/// ids, the two keys' quotes and the array's own brackets are the margin left over. A batch
/// flushed against this figure is a batch lever accepts; one flushed against the raw 4 MiB
/// figure is a batch that eats a 413.
pub const DEFAULT_PUSH_BUDGET: usize = 3 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedRecord {
    /// ADR 0147 §2's natural key for the row.
    pub record_id: String,
    /// `nonce(12) ‖ ciphertext ‖ tag(16)`, the whole blob.
    pub payload: Vec<u8>,
}

impl From<SealedRecord> for PushRecord {
    fn from(record: SealedRecord) -> Self {
        Self {
            record_id: record.record_id,
            payload: record.payload,
        }
    }
}

// ── the batcher ───────────────────────────────────────────────────────────────

/// Accumulates sealed records and flushes at ONE of two bounds — whichever it
/// crosses first, which in practice is always the byte one.
#[derive(Debug)]
pub struct PushBatch {
    budget: usize,
    batch: Vec<SealedRecord>,
    /// The accumulated ENCODED size: what the request body carries, not the raw
    /// blob length. See [`PUSH_MAX_BYTES`] for why the difference is load-bearing.
    bytes: usize,
    /// The accumulated RAW blob size, for a caller reporting corpus size rather than
    /// wire size.
    raw_bytes: usize,
}

impl PushBatch {
    /// A batcher with an explicit byte ceiling.
    pub fn with_budget(budget: usize) -> Self {
        Self {
            budget,
            batch: Vec::new(),
            bytes: 0,
            raw_bytes: 0,
        }
    }

    /// Add one record, FLUSHING FIRST when this one would cross either bound.
    ///
    /// ⚠ THE FLUSH IS BEFORE THE PUSH AND NOT AFTER. An over-bound flush answers
    /// 413 on bytes or 400 on count, and a batch that grew past a bound and only
    /// then noticed it would have sent the request that got refused. An EMPTY batch
    /// is never flushed, so a record larger than the whole budget still travels
    /// alone — lever's own rule that a single record over the bound is returned
    /// rather than dropped, applied to the write side.
    ///
    /// ⚠ IT TAKES THE RECORD BY VALUE AND RETURNS THE FLUSHED BATCH AS THE FIRST
    /// ALTERNATIVE, so the crossing record is NOT lost to the caller: the shape a
    /// caller writes is `if let Some(flushed) = batch.push(record) { send(flushed) }`
    /// and the record it just handed over is in `batch` afterwards. Returning
    /// `Option<(Vec<SealedRecord>, SealedRecord)>` would have been the other honest
    /// spelling and was not taken, because the pair forces every caller to
    /// destructure a tuple to do what an `if let` already says.
    ///
    /// ⚠ **AND THE CALLER MUST NOT HAND IT BACK.** The crossing record is RETURNED as
    /// the pair's second element *and* is still held by the batcher, because the
    /// batcher has to keep accumulating across the boundary — so a caller that calls
    /// `push(kept)` again is adding a SECOND copy of a record the batch already has.
    /// `a_multi_batch_push_sends_every_record_id_exactly_once` measures the wire: eight
    /// sealed records in, eight record ids out, no repeats. Both call sites used to push
    /// `kept` back in, and the measurement is that they were wasteful rather than
    /// lossy — the duplicate went out in the NEXT batch under the SAME record id, and
    /// lever's `upsertSyncRecordSQL` is an `ON CONFLICT (user_id, record_id) DO UPDATE`
    /// that overwrites the payload it is sent. Nothing was lost and nothing was
    /// corrupted; what it cost was real, and it is a per-boundary cost rather than a
    /// one-off: every boundary crossed pushed one record that was already on the server,
    /// so a corpus of N records under B boundaries wrote N + B upserts, and each one
    /// allocated a fresh version from the server's counter (`next_ver + $2` over the
    /// whole request), so B records' versions were allocated twice and every other
    /// device's pull saw those B ids move again.
    ///
    /// ⚠ THE ANSWER IS A PAIR, AND THE PAIR IS THE POINT. The first spelling of this
    /// method did `return self.take()`, which DROPPED the record it was handed — a
    /// corpus with one hole per batch boundary and no error anywhere. The second
    /// spelling flushed and pushed but answered `Option<Vec<…>>`, which cannot say
    /// "these went and this one is still here" without the caller guessing. So the
    /// boundary answers BOTH: the batch that goes on the wire, and the record that
    /// starts the next one — the latter so a caller that is NOT accumulating (a
    /// caller batching by hand, say) can still see what the boundary cost it.
    pub fn push(&mut self, record: SealedRecord) -> Option<(Vec<SealedRecord>, SealedRecord)> {
        let size = encoded_size(&record);
        if !self.batch.is_empty()
            && (self.bytes + size > self.budget || self.batch.len() + 1 > PUSH_MAX_RECORDS)
        {
            let flushed = self.take().expect("the batch is not empty");
            self.bytes += size;
            self.raw_bytes += record.payload.len();
            // A CLONE and not the record itself, because the record has to survive this
            // call: it is handed back in the pair AND it stays in the batch, and the
            // caller's own copy is the one being moved. See the doc above for why a
            // caller must not push that copy back in.
            self.batch.push(record.clone());
            return Some((flushed, record));
        }
        self.bytes += size;
        self.raw_bytes += record.payload.len();
        self.batch.push(record);
        None
    }

    /// Drain the batch, leaving the batcher empty. `None` when it holds nothing,
    /// because an empty POST is a request spent to say nothing.
    pub fn take(&mut self) -> Option<Vec<SealedRecord>> {
        if self.batch.is_empty() {
            return None;
        }
        let drained = std::mem::take(&mut self.batch);
        self.bytes = 0;
        self.raw_bytes = 0;
        Some(drained)
    }

    /// The records held so far, without draining.
    pub fn pending(&self) -> &[SealedRecord] {
        &self.batch
    }

    /// How many records the batch holds.
    pub fn len(&self) -> usize {
        self.batch.len()
    }

    /// Whether the batch is empty.
    pub fn is_empty(&self) -> bool {
        self.batch.is_empty()
    }

    /// The accumulated ENCODED byte count.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// The accumulated RAW blob byte count.
    pub fn raw_bytes(&self) -> usize {
        self.raw_bytes
    }

    /// Push the pending records and return what lever echoed back.
    pub async fn flush(&mut self, client: &LeverClient) -> Result<Vec<PushResult>, SyncError> {
        let Some(batch) = self.take() else {
            return Ok(Vec::new());
        };
        let wire: Vec<PushRecord> = batch.into_iter().map(Into::into).collect();
        Ok(client.push_records(&wire).await?)
    }
}

/// What the wire carries for one record: base64's 4/3, the id, and the two keys'
/// quotes, colons and commas. Punctuation is PRICED rather than measured because
/// the batcher's figure has to be reachable without serialising the body it
/// predicts.
///
/// ⚠ THE ENCODED LENGTH IS COMPUTED, NOT `encoded_len` — base64 0.22's `Engine` has
/// no such method, and the arithmetic is exact for the standard alphabet:
/// `4 * ceil(n / 3)`, which is what `STANDARD` (padded) emits. The fixture below is
/// the pin: three lengths whose padded encodings are 4, 44 and 4 bytes shorter than
/// an unpadded count would be, so an implementation that dropped the padding would
/// under-count and send a body over the bound.
fn encoded_size(record: &SealedRecord) -> usize {
    let n = record.payload.len();
    base64_padded_len(n) + record.record_id.len() + 34
}

/// The length base64's STANDARD (padded) alphabet gives `n` bytes.
///
/// `4 * ceil(n / 3)`: a full three-byte group is four characters, and a leftover of
/// one or two bytes still occupies a whole group WITH its padding. The leftover
/// cases are therefore the same width, which is why they are one arm and not two —
/// and the padding is the reason an unpadded count would under-count and send a body
/// over lever's bound.
fn base64_padded_len(n: usize) -> usize {
    (n / 3) * 4 + if n.is_multiple_of(3) { 0 } else { 4 }
}

#[cfg(test)]
mod tests {
    //! The BATCHER's tests: the byte bound before the count bound, the count bound on
    //! its own, and the oversized record that is never dropped.
    use super::*;
    use crate::lever::ids;
    use base64::Engine as _;

    #[test]
    fn the_batcher_flushes_on_bytes_before_it_flushes_on_count() {
        // The budget the production batcher uses, and a fixture whose records are a
        // third of it: `PUSH_MAX_RECORDS` is 4 096, so a count-only batcher reaches
        // this corpus without ever flushing.
        let budget = DEFAULT_PUSH_BUDGET;
        let third = budget / 3;
        let big = |filler: u8| SealedRecord {
            record_id: format!(
                "session{}{}arch_0d9f{filler}",
                ids::RECORD_ID_DELIMITER,
                ids::RECORD_ID_DELIMITER
            ),
            payload: vec![filler; third],
        };
        let mut batch = PushBatch::with_budget(budget);
        assert!(batch.push(big(1)).is_none(), "the first record fits alone");
        assert!(batch.push(big(2)).is_none(), "… and so does the second");
        assert_eq!(batch.len(), 2, "two records are held, far under 4 096");

        let (flushed, kept) = batch
            .push(big(3))
            .expect("the third crosses the BYTE bound");
        assert_eq!(
            flushed.len(),
            2,
            "… and the two held records are what goes on the wire"
        );
        assert_eq!(
            kept.payload,
            big(3).payload,
            "… and the crossing record is HANDED BACK rather than dropped, which is the \
             bug the first two spellings of `push` had"
        );
        assert_eq!(
            batch.len(),
            1,
            "… and the batcher holds it for the next push"
        );
        assert!(
            batch.len() < PUSH_MAX_RECORDS,
            "the COUNT bound is nowhere near — {} of {PUSH_MAX_RECORDS}",
            batch.len()
        );
        assert!(
            batch.bytes() <= budget,
            "the batch never exceeds its budget: {} of {budget}",
            batch.bytes()
        );

        // The ENCODED figure is what is measured, so a batch AT the budget is a body
        // under lever's 4 MiB — the 4/3 is priced, not hoped for.
        let raw = batch.raw_bytes();
        assert!(
            batch.bytes() > raw,
            "base64's 4/3 is in the figure: {} encoded against {} raw",
            batch.bytes(),
            raw
        );
        assert!(
            base64_padded_len(raw) + batch.bytes() < PUSH_MAX_BYTES,
            "the arithmetic is stated rather than asserted: {} + {} against a {} bound",
            base64_padded_len(raw),
            batch.bytes(),
            PUSH_MAX_BYTES
        );

        // … and the padded-alphabet arithmetic the batcher prices with is EXACT, which
        // is what makes the figure above a measurement rather than a hope.
        for length in [0usize, 1, 2, 3, 4, 27, 28, 1_000, 1_048_576] {
            let encoded = base64::engine::general_purpose::STANDARD
                .encode(vec![0u8; length])
                .len();
            assert_eq!(
                encoded,
                base64_padded_len(length),
                "`{length}` bytes encode to {encoded} characters, padded"
            );
        }
    }

    /// The COUNT bound exists too, and it is the one that answers 400 rather than 413:
    /// tiny records under a budget no fixture can reach, so ONLY the count ends the
    /// batch — and the boundary hands the crossing record back rather than dropping it.
    ///
    /// ⚠ THE OFF-BY-ONE IS THE SUBJECT, AND IT IS MEASURED RATHER THAN ARGUED. The
    /// batcher's predicate is `batch.len() + 1 > PUSH_MAX_RECORDS`, so the batch fills to
    /// EXACTLY the bound and the record that ARRIVES at the bound is the one that flushes
    /// it: the bound goes out and the record stays. Three earlier spellings of this test
    /// read the batch's length AFTER the refusing call and asserted the bound there, which
    /// reddened by one — the state after a flush is one record. The length is therefore
    /// read INSIDE the loop, at the last record the batcher accepted.
    #[test]
    fn the_count_bound_flushes_when_the_byte_bound_cannot() {
        // A budget no fixture can reach, so the byte bound cannot fire and the count
        // bound is the only one left to prove.
        let mut batch = PushBatch::with_budget(usize::MAX / 2);
        let tiny = || SealedRecord {
            record_id: "session\u{1}\u{1}arch_0d9f".to_string(),
            payload: vec![0u8; 32],
        };
        let per_record = encoded_size(&tiny());
        assert!(
            per_record * (PUSH_MAX_RECORDS + 2) <= usize::MAX / 2,
            "the fixture's arithmetic: the whole run fits the unreachable budget"
        );

        let mut accepted = 0usize;
        let mut held_at_bound = 0usize;
        let flushed_at;
        loop {
            match batch.push(tiny()) {
                None => {
                    accepted += 1;
                    held_at_bound = batch.len();
                    assert!(
                        accepted <= PUSH_MAX_RECORDS,
                        "the batch grew past {} without flushing",
                        PUSH_MAX_RECORDS
                    );
                }
                Some((out, kept)) => {
                    assert_eq!(kept.payload.len(), 32, "the crossing record is handed back");
                    flushed_at = (out.len(), batch.len());
                    break;
                }
            }
        }
        assert_eq!(
            accepted, PUSH_MAX_RECORDS,
            "the batcher took exactly the bound and no more"
        );
        assert_eq!(
            held_at_bound, PUSH_MAX_RECORDS,
            "… and was at exactly the bound when the refusing record arrived"
        );
        assert_eq!(
            flushed_at,
            (PUSH_MAX_RECORDS, 1),
            "… so the flush carried the bound and left the crossing record held — the \
             record a dropped implementation would have lost"
        );
        assert!(
            batch.bytes() < DEFAULT_PUSH_BUDGET,
            "the byte bound never came close: {} of {DEFAULT_PUSH_BUDGET}",
            batch.bytes()
        );
    }

    /// A record LARGER than the whole budget still travels, alone. Lever's own rule is
    /// that a single record over the bound is returned rather than dropped, and the
    /// write side has to agree or the corpus has a hole in it.
    #[test]
    fn a_record_larger_than_the_budget_is_not_dropped() {
        let mut batch = PushBatch::with_budget(64);
        let huge = SealedRecord {
            record_id: "session\u{1}\u{1}arch_0d9f".to_string(),
            payload: vec![7u8; 4096],
        };
        assert!(
            batch.push(huge).is_none(),
            "an empty batch never flushes, so an oversized record is held"
        );
        assert_eq!(
            batch.len(),
            1,
            "… so the oversized record is held, not dropped"
        );
        assert_eq!(batch.take().expect("it drains").len(), 1);
    }
}
