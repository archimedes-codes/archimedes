//! Tests for `db/remote_task_sessions.rs`: the standalone remote-link table, its
//! portable Lever identity, and the updated_at last-write-wins writer.

use crate::lever::schema::RecordKind;
use crate::storage::db::*;
use crate::storage::RemoteTaskSessionRow;

fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-remote-task-sessions-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

fn row(task_id: &str, updated_at: i64, status: &str) -> RemoteTaskSessionRow {
    RemoteTaskSessionRow {
        task_id: task_id.to_string(),
        device_id: "device-b".to_string(),
        device_name: "PC B".to_string(),
        session_id: "arch_remote_session".to_string(),
        stage_slug: Some("research".to_string()),
        status: status.to_string(),
        updated_at,
    }
}

#[test]
fn remote_links_have_no_session_or_space_foreign_keys() {
    let (_dir, db) = fresh();
    let source = include_str!("../remote_task_sessions.rs");
    let table = source
        .split("CREATE TABLE IF NOT EXISTS remote_task_sessions")
        .nth(1)
        .expect("the remote link table DDL")
        .split(';')
        .next()
        .expect("the remote link table body");
    let fk_count: i64 = db
        .conn
        .lock()
        .expect("db mutex poisoned")
        .query_row(
            "SELECT COUNT(*) FROM pragma_foreign_key_list('remote_task_sessions')",
            [],
            |row| row.get(0),
        )
        .expect("the remote table FK probe reads");
    assert_eq!(fk_count, 0, "remote links must not acquire an FK");
    assert!(
        !table.contains("REFERENCES"),
        "remote links must not acquire an FK: {table}"
    );
    assert_eq!(
        source
            .matches("CREATE TABLE IF NOT EXISTS remote_task_sessions")
            .count(),
        1,
        "the table DDL occurs exactly once"
    );
}

#[test]
fn remote_links_match_a_canonical_space_for_a_raw_parent_task_path() {
    let (dir, db) = fresh();
    let space = dir.path().join("canonical-space");
    let raw_parent = space.join("nested").join("..");
    std::fs::create_dir_all(&raw_parent).expect("raw parent resolves");
    let raw = raw_parent.display().to_string();
    let canonical = std::fs::canonicalize(&space)
        .expect("canonical space")
        .display()
        .to_string();
    db.upsert_space(&canonical, true).expect("space row");
    db.create_stage(&raw, "research", "Research", None)
        .expect("raw stage");
    let task = db
        .create_task(&raw, "Raw parent", None, Some("research"))
        .expect("raw task");
    db.upsert_remote_task_session(&row(&task.id, 10, "running"))
        .expect("remote link");

    let rows = db
        .list_remote_task_sessions_for_space(&canonical)
        .expect("canonical-aware list");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].task_id, task.id);

    let other = dir.path().join("other-space");
    std::fs::create_dir(&other).expect("other space");
    assert!(
        db.list_remote_task_sessions_for_space(&other.display().to_string())
            .expect("other list")
            .is_empty(),
        "a different Space never inherits the raw parent's links"
    );
}

#[test]
fn remote_links_still_list_for_the_raw_spelling_used_by_legacy_rows() {
    let (dir, db) = fresh();
    let space = dir.path().join("raw-space");
    let raw = space.join("child").join("..").display().to_string();
    std::fs::create_dir_all(&raw).expect("raw parent resolves");
    db.create_stage(&raw, "research", "Research", None)
        .expect("raw stage");
    let task = db
        .create_task(&raw, "Raw parent", None, Some("research"))
        .expect("raw task");
    db.upsert_remote_task_session(&row(&task.id, 10, "running"))
        .expect("remote link");

    assert_eq!(
        db.list_remote_task_sessions_for_space(&raw)
            .expect("raw list")
            .len(),
        1
    );
}

#[test]
fn upsert_lists_for_a_space_and_marks_the_portable_record_dirty() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/remote-links";
    db.upsert_space(space, true).expect("upsert_space");
    let card = db
        .create_task(space, "Remote card", None, None)
        .expect("create_task");
    db.upsert_remote_task_session(&row(&card.id, 10, "running"))
        .expect("upsert remote link");

    let listed = db
        .list_remote_task_sessions_for_space(space)
        .expect("list remote links");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].task_id, card.id);
    assert_eq!(listed[0].status, "running");

    let dirty = db.take_dirty_entries(10).expect("read dirty queue");
    let expected = crate::lever::ids::record_id(
        RecordKind::RemoteTaskSession,
        &["", &card.id, "device-b", "arch_remote_session"],
    )
    .expect("the portable record id builds");
    assert!(dirty.iter().any(|entry| {
        entry.record_id == expected && entry.kind == RecordKind::RemoteTaskSession
    }));
}

