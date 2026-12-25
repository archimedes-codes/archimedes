//! Tests for portable Space identity: persistence, derivation, collisions and
//! explicit linking.

use crate::storage::db::*;

const SYNC_KEY: &str = "git:example.com/team/shared";

fn canonical_path(path: &std::path::Path) -> String {
    std::fs::canonicalize(path)
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| path.to_string_lossy().into_owned())
}

fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-space-sync-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("db opens");
    (dir, db)
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("git must be installed");
    assert!(status.success(), "git {args:?} failed");
}

#[test]
fn opening_a_db_creates_the_space_sync_link_table() {
    let (_dir, db) = fresh();
    let conn = db.conn.lock().expect("db mutex poisoned");
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'space_sync_links'",
            [],
            |row| row.get(0),
        )
        .expect("sync link table exists");
    assert_eq!(count, 1);
}

#[test]
fn ensure_persists_one_stable_opaque_key_for_a_plain_folder() {
    let (dir, db) = fresh();
    let space = dir.join("plain-folder");
    std::fs::create_dir_all(&space).expect("space folder");
    let path = canonical_path(&space);
    let first = db.ensure_space_sync_key(&path).expect("ensure");
    assert!(
        first.starts_with("spc_"),
        "non-git folder gets an opaque key: {first}"
    );
    assert_eq!(
        db.ensure_space_sync_key(&path).expect("ensure again"),
        first
    );
    assert_eq!(
        db.space_sync_key_for(&path).expect("lookup"),
        Some(first.clone())
    );
    assert_eq!(
        db.local_space_path_for_sync_key(&first).expect("reverse"),
        Some(path.clone())
    );
    let links = db.list_space_sync_links().expect("list");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].space_path, path);
    assert_eq!(links[0].sync_key, first);
}

#[test]
fn upserting_a_real_space_automatically_persists_its_link() {
    let (dir, db) = fresh();
    let space = dir.join("opened-space");
    std::fs::create_dir_all(&space).expect("space folder");
    let path = space.to_string_lossy().into_owned();

    db.upsert_space(&path, false).expect("space upsert");
    let key = db
        .space_sync_key_for(&path)
        .expect("lookup")
        .expect("linked");
    assert!(key.starts_with("spc_"));
    assert_eq!(db.ensure_space_sync_key(&path).expect("stable"), key);
}

#[test]
fn a_git_checkout_derives_the_normalized_remote_key() {
    let (dir, db) = fresh();
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).expect("repo folder");
    git(&repo, &["init", "-b", "main"]);
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:example-org/example-repo.git",
        ],
    );
    let path = repo.to_string_lossy().into_owned();

    let key = db.ensure_space_sync_key(&path).expect("ensure");
    assert_eq!(key, "git:github.com/example-org/example-repo");
}

#[test]
fn a_worktree_gets_a_distinct_opaque_key_even_with_the_same_remote() {
    let (dir, db) = fresh();
    let repo = dir.join("repo");
    let worktree = dir.join("worktree");
    std::fs::create_dir_all(&repo).expect("repo folder");
    git(&repo, &["init", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "hi\n").expect("readme");
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-m", "init"]);
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example-org/example-repo.git",
        ],
    );
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "feature/sync",
            worktree.to_str().expect("path"),
        ],
    );

    let primary = repo.to_string_lossy().into_owned();
    let linked = worktree.to_string_lossy().into_owned();
    let primary_key = db.ensure_space_sync_key(&primary).expect("primary");
    let worktree_key = db.ensure_space_sync_key(&linked).expect("worktree");
    assert_eq!(primary_key, "git:github.com/example-org/example-repo");
    assert_ne!(
        primary_key, worktree_key,
        "a worktree never shares the primary key"
    );
    assert!(
        worktree_key.starts_with("spc_"),
        "worktree gets an opaque key: {worktree_key}"
    );
}

#[test]
fn a_second_local_clone_of_the_same_remote_gets_a_unique_fallback_key() {
    let (dir, db) = fresh();
    for name in ["clone-one", "clone-two"] {
        let repo = dir.join(name);
        std::fs::create_dir_all(&repo).expect("repo folder");
        git(&repo, &["init", "-b", "main"]);
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                "git@github.com:example-org/example-repo.git",
            ],
        );
        let path = repo.to_string_lossy().into_owned();
        db.ensure_space_sync_key(&path).expect("ensure");
    }
    let links = db.list_space_sync_links().expect("list");
    assert_eq!(links.len(), 2);
    assert_ne!(links[0].sync_key, links[1].sync_key, "keys never collide");
    assert_eq!(
        links
            .iter()
            .filter(|link| link.sync_key == "git:github.com/example-org/example-repo")
            .count(),
        1,
        "only one local clone may claim the deterministic remote key"
    );
    assert_eq!(
        links
            .iter()
            .filter(|link| link.sync_key.starts_with("spc_"))
            .count(),
        1,
        "the colliding clone falls back to an opaque key"
    );
}

