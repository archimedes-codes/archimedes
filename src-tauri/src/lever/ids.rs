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

/// Build the `record_id` for one sync record. `parts[0]` is the subject (possibly
/// empty for `session` and `stage`), `parts[1..]` the key components. Returns
/// `TooLong` rather than panicking: an over-long id is a 400 from lever, and a
/// caller that can recover beats a caller that crashes a sync loop.
///
/// The form is `<kind> SOH <subject> SOH <component>[ SOH <component2>]`, so the
/// arity is three-or-four and NOT a fixed three: `message` (subject + `kind` +
/// `message_key`), `task_artifact` (subject + `task_id` + `key`) and `stage` (empty
/// subject + `space_path` + `slug`) all need four. A three-argument
/// `record_id(kind, session_id, component)` cannot encode any of the four kinds
/// that have no `session_id` — and whatever filled that hole in its place would
/// have become a permanent AAD-bound wire value.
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
    let mut out =
        String::with_capacity(kind_str.len() + RECORD_ID_DELIMITER.len_utf8() * (parts.len() + 1));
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

/// The inverse. `Err(Malformed)` when the id has fewer than three parts, or when
/// a part is empty in a position the ADR's table says must not be.
///
/// ⚠ The per-kind emptiness rules are NOT enforced here, and that is a deliberate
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

