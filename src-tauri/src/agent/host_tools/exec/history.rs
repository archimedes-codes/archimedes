//! `get_session_history` — bounded same-Space visible session history for the
//! calling Session.
//!
//! The subject is the CALLING Session (from the frame, never `params`). The target
//! sessions are restricted to non-subagent, non-narrowed sessions with the SAME
//! canonical identity cwd as the caller. The page is bounded by `limit` (required,
//! 1..=100) and optional `before_id` (a transcript id cursor). Rows come back in
//! ascending transcript order with `has_more` and a next cursor — ordered by
//! transcript id, never `created_at`.

use serde_json::Value;

use crate::agent::host_tools::HostToolContext;
use crate::agent::tools::ToolResult;
use crate::storage::HostToolError;

use super::{spawn_host_call, to_details};

/// The maximum page size. A larger `limit` is refused, never clamped — an
/// unbounded history pull is exactly what this verb exists to prevent.
const MAX_HISTORY_LIMIT: u32 = 100;

/// `get_session_history` — fetch a bounded page of same-Space visible session
/// rows for the calling Session.
///
/// ONE required parameter — `limit` (1..=100) — and optional `before_id` (a
/// transcript id cursor). The caller's identity cwd comes from its Session row;
/// targets must be non-subagent, non-narrowed, and in the same canonical identity
/// cwd.
pub(super) async fn get_session_history(
    ctx: &HostToolContext,
    origin: Option<&str>,
    is_subagent: bool,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let _facade = ctx.session.clone().ok_or_else(|| HostToolError::Invalid {
        message: "`get_session_history` needs the Supervisor's live Session context, and \
                  this call carried none — nothing was listed"
            .to_string(),
    })?;
    if is_subagent {
        return Err(HostToolError::Invalid {
            message: "`get_session_history` is not available to a Subagent: its subject is \
                      the calling Session's own Space history. Use the Session that launched \
                      the work."
                .to_string(),
        });
    }
    let Some(session_id) = origin else {
        return Err(HostToolError::Invalid {
            message: "`get_session_history` needs the calling Session's id from the frame, \
                      and this frame carried none — a delivery id is not a substitute"
                .to_string(),
        });
    };

    // Read `limit` as a u64 so a negative, float, or non-number is REFUSED naming
    // the key — never clamped into a valid page.
    let raw_limit = params.get("limit").and_then(Value::as_u64).ok_or_else(|| {
        HostToolError::Invalid {
            message: "missing or invalid `limit` integer — `get_session_history` requires a \
                      bounded page (1 to 100); an unbounded pull is refused"
                .to_string(),
        }
    })?;
    if raw_limit == 0 || raw_limit > MAX_HISTORY_LIMIT as u64 {
        return Err(HostToolError::Invalid {
            message: format!(
                "`limit` must be between 1 and {MAX_HISTORY_LIMIT}; got {raw_limit} — an \
                 unbounded or excessive page is refused"
            ),
        });
    }
    let limit = raw_limit as u32;
    let before_id: Option<i64> = match params.get("before_id") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_i64().ok_or_else(|| HostToolError::Invalid {
            message: "invalid `before_id` — it must be a transcript id integer".to_string(),
        })?),
    };

    // The caller's identity cwd.
    let db = ctx.db.clone();
    let id = session_id.to_string();
    let caller_row = spawn_host_call::<_, HostToolError, _>("get_session_history", move || {
        Ok(db.session(&id)?)
    })
    .await?;
    let Some(caller_row) = caller_row else {
        return Err(HostToolError::NotFound {
            message: format!("no Session row for `{session_id}` — nothing was listed"),
        });
    };
    if caller_row.is_subagent {
        return Err(HostToolError::Invalid {
            message: "`get_session_history` is not available to a Subagent session"
                .to_string(),
        });
    }
    let caller_cwd = std::fs::canonicalize(&caller_row.cwd)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| caller_row.cwd.clone());

    // The narrowed-tenant id set (Chat / Scratchpad / Task Assistant markers).
    let db = ctx.db.clone();
    let narrowed_ids = spawn_host_call::<_, HostToolError, _>("get_session_history", move || {
        let mut ids = db.chat_session_ids()?;
        ids.extend(db.scratchpad_session_ids()?);
        ids.extend(db.task_assistant_session_ids()?);
        Ok(ids)
    })
    .await?;

    // List visible sessions (non-archived, non-subagent) and filter to the same
    // canonical identity cwd, excluding narrowed tenants.
    let db = ctx.db.clone();
    let rows = spawn_host_call::<_, HostToolError, _>("get_session_history", move || {
        let sessions = db.list_sessions(false)?;
        let mut out: Vec<crate::storage::SessionRow> = Vec::new();
        for row in sessions {
            if narrowed_ids.contains(&row.id) {
                continue;
            }
            let row_cwd = std::fs::canonicalize(&row.cwd)
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| row.cwd.clone());
            if row_cwd == caller_cwd {
                out.push(row);
            }
        }
        Ok(out)
    })
    .await?;

    // For each target session, take one bounded page of its transcript, newest
    // page first by id, returned in ascending transcript order. The overall page
    // is bounded by `limit` rows across the targets, newest first.
    let db = ctx.db.clone();
    let before = before_id;
    let page = spawn_host_call::<_, HostToolError, _>("get_session_history", move || {
        let mut collected: Vec<crate::storage::MessageRow> = Vec::new();
        for row in &rows {
            if collected.len() >= limit as usize {
                break;
            }
            let (messages, _has_more) =
                db.messages_page(&row.id, before, Some((limit - collected.len() as u32).max(1)))?;
            for m in messages {
                if collected.len() >= limit as usize {
                    break;
                }
                collected.push(m);
            }
        }
        // Ascending transcript order by id.
        collected.sort_by_key(|m| m.id);
        let has_more = collected.len() >= limit as usize;
        let next_cursor = collected.last().map(|m| m.id);
        Ok((collected, has_more, next_cursor))
    })
    .await?;

    let (messages, has_more, next_cursor) = page;
    let rows_json: Vec<serde_json::Value> = messages
        .iter()
        .map(|m| {
            serde_json::json!({
                "id": m.id,
                "sessionId": m.session_id,
                "kind": m.kind,
                "messageKey": m.message_key,
                "payload": m.payload_json,
                "createdAt": m.created_at,
            })
        })
        .collect();
    Ok(ToolResult::ok_text(
        format!(
            "{} session message(s) in ascending transcript order{}",
            rows_json.len(),
            if has_more {
                " — more rows exist before this page"
            } else {
                ""
            }
        ),
        Some(to_details(
            "sessionHistory",
            &serde_json::json!({
                "sessions": rows_json,
                "hasMore": has_more,
                "nextCursor": next_cursor,
            }),
        )?),
    ))
}
