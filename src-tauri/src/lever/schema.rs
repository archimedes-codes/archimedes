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

/// The one discriminator the envelope carries, and the kinds ADR 0147 §2's
/// table tabulates (plus the §2 addendum's `workflow_action` / `workflow_edge`
/// rows and Task 121's portable `space_config` row).
///
/// `rename_all = "snake_case"` is the wire form: `"session"`, `"message"`,
/// `"native_message"`, `"task"`, `"task_artifact"`, `"stage"`,
/// `"workflow_action"`, `"workflow_edge"`, `"space_config"`. It is the same strings the record-id
/// convention leads with, which is why the two conventions cannot drift into
/// disagreeing about what a kind IS — one enum, two uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    Session,
    Message,
    NativeMessage,
    Task,
    TaskArtifact,
    Stage,
    WorkflowAction,
    WorkflowEdge,
    SpaceConfig,
    RemoteTaskSession,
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
/// ⚠ IT BUILDS THE SAME ENVELOPE A CORPUS ROW DOES, and `session_id` is derived from the
/// SAME parts list the record id is built from — which is why this function takes PARTS and
/// not a session id. The two writers share one struct, so a field whose meaning depends on
/// which writer filled it is a field no reader can use; the rule is
/// [`PayloadEnvelope::session_id`]'s, and this function now derives it instead of being
/// handed a value that only three of the six kinds could fill.
///
/// THE RULE, in one sentence: `parts[0]` is the subject, so the session id is the subject
/// for `message` and `native_message`, the SOLE COMPONENT for `session` (whose subject is
/// empty and whose id travels as a component), and the EMPTY STRING for the three Board
/// kinds — `task`, `task_artifact`, `stage` — whose tables hold no session id in any column.
/// An empty component is legal: `ids::record_id` refuses no empty part, only an empty parts
/// list, so a NULL-keyed `message`'s `["", row_id]` tiebreak slot does not disturb this.
///
/// ⚠ NEVER THE USER ID. That value is already bound into the AAD every blob is
/// authenticated under, so a second copy in here would be one value under two names — and
/// the pre-amendment build wrote exactly that. The corpus writer derives the same field the
/// same way ([`crate::lever::sync::seal::CorpusRow::session_id`]), and
/// `every_sealed_envelope_carries_its_own_session_id_and_never_the_user` pins all six kinds.
///
/// ⚠ THE SPELLING IS NOT AUTHORITY. `{"deleted": true}` comes from
/// `lever:docs/research/total-sync-design.md` (~line 186), a research document
/// lever's own ADR 0007 corrects three other claims against; ADR 0007 Decision 7
/// says only "Deletion is a tombstone INSIDE the encrypted payload" and does NOT
/// fix the JSON. It is safe to change precisely because lever is payload-agnostic
/// (ADR 0147 §4): any spelling works between our own readers and writers, and `v`
/// is what would discriminate a changed one.
///
/// ⚠ THE SIGNATURE USED TO BE `(kind, session_id)`, which reached only the three kinds
/// whose subject IS a session id and left ADR 0147 §4 saying "a Board delete pushes
/// nothing". A delete that pushes NOTHING is not a resolution — lever learns a row is gone
/// only by RECEIVING a record that says so — so ADR 0150 widens it to the row's own parts
/// and records the measured per-kind table. The caller is
/// [`crate::lever::sync::engine::SyncEngine::push_tombstone_for_parts`], and
/// `sync/tests/tombstone.rs` is the pin on the equality that method exists to hold.
pub fn tombstone(kind: RecordKind, parts: &[&str]) -> PayloadEnvelope {
    PayloadEnvelope {
        v: PAYLOAD_SCHEMA_VERSION,
        kind,
        session_id: tombstone_session_id(kind, parts).to_string(),
        row: serde_json::json!({ "deleted": true }),
    }
}

