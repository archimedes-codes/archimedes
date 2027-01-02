use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tauri::State;

use crate::commands::remote_execution::RemoteExecutionError;
use crate::lever::remote::controller::ActiveTargetState;
use crate::storage::Db;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitDiffStat {
    pub additions: u64,
    pub deletions: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitSummary {
    pub branch: String,
    pub repo_root: String,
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
/// URLs still meet on another PC. The scheme determines the default port: SSH
/// (`git@`, `ssh://`, `git+ssh://`) defaults to 22, HTTP to 80, HTTPS to 443.
/// An explicitly spelled DEFAULT port is equivalent to an omitted one, but a
/// NON-DEFAULT port is part of the identity and is preserved so distinct
/// endpoints never collide.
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

    // Diff counts are repository-wide even when the caller started in a
    // nested directory or configured `diff.relative=true`. Untracked listing
    // has no `--no-relative` flag; running it from the top level gives the
    // same repository-wide scope without inventing a pathspec.
    let repo_root = resolve_git_path(dir, toplevel_raw);
    let unstaged = run_git(&repo_root, &["diff", "--numstat", "--no-relative"])
        .map(|s| parse_numstat(&s))
        .unwrap_or_default();
    let staged = run_git(
        &repo_root,
        &["diff", "--cached", "--numstat", "--no-relative"],
    )
    .map(|s| parse_numstat(&s))
    .unwrap_or_default();
    let untracked = run_git(&repo_root, &["ls-files", "--others", "--exclude-standard"])
        .map(|s| s.lines().filter(|l| !l.is_empty()).count() as u64)
        .unwrap_or(0);

    Some(GitSummary {
        branch,
        repo_root: repo_root.to_string_lossy().into_owned(),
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

fn session_identity_directory(db: &Db, session_id: &str) -> Result<Option<PathBuf>, String> {
    let Some(row) = db.session(session_id).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    if let Some(context) = db
        .session_context_dir(session_id)
        .map_err(|e| e.to_string())?
    {
        if let Ok(canonical) = std::fs::canonicalize(&context) {
            if canonical.is_dir() {
                return Ok(Some(canonical));
            }
        }
    }
    let identity = row.cwd;
    let path = std::fs::canonicalize(&identity)
        .map_err(|_| format!("session identity directory not found: {identity}"))?;
    if !path.is_dir() {
        return Err(format!(
            "session identity directory is not a directory: {identity}"
        ));
    }
    Ok(Some(path))
}

/// Probe Git at the session's stored context directory (e.g. a worktree),
/// falling back to its stored identity cwd (`sessions.cwd`). Unknown sessions
/// and non-repositories answer `None`. Remote transport is supplied separately.
#[tauri::command]
pub async fn get_session_git_summary(
    active: State<'_, Arc<ActiveTargetState>>,
    db: State<'_, Arc<Db>>,
    session_id: String,
) -> Result<Option<GitSummary>, String> {
    if let Some(controller) = active.controller() {
        let response = crate::commands::remote_execution::proxy_get_session_git_summary(
            &controller,
            &session_id,
        )
        .await
        .map_err(RemoteExecutionError::into_string)?;
        return Ok(response.summary);
    }

    let Some(path) = session_identity_directory(&db, &session_id)? else {
        return Ok(None);
    };
    tokio::task::spawn_blocking(move || git_summary_in(&path))
        .await
        .map_err(|e| format!("session git summary task failed: {e}"))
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
    fn local_session_git_summary_uses_the_stored_identity_cwd() {
        let dir = TempDir::new().unwrap();
        let identity = dir.path().join("identity");
        let nested = identity.join("nested");
        fs::create_dir_all(&nested).unwrap();
        git(&identity, &["init", "-b", "main"]);
        fs::write(identity.join("tracked.txt"), "base\n").unwrap();
        git(&identity, &["add", "tracked.txt"]);
        git(&identity, &["commit", "-m", "init"]);
        fs::write(identity.join("tracked.txt"), "changed\n").unwrap();

        let db = Db::open(&dir.path().join("archimedes.db")).expect("test db");
        db.record_session(&crate::types::SessionInfo {
            session_id: "session-1".to_string(),
            cwd: identity.clone(),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("session fixture");

        let path = session_identity_directory(&db, "session-1")
            .expect("identity path")
            .expect("stored session");
        let summary = git_summary_in(&path).expect("identity repository summary");
        assert_eq!(summary.branch, "main");
        assert_eq!(summary.unstaged.files, 1);
        assert_eq!(path, identity.canonicalize().expect("canonical identity"));
        assert_eq!(session_identity_directory(&db, "missing").unwrap(), None);
    }

    #[test]
    fn local_session_git_summary_prefers_context_directory_and_falls_back_when_removed() {
        let dir = TempDir::new().unwrap();
        let identity = dir.path().join("identity");
        let wt_dir = dir.path().join("local-wt");
        fs::create_dir_all(&identity).unwrap();
        git(&identity, &["init", "-b", "main"]);
        fs::write(identity.join("tracked.txt"), "base\n").unwrap();
        git(&identity, &["add", "tracked.txt"]);
        git(&identity, &["commit", "-m", "init"]);
        git(
            &identity,
            &[
                "worktree",
                "add",
                "-b",
                "feat/local-wt",
                wt_dir.to_str().unwrap(),
            ],
        );

        let db = Db::open(&dir.path().join("archimedes.db")).expect("test db");
        db.record_session(&crate::types::SessionInfo {
            session_id: "session-wt".to_string(),
            cwd: identity.clone(),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("session fixture");
        db.set_session_context_dir("session-wt", wt_dir.to_str().unwrap())
            .expect("set context dir");

        let path = session_identity_directory(&db, "session-wt")
            .expect("context path")
            .expect("stored session");
        let summary = git_summary_in(&path).expect("worktree summary");
        assert!(summary.is_worktree);
        assert_eq!(summary.worktree_name.as_deref(), Some("local-wt"));
        assert_eq!(summary.branch, "feat/local-wt");

        fs::remove_dir_all(&wt_dir).expect("remove worktree dir");
        let fallback = session_identity_directory(&db, "session-wt")
            .expect("fallback path")
            .expect("stored session");
        assert_eq!(
            fallback,
            identity.canonicalize().expect("canonical identity")
        );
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
        assert_eq!(
            clean.repo_root,
            dir.path().canonicalize().unwrap().to_string_lossy()
        );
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
    fn nested_directory_and_diff_relative_still_report_repository_wide_counts() {
        let dir = TempDir::new().unwrap();
        git(dir.path(), &["init", "-b", "main"]);
        git(dir.path(), &["config", "diff.relative", "true"]);
        fs::create_dir_all(dir.path().join("nested/deeper")).unwrap();
        fs::write(dir.path().join("root.txt"), "one\ntwo\n").unwrap();
        fs::write(dir.path().join("nested/child.txt"), "child\n").unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-m", "init"]);

        fs::write(dir.path().join("root.txt"), "one\nTWO\nthree\n").unwrap();
        fs::write(dir.path().join("nested/child.txt"), "child\nmore\n").unwrap();
        fs::write(dir.path().join("nested/untracked.txt"), "new\n").unwrap();
        fs::write(dir.path().join("root-untracked.txt"), "new\n").unwrap();

        let nested = dir.path().join("nested/deeper");
        let summary = git_summary_in(&nested).expect("nested summary");
        assert_eq!(
            summary.repo_root,
            dir.path().canonicalize().unwrap().to_string_lossy()
        );
        assert_eq!(summary.unstaged.files, 2);
        assert_eq!(summary.unstaged.additions, 3);
        assert_eq!(summary.untracked, 2);
    }

    #[test]
    fn repository_switch_uses_the_containing_repository() {
        let root = TempDir::new().unwrap();
        let first = root.path().join("first");
        let second = root.path().join("second");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        for repo in [&first, &second] {
            git(repo, &["init", "-b", "main"]);
            fs::write(repo.join("tracked.txt"), "base\n").unwrap();
            git(repo, &["add", "tracked.txt"]);
            git(repo, &["commit", "-m", "init"]);
        }
        fs::write(second.join("tracked.txt"), "base\nchanged\n").unwrap();
        fs::write(second.join("new.txt"), "new\n").unwrap();

        let summary = git_summary_in(&second).expect("second repo");
        assert_eq!(
            summary.repo_root,
            second.canonicalize().unwrap().to_string_lossy()
        );
        assert_eq!(summary.unstaged.files, 1);
        assert_eq!(summary.untracked, 1);
        assert_eq!(git_summary_in(root.path()), None);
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
        assert_eq!(
            summary.repo_root,
            wt_dir.canonicalize().unwrap().to_string_lossy()
        );
        assert!(summary.is_worktree);
        assert_eq!(summary.worktree_name.as_deref(), Some("feat-wt"));
    }
}
