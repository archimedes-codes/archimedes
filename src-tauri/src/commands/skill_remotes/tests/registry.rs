//! Tests for remote-identity helpers: URL normalization and name derivation,
//! the exact official-kit GitHub URL identity (canonical `workflows` and legacy
//! `skills`), plus registry loading (including legacy JSON without workflow
//! ownership).

use std::fs;

use super::support::git;
use crate::commands::skill_remotes::registry::{
    canonical_official_kit_url, canonicalize_legacy_official_row, derive_remote_name,
    github_repo_identity, load_registry, normalize_remote_url, official_kit_identity,
    save_registry, SkillRemoteDto,
};

#[test]
fn normalizes_shorthand_and_rejects_flag_injection() {
    let gh = "https://github.com/archimedes-codes/skills";
    assert_eq!(
        normalize_remote_url("archimedes-codes/skills").unwrap(),
        format!("{gh}.git")
    );
    assert_eq!(normalize_remote_url(gh).unwrap(), gh);
    assert!(normalize_remote_url("--upload-pack=evil").is_err());
    assert!(normalize_remote_url("   ").is_err());
    assert_eq!(
        derive_remote_name(&format!("{gh}.git")),
        "archimedes-codes/skills"
    );
    assert_eq!(
        derive_remote_name("git@github.com:archimedes-codes/skills.git"),
        "archimedes-codes/skills"
    );
}

/// Legacy registry JSON written before `installed_workflows` existed must load
/// with an empty workflow list (`#[serde(default)]`).
#[test]
fn legacy_registry_json_without_installed_workflows_loads_with_empty_list() {
    let tmp = tempfile::tempdir().unwrap();
    let legacy = r#"[
        {
            "id": "archimedes-codes-skills",
            "name": "archimedes-codes/skills",
            "url": "https://github.com/archimedes-codes/skills.git",
            "branch": null,
            "commit": "abc1234",
            "installedSkills": ["alpha"],
            "installedAgents": ["scout.md"],
            "installedAt": 1733180000000,
            "updatedAt": 1733180000000
        }
    ]"#;
    fs::write(tmp.path().join("registry.json"), legacy).unwrap();

    let entries = load_registry(tmp.path()).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].installed_skills, vec!["alpha"]);
    assert_eq!(entries[0].installed_agents, vec!["scout.md"]);
    assert!(
        entries[0].installed_workflows.is_empty(),
        "legacy JSON must default installed_workflows to an empty list"
    );
}

/// The exact official-kit identities: only the two exact `archimedes-codes`
/// GitHub repositories count — canonical `workflows` and legacy `skills`.
/// Forks, other owners, display-name-only matches, and arbitrary substrings
/// must never classify as the official kit.
#[test]
fn official_kit_identity_accepts_only_exact_github_identities() {
    // Canonical identity, across every accepted GitHub URL spelling.
    for url in [
        "https://github.com/archimedes-codes/workflows",
        "https://github.com/archimedes-codes/workflows.git",
        "https://github.com/archimedes-codes/workflows/",
        "https://github.com/archimedes-codes/workflows.git/",
        "https://GitHub.com/Archimedes-Codes/Workflows.git",
        "git@github.com:archimedes-codes/workflows.git",
        "git@github.com:archimedes-codes/workflows",
    ] {
        assert_eq!(
            official_kit_identity(url),
            Some(
                official_kit_identity("https://github.com/archimedes-codes/workflows.git").unwrap()
            ),
            "canonical spelling must match: {url}"
        );
    }
    // Legacy identity, across every accepted GitHub URL spelling.
    for url in [
        "https://github.com/archimedes-codes/skills",
        "https://github.com/archimedes-codes/skills.git",
        "https://github.com/archimedes-codes/skills/",
        "https://github.com/archimedes-codes/skills.git/",
        "https://GitHub.com/Archimedes-Codes/Skills.git",
        "git@github.com:archimedes-codes/skills.git",
        "git@github.com:archimedes-codes/skills",
    ] {
        assert_eq!(
            official_kit_identity(url),
            Some(official_kit_identity("https://github.com/archimedes-codes/skills.git").unwrap()),
            "legacy spelling must match: {url}"
        );
    }
    // Canonical and legacy are DISTINCT identities.
    assert_ne!(
        official_kit_identity("https://github.com/archimedes-codes/workflows.git"),
        official_kit_identity("https://github.com/archimedes-codes/skills.git")
    );

    // Non-official repositories must never classify as the official kit —
    // not by display name, not by substring, not by fork.
    for url in [
        "https://github.com/other-owner/workflows.git",
        "https://github.com/archimedes-codes/workflows-fork.git",
        "https://github.com/my-fork/archimedes-codes-skills.git",
        "https://gitlab.com/archimedes-codes/workflows.git",
        "https://github.com/archimedes-codes/skills-old.git",
        "file:///tmp/upstream-kit",
        "not a url at all",
    ] {
        assert_eq!(
            official_kit_identity(url),
            None,
            "must not classify as official kit: {url}"
        );
    }
}

