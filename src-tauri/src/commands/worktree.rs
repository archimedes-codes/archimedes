//! Local-only Git worktree creation and safe reuse for an ordinary session.
//!
//! This command changes no session row. It answers with a directory; the
//! renderer must explicitly approve entering it through the existing
//! execution-directory relocation command.

use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::State;

use crate::agent::{SessionError, SessionManager};
use crate::lever::remote::controller::ActiveTargetState;
use crate::storage::Db;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorktreeResult {
    pub session_id: String,
    pub cwd: String,
    pub branch: String,
    pub created: bool,
    pub outside_space: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorktreeEntry {
    path: PathBuf,
    branch: Option<String>,
    detached: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Repository {
    root: PathBuf,
    common_git_dir: PathBuf,
    head_branch: Option<String>,
    worktrees: Vec<WorktreeEntry>,
}

fn command_error(message: impl Into<String>) -> SessionError {
    SessionError::Command {
        error: message.into(),
    }
}

fn io_error(error: impl std::fmt::Display) -> SessionError {
    SessionError::Io(error.to_string())
}

fn run_git(dir: &Path, args: &[&str]) -> Result<String, SessionError> {
    let output = crate::agent::childproc::command_std("git")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .map_err(io_error)?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(command_error(format!(
            "git {} failed: {}",
            args.join(" "),
            detail.trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_path(dir: &Path, raw: &str) -> PathBuf {
    let path = Path::new(raw);
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        dir.join(path)
    };
    std::fs::canonicalize(joined).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            dir.join(path)
        }
    })
}

fn parse_worktrees(output: &str) -> Vec<WorktreeEntry> {
    let mut entries: Vec<WorktreeEntry> = Vec::new();
    let mut current: Option<WorktreeEntry> = None;
    let finish = |entry: &mut Option<WorktreeEntry>, entries: &mut Vec<WorktreeEntry>| {
        if let Some(entry) = entry.take() {
            entries.push(entry);
        }
    };
    for line in output.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            finish(&mut current, &mut entries);
            current = Some(WorktreeEntry {
                path: PathBuf::from(path),
                branch: None,
                detached: false,
            });
        } else if let Some(branch) = line.strip_prefix("branch ") {
            if let Some(entry) = current.as_mut() {
                entry.branch = Some(branch.trim_start_matches("refs/heads/").to_string());
            }
        } else if line == "detached" {
            if let Some(entry) = current.as_mut() {
                entry.detached = true;
            }
        }
    }
    finish(&mut current, &mut entries);
    entries
}

fn repository_at(identity: &Path) -> Result<Repository, SessionError> {
    let revision = run_git(
        identity,
        &[
            "rev-parse",
            "--is-inside-work-tree",
            "--show-toplevel",
            "--git-common-dir",
        ],
    )?;
    let lines: Vec<&str> = revision.lines().collect();
    if lines.len() != 3 || lines[0].trim() != "true" {
        return Err(command_error(
            "the session identity directory is not a Git worktree",
        ));
    }
    let root = git_path(identity, lines[1].trim());
    let common_git_dir = git_path(identity, lines[2].trim());
    if !root.is_dir() || !common_git_dir.is_dir() {
        return Err(command_error(
            "the Git repository metadata could not be resolved",
        ));
    }
    let head_branch = run_git(identity, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        .ok()
        .map(|branch| branch.trim().to_string())
        .filter(|branch| !branch.is_empty());
    let worktrees = parse_worktrees(&run_git(identity, &["worktree", "list", "--porcelain"])?);
    Ok(Repository {
        root,
        common_git_dir,
        head_branch,
        worktrees,
    })
}

fn valid_portable_component(value: &str, label: &str) -> Result<String, SessionError> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.contains('/')
        || value.contains('\\')
        || value.contains('\0')
        || value.contains(':')
        || value.starts_with('.')
        || value.ends_with(' ')
        || value.ends_with('.')
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(command_error(format!(
            "{label} must be one safe portable name (letters, digits, dot, dash, underscore)"
        )));
    }
    let path = Path::new(value);
    if path.is_absolute()
        || path.components().count() != 1
        || !matches!(path.components().next(), Some(Component::Normal(_)))
    {
        return Err(command_error(format!(
            "{label} is not a safe relative name"
        )));
    }
    Ok(value.to_string())
}

