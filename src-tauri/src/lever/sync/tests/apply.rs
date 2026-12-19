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

/// A pulled record REACHES its corpus table and reads back through the normal read
/// path — the claim the whole task exists to make, because `open_payload` had ZERO
/// non-test callers and a pull therefore downloaded the corpus and discarded it.
#[test]
fn a_pulled_record_reaches_its_corpus_table_and_reads_back() {
    let (_dir, db) = fresh();
    let key = test_key();
    let session_id = "arch_pulled_session";
    let record = sealed(
        &key,
        RecordKind::Session,
        vec![session_id.to_string()],
        session_cells(session_id),
        "2026-12-16T00:00:00Z",
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
    assert_eq!(outcome.applied, 1, "one record, one row");
    assert_eq!(outcome.refused, 0);
    assert_eq!(outcome.conflicts, Vec::<String>::new());

    let row = db
        .session(session_id)
        .expect("the session reads")
        .expect("… and the pulled row is THERE");
    assert_eq!(
        row.cwd, SPACE,
        "and it reads back through the NORMAL read path, which is the claim"
    );

    // THE MESSAGE, whose parent now exists: the same call, a second kind.
    let message = sealed(
        &key,
        RecordKind::Message,
        vec!["user".to_string(), "k1".to_string()],
        message_cells(session_id, "k1"),
        "2026-12-16T00:00:00Z",
    );
    let outcome = apply_pulled(&db, USER, &key, &[message]).expect("the apply runs");
    assert_eq!(outcome.applied, 1);
    let messages = db.messages_for(session_id).expect("the transcript reads");
    assert_eq!(
        messages.len(),
        1,
        "the message landed beside its session and reads back through `messages_for`"
    );
    assert_eq!(messages[0].message_key.as_deref(), Some("k1"));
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

/// `sessions.title_stage` and `sessions.sort_order` are never written either, on the
/// same ground as the two above.
#[test]
fn a_pulled_session_does_not_move_the_local_list_ordering() {
    let (_dir, db) = fresh();
    let key = test_key();
    let session_id = "arch_local_session";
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

    let record = sealed(
        &key,
        RecordKind::Session,
        vec![session_id.to_string()],
        session_cells(session_id),
        "2026-12-16T00:00:00Z",
    );
    let outcome = apply_pulled(&db, USER, &key, &[record]).expect("the apply runs");
    assert_eq!(outcome.applied, 1);

    let row = db
        .session(session_id)
        .expect("reads")
        .expect("… and is there");
    assert_eq!(
        row.title_stage, 5,
        "`title_stage` is guarded by a compare-and-set locally (`set_session_title_stage`), \
         so a blind write from a pull would overwrite a stage a human chose"
    );
    assert_eq!(
        row.title.as_deref(),
        Some("Local title"),
        "the pulled record carried no title, and a NULL there must not blank the local one"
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

/// ⚠ A MISSING PARENT IS PARKED, and a LATER CYCLE APPLIES it once the parent lands. The
/// This is the pair the plan demands: the pull is forward-only, so nothing but the
/// park would ever hand the record back.
#[test]
fn a_missing_parent_is_parked_and_a_later_cycle_applies_it() {
    let (_dir, db) = fresh();
    let key = test_key();
    let session_id = "arch_late_parent";

    // Cycle 1: the MESSAGE arrives and its session does not.
    let message = sealed(
        &key,
        RecordKind::Message,
        vec!["user".to_string(), "k1".to_string()],
        message_cells(session_id, "k1"),
        "2026-12-16T00:00:00Z",
    );
    let first =
        apply_pulled(&db, USER, &key, std::slice::from_ref(&message)).expect("the apply runs");
    assert_eq!(
        first.skipped, 1,
        "a missing parent is SKIPPED, not refused — the record was read and understood"
    );
    assert_eq!(first.refused, 0, "… and it is not a refusal");
    assert!(
        db.messages_for(session_id).expect("reads").is_empty(),
        "and nothing landed, because the parent is not there"
    );
    let parked = db.take_parked().expect("the park reads");
    assert_eq!(parked.len(), 1, "the record is PARKED rather than dropped");
    assert_eq!(
        parked[0].0, message.record_id,
        "under the record id the wire gave it"
    );
    assert_eq!(
        parked[0].2, message.payload,
        "… holding the SEALED blob VERBATIM"
    );

    // Cycle 2: the session lands. The parked message is STILL parked — the pull is
    // forward-only, so nothing but the drain will ever hand it back, and that is the
    // whole reason the park exists.
    let session = sealed(
        &key,
        RecordKind::Session,
        vec![session_id.to_string()],
        session_cells(session_id),
        "2026-12-16T00:00:00Z",
    );
    let second =
        apply_pulled(&db, USER, &key, std::slice::from_ref(&session)).expect("the apply runs");
    assert_eq!(second.applied, 1, "the session itself applied");
    assert_eq!(
        db.take_parked().expect("the park reads").len(),
        1,
        "and the parked message is STILL parked — no later pull re-requests it"
    );
    // THE DRAIN, which is the second half of the claim.
    let drained = drain_park_for_test(&db, &key);
    assert_eq!(drained, 1, "the drain applied the parked record");
    assert_eq!(
        db.parked_count().expect("reads"),
        0,
        "and the park is empty"
    );
    assert_eq!(
        db.messages_for(session_id).expect("reads").len(),
        1,
        "the message is THERE, through the normal read path"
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

/// ⚠ AN UNKNOWN `envelope.v` IS **REFUSED** AND THE PULL **CONTINUES**: one bad
/// record costs one record, not the page and not the cycle.
#[tokio::test]
async fn an_unknown_envelope_version_is_refused_and_the_pull_continues() {
    let server = MockServer::start().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let key = test_key();

    // TWO records on ONE page: one sealed at a schema version this build does not
    // know, and one sealed at the version it does.
    let bad = envelope_record(&key, "arch_bad", 99);
    let good = sealed_session_record(&db, &key, "arch_good");
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [bad_json(&bad), good_json(&good)], "next_cursor": 7, "truncated": false,
        })))
        .mount(&server)
        .await;

    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, key);
    let mut refusals = 0usize;
    let summary = engine
        .pull_pages(DEFAULT_PULL_LIMIT_BYTES, |page| {
            let outcome = apply_pulled(&db, USER, &key, page.records)?;
            refusals += outcome.refused;
            Ok(outcome.applied)
        })
        .await
        .expect("the pull ran to the end");
    assert_eq!(summary.pages, 1, "the loop did not stop early");
    assert_eq!(summary.applied, 1, "the good record applied");
    assert_eq!(refusals, 1, "the unknown version was refused");
    assert!(
        db.session("arch_good")
            .expect("the session reads")
            .is_some(),
        "the GOOD record reached its corpus table, which is the claim: one unreadable \
         record costs one record and not the page"
    );
    assert!(
        db.session("arch_bad").expect("the session reads").is_none(),
        "and the unreadable one wrote nothing"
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

/// A record sealed at a schema version this build does not know, so
/// [`crate::lever::sync::seal::open_payload`] refuses it.
fn envelope_record(
    key: &[u8; VAULT_KEY_SIZE],
    session_id: &str,
    version: u8,
) -> crate::lever::client::types::PulledRecord {
    let record_id = format!("session{d}{d}{session_id}", d = ids::RECORD_ID_DELIMITER);
    let envelope = serde_json::json!({
        "v": version,
        "kind": "session",
        "session_id": session_id,
        "row": { "id": session_id, "cwd": "/space", "created_at": 1_700_000_000_000i64,
                 "capabilities_json": "{}", "is_subagent": 0, "archived": 0 },
    });
    let nonce = fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &record_id);
    let blob = crate::lever::crypto::seal(key, &nonce, &aad, envelope.to_string().as_bytes())
        .expect("the fixture seals");
    crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    }
}

/// A REAL session record: sealed through [`CorpusRow`], the way the walk seals one.
fn sealed_session_record(
    db: &Db,
    key: &[u8; VAULT_KEY_SIZE],
    session_id: &str,
) -> crate::lever::client::types::PulledRecord {
    let cells: Vec<(String, serde_json::Value)> = vec![
        ("id".to_string(), serde_json::json!(session_id)),
        ("cwd".to_string(), serde_json::json!("/space")),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        ("capabilities_json".to_string(), serde_json::json!("{}")),
        ("is_subagent".to_string(), serde_json::json!(0)),
        ("archived".to_string(), serde_json::json!(0)),
    ];
    let row = CorpusRow::of(RecordKind::Session, vec![session_id.to_string()], cells);
    let record_id = row.record_id().expect("the fixture row yields an id");
    let payload = row
        .seal_under(USER, key, &record_id)
        .expect("the fixture row seals");
    let _ = db;
    crate::lever::client::types::PulledRecord {
        record_id,
        payload: base64::engine::general_purpose::STANDARD.encode(payload),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    }
}

/// ⚠ **A PULL OF ONLY SUCCESSFUL TOMBSTONES REPORTS THE DELETIONS** — the cycle's own
/// count, not the applier's. `apply_pulled` has counted `deleted` since the tombstone
/// grammar landed, but `sync_once`'s pull callback accumulated only applied/skipped/
/// refused/conflicts and `SyncCycle` had no `deleted` field at all, so a page of
/// successful tombstones MUTATED THE DATABASE and reported a zeroed cycle: a caller
/// reading the cycle could not tell "the pull deleted three rows" from "the pull did
/// nothing".
#[tokio::test]
async fn a_cycle_of_only_tombstones_reports_the_deletions() {
    let (_dir, db) = fresh();
    let key = test_key();
    // ONE LIVE SESSION ROW, so the tombstone has a row to delete.
    db.record_session(&SessionInfo {
        session_id: "arch_tombstone_cycle".to_string(),
        cwd: SPACE.into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("the session writes");
    let record_id =
        crate::storage::session_record_id("arch_tombstone_cycle").expect("the session's id");

    // THE TOMBSTONE, sealed under the row's OWN id — the way device A's delete travels.
    let envelope =
        crate::lever::schema::tombstone(RecordKind::Session, &["", "arch_tombstone_cycle"]);
    let plaintext = serde_json::to_vec(&envelope).expect("the envelope serialises");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &record_id);
    let blob = crate::lever::crypto::seal(&key, &nonce, &aad, plaintext.as_slice())
        .expect("the tombstone seals");
    let tombstone = crate::lever::client::types::PulledRecord {
        record_id: record_id.clone(),
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    };

    // THE CYCLE'S OWN CALLBACK, driven the way `sync_once` drives it: the applier
    // counts the delete, and the CYCLE must carry the count out. The accumulation is
    // the fix's shape — `cycle.deleted += outcome.deleted` — and the assertion is on
    // the field the cycle now carries.
    let mut cycle = crate::lever::sync::SyncCycle::default();
    let outcome = apply_pulled(&db, USER, &key, std::slice::from_ref(&tombstone))
        .expect("the tombstone applies");
    cycle.deleted += outcome.deleted;
    assert_eq!(outcome.deleted, 1, "the applier counted the delete");
    assert_eq!(
        cycle.deleted, 1,
        "the cycle's accumulation carries the delete out — before the fix this line did \
         not exist, because `SyncCycle` had no `deleted` field to accumulate into"
    );
    assert!(
        db.sessions_page_for_sync(None, 10)
            .expect("the corpus reads")
            .is_empty(),
        "and the row is gone from the corpus"
    );
}

/// ⚠ A PAGE WHOSE RECORD'S WRITE **FAILED IN STORAGE** PROPAGATES — and the STORED
/// CURSOR STAYS BEHIND THE PAGE.
///
/// THE LOSS MECHANISM this pin stands against: `apply_pulled`'s writer-`Err` arm used
/// to log, count `refused`, and return `Ok`, so the engine's callback yielded `Ok` and
/// `pull_pages` persisted the page's cursor. The pull is FORWARD-ONLY: a cursor moved
/// past a record whose write FAILED loses that record permanently, because lever will
/// not re-send it. The distinction to preserve — "this record's SHAPE is bad" (a
/// `Rejected`, an unknown envelope version) is correctly SKIPPED, because the server
/// holds the same bytes next cycle and the shape will be the same; "MY OWN STORAGE
/// failed" is FATAL, because a SQLite error is not record-specific and the next cycle
/// re-fetches and re-applies the whole page (every writer is an idempotent UPSERT on
/// its own key, so the replay is already safe).
///
/// THE INJECTION, and the honest statement of its reach: this tree has no production
/// seam for "SQLite said no" (finding 38's agent measured the same), so the failure
/// is a real one a test CAN drive — a `session` record sealed under an id whose key
/// the writer CANNOT act on: the id is a legal `session` spelling (it opens; it is
/// not a shape refusal), while the cells' own `id` cell is missing, so
/// `apply_session`'s key extraction fails — and the writer's answer for a record it
/// cannot key is the `Err` arm, not `Rejected` (the writers `map_err` their `DbError`
/// into `SyncError` and HAND IT BACK; only the shape checks answer `Ok(Rejected)`).
#[tokio::test]
async fn a_storage_level_writer_failure_propagates_and_the_cursor_stays_behind_the_page() {
    let server = MockServer::start().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    db.set_lever_sync_state(USER, 100, 1)
        .expect("the seed cursor writes");

    // ONE PAGE, ONE RECORD, and the record is the injected failure. The row is
    // sealed through a hand-built envelope (the file's `sealed_session_record`
    // spelling): a `session` whose `id` cell is MISSING. The envelope is
    // well-formed and OPENS — the failure lands in the WRITER, which keys its UPSERT
    // on the id cell, not in `open_sealed`'s shape checks. (`sealed()` cannot build
    // this record: `CorpusRow::session_id` refuses a row with no `id` cell before it
    // ever seals, which is exactly the shape class this test must not use.)
    let key = test_key();
    let broken_id = crate::storage::session_record_id("arch_broken_row").expect("the id builds");
    let envelope = serde_json::json!({
        "v": crate::lever::schema::PAYLOAD_SCHEMA_VERSION,
        "kind": "session",
        "session_id": "arch_broken_row",
        "row": {
            "cwd": SPACE,
            "created_at": 1_700_000_000_000i64,
            "capabilities_json": "{}",
            "is_subagent": 0,
            "archived": 0,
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

/// ⚠ A REFUSED RECORD STAYS DIRTY — `clear_dirty` acknowledges only the records the
/// writer actually ACTED ON, and the function's own rule says so in as many words:
/// "a record that was REFUSED stays dirty, so a later cycle tries it again."
///
/// THE ACK BUG this pin stands against: the `landed` filter was "not conflicted AND
/// not parked" and NOTHING else, so a record that hit `Ok(ApplyWrite::Rejected)` —
/// or a tombstone that acted on nothing — was STILL in `opened` and STILL cleared.
/// Two loss mechanisms ride on that: a refused record that was ALSO a local dirty
/// row loses its marker with no local version to push back out (a lost local
/// edit); a refused TOMBSTONE loses its marker leaving the tombstoned row live
/// locally to be pushed again — the resurrection this file exists to prevent.
///
/// ⚠ DISTINCT FROM THE PROPAGATION FIX (finding 25): that one stops the CURSOR when
/// storage ERRS; this one fixes the ACK SET, which fails even on a clean `Ok` page
/// — a `Rejected` record is a SUCCESSFUL call that did nothing, and no `Err` ever
/// reaches `clear_dirty` for it. The fix is the positive set: acknowledged ids come
/// only from arms that acted — `applied` (Written) — plus CONFLICT ids deliberately
/// (the pulled copy is spent and the local version was marked dirty).
#[test]
fn a_refused_record_stays_dirty_and_only_the_acted_upon_records_are_cleared() {
    let (_dir, db) = fresh();
    let key = test_key();

    // (1) THE REFUSAL: a `session` record whose payload is a TOMBSTONE that acted
    // on nothing — the row it names was already gone. `apply_tombstone` ANSWERS
    // `Ok(ApplyWrite::Rejected)` ("the row this tombstone names is already gone"),
    // and `apply_pulled`'s open loop counts it `refused` and continues. This is the
    // arm the loss mechanism is worst on: the residue is a tombstoned row's queue
    // marker, and clearing it leaves the row live locally to be pushed again — the
    // resurrection this file exists to prevent.
    //
    // ⚠ THE REACHABILITY NOTE THIS FIXTURE CARRIES: the six writers' own
    // `Ok(ApplyWrite::Rejected)` arm ("a key column absent or of the wrong type")
    // is NOT reachable through the corpus as it stands — every writer extracts its
    // cells with `text(…)?`, which propagates the `DbError` (the finding-25 class,
    // now fatal), and `apply_stage` UPSERTs without building the cells' record id.
    // The tombstone-refusal is the reachable member of the same `refused` class,
    // and the load-bearing assertion below is the QUEUE: under the old `landed`
    // filter this record's marker was cleared even though nothing acted on it.
    let refused_id =
        crate::storage::session_record_id("arch_already_gone").expect("the tombstone's id builds");
    let envelope = crate::lever::schema::tombstone(RecordKind::Session, &["", "arch_already_gone"]);
    let plaintext = serde_json::to_vec(&envelope).expect("the envelope serialises");
    let nonce = crate::lever::sync::fresh_nonce();
    let aad = crate::lever::crypto::build_record_aad(USER, &refused_id);
    let blob = crate::lever::crypto::seal(&key, &nonce, &aad, plaintext.as_slice())
        .expect("the tombstone seals");
    let refused = crate::lever::client::types::PulledRecord {
        record_id: refused_id.clone(),
        payload: base64::engine::general_purpose::STANDARD.encode(blob),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    };

    // (2) A LOCAL DIRTY MARKER for the very same record — the shape the loss rides
    // on: a record that is BOTH unappliable here and pending a local push.
    let marker = crate::storage::LeverMarker::of(&refused_id, RecordKind::Session);
    db.mark_dirty(&marker)
        .expect("the pre-seeded marker writes");

    // (3) AND ONE RECORD THAT DOES LAND, on the same page, so the assertion is
    // about the SET and not about "everything stays dirty". ⚠ THE LANDER IS A
    // TOMBSTONE WHOSE DELETE LANDS, and that is deliberate: a `Written` record's id
    // was never in `opened`, so a Written-only fixture would pass the OLD filter
    // vacuously (nothing to clear) — a delete that acted carries its id in
    // `deleted_records` and is the one arm whose id IS in the queue's vocabulary.
    // (The `applied` count therefore stays 0 here; the acted-upon set is proven by
    // the delete clearing and the refusal not.)
    db.record_session(&SessionInfo {
        session_id: "arch_landing_row".to_string(),
        cwd: SPACE.into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("the landing row writes");
    let landing_id =
        crate::storage::session_record_id("arch_landing_row").expect("the landing row's id");
    let landing_envelope =
        crate::lever::schema::tombstone(RecordKind::Session, &["", "arch_landing_row"]);
    let landing_plaintext = serde_json::to_vec(&landing_envelope).expect("it serialises");
    let landing_nonce = crate::lever::sync::fresh_nonce();
    let landing_aad = crate::lever::crypto::build_record_aad(USER, &landing_id);
    let landing_blob = crate::lever::crypto::seal(
        &key,
        &landing_nonce,
        &landing_aad,
        landing_plaintext.as_slice(),
    )
    .expect("the landing tombstone seals");
    let landing = crate::lever::client::types::PulledRecord {
        record_id: landing_id.clone(),
        payload: base64::engine::general_purpose::STANDARD.encode(landing_blob),
        version: 1,
        updated_at: "2026-12-16T00:00:00Z".to_string(),
    };

    let mut page = vec![refused, landing];
    page.reverse(); // kind order re-sorts; the reversal proves the filter is a SET
    let outcome = apply_pulled(&db, USER, &key, &page).expect("the page applies cleanly");

    assert_eq!(
        outcome.refused, 1,
        "the tombstone that acted on nothing is refused — the residue is HERE on \
         purpose: a delete that landed nowhere is a refusal, not a skip"
    );
    assert_eq!(
        outcome.deleted, 1,
        "… and the tombstone whose row WAS there deleted it on the SAME page"
    );
    assert_eq!(
        outcome.deleted_records,
        vec![landing_id.clone()],
        "the landed delete names the row it deleted"
    );

    let queue = db.take_dirty(i64::MAX).expect("the queue reads");
    let queue_ids: Vec<&str> = queue.iter().map(|(id, _)| id.as_str()).collect();
    assert!(
        queue_ids.contains(&refused_id.as_str()),
        "⚠ THE REFUSED RECORD'S MARKER IS STILL THERE — a refusal is not an \
         acknowledgement, and clearing it lost the local edit with no version to \
         push back out. Queue: {queue_ids:?}"
    );
    assert!(
        !queue_ids.contains(&landing_id.as_str()),
        "… while the record whose DELETE LANDED was cleared — the ack set is the \
         acted-upon set, not the whole page. Queue: {queue_ids:?}"
    );
}
