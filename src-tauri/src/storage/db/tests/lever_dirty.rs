//! The Lever DIRTY SET and PARK's own subject child: the `lever_dirty` and
//! `lever_parked` tables (`db/lever_dirty.rs`, `db/lever_apply.rs`), named for their
//! production siblings by ADR 0113's mirror rule (the rule names the file, not the
//! verb).
//!
//! THREE CLAIMS THIS CHILD EXISTS TO MAKE, and each is a way the queue fails silently:
//!
//! 1. **The spelling.** `kind` is `serde_json::to_string`'s exact output and
//!    `serde_json::from_str::<RecordKind>`'s exact input. A hand-written
//!    `"native-message"` or `"nativeMessage"` STORES and never READS BACK, which in a
//!    durable queue is a row that never drains — so the refusal is pinned here, on both
//!    spellings the plan names.
//! 2. **The order.** `take_dirty` is `marked_at ASC, record_id ASC`, and the pin is a
//!    queue that would STARVE without it: rows marked in one millisecond apart come
//!    back in mark order, and a burst inside one millisecond comes back in a TOTAL
//!    order rather than whichever the planner reached.
//! 3. **The durability.** A mark survives a re-open, and a clear that is never called
//!    leaves the row — the direction the whole queue errs in, because `record_id` is
//!    lever's primary key and a re-push replaces the record rather than duplicating it.

use crate::lever::schema::RecordKind;
use crate::storage::db::*;

/// A fresh database in the ambient temp dir, the shape `tests/lever_sync.rs` uses.
fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-lever-dirty-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

/// `lever_dirty` and `lever_parked` arrive from `SCHEMA`, carry no `gate` entry, and
/// survive a re-open with their rows untouched.
///
/// THE GATE BAN IS PINNED HERE AND NOT ONLY IN `tests/open.rs`, for the reason
/// `lever_sync.rs`'s own test gives: that file's pin names its tables in a
/// HAND-MAINTAINED list, so a table added after it passes every assertion there while
/// `SCHEMA` grows a SECOND `CREATE TABLE` for the same name — which `execute_batch`
/// turns into a hard open failure on every existing database.
#[test]
fn the_lever_queue_tables_ride_the_schema_batch_once_and_name_no_gate() {
    let source: &str = include_str!("../mod.rs");
    for statement in [
        "CREATE TABLE IF NOT EXISTS lever_dirty",
        "CREATE TABLE IF NOT EXISTS lever_parked",
    ] {
        assert_eq!(
            source.matches(statement).count(),
            1,
            "`{statement}` must appear EXACTLY ONCE in this file — a second copy is a \
             `CREATE TABLE … already exists` on the next open of every existing database, \
             because `SCHEMA` runs as ONE `execute_batch`"
        );
        let gated = format!(
            "gate(&mut conn, \"{}\"",
            &statement["CREATE TABLE IF NOT EXISTS ".len()..]
        );
        assert_eq!(
            source.matches(&gated).count(),
            0,
            "`{gated}` — a NEW TABLE is not a new COLUMN, so it must not appear in a \
             `gate(` call: `gate` is a factory for a COLUMN on a table an existing \
             database already holds, and `IF NOT EXISTS` already covers the re-open"
        );
    }

    let (dir, db) = fresh();
    let record = crate::storage::db::task_record_id("/space/one", "tsk_one")
        .expect("a task row has a record id");
    db.mark_dirty(&LeverMarker::of(&record, RecordKind::Task))
        .expect("a mark writes");
    db.park(
        &record,
        RecordKind::Task,
        "cGfzdGhs",
        "a parked row for the re-open",
    )
    .expect("a park writes");
    let path = dir.join("t.db");
    drop(db);

    let reopened = Db::open(&path).expect("a re-open of the same file succeeds");
    let taken = reopened.take_dirty(10).expect("the queue reads");
    assert_eq!(
        taken,
        vec![(record.clone(), RecordKind::Task)],
        "the dirty row survives the re-open with its kind intact"
    );
    let parked = reopened.take_parked().expect("the park reads");
    assert_eq!(parked.len(), 1, "the parked row survives the re-open");
    assert_eq!(parked[0].0, record);
    assert_eq!(
        reopened.parked_count().expect("the count reads"),
        1,
        "and the park holds exactly the one row"
    );
}

/// `mark` → `take` → `clear` round-trips, and the `kind` comes back as the kind that
/// went in — for ALL SIX spellings, because the six are the six a hand-written matcher
/// gets wrong.
#[test]
fn mark_take_clear_round_trips_every_kind() {
    let (_dir, db) = fresh();
    let kinds = [
        RecordKind::Session,
        RecordKind::Message,
        RecordKind::NativeMessage,
        RecordKind::Task,
        RecordKind::TaskArtifact,
        RecordKind::Stage,
    ];
    let marked: Vec<(String, RecordKind)> = kinds
        .iter()
        .enumerate()
        .map(|(index, kind)| {
            let record = format!("record-{index}");
            db.mark_dirty(&LeverMarker::of(&record, *kind))
                .expect("a mark writes");
            (record, *kind)
        })
        .collect();

    let taken = db.take_dirty(10).expect("the queue reads");
    assert_eq!(
        taken.len(),
        marked.len(),
        "every mark came back — the queue is not lossy"
    );
    for (record, kind) in &marked {
        let found = taken
            .iter()
            .find(|(taken_id, _)| taken_id == record)
            .unwrap_or_else(|| panic!("{record} is missing from the queue"));
        assert_eq!(&found.1, kind, "the kind round-trips through serde");
    }

    let ids: Vec<&str> = marked.iter().map(|(record, _)| record.as_str()).collect();
    db.clear_dirty(&ids).expect("the clear writes");
    assert!(
        db.take_dirty(10).expect("the queue reads").is_empty(),
        "a cleared queue is empty"
    );
}