/// The `session_id` half of a tombstone envelope, derived from the SAME parts list the
/// record id is built from.
///
/// THREE ARMS AND NO INVENTION: the subject when it IS a session id, the sole component
/// for `session` (whose subject is empty and whose id travels as a component), and `""` for
/// every Board and Workflows kind — `task`, `task_artifact`, `stage`,
/// `workflow_action`, `workflow_edge` — whose tables hold no session id in any column.
/// A parts list that is EMPTY has no session id to derive, and the empty string is the answer that says so without inventing one — the same call
/// [`crate::lever::ids::record_id`] makes when it refuses that list.
fn tombstone_session_id<'a>(kind: RecordKind, parts: &'a [&'a str]) -> &'a str {
    match kind {
        RecordKind::Session => parts.get(1).copied().unwrap_or(""),
        RecordKind::Message | RecordKind::NativeMessage => parts.first().copied().unwrap_or(""),
        RecordKind::Task
        | RecordKind::TaskArtifact
        | RecordKind::Stage
        | RecordKind::WorkflowAction
        | RecordKind::WorkflowEdge
        | RecordKind::SpaceConfig
        | RecordKind::RemoteTaskSession => "",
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

    /// Every one of the kinds round-trips, and each spells itself the way the
    /// ADR's table does. A rename of any variant reddens HERE and at the ADR, which
    /// is the point: the strings are a wire contract on both sides of it.
    ///
    /// ⚠ THIS LOOPS THE KINDS, NOT THEIR `session_id`, and the split is deliberate:
    /// what a kind puts in that field is a fact about its ROW, which a kind alone
    /// cannot answer — so the per-kind rule is pinned in `sync/seal.rs`'s
    /// `every_sealed_envelope_carries_its_own_session_id_and_never_the_user` over real
    /// rows, and this test stays about the wire spelling. A tombstone carries a real
    /// session id for all kinds (`session_id` is a parameter here), which is
    /// the same rule seen from the other writer.
    #[test]
    fn all_kinds_round_trip_through_their_snake_case_spelling() {
        let expected = [
            (RecordKind::Session, "\"session\""),
            (RecordKind::Message, "\"message\""),
            (RecordKind::NativeMessage, "\"native_message\""),
            (RecordKind::Task, "\"task\""),
            (RecordKind::TaskArtifact, "\"task_artifact\""),
            (RecordKind::Stage, "\"stage\""),
            (RecordKind::WorkflowAction, "\"workflow_action\""),
            (RecordKind::WorkflowEdge, "\"workflow_edge\""),
            (RecordKind::SpaceConfig, "\"space_config\""),
            (RecordKind::RemoteTaskSession, "\"remote_task_session\""),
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
        // ⚠ THE PARTS ARE THE SESSION ROW'S OWN: an EMPTY subject and the id as the sole
        // component, per ADR 0147 §2 — the same list `record_id` joins for the record id,
        // which is why `session_id` below is derived from it and not passed in.
        let tomb = tombstone(RecordKind::Session, &["", "arch_deadbeef"]);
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
        let raw = serde_json::to_string(&tombstone(
            RecordKind::Message,
            &["arch_cafe", "user", "k1"],
        ))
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

    /// ⚠ THE WIDENED SIGNATURE, per kind: the envelope's `session_id` is derived from the
    /// parts list, and the Board and Workflows kinds carry the EMPTY STRING.
    ///
    /// THE HOLE THIS CLOSES. The old signature was `(kind, session_id)`, so a Board delete
    /// had no argument that could carry its scoping key and ADR 0147 §4 said it pushed
    /// NOTHING — which is not a resolution, because lever learns a row is gone only by
    /// RECEIVING a record that says so. ADR 0150 widens the signature to the row's own
    /// parts; the parts list is the same one the record id is built from, so this function
    /// and `record_id` cannot disagree about what the row is.
    ///
    /// THE THREE ARMS ARE THE THREE ROLES a parts list plays: the SUBJECT is the session id
    /// for `message` / `native_message`; `session`'s subject is EMPTY and its id travels as
    /// the sole component; and the three Board kinds have no session id in any column, so
    /// the field is `""` — the honest "no such thing for this row", and the same answer
    /// [`crate::lever::sync::seal::CorpusRow::session_id`] gives a corpus row of the same
    /// kind. The last case is the NULL-keyed `message`, whose third part is EMPTY and whose
    /// fourth is the row's own id: an empty component must not become the field.
    #[test]
    fn a_tombstone_envelope_derives_its_session_id_from_the_parts_for_every_kind() {
        let cases: &[(RecordKind, &[&str], &str)] = &[
            // kind | parts (= [subject] ++ components) | expected session_id
            (RecordKind::Session, &["", "arch_deadbeef"], "arch_deadbeef"),
            (
                RecordKind::Message,
                &["arch_cafe", "agent-text", "k1"],
                "arch_cafe",
            ),
            // ⚠ THE NULL-KEY SPELLING: the third component is EMPTY and the row's own id is
            // the fourth. The subject is still the session id.
            (
                RecordKind::Message,
                &["arch_cafe", "user", "", "4242"],
                "arch_cafe",
            ),
            (RecordKind::NativeMessage, &["arch_cafe", "7"], "arch_cafe"),
            (
                RecordKind::Task,
                &["/home/tester/Coding/x", "tsk_1111"],
                "", /* a Board row has NO session id in any column */
            ),
            (
                RecordKind::TaskArtifact,
                &["", "tsk_1111", "plan"],
                "", /* … and neither does an artifact, whose subject is empty too */
            ),
            (
                RecordKind::Stage,
                &["", "/home/tester/Coding/x", "doing"],
                "", /* … nor a stage, whose composite PK is both components */
            ),
            // THE WORKFLOWS v2 KINDS: globally unique UUID primary keys with an
            // EMPTY subject (ADR 0147 §2 addendum), so no session id either.
            (
                RecordKind::WorkflowAction,
                &["", "act_11111111-2222-4333-8444-555555555555"],
                "",
            ),
            (
                RecordKind::WorkflowEdge,
                &["", "edg_11111111-2222-4333-8444-555555555555"],
                "",
            ),
            (
                RecordKind::SpaceConfig,
                &["", "git:example.com/team/shared"],
                "",
            ),
            (
                RecordKind::RemoteTaskSession,
                &["", "tsk_1111", "device-b", "arch_remote"],
                "",
            ),
        ];
        for (kind, parts, expected) in cases {
            let tomb = tombstone(*kind, parts);
            assert_eq!(
                tomb.session_id, *expected,
                "{kind:?} over {parts:?}: the envelope's session_id is the ROW'S own and the \
                 EMPTY STRING where its table has none — never the user id, never an invention \
                 (ADR 0147 §3)"
            );
            assert_eq!(
                tomb.row,
                serde_json::json!({ "deleted": true }),
                "{kind:?}: every kind's delete still says so inside the payload"
            );
        }

        // And the empty parts list — which `ids::record_id` REFUSES on the wire — still
        // builds an envelope rather than panicking, with the honest empty answer. A caller
        // cannot reach the wire with it, and a panic on this path would be the shape this
        // repo refuses.
        let empty = tombstone(RecordKind::Session, &[]);
        assert_eq!(
            empty.session_id, "",
            "no parts, no session id to derive — and no panic"
        );
    }
}
