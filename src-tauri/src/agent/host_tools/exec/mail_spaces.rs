//! Tier-2 Space context & Space-link host-tool executors (`list_spaces_context`,
//! `link_mail_to_space`).
//!
//! Both verbs return `ToolResult::ok_text(..., None)` so the frozen frontend
//! `details` key contract remains untouched.

use std::fmt::Write as _;

use serde_json::Value;

use super::mail::{req_non_empty_str, require_mail};
use super::{opt_str, with_board_deadline};
use crate::agent::host_tools::HostToolContext;
use crate::agent::tools::ToolResult;
use crate::mail::space_index::{SpaceContextEntry, SpaceIndex};
use crate::storage::HostToolError;

pub(super) async fn list_spaces_context(
    ctx: &HostToolContext,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let space_path = opt_str(params, "space_path")?
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let db = ctx.db.clone();
    let mail = ctx.mail.clone();

    with_board_deadline("list_spaces_context", async move {
        let wanted = space_path.clone();
        let entries = tokio::task::spawn_blocking(
            move || -> Result<Vec<SpaceContextEntry>, HostToolError> {
                if let Some(svc) = mail.as_ref() {
                    if svc.space_index().is_some() {
                        return Ok(svc.list_spaces_context(space_path.as_deref())?);
                    }
                }
                let index = SpaceIndex::new(db);
                Ok(index.snapshot_filtered(space_path.as_deref(), true)?)
            },
        )
        .await
        .map_err(|e| HostToolError::Io {
            message: format!("Supervisor `list_spaces_context` host call failed: {e}"),
        })??;

        if let Some(path) = wanted {
            if entries.is_empty() {
                return Err(HostToolError::NotFound {
                    message: format!("space `{path}` not found"),
                });
            }
        }
        if entries.is_empty() {
            return Ok(ToolResult::ok_text(
                "No coding Spaces registered.".to_string(),
                None,
            ));
        }

        let formatted = format_space_entries(&entries);
        Ok::<ToolResult, HostToolError>(ToolResult::ok_text(formatted, None))
    })
    .await
}

pub(super) async fn link_mail_to_space(
    ctx: &HostToolContext,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let mail = require_mail(ctx)?;
    let account_id = req_non_empty_str(params, "account_id")?;
    let conversation_id = req_non_empty_str(params, "conversation_id")?;
    let space_path = req_non_empty_str(params, "space_path")?;
    let reason = req_non_empty_str(params, "reason")?;
    let task_id = opt_str(params, "task_id")?
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    with_board_deadline("link_mail_to_space", async move {
        let (link, changed) = tokio::task::spawn_blocking(move || -> Result<_, HostToolError> {
            Ok(mail.link_mail_to_space(
                &account_id,
                &conversation_id,
                &space_path,
                task_id.as_deref(),
                &reason,
            )?)
        })
        .await
        .map_err(|e| HostToolError::Io {
            message: format!("Supervisor `link_mail_to_space` host call failed: {e}"),
        })??;

        let text = if changed {
            match &link.task_id {
                Some(tid) => format!(
                    "Proposed suggested link (id: {}, source: agent) between conversation `{}` and space `{}` (task `{}`). Reason: {}",
                    link.id, link.thread_id, link.space_path, tid, link.reason
                ),
                None => format!(
                    "Proposed suggested link (id: {}, source: agent) between conversation `{}` and space `{}`. Reason: {}",
                    link.id, link.thread_id, link.space_path, link.reason
                ),
            }
        } else {
            format!(
                "Existing confirmed or dismissed link between conversation `{}` and space `{}` was preserved unchanged.",
                link.thread_id, link.space_path
            )
        };
        Ok::<ToolResult, HostToolError>(ToolResult::ok_text(text, None))
    })
    .await
}

fn format_space_entries(entries: &[SpaceContextEntry]) -> String {
    let mut out = String::new();
    for (idx, entry) in entries.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let _ = writeln!(out, "Space: {} ({})", entry.name, entry.space_path);
        if entry.git_remotes.is_empty() {
            out.push_str("  Git remotes: (none)\n");
        } else {
            let remotes = entry
                .git_remotes
                .iter()
                .map(|r| format!("{}/{}/{}", r.host, r.org, r.repo))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(out, "  Git remotes: {remotes}");
        }
        if entry.active_tasks.is_empty() {
            out.push_str("  Active tasks: (none)\n");
        } else {
            out.push_str("  Active tasks:\n");
            for task in &entry.active_tasks {
                let _ = writeln!(
                    out,
                    "    - #{} [{}] {} (id: {})",
                    task.number, task.stage_slug, task.title, task.id
                );
            }
        }
        if !entry.recent_sessions.is_empty() {
            out.push_str("  Recent sessions:\n");
            for title in &entry.recent_sessions {
                let _ = writeln!(out, "    - {title}");
            }
        }
        if let Some(overview) = &entry.overview_excerpt {
            out.push_str("  Project overview:\n");
            for line in overview.lines() {
                let _ = writeln!(out, "    {line}");
            }
        }
    }
    out.trim_end().to_string()
}
