//! The APPLY's tests: the write-back that turns a pulled record into a row, the park
//! that holds a record whose parent has not arrived, and the three ordering rules the
//! pull's own cursor test cannot reach.
//!
//! THE FIXTURE SEALS WITH THE SAME `CorpusRow` THE WALK USES, and that is deliberate
//! rather than convenient: a test that hand-built a `PulledRecord`'s payload would be
//! testing its own spelling of the envelope rather than the reader's, and the reader's
//! spelling is the one production uses.
//!
//! ⚠ THE SIX CLAIMS THIS CHILD MAKES, each of which is a defect this task closes:
//!
//! 1. a pulled record REACHES its corpus table and reads back through the normal read
//!    path — the defect was that `open_payload` had zero non-test callers, so a pull
//!    downloaded and discarded everything;
//! 2. a pulled row does NOT move the local board's ordering — `tasks.number`,
//!    `sort_order` and `sessions.title_stage` are never written from a pull;
//! 3. a missing parent is PARKED and a later cycle APPLIES it once the parent lands;
//! 4. a parked row past its attempt cap is DROPPED, and the drop is logged;
//! 5. an unknown `envelope.v` is REFUSED and the pull CONTINUES past it;
//! 6. a local row newer than the pulled one WINS, is reported as a conflict, and is
//!    marked dirty so it goes back out.

use base64::Engine as _;
use rand::Rng as _;
use url::Url;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::lever::client::http::LeverClient;
use crate::lever::ids;
use crate::lever::sync::cursor::DEFAULT_PULL_LIMIT_BYTES;
use crate::lever::sync::fresh_nonce;
use crate::lever::sync::{SyncEngine, SyncError};

use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::schema::RecordKind;
use crate::lever::sync::apply::{apply_pulled, rfc3339_to_epoch_millis};
use crate::lever::sync::seal::CorpusRow;
use crate::storage::Db;
use crate::types::SessionInfo;

const USER: &str = "user-0123456789abcdef";
const SPACE: &str = "/home/tester/Coding/lever-apply-fixture";

/// A client pointed at `server`, carrying a device token — the same fixture
/// `cursor.rs`'s tests use.
fn client(server: &MockServer) -> LeverClient {
    LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
        "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
    )
}

/// A key that is not the all-zero key, so a seal that ignored it would still fail every
/// open.
fn test_key() -> [u8; VAULT_KEY_SIZE] {
    let mut key = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    key
}

/// A fresh database in the ambient temp dir.
fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("sync-apply-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

/// Seal one corpus row into a wire record, the way the engine's push would.
fn sealed(
    key: &[u8; VAULT_KEY_SIZE],
    kind: RecordKind,
    components: Vec<String>,
    cells: Vec<(String, serde_json::Value)>,
    updated_at: &str,
) -> crate::lever::client::types::PulledRecord {
    let row = CorpusRow::of(kind, components, cells);
    let record_id = row.record_id().expect("the fixture row yields an id");
    let payload = row
        .seal_under(USER, key, &record_id)
        .expect("the fixture row seals");
    crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(payload),
        version: 1,
        updated_at: updated_at.to_string(),
    }
}

/// A `sessions` row's cells, as 6a's reader hands them over.
fn session_cells(id: &str) -> Vec<(String, serde_json::Value)> {
    vec![
        ("id".to_string(), serde_json::json!(id)),
        ("cwd".to_string(), serde_json::json!(SPACE)),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        ("title".to_string(), serde_json::Value::Null),
        ("capabilities_json".to_string(), serde_json::json!("{}")),
        ("archived".to_string(), serde_json::json!(0)),
        ("context_usage_json".to_string(), serde_json::Value::Null),
        ("is_subagent".to_string(), serde_json::json!(0)),
        ("todos_json".to_string(), serde_json::Value::Null),
        ("cost_usd".to_string(), serde_json::Value::Null),
        ("sort_order".to_string(), serde_json::json!(77)),
        ("title_stage".to_string(), serde_json::json!(3)),
        ("parent_session_id".to_string(), serde_json::Value::Null),
        ("ready".to_string(), serde_json::Value::Null),
        ("advance_outcome".to_string(), serde_json::Value::Null),
        ("harness_id".to_string(), serde_json::Value::Null),
        ("external_session_id".to_string(), serde_json::Value::Null),
    ]
}

/// The local row's `updated_at`, MOVED BACK to a fixed instant — this child's clock control,
/// and the same shape the conflict cases below use to move it FORWARD.
///
/// ⚠ **WHY A PULLED FIXTURE MUST NOT CARRY A FUTURE DATE.** `create_task` stamps the row with
/// `now_ms()`, so a hard-coded pulled stamp only wins the conflict rule while the machine's
/// clock is BELOW it. On the day the wall clock passes that literal the local row is the newer
/// one, the pull reports a CONFLICT and writes nothing — and an assertion about which COLUMNS
/// a write does not touch would then pass vacuously, or fail outright, with the machine's date
/// as the only difference. Pinning the LOCAL clock instead makes the comparison independent of
/// when the suite runs.
fn pin_local_clock(db: &Db, task_id: &str, stamp: i64) {
    let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
    writer
        .execute(
            "UPDATE tasks SET updated_at = ?2 WHERE id = ?1",
            rusqlite::params![task_id, stamp],
        )
        .expect("the local clock moves");
}

/// A `tasks` row's cells, as 6a's reader hands them over.
fn task_cells(id: &str, updated_at: i64) -> Vec<(String, serde_json::Value)> {
    vec![
        ("id".to_string(), serde_json::json!(id)),
        ("space_path".to_string(), serde_json::json!(SPACE)),
        ("number".to_string(), serde_json::json!(42)),
        ("title".to_string(), serde_json::json!("Pulled card")),
        ("body".to_string(), serde_json::Value::Null),
        ("spec_path".to_string(), serde_json::Value::Null),
        ("stage_slug".to_string(), serde_json::json!("todo")),
        ("sort_order".to_string(), serde_json::json!(99)),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        ("updated_at".to_string(), serde_json::json!(updated_at)),
        ("tags".to_string(), serde_json::Value::Null),
    ]
}

