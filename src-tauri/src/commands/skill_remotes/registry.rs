//! Registry persistence and remote-identity helpers for the skill-remotes pipeline.
//!
//! Owns the on-disk `registry.json` (load/save), the URL normalization and
//! display-name derivation, the remote-id slugifier, branch validation, and the
//! cross-remote ownership sets used by install/update/remove cleanup.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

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
    /// Workflow slugs this remote owns under `~/.agents/workflows/<slug>/`.
    /// `#[serde(default)]` keeps registry JSON written before workflows were
    /// synced loadable with an empty list.
    #[serde(default)]
    pub installed_workflows: Vec<String>,
    pub installed_at: u64,
    pub updated_at: u64,
}

pub(super) fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(super) fn registry_path(root: &Path) -> PathBuf {
    root.join("registry.json")
}

pub(super) fn repos_dir(root: &Path) -> PathBuf {
    root.join("repos")
}

pub(super) fn load_registry(root: &Path) -> Result<Vec<SkillRemoteDto>, String> {
    let path = registry_path(root);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read skill remotes registry: {e}"))?;
    serde_json::from_str(&raw).map_err(|e| format!("Failed to parse skill remotes registry: {e}"))
}

pub(super) fn save_registry(root: &Path, entries: &[SkillRemoteDto]) -> Result<(), String> {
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

pub(super) fn validate_branch(branch: Option<String>) -> Result<Option<String>, String> {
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

pub(super) fn slugify_id(name: &str, taken: &HashSet<String>) -> String {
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

pub(super) fn is_safe_entry_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.contains('\0')
}

pub(super) fn run_git(args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
    let mut cmd = crate::agent::childproc::command_std("git");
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

pub(super) fn head_short_sha(repo_dir: &Path) -> Option<String> {
    run_git(&["rev-parse", "--short", "HEAD"], Some(repo_dir))
        .ok()
        .filter(|s| !s.is_empty())
}

pub(super) fn owned_by_others(
    entries: &[SkillRemoteDto],
    exclude_id: &str,
) -> (HashSet<String>, HashSet<String>, HashSet<String>) {
    let mut skills = HashSet::new();
    let mut agents = HashSet::new();
    let mut workflows = HashSet::new();
    for entry in entries {
        if entry.id == exclude_id {
            continue;
        }
        skills.extend(entry.installed_skills.iter().cloned());
        agents.extend(entry.installed_agents.iter().cloned());
        workflows.extend(entry.installed_workflows.iter().cloned());
    }
    (skills, agents, workflows)
}