/// ⚠ THE SPELLING REFUSAL, on both forms the plan names: a hyphen and a camelCase.
///
/// A row holding either stores perfectly well — `kind` is `TEXT NOT NULL` with no
/// `CHECK` — and fails to read back, so `take_dirty` REFUSES LOUDLY rather than
/// defaulting. Defaulting would be the worse failure by far: a default kind writes the
/// row into the WRONG corpus table, which is data loss with a green test suite.
#[test]
fn the_kind_spelling_refuses_a_hyphen_and_a_camel_case() {
    let (_dir, db) = fresh();
    let path = db.path();
    for bad in [
        "\"native-message\"",
        "\"nativeMessage\"",
        "\"Task\"",
        "\"task-artifact\"",
    ] {
        // A row whose `kind` is a spelling no reader accepts. It STORES — `kind` is
        // `TEXT NOT NULL` with no `CHECK` — and that is exactly the danger: the queue
        // holds a row it can never drain.
        {
            let writer = rusqlite::Connection::open(path).expect("an independent connection");
            writer
                .execute(
                    "INSERT INTO lever_dirty (record_id, kind, marked_at) VALUES (?1, ?2, 1) \
                     ON CONFLICT(record_id) DO UPDATE SET kind = excluded.kind",
                    rusqlite::params!["bad-spelling", bad],
                )
                .expect("a badly-spelled row stores");
        }
        let error = db
            .take_dirty(10)
            .expect_err("a badly-spelled kind is REFUSED, not defaulted");
        let sentence = error.to_string();
        assert!(
            sentence.contains(bad.trim_matches('"')),
            "the refusal NAMES the spelling that failed, because the spelling IS the \
             diagnosis — got: {sentence}"
        );
        {
            let writer = rusqlite::Connection::open(path).expect("an independent connection");
            writer
                .execute(
                    "DELETE FROM lever_dirty WHERE record_id = 'bad-spelling'",
                    [],
                )
                .expect("the fixture row is removed");
        }
    }
}

/// ⚠ THE ORDER IS `marked_at ASC, record_id ASC`, and the pin is a queue that would
/// STARVE without it: an older mark is taken first, and a burst stamped inside one
/// millisecond comes back in a TOTAL order.
#[test]
fn take_dirty_takes_the_oldest_mark_first_and_breaks_ties_by_record_id() {
    let (_dir, db) = fresh();
    // Three marks, written in an order the QUEUE must not follow: the middle one is
    // stamped first, the last one second, and the first one third — so a `take_dirty`
    // that returned insertion order would return them wrong.
    let late = crate::storage::db::task_record_id("/space/one", "tsk_late").expect("an id");
    let early = crate::storage::db::task_record_id("/space/one", "tsk_early").expect("an id");
    db.mark_dirty(&LeverMarker::of(&late, RecordKind::Task))
        .expect("a mark writes");
    std::thread::sleep(std::time::Duration::from_millis(3));
    db.mark_dirty(&LeverMarker::of(&early, RecordKind::Task))
        .expect("a mark writes");

    let taken = db.take_dirty(10).expect("the queue reads");
    assert_eq!(
        taken.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        vec![late.as_str(), early.as_str()],
        "the OLDEST mark is taken first — with no order, a row marked at position N is \
         never taken because 1..N-1 refill under churn and the queue starves"
    );

    // THE TIE-BREAK: many rows stamped inside one millisecond, read in an order that is
    // total rather than whichever the planner reached.
    let (_dir2, db2) = fresh();
    for index in 0..8 {
        let record = format!("burst-{index}");
        db2.mark_dirty(&LeverMarker::of(&record, RecordKind::Task))
            .expect("a mark writes");
    }
    let taken = db2.take_dirty(10).expect("the queue reads");
    let mut sorted = taken.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
    sorted.sort();
    let got = taken.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
    assert_eq!(
        got, sorted,
        "a burst inside one millisecond comes back in `record_id` order — the tie-break \
         is what makes the order TOTAL"
    );
}

/// A `clear_dirty` that is never called leaves the row, and a clear of an EMPTY list is
/// a no-op rather than an error — `IN ()` is not valid SQLite and a caught-up cycle is
/// the common case.
#[test]
fn an_uncleared_row_stays_and_an_empty_clear_is_a_no_op() {
    let (_dir, db) = fresh();
    let record = crate::storage::db::task_record_id("/space/one", "tsk_kept").expect("an id");
    db.mark_dirty(&LeverMarker::of(&record, RecordKind::Task))
        .expect("a mark writes");
    db.clear_dirty(&[])
        .expect("an empty clear is a no-op, not `IN ()`");
    assert_eq!(
        db.take_dirty(10).expect("the queue reads").len(),
        1,
        "a queue nobody cleared still holds its row — the cheap direction, because \
         record_id is lever's primary key and a re-push replaces the record"
    );
}
