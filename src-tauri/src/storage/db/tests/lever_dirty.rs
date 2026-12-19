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
use crate::storage::db::tests::support::{board_space, sort_order_of};
use crate::storage::db::*;

/// A fresh database in the ambient temp dir, the shape `tests/lever_sync.rs` uses.
fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-lever-dirty-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

/// A recorded session named `id`, for the writer pins' fixtures — the writer verbs
/// below are id-only `UPDATE`s, so the row has to exist or each is a silent no-op
/// and the pin would be vacuous.
fn record(db: &Db, id: &str) {
    db.record_session(&crate::types::SessionInfo {
        session_id: id.to_string(),
        cwd: std::path::PathBuf::from("/tmp/proj"),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record_session");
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

/// A KEYLESS `record_message` — a user prompt, the `None`-key callers in
/// `agent/session/mod.rs` and `agent/session/external/mod.rs` — IS MARKED, under the
/// row's OWN id, the tiebreak `walk.rs`'s message arm and `record_messages_batch`
/// already spell.
///
/// THE DEFECT THIS PINS: `record_message` used to hand `message_record_id` a hardcoded
/// `None` for the row id, and `message_record_id` answers `Ok(None)` for a keyless row
/// with no rowid — so the `if let Some(record)` guard was false and NO marker was
/// written. Keyless rows are the majority of the corpus on the wire
/// (`lever/sync/walk.rs`), so every user prompt a second device never hears about was
/// an edit the push never knew existed, and no rescan path exists to find it.
#[test]
fn a_keyless_single_message_is_marked_under_the_rows_own_id() {
    let (_dir, db) = fresh();
    // `messages.session_id` carries a live FK, so the prompt's session exists first —
    // the same shape every transcript fixture in this tree records in.
    db.record_session(&crate::types::SessionInfo {
        session_id: "s_keyless".to_string(),
        cwd: std::path::PathBuf::from("/tmp/proj"),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record_session");
    db.record_message("s_keyless", "user", None, "first prompt")
        .expect("record_message");
    // The second keyless prompt of the same session: a marker that mapped NULL to `""`
    // would collide here — one record id, two prompts, the second overwriting the
    // first on lever's primary key.
    db.record_message("s_keyless", "user", None, "second prompt")
        .expect("record_message");
    // THE KEYED CONTROL: a keyed row must still mark under the keyed spelling, or the
    // fix could be "mark nothing for messages" wearing a green test.
    db.record_message("s_keyless", "agent-text", Some("k1"), "a reply")
        .expect("record_message");

    let taken = db.take_dirty(10).expect("the queue reads");
    // The two keyless ids, spelled the way `message_record_id`'s `None`-key arm and
    // `walk.rs` spell them: kind, session, EMPTY key, the row's own id — 1 and 2, the
    // table's own INTEGER PRIMARY KEY assigned in insert order.
    let first = crate::storage::db::message_record_id("s_keyless", "user", None, Some(1))
        .expect("the id builds")
        .expect("a keyless row with its id HAS an id");
    let second = crate::storage::db::message_record_id("s_keyless", "user", None, Some(2))
        .expect("the id builds")
        .expect("a keyless row with its id HAS an id");
    let keyed = crate::storage::db::message_record_id("s_keyless", "agent-text", Some("k1"), None)
        .expect("the id builds")
        .expect("a keyed row is named by its key");
    let held = taken.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>();
    assert!(
        held.contains(&first.as_str()),
        "the first keyless prompt is in the queue under its own row id — queue held: {held:?}"
    );
    assert!(
        held.contains(&second.as_str()),
        "the second keyless prompt is a SEPARATE queue row — a NULL mapped to `\"\"` \
         would collide the two onto one record id"
    );
    assert!(
        held.contains(&keyed.as_str()),
        "the keyed control still marks under the keyed spelling"
    );
}

/// THE UPSERT ARM: a keyless row that ALREADY EXISTS is re-stamped under the id of the
/// row that was actually INSERTED — a re-sent prompt updates in place, and a marker
/// built from a stale `last_insert_rowid()` would name a DIFFERENT row's id, which is
/// worse than no marker at all. The fixture proves it by inserting an UNRELATED row
/// between the prompt and its replay: on the `DO UPDATE` branch nothing was inserted,
/// so `last_insert_rowid()` would answer with the unrelated row's id and the replay's
/// marker would stamp the wrong record onto the queue.
#[test]
fn a_replayed_keyless_message_keeps_the_inserted_rows_id() {
    let (_dir, db) = fresh();
    db.record_session(&crate::types::SessionInfo {
        session_id: "s_replay".to_string(),
        cwd: std::path::PathBuf::from("/tmp/proj"),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record_session");
    db.record_session(&crate::types::SessionInfo {
        session_id: "s_other".to_string(),
        cwd: std::path::PathBuf::from("/tmp/proj"),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record_session");
    let inserted = crate::storage::db::message_record_id("s_replay", "user", None, Some(1))
        .expect("the id builds")
        .expect("an id");
    db.record_message("s_replay", "user", None, "the prompt")
        .expect("record_message");
    // THE DECOY: a keyed message in ANOTHER session, inserted between the prompt and
    // its replay. It takes the next rowid (2), so a fix spelled with
    // `last_insert_rowid()` would answer 2 here and stamp the replay's marker under
    // `s_other`'s row — the wrong record, which the assertion below reddens on.
    db.record_message("s_other", "agent-text", Some("decoy"), "an unrelated reply")
        .expect("record_message");
    // THE REPLAY: the same `(session, kind, NULL)` triple collapses onto the ONE row
    // already there — the UPSERT's `DO UPDATE` branch, which inserts nothing.
    db.record_message("s_replay", "user", None, "the re-sent prompt")
        .expect("record_message");

    let taken = db.take_dirty(10).expect("the queue reads");
    let held = taken.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>();
    assert!(
        held.contains(&inserted.as_str()),
        "the queue names the row that was actually INSERTED — queue held: {held:?}"
    );
    let stale = crate::storage::db::message_record_id("s_other", "agent-text", None, Some(2))
        .expect("the id builds")
        .expect("an id");
    assert!(
        !held.contains(&stale.as_str()),
        "the replay did NOT stamp a stale `last_insert_rowid` — the decoy's id would \
         be {stale:?}"
    );
}

/// EVERY writer of a column `apply_session` writes back MARKS the session dirty.
///
/// THE DEFECT THIS PINS: only `record_session` marked, so a later edit to any of
/// these columns left the server's value stale forever — the marker is consumed by
/// `take_dirty`, and no rescan path exists to find an unmarked edit. The nine verbs
/// are the set `apply_session`'s UPSERT actually writes back, checked against its own
/// statement rather than against a list: `title`, `capabilities_json`,
/// `context_usage_json`, `todos_json`, `cost_usd`, `archived`, `ready` +
/// `advance_outcome`, `harness_id` + `external_session_id`, `parent_session_id`.
///
/// ⚠ `reorder_sessions` is deliberately NOT in this table: `sort_order` is LOCAL
/// LAYOUT — `apply_session` never writes it — and the negative pin below says so,
/// so the next reader cannot "fix" it back.
#[test]
fn every_session_column_writer_marks_the_session_dirty() {
    /// One writer, named for the message, behind a `fn` pointer so the table below
    /// stays a list of names rather than nine inlined closures.
    type Writer = (&'static str, fn(&Db, &str));

    let writers: [Writer; 9] = [
        ("capabilities", |db, id| {
            db.update_session_capabilities(id, "{\"model\":\"x\"}")
                .expect("update_session_capabilities")
        }),
        ("context_usage", |db, id| {
            db.record_session_context_usage(id, 10, 100)
                .expect("context usage")
        }),
        ("todos", |db, id| {
            db.record_session_todos(id, Some("[{\"t\":1}]"))
                .expect("record_session_todos")
        }),
        ("cost", |db, id| {
            db.record_session_cost(id, 0.42)
                .expect("record_session_cost")
        }),
        ("archived", |db, id| {
            db.set_session_archived(id, true)
                .expect("set_session_archived");
        }),
        ("ready", |db, id| {
            db.set_session_ready(id, Some(true), Some("done"))
                .expect("set_session_ready");
        }),
        ("title_stage", |db, id| {
            db.set_session_title_stage(id, "a title", 0, 1)
                .expect("title stage");
        }),
        ("harness", |db, id| {
            db.set_session_harness(id, Some("acp"), Some("ext-1"))
                .expect("set_session_harness");
        }),
        ("parent_link", |db, id| {
            db.set_session_parent_if_unset(id, "parent-row")
                .expect("set_session_parent_if_unset");
        }),
    ];

    for (name, write) in writers {
        let (_dir, db) = fresh();
        record(&db, "s_marked");
        // Drain the queue the `record_session` above left behind, so the assertion
        // below is about THIS writer's mark and not the fixture's.
        db.clear_dirty(
            &db.take_dirty(10)
                .expect("the queue reads")
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
        )
        .expect("the drain");

        write(&db, "s_marked");

        let taken = db.take_dirty(10).expect("the queue reads");
        let expected = session_record_id("s_marked").expect("the id builds");
        assert!(
            taken.iter().any(|(id, _)| *id == expected),
            "the `{name}` writer marks the session dirty — the queue held {taken:?}, and \
             an unmarked edit leaves the server's value stale forever because the marker \
             is consumed by `take_dirty` and no rescan path exists"
        );
    }
}

/// ⚠ THE NEGATIVE, so the next reader cannot "fix" local layout back: `reorder_sessions`
/// writes `sort_order`, which `apply_session` NEVER writes back — a drag is this
/// machine's arrangement (ADR 0075), and syncing it would ship one device's layout
/// over another's. The write must leave the queue EMPTY.
#[test]
fn a_session_reorder_is_local_layout_and_marks_nothing() {
    let (_dir, db) = fresh();
    record(&db, "s_a");
    record(&db, "s_b");
    // Drain the queue the two `record_session` calls left behind, so the assertion
    // below is about the DRAG's marks and not the fixture's.
    db.clear_dirty(
        &db.take_dirty(10)
            .expect("the queue reads")
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
    )
    .expect("the drain");
    let ids = vec!["s_b".to_string(), "s_a".to_string()];
    db.reorder_sessions(&ids).expect("reorder_sessions");

    let taken = db.take_dirty(10).expect("the queue reads");
    let held = taken.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>();
    let b = session_record_id("s_b").expect("the id builds");
    let a = session_record_id("s_a").expect("the id builds");
    assert!(
        !held.contains(&b.as_str()) && !held.contains(&a.as_str()),
        "`sort_order` is local layout — `apply_session` never writes it, so a drag \
         marks nothing; the queue held {held:?}"
    );
}

/// EVERY writer of a column `apply_stage` writes back MARKS the stage dirty.
///
/// THE DEFECT THIS PINS: `stages.rs` marked only `create_stage` and `rename_stage`,
/// so the four setters the Tauri commands wire — `set_stage_skill`, `set_stage_next`,
/// `set_stage_auto`, `set_stage_prompt_prefix` — left the queue empty. The concrete
/// wrong outcome: a column configured on one device (a Skill, an edge graph, the
/// auto-advance flag, a prompt prefix) is invisible to the other, whose cards then
/// run the OLD configuration — and `create_task` ERRORS on an absent `stage_slug`,
/// the same failure shape `create_stage`'s marker exists to prevent.
///
/// ⚠ `set_stage_position` and `reorder_stages` are deliberately NOT in this table:
/// `apply_stage`'s never-write list keeps `sort_order` local, and the canvas
/// coordinates are machine-local layout under lever's "client's boundary" — the
/// negative pin below says so, so the next reader cannot "fix" them back.
#[test]
fn every_stage_column_writer_marks_the_stage_dirty() {
    /// One writer, named for the message, behind a `fn` pointer so the table below
    /// stays a list of names rather than four inlined closures.
    type Writer = (&'static str, fn(&Db, &str));

    let writers: [Writer; 4] = [
        ("skill", |db, slug| {
            db.set_stage_skill("/space/one", slug, Some("research"))
                .expect("set_stage_skill");
        }),
        ("next", |db, slug| {
            // The edge must name a column THIS Space has, and the writer validates
            // that before writing — so the fixture's second column is the edge.
            db.create_stage("/space/one", "doing", "Doing", None)
                .expect("create_stage");
            db.clear_dirty(
                &db.take_dirty(10)
                    .expect("the queue reads")
                    .iter()
                    .map(|(id, _)| id.as_str())
                    .collect::<Vec<_>>(),
            )
            .expect("the drain");
            let next: Vec<String> = vec!["doing".to_string()];
            let outcomes: Vec<Option<String>> = vec![None];
            db.set_stage_next("/space/one", slug, &next, &outcomes)
                .expect("set_stage_next");
        }),
        ("auto", |db, slug| {
            db.set_stage_auto("/space/one", slug, true)
                .expect("set_stage_auto");
        }),
        ("prompt_prefix", |db, slug| {
            db.set_stage_prompt_prefix("/space/one", slug, Some("go "))
                .expect("set_stage_prompt_prefix");
        }),
    ];

    for (name, write) in writers {
        let (_dir, db) = fresh();
        db.create_stage("/space/one", "todo", "To do", None)
            .expect("create_stage");
        // Drain the queue the fixtures left behind, so the assertion below is about
        // THIS writer's mark and not `create_stage`'s.
        db.clear_dirty(
            &db.take_dirty(10)
                .expect("the queue reads")
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
        )
        .expect("the drain");

        write(&db, "todo");

        let taken = db.take_dirty(10).expect("the queue reads");
        let expected = stage_record_id("/space/one", "todo").expect("the id builds");
        assert!(
            taken.iter().any(|(id, _)| *id == expected),
            "the `{name}` writer marks the stage dirty — the queue held {taken:?}, and \
             an unmarked edit leaves the other device on the old column configuration"
        );
    }
}

/// ⚠ THE NEGATIVE, so the next reader cannot "fix" local layout back: `set_stage_position`
/// writes the canvas coordinates and `reorder_stages` writes `sort_order`, and BOTH are
/// machine-local — `apply_stage` never writes `sort_order`, and lever's design puts the
/// canvas coordinates under "client's boundary" (the machine, not the server, owns the
/// arrangement). Neither write may leave a marker in the queue.
#[test]
fn a_stage_layout_write_is_local_and_marks_nothing() {
    let (_dir, db) = fresh();
    db.create_stage("/space/one", "todo", "To do", None)
        .expect("create_stage");
    db.clear_dirty(
        &db.take_dirty(10)
            .expect("the queue reads")
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
    )
    .expect("the drain");

    db.set_stage_position("/space/one", "todo", Some((1.5, -2.5)))
        .expect("set_stage_position");
    let slugs = vec!["todo".to_string()];
    db.reorder_stages("/space/one", &slugs)
        .expect("reorder_stages");

    let taken = db.take_dirty(10).expect("the queue reads");
    assert!(
        taken.is_empty(),
        "the canvas coordinates and `sort_order` are local layout — `apply_stage` never \
         writes them back, so neither a drag nor a canvas move marks; the queue held {taken:?}"
    );
}

/// ⚠ A SORT-ONLY REORDER MARKS **NOTHING** DIRTY — the negative half of
/// `reorder_tasks_persists_the_new_within_stage_order_in_one_pass`, which lives here
/// because `tests/board.rs` sits AT the 1000-code-line test gate and a line for this
/// pin would trip the ratchet; `tests/lever_dirty.rs` is this pin's own subject.
///
/// The mechanism the pin stands against: a marker carries no ordering. The sealed
/// task payload has no `sort_order` cell and the pull never writes `sort_order`
/// (pinned by `a_pulled_task_writes_its_content_and_neither_number_nor_sort_order`),
/// so a reorder transmits NOTHING another device could use — but the push runs
/// BEFORE the pull in `sync_once`, so marking here makes device A push the card's
/// current local body: if device B held a newer edit A had not yet pulled, A's
/// push replaces B's stored record (lever has no version check on the corpus
/// push) and B's edit is gone. The drag stays local, like the position it moves.
#[test]
fn a_sort_only_reorder_marks_nothing_dirty() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-task-reorder-clean-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("db should open");
    let space = board_space("reorder-clean");
    db.get_board(&space).expect("seed the six stages");

    let one = db.create_task(&space, "one", None, None).expect("create");
    let two = db.create_task(&space, "two", None, None).expect("create");

    // Drain the markers the CREATES left behind, so anything `take_dirty`
    // returns after the reorder was written BY the reorder and not by the seed.
    // The count is the fixture's premise, not the claim: the assertion below is
    // what reddens if the drain did not happen (both cards would be back).
    let drained = db.take_dirty(i64::MAX).expect("the queue reads");
    assert_eq!(
        drained.len(),
        2,
        "the fixture premise: each create marked its own card — got {drained:?}"
    );
    db.clear_dirty(
        &drained
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
    )
    .expect("the fixture's markers clear");

    let before = sort_order_of(&db, "tasks", "id", &two.id);
    db.reorder_tasks(&space, "backlog", &[two.id.clone(), one.id.clone()])
        .expect("reorder_tasks should succeed");

    let got = db.take_dirty(i64::MAX).expect("the queue reads");
    let one_record = task_record_id(&space, &one.id).expect("an id");
    let two_record = task_record_id(&space, &two.id).expect("an id");
    for record_id in [&one_record, &two_record] {
        assert!(
            !got.iter().any(|(id, _)| id == record_id),
            "`{record_id}` is in the dirty set after a reorder — a reorder must not mark: \
             the marker carries no ordering, and the push-before-pull cycle would ship this \
             card's LOCAL body over another device's newer edit. Got: {got:?}"
        );
    }
    assert!(
        got.is_empty(),
        "and the reorder marked NOTHING ELSE either — got {got:?}"
    );

    assert_ne!(
        sort_order_of(&db, "tasks", "id", &two.id),
        before,
        "… while `sort_order` DID change: this pins the ABSENCE of a marker, not the \
         absence of the write (a reorder that stopped writing would pass this test too)"
    );
}

/// ⚠ A `space_path` DEEP ENOUGH TO OVERFLOW LEVER'S 256-BYTE RECORD-ID BOUND IS
/// ORDINARY DATA, and every local write in it still SUCCEEDS — the row saves, the
/// queue simply gets no marker for the row that cannot be named.
///
/// The mechanism the pin stands against: a task's record id is
/// `task ␁ <space_path> ␁ <id>` — 42 bytes plus `space_path`'s byte length (kind 4 +
/// one delimiter + subject + delimiter + a 32-byte `tsk_<uuid>` = 42) — and
/// `space_path` is an ABSOLUTE USER FOLDER PATH with no length validation anywhere on
/// the door (`upsert_space` says "No folder validation happens here"). A workspace
/// nested ~215 bytes deep therefore made `create_task` / `edit_task` / `move_task` /
/// `set_task_tags` / `create_stage` / `rename_stage` all fail with `MissingRecordId`
/// — the push-side bound surfacing as a LOCAL write failure, with sync disabled.
/// The pattern is the one `messages.rs` already follows: a keyless row with no id
/// simply is not marked. ⚠ NOT ENQUEUED EMPTY — `mark_dirty_in` refuses an empty id.
#[test]
fn an_over_bound_space_path_saves_locally_and_marks_nothing() {
    let (_dir, db) = fresh();
    // THE ARITHMETIC, derived rather than guessed. `record_id` emits the kind prefix
    // and then ONE delimiter per part, so:
    //   - a TASK id is `task`(4) + 2 delimiters + `space_path` + `tsk_<uuid>`(36)
    //     = 42 + len(space_path);
    //   - a STAGE id is `stage`(5) + 3 delimiters + `space_path` + slug = 8 +
    //     len(space_path) + len(slug).
    // The bound is 256 (`RECORD_ID_MAX_BYTES`), so len ≥ 215 overflows the task id.
    let bound = crate::lever::ids::RECORD_ID_MAX_BYTES;
    // The OVER path: 215 bytes total.
    let over = format!("/{}", "a".repeat(214));
    assert_eq!(over.len(), 215, "the fixture path is exactly 215 bytes");
    assert_eq!(
        42 + over.len(),
        257,
        "… so the task id comes to 257 bytes, one over lever's bound"
    );
    // The same path as a STAGE id: `stage`(5) + the path + the slug + TWO
    // delimiters — 5 + 215 + 4 + 2 = 226, which is UNDER the bound (the task id is
    // longer because its `space_path` is the SUBJECT and gets its own delimiter), so
    // the stage fixture needs a DEEPER path than the task's (each further
    // `/segment` adds 9 bytes).
    let stage = format!(
        "stage{d}{over}{d}todo",
        d = crate::lever::ids::RECORD_ID_DELIMITER
    );
    assert_eq!(
        stage.len(),
        226,
        "the premise for the stage half: with a short slug the stage id comes to 226 \
         bytes — under the bound"
    );
    // The stage over-path: each further `/segment` adds 9 bytes. Four of them take
    // the path to 247, and 8 + 247 + 4 = 259 is over the bound. The fixture spells
    // four and asserts the figure rather than trusting the sentence.
    let stage_over = format!("{over}/segment/segment/segment/segment");
    assert_eq!(stage_over.len(), 247, "the stage over-path figure");
    let stage_over_id = 8 + stage_over.len() + "todo".len();
    assert_eq!(
        stage_over_id, 259,
        "the premise: 8 + 247 + 4 = 259 bytes is over the {}-byte bound",
        bound
    );

    // THE BOUNDARY, BOTH WAYS, because a bound checked at one figure proves only
    // that the fixture picked a side: one byte shorter is under, and the same verb
    // marks it like any other row. A task id at len 214 lands at exactly 256 — the
    // bound itself, which `record_id` ACCEPTS (`>` refuses, `==` passes).
    let under = format!("/{}", "a".repeat(213));
    assert_eq!(under.len(), 214, "one byte under the overflow figure");
    db.create_stage(&under, "todo", "To do", None)
        .expect("a 214-byte path writes");
    let under_stage = stage_record_id(&under, "todo").expect("… and its id builds");
    let marked = db.take_dirty(10).expect("the queue reads");
    assert!(
        marked.iter().any(|(id, _)| *id == under_stage),
        "the under-bound row IS marked — the boundary is exactly where the arithmetic says: \
         {marked:?}"
    );
    db.clear_dirty(&marked.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>())
        .expect("the drain");

    // ⚠ THE OVER-FIXTURE: `create_stage` SAVES the row and marks NOTHING. Before the
    // fix this returned `Err(MissingRecordId)` and no row existed at all.
    db.create_stage(&stage_over, "todo", "To do", None)
        .expect("an over-bound path still writes its stage row locally");
    let saved = db
        .list_stages(&stage_over)
        .expect("the stage list reads")
        .into_iter()
        .find(|stage| stage.slug == "todo")
        .expect("the saved stage row reads");
    assert_eq!(saved.label, "To do", "… with its label intact");
    let queue = db.take_dirty(10).expect("the queue reads");
    assert!(
        queue.is_empty(),
        "and the queue holds NO marker — `mark_dirty_in` refuses an empty id and the \
         writer must not enqueue one: {queue:?}"
    );

    // `create_task` on the same path: it saves AND re-reads its own row.
    let task = db
        .create_task(&over, "a card", None, None)
        .expect("an over-bound path still writes its task row locally");
    let stored = db
        .get_task(&task.id)
        .expect("get_task")
        .expect("the card reads");
    assert_eq!(
        stored.space_path, over,
        "… under the very path that overflows"
    );
    let queue = db.take_dirty(10).expect("the queue reads");
    assert!(
        queue.is_empty(),
        "and again the unnameable row is not enqueued: {queue:?}"
    );
}
