//! Create or safely reuse one session's Git worktree.
//!
//! Repository discovery and input validation live in the parent `worktree`
//! module; this child owns the creation/reuse subject.

use std::path::Path;

use crate::agent::SessionError;

use super::{
    canonical_existing, command_error, destination_for, ensure_worktree_root, git_cli_path,
    io_error, repository_at, run_git, valid_portable_component, validate_branch, worktree_root,
    SessionWorktreeResult,
};

pub(crate) fn create_or_reuse(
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
    // `destination_for` deliberately returns the canonical path for the
    // containment and reuse checks below. On Windows that is a verbatim
    // `\\?\` path, which Git for Windows rejects as a CLI pathname. Pass Git
    // the ordinary spelling while retaining the canonical path for all local
    // validation and for the returned `cwd`.
    let destination_string = git_cli_path(&destination);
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
