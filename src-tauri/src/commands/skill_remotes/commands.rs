//! Tauri commands and Rust seams for the skill-remotes pipeline.
//!
//! The `*_in` functions take explicit roots (no Tauri `State`) so the install /
//! update / remove / list flows are testable without a running app. The four
//! `#[tauri::command]` wrappers resolve the home directory and hold the state
//! lock, then delegate to the `*_in` seams on a blocking thread.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use tauri::State;

use super::assets::{
    discover_repo_assets, sync_assets_to_agents_dir, sync_workflows_to_agents_dir, RepoAssets,
};
use super::registry::{
    canonical_official_url, canonicalize_legacy_official_row, derive_remote_name,
    github_repo_identity, head_short_sha, load_registry, normalize_remote_url, now_millis,
    owned_by_others, repos_dir, run_git, save_registry, scan_official_kit, slugify_id,
    validate_branch, OfficialKitIdentity, OfficialKitScan, SkillRemoteDto,
};
use super::SkillRemotesState;

pub fn user_agents_root() -> Result<PathBuf, String> {
    let home = crate::skills::home_dir()
        .ok_or_else(|| "Could not determine your home directory.".to_string())?;
    Ok(home.join(".agents"))
}

pub fn list_skill_remotes_in(remotes_root: &Path) -> Result<Vec<SkillRemoteDto>, String> {
    load_registry(remotes_root)
}

/// Normalized GitHub URL identity of a URL, for duplicate detection. Falls
/// back to a case-insensitive raw comparison for non-GitHub URLs so existing
/// duplicate behavior is preserved for `file://` and other remotes.
fn remote_identity(url: &str) -> String {
    match github_repo_identity(url) {
        Some((host, owner, repo)) => format!("{host}/{owner}/{repo}"),
        None => url.trim().trim_end_matches('/').to_lowercase(),
    }
}

/// Locked official-kit preamble for an operation on the official kit. A sole
/// exact legacy row is canonicalized in place; an existing dual pair is
/// reported only when the requested operation actually targets that kit.
/// Unrelated repositories must remain installable and updatable.
fn canonicalize_official_kit_if_needed(
    remotes_root: &Path,
    entries: &mut [SkillRemoteDto],
    requested_url: Option<&str>,
    requested_id: Option<&str>,
) -> Result<(), String> {
    let targets_official_kit = requested_url
        .is_some_and(|url| super::registry::official_kit_identity(url).is_some())
        || requested_id.is_some_and(|id| {
            entries.iter().any(|entry| {
                entry.id == id && super::registry::official_kit_identity(&entry.url).is_some()
            })
        });
    if !targets_official_kit {
        return Ok(());
    }

    match scan_official_kit(entries) {
        OfficialKitScan::None => Ok(()),
        OfficialKitScan::Sole {
            identity: OfficialKitIdentity::Legacy,
            index,
        } => {
            canonicalize_legacy_official_row(remotes_root, entries, index)?;
            Ok(())
        }
        OfficialKitScan::Sole {
            identity: OfficialKitIdentity::Canonical,
            ..
        } => Ok(()),
        OfficialKitScan::Dual { legacy, canonical } => Err(format!(
            "Both the legacy official kit ('{}') and the canonical official kit ('{}') are installed as separate remotes. Remove one of them before installing or updating the official kit; no automatic merge is performed.",
            entries[legacy].id, entries[canonical].id
        )),
    }
}