#[test]
fn delete_remote_task_session_marks_a_tombstone_with_the_portable_space() {
    let (dir, db) = fresh();
    let space = dir.path().join("remote-delete");
    std::fs::create_dir_all(&space).expect("checkout");
    let space = std::fs::canonicalize(&space)
        .expect("canonicalize")
        .display()
        .to_string();
    db.upsert_space(&space, true).expect("upsert_space");
    db.set_space_sync_key(&space, "git:example.com/team/delete")
        .expect("space sync key");
    let card = db
        .create_task(&space, "Delete card", None, None)
        .expect("create_task");
    db.upsert_remote_task_session(&row(&card.id, 10, "running"))
        .expect("upsert remote link");
    let before = db.take_dirty_snapshot().expect("dirty snapshot");
    db.clear_dirty_versions(&before).expect("clear fixtures");

    assert!(
        db.delete_remote_task_session(&card.id, "device-b", "arch_remote_session")
            .expect("delete remote link"),
        "the existing remote link was deleted"
    );
    assert!(db
        .list_remote_task_sessions_for_space(&space)
        .expect("remote rows")
        .is_empty());
    let dirty = db.take_dirty_snapshot().expect("dirty rows");
    let entry = dirty
        .iter()
        .find(|entry| entry.kind == RecordKind::RemoteTaskSession)
        .expect("remote-link tombstone marker");
    assert!(entry.deleted);
    assert_eq!(entry.space_path.as_deref(), Some(space.as_str()));
}

#[test]
fn changing_a_space_link_remarks_remote_links_through_their_parent_task() {
    let (dir, db) = fresh();
    let space = dir.path().join("remote-link-remark");
    std::fs::create_dir_all(&space).expect("checkout");
    let space = std::fs::canonicalize(&space)
        .expect("canonicalize")
        .display()
        .to_string();
    db.upsert_space(&space, true).expect("upsert_space");
    db.set_space_sync_key(&space, "git:example.com/team/before")
        .expect("initial link");
    let card = db
        .create_task(&space, "Remark card", None, None)
        .expect("create_task");
    db.upsert_remote_task_session(&row(&card.id, 10, "running"))
        .expect("upsert remote link");
    let before = db.take_dirty_snapshot().expect("dirty snapshot");
    db.clear_dirty_versions(&before).expect("clear fixtures");

    db.set_space_sync_key(&space, "git:example.com/team/after")
        .expect("replace link");

    let dirty = db.take_dirty_snapshot().expect("dirty rows");
    let expected = crate::lever::ids::record_id(
        RecordKind::RemoteTaskSession,
        &["", &card.id, "device-b", "arch_remote_session"],
    )
    .expect("remote record id");
    let entry = dirty
        .iter()
        .find(|entry| entry.record_id == expected)
        .expect("the remote link is re-marked");
    assert_eq!(entry.kind, RecordKind::RemoteTaskSession);
    assert_eq!(entry.space_path.as_deref(), Some(space.as_str()));
}

#[test]
fn apply_remote_task_session_uses_updated_at_as_the_conflict_clock() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/remote-lww";
    db.upsert_space(space, true).expect("upsert_space");
    let card = db
        .create_task(space, "LWW card", None, None)
        .expect("create_task");

    let cells = |updated_at: i64, status: &str| {
        let value = row(&card.id, updated_at, status);
        vec![
            ("task_id".to_string(), serde_json::json!(value.task_id)),
            ("device_id".to_string(), serde_json::json!(value.device_id)),
            (
                "device_name".to_string(),
                serde_json::json!(value.device_name),
            ),
            (
                "session_id".to_string(),
                serde_json::json!(value.session_id),
            ),
            (
                "stage_slug".to_string(),
                serde_json::json!(value.stage_slug),
            ),
            ("status".to_string(), serde_json::json!(value.status)),
            (
                "updated_at".to_string(),
                serde_json::json!(value.updated_at),
            ),
        ]
    };

    let first = db
        .apply_remote_task_session(&cells(100, "running"), 100)
        .expect("the first pulled row lands");
    assert!(matches!(first, ApplyWrite::Written { updated: false }));

    let older = db
        .apply_remote_task_session(&cells(50, "closed"), 50)
        .expect("an older pulled row is answered");
    assert!(matches!(older, ApplyWrite::Conflict { .. }));
    assert_eq!(
        db.list_remote_task_sessions_for_space(space).expect("list")[0].status,
        "running",
        "the older pull did not overwrite the local row"
    );

    let newer = db
        .apply_remote_task_session(&cells(200, "settled"), 200)
        .expect("the newer pulled row lands");
    assert!(matches!(newer, ApplyWrite::Written { updated: true }));
    assert_eq!(
        db.list_remote_task_sessions_for_space(space).expect("list")[0].status,
        "settled"
    );
}