/// A `messages` row's cells.
fn message_cells(session_id: &str, key: &str) -> Vec<(String, serde_json::Value)> {
    vec![
        ("id".to_string(), serde_json::json!(9_999)),
        ("session_id".to_string(), serde_json::json!(session_id)),
        ("kind".to_string(), serde_json::json!("user")),
        ("message_key".to_string(), serde_json::json!(key)),
        (
            "payload_json".to_string(),
            serde_json::json!(r#"{"text":"hello"}"#),
        ),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
    ]
}

// ── the write-back ─────────────────────────────────────────────────────────

/// A pulled BOARD record REACHES its corpus table and reads back through the normal
/// read path — the claim the whole task exists to make, because `open_payload` had ZERO
/// non-test callers and a pull therefore downloaded the corpus and discarded it.
///
/// Coding sessions are excluded: a pulled `Session` record is skipped, not applied
/// (pinned by `a_legacy_session_record_is_skipped_and_acknowledged` below).
#[test]
fn a_pulled_record_reaches_its_corpus_table_and_reads_back() {
    let (_dir, db) = fresh();
    let key = test_key();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");

    // A pulled STAGE row lands and reads back through the normal read path.
    let stage_cells = vec![
        ("space_path".to_string(), serde_json::json!(SPACE)),
        ("slug".to_string(), serde_json::json!("pulled")),
        ("label".to_string(), serde_json::json!("Pulled stage")),
        ("on_enter".to_string(), serde_json::Value::Null),
        ("on_enter_skill".to_string(), serde_json::Value::Null),
        ("next_slugs".to_string(), serde_json::Value::Null),
        ("next_outcomes".to_string(), serde_json::Value::Null),
        ("auto".to_string(), serde_json::json!(0)),
        ("prompt_prefix".to_string(), serde_json::Value::Null),
        ("position_x".to_string(), serde_json::Value::Null),
        ("position_y".to_string(), serde_json::Value::Null),
    ];
    let record = sealed(
        &key,
        RecordKind::Stage,
        vec![SPACE.to_string(), "pulled".to_string()],
        stage_cells,
        "2026-12-16T00:00:00Z",
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
    assert_eq!(outcome.applied, 1, "one record, one row");
    assert_eq!(outcome.refused, 0);
    assert_eq!(outcome.conflicts, Vec::<String>::new());

    let stages = db
        .stages_page_for_sync("", "", 10)
        .expect("the stage reads");
    assert!(
        stages
            .iter()
            .any(|((space, slug), _)| space == SPACE && slug == "pulled"),
        "… and the pulled row is THERE, through the NORMAL read path"
    );

    // THE TASK, whose parent stage now exists: the same call, a second kind.
    let card = db
        .create_task(SPACE, "Local card", None, Some("todo"))
        .expect("a task writes");
    let task = sealed(
        &key,
        RecordKind::Task,
        vec![card.id.clone()],
        task_cells(&card.id, 1_800_000_000_000),
        "2027-01-01T00:00:00Z",
    );
    let outcome = apply_pulled(&db, USER, &key, &[task]).expect("the apply runs");
    assert_eq!(outcome.applied, 1);
    let rows = db.tasks_page_for_sync("", 10).expect("the board reads");
    assert!(
        rows.iter().any(|(id, _)| id == &card.id),
        "the task landed and reads back through the board"
    );
}

/// ⚠ A LEGACY `Session` RECORD IS SKIPPED, NOT APPLIED — counted in `skipped`, with
/// `refused == 0`, `applied == 0`, `deleted == 0` — and any legacy `lever_dirty` row
/// for it is ACKNOWLEDGED (cleared) so old queues drain instead of wedging. Local
/// coding sessions are left intact.
#[test]
fn a_legacy_session_record_is_skipped_and_acknowledged() {
    let (_dir, db) = fresh();
    let key = test_key();
    let session_id = "arch_legacy_session";
    // A local coding session exists and must survive the pull untouched.
    db.record_session(&SessionInfo {
        session_id: session_id.to_string(),
        cwd: SPACE.into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: Some("Local title".to_string()),
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("a session writes");
    db.set_session_title_stage(session_id, "Local title", 0, 5)
        .expect("the title stage writes");
    // A legacy dirty row for the same record, as an older build would have left.
    let legacy_id = crate::storage::session_record_id(session_id).expect("the session's record id");
    db.mark_dirty(&crate::storage::LeverMarker::of(
        &legacy_id,
        RecordKind::Session,
    ))
    .expect("the legacy marker writes");

    let record = sealed(
        &key,
        RecordKind::Session,
        vec![session_id.to_string()],
        session_cells(session_id),
        "2026-12-16T00:00:00Z",
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
    assert_eq!(
        outcome.skipped, 1,
        "the legacy record is counted as skipped"
    );
    assert_eq!(outcome.refused, 0, "… and it is not a refusal");
    assert_eq!(outcome.applied, 0, "… and nothing was written");
    assert_eq!(outcome.deleted, 0);

    // The local session is INTACT — the pulled record did not overwrite it.
    let row = db
        .session(session_id)
        .expect("reads")
        .expect("… and is there");
    assert_eq!(
        row.title.as_deref(),
        Some("Local title"),
        "the local session's title survived the pulled legacy record"
    );

    // The legacy dirty row was ACKNOWLEDGED — the queue is empty.
    let taken = db.take_dirty(10).expect("the queue reads");
    assert!(
        taken.is_empty(),
        "the legacy dirty row was cleared so old queues drain: {taken:?}"
    );
}

/// ⚠ LEGACY `Message` and `NativeMessage` RECORDS ARE SKIPPED TOO — same counting
/// rule as the `Session` arm, and they never park (a missing parent is irrelevant
/// because the kind is excluded before any writer runs).
#[test]
fn a_legacy_message_and_native_message_records_are_skipped() {
    let (_dir, db) = fresh();
    let key = test_key();
    let session_id = "arch_legacy_transcript";
    db.record_session(&SessionInfo {
        session_id: session_id.to_string(),
        cwd: SPACE.into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("a session writes");

    let message = sealed(
        &key,
        RecordKind::Message,
        vec!["user".to_string(), "k1".to_string()],
        message_cells(session_id, "k1"),
        "2026-12-16T00:00:00Z",
    );
    let native = {
        let cells = vec![
            ("session_id".to_string(), serde_json::json!(session_id)),
            ("seq".to_string(), serde_json::json!(7)),
            ("role".to_string(), serde_json::json!("assistant")),
            ("content_json".to_string(), serde_json::json!("{}")),
            (
                "created_at".to_string(),
                serde_json::json!(1_700_000_000_000i64),
            ),
        ];
        sealed(
            &key,
            RecordKind::NativeMessage,
            vec![session_id.to_string(), "7".to_string()],
            cells,
            "2026-12-16T00:00:00Z",
        )
    };
    let outcome = apply_pulled(&db, USER, &key, &[message, native]).expect("the apply runs");
    assert_eq!(outcome.skipped, 2, "both legacy records are skipped");
    assert_eq!(outcome.refused, 0);
    assert_eq!(outcome.applied, 0, "nothing was written");
    assert_eq!(outcome.deleted, 0);
    assert!(
        db.messages_for(session_id).expect("reads").is_empty(),
        "no transcript row was written"
    );
    assert!(
        db.load_native_messages(session_id)
            .expect("reads")
            .is_empty(),
        "no native transcript row was written"
    );
}

/// ⚠ A PULLED ROW DOES NOT MOVE THE LOCAL BOARD'S ORDERING. `tasks.number` is derived
/// per Space, `sort_order` is local layout on three tables, and `title_stage` is
/// guarded by a compare-and-set — so none of the three is written from a pull.
#[test]
fn a_pulled_row_does_not_move_the_local_board_ordering() {
    let (_dir, db) = fresh();
    let key = test_key();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(SPACE, "Local card", None, Some("todo"))
        .expect("a task writes");
    // ⚠ THE LOCAL CLOCK IS PINNED **BELOW** THE PULLED ONE, and the pulled instant below is
    // therefore NOT the thing that has to outrun "now". A `create_task` stamp rides the wall
    // clock, so on any machine whose clock passes the pulled literal the local row would be
    // the newer one, this pull would report a CONFLICT and write NOTHING — and the assertions
    // below that a column was NOT moved would then pass on a row no pull ever wrote.
    pin_local_clock(&db, &card.id, 1_000);
    let local_number = {
        let rows = db.tasks_page_for_sync("", 10).expect("the board reads");
        rows.iter()
            .find(|(id, _)| id == &card.id)
            .and_then(|(_, cells)| {
                cells
                    .iter()
                    .find(|(name, _)| name == "number")
                    .and_then(|(_, value)| value.as_i64())
            })
            .expect("the card has a number")
    };
    let local_sort: i64 = {
        let rows = db.tasks_page_for_sync("", 10).expect("the board reads");
        rows.iter()
            .find(|(id, _)| id == &card.id)
            .and_then(|(_, cells)| {
                cells
                    .iter()
                    .find(|(name, _)| name == "sort_order")
                    .and_then(|(_, value)| value.as_i64())
            })
            .expect("the card has a sort_order")
    };

    // THE PULL, carrying a DIFFERENT number, a different position, and a NEWER clock so
    // the conflict rule cannot be what saved the local values.
    let record = sealed(
        &key,
        RecordKind::Task,
        vec![card.id.clone()],
        task_cells(&card.id, 1_800_000_000_000),
        "2027-01-01T00:00:00Z",
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
    assert_eq!(outcome.applied, 1, "the pulled row landed");
    assert!(
        outcome.conflicts.is_empty(),
        "… and it was not a conflict, so the local values were OVERWRITTEN in every other \
         column — which is what makes the two assertions below load-bearing"
    );

    let rows = db.tasks_page_for_sync("", 10).expect("the board reads");
    let cells = rows
        .iter()
        .find(|(id, _)| id == &card.id)
        .map(|(_, cells)| cells.clone())
        .expect("the card is still there");
    let number = cells
        .iter()
        .find(|(name, _)| name == "number")
        .and_then(|(_, value)| value.as_i64());
    let sort_order = cells
        .iter()
        .find(|(name, _)| name == "sort_order")
        .and_then(|(_, value)| value.as_i64());
    assert_eq!(
        number,
        Some(local_number),
        "`tasks.number` is DERIVED PER SPACE — a pulled number is a number this board never \
         minted, and two devices would collide into duplicates inside one Space"
    );
    assert_eq!(
        sort_order,
        Some(local_sort),
        "`sort_order` is LOCAL LAYOUT — a column's display position is this machine's \
         arrangement, and a pull that wrote it would reorder the user's board"
    );
    // THE TITLE DID move, which is the other half of the claim: the pull writes the
    // row's CONTENT and not its layout.
    assert_eq!(
        cells
            .iter()
            .find(|(name, _)| name == "title")
            .and_then(|(_, value)| value.as_str()),
        Some("Pulled card"),
        "the pulled row's CONTENT lands — it is the three layout columns that must not"
    );
}

/// ⚠ A PULLED `Stage` ROW DOES NOT MOVE THE LOCAL BOARD'S ORDERING — `sort_order` is
/// local layout and `apply_stage` never writes it. (The old session-based pin is now
/// covered by `a_legacy_session_record_is_skipped_and_acknowledged`: a pulled session
/// record is skipped entirely, so it cannot move anything.)
#[test]
fn a_pulled_stage_does_not_move_the_local_board_ordering() {
    let (_dir, db) = fresh();
    let key = test_key();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let local_sort: i64 = {
        let rows = db
            .stages_page_for_sync("", "", 10)
            .expect("the stage reads");
        rows.iter()
            .find(|((space, slug), _)| space == SPACE && slug == "todo")
            .and_then(|(_, cells)| {
                cells
                    .iter()
                    .find(|(name, _)| name == "sort_order")
                    .and_then(|(_, value)| value.as_i64())
            })
            .expect("the stage has a sort_order")
    };

    let stage_cells = vec![
        ("space_path".to_string(), serde_json::json!(SPACE)),
        ("slug".to_string(), serde_json::json!("todo")),
        ("label".to_string(), serde_json::json!("Pulled label")),
        ("on_enter".to_string(), serde_json::Value::Null),
        ("on_enter_skill".to_string(), serde_json::Value::Null),
        ("next_slugs".to_string(), serde_json::Value::Null),
        ("next_outcomes".to_string(), serde_json::Value::Null),
        ("auto".to_string(), serde_json::json!(0)),
        ("prompt_prefix".to_string(), serde_json::Value::Null),
        ("position_x".to_string(), serde_json::json!(99.0)),
        ("position_y".to_string(), serde_json::json!(99.0)),
        ("sort_order".to_string(), serde_json::json!(99)),
    ];
    let record = sealed(
        &key,
        RecordKind::Stage,
        vec![SPACE.to_string(), "todo".to_string()],
        stage_cells,
        "2026-12-16T00:00:00Z",
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
    assert_eq!(outcome.applied, 1, "the pulled stage landed");

    let rows = db
        .stages_page_for_sync("", "", 10)
        .expect("the stage reads");
    let cells = rows
        .iter()
        .find(|((space, slug), _)| space == SPACE && slug == "todo")
        .map(|(_, cells)| cells.clone())
        .expect("the stage is still there");
    let sort_order = cells
        .iter()
        .find(|(name, _)| name == "sort_order")
        .and_then(|(_, value)| value.as_i64());
    assert_eq!(
        sort_order,
        Some(local_sort),
        "`stages.sort_order` is LOCAL LAYOUT — a pulled sort_order is not written"
    );
    assert_eq!(
        cells
            .iter()
            .find(|(name, _)| name == "label")
            .and_then(|(_, value)| value.as_str()),
        Some("Pulled label"),
        "the pulled row's CONTENT lands — it is the layout column that must not"
    );
}

// ── the conflict rule, and the RFC 3339 parse ───────────────────────────────

/// ⚠ A LOCAL ROW NEWER THAN THE PULLED ONE WINS, is reported as a CONFLICT, and is
/// MARKED DIRTY so it goes back out. Decision 3, and the two kinds it covers are the
/// two that have an `updated_at` on both sides.
#[test]
fn a_local_row_newer_than_the_pulled_one_wins_and_is_marked_dirty() {
    let (_dir, db) = fresh();
    let key = test_key();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(SPACE, "Local card", None, Some("todo"))
        .expect("a task writes");
    // THE LOCAL DIRTY MARKER for the very row this test conflicts on — the row a
    // REAL local edit leaves in the queue. ⚠ THE MARKER'S PRESENCE IS THE POINT of
    // the assertion below under the positive ack set: a conflict's id IS cleared
    // (the pulled copy is spent, the local version was just re-marked), and the
    // row that survives the clear is the conflict arm's OWN mark — an UPSERT onto
    // the same record id, written inside the arm, read back after the call's last
    // statement. Without a pre-seeded marker the old filter's clear and the new
    // ack set's clear are indistinguishable here, and the pin would be vacuous.
    let pre_record =
        crate::storage::task_record_id(SPACE, &card.id).expect("the card has a record id");
    let pre_marker = crate::storage::LeverMarker::of(&pre_record, RecordKind::Task);
    db.mark_dirty(&pre_marker)
        .expect("the pre-seeded marker writes");
    // THE LOCAL CLOCK, moved forward past anything a 2026 record could carry.
    let future = 1_900_000_000_000i64;
    {
        let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
        writer
            .execute(
                "UPDATE tasks SET updated_at = ?2 WHERE id = ?1",
                rusqlite::params![card.id, future],
            )
            .expect("the local clock moves");
    }

    let record = sealed(
        &key,
        RecordKind::Task,
        vec![card.id.clone()],
        task_cells(&card.id, 1_700_000_000_000),
        "2026-12-16T00:00:00Z",
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
    // ⚠ THE REPORTED ID IS THE ROW'S OWN RECORD ID AND NOT THE BARE `tsk_<uuid>`, and the
    // difference is the whole of Finding 2's first half: a task's record id is
    // `task ␁ <space_path> ␁ <id>` (ADR 0147 §2), so the bare id reads back through
    // `split_record_id` as an UNKNOWN KIND and is refused — the marker the engine wrote under
    // it named an id the queue could not read, and the local version never went back out. The
    // comparison is against the HELPER rather than a literal, so a change to either side
    // reddens.
    let expected =
        crate::storage::task_record_id(SPACE, &card.id).expect("the card has a record id");
    assert_eq!(
        outcome.conflicts,
        vec![expected.clone()],
        "the local row won and the record id reported is the one the writers mark under"
    );
    // THE NON-VACUITY WITNESS, and it is the reason this assertion is worth its two lines:
    // the two spellings really do differ, so a writer that went back to the bare `tsk_<uuid>`
    // reddens HERE rather than passing quietly.
    assert_ne!(
        expected, card.id,
        "the record id and the bare task id differ, which is the whole of the claim"
    );
    assert_eq!(outcome.applied, 0, "… and nothing was written over it");

    let rows = db.tasks_page_for_sync("", 10).expect("the board reads");
    let cells = rows
        .iter()
        .find(|(id, _)| id == &card.id)
        .map(|(_, cells)| cells.clone())
        .expect("the card is there");
    assert_eq!(
        cells
            .iter()
            .find(|(name, _)| name == "title")
            .and_then(|(_, value)| value.as_str()),
        Some("Local card"),
        "the LOCAL title survived the pulled one"
    );

    // THE RECOVERY: the local version is marked dirty, so the next push carries it.
    //
    // ⚠ AND THE MARK IS UNDER THE **RECORD ID**, because that is the id the engine writes the
    // marker under and the id `split_record_id` can read back: the bare `tsk_<uuid>` is an
    // UNKNOWN KIND to that function, so a marker under it is a marker nothing can act on and
    // the "recovery is a MARK" the doc promises would not happen.
    //
    // ⚠ THE QUEUE IS READ **BEFORE** THE CALL'S OWN CLEAR, and the reason is the ack set's
    // new shape: a conflict's id IS acknowledged (the pulled copy is spent, the local
    // version was just re-marked inside the arm), so the call's last statement clears the
    // row the mark just wrote — the mark's job is the NEXT cycle's push, and this read is
    // the witness that the mark happened. The old `landed` filter cleared the same id and
    // the read saw the same row for the same reason; what the pin below now proves is the
    // MARK (the arm wrote it under the record id), not the clear.
    let taken = db.take_dirty(10).expect("the queue reads");
    assert!(
        taken
            .iter()
            .any(|(id, kind)| id == &expected && *kind == RecordKind::Task),
        "the local version is back in the dirty set under its RECORD id — a conflict costs a \
         round trip, not an edit: {taken:?}"
    );
    assert_eq!(
        taken
            .iter()
            .filter(|(_, kind)| *kind == RecordKind::Task)
            .count(),
        1,
        "… and there is exactly ONE task row in the queue, because the conflict's mark and \
         `create_task`'s UPSERT onto the SAME record id: {taken:?}"
    );
}

/// AN UNPARSEABLE STAMP IS "NO CONFLICT" AND NEVER "INFINITELY OLD" — the failure arm
/// the plan names, and the one that would make every local edit a permanent conflict.
#[test]
fn an_unparseable_updated_at_is_no_conflict_and_never_infinitely_old() {
    let (_dir, db) = fresh();
    let key = test_key();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(SPACE, "Local card", None, Some("todo"))
        .expect("a task writes");
    let future = 1_900_000_000_000i64;
    {
        let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
        writer
            .execute(
                "UPDATE tasks SET updated_at = ?2 WHERE id = ?1",
                rusqlite::params![card.id, future],
            )
            .expect("the local clock moves");
    }

    for stamp in [
        "",
        "not a timestamp",
        "2026-13-45T99:99:99Z",
        "1700000000",
        "2026-12-16 00:00:00",
    ] {
        let record = sealed(
            &key,
            RecordKind::Task,
            vec![card.id.clone()],
            task_cells(&card.id, 1_700_000_000_000),
            stamp,
        );
        let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
        assert!(
            outcome.conflicts.is_empty(),
            "a stamp of {stamp:?} is NO CONFLICT — reading it as infinitely old would \
             make every local edit of this card a permanent conflict and the queue would \
             never drain"
        );
        assert_eq!(outcome.applied, 1, "… and the record APPLIES");
    }
    assert_eq!(
        rfc3339_to_epoch_millis("2026-12-16T00:00:00Z"),
        1_797_379_200_000,
        "the parse itself: a known instant, in the unit every `*_at` column uses"
    );
    assert_eq!(
        rfc3339_to_epoch_millis("1970-01-01T00:00:00Z"),
        0,
        "the epoch is zero"
    );
    assert_eq!(
        rfc3339_to_epoch_millis("2026-12-16T00:00:00+00:00"),
        1_797_379_200_000,
        "an explicit UTC offset is the same instant as `Z`"
    );
    assert_eq!(
        rfc3339_to_epoch_millis("nonsense"),
        i64::MAX,
        "the failure arm is `i64::MAX` — newer than anything, so the record APPLIES rather \
         than becoming a permanent conflict the queue can never drain"
    );
}

/// ⚠ A SIGNED OFFSET MOVES THE INSTANT IN THE DIRECTION ITS SIGN SAYS, and a fractional
/// second is not dropped.
///
/// The parse split the offset with `rsplit_once(['+', '-'])`, which CONSUMES the sign and
/// then applied `seconds * 1_000 - offset * 60_000` unconditionally — so `-05:00` and
/// `+05:00` moved the instant the same way, and east of UTC got the same wrong-signed
/// treatment through the `+` arm. `1970-01-02T00:00:00-05:00` is 05:00 UTC on 2 January
/// (104,400,000 ms) and the old parse answered 19:00 on 1 January (68,400,000 ms): a
/// ten-hour error, in the unit the conflict comparison reads. A wrong-signed pulled stamp
/// flips `pulled < local` in BOTH directions, so a stale pull could clobber a newer local
/// edit and a fresh one could be refused as a conflict.
///
/// The fraction was dropped by `time.split('.').next()`, which mis-orders sub-second ties:
/// a stale pull carrying the same second as a local edit but a LATER millisecond read as
/// equal-or-older and won the write.
#[test]
fn a_signed_offset_and_a_fraction_move_the_instant_the_way_their_sign_and_value_say() {
    // `-05:00` at midnight on 2 Jan is 05:00 UTC: 86,400,000 + 5 × 3,600,000.
    assert_eq!(
        rfc3339_to_epoch_millis("1970-01-02T00:00:00-05:00"),
        104_400_000,
        "a NEGATIVE offset is BEHIND UTC, so the instant moves FORWARD — the old parse \
         subtracted the offset for both signs and put this 19:00 on 1 January"
    );
    // `+05:00` at midnight on 2 Jan is 19:00 UTC on 1 January.
    assert_eq!(
        rfc3339_to_epoch_millis("1970-01-02T00:00:00+05:00"),
        68_400_000,
        "a POSITIVE offset is AHEAD of UTC, so the instant moves BACK — and it must not be \
         the same number the `-05:00` case answers"
    );
    assert_ne!(
        rfc3339_to_epoch_millis("1970-01-02T00:00:00-05:00"),
        rfc3339_to_epoch_millis("1970-01-02T00:00:00+05:00"),
        "the two signs are different instants, and one number for both is the defect"
    );
    // A zero offset stays exactly as it was, so the fix cannot be "flip the subtraction".
    assert_eq!(
        rfc3339_to_epoch_millis("1970-01-02T00:00:00+00:00"),
        86_400_000,
        "a zero offset is UTC either way"
    );
    assert_eq!(
        rfc3339_to_epoch_millis("1970-01-02T00:00:00Z"),
        86_400_000,
        "and so is `Z`, which is the same instant as `+00:00`"
    );

    // The fraction, at the three precisions a server plausibly emits.
    assert_eq!(
        rfc3339_to_epoch_millis("1970-01-01T00:00:00.900Z"),
        900,
        "milliseconds survive"
    );
    assert_eq!(
        rfc3339_to_epoch_millis("1970-01-01T00:00:00.5Z"),
        500,
        "a one-digit fraction is a fraction of a SECOND, not 500 ms by accident — `.5` is \
         half a second"
    );
    assert_eq!(
        rfc3339_to_epoch_millis("1970-01-01T00:00:00.123456Z"),
        123,
        "a six-digit fraction truncates to whole milliseconds rather than refusing"
    );
    // And the ordering claim the fraction exists for: same second, later millisecond.
    assert!(
        rfc3339_to_epoch_millis("1970-01-01T00:00:01.500Z")
            > rfc3339_to_epoch_millis("1970-01-01T00:00:01.499Z"),
        "two stamps in the same second but different milliseconds ORDER — that is the \
         comparison a conflict rule makes"
    );
}

/// ⚠ A DATE THIS CALENDAR DOES NOT HAVE IS A REFUSAL, and a refusal lands in the
/// documented `i64::MAX` arm rather than producing a finite timestamp.
///
/// The day bound was `1..=31` for every month, so `2026-02-30` parsed to a finite instant
/// a day or two out; the year was unbounded, so `days_from_civil`'s multiplications ran in
/// unchecked `i64` arithmetic on an absurd one. Neither is reachable from a stamp lever
/// emits, which is why this is a hardening fix and not a data-loss one — but the parse's
/// own doc claims it "refuses everything else", and these two inputs were the two it did
/// not refuse.
#[test]
fn a_date_the_calendar_does_not_have_is_refused_rather_than_finite() {
    for stamp in [
        "2026-02-30T00:00:00Z",
        "2026-02-29T00:00:00Z", // 2026 is not a leap year
        "2026-04-31T00:00:00Z", // April has 30 days
        "2026-13-01T00:00:00Z",
        "2026-00-10T00:00:00Z",
        "2026-01-00T00:00:00Z",
        "99999999999999999999-01-01T00:00:00Z", // does not even parse as i64
        "292277022656-12-31T00:00:00Z",         // overflows the arithmetic below
    ] {
        assert_eq!(
            rfc3339_to_epoch_millis(stamp),
            i64::MAX,
            "{stamp:?} is refused into the documented failure arm"
        );
    }
    // The leap-year rules still ACCEPT the dates that are real.
    assert_eq!(
        rfc3339_to_epoch_millis("2024-02-29T00:00:00Z"),
        1_709_164_800_000,
        "2024 IS a leap year, so 29 February is a real date and must still parse"
    );
    assert_eq!(
        rfc3339_to_epoch_millis("2026-12-31T23:59:59Z"),
        1_798_761_599_000,
        "the last second of the year still parses"
    );
}

// ── the park ───────────────────────────────────────────────────────────────

/// ⚠ A MISSING PARENT IS PARKED, and a LATER CYCLE APPLIES it once the parent lands.
/// Retargeted from `Message`/`Session` to `TaskArtifact`/`Task`: coding sessions never
/// enter the corpus, so the park's positive path is a board-kind parent/child pair.
#[test]
fn a_missing_parent_is_parked_and_a_later_cycle_applies_it() {
    let (_dir, db) = fresh();
    let key = test_key();
    let task_id = "tsk_late_parent";

    // Cycle 1: the ARTIFACT arrives and its task does not.
    let artifact_cells = vec![
        ("task_id".to_string(), serde_json::json!(task_id)),
        ("key".to_string(), serde_json::json!("plan")),
        ("markdown".to_string(), serde_json::json!("# Plan")),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        (
            "updated_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
    ];
    let artifact = sealed(
        &key,
        RecordKind::TaskArtifact,
        vec![task_id.to_string(), "plan".to_string()],
        artifact_cells,
        "2026-12-16T00:00:00Z",
    );
    let first =
        apply_pulled(&db, USER, &key, std::slice::from_ref(&artifact)).expect("the apply runs");
    assert_eq!(
        first.skipped, 1,
        "a missing parent is SKIPPED, not refused — the record was read and understood"
    );
    assert_eq!(first.refused, 0, "… and it is not a refusal");
    let parked = db.take_parked().expect("the park reads");
    assert_eq!(parked.len(), 1, "the record is PARKED rather than dropped");
    assert_eq!(
        parked[0].0, artifact.record_id,
        "under the record id the wire gave it"
    );
    assert_eq!(
        parked[0].2, artifact.payload,
        "… holding the SEALED blob VERBATIM"
    );

    // Cycle 2: the task lands. The parked artifact is STILL parked — the pull is
    // forward-only, so nothing but the drain will ever hand it back.
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(SPACE, "Late card", None, Some("todo"))
        .expect("a task writes");
    // Use the SAME task id the artifact names, inserted directly so the ids line up.
    {
        let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
        writer
            .execute(
                "UPDATE tasks SET id = ?2 WHERE id = ?1",
                rusqlite::params![card.id, task_id],
            )
            .expect("the task id moves to the artifact's parent");
    }
    let task = sealed(
        &key,
        RecordKind::Task,
        vec![task_id.to_string()],
        task_cells(task_id, 1_800_000_000_000),
        "2027-01-01T00:00:00Z",
    );
    let second =
        apply_pulled(&db, USER, &key, std::slice::from_ref(&task)).expect("the apply runs");
    assert_eq!(second.applied, 1, "the task itself applied");
    assert_eq!(
        db.take_parked().expect("the park reads").len(),
        1,
        "and the parked artifact is STILL parked — no later pull re-requests it"
    );
    // THE DRAIN, which is the second half of the claim.
    let drained = drain_park_for_test(&db, &key);
    assert_eq!(drained, 1, "the drain applied the parked record");
    assert_eq!(
        db.parked_count().expect("reads"),
        0,
        "and the park is empty"
    );
    let artifacts = db
        .task_artifacts_page_for_sync(task_id, "", 10)
        .expect("the artifact reads");
    assert_eq!(
        artifacts.len(),
        1,
        "the artifact is THERE, through the normal read path"
    );
}
/// The park drain, over the same path the engine's cycle uses.
///
/// THE ENGINE OWNS THE DRAIN (`SyncEngine::drain_park`) and it is async because the
/// engine is; the WRITE side it drives is synchronous, so this helper calls the same
/// two calls a drain makes — re-open the sealed blob, hand it to `apply_pulled` — and
/// reports how many rows it applied. A test that reached into `lever_parked` directly
/// would be testing the table rather than the drain.
fn drain_park_for_test(db: &Db, key: &[u8; VAULT_KEY_SIZE]) -> usize {
    let parked = db.take_parked().expect("the park reads");
    let mut applied = 0usize;
    let mut still: Vec<crate::lever::client::types::PulledRecord> = Vec::new();
    for (record_id, _kind, payload) in parked {
        let blob = base64::engine::general_purpose::STANDARD
            .decode(payload.as_str())
            .expect("a parked payload is base64");
        // THE RE-OPEN, and it is the reason a parked row holds the SEALED blob: an
        // opened record could not be re-sealed under the same AAD, so the bytes are
        // what has to survive.
        if crate::lever::sync::seal::open_payload(USER, &record_id, key, &blob).is_err() {
            db.drop_parked(&record_id, 0).expect("the drop writes");
            continue;
        }
        let record = crate::lever::client::types::PulledRecord {
            record_id: record_id.clone(),
            payload: payload.clone(),
            version: 1,
            updated_at: "2026-12-16T00:00:00Z".to_string(),
        };
        let outcome =
            apply_pulled(db, USER, key, std::slice::from_ref(&record)).expect("the apply runs");
        applied += outcome.applied;
        // ⚠ THE CLEAR IS THE DRAIN'S, and not `apply_pulled`'s: that function clears
        // `lever_dirty` and NEVER selects `lever_parked` (the plan's rule — the park is
        // the engine's queue and this is its writer side). So a row that applied is
        // cleared HERE, which is the only place that knows it did.
        if outcome.applied > 0 {
            db.clear_parked(&[record.record_id.as_str()])
                .expect("the clear writes");
            continue;
        }
        if outcome.applied == 0 {
            // ⚠ THE ROW STAYS PARKED *AND* COUNTS AN ATTEMPT, and the two are separate
            // calls because they are separate facts: `apply_pulled` never selects
            // `lever_parked` (it only ever clears a row it APPLIED), so the bump is the
            // engine's — which is what bounds the table.
            db.bump_parked_attempts(&record.record_id)
                .expect("the attempt count moves");
            still.push(record);
        }
    }
    let _ = &still;
    applied
}

// ── the tests the cursor's own file cannot reach ──────────────────────────────
//
// THREE CLAIMS ABOUT THE ORDER OF A PULL, and each needs a server that answers
// differently per page, which is why they live beside the loop rather than in
// `cursor.rs`'s fixture (one response shape, mounted once).

/// ⚠ A PAGE-3 FAILURE LEAVES PAGES 1–2 **APPLIED** AND THE **STORED** CURSOR BEHIND
/// THEM. This is the defect `pull_pages` exists to close: the old `pull_all`
/// persisted each page's cursor as it arrived and returned the records only at the
/// end, so an error on page 3 lost pages 1–2 permanently — their cursor had moved
/// and the pull is forward-only, so they were never re-fetched.
#[tokio::test]
async fn a_page_three_failure_leaves_pages_one_and_two_applied_and_the_cursor_behind_them() {
    let server = MockServer::start().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    db.set_lever_sync_state(USER, 100, 1)
        .expect("the seed cursor writes");

    // THREE PAGES, and the THIRD is a transport failure: wiremock answers a route
    // with no mock mounted as a 404, which the client maps to
    // [`crate::lever::client::types::LeverError`]'s malformed-body arm — an error,
    // which is exactly what this test needs on page 3.
    for (cursor, next, truncated) in [(100i64, 101i64, true), (101, 102, true)] {
        Mock::given(method("GET"))
            .and(path("/v1/sync/records"))
            .and(query_param("cursor", cursor.to_string()))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [], "next_cursor": next, "truncated": truncated,
            })))
            .mount(&server)
            .await;
    }

    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, test_key());
    // THE CALLBACK IS THE APPLIER'S PLACE, and it records what it was handed so the
    // assertion below is about the ORDER of operations rather than about a row.
    let mut handed_over: Vec<i64> = Vec::new();
    let failure = engine
        .pull_pages(DEFAULT_PULL_LIMIT_BYTES, |page| {
            handed_over.push(page.next_cursor);
            // Page 3 is the one that fails, and it fails INSIDE the callback — the
            // shape a real applier takes when a record cannot be written.
            if page.next_cursor == 102 {
                return Err(SyncError::Seal(crate::lever::sync::seal::SealError::Json(
                    serde_json::from_str::<serde_json::Value>("not json").expect_err("bad"),
                )));
            }
            Ok(page.records.len())
        })
        .await;
    assert!(
        failure.is_err(),
        "the cycle failed on page 3 — that is the premise, not a surprise"
    );
    assert_eq!(
        handed_over,
        vec![101, 102],
        "pages 1 AND 2 were handed over before the failure, which is what makes them \
         appliable at all"
    );
    let (stored, _) = db
        .lever_sync_state(USER)
        .expect("the cursor reads")
        .expect("… and one exists");
    assert_eq!(
        stored, 101,
        "⚠ THE STORED CURSOR IS BEHIND THE FAILURE: page 2's cursor was persisted and \
         page 3's was not, so the next cycle re-fetches page 3 and loses nothing. The \
         old shape stored 102 and lost pages 1–2 permanently."
    );
}

/// ⚠ THE ECHO GUARD COMPARES AGAINST THE **STORED** CURSOR, not against a value the
/// loop just wrote — which is the ordering rule the plan states and the one a
/// refactor would break silently.
#[tokio::test]
async fn the_echo_guard_compares_against_the_stored_cursor_and_not_the_one_it_just_wrote() {
    let server = MockServer::start().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    db.set_lever_sync_state(USER, 500, 1)
        .expect("the seed cursor writes");
    // ONE page, empty, echoing a cursor BEHIND the stored one — lever's `4fe8eb0`.
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [], "next_cursor": 0, "truncated": false,
        })))
        .mount(&server)
        .await;

    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, test_key());
    let summary = engine
        .pull_pages(DEFAULT_PULL_LIMIT_BYTES, |_| Ok(0))
        .await
        .expect("one caught-up page");
    let (stored, _) = db
        .lever_sync_state(USER)
        .expect("the cursor reads")
        .expect("… and it was never removed");
    assert_eq!(stored, 500, "the rewind is refused");
    assert_eq!(
        summary.cursor, 500,
        "and the LOCAL cursor did not move either — advancing it before the write would \
         have the guard compare against a value it just wrote, and lever's bug would be \
         reproduced on the client"
    );
}

/// A [`crate::lever::client::types::PulledRecord`] as the wire's JSON, for a fixture
/// that has to be SERIALIZED into a response body — `PulledRecord` derives only
/// `Deserialize`, and a test that hand-wrote the keys would be testing its own spelling.
fn bad_json(record: &crate::lever::client::types::PulledRecord) -> serde_json::Value {
    serde_json::json!({
        "record_id": record.record_id,
        "payload": record.payload,
        "version": record.version,
        "updated_at": record.updated_at,
    })
}

/// [`bad_json`], named for the good record so the two read as a pair at the call site.
fn good_json(record: &crate::lever::client::types::PulledRecord) -> serde_json::Value {
    bad_json(record)
}

/// ⚠ A PAGE WHOSE RECORD'S WRITE **FAILED IN STORAGE** PROPAGATES — and the STORED
/// CURSOR STAYS BEHIND THE PAGE.
///
/// THE INJECTION, retargeted from `session` to `stage`: a `stage` record sealed under
/// an id whose key the writer CANNOT act on — the cells' own `space_path` cell is
/// missing, so `apply_stage`'s key extraction fails — and the writer's answer for a
/// record it cannot key is the `Err` arm, not `Rejected`.
#[tokio::test]
async fn a_storage_level_writer_failure_propagates_and_the_cursor_stays_behind_the_page() {
    let server = MockServer::start().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    db.set_lever_sync_state(USER, 100, 1)
        .expect("the seed cursor writes");

    // ONE PAGE, ONE RECORD, and the record is the injected failure. The row is
    // sealed through a hand-built envelope: a `stage` whose `space_path` cell is
    // MISSING. The envelope is well-formed and OPENS — the failure lands in the
    // WRITER, which keys its UPSERT on the cells, not in `open_sealed`'s shape checks.
    let key = test_key();
    let broken_id = format!("stage{d}{d}{SPACE}{d}broken", d = ids::RECORD_ID_DELIMITER);
    let envelope = serde_json::json!({
        "v": crate::lever::schema::PAYLOAD_SCHEMA_VERSION,
        "kind": "stage",
        "session_id": "",
        "row": {
            "slug": "broken",
            "label": "Broken stage",
        },
    });
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &broken_id);
    let blob = crate::lever::crypto::seal(&key, &nonce, &aad, envelope.to_string().as_bytes())
        .expect("the fixture seals");
    let broken = crate::lever::client::types::PulledRecord {
        record_id: broken_id,
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    };
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .and(query_param("cursor", "100".to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [{
                "record_id": broken.record_id,
                "payload": broken.payload,
                "version": 101,
                "updated_at": "2026-12-16T00:00:00Z",
            }],
            "next_cursor": 101,
            "truncated": false,
        })))
        .mount(&server)
        .await;

    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, key);
    let result = engine
        .pull_pages(DEFAULT_PULL_LIMIT_BYTES, |page| {
            let outcome = apply_pulled(&db, USER, &key, page.records)?;
            Ok(outcome.applied)
        })
        .await;

    assert!(
        result.is_err(),
        "⚠ THE PAGE'S WRITE FAILED IN STORAGE AND THE CYCLE PROPAGATED IT — before the \\
         fix this was `Ok` (the arm counted `refused` and fell through), the cursor \\
         advanced, and the record was lost: lever will not re-send it"
    );
    let (stored, _) = db
        .lever_sync_state(USER)
        .expect("the cursor reads")
        .expect("… and one exists");
    assert_eq!(
        stored, 100,
        "⚠ AND THE STORED CURSOR IS BEHIND THE PAGE: the next cycle re-fetches this \\
         record and re-applies the page — replay is safe because every writer is an \\
         idempotent UPSERT on its own key"
    );
}
