//! The Workflows v2 SYNC subject's tests: the paged read-alls, the direct point
//! reads, the pull writers (with the cross-Space collision guard), the dirty-mark
//! helpers, and the pull-time mirror resync that does NOT re-mark `stages` dirty.
//!
//! ADR 0113's mirror rule names this child after its production sibling,
//! `db/workflow_v2_sync.rs`.

use crate::storage::db::lever_dirty::{workflow_action_record_id, workflow_edge_record_id};
use crate::storage::db::workflow_v2_sync::{
    mark_workflow_action_dirty_in, mark_workflow_edge_dirty_in, WORKFLOW_ACTION_RAW_COLUMNS,
    WORKFLOW_EDGE_RAW_COLUMNS,
};
use crate::storage::{ApplyWrite, Db};

/// A fresh database in the ambient temp dir.
fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("wf-v2-sync-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

/// Every raw column of the `workflow_actions` table, read back through
/// `pragma_table_info` — the read-all must not drop a column and must not name one
/// the table does not have.
#[test]
fn the_action_read_all_returns_every_column_and_no_more() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/wf-v2-sync-columns";
    db.create_workflow_action(space, "sequence", Some("Then"), "{}", Some((1.0, 2.0)))
        .expect("an action writes");
    let page = db
        .workflow_actions_page_for_sync(None, 10)
        .expect("the action reader pages");
    assert_eq!(page.len(), 1, "one action row");
    let columns: Vec<String> = page[0].1.iter().map(|(name, _)| name.clone()).collect();
    let mut table_columns: Vec<String> = {
        let probe = rusqlite::Connection::open(db.path()).expect("a probe");
        let mut stmt = probe
            .prepare("SELECT name FROM pragma_table_info('workflow_actions')")
            .expect("a pragma read");
        stmt.query_map([], |row| row.get::<_, String>(0))
            .expect("the pragma maps")
            .map(|name| name.expect("a name"))
            .collect()
    };
    table_columns.sort();
    let mut read_columns = columns;
    read_columns.sort();
    assert_eq!(
        read_columns, table_columns,
        "the read-all carries every column of `workflow_actions` and no more"
    );
    assert_eq!(
        WORKFLOW_ACTION_RAW_COLUMNS.len(),
        table_columns.len(),
        "the const and the table agree on the count"
    );
}

/// Every raw column of the `workflow_edges` table, same pin as the action's.
#[test]
fn the_edge_read_all_returns_every_column_and_no_more() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/wf-v2-sync-edge-columns";
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(space, "doing", "Doing", None)
        .expect("a second stage writes");
    db.upsert_workflow_edge(
        space, None, "stage", "todo", "out", "stage", "doing", false, None, "new", None,
    )
    .expect("an edge writes");
    let page = db
        .workflow_edges_page_for_sync(None, 10)
        .expect("the edge reader pages");
    assert!(!page.is_empty(), "at least one edge row");
    let columns: Vec<String> = page[0].1.iter().map(|(name, _)| name.clone()).collect();
    let mut table_columns: Vec<String> = {
        let probe = rusqlite::Connection::open(db.path()).expect("a probe");
        let mut stmt = probe
            .prepare("SELECT name FROM pragma_table_info('workflow_edges')")
            .expect("a pragma read");
        stmt.query_map([], |row| row.get::<_, String>(0))
            .expect("the pragma maps")
            .map(|name| name.expect("a name"))
            .collect()
    };
    table_columns.sort();
    let mut read_columns = columns;
    read_columns.sort();
    assert_eq!(
        read_columns, table_columns,
        "the read-all carries every column of `workflow_edges` and no more"
    );
    assert_eq!(
        WORKFLOW_EDGE_RAW_COLUMNS.len(),
        table_columns.len(),
        "the const and the table agree on the count"
    );
}

