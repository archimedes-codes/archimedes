//! Install, update, list, and remove skill/agent repositories from Git remotes.
//!
//! Clones live under `<app_data_dir>/skill-remotes/repos/<id>` with metadata in
//! `<app_data_dir>/skill-remotes/registry.json`. Discovered skills are synced to
//! `~/.agents/skills/<name>/` and optional agent definitions to `~/.agents/agents/<file>`,
//! using regular file copies so Windows, macOS, and Linux behave identically without
//! requiring symlink privileges.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::Mutex;

/// Managed Tauri state holding `<app_data_dir>/skill-remotes` and an async lock
/// serializing registry mutations.
pub struct SkillRemotesState {
    pub root: PathBuf,
    lock: Mutex<()>,
}

impl SkillRemotesState {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            lock: Mutex::new(()),
        }
    }
}

/// Wire & persisted record for one installed Git skill remote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRemoteDto {
    pub id: String,
    pub name: String,
    pub url: String,
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub installed_skills: Vec<String>,
    pub installed_agents: Vec<String>,
    pub installed_at: u64,
    pub updated_at: u64,
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn registry_path(root: &Path) -> PathBuf {
    root.join("registry.json")
}

fn repos_dir(root: &Path) -> PathBuf {
    root.join("repos")
}

fn load_registry(root: &Path) -> Result<Vec<SkillRemoteDto>, String> {
    let path = registry_path(root);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read skill remotes registry: {e}"))?;
    serde_json::from_str(&raw).map_err(|e| format!("Failed to parse skill remotes registry: {e}"))
}

fn save_registry(root: &Path, entries: &[SkillRemoteDto]) -> Result<(), String> {
    fs::create_dir_all(root).map_err(|e| format!("Failed to create skill remotes dir: {e}"))?;
    let json = serde_json::to_string_pretty(entries)
        .map_err(|e| format!("Failed to serialize skill remotes registry: {e}"))?;
    let tmp = root.join("registry.json.tmp");
    let dest = registry_path(root);
    fs::write(&tmp, json).map_err(|e| format!("Failed to write skill remotes registry: {e}"))?;
    fs::rename(&tmp, &dest).map_err(|e| format!("Failed to commit skill remotes registry: {e}"))?;
    Ok(())
}

/// Normalize a user-provided Git remote string (`owner/repo` shorthand or full URL).
pub fn normalize_remote_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a Git remote URL or owner/repo shorthand.".to_string());
    }
    if trimmed.starts_with('-') {
        return Err("Git remote URL must not start with '-'.".to_string());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("Git remote URL must not contain spaces.".to_string());
    }
    // Support `owner/repo` GitHub shorthand.
    if !trimmed.contains("://")
        && !trimmed.contains(':')
        && !trimmed.starts_with('/')
        && !trimmed.starts_with('.')
    {
        let parts: Vec<&str> = trimmed.split('/').collect();
        if parts.len() == 2
            && parts.iter().all(|p| {
                !p.is_empty()
                    && p.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
            })
        {
            let repo = parts[1].strip_suffix(".git").unwrap_or(parts[1]);
            return Ok(format!("https://github.com/{}/{repo}.git", parts[0]));
        }
    }
    Ok(trimmed.to_string())
}

fn validate_branch(branch: Option<String>) -> Result<Option<String>, String> {
    let Some(raw) = branch else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.starts_with('-') || trimmed.chars().any(char::is_whitespace) {
        return Err("Branch name must not start with '-' or contain spaces.".to_string());
    }
    Ok(Some(trimmed.to_string()))
}

/// Derive a compact display name (e.g. `archimedes-codes/skills`) from a remote URL.
pub fn derive_remote_name(url: &str) -> String {
    let stripped = url
        .trim()
        .trim_end_matches('/')
        .strip_suffix(".git")
        .unwrap_or_else(|| url.trim().trim_end_matches('/'));

    // Handle SCP-style `git@host:owner/repo`
    let tail = if let Some((_, after_colon)) = stripped.split_once(':') {
        if !stripped.contains("://") {
            after_colon
        } else {
            stripped
        }
    } else {
        stripped
    };

    let segments: Vec<&str> = tail.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() >= 2 {
        let owner = segments[segments.len() - 2];
        let repo = segments[segments.len() - 1];
        if !owner.contains('.') && !owner.ends_with(':') {
            return format!("{owner}/{repo}");
        }
    }
    segments
        .last()
        .copied()
        .filter(|s| !s.is_empty())
        .unwrap_or("skills-remote")
        .to_string()
}

