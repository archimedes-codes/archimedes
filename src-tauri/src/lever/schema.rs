//! The payload schema: the JSON envelope every sealed lever record carries.
//!
//! lever stores `payload` as opaque bytes — `docs/api-v1.md:493-498` says it "does
//! not open it — it has no key, no password and nothing to derive one with" — and
//! it has no `kind` column by decision. So the client invents the envelope, and
//! inventing it means carrying its own version byte: nothing server-side provides
//! one, nothing server-side requires one, and a future format change orphans the
//! corpus by convention instead of by version if there is none. Both halves are
//! settled in ADR 0147 §3, and the tombstone in §4.
//!
//! ⚠ THIS MODULE IS THE IMPORT SOURCE, NOT THE SINK. `ids.rs` imports
//! [`RecordKind`] from here because `record_id`'s signature names it; `schema.rs`
//! never imports from `ids.rs`. A cycle between the two is a compile error with no
//! obvious fix, and the natural instinct is the other way round.

use serde::{Deserialize, Serialize};

/// The payload schema version this build writes. A reader MUST refuse a value it
/// does not know; see the ADR.
///
/// It is a `u8` and not a `u32` because it rides INSIDE the ciphertext of every
/// record and every one of them pays for it: one byte against a corpus in the
/// thousands of records. A version that outgrows a byte is a version that needs a
/// new envelope, not a wider field.
pub const PAYLOAD_SCHEMA_VERSION: u8 = 1;

/// The one discriminator the envelope carries, and the six kinds ADR 0147 §2's
/// table tabulates.
///
/// `rename_all = "snake_case"` is the wire form: `"session"`, `"message"`,
/// `"native_message"`, `"task"`, `"task_artifact"`, `"stage"`. It is the same six
/// strings the record-id convention leads with, which is why the two conventions
/// cannot drift into disagreeing about what a kind IS — one enum, two uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    Session,
    Message,
    NativeMessage,
    Task,
    TaskArtifact,
    Stage,
}

/// The envelope every sealed payload carries. `v` is FIRST in the serialised
/// order — serde_json preserves declaration order for structs.
///
/// First is not decoration. It is the one byte position a reader can check before
/// it commits to parsing the rest, and the position a tool classifying unknown
/// blobs by hand looks at. The claim is pinned on the RAW JSON STRING's first two
/// characters and not on a parsed map, because a map's iteration order proves
/// nothing about the wire.
///
/// ⚠ `version` here is NOT lever's `version`. The `sync_record_versions` table has
/// a `version` column that means the sync counter a pull pages on, and two fields
/// with that name and different meanings in one row is exactly why the schema
/// version lives inside the ciphertext under the name `v`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PayloadEnvelope {
    pub v: u8,
    pub kind: RecordKind,
    /// The ROW'S OWN session id, and the EMPTY STRING where its table has none.
    /// NEVER the user id.
    ///
    /// The rule, in full, is ADR 0147 §3's amendment: `session`, `message` and
    /// `native_message` carry their row's real session id (a `session` row's `id` IS
    /// one, the other two have a `session_id` column); `task`, `task_artifact` and
    /// `stage` carry `""`, because those three tables hold no session id in any
    /// column and a value invented for them would be a lie a reader could not detect.
    ///
    /// ⚠ IT IS NEVER THE USER ID. That value is already bound into the AAD every blob
    /// is authenticated under, so a second copy in here would be one value under two
    /// names — and the pre-amendment build wrote exactly that, which put a lever USER
    /// id in a field named `session_id` in the same corpus a
    /// [`tombstone`] fills with a real Archimedes session id. One field, two meanings,
    /// no way for a reader to tell them apart. The corpus is not AAD-bound in its
    /// payload, so nothing downstream could have caught it, and `v` does not
    /// discriminate it: this is the guess ADR 0147 §3 forbids a reader from having to
    /// make. `every_sealed_envelope_carries_its_own_session_id_and_never_the_user` in
    /// `sync/seal.rs` pins all six kinds, empty included.
    pub session_id: String,
    pub row: serde_json::Value,
}