pub fn install_skill_remote_in(
    remotes_root: &Path,
    agents_root: &Path,
    raw_url: &str,
    raw_branch: Option<String>,
) -> Result<SkillRemoteDto, String> {
    let url = canonical_official_url(&normalize_remote_url(raw_url)?);
    let branch = validate_branch(raw_branch)?;
    let mut entries = load_registry(remotes_root)?;

    // Canonicalize the requested official URL before duplicate detection, so
    // entering the legacy spelling cannot create a second official row.
    canonicalize_official_kit_if_needed(remotes_root, &mut entries, Some(&url), None)?;

    let wanted = remote_identity(&url);
    if entries
        .iter()
        .any(|e| remote_identity(&e.url) == wanted && e.branch == branch)
    {
        return Err(
            "This Git remote is already installed. Use Update to pull the latest changes."
                .to_string(),
        );
    }

    let name = derive_remote_name(&url);
    let taken: HashSet<String> = entries.iter().map(|e| e.id.clone()).collect();
    let id = slugify_id(&name, &taken);

    let repos = repos_dir(remotes_root);
    fs::create_dir_all(&repos).map_err(|e| format!("Failed to create repos dir: {e}"))?;
    let target_dir = repos.join(&id);
    if target_dir.exists() {
        let _ = fs::remove_dir_all(&target_dir);
    }

    let target_str = target_dir.to_string_lossy().to_string();
    let mut args = vec!["clone", "--depth", "1"];
    if let Some(ref b) = branch {
        args.push("--branch");
        args.push(b.as_str());
    }
    args.push("--");
    args.push(url.as_str());
    args.push(target_str.as_str());

    if let Err(err) = run_git(&args, None) {
        let _ = fs::remove_dir_all(&target_dir);
        return Err(err);
    }

    let RepoAssets {
        skills,
        agents,
        workflows,
    } = discover_repo_assets(&target_dir, &name);
    if skills.is_empty() && agents.is_empty() && workflows.is_empty() {
        let _ = fs::remove_dir_all(&target_dir);
        return Err(
            "No skills (SKILL.md), agents (agents/*.md), or workflows (workflows/*/workflow.json) were found in this repository."
                .to_string(),
        );
    }

    let (other_skills, other_agents, other_workflows) = owned_by_others(&entries, &id);
    let (installed_skills, installed_agents) = sync_assets_to_agents_dir(
        agents_root,
        &skills,
        &agents,
        &[],
        &[],
        &other_skills,
        &other_agents,
    )?;
    // Workflow preflight happens inside sync_workflows_to_agents_dir BEFORE
    // any workflow write; on a collision the error propagates and no registry
    // row is saved. Skills/agents may already have been synced above (their
    // behavior is unchanged), but the registry stays untouched on failure.
    let workflow_transaction =
        sync_workflows_to_agents_dir(agents_root, &workflows, &[], &other_workflows)?;

    let now = now_millis();
    let entry = SkillRemoteDto {
        id,
        name,
        url,
        branch,
        commit: head_short_sha(&target_dir),
        installed_skills,
        installed_agents,
        installed_workflows: workflow_transaction.installed().to_vec(),
        installed_at: now,
        updated_at: now,
    };
    entries.push(entry.clone());
    save_registry(remotes_root, &entries)?;
    workflow_transaction.commit();
    Ok(entry)
}

pub fn update_skill_remote_in(
    remotes_root: &Path,
    agents_root: &Path,
    id: &str,
) -> Result<SkillRemoteDto, String> {
    let mut entries = load_registry(remotes_root)?;

    // Restrict the official-kit conflict/migration to an update of an official
    // row. A dual pair must not block unrelated custom repositories.
    canonicalize_official_kit_if_needed(remotes_root, &mut entries, None, Some(id))?;

    let idx = entries
        .iter()
        .position(|e| e.id == id)
        .ok_or_else(|| format!("Skill remote '{id}' not found."))?;
    let prev = entries[idx].clone();
    let repo_dir = repos_dir(remotes_root).join(&prev.id);

    if !repo_dir.join(".git").exists() {
        // Re-clone if the local mirror was removed.
        if repo_dir.exists() {
            let _ = fs::remove_dir_all(&repo_dir);
        }
        fs::create_dir_all(repos_dir(remotes_root))
            .map_err(|e| format!("Failed to create repos dir: {e}"))?;
        let target_str = repo_dir.to_string_lossy().to_string();
        let mut args = vec!["clone", "--depth", "1"];
        if let Some(ref b) = prev.branch {
            args.push("--branch");
            args.push(b.as_str());
        }
        args.push("--");
        args.push(prev.url.as_str());
        args.push(target_str.as_str());
        run_git(&args, None)?;
    } else {
        if let Some(ref b) = prev.branch {
            run_git(
                &["fetch", "--depth", "1", "origin", b.as_str()],
                Some(&repo_dir),
            )?;
        } else {
            run_git(&["fetch", "--depth", "1", "origin"], Some(&repo_dir))?;
        }
        run_git(&["reset", "--hard", "FETCH_HEAD"], Some(&repo_dir))?;
    }

    let RepoAssets {
        skills,
        agents,
        workflows,
    } = discover_repo_assets(&repo_dir, &prev.name);
    let (other_skills, other_agents, other_workflows) = owned_by_others(&entries, &prev.id);
    let (installed_skills, installed_agents) = sync_assets_to_agents_dir(
        agents_root,
        &skills,
        &agents,
        &prev.installed_skills,
        &prev.installed_agents,
        &other_skills,
        &other_agents,
    )?;
    // On a workflow write/collision error this returns Err BEFORE the registry
    // row is replaced: `entries[idx]` and the on-disk registry keep `prev`,
    // and the mirror clone is left as-is for retry/re-clone.
    let workflow_transaction = sync_workflows_to_agents_dir(
        agents_root,
        &workflows,
        &prev.installed_workflows,
        &other_workflows,
    )?;

    let updated = SkillRemoteDto {
        commit: head_short_sha(&repo_dir),
        installed_skills,
        installed_agents,
        installed_workflows: workflow_transaction.installed().to_vec(),
        updated_at: now_millis(),
        ..prev
    };
    entries[idx] = updated.clone();
    save_registry(remotes_root, &entries)?;
    workflow_transaction.commit();
    Ok(updated)
}

