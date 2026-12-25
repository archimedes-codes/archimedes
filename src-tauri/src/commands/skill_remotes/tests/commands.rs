//! Tests for the install / update / remove Rust seams (`*_in` functions).
//!
//! These exercise the full git-clone → discover → sync → registry pipeline
//! against local `file://` upstreams, without a Tauri `State`.

use std::fs;

use super::support::{git, init_skill_repo};
use crate::commands::skill_remotes::commands::{
    install_skill_remote_in, list_skill_remotes_in, remove_skill_remote_in, update_skill_remote_in,
};

#[test]
fn install_update_and_remove_syncs_skills_and_agents_from_git_remote() {
    let tmp = tempfile::tempdir().unwrap();
    let upstream = tmp.path().join("upstream-kit");
    let remotes_root = tmp.path().join("skill-remotes");
    let agents_root = tmp.path().join(".agents");
    init_skill_repo(&upstream);

    let remote_url = format!("file://{}", upstream.display());

    // 1. Install
    let installed =
        install_skill_remote_in(&remotes_root, &agents_root, &remote_url, None).unwrap();
    assert_eq!(installed.installed_skills, vec!["alpha"]);
    assert_eq!(installed.installed_agents, vec!["scout.md"]);
    assert_eq!(installed.installed_workflows, vec!["ralph-full"]);
    assert!(installed.commit.is_some());
    assert!(agents_root.join("skills/alpha/SKILL.md").is_file());
    assert!(agents_root.join("agents/scout.md").is_file());
    // The workflow is copied as a regular file with the upstream content.
    let installed_workflow = agents_root.join("workflows/ralph-full/workflow.json");
    assert!(installed_workflow.is_file());
    assert_eq!(
        fs::read_to_string(&installed_workflow).unwrap(),
        "{\"name\":\"Ralph Full v1\"}"
    );

    // Duplicate install is refused cleanly.
    assert!(install_skill_remote_in(&remotes_root, &agents_root, &remote_url, None).is_err());

    // 2. Upstream updates alpha, adds beta, removes scout.md, updates the
    //    workflow to v2 and adds a second workflow.
    fs::write(
        upstream.join("skills/alpha/SKILL.md"),
        "---\nname: alpha\ndescription: Alpha v2\n---\nAlpha body v2\n",
    )
    .unwrap();
    fs::create_dir_all(upstream.join("skills/beta")).unwrap();
    fs::write(
        upstream.join("skills/beta/SKILL.md"),
        "---\nname: beta\ndescription: Beta\n---\nBeta body\n",
    )
    .unwrap();
    fs::remove_file(upstream.join("agents/scout.md")).unwrap();
    fs::write(
        upstream.join("workflows/ralph-full/workflow.json"),
        "{\"name\":\"Ralph Full v2\"}",
    )
    .unwrap();
    fs::create_dir_all(upstream.join("workflows/team-flow")).unwrap();
    fs::write(
        upstream.join("workflows/team-flow/workflow.json"),
        "{\"name\":\"Team Flow\"}",
    )
    .unwrap();
    git(&upstream, &["add", "-A"]);
    git(&upstream, &["commit", "-m", "v2"]);

    let updated = update_skill_remote_in(&remotes_root, &agents_root, &installed.id).unwrap();
    assert_eq!(updated.installed_skills, vec!["alpha", "beta"]);
    assert!(updated.installed_agents.is_empty());
    assert_eq!(updated.installed_workflows, vec!["ralph-full", "team-flow"]);
    assert_ne!(updated.commit, installed.commit);
    let alpha_body = fs::read_to_string(agents_root.join("skills/alpha/SKILL.md")).unwrap();
    assert!(alpha_body.contains("Alpha body v2"));
    assert!(agents_root.join("skills/beta/SKILL.md").is_file());
    assert!(!agents_root.join("agents/scout.md").exists());
    // The owned workflow was updated in place...
    assert_eq!(
        fs::read_to_string(&installed_workflow).unwrap(),
        "{\"name\":\"Ralph Full v2\"}"
    );
    assert!(agents_root
        .join("workflows/team-flow/workflow.json")
        .is_file());

    // 2b. Upstream v3 removes the team-flow workflow entirely: the stale
    //     owned slug is cleaned up on update.
    fs::remove_file(upstream.join("workflows/team-flow/workflow.json")).unwrap();
    git(&upstream, &["add", "-A"]);
    git(&upstream, &["commit", "-m", "v3 drop team-flow"]);
    let updated = update_skill_remote_in(&remotes_root, &agents_root, &installed.id).unwrap();
    assert_eq!(updated.installed_workflows, vec!["ralph-full"]);
    assert!(
        !agents_root.join("workflows/team-flow").exists(),
        "stale owned workflow must be removed"
    );

    // 3. Remove cleans up synced skills, agents, and workflows & registry.
    //    An extra user file inside the owned workflow directory must be
    //    preserved (no bare recursive deletion).
    let extra = agents_root.join("workflows/ralph-full/NOTES.md");
    fs::write(&extra, "user notes").unwrap();
    remove_skill_remote_in(&remotes_root, &agents_root, &installed.id).unwrap();
    assert!(!agents_root.join("skills/alpha").exists());
    assert!(!agents_root.join("skills/beta").exists());
    // workflow.json is deleted; the extra user file survives and the slug
    // directory is therefore kept.
    assert!(!agents_root
        .join("workflows/ralph-full/workflow.json")
        .exists());
    assert!(
        extra.exists(),
        "extra user files must be preserved on removal"
    );
    assert!(list_skill_remotes_in(&remotes_root).unwrap().is_empty());
}

