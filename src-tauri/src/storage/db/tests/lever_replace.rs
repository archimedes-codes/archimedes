//! The REPLACE transaction's own subject child (`db/lever_replace.rs`, ADR 0113's
//! same-named mirror rule): the one storage replacement transaction that makes the
//! in-scope synced corpus match a validated snapshot while preserving machine-local
//! data.
//!
//! ⚠ **WHY THIS FILE EXISTS SEPARATELY FROM `lever_apply`.** A pull applies records
//! one at a time through the conflict/park path. Replace is DIFFERENT IN KIND: it is
//! ONE transaction that upserts every remote record with an explicit remote-wins
//! policy (no timestamp comparison — the snapshot is the authority), then deletes
//! every in-scope local row whose identity is absent remotely. The never-write column
//! list (`tasks.number`/`sort_order`, `spaces.trusted`/`sort_order`/timestamps, `stages.sort_order`)
//! still holds, but the conflict rule does NOT: remote wins even when the local
//! `updated_at` is newer. And every delete is guarded by an explicit dependent-reference
//! query — a delete that would orphan a non-synced dependent aborts the whole
//! transaction with `lever_replace_conflict` and leaves the corpus unchanged.
//!
//! The tests below pin, at the STORAGE layer (no engine, no wire):
//!
//! - remote-wins upserts preserve the local-only columns;
//! - absent in-scope rows are deleted; machine-local rows are preserved;
//! - `spaces` rows and `space_sync_links` are never created or deleted;
//! - dependent references (`task_sessions`, `workflow_runs`, `workflow_loop_runs`,
//!   `workflow_loop_task_picks`, `space_sync_links`) refuse the delete with
//!   `lever_replace_conflict` and roll back everything;
//! - dirty/parked reconciliation and the forward-only cursor advance happen in the
//!   SAME transaction; a stored cursor greater than `base_version` refuses with
//!   `lever_cursor_ahead` and changes nothing.

use crate::lever::schema::RecordKind;
use crate::storage::db::lever_replace::{ReplaceConflict, ReplaceRecord};
use crate::storage::db::*;

/// A custom Space, and NOT the repo's own path: `create_task` seeds a default stage
/// set for the Space it is given, so pointing a fixture at a real checkout would read
/// THAT Space's board and make the corpus a function of whoever ran the test.
const SPACE: &str = "/home/tester/Coding/lever-replace";
const LOCAL_SPACE: &str = "/home/tester/Coding/lever-replace-local";

fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-lever-replace-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

/// One remote record as the replacement transaction consumes it: the record id, the
/// kind, the opened row's cells, and whether the payload says the row is gone.
fn live(
    record_id: &str,
    kind: RecordKind,
    cells: Vec<(String, serde_json::Value)>,
) -> ReplaceRecord {
    ReplaceRecord {
        record_id: record_id.to_string(),
        kind,
        cells,
        deleted: false,
    }
}

fn tombstone(record_id: &str, kind: RecordKind) -> ReplaceRecord {
    ReplaceRecord {
        record_id: record_id.to_string(),
        kind,
        cells: vec![],
        deleted: true,
    }
}

fn task_cells(id: &str, space: &str, title: &str, stage: &str) -> Vec<(String, serde_json::Value)> {
    vec![
        ("id".to_string(), serde_json::json!(id)),
        ("space_path".to_string(), serde_json::json!(space)),
        ("number".to_string(), serde_json::json!(999)),
        ("title".to_string(), serde_json::json!(title)),
        ("body".to_string(), serde_json::Value::Null),
        ("spec_path".to_string(), serde_json::Value::Null),
        ("stage_slug".to_string(), serde_json::json!(stage)),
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
    ]
}

