//! Tests for the install / update / remove Rust seams (`*_in` functions).
//!
//! These exercise the full git-clone → discover → sync → registry pipeline
//! against local `file://` upstreams, without a Tauri `State`.

use std::fs;

use super::support::{git, init_skill_repo};
use crate::commands::skill_remotes::commands::{
    install_skill_remote_in, list_skill_remotes_in, remove_skill_remote_in, update_skill_remote_in,
};
use crate::commands::skill_remotes::registry::{
    canonical_official_kit_url, save_registry, SkillRemoteDto,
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

    let remote_url = format!("file://{}", upstream.display());
    let installed =
        install_skill_remote_in(&remotes_root, &agents_root, &remote_url, None).unwrap();
    assert_eq!(
        installed.installed_workflows,
        vec!["ralph-full", "team-flow"]
    );
    let registry_before = fs::read_to_string(remotes_root.join("registry.json")).unwrap();

    // Start with both owned destinations absent so this update creates both
    // directories. The first write succeeds; the second destination's
    // workflow.json is a directory, so fs::write fails after create_dir_all.
    // This is a real I/O failure, not a permissions assumption.
    for slug in ["ralph-full", "team-flow"] {
        let dir = agents_root.join("workflows").join(slug);
        fs::remove_file(dir.join("workflow.json")).unwrap();
        fs::remove_dir(&dir).unwrap();
    }
    let failing_file = agents_root.join("workflows/team-flow/workflow.json");
    fs::create_dir_all(&failing_file).unwrap();
    fs::write(failing_file.join("keep.txt"), "pre-existing user content").unwrap();

    // Make the upstream content different so a successful update would be
    // observable; the failed update must leave the registry byte-identical.
    fs::write(
        upstream.join("workflows/ralph-full/workflow.json"),
        "{\"name\":\"Ralph Full v2\"}",
    )
    .unwrap();
    git(&upstream, &["add", "."]);
    git(&upstream, &["commit", "-m", "change ralph-full"]);

    let err = update_skill_remote_in(&remotes_root, &agents_root, &installed.id)
        .expect_err("a directory at workflow.json must fail the final write");
    assert!(
        err.contains("Failed to write"),
        "the failure must come from the write, not preflight: {err}"
    );

    // The first workflow was created by this operation and is rolled back.
    assert!(
        !agents_root.join("workflows/ralph-full").exists(),
        "the successfully written first workflow must be removed"
    );
    // The second directory was pre-existing and contains user content; it
    // must not be recursively removed, and its planted content is preserved.
    assert!(failing_file.is_dir());
    assert_eq!(
        fs::read_to_string(failing_file.join("keep.txt")).unwrap(),
        "pre-existing user content"
    );
    assert_eq!(
        fs::read_to_string(remotes_root.join("registry.json")).unwrap(),
        registry_before,
        "the failed update must not change the registry"
    );
    let entries = list_skill_remotes_in(&remotes_root).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].installed_workflows,
        vec!["ralph-full", "team-flow"]
    );
}