fn validate_branch(branch: &str) -> Result<(), SessionError> {
    if branch.starts_with('-') || branch == "HEAD" || branch.starts_with("refs/") {
        return Err(command_error("branch must be a short local branch name"));
    }
    if branch.is_empty()
        || branch.starts_with('/')
        || branch.ends_with('/')
        || branch.contains("..")
        || branch.contains("//")
        || branch.contains("@{")
        || branch.contains('\\')
        || branch.contains('\0')
        || branch.chars().any(char::is_control)
        || branch.contains(' ')
        || branch.contains('~')
        || branch.contains('^')
        || branch.contains(':')
        || branch.contains('?')
        || branch.contains('*')
        || branch.contains('[')
        || branch.split('/').any(|part| {
            part.is_empty()
                || part.starts_with('.')
                || part.ends_with('.')
                || part.ends_with(".lock")
        })
    {
        return Err(command_error(
            "branch is not a valid portable Git branch name",
        ));
    }
    Ok(())
}

fn repo_key(common_git_dir: &Path) -> String {
    let digest = Sha256::digest(common_git_dir.to_string_lossy().as_bytes());
    format!("{:x}", digest)
}

fn worktree_root(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("worktrees")
}

fn ensure_worktree_root(root: &Path) -> Result<PathBuf, SessionError> {
    std::fs::create_dir_all(root).map_err(io_error)?;
    let canonical = std::fs::canonicalize(root).map_err(io_error)?;
    if !canonical.is_dir() {
        return Err(command_error("the worktree root is not a directory"));
    }
    Ok(canonical)
}

fn destination_for(
    repository: &Repository,
    root: &Path,
    name: &str,
) -> Result<PathBuf, SessionError> {
    let repo_dir = root.join(repo_key(&repository.common_git_dir));
    if repo_dir.symlink_metadata().is_ok() {
        let canonical = std::fs::canonicalize(&repo_dir).map_err(io_error)?;
        if !canonical.is_dir() || !canonical.starts_with(root) {
            return Err(command_error(
                "the repository worktree directory is unsafe or outside the worktree root",
            ));
        }
    } else {
        std::fs::create_dir(&repo_dir).map_err(io_error)?;
    }
    let repo_dir = std::fs::canonicalize(repo_dir).map_err(io_error)?;
    if !repo_dir.starts_with(root) {
        return Err(command_error(
            "the repository worktree directory is outside the worktree root",
        ));
    }
    let destination = repo_dir.join(name);
    if destination.parent() != Some(repo_dir.as_path()) {
        return Err(command_error(
            "the worktree destination is outside the worktree root",
        ));
    }
    Ok(destination)
}

fn canonical_existing(path: &Path) -> Result<PathBuf, SessionError> {
    let canonical = std::fs::canonicalize(path).map_err(io_error)?;
    if !canonical.is_dir() {
        return Err(command_error("the worktree path is not a directory"));
    }
    Ok(canonical)
}