fn slugify_id(name: &str, taken: &HashSet<String>) -> String {
    let mut base: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while base.contains("--") {
        base = base.replace("--", "-");
    }
    let base = base.trim_matches('-').to_string();
    let base = if base.is_empty() {
        "remote".to_string()
    } else {
        base
    };
    if !taken.contains(&base) {
        return base;
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base}-{n}");
        if !taken.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

fn is_safe_entry_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.contains('\0')
}

fn run_git(args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.args(args);
    let output = cmd
        .output()
        .map_err(|e| format!("Could not run `git`: {e}. Make sure Git is installed."))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(if detail.is_empty() {
            format!(
                "git {} failed with status {}",
                args.join(" "),
                output.status
            )
        } else {
            detail
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn head_short_sha(repo_dir: &Path) -> Option<String> {
    run_git(&["rev-parse", "--short", "HEAD"], Some(repo_dir))
        .ok()
        .filter(|s| !s.is_empty())
}

fn frontmatter_name(skill_md: &Path) -> Option<String> {
    let raw = fs::read_to_string(skill_md).ok()?;
    let rest = raw
        .strip_prefix("---\n")
        .or_else(|| raw.strip_prefix("---\r\n"))?;
    for line in rest.lines() {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if let Some(val) = trimmed.strip_prefix("name:") {
            let unquoted = val.trim().trim_matches('"').trim_matches('\'').trim();
            if is_safe_entry_name(unquoted) {
                return Some(unquoted.to_string());
            }
        }
    }
    None
}

fn collect_skill_dirs(parent: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    for dir in dirs {
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let skill_md = dir.join("SKILL.md");
        if skill_md.is_file() {
            if is_safe_entry_name(name) {
                out.push((name.to_string(), dir));
            }
        } else {
            // One extra level (e.g. `skills/<category>/<skill>/SKILL.md`)
            let Ok(sub_entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut sub_dirs: Vec<PathBuf> = sub_entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            sub_dirs.sort();
            for sub in sub_dirs {
                let Some(sub_name) = sub.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if is_safe_entry_name(sub_name) && sub.join("SKILL.md").is_file() {
                    out.push((sub_name.to_string(), sub));
                }
            }
        }
    }
}

struct RepoAssets {
    skills: Vec<(String, PathBuf)>,
    agents: Vec<(String, PathBuf)>,
}

fn is_doc_markdown_name(file_name: &str) -> bool {
    matches!(
        file_name.to_ascii_lowercase().as_str(),
        "readme.md"
            | "agents.md"
            | "claude.md"
            | "changelog.md"
            | "license.md"
            | "contributing.md"
            | "skill.md"
    )
}

fn has_agent_frontmatter(path: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let Some(rest) = raw
        .strip_prefix("---\n")
        .or_else(|| raw.strip_prefix("---\r\n"))
    else {
        return false;
    };
    for line in rest.lines() {
        let trimmed = line.trim();
        if trimmed == "---" {
            return false;
        }
        if trimmed.starts_with("name:")
            || trimmed.starts_with("description:")
            || trimmed.starts_with("tools:")
            || trimmed.starts_with("model:")
        {
            return true;
        }
    }
    false
}

fn collect_agent_files(dir: &Path, require_frontmatter: bool, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    for file in files {
        let Some(file_name) = file.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !file_name.ends_with(".md")
            || is_doc_markdown_name(file_name)
            || !is_safe_entry_name(file_name)
        {
            continue;
        }
        if require_frontmatter && !has_agent_frontmatter(&file) {
            continue;
        }
        out.push((file_name.to_string(), file));
    }
}

/// Discover skills and optional agents inside a cloned repository.
fn discover_repo_assets(repo_dir: &Path, fallback_name: &str) -> RepoAssets {
    let mut skills: Vec<(String, PathBuf)> = Vec::new();
    let root_skill = repo_dir.join("SKILL.md");
    if root_skill.is_file() {
        let fallback_slug = fallback_name.rsplit('/').next().unwrap_or(fallback_name);
        let name = frontmatter_name(&root_skill)
            .or_else(|| is_safe_entry_name(fallback_slug).then(|| fallback_slug.to_string()))
            .unwrap_or_else(|| "skill".to_string());
        skills.push((name, repo_dir.to_path_buf()));
    } else if repo_dir.join("skills").is_dir() {
        collect_skill_dirs(&repo_dir.join("skills"), &mut skills);
    } else {
        collect_skill_dirs(repo_dir, &mut skills);
    }

    // Deduplicate skill names keeping first seen.
    let mut seen_skills = HashSet::new();
    skills.retain(|(name, _)| seen_skills.insert(name.clone()));

    let mut agents: Vec<(String, PathBuf)> = Vec::new();
    let agents_dir = repo_dir.join("agents");
    if agents_dir.is_dir() {
        collect_agent_files(&agents_dir, false, &mut agents);
    } else if !root_skill.is_file() {
        // Agent-only repos often place frontmatter-bearing `*.md` definitions
        // right at the repository root.
        collect_agent_files(repo_dir, true, &mut agents);
    }

    RepoAssets { skills, agents }
}

fn copy_dir_filtered(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("Failed to create {}: {e}", dst.display()))?;
    let entries =
        fs::read_dir(src).map_err(|e| format!("Failed to read {}: {e}", src.display()))?;
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        if file_name == ".git" {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&file_name);
        let meta = entry
            .metadata()
            .map_err(|e| format!("Failed to inspect {}: {e}", from.display()))?;
        if meta.is_dir() {
            copy_dir_filtered(&from, &to)?;
        } else if meta.is_file() {
            fs::copy(&from, &to).map_err(|e| {
                format!("Failed to copy {} to {}: {e}", from.display(), to.display())
            })?;
        }
    }
    Ok(())
}

fn sync_assets_to_agents_dir(
    agents_root: &Path,
    skills: &[(String, PathBuf)],
    agents: &[(String, PathBuf)],
    prev_skills: &[String],
    prev_agents: &[String],
    other_owned_skills: &HashSet<String>,
    other_owned_agents: &HashSet<String>,
) -> Result<(Vec<String>, Vec<String>), String> {
    let skills_root = agents_root.join("skills");
    let agents_defs_root = agents_root.join("agents");

    if !skills.is_empty() {
        fs::create_dir_all(&skills_root)
            .map_err(|e| format!("Failed to create {}: {e}", skills_root.display()))?;
    }
    if !agents.is_empty() {
        fs::create_dir_all(&agents_defs_root)
            .map_err(|e| format!("Failed to create {}: {e}", agents_defs_root.display()))?;
    }

    let mut installed_skills = Vec::with_capacity(skills.len());
    for (name, src_dir) in skills {
        let dst = skills_root.join(name);
        if dst.exists() {
            fs::remove_dir_all(&dst).map_err(|e| format!("Failed to replace skill {name}: {e}"))?;
        }
        copy_dir_filtered(src_dir, &dst)?;
        installed_skills.push(name.clone());
    }

    let current_skill_set: HashSet<&str> = installed_skills.iter().map(String::as_str).collect();
    for old in prev_skills {
        if !current_skill_set.contains(old.as_str())
            && !other_owned_skills.contains(old)
            && is_safe_entry_name(old)
        {
            let stale = skills_root.join(old);
            if stale.exists() {
                let _ = fs::remove_dir_all(&stale);
            }
        }
    }

    let mut installed_agents = Vec::with_capacity(agents.len());
    for (file_name, src_file) in agents {
        let dst = agents_defs_root.join(file_name);
        fs::copy(src_file, &dst).map_err(|e| format!("Failed to copy agent {file_name}: {e}"))?;
        installed_agents.push(file_name.clone());
    }

    let current_agent_set: HashSet<&str> = installed_agents.iter().map(String::as_str).collect();
    for old in prev_agents {
        if !current_agent_set.contains(old.as_str())
            && !other_owned_agents.contains(old)
            && is_safe_entry_name(old)
        {
            let stale = agents_defs_root.join(old);
            if stale.exists() {
                let _ = fs::remove_file(&stale);
            }
        }
    }

    Ok((installed_skills, installed_agents))
}

fn owned_by_others(
    entries: &[SkillRemoteDto],
    exclude_id: &str,
) -> (HashSet<String>, HashSet<String>) {
    let mut skills = HashSet::new();
    let mut agents = HashSet::new();
    for entry in entries {
        if entry.id == exclude_id {
            continue;
        }
        skills.extend(entry.installed_skills.iter().cloned());
        agents.extend(entry.installed_agents.iter().cloned());
    }
    (skills, agents)
}

fn user_agents_root() -> Result<PathBuf, String> {
    let home = crate::skills::home_dir()
        .ok_or_else(|| "Could not determine your home directory.".to_string())?;
    Ok(home.join(".agents"))
}

pub fn list_skill_remotes_in(remotes_root: &Path) -> Result<Vec<SkillRemoteDto>, String> {
    load_registry(remotes_root)
}

pub fn install_skill_remote_in(
    remotes_root: &Path,
    agents_root: &Path,
    raw_url: &str,
    raw_branch: Option<String>,
) -> Result<SkillRemoteDto, String> {
    let url = normalize_remote_url(raw_url)?;
    let branch = validate_branch(raw_branch)?;
    let mut entries = load_registry(remotes_root)?;

    if entries
        .iter()
        .any(|e| e.url.eq_ignore_ascii_case(&url) && e.branch == branch)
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

    let RepoAssets { skills, agents } = discover_repo_assets(&target_dir, &name);
    if skills.is_empty() && agents.is_empty() {
        let _ = fs::remove_dir_all(&target_dir);
        return Err(
            "No skills (SKILL.md) or agents (agents/*.md) were found in this repository."
                .to_string(),
        );
    }

    let (other_skills, other_agents) = owned_by_others(&entries, &id);
    let (installed_skills, installed_agents) = sync_assets_to_agents_dir(
        agents_root,
        &skills,
        &agents,
        &[],
        &[],
        &other_skills,
        &other_agents,
    )?;

    let now = now_millis();
    let entry = SkillRemoteDto {
        id,
        name,
        url,
        branch,
        commit: head_short_sha(&target_dir),
        installed_skills,
        installed_agents,
        installed_at: now,
        updated_at: now,
    };
    entries.push(entry.clone());
    save_registry(remotes_root, &entries)?;
    Ok(entry)
}

pub fn update_skill_remote_in(
    remotes_root: &Path,
    agents_root: &Path,
    id: &str,
) -> Result<SkillRemoteDto, String> {
    let mut entries = load_registry(remotes_root)?;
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

    let RepoAssets { skills, agents } = discover_repo_assets(&repo_dir, &prev.name);
    let (other_skills, other_agents) = owned_by_others(&entries, &prev.id);
    let (installed_skills, installed_agents) = sync_assets_to_agents_dir(
        agents_root,
        &skills,
        &agents,
        &prev.installed_skills,
        &prev.installed_agents,
        &other_skills,
        &other_agents,
    )?;

    let updated = SkillRemoteDto {
        commit: head_short_sha(&repo_dir),
        installed_skills,
        installed_agents,
        updated_at: now_millis(),
        ..prev
    };
    entries[idx] = updated.clone();
    save_registry(remotes_root, &entries)?;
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

    let (other_skills, other_agents) = owned_by_others(&entries, &removed.id);
    let _ = sync_assets_to_agents_dir(
        agents_root,
        &[],
        &[],
        &removed.installed_skills,
        &removed.installed_agents,
        &other_skills,
        &other_agents,
    )?;

    let repo_dir = repos_dir(remotes_root).join(&removed.id);
    if repo_dir.exists() {
        let _ = fs::remove_dir_all(&repo_dir);
    }
    save_registry(remotes_root, &entries)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "tester@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "tester@example.com")
            .args(args)
            .output()
            .expect("git must be available for skill_remotes tests");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn init_skill_repo(dir: &Path) {
        fs::create_dir_all(dir.join("skills/alpha")).unwrap();
        fs::write(
            dir.join("skills/alpha/SKILL.md"),
            "---\nname: alpha\ndescription: Alpha v1\n---\nAlpha body v1\n",
        )
        .unwrap();
        fs::create_dir_all(dir.join("agents")).unwrap();
        fs::write(
            dir.join("agents/scout.md"),
            "---\nname: scout\n---\nScout\n",
        )
        .unwrap();
        git(dir, &["init", "-b", "main"]);
        git(dir, &["add", "."]);
        git(dir, &["commit", "-m", "initial"]);
    }

    #[test]
    fn normalizes_shorthand_and_rejects_flag_injection() {
        assert_eq!(
            normalize_remote_url("archimedes-codes/skills").unwrap(),
            "https://github.com/archimedes-codes/skills.git"
        );
        assert_eq!(
            normalize_remote_url("https://github.com/archimedes-codes/skills").unwrap(),
            "https://github.com/archimedes-codes/skills"
        );
        assert!(normalize_remote_url("--upload-pack=evil").is_err());
        assert!(normalize_remote_url("   ").is_err());
        assert_eq!(
            derive_remote_name("https://github.com/archimedes-codes/skills.git"),
            "archimedes-codes/skills"
        );
        assert_eq!(
            derive_remote_name("git@github.com:archimedes-codes/skills.git"),
            "archimedes-codes/skills"
        );
    }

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
}
