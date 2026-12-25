use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Stdio;

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitDiffStat {
    pub additions: u64,
    pub deletions: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitSummary {
    pub branch: String,
    pub is_worktree: bool,
    pub worktree_name: Option<String>,
    pub staged: GitDiffStat,
    pub unstaged: GitDiffStat,
    pub untracked: u64,
}

fn run_git(dir: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = crate::agent::childproc::command_std("git");
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Convert the common Git remote spellings into one stable, credential-free
/// identity. The path is case-preserved except for the host comparison used by
/// Git hosts; the caller lowercases the complete key so differently-cased clone
/// URLs still meet on another PC.
///
/// PORTS. The scheme determines the default port: SSH (`git@`, `ssh://`,
/// `git+ssh://`) defaults to 22, HTTP to 80, HTTPS to 443. An explicitly
/// spelled DEFAULT port is equivalent to an omitted one (`ssh://…:22/…` meets
/// `git@host:…`), but a NON-DEFAULT port is part of the identity and is
/// preserved (`ssh://…:2222/…` never collides with the default-port clone).
pub fn normalize_git_remote(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let (host, port, path, default_port) = if let Some(rest) = raw.strip_prefix("git@") {
        // scp-like spelling: `git@host:path` — a colon here is the path
        // separator, never a port. An IPv6 host is not supported here (the
        // scp grammar cannot spell one unambiguously).
        let (host, path) = rest.split_once(':')?;
        (host, None, path, 22)
    } else if let Some(rest) = raw
        .strip_prefix("ssh://")
        .or_else(|| raw.strip_prefix("git+ssh://"))
    {
        let (authority, path) = split_authority(rest)?;
        let (host, port) = split_host_port(authority)?;
        (host, port, path, 22)
    } else {
        let (scheme, rest) = if let Some(rest) = raw.strip_prefix("https://") {
            ("https", rest)
        } else {
            let rest = raw.strip_prefix("http://")?;
            ("http", rest)
        };
        let (authority, path) = split_authority(rest)?;
        let (host, port) = split_host_port(authority)?;
        let default_port = if scheme == "https" { 443 } else { 80 };
        (host, port, path, default_port)
    };
    if host.is_empty() || path.is_empty() {
        return None;
    }
    // An omitted port and the scheme's default port are the same endpoint;
    // anything else stays in the key so distinct non-default ports never merge.
    let port = match port {
        Some(port) if port != default_port => Some(port),
        _ => None,
    };
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let authority = match port {
        Some(port) => format!("{}:{port}", host.to_ascii_lowercase()),
        None => host.to_ascii_lowercase(),
    };
    let key = format!("git:{}/{}", authority, path.to_ascii_lowercase());
    if key.len() <= 120 {
        Some(key)
    } else {
        let digest = Sha256::digest(key.as_bytes());
        Some(format!("git:sha256:{}", &format!("{digest:x}")[..32]))
    }
}

/// Split `scheme://authority/path` into the authority and the path. The path
/// starts at the first `/` after the authority; a URL with no path is invalid.
fn split_authority(rest: &str) -> Option<(&str, &str)> {
    let authority_end = rest.find('/')?;
    Some((&rest[..authority_end], &rest[authority_end + 1..]))
}

/// Split an authority into `host` and an optional numeric port, dropping any
/// `user@` credential prefix. A trailing colon with no digits is not a port.
fn split_host_port(authority: &str) -> Option<(&str, Option<u16>)> {
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let (host, port) = match host.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
            (host, port.parse::<u16>().ok())
        }
        _ => (host, None),
    };
    if host.is_empty() {
        return None;
    }
    Some((host, port))
}

/// Derive a portable key for a checkout. Primary clones share a normalized
/// origin; worktrees and local clone collisions receive an opaque key instead
/// of being silently merged into the primary checkout's records.
pub fn derive_space_sync_key_in(dir: &Path) -> (String, Option<String>, bool) {
    let summary = git_summary_in(dir);
    let remote = run_git(dir, &["remote", "get-url", "origin"])
        .as_deref()
        .and_then(normalize_git_remote);
    let is_worktree = summary.as_ref().is_some_and(|summary| summary.is_worktree);
    if !is_worktree {
        if let Some(remote) = &remote {
            return (remote.clone(), Some(remote.clone()), false);
        }
    }
    (format!("spc_{}", uuid::Uuid::new_v4()), remote, is_worktree)
}

