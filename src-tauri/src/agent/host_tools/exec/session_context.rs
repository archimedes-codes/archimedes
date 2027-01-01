//! The two session-context verbs whose subject is the CALLING Session and whose
//! substance is the Supervisor's live manager: `change_session_directory` (persist
//! metadata-only Git/Sidebar context) and `save_session` (promote the calling
//! Space Scratchpad through the native promotion lifecycle).
//!
//! Both take their subject from the frame (`origin` / `is_subagent`), never from
//! `params` — a session id in model JSON is a session id the model chose. Both
//! refuse when the context carries no [`SessionContextFacade`]: the ACP MCP bridge
//! and every DB-only test context pass `None`, and these verbs have no DB-only
//! shortcut — `save_session` in particular must route through
//! `SessionManager::promote_scratchpad_session`.

use serde_json::Value;

use crate::agent::host_tools::HostToolContext;
use crate::agent::tools::ToolResult;
use crate::storage::HostToolError;

use super::{classify_caller, opt_str, ordinary_identity, spawn_host_call, CallerTenant};

/// `change_session_directory` — persist a metadata-only context directory for the
///
/// ONE required parameter — `cwd` — and the subject comes from the frame. The
/// write goes to `session_context_dirs` ONLY: it never calls
/// `change_execution_directory`, never mutates `sessions.cwd`, and never touches
/// `session_execution_dirs`, `StartEnv.execution_cwd`, the ACP process cwd, or the
/// shell cwd. The answer says so explicitly.
pub(super) async fn change_session_directory(
    ctx: &HostToolContext,
    origin: Option<&str>,
    is_subagent: bool,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let facade = ctx.session.clone().ok_or_else(|| HostToolError::Invalid {
        message: "`change_session_directory` needs the Supervisor's live Session context, \
                  and this call carried none — nothing was written"
            .to_string(),
    })?;
    let (session_id, _identity) =
        ordinary_identity(ctx, origin, is_subagent, "change_session_directory").await?;
    let cwd: String = opt_str(params, "cwd")?
        .ok_or_else(|| HostToolError::Invalid {
            message: "missing or invalid `cwd` string".to_string(),
        })?
        .to_string();

    let db = ctx.db.clone();
    let id = session_id.clone();
    let cwd_for_write = cwd.clone();
    let Some(canonical) =
        spawn_host_call::<_, HostToolError, _>("change_session_directory", move || {
            Ok(db.set_session_context_dir(&id, &cwd_for_write)?)
        })
        .await?
    else {
        return Err(HostToolError::NotFound {
            message: format!("no Session row for `{session_id}` — nothing was written"),
        });
    };

    // Use the DB setter's one result for both the response and the event. The
    // response must not report the caller's non-canonical spelling, and the
    // async worker must not perform a second synchronous DB read here.
    if let Some(sink) = facade.sink {
        sink.emit(
            "session-context-directory",
            serde_json::json!({
                "sessionId": session_id,
                "cwd": canonical,
            }),
        );
    }

    Ok(ToolResult::ok_text(
        format!(
            "context directory for this Session is now `{session_id}`'s stored context at \
             `{canonical}`; the shell execution directory is unchanged — sessions.cwd, the \
             execution directory, the ACP process cwd, and the shell cwd all keep their \
             current values"
        ),
        // No `details` payload: the new `sessionContextDirectory` key is not in
        // the frozen producer registry (`toolDetailsRegistry.test.ts`). The text
        // answer carries the full information; adding a new details key would
        // require a registry change, which is out of scope for this commit.
        None,
    ))
}