#[test]
fn lifecycle_update_changes_only_the_matching_remote_link_and_marks_it_dirty() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/remote-lifecycle";
    db.upsert_space(space, true).expect("upsert_space");
    let card = db
        .create_task(space, "Lifecycle card", None, None)
        .expect("create_task");
    db.upsert_remote_task_session(&row(&card.id, 10, "running"))
        .expect("upsert matching remote link");
    let mut other = row(&card.id, 11, "running");
    other.session_id = "arch_other_session".to_string();
    db.upsert_remote_task_session(&other)
        .expect("upsert unrelated remote link");
    let fixture_markers = db.take_dirty_snapshot().expect("read fixture markers");
    db.clear_dirty_versions(&fixture_markers)
        .expect("clear fixture markers");

    assert!(
        db.update_remote_task_session_status_by_session("arch_remote_session", "settled")
            .expect("status update succeeds"),
        "the matching link was updated"
    );
    let rows = db
        .list_remote_task_sessions_for_space(space)
        .expect("read remote links");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].session_id, "arch_remote_session");
    assert_eq!(rows[0].status, "settled");
    assert_eq!(rows[1].session_id, "arch_other_session");
    assert_eq!(rows[1].status, "running");
    let dirty = db.take_dirty_snapshot().expect("read dirty markers");
    assert!(dirty.iter().any(|entry| {
        entry.kind == RecordKind::RemoteTaskSession
            && entry.record_id.contains("arch_remote_session")
    }));
    assert!(!dirty.iter().any(|entry| {
        entry.kind == RecordKind::RemoteTaskSession
            && entry.record_id.contains("arch_other_session")
    }));
}

#[test]
fn pulled_remote_links_park_when_the_parent_space_is_unlinked() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/unlinked-remote-parent";
    db.upsert_space(space, true).expect("upsert_space");
    let card = db
        .create_task(space, "Unlinked card", None, None)
        .expect("create_task");
    let cells = vec![
        ("task_id".to_string(), serde_json::json!(card.id)),
        ("device_id".to_string(), serde_json::json!("device-b")),
        ("device_name".to_string(), serde_json::json!("PC B")),
        (
            "session_id".to_string(),
            serde_json::json!("arch_remote_session"),
        ),
        ("stage_slug".to_string(), serde_json::json!("research")),
        ("status".to_string(), serde_json::json!("running")),
        ("updated_at".to_string(), serde_json::json!(10)),
    ];

    assert!(
        db.local_remote_task_session_cells(&cells)
            .expect("remap")
            .is_none(),
        "an unlinked parent Space must not fabricate a local link"
    );
}

#[test]
fn a_pulled_sync_key_replaces_the_payload_key_instead_of_duplicating_it() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/linked-remote-parent";
    db.upsert_space(space, true).expect("upsert_space");
    db.set_space_sync_key(space, "git:example.com/team/shared")
        .expect("link");
    let card = db
        .create_task(space, "Linked card", None, None)
        .expect("create_task");
    let cells = vec![
        ("task_id".to_string(), serde_json::json!(card.id)),
        ("device_id".to_string(), serde_json::json!("device-b")),
        ("device_name".to_string(), serde_json::json!("PC B")),
        (
            "session_id".to_string(),
            serde_json::json!("arch_remote_session"),
        ),
        ("stage_slug".to_string(), serde_json::json!("research")),
        ("status".to_string(), serde_json::json!("running")),
        ("updated_at".to_string(), serde_json::json!(10)),
        ("space_sync_key".to_string(), serde_json::json!("stale-key")),
    ];

    let remapped = db
        .local_remote_task_session_cells(&cells)
        .expect("remap")
        .expect("linked parent");
    let keys: Vec<_> = remapped
        .iter()
        .filter(|(name, _)| name == "space_sync_key")
        .collect();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].1, serde_json::json!("git:example.com/team/shared"));
}

#[test]
fn the_remote_link_sync_page_carries_every_table_column() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/remote-page";
    db.upsert_space(space, true).expect("upsert_space");
    let card = db
        .create_task(space, "Paged card", None, None)
        .expect("create_task");
    db.upsert_remote_task_session(&row(&card.id, 10, "running"))
        .expect("upsert remote link");
    let mut second = row(&card.id, 11, "settled");
    second.session_id = "arch_remote_session_2".to_string();
    db.upsert_remote_task_session(&second)
        .expect("upsert second remote link");

    let first = db
        .remote_task_sessions_page_for_sync("", "", "", 1)
        .expect("first sync page reads");
    assert_eq!(first.len(), 1);
    let (task_id, device_id, session_id) = &first[0].0;
    let second_page = db
        .remote_task_sessions_page_for_sync(task_id, device_id, session_id, 1)
        .expect("second sync page reads");
    assert_eq!(second_page.len(), 1);
    assert_ne!(first[0].0, second_page[0].0);
    assert!(
        db.remote_task_sessions_page_for_sync(
            &second_page[0].0 .0,
            &second_page[0].0 .1,
            &second_page[0].0 .2,
            1
        )
        .expect("terminal sync page reads")
        .is_empty(),
        "the cursor past the last row terminates the walk"
    );

    let page = db
        .remote_task_sessions_page_for_sync("", "", "", 10)
        .expect("the sync page reads");
    assert_eq!(page.len(), 2);
    let mut names = page[0]
        .1
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(
        names,
        vec![
            "device_id",
            "device_name",
            "session_id",
            "stage_slug",
            "status",
            "task_id",
            "updated_at"
        ]
    );
}