/// Keyset paging walks every action exactly once, in `id` order, across pages.
#[test]
fn the_action_keyset_pages_every_row_exactly_once() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/wf-v2-sync-keyset";
    let mut ids: Vec<String> = Vec::new();
    for _ in 0..5 {
        let row = db
            .create_workflow_action(space, "sequence", None, "{}", None)
            .expect("an action writes");
        ids.push(row.id);
    }
    ids.sort();
    let mut walked: Vec<String> = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let page = db
            .workflow_actions_page_for_sync(after.as_deref(), 2)
            .expect("the reader pages");
        let short = page.len() < 2;
        for (id, _) in &page {
            walked.push(id.clone());
        }
        if let Some((id, _)) = page.last() {
            after = Some(id.clone());
        }
        if short {
            break;
        }
    }
    assert_eq!(walked, ids, "every action, in id order, exactly once");
}

/// The point read answers `Some` for a live row and `None` for a gone one.
#[test]
fn the_point_reads_answer_some_for_live_and_none_for_gone() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/wf-v2-sync-point";
    let action = db
        .create_workflow_action(space, "pull_next", Some("Pull"), "{}", None)
        .expect("an action writes");
    let cells = db
        .workflow_action_cells_for_sync(&action.id)
        .expect("the point read runs")
        .expect("the live row is there");
    assert!(
        cells.iter().any(|(name, _)| name == "id"),
        "the cells carry the `id` column"
    );
    assert!(
        db.workflow_action_cells_for_sync("act_does-not-exist")
            .expect("the point read runs")
            .is_none(),
        "a missing id answers None, not an error"
    );

    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(space, "doing", "Doing", None)
        .expect("a second stage writes");
    let edge = db
        .upsert_workflow_edge(
            space, None, "stage", "todo", "out", "stage", "doing", false, None, "new", None,
        )
        .expect("an edge writes");
    let cells = db
        .workflow_edge_cells_for_sync(&edge.id)
        .expect("the point read runs")
        .expect("the live edge is there");
    assert!(
        cells.iter().any(|(name, _)| name == "source_id"),
        "the edge cells carry `source_id`"
    );
    assert!(
        db.workflow_edge_cells_for_sync("edg_does-not-exist")
            .expect("the point read runs")
            .is_none(),
        "a missing edge id answers None"
    );
}

/// A pulled action lands through `apply_workflow_action` and reads back identical.
#[test]
fn a_pulled_action_lands_and_reads_back() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/wf-v2-sync-apply";
    let cells = vec![
        ("id".to_string(), serde_json::json!("act_pulled-0001")),
        ("space_path".to_string(), serde_json::json!(space)),
        ("kind".to_string(), serde_json::json!("sequence")),
        ("label".to_string(), serde_json::json!("Pulled Then")),
        ("config_json".to_string(), serde_json::json!("{}")),
        ("position_x".to_string(), serde_json::json!(3.5)),
        ("position_y".to_string(), serde_json::json!(7.25)),
    ];
    let write = db
        .apply_workflow_action(&cells)
        .expect("the pull writer runs");
    assert!(
        matches!(write, ApplyWrite::Written { updated: false }),
        "a new row is an insert, not an update: {write:?}"
    );
    let back = db
        .workflow_action_cells_for_sync("act_pulled-0001")
        .expect("the point read runs")
        .expect("the row landed");
    let label = back
        .iter()
        .find(|(name, _)| name == "label")
        .and_then(|(_, value)| value.as_str())
        .expect("the label cell");
    assert_eq!(label, "Pulled Then", "the pulled label reads back");

    // A second pull of the same id is an UPDATE.
    let write = db
        .apply_workflow_action(&cells)
        .expect("the pull writer runs again");
    assert!(
        matches!(write, ApplyWrite::Written { updated: true }),
        "a replayed id is an update: {write:?}"
    );
}

