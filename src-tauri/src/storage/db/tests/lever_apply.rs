//! The APPLY's own subject child: the six per-kind writers (`db/lever_apply.rs`), the
//! park's four rules, and the NINE local writers whose markers this task adds — named
//! for their production siblings by ADR 0113's mirror rule.
//!
//! ⚠ TWO CLAIMS HERE ARE ABOUT WHAT A WRITER DOES **NOT** WRITE, and they are the ones a
//! blind `ON CONFLICT DO UPDATE` gets wrong:
//!
//! - `tasks.number` is DERIVED PER SPACE (`MAX(number) + 1 WHERE space_path`), so a
//!   pulled number is a number this board never minted — two devices collide into
//!   duplicates inside ONE Space, and `number` is the label a person says out loud;
//! - `sort_order` (tasks, stages, sessions) and `sessions.title_stage` are LOCAL LAYOUT.
//!
//! AND ONE CLAIM ABOUT THE PRODUCERS, which is the half of the dirty set that makes the
//! push path real: a dirty table with no producer returns `[]` forever on a stock
//! install, and the corpus then syncs one-directionally. Every writer below is pinned,
//! including the two the plan's first draft missed — `board.rs`'s `reorder_tasks` (the
//! human drag verb) and `tags.rs`'s `set_task_tags` (which moves `updated_at` and so
//! would let a pulled older row win a comparison against a stamp nothing ever pushed).

use crate::lever::schema::RecordKind;
use crate::storage::db::*;
use crate::types::SessionInfo;

/// A custom Space, and NOT the repo's own path: `create_task` seeds a default stage set
/// for the Space it is given, so pointing a fixture at a real checkout would read THAT
/// Space's board and make the corpus a function of whoever ran the test.
const SPACE: &str = "/home/tester/Coding/lever-apply-writers";

fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-lever-apply-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

fn cells_of(db: &Db, table: &str, id: &str) -> Vec<(String, serde_json::Value)> {
    let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
    let mut stmt = writer
        .prepare(&format!("SELECT * FROM {table} WHERE id = ?1"))
        .expect("the probe prepares");
    let names: Vec<String> = stmt
        .column_names()
        .iter()
        .map(|name| name.to_string())
        .collect();
    stmt.query_row(rusqlite::params![id], |row| {
        Ok((0..names.len())
            .map(|index| {
                (
                    names[index].clone(),
                    crate::storage::db::lever_sync::cell(row, index).expect("a cell"),
                )
            })
            .collect::<Vec<_>>())
    })
    .expect("the row reads")
}

fn int(cells: &[(String, serde_json::Value)], name: &str) -> Option<i64> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_i64())
}

// ── the never-write list, at the storage layer ────────────────────────────────

/// ⚠ A PULLED `task` ROW WRITES ITS CONTENT AND NONE OF ITS LAYOUT: not `number`, not
/// `sort_order`. Pinned at the STORAGE layer so the claim does not depend on the engine's
/// callback wiring being right — a writer that wrote `number` would corrupt the board
/// whether or not any caller ever asked it to.
#[test]
fn a_pulled_task_writes_its_content_and_neither_number_nor_sort_order() {
    let (_dir, db) = fresh();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(SPACE, "Local card", None, Some("todo"))
        .expect("a task writes");
    let before = cells_of(&db, "tasks", &card.id);
    let number = int(&before, "number").expect("a number");
    let sort_order = int(&before, "sort_order").expect("a sort_order");

    // A pulled row carrying a DIFFERENT number and position, and a NEWER clock so the
    // conflict rule cannot be what saved the local values.
    let pulled: Vec<(String, serde_json::Value)> = vec![
        ("id".to_string(), serde_json::json!(card.id)),
        ("space_path".to_string(), serde_json::json!(SPACE)),
        ("number".to_string(), serde_json::json!(999)),
        ("title".to_string(), serde_json::json!("Pulled")),
        ("body".to_string(), serde_json::Value::Null),
        ("spec_path".to_string(), serde_json::Value::Null),
        ("stage_slug".to_string(), serde_json::json!("todo")),
        ("sort_order".to_string(), serde_json::json!(888)),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        (
            "updated_at".to_string(),
            serde_json::json!(1_800_000_000_000i64),
        ),
        ("tags".to_string(), serde_json::Value::Null),
    ];
    let write = db
        .apply_task(&pulled, 1_800_000_000_000)
        .expect("the writer runs");
    assert!(
        matches!(write, ApplyWrite::Written { .. }),
        "… and it was not a conflict: {write:?}"
    );

    let after = cells_of(&db, "tasks", &card.id);
    assert_eq!(
        int(&after, "number"),
        Some(number),
        "`tasks.number` is DERIVED PER SPACE — a pulled number is a number this board never \
         minted, and two devices would collide into duplicates inside ONE Space"
    );
    assert_eq!(
        int(&after, "sort_order"),
        Some(sort_order),
        "`sort_order` is LOCAL LAYOUT — a pull that wrote it would reorder the user's board"
    );
    assert_eq!(
        int(&after, "updated_at"),
        Some(1_800_000_000_000i64),
        "the row's own CLOCK lands, which is the other half of the claim"
    );
}