#[test]
fn set_space_sync_key_validates_and_rejects_cross_space_collisions() {
    let (_dir, db) = fresh();
    let link = db
        .set_space_sync_key("/tmp/space-sync-a", "git:github.com/example-org/shared")
        .expect("set a");
    assert_eq!(link.sync_key, "git:github.com/example-org/shared");

    let error = db
        .set_space_sync_key("/tmp/space-sync-b", "git:github.com/example-org/shared")
        .expect_err("a second Space cannot claim the same key");
    assert!(error.to_string().contains("already linked"));

    for invalid in ["", "bad\u{1}key", &"x".repeat(129)] {
        assert!(db.set_space_sync_key("/tmp/space-sync-b", invalid).is_err());
    }
}

#[test]
fn space_config_round_trips_only_portable_board_policy() {
    let (dir, db) = fresh();
    let local = dir.path().join("config-checkout");
    std::fs::create_dir_all(&local).expect("local checkout");
    let local = canonical_path(&local);
    db.upsert_space(&local, true).expect("trusted local space");
    db.set_space_sync_key(&local, SYNC_KEY).expect("link");
    db.set_board_strict(&local, true).expect("strict on");
    db.set_auto_guards(&local, Some(7), Some(2.5))
        .expect("guards");

    let cells = db
        .space_config_cells_for_sync(&local)
        .expect("config cells");
    let names: Vec<&str> = cells.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "space_sync_key",
            "board_strict",
            "auto_max_steps",
            "auto_ceiling_usd"
        ]
    );
    assert!(!names.contains(&"path"));
    assert!(!names.contains(&"trusted"));
    assert!(!names.contains(&"sort_order"));

    let remote = dir.path().join("remote-checkout");
    std::fs::create_dir_all(&remote).expect("remote checkout");
    let remote = canonical_path(&remote);
    db.upsert_space(&remote, true)
        .expect("trusted remote space");
    db.set_space_sync_key(&remote, "git:example.com/team/other")
        .expect("other link");
    db.reorder_spaces(&[remote.clone(), local.clone()])
        .expect("order");
    db.apply_space_config(&cells).expect("apply config");
    assert!(db.board_strict(&local).expect("strict"));
    assert!(db
        .space_trusted(std::path::Path::new(&local))
        .expect("trust stays local"));
    assert!(db
        .space_trusted(std::path::Path::new(&remote))
        .expect("other trust stays local"));
    let order = db.list_spaces().expect("spaces");
    assert_eq!(order[0].path, remote, "sort_order stays local");
    let guards = db.auto_guards(&local).expect("guards");
    assert_eq!(guards.max_steps, Some(7));
    assert_eq!(guards.ceiling_usd, Some(2.5));
}

#[test]
fn unlinked_space_config_parks_without_touching_local_policy() {
    let (_dir, db) = fresh();
    let cells = vec![
        ("space_sync_key".to_string(), serde_json::json!(SYNC_KEY)),
        ("board_strict".to_string(), serde_json::json!(1)),
        ("auto_max_steps".to_string(), serde_json::json!(3)),
        ("auto_ceiling_usd".to_string(), serde_json::json!(4.0)),
    ];
    assert!(matches!(
        db.apply_space_config(&cells),
        Ok(crate::storage::ApplyWrite::Parked)
    ));
}

#[test]
fn custom_keys_resolve_only_through_explicit_links() {
    let (dir, db) = fresh();
    let custom = "team-shared-key";
    let unlinked = "spc_not-a-link";
    let cells = |key: &str| {
        vec![
            ("space_sync_key".to_string(), serde_json::json!(key)),
            ("board_strict".to_string(), serde_json::json!(1)),
        ]
    };

    assert!(matches!(
        db.apply_space_config(&cells(custom)),
        Ok(crate::storage::ApplyWrite::Parked)
    ));
    assert!(matches!(
        db.apply_space_config(&cells(unlinked)),
        Ok(crate::storage::ApplyWrite::Parked)
    ));

    let local = dir.path().join("custom-key-space");
    std::fs::create_dir_all(&local).expect("local checkout");
    let local = canonical_path(&local);
    db.upsert_space(&local, false).expect("space row");
    db.set_space_sync_key(&local, custom)
        .expect("explicit link");
    assert!(matches!(
        db.apply_space_config(&cells(custom)),
        Ok(crate::storage::ApplyWrite::Written { .. })
    ));
    assert!(db.board_strict(&local).expect("strict"));
}