/// A pulled edge lands through `apply_workflow_edge` with all eleven columns.
#[test]
fn a_pulled_edge_lands_and_reads_back() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/wf-v2-sync-edge-apply";
    let cells = vec![
        ("id".to_string(), serde_json::json!("edg_pulled-0001")),
        ("space_path".to_string(), serde_json::json!(space)),
        ("source_kind".to_string(), serde_json::json!("stage")),
        ("source_id".to_string(), serde_json::json!("todo")),
        ("source_port".to_string(), serde_json::json!("out")),
        ("target_kind".to_string(), serde_json::json!("stage")),
        ("target_id".to_string(), serde_json::json!("doing")),
        ("sort_order".to_string(), serde_json::json!(2)),
        ("auto".to_string(), serde_json::json!(1)),
        ("outcome".to_string(), serde_json::json!("done")),
        ("session_mode".to_string(), serde_json::json!("keep")),
    ];
    let write = db
        .apply_workflow_edge(&cells)
        .expect("the pull writer runs");
    assert!(
        matches!(write, ApplyWrite::Written { updated: false }),
        "a new edge is an insert: {write:?}"
    );
    let back = db
        .workflow_edge_cells_for_sync("edg_pulled-0001")
        .expect("the point read runs")
        .expect("the edge landed");
    let mode = back
        .iter()
        .find(|(name, _)| name == "session_mode")
        .and_then(|(_, value)| value.as_str())
        .expect("the session_mode cell");
    assert_eq!(mode, "keep", "the pulled session_mode reads back");
}

/// A pulled row whose `id` already exists locally under a DIFFERENT `space_path`
/// is REFUSED — the cross-Space collision guard, matching `apply_task`.
#[test]
fn a_cross_space_id_collision_is_refused() {
    let (_dir, db) = fresh();
    let space_a = "/home/tester/Coding/wf-v2-sync-space-a";
    let space_b = "/home/tester/Coding/wf-v2-sync-space-b";
    db.create_workflow_action(space_a, "sequence", None, "{}", None)
        .expect("an action writes in space A");
    let existing = db
        .workflow_actions_page_for_sync(None, 10)
        .expect("the reader pages");
    let id = existing[0].0.clone();

    let cells = vec![
        ("id".to_string(), serde_json::json!(id)),
        ("space_path".to_string(), serde_json::json!(space_b)),
        ("kind".to_string(), serde_json::json!("sequence")),
        ("config_json".to_string(), serde_json::json!("{}")),
    ];
    let write = db
        .apply_workflow_action(&cells)
        .expect("the pull writer runs");
    assert!(
        matches!(write, ApplyWrite::Rejected(_)),
        "a cross-Space collision on a globally unique id is refused: {write:?}"
    );
}

/// A pulled row missing a required key column is REFUSED, not written.
#[test]
fn a_pulled_row_missing_its_key_is_refused() {
    let (_dir, db) = fresh();
    let cells = vec![
        (
            "space_path".to_string(),
            serde_json::json!("/home/tester/Coding/x"),
        ),
        ("kind".to_string(), serde_json::json!("sequence")),
        ("config_json".to_string(), serde_json::json!("{}")),
        // `id` IS ABSENT.
    ];
    let write = db
        .apply_workflow_action(&cells)
        .expect("the pull writer runs");
    assert!(
        matches!(write, ApplyWrite::Rejected(_)),
        "a row with no `id` cell is refused: {write:?}"
    );
}

/// The dirty-mark helpers enqueue the expected record ids under the expected kinds.
#[test]
fn the_dirty_mark_helpers_enqueue_action_and_edge_markers() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/wf-v2-sync-dirty";
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(space, "doing", "Doing", None)
        .expect("a second stage writes");
    let action = db
        .create_workflow_action(space, "sequence", None, "{}", None)
        .expect("an action writes");
    let edge = db
        .upsert_workflow_edge(
            space, None, "stage", "todo", "out", "stage", "doing", false, None, "new", None,
        )
        .expect("an edge writes");

    // The CRUD verbs already marked both rows dirty. Read the queue back and confirm
    // the markers name the right record ids and kinds.
    let dirty = db.take_dirty(100).expect("the queue reads");
    let action_id = workflow_action_record_id(&action.id).expect("the action record id builds");
    let edge_id = workflow_edge_record_id(&edge.id).expect("the edge record id builds");
    assert!(
        dirty.iter().any(|(record, _)| record == &action_id),
        "the action's record id is on the dirty queue: {dirty:?}"
    );
    assert!(
        dirty.iter().any(|(record, _)| record == &edge_id),
        "the edge's record id is on the dirty queue: {dirty:?}"
    );

    // The `*_in` helpers are callable under a raw connection (the mirror and the
    // replacement paths use them inside transactions).
    let probe = rusqlite::Connection::open(db.path()).expect("a probe");
    mark_workflow_action_dirty_in(&probe, &action.id, space).expect("the helper runs");
    mark_workflow_edge_dirty_in(&probe, &edge.id, space).expect("the helper runs");
}

