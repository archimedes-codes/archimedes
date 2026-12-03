//! `.git/config` remote parsing, `(space_path, mtime)` remote caching, and
//! `CONTEXT.md` / `README.md` overview excerpt loading for [`super::SpaceIndex`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

const OVERVIEW_CHAR_LIMIT: usize = 1_500;

/// Parsed remote coordinate from a Space's `.git/config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRemote {
    pub host: String,
    pub org: String,
    pub repo: String,
}

struct CachedRemotes {
    mtime: Option<SystemTime>,
    remotes: Vec<GitRemote>,
}

/// Per-space `(space_path, mtime)` cache for parsed `.git/config` remotes.
pub(super) struct RemoteCache {
    // Per-space derived cache (independent per-key entries -> recover on poison).
    entries: Mutex<HashMap<PathBuf, CachedRemotes>>,
}

impl RemoteCache {
    pub(super) fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn get_or_parse(&self, space_path: &Path) -> Vec<GitRemote> {
        let mtime = resolve_git_config_path(space_path)
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok());
        {
            let guard = self.entries.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(cached) = guard.get(space_path) {
                if cached.mtime == mtime {
                    return cached.remotes.clone();
                }
            }
        }
        let parsed = parse_git_config_remotes(space_path);
        let mut guard = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        guard.insert(
            space_path.to_path_buf(),
            CachedRemotes {
                mtime,
                remotes: parsed.clone(),
            },
        );
        parsed
    }
}

/// Parses `.git/config` `[remote "..."]` `url =` lines into `(host, org, repo)`
/// tuples for HTTPS, `git@host:org/repo`, and `ssh://git@host/org/repo` remotes.
pub fn parse_git_config_remotes(space_path: &Path) -> Vec<GitRemote> {
    let Some(config_path) = resolve_git_config_path(space_path) else {
        return Vec::new();
    };
    let Ok(contents) = std::fs::read_to_string(config_path) else {
        return Vec::new();
    };

    let mut remotes = Vec::new();
    let mut seen: HashSet<(String, String, String)> = HashSet::new();
    let mut in_remote_section = false;

    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let lower = line.to_ascii_lowercase();
            in_remote_section = lower.starts_with("[remote ") || lower == "[remote]";
            continue;
        }
        if !in_remote_section {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("url") {
            continue;
        }
        let cleaned = val.trim().trim_matches('"').trim_matches('\'');
        if let Some(remote) = parse_remote_url(cleaned) {
            let dedupe_key = (
                remote.host.to_ascii_lowercase(),
                remote.org.to_ascii_lowercase(),
                remote.repo.to_ascii_lowercase(),
            );
            if seen.insert(dedupe_key) {
                remotes.push(remote);
            }
        }
    }
    remotes
}

fn resolve_git_config_path(space_path: &Path) -> Option<PathBuf> {
    let dot_git = space_path.join(".git");
    if dot_git.is_dir() {
        let cfg = dot_git.join("config");
        return cfg.is_file().then_some(cfg);
    }
    if dot_git.is_file() {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let raw = text
            .lines()
            .find_map(|l| l.trim().strip_prefix("gitdir:"))?
            .trim();
        let git_dir = if Path::new(raw).is_absolute() {
            PathBuf::from(raw)
        } else {
            space_path.join(raw)
        };
        let direct = git_dir.join("config");
        if direct.is_file() {
            return Some(direct);
        }
        if let Ok(common_raw) = std::fs::read_to_string(git_dir.join("commondir")) {
            let common = common_raw.trim();
            let common_dir = if Path::new(common).is_absolute() {
                PathBuf::from(common)
            } else {
                git_dir.join(common)
            };
            let cfg = common_dir.join("config");
            if cfg.is_file() {
                return Some(cfg);
            }
        }
    }
    None
}

fn parse_remote_url(url: &str) -> Option<GitRemote> {
    let (host_part, path_part) = if let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .or_else(|| url.strip_prefix("ssh://"))
    {
        let (authority, path) = rest.split_once('/')?;
        let host_with_port = authority
            .rsplit_once('@')
            .map(|(_, h)| h)
            .unwrap_or(authority);
        let host = host_with_port
            .split_once(':')
            .map(|(h, _)| h)
            .unwrap_or(host_with_port);
        (host, path)
    } else if !url.contains("://") {
        let (left, path) = url.split_once(':')?;
        if left.contains('/') {
            return None;
        }
        let host = left.rsplit_once('@').map(|(_, h)| h).unwrap_or(left);
        (host, path)
    } else {
        return None;
    };

    let host = host_part.trim().to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }

    let trimmed_path = path_part.trim().trim_matches('/');
    let without_git = trimmed_path
        .strip_suffix(".git")
        .or_else(|| trimmed_path.strip_suffix(".GIT"))
        .unwrap_or(trimmed_path);
    let segments: Vec<&str> = without_git
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if segments.len() < 2 {
        return None;
    }

    let repo = (*segments.last()?).to_string();
    let org = segments[..segments.len() - 1].join("/");
    if org.is_empty() || repo.is_empty() {
        return None;
    }
    Some(GitRemote { host, org, repo })
}

pub(super) fn read_overview_excerpt(space_path: &Path) -> Option<String> {
    for filename in ["CONTEXT.md", "README.md"] {
        let candidate = space_path.join(filename);
        let Ok(raw) = std::fs::read_to_string(&candidate) else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let excerpt: String = trimmed.chars().take(OVERVIEW_CHAR_LIMIT).collect();
        return Some(excerpt);
    }
    None
}
