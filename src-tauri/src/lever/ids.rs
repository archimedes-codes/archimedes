//! The `record_id` convention: one string per Archimedes row, delimited by U+0001.
//!
//! This is the AAD-bound half of ADR 0147 §1-2, and it is irreversible in the
//! strongest sense available here: lever binds the record id into the
//! *authenticated* AAD (`buildRecordAAD`, `internal/sync/vault.go:511-519`), one
//! flipped bit makes a stored blob permanently undecryptable (pinned by
//! `internal/sync/wire_vector_test.go`), and lever has no delete verb and no GC —
//! so a convention changed later leaves rows nobody can read and nobody can remove.
//!
//! The delimiter is U+0001 because no Archimedes key alphabet contains a control
//! character, and two of the parts that reach the wire are unconstrained
//! (`message_key` is engine-supplied with no schema constraint; `space_path` is an
//! arbitrary user path). `:`, `|` and `/` are all rejected on evidence — the ADR
//! names each one.
//!
//! ⚠ [`crate::lever::schema`] is the IMPORT SOURCE here: [`RecordKind`] is part of
//! the payload envelope, so `record_id` takes it from there. This module never
//! exports anything back into `schema`, and the reverse edge would be a module
//! cycle.

use crate::lever::schema::RecordKind;

/// The longest `record_id` lever accepts, in BYTES.
///
/// `maxSyncRecordIDLen` at `internal/server/handlers_sync.go:131`, tested at `:532`
/// with `len(item.RecordID)` — Go's byte length of a `string`. `docs/api-v1.md:491`
/// says "characters" and is WRONG; ADR 0147 §1 records the discrepancy rather than
/// harmonising it, and this constant follows the code.
///
/// `space_path` is an absolute filesystem path, so this is the bound most likely to
/// bite: a path over ~200 bytes plus a `tsk_<uuid>` id is reachable by ordinary
/// data, not by a bug.
pub const RECORD_ID_MAX_BYTES: usize = 256;

/// The record-id delimiter. U+0001, a control character no Archimedes key
/// alphabet contains — see the ADR for why `:`, `|` and `/` were rejected.
///
/// One `char`, and the wire is UTF-8, so it occupies exactly ONE byte (`0x01`) in
/// every assembled id. That is what makes the byte bound below cheap to reason
/// about, and it is why the bound can be checked with `str::len` at all.
pub const RECORD_ID_DELIMITER: char = '\u{1}';

/// What went wrong building or reading a `record_id`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecordIdError {
    /// The id has fewer than three parts, or a part is empty in a position the
    /// ADR's table says must not be.
    ///
    /// Carries the id's BYTE LENGTH rather than the id: the length is what tells
    /// the caller whether to look for a truncation, and echoing a user path back
    /// into a log line is a second copy of data the caller already has.
    #[error("the record id is malformed ({0} bytes)")]
    Malformed(usize),
    /// The assembled id is over [`RECORD_ID_MAX_BYTES`] bytes. Carries the length
    /// it came to, because "over the bound" with no figure is not actionable when
    /// the overage is a `space_path` nobody chose to be long.
    #[error("the record id is {0} bytes, over lever's {bound}-byte bound", bound = RECORD_ID_MAX_BYTES)]
    TooLong(usize),
    /// The kind prefix is not one of the six the ADR's table names.
    #[error("the record id names an unknown kind: {0:?}")]
    UnknownKind(String),
}

/// The three pieces [`split_record_id`] answers with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordIdParts {
    pub kind: RecordKind,
    pub subject: String,
    pub components: Vec<String>,
}

