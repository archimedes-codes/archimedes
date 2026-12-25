//! The SEAL's tests: the four-part record id, the completeness of a `sessions`
//! row, the round trip, the nonce, the KDF count, the vault write's required keys,
//! the vault WRAP (ADR 0149 — a random key sealed under a password-derived key, and
//! the three ways it refuses), the schema-version refusal, the `session_id` pin for
//! all six kinds, and the two that check ADR 0147 §2's per-kind table against the
//! LIVE schema.
//!
//! ⚠ THIS FILE IS A SPLIT OF `seal.rs`'S TEST MODULE AND NOT A NEW SUBJECT, and the
//! reason is the size ratchet: `seal.rs` crossed the 800-code-line production gate the
//! moment the `session_id` pin landed (ADR 0147 §3's amendment), and that gate measures
//! a WHOLE file with the inline `#[cfg(test)] mod tests` counted in, on purpose — see
//! `scripts/check-file-size.sh`'s header. Splitting by subject is the move that file
//! asks for, and `agent/session/chat_session.rs` is the in-repo precedent for a
//! `#[path]`-attached test file (`#[path = "tests/chat_settings.rs"]`). The module is
//! named `seal_tests` for the same reason that file names its own `chat_settings_tests`.
//!
//! ⚠ AND THIS FILE IS THE MODULE BODY — `seal.rs` writes `#[path = "tests/seal.rs"]
//! mod seal_tests;`, so there is no `mod … {` wrapper inside it, and the module's
//! `super` is the CRATE ROOT rather than `seal`. Nothing is globbed in: every name the
//! tests reach comes by full path below, and the `as _` imports are the traits `seal.rs`
//! had in scope by its own `use`s. A name that goes missing is a compile error rather
//! than a silent gap, which is the safe direction for this to fail in.
use crate::lever::client::types::VaultRead;
use crate::lever::crypto::{self, VaultError, VAULT_KEY_SIZE};
use crate::lever::ids;
use crate::lever::schema::{RecordKind, PAYLOAD_SCHEMA_VERSION};
use crate::lever::sync::seal::{
    fresh_nonce, iterations_of, open_payload, vault_put_request, vault_unwrap, vault_unwrap_inputs,
    vault_wrap_request, CorpusRow, SealError, VaultInputs, SUPPORTED_KDF_VERSION,
};
use crate::storage::Db;
use base64::Engine as _;
use rand::Rng as _;
use std::collections::HashSet;

const USER: &str = "user-0123456789abcdef";

/// A REAL Archimedes session id, in the shape `mint_session_id` produces
/// (`arch_` + a UUID v4). It is a session id and NOT a user id: the distinction is
/// the whole of ADR 0147 §3's amendment, so the two fixtures are spelled to differ
/// in kind and not merely in characters — `USER` carries no `arch_` prefix and
/// `SESSION_ID` no `user-` one.
const SESSION_ID: &str = "arch_0d9f5a4e-0000-4000-8000-000000000000";

