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

use super::{req_str, spawn_host_call, to_details};

/// Resolve the caller's ordinary visible Session identity cwd, or refuse.
/// Shared shape with `session_context::ordinary_identity` — subagent frames,
/// missing origin, unknown sessions, and narrowed tenants are all refused.
async fn ordinary_identity(
    ctx: &HostToolContext,
    origin: Option<&str>,
    is_subagent: bool,
    verb: &'static str,
) -> Result<(String, std::path::PathBuf), HostToolError> {
    if is_subagent {
        return Err(HostToolError::Invalid {
            message: format!(
                "`{verb}` is not available to a Subagent: its subject is the calling \
                 Session's own repository. Use the Session that launched the work."
            ),
        });
    }
    let Some(session_id) = origin else {
        return Err(HostToolError::Invalid {
            message: format!(
                "`{verb}` needs the calling Session's id from the frame, and this frame \
                 carried none — a delivery id is not a substitute. Nothing was written."
            ),
        });
    };
    let db = ctx.db.clone();
    let id = session_id.to_string();
    let row = spawn_host_call::<_, HostToolError, _>(verb, move || {
        Ok(db.session(&id)?)
    })
    .await?;
    let Some(row) = row else {
        return Err(HostToolError::NotFound {
            message: format!("no Session row for `{session_id}` — nothing was written"),
        });
    };
    if row.is_subagent {
        return Err(HostToolError::Invalid {
            message: format!(
                "`{verb}` is not available to a Subagent session: its subject is the \
                 calling Session's own repository."
            ),
        });
    }
    let db = ctx.db.clone();
    let id = session_id.to_string();
    let narrowed = spawn_host_call::<_, HostToolError, _>(verb, move || {
        let ids = db.chat_session_ids()?;
        let scratch = db.scratchpad_session_ids()?;
        let task = db.task_assistant_session_ids()?;
        Ok(ids.contains(&id) || scratch.contains(&id) || task.contains(&id))
    })
    .await?;
    if narrowed {
        return Err(HostToolError::Invalid {
            message: format!(
                "`{verb}` is not available to a narrowed tenant Session (Chat, Scratchpad, \
                 or Task Assistant): those keep their identity execution directory."
            ),
        });
    }
    Ok((session_id.to_string(), std::path::PathBuf::from(row.cwd)))
}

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
    let app_data_dir = facade.app_data_dir.clone().ok_or_else(|| HostToolError::Invalid {
        message: "`create_session_worktree` needs the Supervisor's app-data root, and this \
                  context carried none — nothing was created"
            .to_string(),
    })?;
    let (_session_id, identity) =
        ordinary_identity(ctx, origin, is_subagent, "create_session_worktree").await?;
    let name = req_str(params, "name")?.to_string();
    let branch = req_str(params, "branch")?.to_string();

    let name_for_call = name.clone();
    let branch_for_call = branch.clone();
    let result = spawn_host_call::<_, HostToolError, _>("create_session_worktree", move || {
        crate::commands::worktree::create_or_reuse_pub(
            "host-session",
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
        Some(to_details(
            "sessionWorktree",
            &serde_json::json!({
                "path": result.cwd,
                "branch": result.branch,
                "created": result.created,
            }),
        )?),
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
        crate::commands::worktree::list_worktrees(&identity)
            .map_err(|e| HostToolError::Invalid {
                message: e.to_string(),
            })
    })
    .await?;

    let rows: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| {
            serde_json::json!({
                "path": e.path,
                "branch": e.branch,
                "detached": e.detached,
            })
        })
        .collect();
    Ok(ToolResult::ok_text(
        format!("{} worktree(s) in this Session's repository", rows.len()),
        Some(to_details("sessionWorktrees", &rows)?),
    ))
}