/// A tombstone: lever has no delete verb, so a delete travels as a record whose
/// payload says it is deleted (ADR 0007 Decision 7). `row` is empty.
///
/// ⚠ IT BUILDS THE SAME ENVELOPE A CORPUS ROW DOES, with a REAL session id in
/// `session_id` — which is the reason the field is the row's session id and never the
/// user id: the two writers share one struct, so a field whose meaning depends on
/// which writer filled it is a field no reader can use. This function already took a
/// session id and needed no change when [`PayloadEnvelope::session_id`]'s rule was
/// corrected; the writer that did change was the corpus row's.
///
/// ⚠ THE SPELLING IS NOT AUTHORITY. `{"deleted": true}` comes from
/// `lever:docs/research/total-sync-design.md` (~line 186), a research document
/// lever's own ADR 0007 corrects three other claims against; ADR 0007 Decision 7
/// says only "Deletion is a tombstone INSIDE the encrypted payload" and does NOT
/// fix the JSON. It is safe to change precisely because lever is payload-agnostic
/// (ADR 0147 §4): any spelling works between our own readers and writers, and `v`
/// is what would discriminate a changed one.
///
/// ⚠ The signature takes `(kind, session_id)` and so reaches only the three kinds
/// whose subject IS a session id. A delete of a `task` / `task_artifact` / `stage`
/// row is local-only and pushes nothing, because those kinds' subject is a
/// `space_path` this function has no parameter for. Widening it is a decision for
/// the task that needs a Board delete — recorded in ADR 0147's Consequences so it
/// is not discovered from a missing row.
pub fn tombstone(kind: RecordKind, session_id: &str) -> PayloadEnvelope {
    PayloadEnvelope {
        v: PAYLOAD_SCHEMA_VERSION,
        kind,
        session_id: session_id.to_string(),
        row: serde_json::json!({ "deleted": true }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row is an object with at least one field, so `row` is exercised as a real
    /// value rather than as `Value::Null` (which would round-trip through an
    /// implementation that never looked at it).
    fn sample_row() -> serde_json::Value {
        serde_json::json!({ "kind": "user", "message_key": "k1", "body": "hello" })
    }

    /// `v` is the FIRST key of the serialised envelope.
    ///
    /// Asserted on the RAW STRING's first two characters and not on a parsed map:
    /// the claim is about the wire's byte order, and a `serde_json::Map` is sorted
    /// by key by default, so a map assertion would pass for an envelope whose
    /// `v` came last.
    #[test]
    fn the_schema_version_is_the_first_key_on_the_wire() {
        let envelope = PayloadEnvelope {
            v: PAYLOAD_SCHEMA_VERSION,
            kind: RecordKind::Message,
            session_id: "arch_0d9f5a4e-0000-4000-8000-000000000000".to_string(),
            row: sample_row(),
        };
        let raw = serde_json::to_string(&envelope).expect("an envelope serialises");
        assert_eq!(
            &raw[..2],
            "{\"",
            "`v` must be the FIRST key in the serialised order, and `{{\"` is the first two \
             characters of the envelope: {raw}"
        );
        assert!(
            raw.contains("\"v\":1"),
            "and it carries this build's version value, 1: {raw}"
        );
        // The kind's wire spelling is part of the same claim: `snake_case`, so the
        // six-string set in ADR 0147 §3 is what a reader actually sees.
        assert!(raw.contains("\"kind\":\"message\""), "snake_case: {raw}");
    }

    /// Every one of the six kinds round-trips, and each spells itself the way the
    /// ADR's table does. A rename of any variant reddens HERE and at the ADR, which
    /// is the point: the six strings are a wire contract on both sides of it.
    ///
    /// ⚠ THIS LOOPS THE KINDS, NOT THEIR `session_id`, and the split is deliberate:
    /// what a kind puts in that field is a fact about its ROW, which a kind alone
    /// cannot answer — so the per-kind rule is pinned in `sync/seal.rs`'s
    /// `every_sealed_envelope_carries_its_own_session_id_and_never_the_user` over real
    /// rows, and this test stays about the wire spelling. A tombstone carries a real
    /// session id for all six spellings (`session_id` is a parameter here), which is
    /// the same rule seen from the other writer.
    #[test]
    fn all_six_kinds_round_trip_through_their_snake_case_spelling() {
        let expected = [
            (RecordKind::Session, "\"session\""),
            (RecordKind::Message, "\"message\""),
            (RecordKind::NativeMessage, "\"native_message\""),
            (RecordKind::Task, "\"task\""),
            (RecordKind::TaskArtifact, "\"task_artifact\""),
            (RecordKind::Stage, "\"stage\""),
        ];
        for (kind, spelling) in expected {
            let raw = serde_json::to_string(&kind).expect("a kind serialises");
            assert_eq!(raw, spelling, "the ADR §3 spelling for {kind:?}");
            let back: RecordKind = serde_json::from_str(&raw).expect("a kind deserialises");
            assert_eq!(back, kind, "{spelling} must read back as {kind:?}");
        }
    }

    /// The whole envelope round-trips, `row` included and unchanged.
    #[test]
    fn an_envelope_round_trips_with_its_row_intact() {
        let envelope = PayloadEnvelope {
            v: PAYLOAD_SCHEMA_VERSION,
            kind: RecordKind::TaskArtifact,
            session_id: "arch_11111111-2222-4333-8444-555555555555".to_string(),
            row: sample_row(),
        };
        let raw = serde_json::to_string(&envelope).expect("an envelope serialises");
        let back: PayloadEnvelope = serde_json::from_str(&raw).expect("an envelope deserialises");
        assert_eq!(back.v, PAYLOAD_SCHEMA_VERSION);
        assert_eq!(back.kind, RecordKind::TaskArtifact);
        assert_eq!(back.session_id, envelope.session_id);
        assert_eq!(back.row, sample_row(), "the row is the payload's substance");
    }

    /// A tombstone says it is deleted, inside `row`, and nothing else.
    #[test]
    fn a_tombstone_is_a_deleted_flag_inside_the_row() {
        let tomb = tombstone(RecordKind::Session, "arch_deadbeef");
        assert_eq!(
            tomb.v, PAYLOAD_SCHEMA_VERSION,
            "a tombstone is versioned like any record"
        );
        assert_eq!(tomb.kind, RecordKind::Session);
        assert_eq!(tomb.session_id, "arch_deadbeef");
        assert_eq!(
            tomb.row,
            serde_json::json!({ "deleted": true }),
            "the flag travels INSIDE the encrypted payload — the spelling is lever's research \
             doc's, not authority (ADR 0147 §4)"
        );
        assert_eq!(
            serde_json::to_string(&tomb.row).expect("a row serialises"),
            r#"{"deleted":true}"#,
            "and the flag is a boolean, not the string \"true\""
        );
    }

    /// A tombstone round-trips through serde, which is the claim that matters: the
    /// receiving device has to be able to READ what a deleting device wrote.
    #[test]
    fn a_tombstone_round_trips_through_serde() {
        let raw = serde_json::to_string(&tombstone(RecordKind::Message, "arch_cafe"))
            .expect("a tombstone serialises");
        let back: PayloadEnvelope = serde_json::from_str(&raw).expect("a tombstone deserialises");
        assert_eq!(back.kind, RecordKind::Message);
        assert_eq!(back.session_id, "arch_cafe");
        assert_eq!(back.row, serde_json::json!({ "deleted": true }));
        assert!(
            raw.starts_with("{\"v\":1,"),
            "a tombstone leads with its version byte too, so a reader refusing an unknown `v` \
             refuses it before it reads the row: {raw}"
        );
    }
}