#[test]
fn space_config_missing_space_row_is_a_refusal_not_a_permanent_park() {
    let (_dir, db) = fresh();
    db.set_space_sync_key("/tmp/missing-config-space", "custom-missing")
        .expect("link without spaces row");
    let cells = vec![
        (
            "space_sync_key".to_string(),
            serde_json::json!("custom-missing"),
        ),
        ("board_strict".to_string(), serde_json::json!(1)),
        ("auto_max_steps".to_string(), serde_json::json!(3)),
        ("auto_ceiling_usd".to_string(), serde_json::json!(4.0)),
    ];
    assert!(matches!(
        db.apply_space_config(&cells),
        Ok(crate::storage::ApplyWrite::Rejected(_))
    ));
}

#[test]
fn portable_tombstones_use_payload_identity_for_unscoped_rows() {
    let (dir, db) = fresh();
    let local = dir.path().join("payload-delete-space");
    std::fs::create_dir_all(&local).expect("local checkout");
    let local = canonical_path(&local);
    db.upsert_space(&local, false).expect("space row");
    db.set_space_sync_key(&local, "custom-payload-delete")
        .expect("explicit link");
    let stage = db
        .create_stage(&local, "todo", "To do", None)
        .expect("stage");
    let task = db
        .create_task(&local, "Card", None, Some("todo"))
        .expect("task");
    let _ = stage;
    db.write_artifact(&task.id, "plan", "# Plan")
        .expect("artifact");

    let artifact_id = crate::storage::artifact_record_id(&task.id, "plan").expect("artifact id");
    let cells = vec![(
        "space_sync_key".to_string(),
        serde_json::json!("custom-payload-delete"),
    )];
    assert_eq!(
        db.local_tombstone_id_with_cells(
            crate::lever::schema::RecordKind::TaskArtifact,
            &artifact_id,
            Some(&cells),
        )
        .expect("resolve"),
        Some(artifact_id)
    );
}

#[test]
fn space_config_tombstone_resets_only_the_linked_local_policy() {
    let (dir, db) = fresh();
    let local = dir.path().join("config-delete-space");
    std::fs::create_dir_all(&local).expect("local checkout");
    let local = canonical_path(&local);
    db.upsert_space(&local, true).expect("space row");
    db.set_space_sync_key(&local, "custom-config-delete")
        .expect("explicit link");
    db.set_board_strict(&local, true).expect("strict");
    db.set_auto_guards(&local, Some(4), Some(2.0))
        .expect("guards");

    let wire = crate::lever::ids::record_id(
        crate::lever::schema::RecordKind::SpaceConfig,
        &["", "custom-config-delete"],
    )
    .expect("wire id");
    let answer = db.apply_tombstone(&wire).expect("apply tombstone");
    assert!(matches!(answer, crate::storage::ApplyWrite::Deleted { .. }));
    assert!(!db.board_strict(&local).expect("strict reset"));
    let guards = db.auto_guards(&local).expect("guards reset");
    assert_eq!(guards.max_steps, None);
    assert_eq!(guards.ceiling_usd, None);
    assert!(db
        .space_trusted(std::path::Path::new(&local))
        .expect("trust"));
}

#[test]
fn setting_a_link_resets_only_parked_records_for_that_sync_key() {
    let (_dir, db) = fresh();
    let record_id = "task\u{1}git:github.com/example-org/parked\u{1}tsk_1";
    let unrelated_id = "task\u{1}git:github.com/example-org/unrelated\u{1}tsk_2";
    for id in [record_id, unrelated_id] {
        db.park(
            id,
            crate::lever::schema::RecordKind::Task,
            "cGF5bG9hZA==",
            "unlinked",
        )
        .expect("park");
        db.bump_parked_attempts(id).expect("bump");
        assert_eq!(db.parked_attempts(id).expect("attempts"), Some(2));
    }

    db.set_space_sync_key("/tmp/space-sync-park", "git:github.com/example-org/parked")
        .expect("link");
    assert_eq!(db.parked_attempts(record_id).expect("attempts"), Some(0));
    assert_eq!(
        db.parked_attempts(unrelated_id).expect("attempts"),
        Some(2),
        "an unrelated Space's retry counter is untouched"
    );
}

