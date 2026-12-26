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

/// The canonical official starter-kit repository URL — the single source of
/// truth for backend migration and frontend offers.
pub const CANONICAL_OFFICIAL_KIT_URL: &str = "https://github.com/archimedes-codes/workflows.git";

/// The exact official-kit identities: canonical `archimedes-codes/workflows`
/// and legacy `archimedes-codes/skills`. Only these two exact GitHub
/// owner/repository pairs classify as the official kit — never a display
/// name, a substring, or a fork.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficialKitIdentity {
    Canonical,
    Legacy,
}

/// Parse a URL into its normalized GitHub identity: `(host, owner, repo)` with
/// host/owner/repo lowercased, an optional `.git` suffix and trailing slash
/// removed, and SCP-style `git@github.com:owner/repo` forms accepted.
///
/// Only GitHub HTTPS URLs (optional `.git`/trailing slash) and SCP-style
/// `[user@]github.com:owner/repo` forms are accepted, case-insensitively —
/// exactly the spellings the official-kit identities and duplicate detection
/// rely on. Returns `None` for anything else (other hosts, other schemes,
/// malformed URLs). This is the ONE helper used both for legacy/canonical
/// official matching and for duplicate URL+branch detection.
pub fn github_repo_identity(url: &str) -> Option<(String, String, String)> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }

    let (host, path) = if trimmed.to_ascii_lowercase().starts_with("https://") {
        // `to_ascii_lowercase` preserves byte length, so index 8 is a char
        // boundary whenever the prefix matched.
        let rest = &trimmed["https://".len()..];
        let (host, path) = rest.split_once('/')?;
        (host, path)
    } else if let Some((user_host, path)) = trimmed.split_once(':') {
        // SCP-style `[user@]host:owner/repo`; reject anything with a scheme.
        if user_host.contains("://") || path.contains("://") || user_host.contains('/') {
            return None;
        }
        let host = user_host.rsplit('@').next().unwrap_or(user_host);
        if host.is_empty() {
            return None;
        }
        (host, path)
    } else {
        return None;
    };

    if !host.eq_ignore_ascii_case("github.com") {
        return None;
    }

    let path = path.trim_end_matches('/');
    let path = match path.get(path.len().saturating_sub(4)..) {
        Some(tail) if tail.eq_ignore_ascii_case(".git") => &path[..path.len() - 4],
        _ => path,
    };
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() != 2 {
        return None;
    }
    let owner = segments[0];
    let repo = segments[1];
    let valid = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    };
    if !valid(owner) || !valid(repo) {
        return None;
    }
    Some((
        "github.com".to_string(),
        owner.to_lowercase(),
        repo.to_lowercase(),
    ))
}

/// Classify a URL as an exact official-kit identity, if it is one. Accepts
/// only the canonical `archimedes-codes/workflows` and legacy
/// `archimedes-codes/skills` GitHub repositories, across every supported
/// GitHub URL spelling (HTTPS with optional `.git`/trailing slash, SCP form,
/// case-insensitive). Forks, other owners, and substring matches never
/// classify.
pub fn official_kit_identity(url: &str) -> Option<OfficialKitIdentity> {
    let (host, owner, repo) = github_repo_identity(url)?;
    debug_assert_eq!(host, "github.com");
    if owner == "archimedes-codes" && repo == "workflows" {
        Some(OfficialKitIdentity::Canonical)
    } else if owner == "archimedes-codes" && repo == "skills" {
        Some(OfficialKitIdentity::Legacy)
    } else {
        None
    }
}

/// The canonical official-kit URL as a `&str` (convenience wrapper).
pub fn canonical_official_kit_url() -> &'static str {
    CANONICAL_OFFICIAL_KIT_URL
}

