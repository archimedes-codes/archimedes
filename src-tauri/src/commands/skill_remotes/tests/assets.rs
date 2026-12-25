//! Tests for repository asset discovery and sync (`assets.rs`).
//!
//! Mirror child of the `assets.rs` production module (ADR 0113). The discovery
//! and copy/sync behavior is pinned end-to-end by the install/update/remove
//! tests in `commands.rs`; this child exists so the test tree mirrors the
//! production tree child-for-child.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use super::support::symlink_to;
use crate::commands::skill_remotes::assets::{
    discover_repo_assets, sync_workflows_to_agents_dir_with_save, RepoAssets,
};
use crate::commands::workflow_file_store::{save_workflow_file_guarded, WORKFLOW_SCAN_READ_LIMIT};
fn write_workflow(repo: &Path, slug: &str, content: &str) {
    let dir = repo.join("workflows").join(slug);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("workflow.json"), content).unwrap();
}

/// A planted symlink appearing after preflight must survive rollback. The
/// first workflow saves successfully; immediately before the second save the
/// test plants `workflow.json`, and the real guarded save refuses it. The old
/// post-save `symlink_metadata` tracking would classify that link as a file
/// created by this operation and delete it during rollback.
#[test]
fn planted_symlink_after_preflight_survives_partial_write_rollback() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    write_workflow(&repo, "first-flow", "{\"name\":\"First\"}");
    write_workflow(&repo, "second-flow", "{\"name\":\"Second\"}");
    let workflows = vec![
        ("first-flow".to_string(), repo.join("workflows/first-flow")),
        (
            "second-flow".to_string(),
            repo.join("workflows/second-flow"),
        ),
    ];
    let agents_root = tmp.path().join(".agents");
    let target = tmp.path().join("planted-target.json");
    fs::write(&target, "ORIGINAL").unwrap();
    let planted_link = agents_root.join("workflows/second-flow/workflow.json");
    let mut saves = 0;

    let result = sync_workflows_to_agents_dir_with_save(
        &agents_root,
        &workflows,
        &[],
        &HashSet::new(),
        |dir, content| {
            saves += 1;
            if saves == 2 {
                fs::create_dir_all(dir).unwrap();
                symlink_to(&target, &dir.join("workflow.json"));
            }
            save_workflow_file_guarded(dir, content)
        },
    );

    assert!(result.is_err(), "the planted link must be refused");
    assert_eq!(saves, 2, "the second save must actually be attempted");
    assert!(
        !agents_root.join("workflows/first-flow").exists(),
        "the first newly created workflow must be rolled back"
    );
    assert!(
        fs::symlink_metadata(&planted_link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "rollback must never remove a pre-existing planted symlink"
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "ORIGINAL");
    assert!(
        planted_link.parent().unwrap().is_dir(),
        "the directory containing the planted link must be preserved"
    );
}

/// A repository holding ONLY workflows is a valid asset source: discovery must
/// find the direct-child `workflows/<slug>/workflow.json` files.
#[test]
fn discovers_workflow_only_repository() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    write_workflow(&repo, "ralph-full", "{\"name\":\"Ralph Full\"}");
    write_workflow(&repo, "team-flow", "{\"name\":\"Team Flow\"}");

    let RepoAssets {
        skills,
        agents,
        workflows,
    } = discover_repo_assets(&repo, "owner/workflows");
    assert!(skills.is_empty());
    assert!(agents.is_empty());
    let slugs: Vec<&str> = workflows.iter().map(|(slug, _)| slug.as_str()).collect();
    assert_eq!(slugs, vec!["ralph-full", "team-flow"]);
    for (slug, dir) in &workflows {
        assert!(
            dir.join("workflow.json").is_file(),
            "missing source for {slug}"
        );
    }
}

/// Source discovery skips everything that is not a real, bounded, regular,
/// UTF-8 `workflow.json` under a valid direct-child slug directory.
#[test]
fn skips_invalid_linked_oversized_and_nested_workflow_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();

    // Control: a plain valid workflow must be discovered.
    write_workflow(&repo, "plain-flow", "{\"name\":\"Plain\"}");

    // Invalid slugs: uppercase, leading hyphen, double hyphen, too long.
    write_workflow(&repo, "Ralph", "{}");
    write_workflow(&repo, "-leading", "{}");
    write_workflow(&repo, "a--b", "{}");
    write_workflow(&repo, &"a".repeat(81), "{}");

    // A symlinked slug DIRECTORY must be skipped even though its target holds a
    // valid workflow.json.
    let elsewhere = tmp.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("workflow.json"), "{\"name\":\"Elsewhere\"}").unwrap();
    symlink_to(&elsewhere, &repo.join("workflows").join("linked-dir"));

    // A symlinked workflow.json FILE must be skipped.
    let linked_file_dir = repo.join("workflows").join("linked-file");
    fs::create_dir_all(&linked_file_dir).unwrap();
    symlink_to(
        &elsewhere.join("workflow.json"),
        &linked_file_dir.join("workflow.json"),
    );

    // A regular workflow.json past the 1 MiB bound must be skipped, not read.
    let huge_dir = repo.join("workflows").join("huge-flow");
    fs::create_dir_all(&huge_dir).unwrap();
    let mut file = fs::File::create(huge_dir.join("workflow.json")).unwrap();
    use std::io::Write as _;
    let chunk = vec![b'a'; 64 * 1024];
    for _ in 0..((WORKFLOW_SCAN_READ_LIMIT / (chunk.len() as u64)) + 16) {
        file.write_all(&chunk).unwrap();
    }
    drop(file);

    // Nested/extra files are ignored: a nested slug directory and a slug
    // directory without a workflow.json contribute nothing.
    let nested = repo.join("workflows").join("outer").join("inner");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("workflow.json"), "{}").unwrap();
    fs::create_dir_all(repo.join("workflows").join("no-json")).unwrap();
    fs::write(repo.join("workflows").join("notes.md"), "not a workflow").unwrap();

    let RepoAssets { workflows, .. } = discover_repo_assets(&repo, "owner/workflows");
    let slugs: Vec<&str> = workflows.iter().map(|(slug, _)| slug.as_str()).collect();
    assert_eq!(
        slugs,
        vec!["plain-flow"],
        "only the plain valid workflow may be discovered — got {slugs:?}"
    );
}
