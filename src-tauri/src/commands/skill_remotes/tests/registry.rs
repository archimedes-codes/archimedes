//! Tests for remote-identity helpers: URL normalization and name derivation,
//! plus registry loading (including legacy JSON without workflow ownership).

use std::fs;

use crate::commands::skill_remotes::registry::{
    derive_remote_name, load_registry, normalize_remote_url,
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