/// The GitHub URL identity helper normalizes host + exact owner/repository,
/// optional `.git`, trailing slash, SCP form, and case — and is the single
/// helper used for both official matching and duplicate detection.
#[test]
fn github_repo_identity_normalizes_all_supported_url_spellings() {
    let expected = github_repo_identity("https://github.com/acme/widgets.git").unwrap();
    for url in [
        "https://github.com/acme/widgets",
        "https://github.com/acme/widgets.git",
        "https://github.com/acme/widgets/",
        "https://github.com/acme/widgets.git/",
        "https://GitHub.com/ACME/WIDGETS.git",
        "git@github.com:acme/widgets.git",
        "git@github.com:acme/widgets",
    ] {
        assert_eq!(
            github_repo_identity(url),
            Some(expected.clone()),
            "identity must normalize: {url}"
        );
    }
    // A different repo is a different identity.
    assert_ne!(
        github_repo_identity("https://github.com/acme/gadgets.git"),
        Some(expected)
    );
    // Non-GitHub hosts and malformed URLs yield no identity.
    assert_eq!(
        github_repo_identity("https://gitlab.com/acme/widgets.git"),
        None
    );
    assert_eq!(github_repo_identity("file:///tmp/repo"), None);
    assert_eq!(github_repo_identity("https://github.com/acme"), None);
}

/// The canonical official-kit URL is the single source of truth for migration
/// and frontend offers.
#[test]
fn canonical_official_kit_url_is_the_workflows_repository() {
    assert_eq!(
        canonical_official_kit_url(),
        "https://github.com/archimedes-codes/workflows.git"
    );
    assert_eq!(
        official_kit_identity(canonical_official_kit_url()),
        official_kit_identity("git@github.com:archimedes-codes/workflows")
    );
}

fn legacy_official_entry() -> SkillRemoteDto {
    SkillRemoteDto {
        id: "archimedes-codes-skills".to_string(),
        name: "archimedes-codes/skills".to_string(),
        url: "https://github.com/archimedes-codes/skills.git".to_string(),
        branch: None,
        commit: Some("abc1234".to_string()),
        installed_skills: vec!["alpha".to_string()],
        installed_agents: vec!["scout.md".to_string()],
        installed_workflows: vec!["ralph-full".to_string()],
        installed_at: 1733180000000,
        updated_at: 1733180000000,
    }
}

#[test]
fn legacy_migration_origin_failure_leaves_caller_entries_and_registry_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let remotes_root = tmp.path().join("skill-remotes");
    let legacy = legacy_official_entry();
    save_registry(&remotes_root, std::slice::from_ref(&legacy)).unwrap();

    // A real mirror with a directory at Git's config lock path lets the prior
    // origin be read, while `git remote set-url` fails deterministically.
    let mirror = remotes_root.join("repos").join(&legacy.id);
    fs::create_dir_all(&mirror).unwrap();
    git(&mirror, &["init", "-b", "main"]);
    git(&mirror, &["remote", "add", "origin", &legacy.url]);
    fs::create_dir(mirror.join(".git/config.lock")).unwrap();
    let mut entries = vec![legacy.clone()];

    canonicalize_legacy_official_row(&remotes_root, &mut entries, 0)
        .expect_err("the origin update must fail");

    assert_eq!(entries, vec![legacy.clone()]);
    assert_eq!(load_registry(&remotes_root).unwrap(), vec![legacy.clone()]);
    let config = fs::read_to_string(mirror.join(".git/config")).unwrap();
    assert!(
        config.contains(&format!("url = {}", legacy.url)),
        "the previous origin must remain unchanged — config: {config}"
    );
    assert!(
        !config.contains(&format!("url = {}", canonical_official_kit_url())),
        "the canonical origin must not survive a failed origin update — config: {config}"
    );
    assert!(
        !remotes_root.join("registry.json.tmp").exists(),
        "a failed origin update must not attempt a registry save"
    );
}

#[test]
fn legacy_migration_save_failure_restores_origin_and_leaves_state_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let remotes_root = tmp.path().join("skill-remotes");
    let legacy = legacy_official_entry();
    save_registry(&remotes_root, std::slice::from_ref(&legacy)).unwrap();

    let mirror = remotes_root.join("repos").join(&legacy.id);
    fs::create_dir_all(&mirror).unwrap();
    git(&mirror, &["init", "-b", "main"]);
    git(&mirror, &["remote", "add", "origin", &legacy.url]);

    // `save_registry` writes this temporary path before renaming it. A
    // directory at that path makes the save fail after the origin update.
    fs::create_dir(remotes_root.join("registry.json.tmp")).unwrap();
    let mut entries = vec![legacy.clone()];

    let err = canonicalize_legacy_official_row(&remotes_root, &mut entries, 0)
        .expect_err("the blocked registry temporary path must fail the save");
    assert!(
        err.contains("registry"),
        "the error must identify the registry save failure — got: {err}"
    );
    assert_eq!(entries, vec![legacy.clone()]);
    assert_eq!(load_registry(&remotes_root).unwrap(), vec![legacy.clone()]);

    let config = fs::read_to_string(mirror.join(".git/config")).unwrap();
    assert!(
        config.contains(&format!("url = {}", legacy.url)),
        "the previous origin must be restored — config: {config}"
    );
    assert!(
        !config.contains(&format!("url = {}", canonical_official_kit_url())),
        "the canonical origin must not survive a failed migration — config: {config}"
    );
}