fn stage_cells(space: &str, slug: &str, label: &str) -> Vec<(String, serde_json::Value)> {
    vec![
        ("space_path".to_string(), serde_json::json!(space)),
        ("slug".to_string(), serde_json::json!(slug)),
        ("label".to_string(), serde_json::json!(label)),
        ("on_enter".to_string(), serde_json::json!("none")),
        ("on_enter_skill".to_string(), serde_json::Value::Null),
        ("next_slugs".to_string(), serde_json::Value::Null),
        ("auto".to_string(), serde_json::json!(0)),
        ("prompt_prefix".to_string(), serde_json::Value::Null),
        ("position_x".to_string(), serde_json::json!(1.5)),
        ("position_y".to_string(), serde_json::json!(2.5)),
        ("next_outcomes".to_string(), serde_json::Value::Null),
        ("graph_mirrored".to_string(), serde_json::json!(0)),
    ]
}

/// Read one column of one row through an independent connection.
fn read_col(db: &Db, sql: &str, params: &[&dyn rusqlite::ToSql]) -> Option<serde_json::Value> {
    let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    conn.query_row(sql, params, |row| {
        Ok(match row.get_ref(0).expect("a column") {
            rusqlite::types::ValueRef::Null => serde_json::Value::Null,
            rusqlite::types::ValueRef::Integer(n) => serde_json::json!(n),
            rusqlite::types::ValueRef::Real(r) => serde_json::json!(r),
            rusqlite::types::ValueRef::Text(t) => {
                serde_json::json!(String::from_utf8_lossy(t).into_owned())
            }
            rusqlite::types::ValueRef::Blob(_) => serde_json::Value::Null,
        })
    })
    .ok()
}

fn count(db: &Db, table: &str) -> i64 {
    let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .expect("a count")
}

// ── remote-wins and local-only preservation ───────────────────────────────────

