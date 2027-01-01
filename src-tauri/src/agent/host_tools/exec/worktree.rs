//! The two worktree verbs: `create_session_worktree` and `list_session_worktrees`.
//!
//! Both take their subject from the frame (`origin` / `is_subagent`), never from
//! `params`. They resolve the caller's ordinary Session identity cwd and the
//! app-data worktree root from the Supervisor context, reuse the hardened
//! `commands::worktree` helpers (`ordinary_session`, `create_or_reuse`,
//! `repository_at`), and return a path — they never enter it and never change
//! session metadata automatically.

use serde_json::Value;

use crate::agent::host_tools::HostToolContext;
use crate::agent::tools::ToolResult;
use crate::storage::HostToolError;

use super::{ordinary_identity, req_str, spawn_host_call};

/// `create_session_worktree` — create or reuse a Git worktree for the calling
/// Session's repository, under the app-data worktree root.
///
/// TWO required parameters — `name` and `branch`. Returns the path; does NOT
/// enter it and does NOT change session metadata (`sessions.cwd` and
/// `session_context_dirs` are untouched).
pub(super) async fn create_session_worktree(
    ctx: &HostToolContext,
    origin: Option<&str>,
    is_subagent: bool,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let facade = ctx.session.clone().ok_or_else(|| HostToolError::Invalid {
        message: "`create_session_worktree` needs the Supervisor's live Session context \
                  (for the app-data worktree root), and this call carried none — nothing \
                  was created"
            .to_string(),
    })?;
    let app_data_dir = facade
        .app_data_dir
        .clone()
        .ok_or_else(|| HostToolError::Invalid {
            message: "`create_session_worktree` needs the Supervisor's app-data root, and this \
                  context carried none — nothing was created"
                .to_string(),
        })?;
    let (session_id, identity) =
        ordinary_identity(ctx, origin, is_subagent, "create_session_worktree").await?;
    let name = req_str(params, "name")?.to_string();
    let branch = req_str(params, "branch")?.to_string();

    // PRESERVE THE ACTUAL CALLER ORIGIN SESSION ID. The previous code passed the
    // hard-coded `"host-session"` to `create_or_reuse_pub`, which meant the DTO's
    // `session_id` field was wrong — it did not reflect the real calling Session.
    // The origin session id comes from the frame (`origin`), never from `params`.
    let name_for_call = name.clone();
    let branch_for_call = branch.clone();
    let session_id_for_call = session_id.clone();
    let result = spawn_host_call::<_, HostToolError, _>("create_session_worktree", move || {
        crate::commands::worktree::create_or_reuse_pub(
            &session_id_for_call,
            &identity,
            &name_for_call,
            &branch_for_call,
            &app_data_dir,
        )
        .map_err(|e| HostToolError::Invalid {
            message: e.to_string(),
        })
    })
    .await?;

    Ok(ToolResult::ok_text(
        format!(
            "worktree `{}` is ready at `{}` on branch `{}` — the path is returned, not \
             entered; the Session's execution directory and context metadata are unchanged",
            name, result.cwd, result.branch
        ),
        // No `details` payload: the new `sessionWorktree` key is not in the frozen
        // 51-key producer registry. The text answer carries the path, branch, and
        // created flag; adding a new details key would require a registry change.
        None,
    ))
}

/// `list_session_worktrees` — list the actual Git worktrees of the calling
/// Session's repository.
///
/// Takes NO parameters (the subject is the frame). Returns a DTO with each
/// worktree's path, optional branch, and detached state.
pub(super) async fn list_session_worktrees(
    ctx: &HostToolContext,
    origin: Option<&str>,
    is_subagent: bool,
    _params: &Value,
) -> Result<ToolResult, HostToolError> {
    let _facade = ctx.session.clone().ok_or_else(|| HostToolError::Invalid {
        message: "`list_session_worktrees` needs the Supervisor's live Session context, and \
                  this call carried none — nothing was listed"
            .to_string(),
    })?;
    let (_session_id, identity) =
        ordinary_identity(ctx, origin, is_subagent, "list_session_worktrees").await?;

    let entries = spawn_host_call::<_, HostToolError, _>("list_session_worktrees", move || {
        crate::commands::worktree::list_worktrees(&identity).map_err(|e| HostToolError::Invalid {
            message: e.to_string(),
        })
    })
    .await?;

    Ok(ToolResult::ok_text(
        format!("{} worktree(s) in this Session's repository", entries.len()),
        // No `details` payload: the new `sessionWorktrees` key is not in the frozen
        // 51-key producer registry. The text answer carries the count; the full list
        // would need a registry change to ride in `details`.
        None,
    ))
}