fn create_or_reuse(
    session_id: &str,
    identity: &Path,
    name: &str,
    branch: &str,
    app_data_dir: &Path,
) -> Result<SessionWorktreeResult, SessionError> {
    let name = valid_portable_component(name, "worktree name")?;
    validate_branch(branch)?;
    let identity = canonical_existing(identity)?;
    let repository = repository_at(&identity)?;
    if repository.head_branch.is_none() {
        return Err(command_error(
            "the identity repository has a detached HEAD; refusing worktree creation or reuse",
        ));
    }
    let root = ensure_worktree_root(&worktree_root(app_data_dir))?;
    let destination = destination_for(&repository, &root, &name)?;
    if destination.symlink_metadata().is_ok() {
        let metadata = destination.symlink_metadata().map_err(io_error)?;
        if metadata.file_type().is_symlink() {
            return Err(command_error(
                "a symlink cannot be reused as a worktree destination",
            ));
        }
        let cwd = canonical_existing(&destination)?;
        let entry = repository
            .worktrees
            .iter()
            .find(|entry| {
                std::fs::canonicalize(&entry.path)
                    .map(|path| path == cwd)
                    .unwrap_or(false)
            })
            .ok_or_else(|| {
                command_error("a non-worktree path already exists at the requested destination")
            })?;
        let reused = repository_at(&cwd)?;
        if reused.common_git_dir != repository.common_git_dir {
            return Err(command_error(
                "the requested worktree belongs to a different repository",
            ));
        }
        if entry.detached || entry.branch.as_deref() != Some(branch) {
            return Err(command_error(
                "the requested worktree path is detached or uses a different branch",
            ));
        }
        if reused.head_branch.as_deref() != Some(branch) {
            return Err(command_error(
                "the requested worktree is not on the requested branch",
            ));
        }
        let outside_space = !cwd.starts_with(&identity);
        return Ok(SessionWorktreeResult {
            session_id: session_id.to_string(),
            cwd: cwd.to_string_lossy().into_owned(),
            branch: branch.to_string(),
            created: false,
            outside_space,
        });
    }

    if let Some(entry) = repository
        .worktrees
        .iter()
        .find(|entry| entry.branch.as_deref() == Some(branch))
    {
        return Err(command_error(format!(
            "branch {branch} is already checked out at {}",
            entry.path.display()
        )));
    }
    if repository.head_branch.is_none() {
        return Err(command_error(
            "the identity repository has a detached HEAD; refusing worktree creation",
        ));
    }

    let branch_exists = run_git(
        &repository.root,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok();
    let mut args = vec!["worktree", "add"];
    let destination_string = destination.to_string_lossy().into_owned();
    if branch_exists {
        args.push(&destination_string);
        args.push(branch);
    } else {
        args.extend(["-b", branch, &destination_string]);
    }
    run_git(&repository.root, &args)?;

    let cwd = canonical_existing(&destination)?;
    if !cwd.starts_with(&root) {
        return Err(command_error(
            "Git created the worktree outside the approved root",
        ));
    }
    let actual = repository_at(&cwd)?;
    if actual.common_git_dir != repository.common_git_dir {
        return Err(command_error(
            "the created worktree belongs to a different repository",
        ));
    }
    if actual.head_branch.as_deref() != Some(branch) {
        return Err(command_error(
            "the created worktree is not on the requested branch",
        ));
    }
    let outside_space = !cwd.starts_with(&identity);
    Ok(SessionWorktreeResult {
        session_id: session_id.to_string(),
        cwd: cwd.to_string_lossy().into_owned(),
        branch: branch.to_string(),
        created: true,
        outside_space,
    })
}

fn ordinary_session(db: &Db, session_id: &str) -> Result<PathBuf, SessionError> {
    let row =
        db.session(session_id)
            .map_err(io_error)?
            .ok_or_else(|| SessionError::UnknownSession {
                id: session_id.to_string(),
            })?;
    if row.is_subagent {
        return Err(command_error("subagent sessions cannot enter a worktree"));
    }
    let narrowed = db
        .chat_session_ids()
        .and_then(|ids| {
            Ok(ids.contains(session_id)
                || db.scratchpad_session_ids()?.contains(session_id)
                || db.task_assistant_session_ids()?.contains(session_id))
        })
        .map_err(io_error)?;
    if narrowed {
        return Err(command_error(
            "narrowed tenants keep their identity execution directory",
        ));
    }
    Ok(PathBuf::from(row.cwd))
}

#[cfg(test)]
fn create_session_worktree_inner(
    db: &Db,
    session_id: &str,
    name: &str,
    branch: &str,
    app_data_dir: &Path,
) -> Result<SessionWorktreeResult, SessionError> {
    let identity = ordinary_session(db, session_id)?;
    create_or_reuse(session_id, &identity, name, branch, app_data_dir)
}

#[tauri::command]
pub async fn create_session_worktree(
    active: State<'_, Arc<ActiveTargetState>>,
    db: State<'_, Arc<Db>>,
    manager: State<'_, Arc<SessionManager>>,
    session_id: String,
    name: String,
    branch: String,
) -> Result<SessionWorktreeResult, SessionError> {
    active
        .ensure_local("create_session_worktree")
        .map_err(command_error)?;
    let app_data_dir = dirs::data_dir()
        .map(|path| path.join("archimedes"))
        .ok_or_else(|| command_error("could not resolve the platform data dir"))?;
    let db = db.inner().clone();
    let manager = manager.inner().clone();
    let identity = ordinary_session(&db, &session_id)?;
    if manager
        .is_narrowed_tenant(&session_id, &identity, &identity.to_string_lossy(), &db)
        .await?
    {
        return Err(command_error(
            "narrowed tenants keep their identity execution directory",
        ));
    }
    tauri::async_runtime::spawn_blocking(move || {
        create_or_reuse(&session_id, &identity, &name, &branch, &app_data_dir)
    })
    .await
    .map_err(io_error)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::ScratchDir;
    use crate::types::SessionInfo;
    use serde_json::json;
    use std::process::Command;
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

    fn repository(parent: &Path, name: &str) -> PathBuf {
        let repo = parent.join(name);
        std::fs::create_dir_all(&repo).expect("repository directory");
        git(&repo, &["init", "-b", "main"]);
        std::fs::write(repo.join("README.md"), "base\n").expect("readme");
        git(&repo, &["add", "README.md"]);
        git(&repo, &["commit", "-m", "initial"]);
        repo
    }

    fn fixture() -> (ScratchDir, Db, PathBuf, PathBuf) {
        let dir = ScratchDir::in_env_temp("worktree-command-", "tests");
        let db = Db::open(&dir.join("test.db")).expect("database opens");
        let repo = repository(dir.path(), "repo");
        db.upsert_space(&repo.to_string_lossy(), true)
            .expect("register Space");
        db.record_session(&SessionInfo {
            session_id: "s1".to_string(),
            cwd: repo.clone(),
            capabilities: json!({ "loadSession": true }),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("record session");
        let data = dir.join("data");
        std::fs::create_dir(&data).expect("data directory");
        (dir, db, repo, data)
    }

    #[test]
    fn worktree_dto_serializes_camel_case_fields() {
        let value = serde_json::to_value(SessionWorktreeResult {
            session_id: "s1".to_string(),
            cwd: "/tmp/worktree".to_string(),
            branch: "feature/test".to_string(),
            created: true,
            outside_space: true,
        })
        .expect("serialize");
        assert_eq!(
            value,
            json!({
                "sessionId": "s1",
                "cwd": "/tmp/worktree",
                "branch": "feature/test",
                "created": true,
                "outsideSpace": true
            })
        );
    }

    #[test]
    fn worktree_creates_a_linked_worktree_under_the_data_root() {
        let (_dir, db, repo, data) = fixture();
        let result = create_session_worktree_inner(&db, "s1", "session-one", "feature/one", &data)
            .expect("create worktree");
        let cwd = PathBuf::from(&result.cwd);
        assert!(result.created);
        assert!(result.outside_space);
        assert_eq!(result.session_id, "s1");
        assert_eq!(result.branch, "feature/one");
        assert!(cwd.starts_with(data.join("worktrees")));
        assert_eq!(
            run_git(&cwd, &["branch", "--show-current"]).unwrap().trim(),
            "feature/one"
        );
        assert_eq!(
            db.session("s1").unwrap().unwrap().cwd,
            repo.to_string_lossy()
        );
    }

    #[test]
    fn worktree_creates_from_an_existing_unchecked_out_branch() {
        let (_dir, db, repo, data) = fixture();
        git(&repo, &["branch", "feature/existing"]);
        let result =
            create_session_worktree_inner(&db, "s1", "existing", "feature/existing", &data)
                .expect("create from existing branch");
        assert!(result.created);
        assert_eq!(
            run_git(Path::new(&result.cwd), &["branch", "--show-current"])
                .unwrap()
                .trim(),
            "feature/existing"
        );
    }

    #[test]
    fn worktree_reuses_the_same_repository_branch_and_path() {
        let (_dir, db, _repo, data) = fixture();
        let first = create_session_worktree_inner(&db, "s1", "session-one", "feature/one", &data)
            .expect("create worktree");
        let second = create_session_worktree_inner(&db, "s1", "session-one", "feature/one", &data)
            .expect("reuse worktree");
        assert!(!second.created);
        assert_eq!(second.cwd, first.cwd);
        assert_eq!(second.branch, first.branch);
    }

    #[test]
    fn worktree_separates_same_name_across_different_repositories() {
        let (dir, db, _repo, data) = fixture();
        let other = repository(dir.path(), "other");
        db.upsert_space(&other.to_string_lossy(), true)
            .expect("register other Space");
        db.record_session(&SessionInfo {
            session_id: "s2".to_string(),
            cwd: other.clone(),
            capabilities: json!({ "loadSession": true }),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("record second session");
        let first = create_session_worktree_inner(&db, "s1", "shared", "feature/one", &data)
            .expect("first repository worktree");
        let second = create_session_worktree_inner(&db, "s2", "shared", "feature/two", &data)
            .expect("same name in a different repository");
        assert_ne!(first.cwd, second.cwd);
        assert!(second
            .cwd
            .contains(&repo_key(&repository_at(&other).unwrap().common_git_dir)));
    }

    #[cfg(unix)]
    #[test]
    fn worktree_refuses_an_existing_path_from_a_different_repository() {
        let (dir, db, _repo, data) = fixture();
        let other = repository(dir.path(), "other");
        let first = create_session_worktree_inner(&db, "s1", "shared", "feature/one", &data)
            .expect("first repository worktree");
        let other_repo = repository_at(&other).expect("other repository");
        let destination = data
            .join("worktrees")
            .join(repo_key(&other_repo.common_git_dir))
            .join("shared");
        std::fs::create_dir_all(destination.parent().unwrap())
            .expect("repository destination parent");
        std::os::unix::fs::symlink(&first.cwd, &destination).expect("cross-repository symlink");
        db.upsert_space(&other.to_string_lossy(), true)
            .expect("register other Space");
        db.record_session(&SessionInfo {
            session_id: "s2".to_string(),
            cwd: other,
            capabilities: json!({ "loadSession": true }),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("record second session");
        let error = create_session_worktree_inner(&db, "s2", "shared", "feature/two", &data)
            .expect_err("a symlink into another repository must not be reused");
        assert!(error.to_string().contains("symlink"));
    }

    #[test]
    fn worktree_refuses_a_branch_checked_out_elsewhere() {
        let (_dir, db, repo, data) = fixture();
        let elsewhere = repo.parent().unwrap().join("elsewhere");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "feature/taken",
                elsewhere.to_str().unwrap(),
            ],
        );
        let error = create_session_worktree_inner(&db, "s1", "session-one", "feature/taken", &data)
            .expect_err("an existing branch checkout must be refused");
        assert!(error.to_string().contains("already checked out"));
    }

    #[test]
    fn worktree_refuses_a_detached_identity_repository() {
        let (_dir, db, repo, data) = fixture();
        git(&repo, &["checkout", "--detach", "HEAD"]);
        let error = create_session_worktree_inner(&db, "s1", "session-one", "feature/one", &data)
            .expect_err("detached identity must be refused");
        assert!(error.to_string().contains("detached") || error.to_string().contains("worktree"));
    }

    #[test]
    fn worktree_refuses_unsafe_names_and_branches() {
        let (_dir, db, _repo, data) = fixture();
        for name in [
            "",
            ".",
            "..",
            "../escape",
            "/absolute",
            "a/b",
            "a\\b",
            ".hidden",
        ] {
            assert!(
                create_session_worktree_inner(&db, "s1", name, "feature/one", &data).is_err(),
                "unsafe name accepted: {name}"
            );
        }
        for branch in [
            "",
            "../escape",
            "feature//bad",
            "feature/bad..name",
            "feature/bad lock",
        ] {
            assert!(
                create_session_worktree_inner(&db, "s1", "safe", branch, &data).is_err(),
                "unsafe branch accepted: {branch}"
            );
        }
    }

    #[test]
    fn worktree_refuses_an_existing_non_worktree_destination() {
        let (_dir, db, _repo, data) = fixture();
        let root = ensure_worktree_root(&worktree_root(&data)).expect("worktree root");
        let repository = repository_at(&PathBuf::from(db.session("s1").unwrap().unwrap().cwd))
            .expect("repository");
        let repo_dir = root.join(repo_key(&repository.common_git_dir));
        std::fs::create_dir_all(&repo_dir).expect("repository worktree directory");
        std::fs::create_dir(repo_dir.join("occupied")).expect("occupied path");
        let error = create_session_worktree_inner(&db, "s1", "occupied", "feature/one", &data)
            .expect_err("an existing plain directory is not a reusable worktree");
        assert!(error.to_string().contains("non-worktree"));
    }

    #[test]
    fn worktree_refuses_subagents_and_narrowed_tenants() {
        let (_dir, db, repo, data) = fixture();
        db.record_session(&SessionInfo {
            session_id: "child".to_string(),
            cwd: repo.clone(),
            capabilities: json!({ "loadSession": true }),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: true,
        })
        .expect("record child");
        assert!(create_session_worktree_inner(&db, "child", "safe", "feature/one", &data).is_err());
        db.record_scratchpad_session("s1", &repo.to_string_lossy())
            .expect("mark scratchpad");
        assert!(create_session_worktree_inner(&db, "s1", "safe", "feature/one", &data).is_err());
    }

    #[test]
    fn worktree_refuses_a_session_outside_a_registered_space() {
        let (_dir, db, _repo, data) = fixture();
        let outside = _dir.path().join("outside");
        std::fs::create_dir(&outside).expect("outside directory");
        db.record_session(&SessionInfo {
            session_id: "outside".to_string(),
            cwd: outside,
            capabilities: json!({ "loadSession": true }),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("record outside session");
        assert!(
            create_session_worktree_inner(&db, "outside", "safe", "feature/one", &data).is_err()
        );
    }

    #[test]
    fn worktree_parse_porcelain_preserves_branches_and_detached_entries() {
        let entries = parse_worktrees(
            "worktree /tmp/main\nHEAD 0123456\nbranch refs/heads/main\n\nworktree /tmp/detached\nHEAD 0123456\ndetached\n\n",
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].branch.as_deref(), Some("main"));
        assert!(!entries[0].detached);
        assert!(entries[1].detached);
        assert_eq!(entries[1].branch, None);
    }

    #[test]
    fn worktree_branch_validation_rejects_option_like_revisions() {
        for branch in ["-b", "--help", "HEAD", "refs/heads/main"] {
            assert!(
                validate_branch(branch).is_err(),
                "unsafe branch accepted: {branch}"
            );
        }
    }

    #[test]
    fn worktree_remote_policy_refuses_the_command() {
        assert!(crate::commands::remote_policy::is_local_data_command(
            "create_session_worktree"
        ));
    }

    #[test]
    fn worktree_rejects_option_like_branch_before_git() {
        let (_dir, db, _repo, data) = fixture();
        let error = create_session_worktree_inner(&db, "s1", "safe", "--help", &data)
            .expect_err("option-like branches must not reach Git");
        assert!(error.to_string().contains("branch"));
    }
}