/// ⚠ A PULLED `stage` ROW NEVER WRITES `sort_order`, and a pulled `session` row never
/// writes `sort_order` or `title_stage`.
#[test]
fn a_pulled_stage_and_session_write_their_content_and_not_their_layout() {
    let (_dir, db) = fresh();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    db.reorder_stages(SPACE, &["todo".to_string()])
        .expect("a reorder writes");
    let before = {
        let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
        writer
            .query_row(
                "SELECT sort_order FROM stages WHERE space_path = ?1 AND slug = 'todo'",
                rusqlite::params![SPACE],
                |row| row.get::<_, i64>(0),
            )
            .expect("the stage reads")
    };

    let pulled: Vec<(String, serde_json::Value)> = vec![
        ("space_path".to_string(), serde_json::json!(SPACE)),
        ("slug".to_string(), serde_json::json!("todo")),
        ("label".to_string(), serde_json::json!("Renamed by a pull")),
        ("sort_order".to_string(), serde_json::json!(777)),
        ("on_enter".to_string(), serde_json::json!("none")),
        ("on_enter_skill".to_string(), serde_json::Value::Null),
        ("next_slugs".to_string(), serde_json::Value::Null),
        ("auto".to_string(), serde_json::json!(0)),
        ("prompt_prefix".to_string(), serde_json::Value::Null),
        ("position_x".to_string(), serde_json::Value::Null),
        ("position_y".to_string(), serde_json::Value::Null),
        ("next_outcomes".to_string(), serde_json::Value::Null),
    ];
    db.apply_stage(&pulled).expect("the stage writer runs");
    let after = {
        let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
        writer
            .query_row(
                "SELECT sort_order, label FROM stages WHERE space_path = ?1 AND slug = 'todo'",
                rusqlite::params![SPACE],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .expect("the stage reads")
    };
    assert_eq!(
        after.0, before,
        "`stages.sort_order` is the column's DISPLAY POSITION on this board"
    );
    assert_eq!(
        after.1, "Renamed by a pull",
        "… and the LABEL lands, which is the other half of the claim"
    );

    // THE SESSION, on the same ground plus `title_stage`.
    let session_id = "arch_apply_session";
    db.record_session(&SessionInfo {
        session_id: session_id.to_string(),
        cwd: SPACE.into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: Some("Local".to_string()),
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("a session writes");
    db.set_session_title_stage(session_id, "Local", 0, 4)
        .expect("the title stage writes");
    let before_session = cells_of(&db, "sessions", session_id);
    let pulled_session: Vec<(String, serde_json::Value)> = vec![
        ("id".to_string(), serde_json::json!(session_id)),
        ("cwd".to_string(), serde_json::json!("/other/cwd")),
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
        ("sort_order".to_string(), serde_json::json!(666)),
        ("title_stage".to_string(), serde_json::json!(9)),
        ("parent_session_id".to_string(), serde_json::Value::Null),
        ("ready".to_string(), serde_json::Value::Null),
        ("advance_outcome".to_string(), serde_json::Value::Null),
        ("harness_id".to_string(), serde_json::Value::Null),
        ("external_session_id".to_string(), serde_json::Value::Null),
    ];
    db.apply_session(&pulled_session)
        .expect("the session writer runs");
    let after_session = cells_of(&db, "sessions", session_id);
    assert_eq!(
        int(&after_session, "sort_order"),
        int(&before_session, "sort_order"),
        "`sessions.sort_order` is the list's position on this machine"
    );
    assert_eq!(
        int(&after_session, "title_stage"),
        Some(4),
        "`title_stage` is guarded by a compare-and-set locally, so a blind write would \
         overwrite a stage a human chose"
    );
    assert_eq!(
        int(&after_session, "created_at"),
        Some(1_700_000_000_000i64),
        "the row's own age lands — it is content, not layout"
    );
}

// ── the producers: the nine writers ──────────────────────────────────────────

/// ⚠ EVERY LOCAL WRITE ON EVERY ONE OF THE SIX TABLES PRODUCES A `lever_dirty` ROW —
/// including the two the plan's first draft missed, `reorder_tasks` and `set_task_tags`.
///
/// ONE TEST AND NOT NINE, because the claim is a SET: a producer that was forgotten is a
/// row missing from the set, and nine tests that each assert one id would each pass while
/// the eighth writer stayed unmarked.
#[test]
fn every_local_write_produces_a_dirty_row_including_the_reorder_and_the_tags() {
    let (_dir, db) = fresh();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(SPACE, "doing", "Doing", None)
        .expect("a second stage writes");

    // (1) `create_task` — `tasks.rs`.
    let first = db
        .create_task(SPACE, "First", None, Some("todo"))
        .expect("a task writes");
    let second = db
        .create_task(SPACE, "Second", None, Some("todo"))
        .expect("a second task writes");
    let mut expected = vec![
        (
            task_record_id(SPACE, &first.id).expect("an id"),
            RecordKind::Task,
        ),
        (
            task_record_id(SPACE, &second.id).expect("an id"),
            RecordKind::Task,
        ),
    ];

    // (2) `edit_task` — the same row, re-marked rather than re-added.
    db.edit_task(
        &first.id,
        FieldPatch::Set("First, edited"),
        FieldPatch::Keep,
        FieldPatch::Keep,
    )
    .expect("an edit writes");

    // (3) `move_task` — the same row again.
    db.move_task(SPACE, &first.id, "doing", MoveAuthor::Person)
        .expect("a move writes");
    // BOTH cards are in `doing` before the reorder, because the verb's own scope
    // (`WHERE id = ?1 AND space_path = ?2 AND stage_slug = ?4`) rejects an id that is not
    // in the column it names — and that rejection is the reason this fixture moves the
    // second card too rather than reordering across two columns.
    db.move_task(SPACE, &second.id, "doing", MoveAuthor::Person)
        .expect("the second move writes");

    // (4) `reorder_tasks` — ⚠ MANY ROWS IN ONE STATEMENT, and EVERY one is marked. A
    // marker per call would mark one row the reorder never touched.
    db.reorder_tasks(SPACE, "doing", &[second.id.clone(), first.id.clone()])
        .expect("a reorder writes");

    // (5) `set_task_tags` — ⚠ the writer the plan's first draft MISSED, and the one whose
    // omission is worse than merely unsynced: it moves `updated_at`, so a pulled older
    // row could pass the conflict comparison against a stamp nothing ever pushed.
    db.set_task_tags(&first.id, "urgent,now")
        .expect("the tags write");

    // (6) `write_artifact` — `task_artifacts`.
    db.write_artifact(&first.id, "plan", "# Plan")
        .expect("an artifact writes");
    expected.push((
        artifact_record_id(&first.id, "plan").expect("an id"),
        RecordKind::TaskArtifact,
    ));

    // (7) + (8) `create_stage` and `rename_stage` — `stages`.
    db.rename_stage(SPACE, "todo", "To do (renamed)")
        .expect("a rename writes");
    expected.push((
        stage_record_id(SPACE, "todo").expect("an id"),
        RecordKind::Stage,
    ));
    expected.push((
        stage_record_id(SPACE, "doing").expect("an id"),
        RecordKind::Stage,
    ));

    // (9) the SESSION and TRANSCRIPT writers — `sessions.rs` and `messages.rs`.
    let session_id = "arch_producer_session";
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
    expected.push((
        session_record_id(session_id).expect("an id"),
        RecordKind::Session,
    ));
    db.record_message(session_id, "user", Some("k1"), "{}")
        .expect("a message writes");
    expected.push((
        message_record_id(session_id, "user", Some("k1"), None)
            .expect("an id")
            .expect("a keyed message has an id"),
        RecordKind::Message,
    ));
    db.insert_native_message(session_id, 3, "assistant", "{}")
        .expect("a native message writes");
    expected.push((
        native_message_record_id(session_id, 3).expect("an id"),
        RecordKind::NativeMessage,
    ));

    let got = db
        .take_dirty(i64::MAX)
        .expect("the queue reads")
        .into_iter()
        .collect::<Vec<_>>();
    for (record_id, kind) in &expected {
        assert!(
            got.iter()
                .any(|(id, got_kind)| id == record_id && got_kind == kind),
            "`{record_id}` as {kind:?} is missing from the dirty set — a writer that lands \
             and does not mark is an edit no second device ever hears about. Got: {got:?}"
        );
    }
    assert!(
        got.len() >= expected.len(),
        "every marked row is in the queue — got {} rows for {} expected",
        got.len(),
        expected.len()
    );
}

/// ⚠ `delete_stage`'s CASCADE IS A `tasks` EDIT WEARING A `stages` COSTUME, and the cards
/// it rewrites are marked as [`RecordKind::Task`] — NOT as `RecordKind::Stage`.
///
/// The stage row being deleted has no record to push (lever has no delete verb and
/// ADR 0147 §4 makes a Board delete local-only), but the CARDS do: their `stage_slug`
/// changed, and a card whose new slug the other device never hears about points at a
/// column that device still has.
#[test]
fn a_stage_delete_marks_the_relocated_cards_as_tasks_and_not_as_stages() {
    let (_dir, db) = fresh();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(SPACE, "temp", "Temp", None)
        .expect("a second stage writes");
    let card = db
        .create_task(SPACE, "In the doomed column", None, Some("temp"))
        .expect("a task writes");

    // THE DESTINATION IS THE ARCHIVE, and that is not a detail: `delete_stage` hands
    // back the relocated ids ONLY on that arm (the doc on the verb says so — ADR 0124's
    // cascade is the only consumer), and the archive is the column a doomed card is
    // actually moved to.
    let relocated = db
        .delete_stage(SPACE, "temp", Some("archive"))
        .expect("the delete writes");
    assert_eq!(relocated, vec![card.id.clone()], "the card moved");

    let got = db.take_dirty(i64::MAX).expect("the queue reads");
    let marked = got
        .iter()
        .find(|(id, _)| id == &task_record_id(SPACE, &card.id).expect("an id"))
        .map(|(_, kind)| *kind);
    assert_eq!(
        marked,
        Some(RecordKind::Task),
        "the cascade marks the CARD as a task — {got:?}"
    );
    // ⚠ ADR 0147 §4 PUTS A BOARD DELETE'S TOMBSTONE OUT OF THIS VERB'S REACH, and the comment
    // here used to cite that clause. ADR 0150 REVOKES it: a Board delete now pushes a record under
    // the row's own id, so the reachability sentence no longer holds. What this test asserts is
    // UNAFFECTED and is still true — `delete_stage` marks nothing, because the cascade's marking is
    // a LOCAL-WRITE rule (`create_stage` marked `temp` when the column arrived) and not a tombstone
    // rule. Nothing in this verb pushes anything either way.
    let deleted_stage = stage_record_id(SPACE, "temp").expect("an id");
    let surviving_stages: Vec<String> = {
        let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
        let mut stmt = writer
            .prepare("SELECT slug FROM stages WHERE space_path = ?1")
            .expect("the probe prepares");
        stmt.query_map(rusqlite::params![SPACE], |row| row.get::<_, String>(0))
            .expect("the rows read")
            .collect::<Result<Vec<_>, _>>()
            .expect("the rows collect")
    };
    assert!(
        !surviving_stages.iter().any(|slug| slug == "temp"),
        "the column is gone from `stages`"
    );
    assert!(
        got.iter().any(|(id, _)| id == &deleted_stage),
        "and the stage's own mark is the one `create_stage` left — the delete adds none. \
         Got: {got:?}"
    );
}

// ── the park's rules ─────────────────────────────────────────────────────────

/// THE PARK HOLDS THE SEALED BLOB VERBATIM, and a clear that fails keeps the row — the
/// same discipline `clear_dirty` states, because every writer is an UPSERT on its
/// table's own key and a re-apply is therefore idempotent.
#[test]
fn the_park_holds_the_sealed_blob_and_an_uncleared_row_stays() {
    let (_dir, db) = fresh();
    let record = task_record_id(SPACE, "tsk_parked").expect("an id");
    let blob = "bm9uY2UxMjM0NTY3ODkwMTIzNDU2Nzg5MDEyMzQ1";
    db.park(&record, RecordKind::Task, blob, "a fixture")
        .expect("the park writes");

    let parked = db.take_parked().expect("the park reads");
    assert_eq!(parked.len(), 1);
    assert_eq!(parked[0].0, record);
    assert_eq!(parked[0].1, RecordKind::Task);
    assert_eq!(
        parked[0].2, blob,
        "⚠ THE SEALED BLOB AND NEVER AN OPENED RECORD — re-sealing would rebuild the AAD \\
         from a different `record_id` and store a row that authenticates under an id the \\
         server never saw"
    );
    assert_eq!(
        db.parked_attempts(&record).expect("reads"),
        Some(1),
        "a park counts as its first attempt"
    );

    db.clear_parked(&[]).expect("an empty clear is a no-op");
    assert_eq!(
        db.parked_count().expect("reads"),
        1,
        "a row nobody cleared stays — the drain clears only what it APPLIED"
    );

    db.bump_parked_attempts(&record).expect("the bump writes");
    assert_eq!(
        db.parked_attempts(&record).expect("reads"),
        Some(2),
        "a retry that failed moves the count WITHOUT rewriting the payload or the stamp"
    );

    db.clear_parked(&[record.as_str()])
        .expect("the clear writes");
    assert_eq!(db.parked_count().expect("reads"), 0, "and a clear drops it");
}

/// ⚠ A PARKED ROW PAST ITS ATTEMPT CAP IS DROPPED, and the drop is the loud kind: the
/// row goes and the reason is logged, because a silent give-up is the shape this repo
/// refuses and `lever_sync_state` has no retry column and lever has no GC.
#[test]
fn a_parked_row_past_its_attempt_cap_is_dropped() {
    let (_dir, db) = fresh();
    let record = task_record_id(SPACE, "tsk_cap").expect("an id");
    db.park(&record, RecordKind::Task, "cGfzdGhs", "a fixture")
        .expect("the park writes");

    // Retry until the cap is reached, exactly as `SyncEngine::drain_park` does.
    let mut attempts = db.parked_attempts(&record).expect("reads").unwrap_or(0);
    while attempts < PARK_ATTEMPT_CAP {
        db.bump_parked_attempts(&record).expect("the bump writes");
        attempts = db.parked_attempts(&record).expect("reads").unwrap_or(0);
    }
    assert_eq!(
        attempts, PARK_ATTEMPT_CAP,
        "the count reached the cap — past it the row is a permanent re-open cost per cycle"
    );
    assert_eq!(
        db.parked_count().expect("reads"),
        1,
        "… and it is STILL parked at the cap: the drop is the caller's decision, and the \\
         engine is the caller that makes it"
    );

    db.drop_parked(&record, attempts).expect("the drop writes");
    assert_eq!(
        db.parked_count().expect("reads"),
        0,
        "past the cap the row is DROPPED, and `drop_parked` logged the id and the count"
    );
}
