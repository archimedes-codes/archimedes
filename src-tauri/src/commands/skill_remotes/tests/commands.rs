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
    assert!(installed.commit.is_some());
    assert!(agents_root.join("skills/alpha/SKILL.md").is_file());
    assert!(agents_root.join("agents/scout.md").is_file());

    // Duplicate install is refused cleanly.
    assert!(install_skill_remote_in(&remotes_root, &agents_root, &remote_url, None).is_err());

    // 2. Upstream updates alpha, adds beta, removes scout.md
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
    git(&upstream, &["add", "-A"]);
    git(&upstream, &["commit", "-m", "v2"]);

    let updated = update_skill_remote_in(&remotes_root, &agents_root, &installed.id).unwrap();
    assert_eq!(updated.installed_skills, vec!["alpha", "beta"]);
    assert!(updated.installed_agents.is_empty());
    assert_ne!(updated.commit, installed.commit);
    let alpha_body = fs::read_to_string(agents_root.join("skills/alpha/SKILL.md")).unwrap();
    assert!(alpha_body.contains("Alpha body v2"));
    assert!(agents_root.join("skills/beta/SKILL.md").is_file());
    assert!(!agents_root.join("agents/scout.md").exists());

    // 3. Remove cleans up synced skills & registry
    remove_skill_remote_in(&remotes_root, &agents_root, &installed.id).unwrap();
    assert!(!agents_root.join("skills/alpha").exists());
    assert!(!agents_root.join("skills/beta").exists());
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