/// A sole exact legacy official-kit row (any accepted GitHub URL spelling) is
/// migrated IN PLACE on the next install: same id, same branch/commit/
/// timestamps, same owned skills/agents/workflows — only `name` and `url`
/// become the canonical `archimedes-codes/workflows` identity. The existing
/// mirror's `origin` is re-pointed at the canonical URL, and re-installing the
/// canonical kit (in any URL spelling) is refused as a duplicate rather than
/// creating a second row. The duplicate refusal happens BEFORE any network
/// fetch/clone, so no network is needed.
#[test]
fn migrates_sole_legacy_official_row_on_install_preserving_id_and_ownership() {
    let tmp = tempfile::tempdir().unwrap();
    let remotes_root = tmp.path().join("skill-remotes");
    let agents_root = tmp.path().join(".agents");

    // Seed a legacy row exactly as an old install would have written it,
    // with a real local mirror whose origin points at the legacy GitHub URL.
    let legacy_url = "https://github.com/archimedes-codes/skills.git";
    let legacy = SkillRemoteDto {
        id: "archimedes-codes-skills".to_string(),
        name: "archimedes-codes/skills".to_string(),
        url: legacy_url.to_string(),
        branch: None,
        commit: Some("abc1234".to_string()),
        installed_skills: vec!["alpha".to_string()],
        installed_agents: vec!["scout.md".to_string()],
        installed_workflows: vec!["ralph-full".to_string()],
        installed_at: 1733180000000,
        updated_at: 1733180000000,
    };
    save_registry(&remotes_root, std::slice::from_ref(&legacy)).unwrap();
    let mirror = remotes_root.join("repos").join(&legacy.id);
    fs::create_dir_all(&mirror).unwrap();
    git(&mirror, &["init", "-b", "main"]);
    git(&mirror, &["remote", "add", "origin", legacy_url]);

    // list remains read-only: the legacy row is untouched by listing.
    let listed = list_skill_remotes_in(&remotes_root).unwrap();
    assert_eq!(listed[0].url, legacy_url);
    assert_eq!(listed[0].name, "archimedes-codes/skills");

    // Entering the legacy spelling must canonicalize the requested URL before
    // duplicate detection. Migration alone is not enough: without this, the
    // requested legacy identity no longer matches the migrated row and a
    // second official row can be installed.
    let err = install_skill_remote_in(&remotes_root, &agents_root, legacy_url, None)
        .expect_err("the legacy spelling must be canonicalized before duplicate detection");
    assert!(
        err.contains("already installed"),
        "duplicate refusal expected — got: {err}"
    );
    let entries = list_skill_remotes_in(&remotes_root).unwrap();
    assert_eq!(
        entries.len(),
        1,
        "legacy input must not create a second row"
    );
    assert_eq!(entries[0].url, canonical_official_kit_url());

    // Installing the canonical kit triggers lazy migration, then refuses the
    // canonical URL as a duplicate of the just-migrated row — before any
    // network access.
    let err = install_skill_remote_in(
        &remotes_root,
        &agents_root,
        canonical_official_kit_url(),
        None,
    )
    .expect_err("the migrated legacy row makes the canonical kit a duplicate");
    assert!(
        err.contains("already installed"),
        "duplicate refusal expected — got: {err}"
    );

    // The registry row was migrated in place: id/branch/timestamps/ownership
    // preserved, only name+url canonicalized. No second row was created.
    let entries = list_skill_remotes_in(&remotes_root).unwrap();
    assert_eq!(entries.len(), 1, "migration must not create a second row");
    let row = &entries[0];
    assert_eq!(row.id, legacy.id);
    assert_eq!(row.branch, legacy.branch);
    assert_eq!(row.commit, legacy.commit);
    assert_eq!(row.installed_at, legacy.installed_at);
    assert_eq!(row.updated_at, legacy.updated_at);
    assert_eq!(row.installed_skills, legacy.installed_skills);
    assert_eq!(row.installed_agents, legacy.installed_agents);
    assert_eq!(row.installed_workflows, legacy.installed_workflows);
    assert_eq!(row.name, "archimedes-codes/workflows");
    assert_eq!(row.url, canonical_official_kit_url());

    // The existing mirror's origin was re-pointed at the canonical URL.
    // Read the raw config value: the environment's git `insteadOf` rule
    // rewrites `https://github.com/` on `remote get-url` output.
    let config = fs::read_to_string(mirror.join(".git/config")).unwrap();
    assert!(
        config.contains(&format!("url = {}", canonical_official_kit_url())),
        "origin must be re-pointed at the canonical URL — config: {config}"
    );

    // Installing the canonical kit in ANY other spelling is also refused as
    // a duplicate — the normalized identity helper catches all spellings.
    for spelling in [
        "https://github.com/archimedes-codes/workflows",
        "git@github.com:archimedes-codes/workflows.git",
        "https://GitHub.com/Archimedes-Codes/Workflows.git",
    ] {
        let err = install_skill_remote_in(&remotes_root, &agents_root, spelling, None)
            .expect_err("canonical duplicate must be refused before any fetch");
        assert!(
            err.contains("already installed"),
            "duplicate refusal must be the normalized-URL one — got: {err}"
        );
    }
    assert_eq!(
        list_skill_remotes_in(&remotes_root).unwrap().len(),
        1,
        "no additional row may be created for any canonical URL spelling"
    );
}