fn resolve_git_path(base: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    };
    std::fs::canonicalize(&joined).unwrap_or(joined)
}

fn parse_numstat(output: &str) -> GitDiffStat {
    let mut stat = GitDiffStat::default();
    for line in output.lines() {
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(3, '\t');
        let Some(add_raw) = parts.next() else {
            continue;
        };
        let Some(del_raw) = parts.next() else {
            continue;
        };
        if parts.next().is_none() {
            continue;
        }
        stat.files += 1;
        // Binary files emit `-\t-\t<path>`; count the file with 0 line deltas.
        stat.additions += add_raw.parse::<u64>().unwrap_or(0);
        stat.deletions += del_raw.parse::<u64>().unwrap_or(0);
    }
    stat
}

pub fn git_summary_in(dir: &Path) -> Option<GitSummary> {
    if !dir.is_dir() {
        return None;
    }

    let rev = run_git(
        dir,
        &[
            "rev-parse",
            "--is-inside-work-tree",
            "--git-dir",
            "--git-common-dir",
            "--show-toplevel",
        ],
    )?;
    let mut lines = rev.lines();
    if lines.next()?.trim() != "true" {
        return None;
    }
    let git_dir_raw = lines.next()?.trim();
    let common_dir_raw = lines.next()?.trim();
    let toplevel_raw = lines.next()?.trim();

    let git_dir = resolve_git_path(dir, git_dir_raw);
    let common_dir = resolve_git_path(dir, common_dir_raw);
    let is_worktree = git_dir != common_dir;
    let worktree_name = if is_worktree {
        Path::new(toplevel_raw)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
    } else {
        None
    };

    // Prefer `symbolic-ref --short HEAD` (works even on an unborn repo with 0
    // commits), falling back to short SHA for detached HEAD.
    let branch = run_git(dir, &["symbolic-ref", "--short", "HEAD"])
        .or_else(|| run_git(dir, &["rev-parse", "--short", "HEAD"]))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "HEAD".to_string());

    let unstaged = run_git(dir, &["diff", "--numstat"])
        .map(|s| parse_numstat(&s))
        .unwrap_or_default();
    let staged = run_git(dir, &["diff", "--cached", "--numstat"])
        .map(|s| parse_numstat(&s))
        .unwrap_or_default();
    let untracked = run_git(dir, &["ls-files", "--others", "--exclude-standard"])
        .map(|s| s.lines().filter(|l| !l.is_empty()).count() as u64)
        .unwrap_or(0);

    Some(GitSummary {
        branch,
        is_worktree,
        worktree_name,
        staged,
        unstaged,
        untracked,
    })
}