/// A key that is not the all-zero key, so a seal that ignored it would still fail
/// every open.
fn test_key() -> [u8; VAULT_KEY_SIZE] {
    let mut key = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

/// A message row as 6a's reader hands it over: the rowid as the key and every
/// column of `messages` in DDL order.
fn message_row() -> CorpusRow {
    CorpusRow::of(
        RecordKind::Message,
        vec!["user".into(), "k:1".into()],
        message_cells("arch_0d9f", "k:1"),
    )
}

/// A `messages` row's cells — every column, in DDL order — for `message_key`
/// `key` in session `session`.
///
/// ONE constructor for the fixture every `message`-shaped test needs, so the
/// six-kind pin below builds its row the way the read path hands one over rather
/// than the way one test happened to spell it. The session id is a PARAMETER
/// because the pin's whole claim is that the field follows the ROW: a fixture with
/// the id baked in cannot show the two moving together.
fn message_cells(session: &str, key: &str) -> Vec<(String, serde_json::Value)> {
    vec![
        ("id".to_string(), serde_json::json!(42)),
        ("session_id".to_string(), serde_json::json!(session)),
        ("kind".to_string(), serde_json::json!("user")),
        ("message_key".to_string(), serde_json::json!(key)),
        (
            "payload_json".to_string(),
            serde_json::json!("{\"body\":\"hi\"}"),
        ),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
    ]
}

// ── the seal ──────────────────────────────────────────────────────────────

/// THE FOUR-PART FORM, which is the proof the variadic signature is wired
/// correctly: `message` carries `session_id` as its subject AND `kind` and
/// `message_key` as two components, so the id is four parts and not three.
///
/// A three-argument `record_id(kind, session_id, component)` cannot express this
#[test]
fn a_message_rows_record_id_is_the_four_part_form() {
    let row = message_row();
    let built = row.record_id().expect("a message row yields an id");
    let expected =
        ids::record_id(RecordKind::Message, &["arch_0d9f", "user", "k:1"]).expect("legal");
    assert_eq!(
        built, expected,
        "the subject comes off the row's cells, not off the caller"
    );
    assert_eq!(
        built.matches(ids::RECORD_ID_DELIMITER).count(),
        3,
        "four parts, three delimiters: {built:?}"
    );

    // … and the same variadic call carries the THREE other shapes, because a
    // four-part-only fix would break them: `native_message` (one component),
    // `task` (a `space_path` subject) and `stage` (an EMPTY subject plus two
    // components — the shape `task_artifact` now shares, see below).
    let native = CorpusRow::of(
        RecordKind::NativeMessage,
        vec!["7".into()],
        vec![("session_id".to_string(), serde_json::json!("arch_0d9f"))],
    );
    assert_eq!(
        native.record_id().expect("a native row yields an id"),
        ids::record_id(RecordKind::NativeMessage, &["arch_0d9f", "7"]).expect("legal")
    );
    let stage = CorpusRow::of(
        RecordKind::Stage,
        vec!["/space".into(), "doing".into()],
        vec![],
    );
    assert_eq!(
        stage.record_id().expect("a stage row yields an id"),
        ids::record_id(RecordKind::Stage, &["", "/space", "doing"]).expect("legal")
    );
    let task = CorpusRow::of(
        RecordKind::Task,
        vec!["tsk_1".into()],
        vec![("space_path".to_string(), serde_json::json!("/space"))],
    );
    assert_eq!(
        task.record_id().expect("a task row yields an id"),
        ids::record_id(RecordKind::Task, &["/space", "tsk_1"]).expect("legal")
    );

    // ⚠ `task_artifact`'s SUBJECT IS EMPTY and its composite PK `(task_id, key)`
    // travels whole in `components`, which is the ONE rule ADR 0147 §2 states for
    // a composite-PK table with no separate scoping column — the same reading
    // `stage` above takes. This is the row that was wrong: the table has NO
    // `space_path` column (`storage/db/mod.rs:1080`), so the id is NOT
    // `task_artifact ␁ space_path ␁ task_id ␁ key` and NOT the duplicated-column
    // `task_artifact ␁ task_id ␁ task_id ␁ key` either. Both would be AAD-bound
    // wire values, and the correction is free only because nothing has been pushed
    // yet. The exact string is asserted below, not just re-derived from
    // `record_id` — a fixture that calls the function it tests pins the call and
    // not the convention.
    let artifact = CorpusRow::of(
        RecordKind::TaskArtifact,
        vec!["tsk_1".into(), "plan".into()],
        vec![
            ("task_id".to_string(), serde_json::json!("tsk_1")),
            ("key".to_string(), serde_json::json!("plan")),
        ],
    );
    let artifact_id = artifact.record_id().expect("an artifact row yields an id");
    assert_eq!(
        artifact_id,
        format!(
            "task_artifact{D}{D}tsk_1{D}plan",
            D = ids::RECORD_ID_DELIMITER
        ),
        "the artifact id is `<kind> ␁ (empty subject) ␁ task_id ␁ key`"
    );
    assert_eq!(
        artifact_id.matches(ids::RECORD_ID_DELIMITER).count(),
        3,
        "four parts: {artifact_id:?}"
    );
    let decoded = ids::split_record_id(&artifact_id).expect("and it reads back");
    assert_eq!(
        decoded.subject, "",
        "the subject is EMPTY — `task_artifacts` has no scoping column to fill it with"
    );
    assert_eq!(
        decoded.components,
        vec!["tsk_1".to_string(), "plan".to_string()],
        "both PK columns are components, and NEITHER is repeated as the subject"
    );
}

/// A row whose subject column is ABSENT is refused, not sealed under an invented
/// empty subject — an empty subject is legal for `session`, `task_artifact` and
/// `stage` and a lost value for the other three kinds.
#[test]
fn a_row_with_no_subject_column_is_refused() {
    let orphan = CorpusRow::of(
        RecordKind::Message,
        vec!["user".into(), "k1".into()],
        vec![],
    );
    assert!(
        matches!(
            orphan.record_id(),
            Err(SealError::UnknownSchemaVersion(255))
        ),
        "a `message` row with no `session_id` is not a message row"
    );
    // … and the empty-subject kinds are NOT refused by the same rule, because
    // their subject is empty by design and needs no column — `task_artifact`
    // included, which is the kind that used to be looked up here under a column
    // `task_artifacts` does not have.
    let stage = CorpusRow::of(
        RecordKind::Stage,
        vec!["/space".into(), "doing".into()],
        vec![],
    );
    assert!(
        stage.record_id().is_ok(),
        "… while a `stage` row needs no column"
    );
    let artifact = CorpusRow::of(
        RecordKind::TaskArtifact,
        vec!["tsk_1".into(), "plan".into()],
        vec![],
    );
    assert!(
        artifact.record_id().is_ok(),
        "… and neither does a `task_artifact` row: its subject is EMPTY, so a row \
         with no cells still yields the right id"
    );
}

/// A sealed record round-trips through [`crypto::open`] under the SAME AAD — the
/// claim that matters: what went out is what a reader holding the key and the
#[test]
fn a_sealed_record_round_trips_under_its_own_aad() {
    let key = test_key();
    let row = message_row();
    let record_id = row.record_id().expect("the id builds");
    let blob = row.seal(USER, &key).expect("the seal works");

    // The nonce is the blob's own head: `crypto::seal` returns
    // `ciphertext ‖ tag` and the caller carries the nonce, so a reader
    // reassembles it exactly this way.
    let (head, rest) = blob.split_at(crypto::NONCE_SIZE);
    let _nonce: &[u8; crypto::NONCE_SIZE] = head.try_into().expect("twelve bytes");
    assert_eq!(
        blob.len(),
        crypto::MIN_BLOB_LENGTH + rest.len() - crypto::TAG_SIZE,
        "nonce(12) ‖ ciphertext ‖ tag(16), and the figure is DERIVED rather than \
         restated"
    );

    let opened = open_payload(USER, &record_id, &key, &blob).expect("it opens");
    assert_eq!(opened.kind, RecordKind::Message);
    assert_eq!(opened.version, PAYLOAD_SCHEMA_VERSION);
    assert_eq!(
        opened.row,
        serde_json::json!({
            "id": 42,
            "session_id": "arch_0d9f",
            "kind": "user",
            "message_key": "k:1",
            "payload_json": "{\"body\":\"hi\"}",
            "created_at": 1700000000000i64,
        }),
        "EVERY column is inside the envelope, in DDL order"
    );

    // … and a one-byte-changed record id does not open it, because the id is IN the
    // AAD — the same property lever's `wire_vector_test.go` pins.
    let wrong = format!("{record_id}x");
    assert!(matches!(
        open_payload(USER, &wrong, &key, &blob),
        Err(SealError::Crypto(VaultError::Unopenable))
    ));
    // … and neither does a different user, for the same reason.
    assert!(matches!(
        open_payload("somebody-else", &record_id, &key, &blob),
        Err(SealError::Crypto(VaultError::Unopenable))
    ));
}

/// ⚠ THE ONE-HUNDRED-RECORD NONCE PIN. A reused nonce under one key is a
/// catastrophic GCM failure — it leaks the authentication key — and NOTHING else
/// in this build would notice: every seal succeeds either way, and the corpus is
#[test]
fn one_hundred_records_never_share_a_nonce() {
    let key = test_key();
    let mut nonces: HashSet<[u8; crypto::NONCE_SIZE]> = HashSet::new();
    for index in 0..100 {
        let mut cells = vec![
            ("id".to_string(), serde_json::json!(index)),
            ("session_id".to_string(), serde_json::json!("arch_0d9f")),
            ("kind".to_string(), serde_json::json!("user")),
            (
                "message_key".to_string(),
                serde_json::json!(format!("k{index}")),
            ),
            ("payload_json".to_string(), serde_json::json!("{}")),
            ("created_at".to_string(), serde_json::json!(0i64)),
        ];
        let row = CorpusRow::of(
            RecordKind::Message,
            vec!["user".into(), format!("k{index}")],
            std::mem::take(&mut cells),
        );
        let blob = row.seal(USER, &key).expect("the seal works");
        let head: &[u8; crypto::NONCE_SIZE] =
            blob[..crypto::NONCE_SIZE].try_into().expect("twelve bytes");
        assert!(
            nonces.insert(*head),
            "record {index} reused a nonce — two GCM messages under one key and one IV \
             leak the authentication key"
        );
    }
    assert_eq!(nonces.len(), 100, "100 records, 100 distinct nonces");
}

/// A REAL database holding one row of each of the six corpus tables, as six
/// [`CorpusRow`]s in the order ADR 0147 §2's table lists them, each paired with the
/// `session_id` its envelope's field MUST carry.
///
/// Built from the READ PATH and not from hand-written cell lists, which is the
/// point of the fixture: the pin's claim is about what a row of each table carries,
/// so the row has to come out of that table. A fixture spelled by hand would be
/// testing the fixture.
///
/// The session-carrying kinds answer a session id; the Board kinds answer `""` —
/// `tasks`, `task_artifacts` and `stages` hold no session id in ANY column, so
/// there is nothing for those rows to carry (ADR 0147 §3's amendment).
fn rows_of_each_kind_in_one_db() -> (tempfile::TempDir, Vec<(RecordKind, CorpusRow, String)>) {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let space = "/board-space/lever-envelope-fixture";
    db.upsert_space(space, true).expect("upsert_space");

    db.record_session(&crate::types::SessionInfo {
        session_id: SESSION_ID.to_string(),
        cwd: "/home/tester/Coding/Archimedes".into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("a session writes");
    db.record_message(SESSION_ID, "agent-text", Some("k:1"), "{}")
        .expect("a message writes");
    db.insert_native_message(SESSION_ID, 7, "assistant", "{}")
        .expect("a native message writes");
    let task = db
        .create_task(space, "One card", None, None)
        .expect("a task writes");
    db.write_artifact(&task.id, "plan", "# Plan")
        .expect("an artifact writes");
    db.create_stage(space, "triage", "Triage", None)
        .expect("a stage writes");

    // ONE reader per table, at the same bound, each page turned into a `CorpusRow`
    // by `row_of` — a table that came back empty or twice-full reddens THERE instead
    // of quietly shortening the fixture below.
    //
    // `key` is the row's FIRST key part, in the shape that table's reader answers
    // with (`String` for `sessions` / `tasks` / `task_artifacts`, `i64` for
    // `messages`, a PAIR for the two composite-key tables). It becomes a component
    // of the record id and NOTHING ELSE in this fixture: the assertion reads the
    // envelope's `session_id`, which is built off the CELLS and never off the key.
    fn row_of<K: Into<String> + std::fmt::Debug>(
        kind: RecordKind,
        table: &str,
        key: K,
        rows: Vec<(impl std::fmt::Debug, Vec<(String, serde_json::Value)>)>,
    ) -> CorpusRow {
        assert_eq!(
            rows.len(),
            1,
            "the `{table}` page held {} rows, not one",
            rows.len()
        );
        let (_, cells) = rows.into_iter().next().expect("one row was just asserted");
        CorpusRow::of(kind, vec![key.into()], cells)
    }

    let sessions = db
        .sessions_page_for_sync(None, 1)
        .expect("sessions_page_for_sync");
    let messages = db
        .messages_page_for_sync(0, 1)
        .expect("messages_page_for_sync");
    let natives = db
        .native_messages_page_for_sync("", 0, 1)
        .expect("native_messages_page_for_sync");
    let tasks = db.tasks_page_for_sync("", 1).expect("tasks_page_for_sync");
    let artifacts = db
        .task_artifacts_page_for_sync("", "", 1)
        .expect("task_artifacts_page_for_sync");
    let stages = db
        .stages_page_for_sync("", "", 1)
        .expect("stages_page_for_sync");
    // The components are the kind's own key parts per ADR 0147 §2 — the same
    // `walk.rs` supplies on the production path — and they are NOT what this fixture
    // is about: the assertion below reads the envelope's `session_id`, which comes
    // off the CELLS either way.
    let rows = vec![
        (
            RecordKind::Session,
            row_of(RecordKind::Session, "sessions", SESSION_ID, sessions),
            SESSION_ID.to_string(),
        ),
        (
            RecordKind::Message,
            row_of(RecordKind::Message, "messages", "k:1", messages),
            SESSION_ID.to_string(),
        ),
        (
            RecordKind::NativeMessage,
            row_of(RecordKind::NativeMessage, "native_messages", "7", natives),
            SESSION_ID.to_string(),
        ),
        (
            RecordKind::Task,
            row_of(RecordKind::Task, "tasks", task.id.clone(), tasks),
            String::new(),
        ),
        (
            RecordKind::TaskArtifact,
            row_of(
                RecordKind::TaskArtifact,
                "task_artifacts",
                task.id.clone(),
                artifacts,
            ),
            String::new(),
        ),
        (
            RecordKind::Stage,
            row_of(RecordKind::Stage, "stages", "triage", stages),
            String::new(),
        ),
    ];
    (dir, rows)
}

/// ⚠ THE `session_id` PIN: every kind carries ITS OWN row's session id, the three
/// Board kinds carry the EMPTY STRING, and NONE of them carries the user id.
///
/// THE DEFECT IT WAS WRITTEN FOR. `CorpusRow::envelope` built the field with
/// `user_id.to_string()` — the AAD's user half — so a field NAMED `session_id`
/// carried a lever USER id, while `schema::tombstone` filled the SAME field of the
/// SAME struct with a real Archimedes session id. One field, two meanings, one
/// sealed corpus, and no reader able to tell them apart: the payload is NOT
/// AAD-bound, and `v` does not discriminate it, so nothing downstream could have
/// caught it (ADR 0147 §3's amendment). Nothing read the field back and no test
/// asserted its value, which is why the correction is free right now.
///
/// TWO CLAIMS, and the second is not decoration. The first is per kind: `session`,
/// `message` and `native_message` carry the row's real id and `task`,
/// `task_artifact` and `stage` carry `""` — the honest "no such thing for this
/// row", not an invention and NOT a fallback to the user id. The second is that the
/// user id is in NEITHER, asserted per row rather than once at the end, because a
/// loop that only compared against the expected value would still pass if the
/// expected value WERE the user id — and only a named negative catches a fix that
/// moved the user id somewhere else in the envelope instead of out of it.
///
/// THE ROWS COME FROM THE READ PATH (`rows_of_each_kind_in_one_db`), so this is a
/// claim about six real tables and not about six cell lists a fixture spelled by
/// hand. The value is read off the STRUCT and then off the OPENED BLOB's raw JSON,
/// because a field set in one place and dropped on serialisation is a different
/// defect from a field never set, and both have to redden here.
///
/// MUTATION-CHECKED, both directions: filling the field with the user id reddens
/// all six (the three Board rows on the positive claim, the three session kinds on
/// the negative one), and emptying every kind reddens the other three.
#[test]
fn every_sealed_envelope_carries_its_own_session_id_and_never_the_user() {
    // The premise, before any row is sealed: the two fixtures differ, or "is not
    // the user id" is satisfiable by an empty string for every kind.
    assert_ne!(
        SESSION_ID, USER,
        "the two fixtures must differ in kind, or the negative claim proves nothing"
    );
    let (_dir, rows) = rows_of_each_kind_in_one_db();
    assert_eq!(
        rows.len(),
        6,
        "all six kinds are covered — a dropped row is a green this test cannot see"
    );

    for (kind, row, expected) in &rows {
        let envelope = row
            .envelope()
            .expect("every one of the six builds an envelope");
        assert_eq!(
            envelope.session_id, *expected,
            "{kind:?}: the envelope's `session_id` must be the ROW'S own — {expected :?} — \
             and the user id is never a value for it (ADR 0147 §3)"
        );
        assert_ne!(
            envelope.session_id, USER,
            "{kind:?}: the field must NOT hold the user id. It is already the AAD's first \
             half, so a second copy in the payload is one value under two names — and a \
             field named `session_id` holding `user-…` is exactly the guess a reader is not \
             allowed to make"
        );

        // … and the field the test read is the field the WIRE carries: the blob is
        // opened under its own AAD and the raw envelope is parsed, so a fix that
        // set the struct's field and dropped it on serialisation reddens here too.
        let key = test_key();
        let record_id = row.record_id().expect("the id builds");
        let blob = row.seal(USER, &key).expect("the seal works");
        let (head, _) = blob.split_at(crypto::NONCE_SIZE);
        let nonce: &[u8; crypto::NONCE_SIZE] = head.try_into().expect("twelve bytes");
        let aad = crypto::build_record_aad(USER, &record_id);
        let plaintext = crypto::open(&key, nonce, &aad, &blob).expect("it opens");
        let raw: serde_json::Value = serde_json::from_slice(&plaintext).expect("it is JSON");
        assert_eq!(
            raw.get("session_id").and_then(serde_json::Value::as_str),
            Some(expected.as_str()),
            "{kind:?}: the wire carries the same value the struct holds: {raw}"
        );
    }
}

// ── the batcher ───────────────────────────────────────────────────────────

/// THE BYTE BOUND FLUSHES BEFORE THE COUNT BOUND, which is the whole of the
/// batcher, and the fixture is built so the two bounds are distinguishable: three
/// records that together cross the budget flush as TWO pushes of one record each,
#[test]
fn iterations_are_read_from_kdf_params_and_never_hardcoded() {
    assert_ne!(
        crypto::DEFAULT_ITERATIONS,
        4242,
        "the fixture's count differs from the shipped one, or the test proves nothing"
    );
    assert_eq!(
        iterations_of(r#"{"iterations":600000}"#).expect("a v1 row reads"),
        600_000
    );
    assert_eq!(
        iterations_of(r#"{"iterations":4242}"#).expect("a re-measured row reads"),
        4242,
        "the count is the ROW'S, not 600 000"
    );
    assert_eq!(
        iterations_of(r#"{"iterations":1,"salt":"ignored"}"#).expect("extra keys are ignored"),
        1
    );
    for bad in [
        "{}",
        r#"{"iterations":"600000"}"#,
        "not json",
        r#"{"iterations":0}"#,
    ] {
        assert!(
            iterations_of(bad).is_err(),
            "{bad} carries no usable count and must be refused, because \
             `derive_vault_key` would otherwise answer a key from nothing"
        );
    }
}

/// THE VAULT WRITE'S REQUIRED KEYS, from the request side: `kdf_salt` travels
/// beside the wrapped key, and `kdf_version` OMITS ITS KEY rather than sending a
#[test]
fn the_vault_write_carries_its_salt_and_omits_the_version_key() {
    let inputs = VaultInputs {
        iterations: 4242,
        kdf_version: SUPPORTED_KDF_VERSION,
        salt: vec![7u8; 16],
        has_wrapped_key: false,
    };
    let raw = serde_json::to_value(vault_put_request(&inputs, b"wrapped-material"))
        .expect("the body serialises");
    assert_eq!(
        raw.get("kdf_salt").and_then(serde_json::Value::as_str),
        Some(
            base64::engine::general_purpose::STANDARD
                .encode([7u8; 16])
                .as_str()
        ),
        "the salt is REQUIRED beside the wrapped key: a wrap stored without it \
         succeeds at write time and fails later on every device as 'wrong password'"
    );
    assert!(
        raw.get("kdf_version").is_none(),
        "`kdf_version` must be ABSENT, not null — serde's default would send `null`, \
         lever decodes that into a `*int16` ZERO and answers 400"
    );
    assert_eq!(
        raw.get("kdf_params").and_then(serde_json::Value::as_str),
        Some(r#"{"iterations":4242}"#),
        "the count travels as the row's own"
    );
    assert_eq!(
        raw.get("wrapped_key").and_then(serde_json::Value::as_str),
        Some(
            base64::engine::general_purpose::STANDARD
                .encode("wrapped-material")
                .as_str()
        ),
        "and the blob is base64 STANDARD, the alphabet lever decodes with"
    );
}

// ── the vault WRAP: a random key sealed under a password-derived key (ADR 0149) ──

/// The wrap's fixtures: an encryption password, a 32-byte `WK`, and the derivation
/// inputs a stored row would hand `vault_wrap_request`.
///
/// THE COUNT IS 4242 AND NOT [`crypto::DEFAULT_ITERATIONS`] ON PURPOSE, so a test
/// that ignored `inputs.iterations` and derived at the shipped count would fail
/// instead of passing by coincidence. The password clears
/// [`crypto::MIN_PASSWORD_RUNES`] by a wide margin, because the floor is a refusal
/// and not something these tests are about.
fn wrap_fixtures() -> (String, [u8; VAULT_KEY_SIZE], VaultInputs) {
    (
        "correct horse battery staple".to_string(),
        test_key(),
        VaultInputs {
            iterations: 4242,
            kdf_version: SUPPORTED_KDF_VERSION,
            salt: vec![7u8; 16],
            has_wrapped_key: false,
        },
    )
}

/// ONE BIT OFF THE LAST BYTE, the way a wrong password and a wrong user id are
/// spelled in the tests above: a mutation that is one bit and is not a no-op.
fn flip_last_bit(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let last = out.len() - 1;
    out[last] ^= 0x01;
    out
}

/// A WRAP WRITTEN HERE OPENS HERE, and it hands back the SAME 32 bytes.
///
/// THE BODY IS CHECKED BESIDE IT, because `vault_wrap_request` is only half a
/// procedure: a blob that round-trips through a request that omits the salt, or
/// that defaults the count, is a wrap that succeeds at write time and fails later
/// on every device as "wrong password" (lever ADR 0007 §8a). The blob is asserted
/// to be `crypto::seal`'s output VERBATIM — 12 + 32 + 16 bytes, no re-framing — and
/// the two derivations are checked to disagree, which is the claim that makes the
/// shape a wrap of RANDOM bytes rather than a wrap of the derived key.
#[test]
fn the_vault_wrap_round_trips_under_the_same_password_and_user() {
    let (password, vault_key, inputs) = wrap_fixtures();
    let put = vault_wrap_request(USER, &password, &vault_key, &inputs)
        .expect("the wrap's inputs are valid: a 29-rune password, a 16-byte salt, 4 242 rounds");

    let raw = serde_json::to_value(&put).expect("the body serialises");
    assert_eq!(
        raw.get("kdf_params").and_then(serde_json::Value::as_str),
        Some(r#"{"iterations":4242}"#),
        "`kdf_params` ALWAYS carries the row's own count, so a reader knows the count \
         the wrap was sealed at"
    );
    assert_eq!(
        raw.get("kdf_salt").and_then(serde_json::Value::as_str),
        Some(
            base64::engine::general_purpose::STANDARD
                .encode([7u8; 16])
                .as_str()
        ),
        "the salt travels beside the wrap; it is never rotated and never regenerated"
    );
    assert!(
        raw.get("kdf_version").is_none(),
        "`kdf_version` stays OMITTED — a `null` decodes into lever's `*int16` as an \
         explicit ZERO and answers 400"
    );

    // THE BLOB IS `crypto::seal`'S OUTPUT AND NOTHING ELSE. Two checks, because the
    // two claims are different.
    //
    // (a) THE FRAMING, rebuilt from the row's own inputs. The NONCE IS THE REQUEST'S OWN
    // — read out of the blob's head, which is what the wire format says — so the
    // rebuild is exact rather than merely equal in length, and it proves
    // `vault_wrap_request` derived at the ROW'S count (4 242) and not at the shipped
    // one: a wrong count seals a blob this build cannot open again.
    let derived = crypto::derive_vault_key(&password, &inputs.salt, inputs.iterations)
        .expect("a valid derivation input");
    let mut derived_key = [0u8; VAULT_KEY_SIZE];
    derived_key.copy_from_slice(&derived);
    let blob = base64::engine::general_purpose::STANDARD
        .decode(&put.wrapped_key)
        .expect("the request's blob is base64 STANDARD");
    assert_eq!(
        blob.len(),
        crypto::NONCE_SIZE + VAULT_KEY_SIZE + crypto::TAG_SIZE,
        "the framing is nonce(12) ‖ ciphertext(32) ‖ tag(16) — the plaintext IS WK"
    );
    let (head, _) = blob.split_at(crypto::NONCE_SIZE);
    let nonce: &[u8; crypto::NONCE_SIZE] = head.try_into().expect("NONCE_SIZE bytes");
    assert_eq!(
        blob,
        crypto::seal(
            &derived_key,
            nonce,
            &crypto::build_vault_aad(USER),
            &vault_key
        )
        .expect("sealing WK under the row's own inputs must succeed"),
        "the request carries `crypto::seal`'s blob verbatim, framed and encoded once"
    );

    // (b) THE SHAPE IS NOT THE REJECTED ONE, and the proof is a COUNT, not a nonce
    // comparison: GCM's ciphertext is the plaintext's own length, so a blob whose middle
    // is 32 bytes carries a 32-byte plaintext, and the only 32-byte plaintext this build
    // ever puts in the slot is `WK`. (Comparing two seals under different nonces would
    // prove nothing — every GCM blob differs under a different nonce whatever its
    // plaintext, and that vacuity is the reason this assertion is arithmetic.)
    assert_eq!(
        blob.len() - crypto::NONCE_SIZE - crypto::TAG_SIZE,
        VAULT_KEY_SIZE,
        "the ciphertext is `WK`'s own length"
    );
    assert_ne!(
        blob[crypto::NONCE_SIZE..blob.len() - crypto::TAG_SIZE],
        derived,
        "the plaintext slot holds `WK` and NOT the derived key: the rejected shape would \
         put a deterministic function of the password in the row and hand an attacker a \
         second offline oracle"
    );

    // THE SEALING KEY IS THE DERIVED ONE AND THE PLAINTEXT IS `WK`, so the two are
    // different secrets.
    assert_ne!(
        derived_key, vault_key,
        "the derived key and `WK` must differ, or the row holds the derived key and \
         ADR 0149's whole reason is gone"
    );

    // AND THE SHAPE'S LIMIT, STATED AS AN ASSERTION: a blob whose plaintext is the
    // DERIVED key is 32 bytes too and OPENS — `vault_unwrap` answers it with the derived
    // key, not with `WK`. So the check above is the ONLY thing that separates the two
    // shapes, which is why it is there and why it reads the blob rather than the
    // round trip. (The ADR's second reason — a second offline oracle — is not
    // observable from here, and this sentence records that rather than pretending it is.)
    let sealed_derived = crypto::seal(
        &derived_key,
        nonce,
        &crypto::build_vault_aad(USER),
        &derived_key,
    )
    .expect("sealing the derived key is a legal seal");
    let derived_shaped_blob = base64::engine::general_purpose::STANDARD.encode(&sealed_derived);
    assert_eq!(
        vault_unwrap(
            USER,
            &inputs.salt,
            inputs.iterations,
            &password,
            &derived_shaped_blob
        )
        .expect(
            "a wrap of the derived key opens — which is exactly why the shape has to \
                 be specified and not left to the implementer"
        ),
        derived_key,
        "the rejected shape is indistinguishable from a real wrap at the open, so the \
         only guard is the count above"
    );

    // AND THE ROUND TRIP: the same password and the same user id give `WK` back, byte
    // for byte, from the string the request would have sent. The derivation inputs are
    // the row's, which is what `vault_unwrap_inputs` reads off a `VaultRead`.
    assert_eq!(
        vault_unwrap(
            USER,
            &inputs.salt,
            inputs.iterations,
            &password,
            &put.wrapped_key
        )
        .expect("the wrap opens under its own wrap"),
        vault_key,
        "`vault_unwrap` must return the SAME 32 bytes that went in"
    );

    // … and the derivation inputs a reader gets out of a row are the ones the wrap was
    // written with, read through the row's own two fields.
    let read = VaultRead {
        kdf_params: r#"{"iterations":4242}"#.to_string(),
        kdf_version: SUPPORTED_KDF_VERSION,
        kdf_salt: base64::engine::general_purpose::STANDARD.encode([7u8; 16]),
        has_vault_key: true,
    };
    let (salt, iterations) = vault_unwrap_inputs(&read).expect("the row's inputs read");
    assert_eq!(
        (salt.as_slice(), iterations),
        (inputs.salt.as_slice(), inputs.iterations)
    );
    assert_eq!(
        vault_unwrap(USER, &salt, iterations, &password, &put.wrapped_key)
            .expect("and the row's own inputs open it"),
        vault_key,
        "the inputs a row carries and the inputs a wrap was written with are the same two"
    );
}

/// A ONE-BIT-CHANGED PASSWORD IS `ERR`, and the fixture proves the failure is the
/// password.
///
/// The two passwords are asserted to differ by exactly one bit first, so a test that
/// passed for a second reason — a fixture that never matched, a `vault_unwrap` that
/// refused everything — could not look like this one.
#[test]
fn a_one_bit_changed_password_does_not_open_the_wrap() {
    let (password, vault_key, inputs) = wrap_fixtures();
    let put =
        vault_wrap_request(USER, &password, &vault_key, &inputs).expect("the wrap is written");

    let wrong = String::from_utf8(flip_last_bit(password.as_bytes()))
        .expect("one flipped bit in ASCII is still ASCII");
    assert_ne!(wrong, password, "the mutated password must differ");
    assert_eq!(
        wrong.chars().count(),
        password.chars().count(),
        "one BIT is not a character: the mutation is inside the password, not at its edge"
    );
    assert!(
        vault_unwrap(
            USER,
            &inputs.salt,
            inputs.iterations,
            &wrong,
            &put.wrapped_key
        )
        .is_err(),
        "a wrap sealed under one password must not open under another — and it must be \
         an error and not a panic"
    );
    // The unmutated one still opens, so the row above failed on the bit and not on the
    // fixture.
    assert!(vault_unwrap(
        USER,
        &inputs.salt,
        inputs.iterations,
        &password,
        &put.wrapped_key
    )
    .is_ok());
}

/// A ONE-BIT-CHANGED USER ID IS `ERR`: the AAD's user half is doing work.
///
/// This is the claim `SyncEngine`'s field doc makes about `owner_hint` — "the AAD's
/// user half … the `user_id` every record of this install is sealed under" — checked
/// on the wrap rather than on a record. A wrap sealed under one user must not open
/// under another's, which is what stops a device writing under a device NAME from
/// sealing the corpus where nobody can read it.
#[test]
fn a_one_bit_changed_user_id_does_not_open_the_wrap() {
    let (password, vault_key, inputs) = wrap_fixtures();
    let put =
        vault_wrap_request(USER, &password, &vault_key, &inputs).expect("the wrap is written");

    let wrong = String::from_utf8(flip_last_bit(USER.as_bytes()))
        .expect("one flipped bit in ASCII is still ASCII");
    assert_ne!(wrong, USER, "the mutated user id must differ");
    assert_eq!(
        wrong.len(),
        USER.len(),
        "the mutation is one BIT, not a length"
    );
    assert!(
        vault_unwrap(
            &wrong,
            &inputs.salt,
            inputs.iterations,
            &password,
            &put.wrapped_key
        )
        .is_err(),
        "the AAD's user half is authenticated, so a different user id must be an \
         authentication failure — and an error, not a panic"
    );
    assert!(vault_unwrap(
        USER,
        &inputs.salt,
        inputs.iterations,
        &password,
        &put.wrapped_key
    )
    .is_ok());
}

/// A CORRUPT BLOB IS `ERR`, AND SO IS A BLOB UNDER THE LENGTH FLOOR — and neither is
/// a panic.
///
/// THE FLOOR CASE IS THE ONE THAT COULD BE A PANIC: `vault_unwrap` slices the head off
/// at `NONCE_SIZE` before it opens, so a 12-byte or a 0-byte string is a slice out of
/// range unless the length is checked first. `crypto::open` makes the same argument for
/// its own slicing, and a refusal here is cheap where a crash is not — the input is a
/// base64 `&str` a caller may well have read out of a half-written row.
#[test]
fn a_corrupt_wrap_blob_does_not_open_and_does_not_panic() {
    let (password, vault_key, inputs) = wrap_fixtures();
    let put =
        vault_wrap_request(USER, &password, &vault_key, &inputs).expect("the wrap is written");
    let blob = base64::engine::general_purpose::STANDARD
        .decode(&put.wrapped_key)
        .expect("the request's blob is base64");

    // One flipped byte, mid-blob: inside the ciphertext the tag covers.
    let mut flipped = blob.clone();
    let mid = flipped.len() / 2;
    flipped[mid] ^= 0x01;
    assert_ne!(flipped, blob, "the flipped blob must differ");
    assert!(
        vault_unwrap(
            USER,
            &inputs.salt,
            inputs.iterations,
            &password,
            &base64::engine::general_purpose::STANDARD.encode(&flipped)
        )
        .is_err(),
        "a flipped ciphertext byte must be an authentication failure"
    );

    // A blob under the floor, at three lengths, including the two that reach the
    // slicing. Each is refused BEFORE any of it is read.
    for len in [0usize, 12, crypto::MIN_BLOB_LENGTH - 1] {
        let short = base64::engine::general_purpose::STANDARD.encode(&blob[..len]);
        assert!(
            vault_unwrap(USER, &inputs.salt, inputs.iterations, &password, &short).is_err(),
            "a {len}-byte blob is under the {}-byte floor and must be refused, not sliced",
            crypto::MIN_BLOB_LENGTH
        );
    }

    // Not base64 at all is the same refusal, because the decode comes first.
    assert!(
        vault_unwrap(
            USER,
            &inputs.salt,
            inputs.iterations,
            &password,
            "not base64 !!!"
        )
        .is_err(),
        "a string that is not base64 must be refused by the decode, not by the cipher"
    );
}

/// `new_vault_key()` IS THE CSPRNG'S, NOT A CONSTANT AND NOT A DERIVATION.
///
/// 100 draws, 100 distinct values, and none of them all-zero — the shape a failed
/// fill or a stubbed generator produces. The count is 100 rather than 2 because the
/// claim is about the SOURCE and not about two calls happening to differ, which a
/// weak generator could satisfy.
#[test]
fn new_vault_key_yields_a_hundred_distinct_keys() {
    let mut seen: HashSet<[u8; VAULT_KEY_SIZE]> = HashSet::new();
    for _ in 0..100 {
        let key = crypto::new_vault_key().expect("the OS entropy source is available");
        assert!(
            key.iter().any(|&b| b != 0),
            "an all-zero vault key is what a failed fill looks like"
        );
        assert!(
            seen.insert(key),
            "two of 100 draws repeated, so the generator is not reading entropy"
        );
    }
    assert_eq!(seen.len(), 100, "every draw was distinct");
}

/// THE VAULT AAD IS THE RECORD AAD WITH THE MARKER, and the marker cannot alias a
/// real record id.
///
/// Byte-identity with `build_record_aad(user_id, "vault")` is the claim that matters:
/// there is ONE builder, so the wrap's AAD and a record's AAD come out of the same
/// length-prefixed layout and cannot drift apart — and a drift is not a readable
/// diagnostic, it is an authentication failure on every wrap this install wrote. The
/// aliasing claim is checked over all six kinds' shortest ids, none of which is the
/// bare marker.
#[test]
fn the_vault_aad_is_the_record_aad_with_the_marker() {
    assert_eq!(crypto::VAULT_AAD_MARKER, "vault");
    assert_eq!(
        crypto::build_vault_aad(USER),
        crypto::build_record_aad(USER, crypto::VAULT_AAD_MARKER),
        "one AAD builder, so the two roles cannot drift"
    );
    assert_eq!(
        crypto::build_vault_aad(USER),
        crypto::build_record_aad(USER, "vault"),
        "and the marker IS the literal the ADR names"
    );
    // The layout is the record layout: version, the user's BYTE length, the user, the
    // marker's length, the marker.
    let aad = crypto::build_vault_aad(USER);
    assert_eq!(
        aad.len(),
        1 + 4 + USER.len() + 4 + crypto::VAULT_AAD_MARKER.len()
    );
    assert_eq!(aad[0], 0x01, "the layout's version byte");
    assert_eq!(
        u32::from_be_bytes([aad[1], aad[2], aad[3], aad[4]]) as usize,
        USER.len(),
        "the user half counts BYTES"
    );

    // No real record id is the marker, so a wrap and a record never share an AAD even
    // though they share a key. The shortest id of each kind is the fixture: every one
    // carries the kind's delimiter.
    for kind in [
        RecordKind::Session,
        RecordKind::Message,
        RecordKind::NativeMessage,
        RecordKind::Task,
        RecordKind::TaskArtifact,
        RecordKind::Stage,
        RecordKind::WorkflowAction,
        RecordKind::WorkflowEdge,
    ] {
        let id = ids::record_id(kind, &[""]).expect("an empty subject is legal for the three");
        assert_ne!(
            id,
            crypto::VAULT_AAD_MARKER,
            "the {kind:?} id is the marker itself, so the two roles could alias"
        );
        assert_ne!(
            crypto::build_record_aad(USER, &id),
            crypto::build_vault_aad(USER),
            "the {kind:?} row and the wrap must not share an AAD"
        );
    }
    // … and the one string that DOES alias is the marker itself, which is the boundary
    // the argument above rests on rather than a second claim.
    assert_eq!(
        crypto::build_record_aad(USER, crypto::VAULT_AAD_MARKER),
        crypto::build_vault_aad(USER)
    );
}

// ── the reader ────────────────────────────────────────────────────────────

/// A record whose schema version the reader does not know is REFUSED, not guessed.
///
/// The fixture is sealed under a version byte this build does not write, and the
/// refusal is [`SealError::UnknownSchemaVersion`] carrying the version it saw —
/// never a fallback to [`PAYLOAD_SCHEMA_VERSION`], because guessing is what turns a
/// format change into silent data loss (ADR 0147 §3).
#[test]
fn a_record_at_an_unknown_schema_version_is_refused_and_not_guessed() {
    assert_ne!(
        99u8, PAYLOAD_SCHEMA_VERSION,
        "the fixture's version is not this build's, or the test proves nothing"
    );
    let key = test_key();
    let envelope = serde_json::json!({
        "v": 99, "kind": "message", "session_id": USER,
        "row": {"id": 1, "session_id": "arch_0d9f", "kind": "user", "message_key": "k"},
    });
    let record_id = "session\u{1}\u{1}arch_0d9f".to_string();
    let aad = crypto::build_record_aad(USER, &record_id);
    let nonce = fresh_nonce();
    let blob = crypto::seal(
        &key,
        &nonce,
        &aad,
        &serde_json::to_vec(&envelope).expect("the fixture serialises"),
    )
    .expect("the fixture seals");

    match open_payload(USER, &record_id, &key, &blob) {
        Err(SealError::UnknownSchemaVersion(seen)) => {
            assert_eq!(seen, 99, "the refusal names the version it saw")
        }
        other => panic!("expected UnknownSchemaVersion(99), got {other:?}"),
    }

    // … and the SAME blob at this build's version opens, so the refusal above is
    // the version check and not the fixture being unreadable.
    let known = serde_json::json!({
        "v": PAYLOAD_SCHEMA_VERSION, "kind": "message", "session_id": USER,
        "row": {"id": 1},
    });
    let blob = crypto::seal(
        &key,
        &nonce,
        &aad,
        &serde_json::to_vec(&known).expect("it serialises"),
    )
    .expect("it seals");
    assert_eq!(
        open_payload(USER, &record_id, &key, &blob)
            .expect("a known version opens")
            .version,
        PAYLOAD_SCHEMA_VERSION
    );
}

// ── the ADR's table, checked against the live schema ──────────────────────

/// THE MISSING TEST, and the one whose absence let a nonexistent column into an
/// irreversible convention.
///
/// ADR 0147 §2's per-kind table said `task_artifact`'s subject was `space_path`.
/// `task_artifacts` has no `space_path` column. Every other test in the lever
/// layer passed: the encoding round-tripped, the arity held, the seal opened under
/// its own AAD — because a record id is built from NAMES the row hands it and
/// nothing asks whether the row's table holds them. A name that is not there is
/// silent on the write path and refuses every row of the kind on the read path,
/// and by then the convention is AAD-bound and lever has no delete verb.
///
/// So the claim is checked HERE, against a REAL database: the subject and component
/// NAMES are transcribed from ADR §2's table in the `ADR_TABLE` constant inside THIS
/// test — literally below this doc comment, and the one direction in this unit where
/// "below" is the direction that arrives — and the columns are read out of
/// `pragma_table_info` on a database `Db::open` built from `SCHEMA`. No cell value
/// is involved, so nothing here restates an id or a constant — this is the only
/// test that asks the schema a question.
///
/// WHAT IT COVERS AND WHAT IT DOES NOT. It covers the NAMES: a subject or component
/// that names a column its table lacks reddens here, which is the exact defect. It
/// does NOT cover a subject that is a column the table HAS but that is not the row's
/// scoping key — `task_id` is a real column of `task_artifacts`, so a row reading
/// `subject = task_id` passes every name check and is still wrong. That half is
/// carried by the transcription below (the `task_artifact` row's subject is EMPTY, and
/// the `session` row's is too — both are the ADR's rows, and ADR 0147 §2 now states that
/// the table is the authority over this fixture) and by
/// `a_message_rows_record_id_is_the_four_part_form`, which pins the assembled
/// string. Stated rather than implied, because a test that looks total is worse than
/// one that names its gap.
///
/// WHY IT IS NOT IN `ids.rs`: `ids.rs` is the encoding and holds no name of any
/// table — its fixtures are values (`"tsk_1"`, `"notes"`), and a value cannot be
/// wrong about a column. The names live here, next to the match in
/// [`CorpusRow::subject`] that turns a kind into a cell lookup, which is where a
/// row's columns actually arrive. ADR 0147 §2's amendment note names this test.
///
/// It also does not re-derive the row from the corpus reader: `Db` is only re-exported
/// as `crate::storage::Db` and its per-table column lists are private to `storage::db`,
/// so this test reads the SCHEMA through the database rather than through those
/// constants. That is the stronger reading anyway — a constant and the table it names
/// can both be wrong in the same direction, and `pragma_table_info` cannot.
#[test]
fn every_column_the_adrs_table_names_is_a_real_column() {
    /// ADR 0147 §2's table, transcribed: kind → (its table, subject column,
    /// component columns). An EMPTY subject is an EMPTY slice, and an empty slice
    /// is not a column — it is the statement that the kind has no scoping column
    /// to read, which is exactly what the `task_artifact` row got wrong the first
    /// time.
    ///
    /// Transcribed from the ADR by hand and deliberately so: the alternative — a
    /// fixture that quotes the ADR — would pass whatever the ADR said, which is
    /// the failure being guarded against. The transcription is the claim.
    ///
    /// ⚠ **THE ADR IS THE AUTHORITY AND THIS IS DERIVATIVE OF IT**, and the `session`
    /// row is why that is stated rather than assumed. This table once read `session`'s
    /// `id` as the SUBJECT with no components; ADR §2 says subject *(empty)* and `id` a
    /// `component`. Both spellings assemble the SAME wire id — `session ␁ ␁ <id>` either
    /// way, and the code has always built the ADR's — so nothing on the wire was ever
    /// wrong, but a fixture that disagrees with the document it claims to transcribe is
    /// a fixture whose other five rows can no longer be trusted either. Corrected here
    /// to the ADR's row, and ADR 0147 §2 now says in as many words that the table wins
    /// such a disagreement.
    const ADR_TABLE: &[(RecordKind, &str, &[&str], &[&str])] = &[
        // ⚠ SUBJECT EMPTY, `id` A COMPONENT — ADR 0147 §2's row, which is the shape
        // `CorpusRow::record_id` builds (an empty subject followed by one component, so
        // the wire arity is three). The other reading — `id` as the subject, no
        // components — produces the same bytes and is still not this table.
        (RecordKind::Session, "sessions", &[], &["id"]),
        (
            RecordKind::Message,
            "messages",
            &["session_id"],
            &["kind", "message_key"],
        ),
        (
            RecordKind::NativeMessage,
            "native_messages",
            &["session_id"],
            &["seq"],
        ),
        (RecordKind::Task, "tasks", &["space_path"], &["id"]),
        // ⚠ THE ROW THAT WAS WRONG. Empty subject, both composite-PK columns in
        // `components` — and `space_path` is in NO position of this row, because
        // `task_artifacts` does not have it.
        (
            RecordKind::TaskArtifact,
            "task_artifacts",
            &[],
            &["task_id", "key"],
        ),
        (RecordKind::Stage, "stages", &[], &["space_path", "slug"]),
        (RecordKind::WorkflowAction, "workflow_actions", &[], &["id"]),
        (RecordKind::WorkflowEdge, "workflow_edges", &[], &["id"]),
        (
            RecordKind::RemoteTaskSession,
            "remote_task_sessions",
            &[],
            &["task_id", "device_id", "session_id"],
        ),
    ];

    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db_path = dir.path().join("t.db");
    let _db = Db::open(&db_path).expect("a fresh db opens");
    // A SECOND connection to the SAME file, and not `Db`'s own: `Db`'s `conn` is
    // private to `storage::db` (whose module is private too — `storage` re-exports
    // only `Db` itself), so there is no accessor to borrow, and adding one for a
    // test would mean editing a file this change does not own. Opening the file
    // `Db::open` just built reads the schema the code ships, which is the premise.
    let probe = rusqlite::Connection::open(&db_path).expect("the database `Db::open` built opens");

    // THE PREMISE, first: that database has to expose SOME tables, or the loop
    // below is vacuously green. Same discipline
    // `scripts/check-file-size.sh` holds itself to (its vacuity floor: "a metric
    // that read no file must not read as green"), and it costs one query.
    assert!(
        table_names(&probe).len() > 6,
        "the fixture db exposes its schema — a check that read no table proves nothing"
    );

    for (kind, table, subject, components) in ADR_TABLE {
        let real = columns_of(&probe, table);
        // The ADR names a table that is not in `SCHEMA` at all. A pragma for an
        // unknown table is EMPTY rather than an error, so the loop below would
        // otherwise "pass" by finding no columns and no names — say that case
        // first instead of letting it look like a clean run.
        assert!(
            !real.is_empty(),
            "ADR §2 names `{table}` for {kind:?}, and no such table exists — an empty \
             pragma is not a passing check"
        );

        for name in subject.iter().chain(components.iter()) {
            assert!(
                real.iter().any(|column| column == name),
                "ADR §2's `{kind:?}` row names `{table}.{name}`, and `{table}` HAS NO SUCH \
                 COLUMN — it holds {real:?}. A subject or component that is not a column is \
                 silent on the write path and refuses every row of the kind on the read \
                 path, and the id it would have produced is AAD-bound (ADR 0147 §1)"
            );
        }
    }

    // THE ARITY, and the half of the defect that is not a name: `task_artifact` is
    // four parts on the wire with an EMPTY subject, so its row yields three columns
    // and not two.
    let artifact_parts = ["", "tsk_1", "plan"];
    let artifact_id = ids::record_id(RecordKind::TaskArtifact, &artifact_parts)
        .expect("the corrected row encodes");
    let decoded = ids::split_record_id(&artifact_id).expect("and reads back");
    assert_eq!(decoded.subject, "");
    assert_eq!(
        decoded.components.len(),
        artifact_parts.len() - 1,
        "three parts after the kind: subject, `task_id`, `key`"
    );
    assert_eq!(
        decoded.components,
        vec!["tsk_1".to_string(), "plan".to_string()],
        "both PK columns are components and NEITHER is repeated as the subject — the shape \
         the pre-fix arm produced was `task_artifact ␁ task_id ␁ task_id ␁ key`, one column \
         read twice"
    );

    // And the kind the amendment is about, named individually, because a generic
    // loop over six rows can be satisfied by a transcription error that drops a row
    // entirely — a missing row is a green this test cannot see.
    let artifact_columns = columns_of(&probe, "task_artifacts");
    assert_eq!(
        artifact_columns,
        vec![
            "task_id".to_string(),
            "key".to_string(),
            "markdown".to_string(),
            "created_at".to_string(),
            "updated_at".to_string()
        ],
        "`task_artifacts` holds EXACTLY these five columns — the measurement ADR 0147 §2's \
         amendment was taken against"
    );
    assert!(
        !artifact_columns.iter().any(|c| c == "space_path"),
        "and `space_path` is not among them, which is the whole defect"
    );
    // … while the two board-shaped kinds the same paragraph cleared DO have it, so
    // the defect was one row of six and not a family of them.
    for table in ["tasks", "stages"] {
        assert!(
            columns_of(&probe, table).iter().any(|c| c == "space_path"),
            "`{table}` DOES have `space_path`"
        );
    }
}

/// THE READ PATH OF THE SAME DEFECT, on the same database.
///
/// The name check above proves the ADR's row is about columns that exist. This
/// proves the ROW ITSELF survives the arm that builds it: a real `task_artifacts`
/// row — real columns, real values, read back out of a real database — seals, and
/// its id is `<kind> ␁ ␁ task_id ␁ key` with an EMPTY subject.
///
/// It is a separate test because it fails differently. With the pre-fix arm, the
/// `space_path` spelling reddens the NAME test above but not this one — a row
/// carrying a `task_id` cell seals fine and produces a duplicated-column id — so
/// this test pins the shape and the other pins the names, and neither is a
/// substitute.
#[test]
fn a_real_artifact_row_seals_under_an_empty_subject_id() {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let path = dir.path().join("t.db");
    let db = Db::open(&path).expect("a fresh db opens");
    let space = "/board-space/lever-seal-fixture";
    db.upsert_space(space, true).expect("upsert_space");
    let card = db
        .create_task(space, "One card", None, None)
        .expect("create_task");
    db.write_artifact(&card.id, "plan", "# Plan")
        .expect("write_artifact");

    // The reader's OWN page, so the cells and the key pair are what the walk hands
    // the sealer rather than a fixture this test invented.
    let page = db
        .task_artifacts_page_for_sync("", "", 10)
        .expect("task_artifacts_page_for_sync");
    assert_eq!(page.len(), 1, "the fixture wrote exactly one artifact");
    let ((task_id, key), cells) = &page[0];
    assert_eq!((task_id, key), (&card.id, &"plan".to_string()));

    let row = CorpusRow::of(
        RecordKind::TaskArtifact,
        vec![task_id.clone(), key.clone()],
        cells.clone(),
    );
    let record_id = row.record_id().expect("an artifact row yields an id");
    let parts = ids::split_record_id(&record_id).expect("and it reads back");
    assert_eq!(
        parts.subject, "",
        "the subject is EMPTY on a real row, not a `task_id` read twice and not a \
         `space_path` the table does not have"
    );
    assert_eq!(
        record_id,
        format!(
            "task_artifact{D}{D}{task_id}{D}plan",
            D = ids::RECORD_ID_DELIMITER
        ),
        "the id is `<kind> ␁ (empty) ␁ task_id ␁ key`, built from the row's own columns"
    );
    assert_eq!(
        record_id.matches(ids::RECORD_ID_DELIMITER).count(),
        3,
        "four parts: {record_id:?}"
    );
    // The Space path is in the database — the card it belongs to carries it — and
    // it is in NO part of this id. That is the property the ADR's row now states,
    // checked on a real row rather than on a fixture.
    assert!(
        !record_id.contains(space),
        "the id carries no Space path at all: {record_id:?} vs {space:?}"
    );

    // … and it seals and opens under its own AAD, so the corrected id is a working
    // wire value and not merely a string this test likes.
    let mut key_bytes = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key_bytes);
    let blob = row.seal(USER, &key_bytes).expect("the seal works");
    let opened = open_payload(USER, &record_id, &key_bytes, &blob)
        .expect("a record opens under the id it was sealed under");
    assert_eq!(opened.version, PAYLOAD_SCHEMA_VERSION);
}

/// One table's column names, in `pragma_table_info`'s order, from a REAL database.
///
/// A pragma for a table that does not exist yields NO rows rather than an error, so
/// a caller that wants to tell "no such table" from "these are its columns" reads
/// the emptiness itself — the assertion in the test above does.
fn columns_of(conn: &rusqlite::Connection, table: &str) -> Vec<String> {
    query_strings(
        conn,
        &format!("SELECT name FROM pragma_table_info('{table}')"),
    )
}

/// Every table name the schema created, so the premise "this database has a
/// schema" is checked rather than assumed.
fn table_names(conn: &rusqlite::Connection) -> Vec<String> {
    query_strings(conn, "SELECT name FROM sqlite_master WHERE type = 'table'")
}

/// One column of text out of a prepared statement, every row unwrapped.
fn query_strings(conn: &rusqlite::Connection, sql: &str) -> Vec<String> {
    conn.prepare(sql)
        .expect("the query is valid SQL")
        .query_map([], |row| row.get::<_, String>(0))
        .expect("it reads")
        .map(|row| row.expect("a column name is not NULL"))
        .collect()
}