/// `save_session` — promote the calling Space Scratchpad Session through the
/// native promotion lifecycle.
///
/// Takes an EMPTY parameter object and the origin Session id from the frame.
/// Allows only the calling Space Scratchpad: refuses Chat Scratchpad callers
/// (their promotion uses a different chat-marker lifecycle), already-promoted
/// sessions, subagents, and narrowed tenants. Reuses
/// `SessionManager::promote_scratchpad_session` — removes only the Scratchpad
/// marker, preserves the transcript and live runtime, registers the Space, and
/// runs the existing naming flow. Emits `session-saved` with
/// `{sessionId, spacePath}` after successful promotion; the frontend uses that
/// event to perform the same store promotion/navigation as the Save Session
/// button, without invoking the promotion IPC twice.
pub(super) async fn save_session(
    ctx: &HostToolContext,
    origin: Option<&str>,
    is_subagent: bool,
    _params: &Value,
) -> Result<ToolResult, HostToolError> {
    let facade = ctx.session.clone().ok_or_else(|| HostToolError::Invalid {
        message: "`save_session` needs the Supervisor's live SessionManager, and this call \
                  carried none — nothing was promoted"
            .to_string(),
    })?;
    if is_subagent {
        return Err(HostToolError::Invalid {
            message: "`save_session` is not available to a Subagent: a child's completion \
                      is not a Scratchpad promotion. Save in the Session that launched the work."
                .to_string(),
        });
    }
    let Some(session_id) = origin else {
        return Err(HostToolError::Invalid {
            message: "`save_session` needs the calling Session's id from the frame, and this \
                      frame carried none — nothing was promoted"
                .to_string(),
        });
    };
    let manager = facade
        .manager
        .clone()
        .ok_or_else(|| HostToolError::Invalid {
            message: "`save_session` needs the live SessionManager to run the native promotion \
                  lifecycle, and this context carried none — nothing was promoted"
                .to_string(),
        })?;

    // The caller must be a verified Space Scratchpad — check the marker BEFORE
    // promoting. Keep the classified tenant for the refusal reason so a Chat
    // Scratchpad or an ambiguous marker is not reported as an ordinary Session.
    let app_data_dir = facade.app_data_dir.clone();
    let mail_workspace_cwd_keys = facade.mail_workspace_cwd_keys.clone();
    let db = ctx.db.clone();
    let id = session_id.to_string();
    let (space, tenant) = spawn_host_call::<_, HostToolError, _>("save_session", move || {
        let Some(row) = db.session(&id)? else {
            return Err(HostToolError::NotFound {
                message: format!("no Session row for `{id}`"),
            });
        };
        if row.is_subagent {
            return Err(HostToolError::Invalid {
                message: format!("`save_session` is not available to Subagent session `{id}`"),
            });
        }
        let tenant = classify_caller(
            &db,
            &id,
            std::path::Path::new(&row.cwd),
            app_data_dir.as_deref(),
            mail_workspace_cwd_keys,
        )
        .map_err(HostToolError::from)?;
        let space = if matches!(tenant, CallerTenant::SpaceScratchpad) {
            db.scratchpad_session_space(&id)?
        } else {
            None
        };
        Ok((space, tenant))
    })
    .await?;
    let Some(_space_path) = space else {
        let reason = match tenant {
            CallerTenant::Chat | CallerTenant::ChatScratchpad => {
                "Chat and Chat Scratchpad Sessions use a different promotion lifecycle, \
                 so `save_session` refuses them — use the Chat Save flow instead"
            }
            CallerTenant::UnknownScratchpad => {
                "the Scratchpad tenant could not be verified without the app-data workspace \
                 context, so `save_session` refuses it"
            }
            CallerTenant::TaskAssistant | CallerTenant::Mail => {
                "this narrowed tenant cannot be promoted by `save_session`"
            }
            CallerTenant::Ordinary | CallerTenant::SpaceScratchpad => {
                "this Session is not a Space Scratchpad (it is already promoted or was never a \
                 Scratchpad), so there is nothing to save"
            }
        };
        return Err(HostToolError::Invalid {
            message: format!("`save_session` refuses: {reason}"),
        });
    };

    // Dispatch through the NATIVE promotion lifecycle — never a DB-only shortcut.
    let space_path = manager
        .promote_scratchpad_session(session_id)
        .await
        .map_err(|e| HostToolError::Io {
            message: format!("native Scratchpad promotion failed: {e}"),
        })?;

    // Emit `session-saved` after successful promotion.
    if let Some(sink) = facade.sink {
        sink.emit(
            "session-saved",
            serde_json::json!({
                "sessionId": session_id,
                "spacePath": space_path,
            }),
        );
    }

    Ok(ToolResult::ok_text(
        format!(
            "this Scratchpad Session is saved as a normal persistent Session for Space \
             `{space_path}`; the transcript and the live runtime are preserved"
        ),
        // No `details` payload: `sessionSaved` is not in the frozen producer
        // registry (`toolDetailsRegistry.test.ts`). The `session-saved` event
        // carries the structured data for the frontend; the text answer is
        // sufficient for the model.
        None,
    ))
}