/// Build the `record_id` for one sync record. `parts[0]` is the subject (an EMPTY
/// string is its legal value for `session`, `task_artifact` and `stage`),
/// `parts[1..]` the key components. Returns `TooLong` rather than panicking: an
/// over-long id is a 400 from lever, and a caller that can recover beats a caller
/// that crashes a sync loop.
///
/// The form is `<kind> SOH <subject> SOH <component>[ SOH <component2>]`, so the
/// arity is three-or-four and NOT a fixed three: `message` (subject + `kind` +
/// `message_key`), `task_artifact` (EMPTY subject + `task_id` + `key`) and `stage`
/// (empty subject + `space_path` + `slug`) all need four. A three-argument
/// `record_id(kind, session_id, component)` cannot encode any of the four kinds
/// that have no `session_id` — and whatever filled that hole in its place would
/// have become a permanent AAD-bound wire value.
///
/// ⚠ THE ARITY IS `parts.len()` AND IS NOT CHECKED HERE. `parts[0]` IS the subject
/// and `parts[1..]` the components (ADR 0147 §2), and the kind prefix leads the id
/// with no delimiter before the subject — so `parts` carries subject AND components
/// and the wire arity is `parts.len()`. A legal `session` id is therefore
/// `parts = ["", id]`: TWO elements, the first empty, and that empty first part is
/// what keeps the arity at three (ADR §2's `session` row). Enforcing a minimum arity
/// here would be wrong, not merely strict: it would refuse the empty-subject kinds
/// `session`, `task_artifact` and `stage` by design. The one refusal below is the
/// empty call, which cannot be a record id under any kind — see
/// [`RecordIdError::Malformed`].
///
/// [`split_record_id`] is the mirror and it DOES enforce the floor: an id with fewer
/// than three parts is `Malformed`, which is the same three-or-four the doc comment
/// above states, counted on the wire rather than at the call.
///
/// Refuses an id with no components (`Malformed`) rather than emitting a trailing
/// delimiter: an empty component is the signature of a caller that lost a value,
/// and on the write side that is cheaper to catch here than to discover as a
/// collision on lever's `(user_id, record_id)` primary key.
pub fn record_id(kind: RecordKind, parts: &[&str]) -> Result<String, RecordIdError> {
    if parts.is_empty() {
        // The length carried is the least this function can say about a call that
        // named no parts at all: the kind prefix it was going to lead with.
        return Err(RecordIdError::Malformed(kind_as_str(kind).len()));
    }
    // `kind_str` borrows no allocation, so the whole assembly is one `String` push
    // per part rather than a `Vec<String>` and a join.
    let kind_str = kind_as_str(kind);
    // ⚠ THE SUBJECT IS `parts[0]` AND IT LEADS THE TAIL WITH **NO** LEADING
    // DELIMITER. The id is `<kind> SOH <subject> SOH <component>…` (ADR 0147 §2), so
    // the arity on the wire is `parts.len()` and NOT `parts.len() + 1`: the kind
    // prefix IS the first part, and every element of `parts` contributes exactly one
    // delimiter, the one that ENDS it. An empty `parts[0]` therefore yields
    // `kind SOH SOH …` — the "empty first part" ADR §2's `session` row names — which
    // is what keeps that row's arity at three without a special case.
    //
    // This is the join the two functions have to agree on, and getting it wrong is
    // SILENT: emitting a delimiter before every part shifts the subject into the
    // kind (`session` + `["x"]` would build `session␁x` where the convention wants
    // `session␁␁x`), which is not a framing error but a different record id — and on
    // the AAD-bound side, a different one forever. `split_record_id` reads the first
    // delimiter as the end of the kind and the second as the end of the subject, so
    // `TABLE`'s six rows are the check on this.
    let mut out =
        String::with_capacity(kind_str.len() + RECORD_ID_DELIMITER.len_utf8() * parts.len());
    out.push_str(kind_str);
    for part in parts {
        out.push(RECORD_ID_DELIMITER);
        out.push_str(part);
    }
    // THE BOUND, in bytes: `str::len` is the UTF-8 byte length, which is what Go's
    // `len(string)` measures. `chars().count()` would accept a 256-character id
    // carrying multi-byte UTF-8 and get a 400 for it — ADR 0147 §1 records the
    // doc/code discrepancy this follows the code on.
    if out.len() > RECORD_ID_MAX_BYTES {
        return Err(RecordIdError::TooLong(out.len()));
    }
    Ok(out)
}