/// A remote record wins even when the local `updated_at` is NEWER, and the local-only
/// columns (`tasks.number`, `tasks.sort_order`) are preserved on the update arm.
#[test]
fn remote_wins_preserves_local_only_columns() {
    let (_dir, db) = fresh();
    db.create_stage(SPACE, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(SPACE, "Local card", None, Some("todo"))
        .expect("a task writes");
    // Pin the local clock NEWER than the remote one — remote-wins must not compare.
    let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    conn.execute(
        "UPDATE tasks SET updated_at = 9_999_999_999_999 WHERE id = ?1",
        rusqlite::params![card.id],
    )
    .expect("the local clock moves forward");
    let number_before: i64 = read_col(&db, "SELECT number FROM tasks WHERE id = ?1", &[&card.id])
        .and_then(|v| v.as_i64())
        .expect("a number");
    let sort_before: i64 = read_col(
        &db,
        "SELECT sort_order FROM tasks WHERE id = ?1",
        &[&card.id],
    )
    .and_then(|v| v.as_i64())
    .expect("a sort_order");

    let record_id = task_record_id(SPACE, &card.id).expect("the record id");
    let outcome = db
        .replace_corpus(
            "user-0123456789abcdef",
            100, // base_version — the stored cursor (0/absent) is behind it
            vec![live(
                &record_id,
                RecordKind::Task,
                task_cells(&card.id, SPACE, "Remote title", "todo"),
            )],
        )
        .expect("the replacement runs");
    assert_eq!(outcome.applied, 1, "the task landed");

    let title = read_col(&db, "SELECT title FROM tasks WHERE id = ?1", &[&card.id])
        .and_then(|v| v.as_str().map(str::to_string))
        .expect("a title");
    assert_eq!(
        title, "Remote title",
        "remote wins even when the local clock is newer"
    );
    let number_after: i64 = read_col(&db, "SELECT number FROM tasks WHERE id = ?1", &[&card.id])
        .and_then(|v| v.as_i64())
        .expect("a number");
    let sort_after: i64 = read_col(
        &db,
        "SELECT sort_order FROM tasks WHERE id = ?1",
        &[&card.id],
    )
    .and_then(|v| v.as_i64())
    .expect("a sort_order");
    assert_eq!(number_after, number_before, "`tasks.number` is local-only");
    assert_eq!(sort_after, sort_before, "`tasks.sort_order` is local-only");
}

// ── absent-row deletion and machine-local preservation ────────────────────────

/// An in-scope local row whose identity is absent remotely is DELETED; a machine-local
/// Space's rows are PRESERVED. `spaces` and `space_sync_links` rows are never deleted.
#[test]
fn absent_in_scope_rows_are_deleted_and_machine_local_rows_are_preserved() {
    let (_dir, db) = fresh();
    // A linked (in-scope) Space. `set_space_sync_key` canonicalizes the path through
    // `space_key`, so the stored `space_sync_links.space_path` may differ from the
    // raw fixture path on platforms where canonicalization changes the spelling.
    // Read back the STORED path and use it everywhere below.
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/shared")
        .expect("the link writes");
    let stored_space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists");
    let space = stored_space.as_str();
    // A machine-local (unlinked) Space.
    db.upsert_space(LOCAL_SPACE, false)
        .expect("a local space writes");

    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(space, "doing", "Doing", None)
        .expect("a second stage writes");
    db.create_stage(LOCAL_SPACE, "local", "Local", None)
        .expect("a local stage writes");
    let gone = db
        .create_task(space, "Gone card", None, Some("todo"))
        .expect("a task writes");
    let kept = db
        .create_task(space, "Kept card", None, Some("todo"))
        .expect("a task writes");
    let local_card = db
        .create_task(LOCAL_SPACE, "Local card", None, Some("local"))
        .expect("a local task writes");

    let kept_id = task_record_id(space, &kept.id).expect("the record id");
    let stage_id = stage_record_id(space, "todo").expect("the stage record id");
    let outcome = db
        .replace_corpus(
            "user-0123456789abcdef",
            100,
            vec![
                live(
                    &kept_id,
                    RecordKind::Task,
                    task_cells(&kept.id, space, "Kept", "todo"),
                ),
                live(
                    &stage_id,
                    RecordKind::Stage,
                    stage_cells(space, "todo", "To do"),
                ),
            ],
        )
        .expect("the replacement runs");
    assert!(
        outcome.deleted >= 1,
        "the absent in-scope rows were deleted"
    );

    // The absent task is gone.
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&gone.id]).is_none(),
        "an in-scope row absent remotely is deleted"
    );
    // The kept task is here.
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&kept.id]).is_some(),
        "a remotely-present row survives"
    );
    // The absent stage is gone.
    assert!(
        read_col(
            &db,
            "SELECT 1 FROM stages WHERE space_path = ?1 AND slug = ?2",
            &[&space, &"doing"],
        )
        .is_none(),
        "an absent in-scope stage is deleted"
    );
    // The machine-local Space's rows are preserved.
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&local_card.id]).is_some(),
        "a machine-local task is preserved"
    );
    assert!(
        read_col(
            &db,
            "SELECT 1 FROM stages WHERE space_path = ?1 AND slug = ?2",
            &[&LOCAL_SPACE, &"local"],
        )
        .is_some(),
        "a machine-local stage is preserved"
    );
    // `spaces` and `space_sync_links` are never deleted.
    assert_eq!(count(&db, "spaces"), 2, "no `spaces` row is deleted");
    assert_eq!(
        count(&db, "space_sync_links"),
        1,
        "no `space_sync_links` row is deleted"
    );
}

// ── SpaceConfig never creates or deletes a `spaces` row ───────────────────────