#[tauri::command]
pub async fn get_git_summary(space_path: String) -> Result<Option<GitSummary>, String> {
    let path = PathBuf::from(space_path);
    tokio::task::spawn_blocking(move || git_summary_in(&path))
        .await
        .map_err(|e| format!("git summary task failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;
    use tempfile::TempDir;

    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("git must be installed");
        assert!(status.success(), "git {args:?} failed");
    }

    #[test]
    fn non_git_directory_returns_none() {
        let dir = TempDir::new().unwrap();
        assert_eq!(git_summary_in(dir.path()), None);
    }

    #[test]
    fn parse_numstat_handles_text_and_binary_rows() {
        let raw = "12\t3\tsrc/a.ts\n-\t-\tassets/logo.png\n5\t0\tsrc/b.ts\n";
        assert_eq!(
            parse_numstat(raw),
            GitDiffStat {
                additions: 17,
                deletions: 3,
                files: 3,
            }
        );
    }

    #[test]
    fn reports_branch_staged_unstaged_and_untracked_counts() {
        let dir = TempDir::new().unwrap();
        git(dir.path(), &["init", "-b", "main"]);
        fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\n").unwrap();
        git(dir.path(), &["add", "a.txt"]);
        git(dir.path(), &["commit", "-m", "init"]);

        // Clean baseline
        let clean = git_summary_in(dir.path()).expect("summary");
        assert_eq!(clean.branch, "main");
        assert!(!clean.is_worktree);
        assert_eq!(clean.worktree_name, None);
        assert_eq!(clean.staged, GitDiffStat::default());
        assert_eq!(clean.unstaged, GitDiffStat::default());
        assert_eq!(clean.untracked, 0);

        // Staged change: +2 -1
        fs::write(dir.path().join("a.txt"), "one\nTWO\nthree\nfour\n").unwrap();
        git(dir.path(), &["add", "a.txt"]);

        // Unstaged change on top: +1 -0
        fs::write(dir.path().join("a.txt"), "one\nTWO\nthree\nfour\nfive\n").unwrap();

        // Untracked file
        fs::write(dir.path().join("new.txt"), "hello\n").unwrap();

        let dirty = git_summary_in(dir.path()).expect("summary");
        assert_eq!(
            dirty.staged,
            GitDiffStat {
                additions: 2,
                deletions: 1,
                files: 1,
            }
        );
        assert_eq!(
            dirty.unstaged,
            GitDiffStat {
                additions: 1,
                deletions: 0,
                files: 1,
            }
        );
        assert_eq!(dirty.untracked, 1);
    }

    #[test]
    fn remote_urls_normalize_to_one_portable_space_key() {
        let expected = "git:github.com/archimedes-codes/archimedes";
        for raw in [
            "git@github.com:archimedes-codes/archimedes.git",
            "https://user:secret@github.com/archimedes-codes/archimedes.git/",
            "ssh://git@github.com:22/archimedes-codes/archimedes.git",
            "https://github.com/Archimedes-Codes/Archimedes",
        ] {
            assert_eq!(
                normalize_git_remote(raw).as_deref(),
                Some(expected),
                "{raw}"
            );
        }
    }

    #[test]
    fn default_ports_are_equivalent_to_omitted_ports() {
        // SSH default 22, HTTP default 80, HTTPS default 443: an explicitly
        // spelled default port normalizes to the same key as no port at all.
        let expected = "git:github.com/archimedes-codes/archimedes";
        for raw in [
            "ssh://git@github.com:22/archimedes-codes/archimedes.git",
            "git+ssh://git@github.com:22/archimedes-codes/archimedes.git",
            "http://github.com:80/archimedes-codes/archimedes.git",
            "https://github.com:443/archimedes-codes/archimedes.git",
            "https://user@github.com:443/archimedes-codes/archimedes.git",
        ] {
            assert_eq!(
                normalize_git_remote(raw).as_deref(),
                Some(expected),
                "{raw}"
            );
        }
    }

    #[test]
    fn non_default_ports_are_preserved_and_never_collide() {
        // A non-default port is part of the identity: two clones reached through
        // different non-default ports must NOT share a portable Space key.
        assert_eq!(
            normalize_git_remote("ssh://git@github.com:2222/archimedes-codes/archimedes.git")
                .as_deref(),
            Some("git:github.com:2222/archimedes-codes/archimedes")
        );
        assert_eq!(
            normalize_git_remote("https://github.com:8443/archimedes-codes/archimedes.git")
                .as_deref(),
            Some("git:github.com:8443/archimedes-codes/archimedes")
        );
        assert_eq!(
            normalize_git_remote("http://github.com:8080/archimedes-codes/archimedes.git")
                .as_deref(),
            Some("git:github.com:8080/archimedes-codes/archimedes")
        );
        let default = normalize_git_remote("ssh://git@github.com/archimedes-codes/archimedes.git");
        let other =
            normalize_git_remote("ssh://git@github.com:2222/archimedes-codes/archimedes.git");
        assert_ne!(default, other, "distinct ports must not normalize together");
        // The scp-like spelling has no port grammar: `git@host:2222/x` names a
        // PATH beginning with `2222/`, not a port.
        assert_eq!(
            normalize_git_remote("git@github.com:2222/archimedes.git").as_deref(),
            Some("git:github.com/2222/archimedes")
        );
    }

    #[test]
    fn detects_linked_worktree_and_its_branch() {
        let root = TempDir::new().unwrap();
        let main_repo = root.path().join("repo");
        let wt_dir = root.path().join("feat-wt");
        fs::create_dir_all(&main_repo).unwrap();

        git(&main_repo, &["init", "-b", "main"]);
        fs::write(main_repo.join("README.md"), "hi\n").unwrap();
        git(&main_repo, &["add", "README.md"]);
        git(&main_repo, &["commit", "-m", "init"]);
        git(
            &main_repo,
            &[
                "worktree",
                "add",
                "-b",
                "feature/sidebar",
                wt_dir.to_str().unwrap(),
            ],
        );

        let summary = git_summary_in(&wt_dir).expect("worktree summary");
        assert_eq!(summary.branch, "feature/sidebar");
        assert!(summary.is_worktree);
        assert_eq!(summary.worktree_name.as_deref(), Some("feat-wt"));
    }
}