/// `set_stage_position` marks the stage dirty, so a canvas drag syncs.
#[test]
fn set_stage_position_marks_the_stage_dirty() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/wf-v2-sync-drag";
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    let record = crate::storage::stage_record_id(space, "todo").expect("the stage id builds");
    // Clear whatever the create marked, then drag.
    db.clear_dirty(&[&record]).expect("the queue clears");
    db.set_stage_position(space, "todo", Some((10.0, 20.0)))
        .expect("the drag writes");
    let dirty = db.take_dirty(100).expect("the queue reads");
    assert!(
        dirty.iter().any(|(r, _)| r == &record),
        "the stage drag is on the dirty queue: {dirty:?}"
    );
}

/// A wrong-Space delete is a no-op and publishes no global tombstones.
#[test]
fn no_op_deletes_do_not_publish_other_spaces_tombstones() {
    let (_dir, db) = fresh();
    let owner = "/home/tester/Coding/wf-v2-sync-owner";
    let other = "/home/tester/Coding/wf-v2-sync-other";
    let action = db
        .create_workflow_action(owner, "sequence", Some("Then"), "{}", None)
        .expect("the owner action writes");
    db.create_stage(owner, "todo", "To do", None)
        .expect("the owner stage writes");
    db.create_stage(owner, "doing", "Doing", None)
        .expect("the owner destination writes");
    let edge = db
        .upsert_workflow_edge(
            owner, None, "stage", "todo", "out", "action", &action.id, false, None, "new", None,
        )
        .expect("the owner edge writes");
    let dirty = db.take_dirty(100).expect("the fixture queue reads");
    let ids: Vec<&str> = dirty.iter().map(|(record, _)| record.as_str()).collect();
    db.clear_dirty(&ids).expect("the fixture queue drains");

    db.delete_workflow_edge(other, &edge.id)
        .expect("a wrong-Space delete is a no-op");
    db.delete_workflow_action(other, &action.id)
        .expect("a wrong-Space action delete is a no-op");

    assert!(
        db.get_workflow_graph(owner)
            .expect("the owner graph reads")
            .edges
            .iter()
            .any(|row| row.id == edge.id),
        "the owner edge survives the wrong-Space delete"
    );
    assert!(
        db.get_workflow_graph(owner)
            .expect("the owner graph reads")
            .actions
            .iter()
            .any(|row| row.id == action.id),
        "the owner action survives the wrong-Space delete"
    );
    assert!(
        db.take_dirty(100).expect("the queue reads").is_empty(),
        "a no-op delete publishes no action or edge tombstone"
    );
}

/// Every edge materialized by the lazy stage migration is marked dirty in its
/// transaction, not only the stage that triggered the migration.
#[test]
fn lazy_migration_marks_every_materialized_edge_dirty() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/wf-v2-sync-lazy-migration";
    db.create_stage(space, "todo", "To do", None)
        .expect("the first stage writes");
    db.create_stage(space, "doing", "Doing", None)
        .expect("the second stage writes");
    db.set_stage_next(space, "todo", &["doing".to_string()], &[None])
        .expect("a legacy transition writes");
    let legacy_stage = crate::storage::stage_record_id(space, "todo").expect("the stage id");
    let dirty = db.take_dirty(100).expect("the queue reads");
    let ids: Vec<&str> = dirty.iter().map(|(record, _)| record.as_str()).collect();
    db.clear_dirty(&ids).expect("the fixture queue drains");

    let graph = db
        .get_workflow_graph(space)
        .expect("the first graph read runs lazy migration");
    assert_eq!(graph.edges.len(), 1, "one legacy edge is materialized");
    let migrated = workflow_edge_record_id(&graph.edges[0].id).expect("the edge id builds");
    let dirty = db.take_dirty(100).expect("the migrated queue reads");
    assert!(
        dirty.iter().any(|(record, kind)| {
            record == &migrated && *kind == crate::lever::schema::RecordKind::WorkflowEdge
        }),
        "the migrated edge is dirty, not merely the stage that triggered migration: {dirty:?}"
    );
    assert!(
        !dirty.iter().any(|(record, _)| record == &legacy_stage),
        "the pre-existing stage marker was drained by the fixture"
    );
}

