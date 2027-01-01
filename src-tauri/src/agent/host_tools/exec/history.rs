//! `get_session_history` — bounded single-session transcript history for the
//! calling Session's Space.
//!
//! This is the USER'S ORIGINAL single-session interface (the same shape as the
//! `load_history` Tauri command), NOT a cross-session aggregate. The subject is
//! a TARGET session id passed in `params.session_id` — the model explicitly
//! names which session's transcript it wants. The CALLER's identity (from the
//! frame) is used only to enforce the Space boundary: the target must be an
//! ordinary visible non-subagent/non-narrowed Session in the SAME canonical
//! Space as the caller.
//!
//! # Parameters
//!
//! * `session_id` (required) — the TARGET session whose transcript to load.
//! * `limit` (optional, default 50, max 100) — page size. Rejects zero and
//!   excessive values.
//! * `before_id` (optional) — cursor: return rows with `id < before_id`.
//! * `start` / `offset` (optional) — bounded start offset into the transcript.
//! * `tail` (optional) — return the last N rows (newest page).
//! * `end` / `before` (optional) — end cursor alias for `before_id`.
//!
//! # Ordering and cursors
//!
//! Rows come back in ASCENDING transcript order (by message id). `hasMore`
//! describes rows outside the returned page. For `before_id` and `tail`,
//! `nextCursor` is the FIRST returned row's id and can be passed as the next
//! `before_id`; `nextStart` is null in those modes. For `start`/`offset`,
//! `nextStart` is the forward continuation offset and `nextCursor` is null.
//! An empty page has null continuation metadata.
//!
//! `created_at` is write-time and re-stamped on upsert, so this tool does NOT
//! support arbitrary timestamp filtering. Ordering is by transcript id only.

use serde_json::Value;

use crate::agent::host_tools::HostToolContext;
use crate::agent::tools::ToolResult;
use crate::storage::HostToolError;

use super::{
    classify_caller, data_content, ordinary_identity, spawn_host_call, to_details, CallerTenant,
};

/// The default page size when `limit` is omitted.
const DEFAULT_HISTORY_LIMIT: u32 = 50;

/// The maximum page size. A larger `limit` is refused, never clamped.
const MAX_HISTORY_LIMIT: u32 = 100;