pub fn remove_skill_remote_in(
    remotes_root: &Path,
    agents_root: &Path,
    id: &str,
) -> Result<(), String> {
    let mut entries = load_registry(remotes_root)?;
    let idx = entries
        .iter()
        .position(|e| e.id == id)
        .ok_or_else(|| format!("Skill remote '{id}' not found."))?;
    let removed = entries.remove(idx);

    let (other_skills, other_agents, other_workflows) = owned_by_others(&entries, &removed.id);
    let _ = sync_assets_to_agents_dir(
        agents_root,
        &[],
        &[],
        &removed.installed_skills,
        &removed.installed_agents,
        &other_skills,
        &other_agents,
    )?;
    // Removal uses the same ownership rule as stale cleanup: only slugs this
    // remote previously owned and no other remote owns are deleted, with
    // extra user files in a slug directory preserved.
    let workflow_transaction = sync_workflows_to_agents_dir(
        agents_root,
        &[],
        &removed.installed_workflows,
        &other_workflows,
    )?;

    let repo_dir = repos_dir(remotes_root).join(&removed.id);
    if repo_dir.exists() {
        let _ = fs::remove_dir_all(&repo_dir);
    }
    save_registry(remotes_root, &entries)?;
    workflow_transaction.commit();
    Ok(())
}

#[tauri::command]
pub async fn list_skill_remotes(
    state: State<'_, SkillRemotesState>,
) -> Result<Vec<SkillRemoteDto>, String> {
    let root = state.root.clone();
    tauri::async_runtime::spawn_blocking(move || list_skill_remotes_in(&root))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn install_skill_remote(
    state: State<'_, SkillRemotesState>,
    url: String,
    branch: Option<String>,
) -> Result<SkillRemoteDto, String> {
    let _guard = state.lock.lock().await;
    let root = state.root.clone();
    let agents_root = user_agents_root()?;
    tauri::async_runtime::spawn_blocking(move || {
        install_skill_remote_in(&root, &agents_root, &url, branch)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn update_skill_remote(
    state: State<'_, SkillRemotesState>,
    id: String,
) -> Result<SkillRemoteDto, String> {
    let _guard = state.lock.lock().await;
    let root = state.root.clone();
    let agents_root = user_agents_root()?;
    tauri::async_runtime::spawn_blocking(move || update_skill_remote_in(&root, &agents_root, &id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn remove_skill_remote(
    state: State<'_, SkillRemotesState>,
    id: String,
) -> Result<(), String> {
    let _guard = state.lock.lock().await;
    let root = state.root.clone();
    let agents_root = user_agents_root()?;
    tauri::async_runtime::spawn_blocking(move || remove_skill_remote_in(&root, &agents_root, &id))
        .await
        .map_err(|e| e.to_string())?
}