/// A SpaceConfig record updates only the existing synced policy fields on a linked
/// local Space. It never creates a `spaces` row, and it never touches trust/order/
/// timestamps.
#[test]
fn space_config_updates_policy_fields_and_never_creates_a_space_row() {
    let (_dir, db) = fresh();
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/shared")
        .expect("the link writes");
    let stored_space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists");
    let space = stored_space.as_str();
    let before = read_col(&db, "SELECT trusted FROM spaces WHERE path = ?1", &[&space])
        .and_then(|v| v.as_i64())
        .expect("a trusted flag");

    let config_id = crate::lever::ids::record_id(RecordKind::SpaceConfig, &["", space])
        .expect("the config record id");
    let cells = vec![
        ("space_path".to_string(), serde_json::json!(space)),
        (
            "space_sync_key".to_string(),
            serde_json::json!("git:example.com/team/shared"),
        ),
        ("board_strict".to_string(), serde_json::json!(1)),
        ("auto_max_steps".to_string(), serde_json::json!(20)),
        ("auto_ceiling_usd".to_string(), serde_json::json!(5.0)),
    ];
    let outcome = db
        .replace_corpus(
            "user-0123456789abcdef",
            100,
            vec![live(&config_id, RecordKind::SpaceConfig, cells)],
        )
        .expect("the replacement runs");
    assert_eq!(outcome.applied, 1);

    let strict = read_col(
        &db,
        "SELECT board_strict FROM spaces WHERE path = ?1",
        &[&space],
    )
    .and_then(|v| v.as_i64())
    .expect("board_strict");
    assert_eq!(strict, 1, "the synced policy field is updated");
    let trusted = read_col(&db, "SELECT trusted FROM spaces WHERE path = ?1", &[&space])
        .and_then(|v| v.as_i64())
        .expect("a trusted flag");
    assert_eq!(trusted, before, "`spaces.trusted` is never written");
    assert_eq!(count(&db, "spaces"), 1, "no `spaces` row is created");

    // A config for a Space with no local `spaces` row is a no-op, not a fabrication.
    let orphan_id = crate::lever::ids::record_id(RecordKind::SpaceConfig, &["", "/no/such/space"])
        .expect("the orphan config record id");
    let orphan_cells = vec![
        (
            "space_path".to_string(),
            serde_json::json!("/no/such/space"),
        ),
        ("board_strict".to_string(), serde_json::json!(1)),
    ];
    let outcome = db
        .replace_corpus(
            "user-0123456789abcdef",
            100,
            vec![live(&orphan_id, RecordKind::SpaceConfig, orphan_cells)],
        )
        .expect("the replacement runs");
    assert_eq!(
        outcome.applied, 0,
        "a config with no local Space row is a no-op"
    );
    assert_eq!(
        count(&db, "spaces"),
        1,
        "no fabricated `spaces` row appears"
    );
}

// ── dependent-reference refusal ───────────────────────────────────────────────

/// A delete that would orphan a `task_sessions` row aborts the whole transaction with
/// `lever_replace_conflict` and leaves the corpus unchanged.
#[test]
fn a_task_sessions_dependent_refuses_the_delete_and_rolls_back() {
    let (_dir, db) = fresh();
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/shared")
        .expect("the link writes");
    let stored_space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists");
    let space = stored_space.as_str();
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(space, "Linked card", None, Some("todo"))
        .expect("a task writes");
    let session = crate::types::SessionInfo {
        session_id: "replace-session-1".to_string(),
        cwd: std::path::PathBuf::from(space),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    };
    db.record_session(&session).expect("a session writes");
    db.link_session(&card.id, &session.session_id, None)
        .expect("the link writes");

    // The snapshot is EMPTY for this Space — the task is absent remotely, so the
    // replace would delete it. The dependent `task_sessions` row must refuse.
    let result = db.replace_corpus("user-0123456789abcdef", 100, vec![]);
    match result {
        Err(ReplaceConflict::Dependent { table, .. }) => {
            assert_eq!(table, "task_sessions");
        }
        other => panic!("expected a dependent refusal, got {other:?}"),
    }
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&card.id]).is_some(),
        "the task survives — the transaction rolled back"
    );
    assert_eq!(count(&db, "task_sessions"), 1, "the dependent row survives");
}

/// A delete that would orphan a `workflow_runs` row aborts with
/// `lever_replace_conflict`.
#[test]
fn a_workflow_run_dependent_refuses_the_delete() {
    let (_dir, db) = fresh();
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/shared")
        .expect("the link writes");
    let stored_space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists");
    let space = stored_space.as_str();
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(space, "Run card", None, Some("todo"))
        .expect("a task writes");
    db.workflow_run_step(space, &card.id, None)
        .expect("a run opens");

    let result = db.replace_corpus("user-0123456789abcdef", 100, vec![]);
    match result {
        Err(ReplaceConflict::Dependent { table, .. }) => {
            assert!(
                table == "workflow_runs" || table == "task_sessions",
                "a non-synced dependent refuses — got {table}"
            );
        }
        other => panic!("expected a dependent refusal, got {other:?}"),
    }
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&card.id]).is_some(),
        "the task survives — the transaction rolled back"
    );
}