/// `get_session_history` — fetch a bounded page of ONE target session's
/// transcript, restricted to the caller's Space.
///
/// Required parameter — `session_id` (the target). Optional — `limit`,
/// `before_id`, `start`/`offset`, `tail`, `end`/`before`.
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

    // The CALLER's identity (from the frame) — used only for the Space boundary.
    let (caller_id, caller_cwd) =
        ordinary_identity(ctx, origin, is_subagent, "get_session_history").await?;

    // The TARGET session id — explicitly named by the model in `params`.
    let target_id = params
        .get("session_id")
        .and_then(Value::as_str)
        .ok_or_else(|| HostToolError::Invalid {
            message: "missing or invalid `session_id` string — `get_session_history` requires \
                      a target session id"
                .to_string(),
        })?
        .to_string();

    // Read `limit` as a u64 so a negative, float, or non-number is REFUSED.
    let raw_limit = match params.get("limit") {
        None | Some(Value::Null) => DEFAULT_HISTORY_LIMIT as u64,
        Some(v) => v.as_u64().ok_or_else(|| HostToolError::Invalid {
            message: "invalid `limit` — it must be a positive integer".to_string(),
        })?,
    };
    if raw_limit == 0 || raw_limit > MAX_HISTORY_LIMIT as u64 {
        return Err(HostToolError::Invalid {
            message: format!(
                "`limit` must be between 1 and {MAX_HISTORY_LIMIT}; got {raw_limit} — an \
                 unbounded or excessive page is refused"
            ),
        });
    }
    let limit = raw_limit as u32;

    // Null means absent. A second non-null spelling of the SAME cursor is not an
    // alias to silently shadow: reject it so the model cannot accidentally choose
    // a different cursor by adding a conflicting field.
    let mut before_id = None;
    for key in ["before_id", "end", "before"] {
        let Some(value) = params.get(key).filter(|value| !value.is_null()) else {
            continue;
        };
        let id = value.as_i64().ok_or_else(|| HostToolError::Invalid {
            message: format!("invalid `{key}` cursor — it must be a transcript id integer"),
        })?;
        if before_id.replace(id).is_some() {
            return Err(HostToolError::Invalid {
                message: "`before_id`, `end`, and `before` cannot be combined — choose one cursor"
                    .to_string(),
            });
        }
    }
    if before_id.is_some_and(|id| id <= 0) {
        return Err(HostToolError::Invalid {
            message: "before cursor must be a positive transcript id".to_string(),
        });
    }

    let mut start_offset = None;
    for key in ["start", "offset"] {
        let Some(value) = params.get(key).filter(|value| !value.is_null()) else {
            continue;
        };
        let offset = value.as_u64().ok_or_else(|| HostToolError::Invalid {
            message: format!("invalid `{key}` — it must be a non-negative integer"),
        })?;
        let offset = u32::try_from(offset).map_err(|_| HostToolError::Invalid {
            message: format!("invalid `{key}` — it is too large"),
        })?;
        if start_offset.replace(offset).is_some() {
            return Err(HostToolError::Invalid {
                message: "`start` and `offset` cannot be combined — choose one offset".to_string(),
            });
        }
    }

    let tail: Option<u32> = match params.get("tail") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| HostToolError::Invalid {
                message: "invalid `tail` — it must be a positive integer".to_string(),
            })?;
            if n == 0 || n > MAX_HISTORY_LIMIT as u64 {
                return Err(HostToolError::Invalid {
                    message: format!("`tail` must be between 1 and {MAX_HISTORY_LIMIT}; got {n}"),
                });
            }
            Some(n as u32)
        }
    };

    // Validate the TARGET session: it must exist, be an ordinary visible
    // non-subagent/non-narrowed Session in the SAME canonical Space as the caller.
    let db = ctx.db.clone();
    let target_for_check = target_id.clone();
    let caller_cwd_for_check = caller_cwd.clone();
    let app_data_dir = ctx
        .session
        .as_ref()
        .and_then(|facade| facade.app_data_dir.clone());
    let mail_workspace_cwd_keys = ctx
        .session
        .as_ref()
        .and_then(|facade| facade.mail_workspace_cwd_keys.clone());
    let target_row = spawn_host_call::<_, HostToolError, _>("get_session_history", move || {
        let row = db.session(&target_for_check)?;
        let Some(row) = row else {
            return Ok(None);
        };
        if row.is_subagent {
            return Ok(Some((row, "subagent")));
        }
        let tenant = classify_caller(
            &db,
            &target_for_check,
            std::path::Path::new(&row.cwd),
            app_data_dir.as_deref(),
            mail_workspace_cwd_keys,
        )
        .map_err(HostToolError::from)?;
        if !matches!(tenant, CallerTenant::Ordinary) {
            return Ok(Some((row, "narrowed")));
        }
        // Refuse archived/hidden targets (list_sessions(false) excludes them).
        if row.archived {
            return Ok(Some((row, "archived")));
        }
        // Same canonical Space check.
        let target_canon = std::fs::canonicalize(&row.cwd)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| row.cwd.clone());
        let caller_canon = std::fs::canonicalize(&caller_cwd_for_check)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| caller_cwd_for_check.to_string_lossy().to_string());
        if target_canon != caller_canon {
            return Ok(Some((row, "different-space")));
        }
        Ok(Some((row, "ok")))
    })
    .await?;

    let Some((_row, status)) = target_row else {
        return Err(HostToolError::NotFound {
            message: format!("no Session row for target `{target_id}` — nothing was listed"),
        });
    };
    match status {
        "subagent" => {
            return Err(HostToolError::Invalid {
                message: format!(
                    "target `{target_id}` is a Subagent session — `get_session_history` cannot \
                     load a Subagent's transcript"
                ),
            });
        }
        "narrowed" => {
            return Err(HostToolError::Invalid {
                message: format!(
                    "target `{target_id}` is a narrowed tenant Session (Chat, Scratchpad, or \
                     Task Assistant) — `get_session_history` cannot load its transcript"
                ),
            });
        }
        "archived" => {
            return Err(HostToolError::Invalid {
                message: format!(
                    "target `{target_id}` is archived/hidden — `get_session_history` cannot \
                     load a hidden Session's transcript"
                ),
            });
        }
        "different-space" => {
            return Err(HostToolError::Invalid {
                message: format!(
                    "target `{target_id}` is in a different Space from the caller `{caller_id}` \
                     — `get_session_history` cannot cross Spaces"
                ),
            });
        }
        _ => {}
    }

    // Fetch the page. The modes are deliberately not mixed: `tail` is the newest
    // page, `before_id` pages older rows, and `start`/`offset` is a forward
    // window. Supplying conflicting modes is refused instead of silently
    // choosing one and losing the caller's intent.
    if tail.is_some() && (before_id.is_some() || start_offset.is_some()) {
        return Err(HostToolError::Invalid {
            message: "`tail` cannot be combined with `before_id`, `start`, or `offset` — \
                      choose one history mode"
                .to_string(),
        });
    }
    if start_offset.is_some() && before_id.is_some() {
        return Err(HostToolError::Invalid {
            message: "`start`/`offset` cannot be combined with `before_id` — choose one \
                      history mode"
                .to_string(),
        });
    }
    let db = ctx.db.clone();
    let target_for_page = target_id.clone();
    let page = spawn_host_call::<_, HostToolError, _>("get_session_history", move || {
        if let Some(n) = tail {
            let (messages, has_more) = db.messages_page(&target_for_page, None, Some(n))?;
            let next_cursor = has_more.then(|| messages.first().map(|m| m.id)).flatten();
            return Ok((messages, has_more, next_cursor, None));
        }
        if let Some(off) = start_offset {
            let (messages, has_more) =
                db.messages_window(&target_for_page, Some(off), None, Some(limit))?;
            let next_start = has_more.then_some(off + messages.len() as u32);
            return Ok((messages, has_more, None, next_start));
        }
        let (messages, has_more) = db.messages_page(&target_for_page, before_id, Some(limit))?;
        let next_cursor = has_more.then(|| messages.first().map(|m| m.id)).flatten();
        Ok((messages, has_more, next_cursor, None))
    })
    .await?;

    let (messages, has_more, next_cursor, next_start) = page;
    let rows: Vec<serde_json::Value> = messages
        .iter()
        .map(|message| {
            serde_json::json!({
                "id": message.id,
                "sessionId": message.session_id,
                "kind": message.kind,
                "messageKey": message.message_key,
                "payload": message.payload_json,
                "createdAt": message.created_at,
            })
        })
        .collect();
    let history = serde_json::json!({
        "sessionId": target_id,
        "rows": rows,
        "hasMore": has_more,
        "nextCursor": next_cursor,
        "nextStart": next_start,
    });
    let content = data_content(
        format!(
            "{} message(s) from session `{target_id}` in ascending transcript order{}",
            messages.len(),
            if has_more {
                " — more rows exist outside this page; pass `nextCursor` as `before_id`, or `nextStart` as `start`, for the next page"
            } else {
                ""
            }
        ),
        "sessionHistory",
        &history,
    )?;
    Ok(ToolResult::ok_text(
        content,
        Some(to_details("sessionHistory", &history)?),
    ))
}