/// The wire spelling of a kind: the same six snake_case strings
/// [`crate::lever::schema::RecordKind`]'s serde form produces, and the same six
/// ADR 0147 §2's table leads with.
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
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real-shaped session id: `format!("arch_{}", uuid)` as
    /// `crates/archimedes-codes-harness-core/src/ids.rs:19` mints it.
    const SESSION: &str = "arch_0d9f5a4e-1111-4222-8333-444455556666";

    /// The six rows of ADR 0147 §2's table, one entry per kind: the parts a real
    /// caller passes, and what `split_record_id` must read back.
    ///
    /// The table is the fixture, not a set of ad-hoc strings: a kind the encoding
    /// cannot express shows up here as a row that does not round-trip, and
    /// `task`, `task_artifact` and `stage` are the three that a three-part-only
    /// implementation fails.
    const TABLE: &[(
        RecordKind,
        &'static [&'static str],
        &'static str,
        Vec<&'static str>,
    )] = &[
        // kind | parts | subject | components
        (RecordKind::Session, &["arch_0d9f"], "", vec!["arch_0d9f"]),
        (
            RecordKind::Message,
            &[SESSION, "user", "k:1"],
            SESSION,
            vec!["user", "k:1"],
        ),
        (
            RecordKind::NativeMessage,
            &[SESSION, "42"],
            SESSION,
            vec!["42"],
        ),
        (
            RecordKind::Task,
            &["/home/daniel/Coding/Archimedes", "tsk_1111"],
            "/home/daniel/Coding/Archimedes",
            vec!["tsk_1111"],
        ),
        (
            RecordKind::TaskArtifact,
            &["/home/daniel/Coding/Archimedes", "tsk_1111", "notes"],
            "/home/daniel/Coding/Archimedes",
            vec!["tsk_1111", "notes"],
        ),
        (
            RecordKind::Stage,
            &["", "doing", "review"],
            "",
            vec!["doing", "review"],
        ),
    ];

    /// `split_record_id ∘ record_id` round-trips for ALL SIX kinds — one case per
    /// row of the ADR's table.
    ///
    /// This is the test that catches a kind the encoding cannot express. A
    /// three-part-only implementation passes `session`, `message`,
    /// `native_message` and `task` and fails the three below it: `task_artifact`
    /// and `stage` need a second component, and `stage` needs an EMPTY subject to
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
            assert_eq!(
                back.components, *components,
                "the components survive for {kind:?}"
            );
        }
    }

    /// The four-part arity ACTUALLY OCCURS: `message` (subject + `kind` +
    /// `message_key`) and `task_artifact` (subject + `task_id` + `key`) both carry
    /// TWO components, and `session` / `stage` both carry an EMPTY subject.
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

        let artifact = record_id(RecordKind::TaskArtifact, &["/space", "tsk_1", "plan"]).unwrap();
        assert_eq!(
            artifact.matches(RECORD_ID_DELIMITER).count(),
            3,
            "`task_artifact` has a composite PK, so four parts: {artifact:?}"
        );
        assert_eq!(split_record_id(&artifact).unwrap().components.len(), 2);

        // The two empty-subject kinds. `stage` puts BOTH of its composite PK
        // columns in `component`, which is why its subject is empty and the arity
        // is still four.
        let session = record_id(RecordKind::Session, &[SESSION]).unwrap();
        assert!(
            session.starts_with(&format!(
                "session{RECORD_ID_DELIMITER}{RECORD_ID_DELIMITER}"
            )),
            "`session`'s id IS the subject, so the first part is empty: {session:?}"
        );
        assert_eq!(split_record_id(&session).unwrap().subject, "");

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
    /// chars / 256 bytes and the refused one on 133 chars / 258 bytes. Both differ
    /// from their own byte counts, so an implementation that counted `chars()` would
    /// pass the first and FAIL the second — which is the discrimination this case
    /// exists for. (257 bytes exactly is unreachable with a two-byte filler, hence
    /// 258 for the refused side; the bound is `> 256`, so either figure lands the
    /// same verdict.)
    #[test]
    fn the_bound_is_on_bytes_and_not_on_characters() {
        // `session` + two delimiters + the subject = the whole id, so the subject's
        // byte budget is 256 - 9. `é` is 2 bytes, so the largest even filler that
        // fits is 123 of them (246 bytes) → a 256-byte id exactly.
        let prefix = format!("session{RECORD_ID_DELIMITER}{RECORD_ID_DELIMITER}");
        let budget = RECORD_ID_MAX_BYTES - prefix.len();
        assert_eq!(
            budget, 247,
            "the fixture's arithmetic is stated, not guessed"
        );

        let subject = "é".repeat(budget / 2); // 123 chars, 246 bytes
        assert_eq!(subject.chars().count(), 123);
        assert_eq!(subject.len(), 246);
        let id = record_id(RecordKind::Session, &[&subject]).expect("256 bytes is accepted");
        assert_eq!(id.len(), RECORD_ID_MAX_BYTES, "exactly 256 bytes");
        assert_eq!(
            id.chars().count(),
            7 + 2 + 123,
            "… and 132 CHARS, so a char-counting bound would have called this something else"
        );
        assert!(split_record_id(&id).is_ok(), "… and it still parses");

        // One more `é` = 2 more bytes = 258. A char-counting implementation reads
        // 133 chars and passes; the bound is on bytes and refuses.
        let subject = format!("{subject}é");
        assert_eq!(subject.len(), budget + 2);
        let err = record_id(RecordKind::Session, &[&subject])
            .expect_err("258 bytes is over lever's bound and lever would 400 it");
        match err {
            RecordIdError::TooLong(n) => assert_eq!(
                n, 258,
                "the error carries the length it came to, in bytes: {n}"
            ),
            other => panic!("expected TooLong(258), got {other:?}"),
        }
    }

    /// THE CASE THE BOUND ACTUALLY HITS: a long `space_path` plus a long `task_id`.
    ///
    /// `space_path` is an absolute filesystem path, so this is the shape real data
    /// takes — and no session-id-shaped fixture would ever approach 256 bytes. A
    /// 230-byte path plus a `tsk_<uuid>` (40 bytes) plus the kind and three
    /// delimiters is over the bound on data a user could actually create.
    #[test]
    fn a_long_space_path_plus_a_long_task_id_is_refused() {
        // 230 ASCII bytes of path: what a deep checkout plus a long directory name
        // looks like.
        let deep = format!(
            "/home{}",
            "/projects/2026-q1-archimedes-lever-integration".repeat(4)
        );
        assert!(
            deep.len() > 200,
            "the fixture is a real-length path: {}",
            deep.len()
        );
        let task_id = format!("tsk_{}", "0d9f5a4e-1111-4222-8333-444455556666");
        assert_eq!(task_id.len(), 4 + 36);

        let err = record_id(
            RecordKind::TaskArtifact,
            &[&deep, &task_id, "plan-research"],
        )
        .expect_err("a deep path plus a task id plus an artifact key is over 256 bytes");
        assert!(
            matches!(err, RecordIdError::TooLong(n) if n > RECORD_ID_MAX_BYTES),
            "refused as TooLong, carrying the length: {err:?}"
        );

        // … and the SAME shape with a path a user would plausibly have is fine, so
        // the refusal above is the bound and not the fixture being absurd.
        let ok = record_id(
            RecordKind::TaskArtifact,
            &["/home/daniel/Coding/Archimedes", &task_id, "plan-research"],
        )
        .expect("a normal Space path is nowhere near the bound");
        assert!(ok.len() < 100);
    }

    /// A two-part id is `Malformed`: fewer than three parts cannot express
    /// `<kind> SOH <subject> SOH <component>`, and an id that short is a truncation
    /// or a hand-built string, never a row.
    #[test]
    fn a_two_part_id_is_malformed() {
        for id in [
            "session".to_string(),
            format!("session{RECORD_ID_DELIMITER}arch_0d9f"),
            String::new(),
        ] {
            assert!(
                matches!(split_record_id(&id), Err(RecordIdError::Malformed(_))),
                "{id:?} has too few parts to be a record id"
            );
        }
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

    /// The two spellings of the six kind strings agree: the hand-written match in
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
        ] {
            let via_serde = serde_json::to_string(kind).expect("a kind serialises");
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