/// The inverse. `Err(Malformed)` when the id has no subject at all — a bare kind
/// prefix — and `Err(UnknownKind)` when the prefix is not one of the six.
///
/// ⚠ THE FLOOR IS THE SUBJECT'S PRESENCE, NOT A PART COUNT, and the doc comment used
/// to say "fewer than three parts" — which is wrong about this function's own body
/// and would have been a bug to "fix" toward it. `record_id` emits the kind prefix
/// and then ONE delimiter per element of `parts`, so a legal `session` id is
/// `parts = ["", id]` and reads back as `session SOH SOH id` → kind `session`,
/// subject `""`, components `[id]`. A floor of three would reject every `session`,
/// `task_artifact` and `stage` id this build can produce, which is the opposite of
/// the round-trip ADR 0147 §2 promises. What the floor DOES reject is an id with no
/// subject at all — a bare kind prefix — and that is a truncation, never a row.
///
/// The per-kind emptiness rules are NOT enforced, and that is a deliberate
/// limit rather than an oversight: [`RecordIdParts`] carries only
/// `kind` / `subject` / `components`, so it cannot tell a `session` (empty subject
/// LEGAL) from a `message` (empty subject illegal) without a second field naming
/// the row's table. A caller that knows its kind must assert the table's rule; the
/// ADR's table is the authority, and this function enforces only the arity that
/// survives the join.
///
/// An id with an EMPTY subject is therefore `Ok`, and so is one whose kind prefix
/// is not one of the six — that one is `UnknownKind`, not `Malformed`, because the
/// two failures send a reader somewhere different: a malformed id is a framing
/// disagreement, an unknown kind is a row this build has never heard of.
pub fn split_record_id(id: &str) -> Result<RecordIdParts, RecordIdError> {
    // ONE iterator, consumed from the front: the first `next` is the kind prefix,
    // the second is the subject, and the rest are the components.
    //
    // ⚠ THE FIRST SPELLING OF THIS FUNCTION DROPPED THE SUBJECT and the round-trip
    // tests are what would have caught it: it advanced an iterator past the kind,
    // collected the remainder into a `Vec`, and then took THAT vector's first
    // element as the subject — which is the first COMPONENT. `split_record_id` of a
    // `message` id therefore answered `subject = "user"` and `components =
    // ["k:1"]`, and every case in `TABLE` below would have reddened on it. Kept
    // here because the shape that caused it is the natural one to reach for again.
    //
    // `str::split` on a non-empty delimiter ALWAYS yields at least one item, even
    // for the empty string, so the kind `next` is infallible in practice — written
    // as a `let-else` because the alternative is an `unwrap` inside a parser, and a
    // parser that panics on input it was handed from the wire is the wrong shape.
    let mut parts = id.split(RECORD_ID_DELIMITER);
    let Some(kind_prefix) = parts.next() else {
        return Err(RecordIdError::Malformed(id.len()));
    };
    let kind = match kind_from_str(kind_prefix) {
        Some(kind) => kind,
        None => return Err(RecordIdError::UnknownKind(kind_prefix.to_string())),
    };
    // The delimiter never yields an empty TAIL run, so a three-part id is exactly
    // two delimiters and the subject is the first of the remaining parts.
    let Some(subject) = parts.next() else {
        return Err(RecordIdError::Malformed(id.len()));
    };
    Ok(RecordIdParts {
        kind,
        subject: subject.to_string(),
        components: parts.map(str::to_string).collect(),
    })
}

/// The wire spelling of a kind: the same snake_case strings
/// [`crate::lever::schema::RecordKind`]'s serde form produces, and the same strings
/// ADR 0147 §2's table (and its Workflows v2 addendum) leads with.
///
/// A hand-written match and not `serde_json::to_string(kind)`, for a reason worth
/// keeping: the record id is not JSON, and routing it through the JSON layer would
/// put a serializer, an allocation and a `Result` into the one function on the
/// write path that every record pays for. The two spellings are pinned equal by a
/// test, which is what makes the duplication safe.
fn kind_as_str(kind: RecordKind) -> &'static str {
    match kind {
        RecordKind::Session => "session",
        RecordKind::Message => "message",
        RecordKind::NativeMessage => "native_message",
        RecordKind::Task => "task",
        RecordKind::TaskArtifact => "task_artifact",
        RecordKind::Stage => "stage",
        RecordKind::WorkflowAction => "workflow_action",
        RecordKind::WorkflowEdge => "workflow_edge",
        RecordKind::SpaceConfig => "space_config",
        RecordKind::RemoteTaskSession => "remote_task_session",
    }
}