/// The same in-place migration happens on UPDATE when the only official row
/// is the legacy one: the row is canonicalized and the mirror origin
/// re-pointed BEFORE the fetch. The update uses a branch that does not exist
/// on the canonical repo so the fetch fails deterministically (no network
/// dependency) — but the migration is already persisted by then, with id,
/// branch, timestamps, and ownership all preserved.
#[test]
fn migrates_legacy_row_on_update_before_fetch_and_persists_migration() {
    let tmp = tempfile::tempdir().unwrap();
    let remotes_root = tmp.path().join("skill-remotes");
    let agents_root = tmp.path().join(".agents");

    let legacy_url = "git@github.com:archimedes-codes/skills.git";
    let missing_branch = "nonexistent-branch-for-migration-test";
    let legacy = SkillRemoteDto {
        id: "archimedes-codes-skills".to_string(),
        name: "archimedes-codes/skills".to_string(),
        url: legacy_url.to_string(),
        branch: Some(missing_branch.to_string()),
        commit: Some("abc1234".to_string()),
        installed_skills: vec!["alpha".to_string()],
        installed_agents: vec!["scout.md".to_string()],
        installed_workflows: vec!["ralph-full".to_string()],
        installed_at: 1733180000000,
        updated_at: 1733180000000,
    };
    save_registry(&remotes_root, std::slice::from_ref(&legacy)).unwrap();
    let mirror = remotes_root.join("repos").join(&legacy.id);
    fs::create_dir_all(&mirror).unwrap();
    git(&mirror, &["init", "-b", "main"]);
    git(&mirror, &["remote", "add", "origin", legacy_url]);

    // The update migrates first, then the fetch of the nonexistent branch
    // fails — the migration is already persisted by then.
    let err = update_skill_remote_in(&remotes_root, &agents_root, &legacy.id)
        .expect_err("fetching a nonexistent branch must fail after migration");
    assert!(!err.is_empty());

    let entries = list_skill_remotes_in(&remotes_root).unwrap();
    assert_eq!(entries.len(), 1);
    let row = &entries[0];
    assert_eq!(row.id, legacy.id, "id must be preserved");
    assert_eq!(row.branch, legacy.branch, "branch must be preserved");
    assert_eq!(row.commit, legacy.commit, "commit must be preserved");
    assert_eq!(row.installed_at, legacy.installed_at);
    assert_eq!(row.updated_at, legacy.updated_at);
    assert_eq!(
        row.installed_skills, legacy.installed_skills,
        "ownership preserved by migration (fetch failed before any sync)"
    );
    assert_eq!(row.installed_agents, legacy.installed_agents);
    assert_eq!(row.installed_workflows, legacy.installed_workflows);
    assert_eq!(row.name, "archimedes-codes/workflows");
    assert_eq!(row.url, canonical_official_kit_url());

    // The mirror origin was re-pointed at the canonical URL before the fetch.
    // Read the raw config value: the environment's git `insteadOf` rule
    // rewrites `https://github.com/` on `remote get-url` output.
    let config = fs::read_to_string(mirror.join(".git/config")).unwrap();
    assert!(
        config.contains(&format!("url = {}", canonical_official_kit_url())),
        "origin must be re-pointed at the canonical URL — config: {config}"
    );
}

