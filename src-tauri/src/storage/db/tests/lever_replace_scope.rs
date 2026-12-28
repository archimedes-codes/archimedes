//! Replace scope-resolution subject: child records whose parent Task belongs to an
//! unlinked, machine-local Space must be preserved and must never be written into or
//! deleted from the authenticated user's synced corpus.

use super::lever_replace_support::{fresh, live, read_col, LOCAL_SPACE, SPACE};
use crate::lever::schema::RecordKind;

/// A child record (TaskArtifact) whose parent Task is in an UNLINKED (machine-local)
/// Space is PRESERVED, never written into the synced corpus. The old code defaulted
/// such children to InScope and would update/delete rows belonging to a machine-local
/// parent.
#[test]
fn a_child_of_an_unlinked_parent_task_is_preserved_not_written() {
    let (_dir, db) = fresh();
    // A machine-local (unlinked) Space with a Task and an artifact.
    db.upsert_space(LOCAL_SPACE, false)
        .expect("a local space writes");
    db.create_stage(LOCAL_SPACE, "local", "Local", None)
        .expect("a local stage writes");
    let local_card = db
        .create_task(LOCAL_SPACE, "Local card", None, Some("local"))
        .expect("a local task writes");
    db.write_artifact(&local_card.id, "notes", "local notes")
        .expect("a local artifact writes");

    // A linked (in-scope) Space whose snapshot is EMPTY — everything in scope is
    // absent remotely and would be deleted. The machine-local child must survive.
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
    let scoped_card = db
        .create_task(space, "Scoped card", None, Some("todo"))
        .expect("a scoped task writes");
    db.write_artifact(&scoped_card.id, "notes", "scoped notes")
        .expect("a scoped artifact writes");

    // An empty snapshot for the linked Space: the scoped task and its artifact are
    // absent and deleted; the machine-local child is preserved.
    let outcome = db
        .replace_corpus("user-0123456789abcdef", 100, vec![])
        .expect("the replacement runs");
    assert!(outcome.deleted >= 1, "in-scope rows were deleted");

    // The machine-local artifact survives.
    assert!(
        read_col(
            &db,
            "SELECT 1 FROM task_artifacts WHERE task_id = ?1 AND key = ?2",
            &[&local_card.id, &"notes"],
        )
        .is_some(),
        "a child of a machine-local parent Task is preserved"
    );
    assert!(
        read_col(&db, "SELECT 1 FROM tasks WHERE id = ?1", &[&local_card.id]).is_some(),
        "the machine-local parent Task is preserved"
    );
}

/// A remote TaskArtifact record whose parent Task is in an UNLINKED Space is NOT
/// written. The old code resolved the child's scope to InScope (empty string) and
/// would upsert it, corrupting a machine-local parent's children.
#[test]
fn a_remote_child_of_an_unlinked_parent_is_not_upserted() {
    let (_dir, db) = fresh();
    // A machine-local Space with a parent Task.
    db.upsert_space(LOCAL_SPACE, false)
        .expect("a local space writes");
    db.create_stage(LOCAL_SPACE, "local", "Local", None)
        .expect("a local stage writes");
    let local_card = db
        .create_task(LOCAL_SPACE, "Local card", None, Some("local"))
        .expect("a local task writes");

    // A linked Space whose snapshot carries a child record for the machine-local
    // parent. The child must be REFUSED (machine-local), not written.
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

    // A remote artifact record naming the machine-local parent Task.
    let artifact_record_id = crate::lever::ids::record_id(
        RecordKind::TaskArtifact,
        &["", &local_card.id, "remote-key"],
    )
    .expect("the artifact record id");
    let artifact_cells = vec![
        ("task_id".to_string(), serde_json::json!(local_card.id)),
        ("key".to_string(), serde_json::json!("remote-key")),
        ("markdown".to_string(), serde_json::json!("remote content")),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        (
            "updated_at".to_string(),
            serde_json::json!(1_800_000_000_000i64),
        ),
    ];
    let outcome = db
        .replace_corpus(
            "user-0123456789abcdef",
            100,
            vec![live(
                &artifact_record_id,
                RecordKind::TaskArtifact,
                artifact_cells,
            )],
        )
        .expect("the replacement runs");
    assert_eq!(
        outcome.applied, 0,
        "a child of an unlinked parent is not applied"
    );
    assert!(
        read_col(
            &db,
            "SELECT 1 FROM task_artifacts WHERE task_id = ?1 AND key = ?2",
            &[&local_card.id, &"remote-key"],
        )
        .is_none(),
        "the machine-local parent's child is NOT written"
    );
}

