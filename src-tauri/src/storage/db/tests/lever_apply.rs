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

/// The local row's `updated_at`, MOVED BACK to a fixed instant — this file's clock control,
/// and the same shape `a_task_conflict_reports_the_record_id_the_writers_mark_under` uses to
/// move it FORWARD.
///
/// ⚠ **WHY A PULLED FIXTURE MUST NOT CARRY A FUTURE DATE.** `create_task` stamps the row with
/// `now_ms()`, so a hard-coded pulled stamp only wins the conflict rule while the machine's
/// clock is BELOW it. The rule is `pulled_updated_at < local_updated_at`, so on the day the
/// wall clock passes that literal the local row is "newer", `apply_task` answers `Conflict`,
/// and every assertion below the call stops being reached — a fixture that was deterministic
/// on the day it was written and a date bomb after that. Pinning the LOCAL clock instead
/// makes the comparison independent of when the suite runs.
fn pin_local_clock(db: &Db, task_id: &str, stamp: i64) {
    let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
    writer
        .execute(
            "UPDATE tasks SET updated_at = ?2 WHERE id = ?1",
            rusqlite::params![task_id, stamp],
        )
        .expect("the local clock moves");
}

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
    // ⚠ THE LOCAL CLOCK IS PINNED **BELOW** THE PULLED ONE, and the pulled instant below is
    // therefore NOT the thing that has to outrun "now". A `create_task` stamp rides the wall
    // clock, so on any machine whose clock passes the pulled literal the local row would be
    // the newer one, this writer would answer `Conflict`, and the layout assertions below —
    // the entire subject of the case — would never run.
    pin_local_clock(&db, &card.id, 1_000);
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