// ── dirty/parked reconciliation and the cursor ────────────────────────────────

/// The dirty entries for in-scope records are discarded in the same transaction; the
/// cursor advances forward-only to `base_version`.
#[test]
fn dirty_and_cursor_reconcile_atomically() {
    let (_dir, db) = fresh();
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/shared")
        .expect("the link writes");
    let stored_space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists");
    let space = stored_space.as_str();
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(space, "Dirty card", None, Some("todo"))
        .expect("a task writes");
    // The local writes above marked the rows dirty. The remote snapshot carries the
    // SAME task AND the SAME stage — the replace upserts both and discards the
    // dirty entries. The stage must be in the snapshot too, otherwise the absent-row
    // delete pass would try to remove the stage the card still points at.
    let record_id = task_record_id(space, &card.id).expect("the record id");
    let stage_id = stage_record_id(space, "todo").expect("the stage record id");
    let dirty_before = db.take_dirty_snapshot().expect("the queue reads");
    assert!(
        dirty_before.iter().any(|e| e.record_id == record_id),
        "the local write marked the task dirty"
    );

    let outcome = db
        .replace_corpus(
            "user-0123456789abcdef",
            100,
            vec![
                live(
                    &record_id,
                    RecordKind::Task,
                    task_cells(&card.id, space, "Remote", "todo"),
                ),
                live(
                    &stage_id,
                    RecordKind::Stage,
                    stage_cells(space, "todo", "To do"),
                ),
            ],
        )
        .expect("the replacement runs");
    assert_eq!(outcome.applied, 2, "both the task and the stage landed");

    let dirty_after = db.take_dirty_snapshot().expect("the queue reads");
    assert!(
        !dirty_after.iter().any(|e| e.record_id == record_id),
        "the in-scope dirty entry is discarded"
    );
    let cursor = db
        .lever_sync_state("user-0123456789abcdef")
        .expect("the cursor reads")
        .expect("a cursor row exists");
    assert_eq!(cursor.0, 100, "the cursor advances to base_version");
}

/// A stored cursor GREATER than `base_version` refuses with `lever_cursor_ahead` and
/// changes nothing — the cursor is never rewound.
#[test]
fn a_stored_cursor_ahead_of_base_version_refuses_and_changes_nothing() {
    let (_dir, db) = fresh();
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/shared")
        .expect("the link writes");
    let stored_space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists");
    let space = stored_space.as_str();
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(space, "Ahead card", None, Some("todo"))
        .expect("a task writes");
    db.set_lever_sync_state("user-0123456789abcdef", 500, 1)
        .expect("the cursor is set ahead");
    let dirty_before = db.take_dirty_snapshot().expect("the queue reads");

    let record_id = task_record_id(space, &card.id).expect("the record id");
    let result = db.replace_corpus(
        "user-0123456789abcdef",
        100, // base_version is BEHIND the stored 500
        vec![live(
            &record_id,
            RecordKind::Task,
            task_cells(&card.id, space, "Remote", "todo"),
        )],
    );
    match result {
        Err(ReplaceConflict::CursorAhead { stored, base }) => {
            assert_eq!(stored, 500);
            assert_eq!(base, 100);
        }
        other => panic!("expected lever_cursor_ahead, got {other:?}"),
    }
    // Nothing changed: the task title is still local, the dirty queue is untouched,
    // and the cursor is still 500.
    let title = read_col(&db, "SELECT title FROM tasks WHERE id = ?1", &[&card.id])
        .and_then(|v| v.as_str().map(str::to_string))
        .expect("a title");
    assert_eq!(title, "Ahead card", "the corpus is unchanged");
    let dirty_after = db.take_dirty_snapshot().expect("the queue reads");
    assert_eq!(dirty_after, dirty_before, "the dirty queue is unchanged");
    let cursor = db
        .lever_sync_state("user-0123456789abcdef")
        .expect("the cursor reads")
        .expect("a cursor row exists");
    assert_eq!(cursor.0, 500, "the cursor is never rewound");
}