/// A remote RemoteTaskSession record whose parent Task is in an UNLINKED Space is
/// NOT written, same predicate as TaskArtifact.
#[test]
fn a_remote_session_of_an_unlinked_parent_is_not_upserted() {
    let (_dir, db) = fresh();
    db.upsert_space(LOCAL_SPACE, false)
        .expect("a local space writes");
    db.create_stage(LOCAL_SPACE, "local", "Local", None)
        .expect("a local stage writes");
    let local_card = db
        .create_task(LOCAL_SPACE, "Local card", None, Some("local"))
        .expect("a local task writes");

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

    let session_record_id = crate::lever::ids::record_id(
        RecordKind::RemoteTaskSession,
        &["", &local_card.id, "dev-1", "sess-1"],
    )
    .expect("the session record id");
    let session_cells = vec![
        ("task_id".to_string(), serde_json::json!(local_card.id)),
        ("device_id".to_string(), serde_json::json!("dev-1")),
        ("device_name".to_string(), serde_json::json!("Test Device")),
        ("session_id".to_string(), serde_json::json!("sess-1")),
        ("status".to_string(), serde_json::json!("running")),
        (
            "updated_at".to_string(),
            serde_json::json!(1_800_000_000_000i64),
        ),
    ];
    let outcome = db
        .replace_corpus(
            "user-0123456789abcdef",
            100,
            vec![live(
                &session_record_id,
                RecordKind::RemoteTaskSession,
                session_cells,
            )],
        )
        .expect("the replacement runs");
    assert_eq!(
        outcome.applied, 0,
        "a session child of an unlinked parent is not applied"
    );
    assert!(
        read_col(
            &db,
            "SELECT 1 FROM remote_task_sessions WHERE task_id = ?1",
            &[&local_card.id],
        )
        .is_none(),
        "the machine-local parent's session is NOT written"
    );
}

/// A local child row of an UNLINKED parent Task is NOT deleted by an empty snapshot.
/// The old code defaulted the child's scope to empty string and treated it as InScope.
#[test]
fn a_local_child_of_an_unlinked_parent_is_not_deleted_by_absent_pass() {
    let (_dir, db) = fresh();
    db.upsert_space(LOCAL_SPACE, false)
        .expect("a local space writes");
    db.create_stage(LOCAL_SPACE, "local", "Local", None)
        .expect("a local stage writes");
    let local_card = db
        .create_task(LOCAL_SPACE, "Local card", None, Some("local"))
        .expect("a local task writes");
    db.write_artifact(&local_card.id, "notes", "local notes")
        .expect("a local artifact writes");
    db.upsert_remote_task_session(&crate::storage::RemoteTaskSessionRow {
        task_id: local_card.id.clone(),
        device_id: "dev-1".to_string(),
        device_name: "Test".to_string(),
        session_id: "sess-1".to_string(),
        stage_slug: None,
        status: "running".to_string(),
        updated_at: 1_800_000_000_000,
    })
    .expect("a local session writes");

    // A linked Space with an empty snapshot — the absent-row pass runs for all kinds.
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

    let _outcome = db
        .replace_corpus("user-0123456789abcdef", 100, vec![])
        .expect("the replacement runs");

    // Both machine-local children survive.
    assert!(
        read_col(
            &db,
            "SELECT 1 FROM task_artifacts WHERE task_id = ?1",
            &[&local_card.id],
        )
        .is_some(),
        "the machine-local artifact is preserved"
    );
    assert!(
        read_col(
            &db,
            "SELECT 1 FROM remote_task_sessions WHERE task_id = ?1",
            &[&local_card.id],
        )
        .is_some(),
        "the machine-local session is preserved"
    );
}