/// `replace_workflow_graph` marks every inserted action and edge dirty, inside the
/// same transaction as the writes.
#[test]
fn replace_workflow_graph_marks_every_inserted_row_dirty() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/wf-v2-sync-replace";
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(space, "doing", "Doing", None)
        .expect("a second stage writes");
    let actions = vec![crate::storage::WorkflowActionInput {
        id: Some("act_replace-0001".to_string()),
        kind: "sequence".to_string(),
        label: Some("Replace Then".to_string()),
        config_json: "{}".to_string(),
        position_x: None,
        position_y: None,
    }];
    let edges = vec![crate::storage::WorkflowEdgeInput {
        id: Some("edg_replace-0001".to_string()),
        source_kind: "stage".to_string(),
        source_id: "todo".to_string(),
        source_port: "out".to_string(),
        target_kind: "action".to_string(),
        target_id: "act_replace-0001".to_string(),
        sort_order: 0,
        auto: false,
        outcome: None,
        session_mode: "new".to_string(),
    }];
    db.replace_workflow_graph(space, &actions, &edges)
        .expect("the replacement writes");
    let dirty = db.take_dirty(100).expect("the queue reads");
    let action_id =
        workflow_action_record_id("act_replace-0001").expect("the action record id builds");
    let edge_id = workflow_edge_record_id("edg_replace-0001").expect("the edge record id builds");
    assert!(
        dirty.iter().any(|(record, _)| record == &action_id),
        "the replaced action is on the dirty queue: {dirty:?}"
    );
    assert!(
        dirty.iter().any(|(record, _)| record == &edge_id),
        "the replaced edge is on the dirty queue: {dirty:?}"
    );
}

/// `resync_stage_mirrors_for_space` recomputes the mirror WITHOUT marking `stages`
/// dirty — the pull-time path must not echo the receiver's own records back.
#[test]
fn the_pull_time_mirror_resync_does_not_remark_stages_dirty() {
    let (_dir, db) = fresh();
    let space = "/home/tester/Coding/wf-v2-sync-resync";
    db.create_stage(space, "todo", "To do", None)
        .expect("a stage writes");
    db.create_stage(space, "doing", "Doing", None)
        .expect("a second stage writes");
    // A pulled edge lands directly through the writer (as a pull would).
    let cells = vec![
        ("id".to_string(), serde_json::json!("edg_resync-0001")),
        ("space_path".to_string(), serde_json::json!(space)),
        ("source_kind".to_string(), serde_json::json!("stage")),
        ("source_id".to_string(), serde_json::json!("todo")),
        ("source_port".to_string(), serde_json::json!("out")),
        ("target_kind".to_string(), serde_json::json!("stage")),
        ("target_id".to_string(), serde_json::json!("doing")),
        ("sort_order".to_string(), serde_json::json!(0)),
        ("auto".to_string(), serde_json::json!(0)),
        ("outcome".to_string(), serde_json::Value::Null),
        ("session_mode".to_string(), serde_json::json!("new")),
    ];
    db.apply_workflow_edge(&cells)
        .expect("the pulled edge lands");
    // Clear everything the local writes marked, then resync as a pull would.
    let dirty = db.take_dirty(100).expect("the queue reads");
    let ids: Vec<&str> = dirty.iter().map(|(record, _)| record.as_str()).collect();
    db.clear_dirty(&ids).expect("the queue clears");

    db.resync_stage_mirrors_for_space(space)
        .expect("the mirror resync runs");
    let dirty = db.take_dirty(100).expect("the queue reads");
    let stage_record =
        crate::storage::stage_record_id(space, "todo").expect("the stage record id builds");
    assert!(
        !dirty.iter().any(|(record, _)| record == &stage_record),
        "the pull-time resync does NOT re-mark the mirrored stage dirty: {dirty:?}"
    );
}
