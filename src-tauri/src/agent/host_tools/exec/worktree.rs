//! The two worktree verbs: `create_session_worktree` and `list_session_worktrees`.
//!
//! Both take their subject from the frame (`origin` / `is_subagent`), never from
//! `params`. They resolve the caller's ordinary Session identity cwd and the
//! app-data worktree root from the Supervisor context and reuse the hardened
//! `commands::worktree` helpers (`create_or_reuse`, `list_worktrees`).
//! `create_session_worktree` also persists the new/reused worktree as the
//! Session's metadata-only context directory (`session_context_dirs`) and emits
//! `session-context-directory` so the Git sidebar switches to the worktree;
//! `sessions.cwd` and the shell execution directory stay unchanged.

use serde_json::Value;

use crate::agent::host_tools::HostToolContext;
use crate::agent::tools::ToolResult;
use crate::storage::HostToolError;

use super::{data_content, ordinary_identity, req_str, spawn_host_call, to_details};

/// `create_session_worktree` — create or reuse a Git worktree for the calling
/// Session's repository, under the app-data worktree root.
///
/// TWO required parameters — `name` and `branch`. Returns the path and updates
/// the Session's metadata-only `session_context_dirs` row + emits
/// `session-context-directory` so the Git sidebar immediately displays the
/// worktree. Does NOT change `sessions.cwd` or the shell execution directory.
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
    let app_data_dir = facade.app_data_dir.clone();
    let (session_id, identity) =
        ordinary_identity(ctx, origin, is_subagent, "create_session_worktree").await?;
    let app_data_dir = app_data_dir.ok_or_else(|| HostToolError::Invalid {
        message: "`create_session_worktree` needs the Supervisor's app-data root, and this \
              context carried none — nothing was created"
            .to_string(),
    })?;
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
        crate::create_or_reuse_pub(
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

    let db = ctx.db.clone();
    let id_for_context = session_id.clone();
    let cwd_for_context = result.cwd.clone();
    let canonical = spawn_host_call::<_, HostToolError, _>("create_session_worktree", move || {
        Ok(db.set_session_context_dir(&id_for_context, &cwd_for_context)?)
    })
    .await?;

    if let (Some(sink), Some(canonical)) = (facade.sink, canonical.as_deref()) {
        sink.emit(
            "session-context-directory",
            serde_json::json!({
                "sessionId": session_id,
                "cwd": canonical,
            }),
        );
    }

    let reported_cwd = canonical.as_deref().unwrap_or(&result.cwd);
    Ok(ToolResult::ok_text(
        format!(
            "worktree `{}` is ready at `{}` on branch `{}` — the Session's Git sidebar \
             context directory has been updated to this worktree; the shell execution \
             directory and sessions.cwd are unchanged",
            name, reported_cwd, result.branch
        ),
        Some(to_details("sessionWorktree", &result)?),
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
        crate::list_worktrees(&identity).map_err(|e| HostToolError::Invalid {
            message: e.to_string(),
        })
    })
    .await?;

    let content = data_content(
        format!(
            "{} worktree(s) in this Session's repository; each entry includes its `path`, optional `branch`, and `detached` state",
            entries.len()
        ),
        "sessionWorktrees",
        &entries,
    )?;
    Ok(ToolResult::ok_text(
        content,
        Some(to_details("sessionWorktrees", &entries)?),
    ))
}