/// When BOTH an exact legacy and an exact canonical official row already
/// exist, install/update of the official kit returns a conflict naming both
/// ids and leaves both rows, both mirrors, and all assets completely untouched —
/// no automatic merge or deletion. Unrelated repositories remain usable, and
/// the read-only list simply returns both rows.
#[test]
fn dual_official_rows_do_not_block_unrelated_repository_install_and_update() {
    let tmp = tempfile::tempdir().unwrap();
    let remotes_root = tmp.path().join("skill-remotes");
    let agents_root = tmp.path().join(".agents");
    let official = |id: &str, url: &str| SkillRemoteDto {
        id: id.to_string(),
        name: url.to_string(),
        url: url.to_string(),
        branch: None,
        commit: None,
        installed_skills: vec![],
        installed_agents: vec![],
        installed_workflows: vec![],
        installed_at: 1,
        updated_at: 1,
    };
    save_registry(
        &remotes_root,
        &[
            official(
                "archimedes-codes-skills",
                "https://github.com/archimedes-codes/skills.git",
            ),
            official("archimedes-codes-workflows", canonical_official_kit_url()),
        ],
    )
    .unwrap();

    let upstream = tmp.path().join("custom-kit");
    init_skill_repo(&upstream);
    let custom_url = format!("file://{}", upstream.display());
    let custom = install_skill_remote_in(&remotes_root, &agents_root, &custom_url, None)
        .expect("a dual official pair must not block an unrelated install");
    assert_eq!(list_skill_remotes_in(&remotes_root).unwrap().len(), 3);

    fs::create_dir_all(upstream.join("skills/beta")).unwrap();
    fs::write(
        upstream.join("skills/beta/SKILL.md"),
        "---\nname: beta\ndescription: Beta\n---\nBeta\n",
    )
    .unwrap();
    git(&upstream, &["add", "."]);
    git(&upstream, &["commit", "-m", "add beta"]);
    update_skill_remote_in(&remotes_root, &agents_root, &custom.id)
        .expect("a dual official pair must not block an unrelated update");
    assert_eq!(list_skill_remotes_in(&remotes_root).unwrap().len(), 3);
}

#[test]
fn registry_save_failure_rolls_back_new_workflows_and_allows_retry() {
    let tmp = tempfile::tempdir().unwrap();
    let upstream = tmp.path().join("upstream-kit");
    let remotes_root = tmp.path().join("skill-remotes");
    let agents_root = tmp.path().join(".agents");
    init_skill_repo(&upstream);
    let remote_url = format!("file://{}", upstream.display());
    let installed =
        install_skill_remote_in(&remotes_root, &agents_root, &remote_url, None).unwrap();

    // Add a new workflow and remove an existing one upstream, so the failed
    // update exercises both new-path rollback and stale-file restoration.
    fs::create_dir_all(upstream.join("workflows/new-flow")).unwrap();
    fs::write(
        upstream.join("workflows/new-flow/workflow.json"),
        "{\"name\":\"New Flow\"}",
    )
    .unwrap();
    fs::remove_file(upstream.join("workflows/ralph-full/workflow.json")).unwrap();
    git(&upstream, &["add", "."]);
    git(&upstream, &["commit", "-m", "add new workflow"]);
    let registry = remotes_root.join("registry.json");
    let saved = fs::read_to_string(&registry).unwrap();
    fs::remove_file(&registry).unwrap();
    fs::create_dir(&registry).unwrap();

    let err = update_skill_remote_in(&remotes_root, &agents_root, &installed.id)
        .expect_err("the registry save must fail after workflow mutation");
    assert!(!err.is_empty());
    assert!(
        !agents_root.join("workflows/new-flow").exists(),
        "a failed registry save must roll back the newly written workflow"
    );
    assert!(
        agents_root
            .join("workflows/ralph-full/workflow.json")
            .is_file(),
        "a failed registry save must restore a workflow deleted by stale cleanup"
    );
    fs::remove_dir(&registry).unwrap();
    fs::write(&registry, saved).unwrap();

    let retried = update_skill_remote_in(&remotes_root, &agents_root, &installed.id)
        .expect("the retry must succeed after the registry save failure is fixed");
    assert!(retried
        .installed_workflows
        .contains(&"new-flow".to_string()));
    assert!(agents_root
        .join("workflows/new-flow/workflow.json")
        .is_file());
}