#[test]
fn installs_root_level_agent_only_repo_while_skipping_docs() {
    let tmp = tempfile::tempdir().unwrap();
    let upstream = tmp.path().join("agent-pack");
    let remotes_root = tmp.path().join("skill-remotes");
    let agents_root = tmp.path().join(".agents");
    fs::create_dir_all(&upstream).unwrap();
    fs::write(upstream.join("README.md"), "# Agent Pack\n").unwrap();
    fs::write(upstream.join("NOTES.md"), "No frontmatter here\n").unwrap();
    fs::write(
        upstream.join("reviewer.md"),
        "---\nname: reviewer\ndescription: Reviews code\n---\nPrompt\n",
    )
    .unwrap();
    git(&upstream, &["init", "-b", "main"]);
    git(&upstream, &["add", "."]);
    git(&upstream, &["commit", "-m", "initial"]);

    let remote_url = format!("file://{}", upstream.display());
    let installed =
        install_skill_remote_in(&remotes_root, &agents_root, &remote_url, None).unwrap();
    assert!(installed.installed_skills.is_empty());
    assert_eq!(installed.installed_agents, vec!["reviewer.md"]);
    assert!(agents_root.join("agents/reviewer.md").is_file());
    assert!(!agents_root.join("agents/README.md").exists());
    assert!(!agents_root.join("agents/NOTES.md").exists());
}