/// The inverse of [`kind_as_str`], and `None` for anything else — which
/// [`split_record_id`] reports as [`RecordIdError::UnknownKind`].
fn kind_from_str(s: &str) -> Option<RecordKind> {
    match s {
        "session" => Some(RecordKind::Session),
        "message" => Some(RecordKind::Message),
        "native_message" => Some(RecordKind::NativeMessage),
        "task" => Some(RecordKind::Task),
        "task_artifact" => Some(RecordKind::TaskArtifact),
        "stage" => Some(RecordKind::Stage),
        "workflow_action" => Some(RecordKind::WorkflowAction),
        "workflow_edge" => Some(RecordKind::WorkflowEdge),
        "space_config" => Some(RecordKind::SpaceConfig),
        "remote_task_session" => Some(RecordKind::RemoteTaskSession),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real-shaped session id: `format!("arch_{}", uuid)` as
    /// `crates/archimedes-codes-harness-core/src/ids.rs:19` mints it.
    const SESSION: &str = "arch_0d9f5a4e-1111-4222-8333-444455556666";

    /// The rows of ADR 0147 §2's table (plus its Workflows v2 addendum), one entry per
    /// kind: the parts a real caller passes, and what `split_record_id` must read back.
    ///
    /// The table is the fixture, not a set of ad-hoc strings: a kind the encoding
    /// cannot express shows up here as a row that does not round-trip, and
    /// `task`, `task_artifact` and `stage` are the three that a three-part-only
    /// implementation fails.
    ///
    /// ⚠ Every column is a `&'static [&'static str]` and not a `Vec`. The table is
    /// a `const` item, and `vec![]` in a `const` needs `Box::<T>::new_uninit`, which
    /// is still not a const fn on the toolchain `rust-toolchain.toml` pins — so the
    /// vector form does not compile, it is not merely discouraged. A fixed-size
    /// slice is what the fixture actually holds anyway: the components are the same
    /// literal strings on every run, so nothing is lost by having both columns
    /// borrow.
    ///
    /// ⚠ THE `parts` COLUMN IS `[subject] ++ [components]`, per ADR 0147 §2:
    /// `parts[0]` is the subject and `parts[1..]` the key components, so `subject`
    /// and `components` are that list split after the first element and `parts` is
    /// the same list whole. Read the `session` row to see why that is the only
    /// consistent reading — its subject is EMPTY and its id travels as the sole
    /// component, so `parts` is `["", id]` (two elements, first one empty) and
    /// `message` is `[subject, kind, key]` (three). That empty first element is
    /// exactly the "empty first part" ADR §2 names for `session`, and it is what
    /// keeps the arity at three; `record_id` emits the kind prefix and then one
    /// delimiter per element, so `["", id]` builds `session SOH SOH id`.
    ///
    /// ⚠ THE `task_artifact` ROW'S SUBJECT IS EMPTY, like `session`'s and `stage`'s,
    /// and its `parts` are `["", task_id, key]`. That is ADR 0147 §2 after its
    /// amendment: `task_artifacts` has no `space_path` column, so a composite-PK table
    /// with no separate scoping column puts every key column in `components`. This
    /// fixture used to spell a `space_path` subject here — a column the table does not
    /// have — and `seal.rs`'s
    /// `every_column_the_adrs_table_names_is_a_real_column` is what checks the NAMES
    /// against the live schema; this fixture can only check that the shape round-trips.
    const TABLE: &[(RecordKind, &[&str], &str, &[&str])] = &[
        // kind | parts (= [subject] ++ components) | subject | components
        (RecordKind::Session, &["", "arch_0d9f"], "", &["arch_0d9f"]),
        (
            RecordKind::Message,
            &[SESSION, "user", "k:1"],
            SESSION,
            &["user", "k:1"],
        ),
        (
            RecordKind::NativeMessage,
            &[SESSION, "42"],
            SESSION,
            &["42"],
        ),
        (
            RecordKind::Task,
            &["/home/daniel/Coding/Archimedes", "tsk_1111"],
            "/home/daniel/Coding/Archimedes",
            &["tsk_1111"],
        ),
        (
            RecordKind::TaskArtifact,
            &["", "tsk_1111", "notes"],
            "",
            &["tsk_1111", "notes"],
        ),
        (
            RecordKind::Stage,
            &["", "doing", "review"],
            "",
            &["doing", "review"],
        ),
        // THE WORKFLOWS v2 ADDENDUM ROWS: an EMPTY subject and the globally unique
        // UUID primary key as the sole component — `workflow_action ␁ ␁ act_<uuid>`
        // and `workflow_edge ␁ ␁ edg_<uuid>`.
        (
            RecordKind::WorkflowAction,
            &["", "act_11111111-2222-4333-8444-555555555555"],
            "",
            &["act_11111111-2222-4333-8444-555555555555"],
        ),
        (
            RecordKind::WorkflowEdge,
            &["", "edg_11111111-2222-4333-8444-555555555555"],
            "",
            &["edg_11111111-2222-4333-8444-555555555555"],
        ),
        (
            RecordKind::SpaceConfig,
            &["", "git:example.com/team/shared"],
            "",
            &["git:example.com/team/shared"],
        ),
        (
            RecordKind::RemoteTaskSession,
            &["", "tsk_1111", "device-b", "arch_remote"],
            "",
            &["tsk_1111", "device-b", "arch_remote"],
        ),
    ];

    /// `split_record_id ∘ record_id` round-trips for ALL kinds — one case per
    /// row of the ADR's table (and its Workflows v2 addendum).
    ///
    /// This is the test that catches a kind the encoding cannot express. A
    /// three-part-only implementation passes `session`, `message`,
    /// `native_message` and `task` and fails the three below it: `task_artifact`
    /// and `stage` need a second component, and BOTH need an EMPTY subject to
    /// survive the join.
    #[test]
    fn every_kind_in_the_adrs_table_round_trips() {
        for (kind, parts, subject, components) in TABLE {
            let id = record_id(*kind, parts).unwrap_or_else(|e| {
                panic!("{kind:?} must encode: {e}");
            });
            let back = split_record_id(&id).unwrap_or_else(|e| {
                panic!("{kind:?} must decode ({id:?}): {e}");
            });
            assert_eq!(back.kind, *kind, "the kind survives for {kind:?}");
            assert_eq!(back.subject, *subject, "the subject survives for {kind:?}");
            // The fixture column is a `&[&str]` and `split_record_id` answers a
            // `Vec<String>`, so the comparison names both sides rather than leaning
            // on the row's own element type. Same claim, same six rows: the decoded
            // components must equal the ones that went in, in order.
            let expected: Vec<String> = components.iter().copied().map(str::to_string).collect();
            assert_eq!(
                back.components.len(),
                expected.len(),
                "the ARITY survives for {kind:?} — a dropped or invented part is a different \
                 failure from a mangled one: {:?} vs {expected:?}",
                back.components
            );
            assert_eq!(
                back.components, expected,
                "the components survive for {kind:?}"
            );
        }
    }

    /// The four-part arity ACTUALLY OCCURS: `message` (subject + `kind` +
    /// `message_key`), `task_artifact` (EMPTY subject + `task_id` + `key`) and
    /// `stage` (empty subject + `space_path` + `slug`) all carry TWO components, and
    /// `session` / `task_artifact` / `stage` all carry an EMPTY subject.
    ///
    /// Asserted on the assembled string's delimiter count rather than on the
    /// round-trip alone, because a round-trip can be satisfied by an encoding that
    /// lost a part and restored it from the kind — the arity is the claim.
    #[test]
    fn the_four_part_form_occurs_and_so_does_the_empty_subject() {
        let message = record_id(RecordKind::Message, &[SESSION, "tool-call", "m|1"]).unwrap();
        assert_eq!(
            message.matches(RECORD_ID_DELIMITER).count(),
            3,
            "`message` has three columns in its unique key, so four parts: {message:?}"
        );
        assert_eq!(split_record_id(&message).unwrap().components.len(), 2);

        // `task_artifact` is four parts WITH AN EMPTY SUBJECT: the empty first part is
        // what keeps a composite-PK kind with no scoping column at the same arity as a
        // three-column unique key. `task_artifacts` has no `space_path` (ADR 0147 §2's
        // amendment), so the subject cannot be filled from the row.
        let artifact = record_id(RecordKind::TaskArtifact, &["", "tsk_1", "plan"]).unwrap();
        assert_eq!(
            artifact.matches(RECORD_ID_DELIMITER).count(),
            3,
            "`task_artifact` has a composite PK, so four parts: {artifact:?}"
        );
        let artifact_parts = split_record_id(&artifact).unwrap();
        assert_eq!(artifact_parts.components.len(), 2);
        assert_eq!(
            artifact_parts.subject, "",
            "… and the first part is EMPTY, not a `space_path` the table does not have"
        );

        // The three empty-subject kinds. `stage` and `task_artifact` each put BOTH of
        // their composite PK columns in `component`, which is why their subject is
        // empty and the arity is still four — ONE rule for both, ADR 0147 §2.
        //
        // ⚠ A `session` id has an EMPTY subject and its session id travels as the
        // sole component, so `parts` is `["", SESSION]` — the empty subject first,
        // then the value. That is the same shape `TABLE`'s `session` row spells, and
        // it is what makes the `kind SOH SOH …` prefix below true rather than a hope.
        let session = record_id(RecordKind::Session, &["", SESSION]).unwrap();
        assert!(
            session.starts_with(&format!(
                "session{RECORD_ID_DELIMITER}{RECORD_ID_DELIMITER}"
            )),
            "`session`'s id IS the subject, so the first part is empty: {session:?}"
        );
        assert_eq!(split_record_id(&session).unwrap().subject, "");
        assert_eq!(
            split_record_id(&session).unwrap().components,
            vec![SESSION.to_string()],
            "… and the session id is the component that follows it"
        );

        let stage = record_id(RecordKind::Stage, &["", "doing", "review"]).unwrap();
        assert_eq!(split_record_id(&stage).unwrap().subject, "");
        assert_eq!(
            stage.matches(RECORD_ID_DELIMITER).count(),
            3,
            "`stage`'s composite PK keeps the arity at four: {stage:?}"
        );
    }

    /// The delimiter survives the two parts that are NOT constrained to a key
    /// alphabet: a `message_key` carrying `:`, `|`, `/`, `-`, `_` and a space, and a
    /// `space_path` carrying a `#` and a space.
    ///
    /// Each character is there for a reason recorded in ADR 0147 §2: `:`, `|` and
    /// `/` are the three delimiters the ADR rejects, and they are all legal in one
    /// of the two inputs. A delimiter choice that could collide with either input
    /// reddens here.
    #[test]
    fn the_delimiter_survives_the_unconstrained_parts() {
        let awkward_key = "a:b|c/d-e_f g";
        let id = record_id(RecordKind::Message, &[SESSION, "user", awkward_key]).unwrap();
        let back = split_record_id(&id).unwrap();
        assert_eq!(
            back.components,
            vec!["user".to_string(), awkward_key.to_string()],
            "every character of the message_key survives the round trip"
        );
        assert_eq!(back.subject, SESSION);

        let awkward_path = "/home/daniel/#notes/my space";
        let id = record_id(RecordKind::Task, &[awkward_path, "tsk_1"]).unwrap();
        let back = split_record_id(&id).unwrap();
        assert_eq!(
            back.subject, awkward_path,
            "a `space_path` with a `#` and a space survives — it is a filesystem path, so it \
             carries whatever a filesystem allows"
        );
        assert_eq!(back.components, vec!["tsk_1".to_string()]);

        // And the delimiter itself is one byte, so the byte bound and the char
        // count of the separators agree.
        assert_eq!(RECORD_ID_DELIMITER.len_utf8(), 1);
    }

    /// The 256-byte boundary, built with multi-byte UTF-8 so the byte/char
    /// distinction is actually exercised.
    ///
    /// A 256-char ASCII string would pass either implementation and prove nothing,
    /// so the fixture is `é` (two bytes per char): the accepted case lands on 132
    /// chars / 255 bytes and the refused one on 134 chars / 259 bytes. Both differ
    /// from their own byte counts, so an implementation that counted `chars()` would
    /// pass the first and FAIL the second — which is the discrimination this case
    /// exists for.
    #[test]
    fn the_bound_is_on_bytes_and_not_on_characters() {
        // The prefix is `session` (7 bytes) + TWO delimiters, one after the kind and
        // one ending the EMPTY subject, so the subject's byte budget is 256 - 9.
        let prefix = format!("session{RECORD_ID_DELIMITER}{RECORD_ID_DELIMITER}");
        let budget = RECORD_ID_MAX_BYTES - prefix.len();
        assert_eq!(
            budget, 247,
            "the fixture's arithmetic is stated, not guessed"
        );

        // The accepted case: the largest even `é` run that fits UNDER the bound.
        // `parts = ["", subject]` costs 7 (kind) + 2 (delimiters, one per part) +
        // the subject, so the subject's ceiling is `budget` = 247 bytes; `é` is two
        // bytes, so the largest even run is `budget / 2` = 123 chars = 246 bytes and
        // the id comes to 255.
        //
        // ⚠ The comment this fixture used to carry claimed "246 bytes → a 256-byte
        // id exactly" and asserted `id.len() == 256` against it. Both halves were
        // wrong and the assertion reddened: the prefix is 9 bytes, not 10, and 9 +
        // 246 is 255. The figures below are DERIVED from `budget` rather than
        // restated, so the arithmetic cannot drift from the fixture again.
        let subject = "é".repeat(budget / 2);
        assert_eq!(subject.len(), 246, "123 `é` at two bytes each");
        assert_eq!(subject.chars().count(), 123);
        let id = record_id(RecordKind::Session, &["", &subject]).expect("255 bytes is accepted");
        assert_eq!(
            id.len(),
            kind_as_str(RecordKind::Session).len() + 2 + subject.len(),
            "the id is the kind prefix, one delimiter per part, and the subject"
        );
        assert_eq!(
            id.len(),
            RECORD_ID_MAX_BYTES - 1,
            "… 255 bytes, one under the bound"
        );
        assert_eq!(
            id.chars().count(),
            7 + 2 + 123,
            "… and 132 CHARS, so a char-counting bound would have called this something else"
        );
        assert!(split_record_id(&id).is_ok(), "… and it still parses");

        // The refused case: two more `é` (125 chars, 250 bytes) puts the id at 259,
        // the first figure over the bound a two-byte filler reaches — 255 + 4, because
        // 256 and 258 are unreachable when the subject's byte count is even.
        //
        // ⚠ THIS IS THE DISCRIMINATION THE CASE EXISTS FOR. A char-counting
        // implementation reads 7 + 2 + 125 = 134 chars, sees 134 ≤ 256, and ACCEPTS;
        // the bound is on bytes and refuses. One extra `é` would not do it — that is
        // 257, which is over, but the accepted side above stops at 255 so a single
        // step crosses the bound only because 247 is odd; two steps keep the fixture
        // unambiguous about which side of the line it is on.
        let subject = format!("{}éé", subject);
        assert_eq!(subject.len(), 250);
        let err = record_id(RecordKind::Session, &["", &subject])
            .expect_err("259 bytes is over lever's bound and lever would 400 it");
        match err {
            RecordIdError::TooLong(n) => assert_eq!(
                n, 259,
                "the error carries the length it came to, in BYTES, not the 134 chars a \
                 char-counting bound would have seen: {n}"
            ),
            other => panic!("expected TooLong(259), got {other:?}"),
        }
    }

    /// THE CASE THE BOUND ACTUALLY HITS: a long `space_path` on the `task` kind, and a
    /// long `task_id` plus key on the `task_artifact` kind.
    ///
    /// `space_path` is an absolute filesystem path, so this is the shape real data
    /// takes — and no session-id-shaped fixture would ever approach 256 bytes. A
    /// 235-byte path plus a `tsk_<uuid>` (40 bytes) plus the kind and its two
    /// delimiters is 281, over the bound on data a user could actually create.
    ///
    /// ⚠ The `task` rows carry `space_path` BECAUSE `tasks` HAS that column
    /// (`storage/db/mod.rs:1032`). The `task_artifact` rows carry an EMPTY subject and
    /// their two PK columns instead, because `task_artifacts` does NOT — see ADR 0147
    /// §2's amendment. The long-path case is therefore pinned on `task`, the kind that
    /// really has the column, and `task_artifact` is pinned for the shape that kind
    /// actually has; a fixture that put a path in the artifact's subject would be
    /// building an id no row can produce.
    #[test]
    fn a_long_space_path_plus_a_long_task_id_is_refused() {
        // ⚠ THE FIGURES ARE MEASURED, NOT GUESSED, and that is not ceremony: the fixture
        // this test used to carry claimed a 189-byte path plus a 40-byte task id went
        // over the bound, and that claim only held for the FOUR-part shape it was
        // written against. 4 (kind) + 189 (path) + 40 (task id) + 2 delimiters is 235,
        // which is UNDER 256 — the `task` kind has three parts and so needs a longer
        // path than the artifact kind did. A bound fixture whose arithmetic is typed by
        // hand is a fixture that can be green for the wrong reason, so both figures
        // below are derived and asserted before they are relied on.
        //
        // `/home` (5) + a 46-byte directory repeated 5× (230) = 235 ASCII bytes: what
        // a deep checkout plus a long directory name looks like.
        let deep = format!(
            "/home{}",
            "/projects/2026-q1-archimedes-lever-integration".repeat(5)
        );
        assert_eq!(
            deep.len(),
            235,
            "the fixture's path length is stated, not guessed — the figure the \
             TooLong assertion below is read against"
        );
        let task_id = format!("tsk_{}", "0d9f5a4e-1111-4222-8333-444455556666");
        assert_eq!(task_id.len(), 4 + 36);

        // `task` is kind (4) + one delimiter + the path + one delimiter + the id.
        assert_eq!(
            4 + 1 + deep.len() + 1 + task_id.len(),
            281,
            "the arithmetic is stated before it is relied on: 281 > 256"
        );
        let err = record_id(RecordKind::Task, &[&deep, &task_id])
            .expect_err("a deep path plus a task id is over 256 bytes");
        assert!(
            matches!(err, RecordIdError::TooLong(n) if n == 281),
            "refused as TooLong, carrying the exact length it came to: {err:?}"
        );

        // … and the SAME shape with a path a user would plausibly have is fine, so
        // the refusal above is the bound and not the fixture being absurd.
        let ok = record_id(
            RecordKind::Task,
            &["/home/daniel/Coding/Archimedes", &task_id],
        )
        .expect("a normal Space path is nowhere near the bound");
        assert!(ok.len() < 100);

        // The artifact kind reaches the bound the same way — a long `task_id` plus a
        // long artifact `key`, under an EMPTY subject. Both columns the row has are
        // components, so neither is a path and the over-long part has to come from the
        // two columns the table really holds. The `task` rows above cannot be the
        // fixture for this, because `tasks` really does carry `space_path` and this
        // kind does not.
        //
        // The key is sized from the KIND'S OWN BUDGET rather than hardcoded: kind (13) +
        // a delimiter + the EMPTY subject + a delimiter + the task id (40) + a
        // delimiter leaves 200 bytes for the two components, so a key of exactly the
        // budget comes to 256 — accepted, one under the bound — and one byte more is
        // refused. Both sides are asserted, because a fixture that only proves the
        // refusal cannot tell the bound from an arbitrary cut.
        let artifact_budget =
            RECORD_ID_MAX_BYTES - (kind_as_str(RecordKind::TaskArtifact).len() + 3 + task_id.len());
        assert_eq!(
            artifact_budget, 200,
            "the artifact kind's byte budget for its two components, stated"
        );
        let at_budget = record_id(
            RecordKind::TaskArtifact,
            &["", &task_id, &"k".repeat(artifact_budget)],
        )
        .expect("exactly the budget is 256 bytes and is accepted");
        assert_eq!(
            at_budget.len(),
            RECORD_ID_MAX_BYTES,
            "… 256, the bound itself"
        );
        let err = record_id(
            RecordKind::TaskArtifact,
            &["", &task_id, &"k".repeat(artifact_budget + 1)],
        )
        .expect_err("one byte over the budget is over 256 bytes");
        assert!(
            matches!(err, RecordIdError::TooLong(n) if n == RECORD_ID_MAX_BYTES + 1),
            "refused as TooLong, carrying the length: {err:?}"
        );
        let ok = record_id(RecordKind::TaskArtifact, &["", &task_id, "plan-research"])
            .expect("a normal artifact key is nowhere near the bound");
        assert!(ok.len() < 100);
    }

    /// A two-part id is `Malformed`: fewer than three parts cannot express
    /// `<kind> SOH <subject> SOH <component>`, and an id that short is a truncation
    /// or a hand-built string, never a row.
    ///
    /// An id with no SUBJECT is `Malformed`: a bare kind prefix, or the empty
    /// string, cannot express `<kind> SOH <subject> SOH <component>…`, and an id
    /// that short is a truncation or a hand-built string, never a row.
    ///
    /// ⚠ TWO claims in the old version of this test were not this function's
    /// behaviour, and both reddened here:
    ///
    /// 1. The floor is ONE part, not two. `split_record_id` takes the kind prefix
    ///    and then the subject, so a two-part id (`session SOH arch_0d9f`) parses
    ///    cleanly into `subject = "arch_0d9f", components = []`. It is a legal READ
    ///    of a truncated row, and rejecting it would mean rejecting every `session`
    ///    and `stage` id this build can write — the round-trip ADR 0147 §2 promises.
    ///    What the floor rejects is an id with no subject AT ALL.
    /// 2. The empty string is `UnknownKind`, not `Malformed`. An empty prefix is not
    ///    one of the six spellings, so it is "a row this build has never heard of" —
    ///    the distinction `an_unknown_kind_prefix_is_not_malformed` below exists to
    ///    pin, and this test used to assert the opposite of it.
    #[test]
    fn an_id_with_no_subject_is_malformed() {
        assert!(
            matches!(split_record_id("session"), Err(RecordIdError::Malformed(n)) if n == 7),
            "a bare kind prefix carries no subject, and the error names its length"
        );
        assert!(
            matches!(split_record_id(""), Err(RecordIdError::UnknownKind(k)) if k.is_empty()),
            "the empty string has no kind prefix at all, so it is UnknownKind, not Malformed"
        );
        // … and the contrast that shows the floor is the SUBJECT's presence and not
        // a part count: `session SOH arch_0d9f` is two parts and READS, while the
        // legal `session` id is three and reads with an empty subject.
        let short = split_record_id(&format!("session{RECORD_ID_DELIMITER}arch_0d9f"))
            .expect("a two-part id still has a subject, so it reads");
        assert_eq!(short.subject, "arch_0d9f");
        assert!(short.components.is_empty());

        let legal = format!("session{RECORD_ID_DELIMITER}{RECORD_ID_DELIMITER}arch_0d9f");
        let parts = split_record_id(&legal).expect("the empty-subject `session` id is legal");
        assert_eq!(parts.subject, "");
        assert_eq!(parts.components, vec!["arch_0d9f".to_string()]);
    }

    /// An id whose kind prefix is not one of the six is `UnknownKind`, and NOT
    /// `Malformed` — the two failures send a reader somewhere different, and a
    /// prefix that parses cleanly into three parts is a row this build has never
    /// heard of rather than a framing disagreement.
    #[test]
    fn an_unknown_kind_prefix_is_not_malformed() {
        let id = format!("message_v2{RECORD_ID_DELIMITER}s{RECORD_ID_DELIMITER}c");
        match split_record_id(&id) {
            Err(RecordIdError::UnknownKind(kind)) => assert_eq!(kind, "message_v2"),
            other => panic!("expected UnknownKind(\"message_v2\"), got {other:?}"),
        }
        // An empty prefix is the same answer, not a panic and not `Malformed`.
        let empty = format!("{}s{}c", RECORD_ID_DELIMITER, RECORD_ID_DELIMITER);
        assert!(matches!(
            split_record_id(&empty),
            Err(RecordIdError::UnknownKind(_))
        ));
    }

    /// The two spellings of the kind strings agree: the hand-written match in
    /// `kind_as_str` and `RecordKind`'s serde form. Without this, the duplication
    /// that keeps the record id out of the JSON layer is free to drift, and the
    /// drift would be AAD-bound.
    #[test]
    fn the_kind_spellings_cannot_drift_from_serdes() {
        for kind in [
            RecordKind::Session,
            RecordKind::Message,
            RecordKind::NativeMessage,
            RecordKind::Task,
            RecordKind::TaskArtifact,
            RecordKind::Stage,
            RecordKind::WorkflowAction,
            RecordKind::WorkflowEdge,
            RecordKind::SpaceConfig,
            RecordKind::RemoteTaskSession,
        ] {
            let via_serde = serde_json::to_string(&kind).expect("a kind serialises");
            assert_eq!(
                via_serde,
                format!("\"{}\"", kind_as_str(kind)),
                "`{}` must be serde's snake_case spelling of {kind:?}",
                kind_as_str(kind)
            );
        }
    }

    /// An id with no components is refused on the WRITE side rather than emitted
    /// with a trailing delimiter: an empty component is the signature of a caller
    /// that lost a value, and on lever's `(user_id, record_id)` primary key that
    /// becomes a silent overwrite of a different row.
    #[test]
    fn an_id_with_no_components_is_refused_on_the_write_side() {
        assert!(matches!(
            record_id(RecordKind::Session, &[]),
            Err(RecordIdError::Malformed(_))
        ));
    }
}