#[test]
fn dual_legacy_and_canonical_official_rows_conflict_without_any_mutation() {
    let tmp = tempfile::tempdir().unwrap();
    let remotes_root = tmp.path().join("skill-remotes");
    let agents_root = tmp.path().join(".agents");

    let legacy_url = "https://github.com/archimedes-codes/skills.git";

    let legacy = SkillRemoteDto {
        id: "archimedes-codes-skills".to_string(),
        name: "archimedes-codes/skills".to_string(),
        url: legacy_url.to_string(),
        branch: None,
        commit: Some("abc1234".to_string()),
        installed_skills: vec!["alpha".to_string()],
        installed_agents: vec!["scout.md".to_string()],
        installed_workflows: vec!["ralph-full".to_string()],
        installed_at: 1733180000000,
        updated_at: 1733180000000,
    };
    let canonical = SkillRemoteDto {
        id: "archimedes-codes-workflows".to_string(),
        name: "archimedes-codes/workflows".to_string(),
        url: canonical_official_kit_url().to_string(),
        branch: None,
        commit: Some("def5678".to_string()),
        installed_skills: vec!["beta".to_string()],
        installed_agents: vec![],
        installed_workflows: vec![],
        installed_at: 1733180001000,
        updated_at: 1733180001000,
    };
    save_registry(&remotes_root, &[legacy.clone(), canonical.clone()]).unwrap();

    // Both mirrors exist with origins that must remain untouched.
    let legacy_mirror = remotes_root.join("repos").join(&legacy.id);
    fs::create_dir_all(&legacy_mirror).unwrap();
    git(&legacy_mirror, &["init", "-b", "main"]);
    git(&legacy_mirror, &["remote", "add", "origin", legacy_url]);
    let canonical_mirror = remotes_root.join("repos").join(&canonical.id);
    fs::create_dir_all(&canonical_mirror).unwrap();
    git(&canonical_mirror, &["init", "-b", "main"]);
    git(
        &canonical_mirror,
        &["remote", "add", "origin", canonical_official_kit_url()],
    );

    let get_origin = |mirror: &std::path::Path| -> String {
        // Read the raw config value: the environment's git `insteadOf` rule
        // rewrites `https://github.com/` on `remote get-url` output.
        let config = fs::read_to_string(mirror.join(".git/config")).unwrap();
        for line in config.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("url = ") {
                return rest.to_string();
            }
        }
        panic!("no origin url found in {}", mirror.display());
    };

    // The read-only list returns both rows as-is.
    let listed = list_skill_remotes_in(&remotes_root).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].url, legacy_url);
    assert_eq!(listed[1].url, canonical_official_kit_url());

    // UPDATE on either row conflicts, naming both ids, with zero mutation.
    for id in [&legacy.id, &canonical.id] {
        let err = update_skill_remote_in(&remotes_root, &agents_root, id)
            .expect_err("dual official rows must conflict on update");
        assert!(
            err.contains(&legacy.id) && err.contains(&canonical.id),
            "conflict must name both ids — got: {err}"
        );
    }
    // INSTALL of the canonical kit also conflicts rather than duplicating.
    let err = install_skill_remote_in(
        &remotes_root,
        &agents_root,
        canonical_official_kit_url(),
        None,
    )
    .expect_err("dual official rows must conflict on install");
    assert!(
        err.contains(&legacy.id) && err.contains(&canonical.id),
        "conflict must name both ids — got: {err}"
    );

    // No mutation of any kind: rows, mirrors, origins all unchanged.
    let entries = list_skill_remotes_in(&remotes_root).unwrap();
    assert_eq!(entries, vec![legacy.clone(), canonical.clone()]);
    assert_eq!(get_origin(&legacy_mirror), legacy_url);
    assert_eq!(get_origin(&canonical_mirror), canonical_official_kit_url());
    assert!(legacy_mirror.join(".git").exists());
    assert!(canonical_mirror.join(".git").exists());
}