#[test]
fn payload_only_parked_records_reset_by_their_explicit_portable_key() {
    let (_dir, db) = fresh();
    let record_id = "task_artifact\u{1}\u{1}tsk_1\u{1}plan";
    db.park_with_sync_key(
        record_id,
        crate::lever::schema::RecordKind::TaskArtifact,
        "cGF5bG9hZA==",
        "unlinked payload Space",
        Some("team/custom-key"),
    )
    .expect("park with key");
    db.bump_parked_attempts(record_id).expect("bump");
    assert_eq!(
        db.parked_sync_key(record_id).expect("stored key"),
        Some("team/custom-key".to_string())
    );

    db.set_space_sync_key("/tmp/payload-park-space", "team/custom-key")
        .expect("link");
    assert_eq!(db.parked_attempts(record_id).expect("attempts"), Some(0));
}

#[test]
fn canonical_stage_marker_reads_a_raw_stored_stage_for_push() {
    let (dir, db) = fresh();
    let space = dir.join("raw-marker-stage");
    std::fs::create_dir_all(&space).expect("space folder");
    let canonical = canonical_path(&space);
    let raw = space.join("nested").join("..").display().to_string();
    std::fs::create_dir_all(&raw).expect("raw parent resolves");
    db.create_stage(&raw, "todo", "To do", None)
        .expect("raw stage");
    let task = db
        .create_task(&raw, "Raw card", None, Some("todo"))
        .expect("raw task");
    db.upsert_space(&canonical, false).expect("space row");
    let key = db
        .set_space_sync_key(&canonical, SYNC_KEY)
        .expect("link")
        .sync_key;

    // This is the marker shape produced when the canonical Space key writes a
    // legacy raw-spelled Stage row. The push must read the raw primary key,
    // then convert the resulting row to the portable identity.
    let marker = crate::lever::ids::record_id(
        crate::lever::schema::RecordKind::Stage,
        &["", &canonical, "todo"],
    )
    .expect("canonical marker");
    let parts = crate::lever::ids::split_record_id(&marker).expect("marker parts");
    let local = db
        .local_record_parts_for_push(crate::lever::schema::RecordKind::Stage, &parts, None)
        .expect("resolve the raw Stage row");
    assert_eq!(local.components, vec![raw.clone(), "todo".to_string()]);
    let portable_parts = crate::lever::ids::split_record_id(
        &crate::lever::ids::record_id(
            crate::lever::schema::RecordKind::Stage,
            &["", SYNC_KEY, "todo"],
        )
        .expect("portable marker"),
    )
    .expect("portable marker parts");
    let local = db
        .local_record_parts_for_push(
            crate::lever::schema::RecordKind::Stage,
            &portable_parts,
            None,
        )
        .expect("resolve a portable marker to the raw Stage row");
    assert_eq!(local.components, vec![raw.clone(), "todo".to_string()]);

    for marker in [
        crate::lever::ids::record_id(
            crate::lever::schema::RecordKind::Task,
            &[&canonical, &task.id],
        )
        .expect("canonical Task marker"),
        crate::lever::ids::record_id(
            crate::lever::schema::RecordKind::Task,
            &[SYNC_KEY, &task.id],
        )
        .expect("portable Task marker"),
    ] {
        let parts = crate::lever::ids::split_record_id(&marker).expect("Task marker parts");
        let local = db
            .local_record_parts_for_push(crate::lever::schema::RecordKind::Task, &parts, None)
            .expect("resolve the raw Task row");
        assert_eq!(local.subject, raw);
        assert_eq!(local.components, vec![task.id.clone()]);
    }

    let row = crate::lever::sync::seal::CorpusRow::of(
        crate::lever::schema::RecordKind::Stage,
        local.components,
        db.stages_page_for_sync(&raw, "", 100)
            .expect("raw Stage corpus read")
            .into_iter()
            .find(|((space, slug), _)| space == &raw && slug == "todo")
            .expect("raw Stage row")
            .1,
    );
    let portable = db.portable_corpus_row(&row).expect("portable row");
    assert_eq!(portable.components(), &[key, "todo".to_string()]);
    assert_eq!(
        portable.cell_text("space_sync_key"),
        Some(SYNC_KEY),
        "the raw local path is not leaked into the portable payload"
    );
}