/// Canonicalize an exact official-kit URL before duplicate detection or a
/// registry mutation. Other URLs are returned unchanged after validation.
pub fn canonical_official_url(url: &str) -> String {
    match official_kit_identity(url) {
        Some(OfficialKitIdentity::Legacy | OfficialKitIdentity::Canonical) => {
            CANONICAL_OFFICIAL_KIT_URL.to_string()
        }
        None => url.to_string(),
    }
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

/// Result of scanning the registry for exact official-kit rows.
pub(super) enum OfficialKitScan {
    /// No official-kit row at all.
    None,
    /// Exactly one official row — canonical, or a legacy row awaiting
    /// canonicalization.
    Sole {
        index: usize,
        identity: OfficialKitIdentity,
    },
    /// Both an exact legacy and an exact canonical official row exist. The
    /// rows must NOT be merged or deleted; install/update must conflict.
    Dual { legacy: usize, canonical: usize },
}

/// Scan the registry for exact official-kit identities. Matching uses ONLY the
/// normalized GitHub URL identity — never the display `name` alone and never
/// arbitrary substrings or forks.
pub(super) fn scan_official_kit(entries: &[SkillRemoteDto]) -> OfficialKitScan {
    let mut legacy: Option<usize> = None;
    let mut canonical: Option<usize> = None;
    for (i, entry) in entries.iter().enumerate() {
        match official_kit_identity(&entry.url) {
            Some(OfficialKitIdentity::Legacy) => legacy = Some(i),
            Some(OfficialKitIdentity::Canonical) => canonical = Some(i),
            None => {}
        }
    }
    match (legacy, canonical) {
        (None, None) => OfficialKitScan::None,
        (Some(i), None) => OfficialKitScan::Sole {
            index: i,
            identity: OfficialKitIdentity::Legacy,
        },
        (None, Some(i)) => OfficialKitScan::Sole {
            index: i,
            identity: OfficialKitIdentity::Canonical,
        },
        (Some(l), Some(c)) => OfficialKitScan::Dual {
            legacy: l,
            canonical: c,
        },
    }
}

/// Lazily canonicalize a sole exact legacy official-kit row without exposing
/// partial migration state: rename to `archimedes-codes/workflows` and set the
/// canonical URL, preserving id, branch, commit, timestamps, and all installed
/// skills/agents/workflows.
///
/// The caller's entries are changed only after the mirror's `origin` update
/// (when a mirror exists) and the atomic registry save both succeed. The
/// previous origin is read before either side effect so a failed registry save
/// can restore it. If the origin update fails, a best-effort restore is also
/// attempted in case Git partially applied the update. If the mirror is absent,
/// the next update re-clones from the canonical registry URL.
///
/// Caller must hold the registry lock and invoke this only on the locked
/// install/update paths — `load_registry`/list stay read-only.
pub(super) fn canonicalize_legacy_official_row(
    remotes_root: &Path,
    entries: &mut [SkillRemoteDto],
    index: usize,
) -> Result<String, String> {
    debug_assert_eq!(
        official_kit_identity(&entries[index].url),
        Some(OfficialKitIdentity::Legacy)
    );
    let preserved_id = entries[index].id.clone();
    let mirror = repos_dir(remotes_root).join(&preserved_id);
    let previous_origin = if mirror.join(".git").exists() {
        Some(
            run_git(&["config", "--get", "remote.origin.url"], Some(&mirror)).map_err(|e| {
                format!("Could not read the mirror origin before legacy kit migration: {e}")
            })?,
        )
    } else {
        None
    };

    // Prepare the complete post-migration registry on a clone. In particular,
    // do not mutate `entries[index]` before either fallible side effect.
    let mut migrated = entries.to_vec();
    migrated[index].name = "archimedes-codes/workflows".to_string();
    migrated[index].url = CANONICAL_OFFICIAL_KIT_URL.to_string();

    if let Some(previous_url) = previous_origin.as_deref() {
        if let Err(err) = run_git(
            &["remote", "set-url", "origin", CANONICAL_OFFICIAL_KIT_URL],
            Some(&mirror),
        ) {
            // `git remote set-url` can fail after changing the config. Try to
            // put the exact previous value back before reporting the failure.
            let rollback = run_git(
                &["remote", "set-url", "origin", previous_url],
                Some(&mirror),
            );
            return Err(match rollback {
                Ok(_) => {
                    format!("Failed to update mirror origin for legacy kit migration: {err}")
                }
                Err(rollback_err) => format!(
                    "Failed to update mirror origin for legacy kit migration: {err}; failed to restore previous origin '{previous_url}': {rollback_err}"
                ),
            });
        }
    }

    if let Err(err) = save_registry(remotes_root, &migrated) {
        if let Some(previous_url) = previous_origin.as_deref() {
            if let Err(rollback_err) = run_git(
                &["remote", "set-url", "origin", previous_url],
                Some(&mirror),
            ) {
                return Err(format!(
                    "Failed to save migrated skill remotes registry: {err}; failed to restore previous mirror origin '{previous_url}': {rollback_err}"
                ));
            }
        }
        return Err(format!(
            "Failed to save migrated skill remotes registry: {err}"
        ));
    }

    // Commit the in-memory change only after disk and mirror agree.
    entries[index].clone_from(&migrated[index]);
    Ok(preserved_id)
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