/// ⚠ A TEXT CELL LANDS AS ITS OWN TEXT, not as the JSON encoding of that text.
///
/// Every one of these six columns is a TEXT cell on the local side: `tasks.tags` is
/// comma-joined (`Db::encode_tags`), and `stages.next_slugs` / `next_outcomes`,
/// `sessions.capabilities_json` / `context_usage_json` / `todos_json` are JSON *text*
/// columns whose readers parse the string (`Db::lenient_next_slugs`, the session
/// readers). The wire carries each of them as a `serde_json::Value::String` — the JSON
/// representation of a SQL TEXT value — so a writer that stores `value.to_string()`
/// stores `"\"a,b\""` for `a,b`: a second layer of quoting that `parse_tags` then splits
/// into a tag with literal quote marks in it, and that `lenient_next_slugs` answers
/// `None` for because what it was handed is a JSON string of a JSON array.
#[test]
fn a_pulled_text_cell_writes_the_text_and_not_its_json_encoding() {
    let (_dir, db) = fresh();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(SPACE, "doing", "Doing", None)
        .expect("a second stage writes");
    let card = db
        .create_task(SPACE, "Tagged card", None, Some("todo"))
        .expect("a task writes");
    db.set_task_tags(&card.id, "alpha,beta")
        .expect("the local tag write");

    // `tags` as the wire carries it: a JSON string holding the comma-joined cell.
    let pulled: Vec<(String, serde_json::Value)> = vec![
        ("id".to_string(), serde_json::json!(card.id)),
        ("space_path".to_string(), serde_json::json!(SPACE)),
        ("title".to_string(), serde_json::json!("Pulled")),
        ("stage_slug".to_string(), serde_json::json!("todo")),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        (
            "updated_at".to_string(),
            serde_json::json!(1_800_000_000_000i64),
        ),
        ("tags".to_string(), serde_json::json!("gamma,delta")),
    ];
    db.apply_task(&pulled, 1_800_000_000_000)
        .expect("the task writer runs");

    let after = cells_of(&db, "tasks", &card.id);
    let tags_cell = after
        .iter()
        .find(|(name, _)| name == "tags")
        .and_then(|(_, value)| value.as_str().map(str::to_string));
    assert_eq!(
        tags_cell.as_deref(),
        Some("gamma,delta"),
        "the cell is the text itself — a JSON-string wrapper would make `parse_tags` split \\
         `\"gamma` and `delta\"` and put quote marks in the user's tags"
    );
    assert_eq!(
        Db::parse_tags(tags_cell.as_deref()),
        vec!["gamma".to_string(), "delta".to_string()],
        "and the column's own reader still parses it"
    );

    // The same claim on the two `stages` JSON-text columns, through `lenient_next_slugs`
    // — the reader that answers `None` for a value it cannot parse.
    let stage_pulled: Vec<(String, serde_json::Value)> = vec![
        ("space_path".to_string(), serde_json::json!(SPACE)),
        ("slug".to_string(), serde_json::json!("todo")),
        ("label".to_string(), serde_json::json!("To do")),
        ("next_slugs".to_string(), serde_json::json!(r#"["doing"]"#)),
        ("next_outcomes".to_string(), serde_json::json!(r#"[null]"#)),
    ];
    db.apply_stage(&stage_pulled)
        .expect("the stage writer runs");
    // `stages` is keyed on `(space_path, slug)` and has no `id` column, so this reads the
    // stored cell directly rather than through `cells_of`.
    let stored_next_slugs: Option<String> = {
        let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
        writer
            .query_row(
                "SELECT next_slugs FROM stages WHERE space_path = ?1 AND slug = 'todo'",
                rusqlite::params![SPACE],
                |row| row.get::<_, Option<String>>(0),
            )
            .expect("the stage reads")
    };
    assert_eq!(
        stored_next_slugs.as_deref(),
        Some(r#"["doing"]"#),
        "the stored cell is the JSON text itself, not a JSON string holding it"
    );
    assert_eq!(
        stored_next_slugs
            .as_deref()
            .and_then(|text| serde_json::from_str::<Vec<String>>(text).ok()),
        Some(vec!["doing".to_string()]),
        "and the cell still parses as the array it stands for — a JSON string OF a JSON array \\
         is not an array, which is exactly what `lenient_next_slugs` shortens to nothing"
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

/// ⚠ EVERY LOCAL BOARD WRITE THAT OTHER DEVICES CAN USE PRODUCES A `lever_dirty` ROW —
/// including the one the plan's first draft missed, `set_task_tags`, and EXCLUDING
/// `reorder_tasks`, which used to mark too and was unmarked deliberately: a marker
/// carries no ordering (the sealed payload has no `sort_order` cell and the pull
/// never writes one), and the push-before-pull cycle would ship the reordered card's
/// stale local body over another device's newer edit. Pinned negative-side by
/// `a_sort_only_reorder_marks_nothing_dirty` in `tests/lever_dirty.rs`.
///
/// Coding-session writers (`record_session`, `record_message`, `insert_native_message`)
/// produce NO row — sessions never enter the Lever corpus (pinned by
/// `session_and_message_writes_enqueue_zero_dirty_rows` in `tests/lever_dirty.rs`).
///
/// ONE TEST AND NOT NINE, because the claim is a SET: a producer that was forgotten is a
/// row missing from the set, and nine tests that each assert one id would each pass while
/// the eighth writer stayed unmarked.
#[test]
fn every_local_write_produces_a_dirty_row_and_the_reorder_deliberately_does_not() {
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

    // (4) `reorder_tasks` — ⚠ THE ONE WRITE HERE THAT MARKS NOTHING, ON PURPOSE: the
    // reorder rewrites `sort_order` ONLY, and no marker can carry ordering, so the
    // push would carry stale bodies. The call still runs (the fixture keeps covering
    // that a reorder succeeds and the take below proves it added no marker).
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
    // Coding sessions never enter the Lever corpus, so these writes produce NO
    // `lever_dirty` row. They are exercised here to pin that ABSENCE.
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
    db.record_message(session_id, "user", Some("k1"), "{}")
        .expect("a message writes");
    db.insert_native_message(session_id, 3, "assistant", "{}")
        .expect("a native message writes");

    let got = db
        .take_dirty(i64::MAX)
        .expect("the queue reads")
        .into_iter()
        .collect::<Vec<_>>();
    for (record_id, kind) in &expected {
        assert!(
            got.iter()
                .any(|(id, got_kind)| id == record_id && *got_kind == *kind),
            "`{record_id}` as {kind:?} is missing from the dirty set — a writer that lands \
             and does not mark is an edit no second device ever hears about. Got: {got:?}"
        );
    }
    // (4) the negative half, on the SAME queue: `a_sort_only_reorder_marks_nothing_dirty`
    // in `tests/lever_dirty.rs` pins that a reorder marks nothing AT ALL, so the claim here is
    // only that the queue holds no EXTRA task rows beyond the two creates — a marker
    // re-added under the reorder would hide inside (1)'s expected ids.
    let task_rows: Vec<_> = got
        .iter()
        .filter(|(_, kind)| *kind == RecordKind::Task)
        .collect();
    assert_eq!(
        task_rows.len(),
        2,
        "exactly the two created cards are dirty — the reorder ran over both of them and \
         must not have marked either (the marker carries no ordering and the \
         push-before-pull cycle would clobber another device's newer edit). Got: {got:?}"
    );
    assert!(
        got.len() >= expected.len(),
        "every marked row is in the queue — got {} rows for {} expected",
        got.len(),
        expected.len()
    );
    // ⚠ THE SESSION-WRITER ABSENCE: the fixture wrote a session, a message and a native
    // message in (9), and NONE of them may be in the queue — coding sessions never enter
    // the Lever corpus.
    assert!(
        !got.iter().any(|(_, kind)| matches!(
            kind,
            RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage
        )),
        "no coding-session kind is in the dirty set — sessions never sync. Got: {got:?}"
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

/// ⚠ A PARKED ROW PAST ITS ATTEMPT CAP IS **NOT** DROPPED, and the row's retirement is a
/// logged sentence and a counter that stops the re-open — never a `DELETE`.
///
/// THE DEFECT THIS REPLACES: `drain_park` called `drop_parked` at the cap, and `drop_parked`
/// DELETES the parked row. The parked row is the only local trace of a record whose parent
/// never arrived, and deleting it destroyed a record over a fact about the SERVER's corpus —
/// a `task` whose `stage_slug` names no row in `stages` is ORDINARY data (`tasks.stage_slug`
/// is `NOT NULL` with no foreign key), so the countdown ended in data loss on the fifth cycle.
///
/// `drop_parked` still exists and is still for the three arms where the PARKED ROW is what
/// cannot stand — a payload that is not base64, a blob that will not open, a shape its own
/// writer refuses. What it is not for is a cap.
#[test]
fn a_parked_row_past_its_cap_is_retired_and_not_deleted() {
    let (_dir, db) = fresh();
    let record = task_record_id(SPACE, "tsk_retired").expect("an id");
    db.park(&record, RecordKind::Task, "cGfzdGhs", "a fixture")
        .expect("the park writes");

    // Retry until the cap is reached, exactly as a drain's retries would.
    let mut attempts = db.parked_attempts(&record).expect("reads").unwrap_or(0);
    while attempts < PARK_ATTEMPT_CAP {
        db.bump_parked_attempts(&record).expect("the bump writes");
        attempts = db.parked_attempts(&record).expect("reads").unwrap_or(0);
    }
    assert_eq!(
        attempts, PARK_ATTEMPT_CAP,
        "the count reached the cap — past it the row is a permanent re-open cost per cycle"
    );
    assert!(
        db.parked_at_cap(&record).expect("reads"),
        "and the table answers the drain's question"
    );

    // THE RETIREMENT, and the assertion is that the row SURVIVES it.
    db.retire_parked_row(&record, attempts)
        .expect("the retirement writes");
    assert_eq!(
        db.parked_count().expect("reads"),
        1,
        "⚠ THE ROW IS STILL THERE — the cap gates the RE-OPEN cost and never the row's \
         existence, and a parked row is the only local trace of a record whose parent never \
         arrived"
    );
    assert_eq!(
        db.take_parked().expect("the park reads").len(),
        1,
        "and the drain can still SEE it, which is what makes a late parent applicable"
    );

    // AND `drop_parked` IS STILL A DELETE, for the arms where the row itself is broken — the
    // claim is about WHICH verb a cap calls, not about the verb's own behaviour.
    db.drop_parked(&record, attempts).expect("the drop writes");
    assert_eq!(
        db.parked_count().expect("reads"),
        0,
        "`drop_parked` deletes, and it logged the id and the count when it did"
    );
}

// ── the conflict's record id, the park's cap, and the Space remap ─────────────
//
// THREE CLAIMS ABOUT ROWS THIS UNIT MUST NOT LOSE, and each is a defect this task closes:
//
// 1. a CONFLICT's record id is the row's OWN record id, built by the same helper the row's
//    writers mark with — the bare `tsk_<uuid>` reads back through `split_record_id` as an
//    UNKNOWN KIND and is refused, so the local version was never marked dirty and never went
//    back out, which is the opposite of what `mark_local_dirty`'s doc promises;
// 2. a row at `PARK_ATTEMPT_CAP` is STILL PRESENT — the cap gates the RE-OPEN cost and never
//    the row's existence, and the old shape deleted it, which destroyed a local row over a
//    fact about the server's corpus;
// 3. a pulled `task` whose `space_path` differs from the local row's is REFUSED, because a
//    Space remap is a RECORD-ID CHANGE per `task_record_id`'s own doc and accepting it as an
//    update moves a card into another Space's numbering while keeping the number it had in
//    the old one — two cards in one Space sharing the label a person says out loud.

/// ⚠ A CONFLICT'S RECORD ID ROUND-TRIPS THROUGH `split_record_id` AND IS A
/// [`RecordKind::Task`] — the claim `mark_local_dirty` depends on and the one the bare
/// `tsk_<uuid>` broke.
///
/// THE DEFECT, in the shape it arrived: `apply_task` answered `Conflict { record_id:
/// id.to_string() }`, the BARE task id. A task's record id is `task ␁ <space_path> ␁ <id>`,
/// so the marker the engine wrote under that bare id named an id `split_record_id` reads as
/// an UNKNOWN KIND and refuses — the local version was never marked dirty, never went back
/// out, and the conflict was reported as a recovery that could not happen.
///
/// ⚠ NON-VACUOUS: the assertion is an EQUALITY against the id the row's own writer marks
/// with (`task_record_id`), computed here rather than copied. Mutating `apply_task` back to
/// the bare id reddens it, because the two differ.
#[test]
fn a_task_conflict_reports_the_record_id_the_writers_mark_under() {
    let (_dir, db) = fresh();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(SPACE, "Local card", None, Some("todo"))
        .expect("a task writes");
    // THE LOCAL CLOCK, moved forward past anything a pulled record could carry, so the
    // conflict arm is the one under test and not the insert arm.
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
    let pulled = task_cells(&card.id, 1_700_000_000_000);
    let write = db
        .apply_task(&pulled, 1_700_000_000_000)
        .expect("the writer runs");
    let ApplyWrite::Conflict {
        record_id,
        local_updated_at,
    } = write
    else {
        panic!("the local row is newer, so this is a conflict — got {write:?}")
    };
    assert_eq!(
        local_updated_at, future,
        "and the LOCAL clock is the one that won"
    );

    // (1) THE ID IS THE ROW'S OWN, and the comparison is against the helper rather than
    // against a literal, so a change to either side reddens.
    let expected = task_record_id(SPACE, &card.id).expect("the row has a record id");
    assert_eq!(
        record_id, expected,
        "the conflict names the row's OWN record id, which is the id the writers mark under"
    );

    // (2) AND IT ROUND-TRIPS: `split_record_id` reads it back as a `task` whose subject is
    // the Space and whose components are the card's id. The bare `tsk_<uuid>` answered
    // `UnknownKind`, which is why the marker was refused and the local version never went
    // back out.
    let split = crate::lever::ids::split_record_id(&record_id)
        .expect("a task's record id splits into the convention's parts");
    assert_eq!(
        split.kind,
        RecordKind::Task,
        "the id names its kind, which is the half the bare id could not do"
    );
    assert_eq!(split.subject, SPACE, "and its subject is the Space");
    assert_eq!(
        split.components,
        vec![card.id.as_str()],
        "and its components are the card's own id"
    );

    // (3) THE MARK ITSELF LANDS, which is the recovery the whole claim is about: a marker
    // under an id the queue refuses is no recovery at all.
    db.mark_dirty(&LeverMarker::of(&record_id, RecordKind::Task))
        .expect("the marker writes");
    let taken = db.take_dirty(10).expect("the queue reads");
    assert!(
        taken
            .iter()
            .any(|(id, kind)| id == &record_id && *kind == RecordKind::Task),
        "the conflict's own id is in the dirty set, so the local version goes back out: \
         {taken:?}"
    );
}

/// ⚠ A CONFLICTING `task_artifact` NAMES THE ARTIFACT'S OWN RECORD ID, and not
/// `<task_id>/<key>` — the slashed form reads back as an UNKNOWN KIND too.
#[test]
fn an_artifact_conflict_reports_the_record_id_the_writers_mark_under() {
    let (_dir, db) = fresh();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(SPACE, "Local card", None, Some("todo"))
        .expect("a task writes");
    db.write_artifact(&card.id, "plan", "# Local plan")
        .expect("an artifact writes");
    let future = 1_900_000_000_000i64;
    {
        let writer = rusqlite::Connection::open(db.path()).expect("an independent connection");
        writer
            .execute(
                "UPDATE task_artifacts SET updated_at = ?3 WHERE task_id = ?1 AND key = ?2",
                rusqlite::params![card.id, "plan", future],
            )
            .expect("the local clock moves");
    }
    let pulled: Vec<(String, serde_json::Value)> = vec![
        ("task_id".to_string(), serde_json::json!(card.id)),
        ("key".to_string(), serde_json::json!("plan")),
        ("markdown".to_string(), serde_json::json!("# Pulled plan")),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        (
            "updated_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
    ];
    let write = db
        .apply_task_artifact(&pulled, 1_700_000_000_000)
        .expect("the writer runs");
    let ApplyWrite::Conflict { record_id, .. } = write else {
        panic!("the local row is newer, so this is a conflict — got {write:?}")
    };
    let expected = artifact_record_id(&card.id, "plan").expect("the artifact has an id");
    assert_eq!(
        record_id, expected,
        "the artifact's conflict names its OWN record id, which is the one `write_artifact` \
         marks under"
    );
    let split = crate::lever::ids::split_record_id(&record_id)
        .expect("an artifact's record id splits into the convention's parts");
    assert_eq!(split.kind, RecordKind::TaskArtifact);
    assert_eq!(
        split.components,
        vec![card.id.as_str(), "plan"],
        "and its components are the task and the key, per ADR 0147 §2's amendment"
    );
}

/// ⚠ A ROW AT [`PARK_ATTEMPT_CAP`] IS STILL PRESENT. The cap gates the RE-OPEN cost and
/// NEVER the row's existence, and the old shape deleted it — which destroyed a local row
/// over a fact about the server's corpus.
///
/// THE FIVE-CYCLE COUNTDOWN, and why it was data loss rather than housekeeping: `park_on`
/// added an attempt on every UPSERT, so a `task` whose `stage_slug` names no row in `stages`
/// was parked (cycle 1), re-parked (cycles 2–4) and DROPPED at the cap (cycle 5). And
/// `tasks.stage_slug` is `NOT NULL` with no foreign key, so an absent stage is ORDINARY data:
/// the row this deleted was a card a person can see.
///
/// ⚠ NON-VACUOUS: the assertion is that the row is STILL THERE at and past the cap, and the
/// mutation that reddens it is `park_on`'s `attempts = lever_parked.attempts + 1` coming back
/// (a re-park would reach the cap in five cycles) or a cap arm that calls `drop_parked`.
#[test]
fn a_parked_row_past_its_cap_is_still_present_and_only_the_re_open_stops() {
    let (_dir, db) = fresh();
    let record = task_record_id(SPACE, "tsk_stays").expect("an id");
    db.park(&record, RecordKind::Task, "cGfzdGhs", "a fixture")
        .expect("the park writes");
    assert_eq!(
        db.parked_attempts(&record).expect("reads"),
        Some(1),
        "a park counts as its first attempt"
    );

    // A RE-PARK OF A ROW THAT IS ALREADY PARKED ADDS NOTHING: the parent is still missing
    // and nothing was learned, so moving the counter there would let a record whose parent
    // arrives in ten cycles be silently retired at five.
    db.park(&record, RecordKind::Task, "cGfzdGhs", "re-parked")
        .expect("the re-park writes");
    assert_eq!(
        db.parked_attempts(&record).expect("reads"),
        Some(1),
        "⚠ A RE-PARK DOES NOT ADD AN ATTEMPT — the count is a RETRIEVAL count and the drain \
         is the only thing that moves it"
    );

    // TO THE CAP, the way a drain's retries would.
    while db.parked_attempts(&record).expect("reads").unwrap_or(0) < PARK_ATTEMPT_CAP {
        db.bump_parked_attempts(&record).expect("the bump writes");
    }
    assert!(
        db.parked_at_cap(&record).expect("reads"),
        "the row is AT the cap, which is the drain's question"
    );
    assert_eq!(
        db.parked_count().expect("reads"),
        1,
        "⚠ AND IT IS STILL PARKED at the cap: the cap gates the RE-OPEN cost and never the \
         row's existence"
    );
    db.retire_parked_row(&record, PARK_ATTEMPT_CAP)
        .expect("the retirement writes");
    assert_eq!(
        db.parked_count().expect("reads"),
        1,
        "and retiring it does NOT delete it — a retired row is a row a human can see and a \
         later cycle can still apply"
    );
    // AND THE ROW IT NAMED WAS NEVER IN `tasks`, which is the point: this fixture parks a
    // record id with no row behind it, and the old shape would have deleted the parked row
    // and left that gap invisible.
    let board = db.tasks_page_for_sync("", 10).expect("the board reads");
    assert!(
        board.iter().all(|(id, _)| id != "tsk_stays"),
        "the fixture parked a record with no card behind it, so the parked row is the only \
         trace either way: {board:?}"
    );
}

/// ⚠ A PULLED `task` WHOSE `space_path` DIFFERS FROM THE LOCAL ROW'S IS REFUSED, and the
/// card does not move.
///
/// THE DEFECT: `apply_task`'s `ON CONFLICT(id) DO UPDATE SET` wrote `space_path =
/// excluded.space_path` and never touched `number`, which is only floored per-space on the
/// INSERT arm. A card that changed Space therefore kept the number it had in the old one and
/// collided with an existing number in the new one — two cards in one Space sharing the label
/// a person says out loud ("move T3 to doing"), which is exactly the failure the never-write
/// list at this file's head exists to prevent.
///
/// THE FIX IS A REFUSAL AND NOT A RE-DERIVATION, because a Space remap is a RECORD-ID CHANGE
/// per [`task_record_id`]'s own doc: the subject of a `task` row IS its `space_path`, so the
/// remap should never arrive as an update at all.
#[test]
fn a_pulled_task_that_changes_space_is_refused_and_the_card_does_not_move() {
    let (_dir, db) = fresh();
    const OTHER: &str = "/home/tester/Coding/lever-apply-other-space";
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(SPACE, "Local card", None, Some("todo"))
        .expect("a task writes");
    let before = cells_of(&db, "tasks", &card.id);
    let (space_before, number_before) = (
        before
            .iter()
            .find(|(name, _)| name == "space_path")
            .and_then(|(_, value)| value.as_str().map(str::to_string))
            .expect("the card has a Space"),
        int(&before, "number").expect("a number"),
    );

    // ⚠ THE REMAP IS A NEW CELL AND NOT AN OVERWRITE, and the reason is a measurement rather
    // than a preference: `cell()` reads the FIRST cell of a name, so a `push`ed duplicate of
    // `space_path` would have been invisible to the writer and this test would have asserted
    // against the OLD value — a green test that never exercised the refusal.
    let mut pulled: Vec<(String, serde_json::Value)> = task_cells(&card.id, 1_800_000_000_000)
        .into_iter()
        .filter(|(name, _)| name != "space_path")
        .collect();
    pulled.push(("space_path".to_string(), serde_json::json!(OTHER)));
    let write = db
        .apply_task(&pulled, 1_800_000_000_000)
        .expect("the writer runs");
    let ApplyWrite::Rejected(reason) = write else {
        panic!("a Space remap is refused, not written and not parked — got {write:?}")
    };
    assert!(
        reason.contains("Space remap"),
        "and the refusal SAYS WHY, because a reader has to be able to tell this apart from a \
         shape refusal: {reason}"
    );

    let after = cells_of(&db, "tasks", &card.id);
    assert_eq!(
        after
            .iter()
            .find(|(name, _)| name == "space_path")
            .and_then(|(_, value)| value.as_str()),
        Some(space_before.as_str()),
        "⚠ THE CARD DID NOT MOVE — a pulled record cannot put a card into another Space's \
         numbering"
    );
    assert_eq!(
        int(&after, "number"),
        Some(number_before),
        "and its NUMBER is the one this board minted, which is the collision the never-write \
         list exists to prevent"
    );
}

/// A `task` row's cells, as 6a's reader hands them over — the fixture the three tests above
/// pull with, and the shape `walk.rs` reads.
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

// ── the re-park of a row that is ALREADY parked, when a DIFFERENT payload lands ──

/// ⚠ A RE-PARK WITH A DIFFERENT PAYLOAD IS A LEARNING EVENT and it RESETS the attempt
/// count; a re-park with the IDENTICAL payload is the no-op the constant's rule names and
/// moves nothing.
///
/// THE DEFECT: `park_on`'s UPSERT updated `kind`, `payload` and `parked_at` on conflict
/// but never `attempts`, and `lever_parked` has no revision column. `PARK_ATTEMPT_CAP`'s
/// own doc states the rule that shape breaks — "re-parking a row that is already parked
/// adds nothing (the parent is still missing and nothing was learned)" — but here a
/// DIFFERENT payload landed, so something WAS learned: the pull handed over a newer
/// revision of the same record id. A row that had already worked its way up to the cap
/// then kept that count against the fresh payload, and the drain's cap arm threw the
/// replacement away unread on its first re-open — the one payload worth trying again was
/// discarded before it was ever tried.
///
/// The fix is client-side only (no DDL, and a migration on a shipped database is out of
/// scope): the UPSERT resets `attempts` to 1 exactly when the incoming payload DIFFERS
/// from the stored one. Identical payload — the same-revision replay — keeps the count,
/// which is what keeps the constant's no-op rule true.
#[test]
fn a_re_park_with_a_different_payload_gets_a_fresh_attempt_budget() {
    let (_dir, db) = fresh();
    let record = task_record_id(SPACE, "tsk_revised").expect("an id");
    db.park(
        &record,
        RecordKind::Task,
        "cGfzdGhs",
        "the first pull parked it",
    )
    .expect("the park writes");
    assert_eq!(
        db.parked_attempts(&record).expect("reads"),
        Some(1),
        "a park counts as its first attempt"
    );

    // Work the row up to the cap, the way a drain's retries would — the state a capped
    // row is in when the newer payload arrives.
    while db.parked_attempts(&record).expect("reads").unwrap_or(0) < PARK_ATTEMPT_CAP {
        db.bump_parked_attempts(&record).expect("the bump writes");
    }
    assert!(
        db.parked_at_cap(&record).expect("reads"),
        "the row is AT the cap — a capped row's replacement is the payload this fix exists \
         to keep tryable"
    );

    // THE SAME-REVISION REPLAY IS STILL A NO-OP: identical payload, nothing learned, so
    // the count does not move. This half pins the constant's own rule against an
    // over-eager reset.
    db.park(&record, RecordKind::Task, "cGfzdGhs", "replayed")
        .expect("the identical re-park writes");
    assert_eq!(
        db.parked_attempts(&record).expect("reads"),
        Some(PARK_ATTEMPT_CAP),
        "⚠ AN IDENTICAL PAYLOAD LEARNED NOTHING, so the count does not move — the \
         constant's rule holds for the replay"
    );
    assert!(
        db.parked_at_cap(&record).expect("reads"),
        "and the row is still at the cap after the replay"
    );

    // THE DIFFERENT PAYLOAD IS THE LEARNING EVENT, and it gets a fresh budget: one
    // attempt, which is a park's own first attempt, so the drain re-opens the new payload
    // instead of discarding it unread at the stale cap.
    db.park(
        &record,
        RecordKind::Task,
        "cGfzdGhsIHdoYXQ",
        "a newer revision landed",
    )
    .expect("the revised re-park writes");
    assert_eq!(
        db.parked_attempts(&record).expect("reads"),
        Some(1),
        "⚠ A DIFFERENT PAYLOAD IS SOMETHING LEARNED, so the attempt budget RESETS — the \
         replacement must get its retries or the cap arm discards it unread"
    );
    assert!(
        !db.parked_at_cap(&record).expect("reads"),
        "and the row is no longer at the cap, so the next drain RE-OPENS the new payload"
    );
    assert_eq!(
        db.take_parked().expect("the park reads").len(),
        1,
        "the row is still the park's, holding exactly one row"
    );
}