#[test]
fn automatic_linking_remarks_raw_equivalent_board_rows() {
    let (dir, db) = fresh();
    let space = dir.join("raw-auto-link-space");
    std::fs::create_dir_all(&space).expect("space folder");
    let canonical = canonical_path(&space);
    let raw = space.join("nested").join("..").display().to_string();
    std::fs::create_dir_all(&raw).expect("raw parent resolves");

    db.create_stage(&raw, "todo", "To do", None)
        .expect("raw stage");
    let task = db
        .create_task(&raw, "Raw card", None, Some("todo"))
        .expect("raw task");
    db.write_artifact(&task.id, "plan", "# Plan")
        .expect("artifact");
    db.upsert_space(&canonical, false).expect("space row");
    {
        let conn = db.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "DELETE FROM space_sync_links WHERE space_path = ?1",
            [&canonical],
        )
        .expect("drop the automatic link for a fresh ensure");
    }
    let before = db.take_dirty_snapshot().expect("dirty snapshot");
    db.clear_dirty_versions(&before).expect("clear fixtures");

    db.ensure_space_sync_key(&canonical)
        .expect("automatic link");
    let dirty = db.take_dirty_snapshot().expect("dirty rows");
    for kind in [
        crate::lever::schema::RecordKind::Task,
        crate::lever::schema::RecordKind::Stage,
        crate::lever::schema::RecordKind::TaskArtifact,
    ] {
        assert!(
            dirty.iter().any(|entry| entry.kind == kind),
            "raw equivalent row is re-marked: {kind:?}"
        );
    }
}

#[test]
fn automatic_linking_remarks_existing_board_rows_and_resets_parked_attempts() {
    let (dir, db) = fresh();
    let space = dir.join("auto-link-space");
    std::fs::create_dir_all(&space).expect("space folder");
    git(&space, &["init", "-b", "main"]);
    git(
        &space,
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:example-org/auto-link.git",
        ],
    );
    let path = std::fs::canonicalize(&space)
        .expect("canonical space")
        .display()
        .to_string();

    // Pre-existing board rows exist BEFORE the automatic link is established.
    db.upsert_space(&path, false).expect("space row");
    let stage = db
        .create_stage(&path, "todo", "To do", None)
        .expect("stage");
    let task = db
        .create_task(&path, "Card", None, Some("todo"))
        .expect("task");
    db.write_artifact(&task.id, "plan", "# Plan")
        .expect("artifact");
    let _ = stage;

    // Clear the dirty queue so only the link operation's own marks are visible.
    let before = db.take_dirty_snapshot().expect("dirty snapshot");
    db.clear_dirty_versions(&before).expect("clear fixtures");

    // The derived key for this git remote is deterministic.
    let derived = "git:github.com/example-org/auto-link";
    // A parked record scoped to the key this Space will automatically derive.
    let record_id = format!("task\u{1}{derived}\u{1}tsk_parked");
    db.park(
        &record_id,
        crate::lever::schema::RecordKind::Task,
        "cGF5bG9hZA==",
        "unlinked",
    )
    .expect("park");
    db.bump_parked_attempts(&record_id).expect("bump");
    assert_eq!(db.parked_attempts(&record_id).expect("attempts"), Some(2));

    // Drop any link row the upsert may have created so the NEXT ensure
    // re-derives and re-links from scratch (the automatic-linking path).
    {
        let conn = db.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "DELETE FROM space_sync_links WHERE space_path = ?1",
            [&path],
        )
        .expect("drop the link row");
    }
    let before = db.take_dirty_snapshot().expect("dirty snapshot");
    db.clear_dirty_versions(&before)
        .expect("clear fixtures again");

    let key = db.ensure_space_sync_key(&path).expect("re-ensure");
    assert_eq!(key, derived, "the re-link derives the same key");

    // The automatic link must remark every pre-existing board row...
    let dirty = db.take_dirty_snapshot().expect("dirty rows");
    let kinds: Vec<_> = dirty.iter().map(|entry| entry.kind).collect();
    assert!(
        kinds.contains(&crate::lever::schema::RecordKind::Task),
        "the Task row is re-marked dirty: {kinds:?}"
    );
    assert!(
        kinds.contains(&crate::lever::schema::RecordKind::Stage),
        "the Stage row is re-marked dirty: {kinds:?}"
    );
    assert!(
        kinds.contains(&crate::lever::schema::RecordKind::TaskArtifact),
        "the artifact row is re-marked dirty: {kinds:?}"
    );
    // ...and reset the parked attempts scoped to the derived key.
    assert_eq!(
        db.parked_attempts(&record_id).expect("attempts"),
        Some(0),
        "parked attempts reset by the automatic link"
    );
}
