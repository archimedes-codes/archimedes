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

use super::{opt_str, spawn_host_call, to_details};

/// Resolve the caller's ordinary visible Session identity cwd, or refuse.
///
/// Refuses subagent frames, frames with no origin id, unknown sessions, and
/// narrowed tenants (Chat / Scratchpad / Task Assistant markers). The identity
/// cwd is `sessions.cwd` — the context directory is metadata only and never
/// changes it.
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
                 Session's own context, and a child's context is not the parent's fact. \
                 Use the Session that launched the work."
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
                 calling Session's own context."
            ),
        });
    }
    // Narrowed tenants (Chat / Scratchpad / Task Assistant) keep their identity
    // execution directory; the context directory is an ordinary-Session surface.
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
    let _ = facade; // the facade gates the verb; the write itself is Db-only
    let (session_id, _identity) = ordinary_identity(ctx, origin, is_subagent, "change_session_directory").await?;
    let cwd: String = opt_str(params, "cwd")?
        .ok_or_else(|| HostToolError::Invalid {
            message: "missing or invalid `cwd` string".to_string(),
        })?
        .to_string();

    let db = ctx.db.clone();
    let id = session_id.clone();
    let cwd_for_write = cwd.clone();
    let written = spawn_host_call::<_, HostToolError, _>("change_session_directory", move || {
        Ok(db.set_session_context_dir(&id, &cwd_for_write)?)
    })
    .await?;
    if !written {
        return Err(HostToolError::NotFound {
            message: format!("no Session row for `{session_id}` — nothing was written"),
        });
    }

    // Emit the distinct `session-context-directory` event through the facade's sink.
    if let Some(sink) = facade.sink {
        let canonical = crate::storage::Db::session_context_dir(&ctx.db, &session_id)
            .ok()
            .flatten();
        if let Some(cwd) = canonical {
            sink.emit(
                "session-context-directory",
                serde_json::json!({
                    "sessionId": session_id,
                    "cwd": cwd,
                }),
            );
        }
    }

    Ok(ToolResult::ok_text(
        format!(
            "context directory for this Session is now `{session_id}`'s stored context at \
             `{cwd}`; the shell execution directory is unchanged — sessions.cwd, the \
             execution directory, the ACP process cwd, and the shell cwd all keep their \
             current values"
        ),
        Some(to_details(
            "sessionContextDirectory",
            &serde_json::json!({ "sessionId": session_id, "cwd": cwd }),
        )?),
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
    let manager = facade.manager.clone().ok_or_else(|| HostToolError::Invalid {
        message: "`save_session` needs the live SessionManager to run the native promotion \
                  lifecycle, and this context carried none — nothing was promoted"
            .to_string(),
    })?;

    // The caller must be a Space Scratchpad — check the marker BEFORE promoting.
    let db = ctx.db.clone();
    let id = session_id.to_string();
    let space = spawn_host_call::<_, HostToolError, _>("save_session", move || {
        Ok(db.scratchpad_session_space(&id)?)
    })
    .await?;
    let Some(_space_path) = space else {
        // Not a Scratchpad marker: either a normal session (already promoted or
        // never a Scratchpad) or a Chat Scratchpad. Both are refused — the Chat
        // Scratchpad promotion uses a different chat-marker lifecycle.
        let db = ctx.db.clone();
        let id = session_id.to_string();
        let is_chat = spawn_host_call::<_, HostToolError, _>("save_session", move || {
            Ok(db.chat_session_ids()?.contains(&id))
        })
        .await?;
        let reason = if is_chat {
            "a Chat Scratchpad uses a different promotion lifecycle (the chat-marker flow), \
             so `save_session` refuses it — use the Chat Save flow instead"
        } else {
            "this Session is not a Space Scratchpad (it is already promoted or was never a \
             Scratchpad), so there is nothing to save"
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
        Some(to_details(
            "sessionSaved",
            &serde_json::json!({ "sessionId": session_id, "spacePath": space_path }),
        )?),
    ))
}