/// An UNOWNED destination collision must be refused before any write: the
/// pre-existing user-authored content is left unchanged and the error names
/// the slug. The repository also carries a second, fresh workflow that must
/// NOT be written either — every destination is preflighted before any write.
#[test]
fn refuses_unowned_destination_workflow_collision_without_touching_content() {
    let tmp = tempfile::tempdir().unwrap();
    let upstream = tmp.path().join("upstream-kit");
    let remotes_root = tmp.path().join("skill-remotes");
    let agents_root = tmp.path().join(".agents");
    init_skill_repo(&upstream);
    // The upstream ships two workflows.
    for (slug, body) in [
        ("ralph-full", "{\"name\":\"Ralph Full v1\"}"),
        ("fresh-flow", "{\"name\":\"Fresh Flow\"}"),
    ] {
        let dir = upstream.join("workflows").join(slug);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("workflow.json"), body).unwrap();
    }
    git(&upstream, &["add", "."]);
    git(&upstream, &["commit", "-m", "add workflows"]);

    // A user-authored workflow already sits at the colliding destination.
    let user_dir = agents_root.join("workflows").join("ralph-full");
    fs::create_dir_all(&user_dir).unwrap();
    let user_file = user_dir.join("workflow.json");
    fs::write(&user_file, "{\"name\":\"User Authored\"}").unwrap();

    let remote_url = format!("file://{}", upstream.display());
    let err = install_skill_remote_in(&remotes_root, &agents_root, &remote_url, None)
        .expect_err("an unowned destination collision must be refused");
    assert!(
        err.contains("ralph-full"),
        "the refusal must name the slug — got: {err}"
    );

    // The pre-existing destination is byte-for-byte unchanged...
    assert_eq!(
        fs::read_to_string(&user_file).unwrap(),
        "{\"name\":\"User Authored\"}"
    );
    // ...and the fresh workflow was NOT written either: preflight covers every
    // destination before any write happens.
    assert!(
        !agents_root.join("workflows/fresh-flow").exists(),
        "no workflow may be written before all collision preflights pass"
    );
    // ...and no registry row was saved.
    assert!(list_skill_remotes_in(&remotes_root).unwrap().is_empty());
}

/// Cross-remote ownership: remote B may not install or update onto a slug
/// owned by remote A, even when B's own list also claims it. The owned
/// content is left unchanged and B's registry row is not saved.
#[test]
fn refuses_cross_remote_workflow_collision_and_preserves_owner_content() {
    let tmp = tempfile::tempdir().unwrap();
    let remotes_root = tmp.path().join("skill-remotes");
    let agents_root = tmp.path().join(".agents");

    // Remote A owns the workflow slug.
    let upstream_a = tmp.path().join("upstream-a");
    init_skill_repo(&upstream_a);
    let url_a = format!("file://{}", upstream_a.display());
    let remote_a = install_skill_remote_in(&remotes_root, &agents_root, &url_a, None).unwrap();
    assert_eq!(remote_a.installed_workflows, vec!["ralph-full"]);
    let owned_file = agents_root.join("workflows/ralph-full/workflow.json");
    assert_eq!(
        fs::read_to_string(&owned_file).unwrap(),
        "{\"name\":\"Ralph Full v1\"}"
    );

    // Remote B ships the SAME slug with different content.
    let upstream_b = tmp.path().join("upstream-b");
    init_skill_repo(&upstream_b);
    fs::write(
        upstream_b.join("workflows/ralph-full/workflow.json"),
        "{\"name\":\"Ralph Full from B\"}",
    )
    .unwrap();
    git(&upstream_b, &["add", "."]);
    git(&upstream_b, &["commit", "-m", "b variant"]);
    let url_b = format!("file://{}", upstream_b.display());

    // B's INSTALL is refused: the destination exists and B does not own it.
    let err = install_skill_remote_in(&remotes_root, &agents_root, &url_b, None)
        .expect_err("cross-remote owned slug must be refused on install");
    assert!(
        err.contains("ralph-full"),
        "error must name the slug: {err}"
    );
    assert_eq!(
        fs::read_to_string(&owned_file).unwrap(),
        "{\"name\":\"Ralph Full v1\"}",
        "remote A's owned content must be unchanged"
    );
    assert_eq!(list_skill_remotes_in(&remotes_root).unwrap().len(), 1);

    // B installs a DIFFERENT repo first so it has a registry row, then B's
    // upstream is changed to claim A's slug and B's UPDATE is refused too.
    let upstream_c = tmp.path().join("upstream-c");
    init_skill_repo(&upstream_c);
    // Remove the colliding workflow from C so the install succeeds.
    fs::remove_file(upstream_c.join("workflows/ralph-full/workflow.json")).unwrap();
    git(&upstream_c, &["add", "-A"]);
    git(&upstream_c, &["commit", "-m", "no workflows"]);
    let url_c = format!("file://{}", upstream_c.display());
    let remote_c = install_skill_remote_in(&remotes_root, &agents_root, &url_c, None).unwrap();
    assert!(remote_c.installed_workflows.is_empty());

    // C's upstream now ships ralph-full with new content; the update must be
    // refused because remote A owns that slug.
    fs::create_dir_all(upstream_c.join("workflows/ralph-full")).unwrap();
    fs::write(
        upstream_c.join("workflows/ralph-full/workflow.json"),
        "{\"name\":\"Ralph Full from C\"}",
    )
    .unwrap();
    git(&upstream_c, &["add", "-A"]);
    git(&upstream_c, &["commit", "-m", "claim A slug"]);
    let err = update_skill_remote_in(&remotes_root, &agents_root, &remote_c.id)
        .expect_err("cross-remote owned slug must be refused on update");
    assert!(
        err.contains("ralph-full"),
        "error must name the slug: {err}"
    );
    assert_eq!(
        fs::read_to_string(&owned_file).unwrap(),
        "{\"name\":\"Ralph Full v1\"}",
        "remote A's owned content must be unchanged after refused update"
    );
    // The registry row for C is unchanged: no new workflow registered.
    let entries = list_skill_remotes_in(&remotes_root).unwrap();
    let row_c = entries.iter().find(|e| e.id == remote_c.id).unwrap();
    assert!(
        row_c.installed_workflows.is_empty(),
        "refused update must not register the workflow"
    );
}