// ── an empty snapshot ─────────────────────────────────────────────────────────

/// An empty snapshot deletes every in-scope synced row (subject to the dependent
/// guards) and advances the cursor. Machine-local rows survive.
#[test]
fn an_empty_snapshot_clears_the_in_scope_corpus() {
    let (_dir, db) = fresh();
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/shared")
        .expect("the link writes");
    let stored_space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists");
    let space = stored_space.as_str();
    db.upsert_space(LOCAL_SPACE, false)
        .expect("a local space writes");
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(LOCAL_SPACE, "local", "Local", None)
        .expect("a local stage writes");
    let card = db
        .create_task(space, "Only card", None, Some("todo"))
        .expect("a task writes");
    let local_card = db
        .create_task(LOCAL_SPACE, "Local card", None, Some("local"))
        .expect("a local task writes");

    let outcome = db
        .replace_corpus("user-0123456789abcdef", 100, vec![])
        .expect("the empty replacement runs");
    assert!(outcome.deleted >= 1, "the in-scope rows were deleted");
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&card.id]).is_none(),
        "the in-scope task is gone"
    );
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&local_card.id]).is_some(),
        "the machine-local task survives"
    );
    assert_eq!(count(&db, "spaces"), 2, "no `spaces` row is deleted");
}

// ── a tombstone is a deletion ─────────────────────────────────────────────────

/// A remote tombstone deletes the local row it names, through the same dependent
/// guards as an absent-row delete.
#[test]
fn a_remote_tombstone_deletes_the_named_row() {
    let (_dir, db) = fresh();
    db.upsert_space(SPACE, false).expect("a space writes");
    db.set_space_sync_key(SPACE, "git:example.com/team/shared")
        .expect("the link writes");
    let stored_space = db
        .find_space(SPACE)
        .expect("the space reads")
        .expect("the space row exists");
    let space = stored_space.as_str();
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    let card = db
        .create_task(space, "Tombstoned card", None, Some("todo"))
        .expect("a task writes");

    let record_id = task_record_id(space, &card.id).expect("the record id");
    let outcome = db
        .replace_corpus(
            "user-0123456789abcdef",
            100,
            vec![tombstone(&record_id, RecordKind::Task)],
        )
        .expect("the replacement runs");
    assert!(outcome.deleted >= 1, "the tombstone deleted the row");
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&card.id]).is_none(),
        "the tombstoned row is gone"
    );
}

// ── legacy coding-session records are skipped and untouched ───────────────────

/// A legacy `session`/`message`/`native_message` record in the snapshot is SKIPPED —
/// its local rows are preserved and it is not counted as applied.
#[test]
fn legacy_coding_session_records_are_skipped_and_untouched() {
    let (_dir, db) = fresh();
    let session = crate::types::SessionInfo {
        session_id: "legacy-session-1".to_string(),
        cwd: std::path::PathBuf::from(SPACE),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    };
    db.record_session(&session).expect("a session writes");

    let session_id = session_record_id(&session.session_id).expect("the session record id");
    let outcome = db
        .replace_corpus(
            "user-0123456789abcdef",
            100,
            vec![ReplaceRecord {
                record_id: session_id,
                kind: RecordKind::Session,
                cells: vec![],
                deleted: false,
            }],
        )
        .expect("the replacement runs");
    assert_eq!(outcome.applied, 0, "a legacy record is not applied");
    assert_eq!(outcome.skipped, 1, "a legacy record is counted as skipped");
    assert!(
        read_col(
            &db,
            "SELECT 1 FROM sessions WHERE id = ?1",
            &[&session.session_id]
        )
        .is_some(),
        "the legacy session row is preserved"
    );
}