/// A workflow whose upstream source is a symlink, or past the 1 MiB bound,
/// is skipped at discovery; the repository is still valid via its other
/// assets and no destination is created for the skipped slug.
#[test]
fn skips_linked_and_oversized_workflow_sources_during_install() {
    let tmp = tempfile::tempdir().unwrap();
    let upstream = tmp.path().join("upstream-kit");
    let remotes_root = tmp.path().join("skill-remotes");
    let agents_root = tmp.path().join(".agents");
    init_skill_repo(&upstream);

    // A symlinked workflow.json source (committed as a symlink by git).
    let target = tmp.path().join("elsewhere.json");
    fs::write(&target, "{\"name\":\"Elsewhere\"}").unwrap();
    let linked_dir = upstream.join("workflows").join("linked-flow");
    fs::create_dir_all(&linked_dir).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, linked_dir.join("workflow.json")).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&target, linked_dir.join("workflow.json")).unwrap();

    // A regular source past the 1 MiB bound.
    let huge_dir = upstream.join("workflows").join("huge-flow");
    fs::create_dir_all(&huge_dir).unwrap();
    let mut file = fs::File::create(huge_dir.join("workflow.json")).unwrap();
    use std::io::Write as _;
    let chunk = vec![b'a'; 64 * 1024];
    for _ in 0..((crate::commands::workflow_file_store::WORKFLOW_SCAN_READ_LIMIT
        / (chunk.len() as u64))
        + 16)
    {
        file.write_all(&chunk).unwrap();
    }
    drop(file);

    git(&upstream, &["add", "-A"]);
    git(
        &upstream,
        &["commit", "-m", "add linked and huge workflows"],
    );

    let remote_url = format!("file://{}", upstream.display());
    let installed =
        install_skill_remote_in(&remotes_root, &agents_root, &remote_url, None).unwrap();
    // Only the valid ralph-full workflow is registered; the linked and
    // oversized sources are skipped, not installed.
    assert_eq!(installed.installed_workflows, vec!["ralph-full"]);
    assert!(!agents_root.join("workflows/linked-flow").exists());
    assert!(!agents_root.join("workflows/huge-flow").exists());
    assert!(agents_root
        .join("workflows/ralph-full/workflow.json")
        .is_file());
}

/// A symlinked destination workflow directory is refused on update even for
/// an owned slug: the guard fires before any write and the link target is
/// left untouched.
#[test]
fn refuses_symlinked_destination_workflow_directory_on_owned_update() {
    let tmp = tempfile::tempdir().unwrap();
    let upstream = tmp.path().join("upstream-kit");
    let remotes_root = tmp.path().join("skill-remotes");
    let agents_root = tmp.path().join(".agents");
    init_skill_repo(&upstream);
    let remote_url = format!("file://{}", upstream.display());
    let installed =
        install_skill_remote_in(&remotes_root, &agents_root, &remote_url, None).unwrap();
    assert_eq!(installed.installed_workflows, vec!["ralph-full"]);

    // Replace the owned destination directory with a symlink to an outbox.
    let outbox = tmp.path().join("outbox");
    fs::create_dir_all(&outbox).unwrap();
    let planted = outbox.join("workflow.json");
    fs::write(&planted, "ORIGINAL").unwrap();
    let dst_dir = agents_root.join("workflows/ralph-full");
    fs::remove_file(dst_dir.join("workflow.json")).unwrap();
    fs::remove_dir(&dst_dir).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outbox, &dst_dir).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&outbox, &dst_dir).unwrap();

    // Upstream v2 changes the workflow content.
    fs::write(
        upstream.join("workflows/ralph-full/workflow.json"),
        "{\"name\":\"Ralph Full v2\"}",
    )
    .unwrap();
    git(&upstream, &["add", "-A"]);
    git(&upstream, &["commit", "-m", "v2"]);

    let err = update_skill_remote_in(&remotes_root, &agents_root, &installed.id)
        .expect_err("a symlinked destination directory must be refused");
    assert!(err.contains("symlink"), "unexpected refusal: {err}");
    assert_eq!(
        fs::read_to_string(&planted).unwrap(),
        "ORIGINAL",
        "the write must not follow the planted link"
    );
    // The registry row still lists the workflow from the successful install.
    let entries = list_skill_remotes_in(&remotes_root).unwrap();
    assert_eq!(entries[0].installed_workflows, vec!["ralph-full"]);
}

/// A write failure mid-sync rolls back only the files/directories created by
/// this operation, leaves pre-existing destinations untouched, and does not
/// save a new registry row or register any new workflow.
#[test]
fn write_failure_rolls_back_created_workflows_and_keeps_registry_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let upstream = tmp.path().join("upstream-kit");
    let remotes_root = tmp.path().join("skill-remotes");
    let agents_root = tmp.path().join(".agents");
    init_skill_repo(&upstream);
    // Add a second workflow so the sync writes two files.
    fs::create_dir_all(upstream.join("workflows/team-flow")).unwrap();
    fs::write(
        upstream.join("workflows/team-flow/workflow.json"),
        "{\"name\":\"Team Flow\"}",
    )
    .unwrap();
    git(&upstream, &["add", "."]);
    git(&upstream, &["commit", "-m", "add team-flow"]);

    // Plant an UNWRITABLE destination: a regular FILE where the workflows
    // root directory should be. `create_dir_all` fails on it, which is the
    // write error under test. Pre-existing content must be untouched.
    fs::create_dir_all(&agents_root).unwrap();
    let blocker = agents_root.join("workflows");
    fs::write(&blocker, "user file, do not delete").unwrap();

    let remote_url = format!("file://{}", upstream.display());
    let err = install_skill_remote_in(&remotes_root, &agents_root, &remote_url, None)
        .expect_err("the blocked workflows root must fail the write");
    assert!(!err.is_empty());

    // The blocker file is untouched (never removed by rollback).
    assert_eq!(
        fs::read_to_string(&blocker).unwrap(),
        "user file, do not delete"
    );
    // No workflow directory or file was created.
    assert!(!agents_root.join("workflows/ralph-full").exists());
    assert!(!agents_root.join("workflows/team-flow").exists());
    // The registry is unchanged: no row was saved.
    assert!(list_skill_remotes_in(&remotes_root).unwrap().is_empty());
}
