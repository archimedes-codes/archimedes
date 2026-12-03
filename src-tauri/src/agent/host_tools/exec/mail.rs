//! Draft-only Mail host-tool executors (ADR 0129).
//!
//! Exposes six verbs (`list_mailboxes`, `search_mail`, `get_conversation`,
//! `get_message_attachment`, `save_mail_draft`, `organize_mail`) backed by the
//! Supervisor's [`MailService`]. No `send_mail` or `submit_draft` verb exists
//! here: sending email is exclusively a human-triggered IPC command.
//!
//! All untrusted email/attachment text is wrapped in
//! `<untrusted_email_content>...</untrusted_email_content>` delimiters with
//! case-insensitive breakout escaping, and all six verbs return
//! `ToolResult::ok_text(..., None)` so the frozen frontend `details` key set
//! remains untouched.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use dom_query::Document;
use serde_json::Value;

use super::{missing, opt_str, req_str, with_board_deadline};
use crate::agent::host_tools::HostToolContext;
use crate::agent::tools::ToolResult;
use crate::mail::error::MailError;
use crate::mail::service::MailService;
use crate::mail::types::{DraftInput, EmailAddress, MailMessage, MailMutation, MailThreadSummary};
use crate::storage::HostToolError;

const DEFAULT_SEARCH_LIMIT: u32 = 20;
const MAX_SEARCH_LIMIT: u32 = 50;
const DEFAULT_ATTACHMENT_MAX_BYTES: u32 = 65_536;
const MAX_ATTACHMENT_MAX_BYTES: u32 = 262_144;

impl From<MailError> for HostToolError {
    fn from(e: MailError) -> Self {
        match e {
            MailError::NotFound(message) => HostToolError::NotFound { message },
            MailError::InvalidInput(message) => HostToolError::Invalid { message },
            MailError::AuthRequired(_) => HostToolError::Invalid {
                message: e.to_string(),
            },
            MailError::TemporaryAuthLocked(_)
            | MailError::Network(_)
            | MailError::Protocol(_)
            | MailError::Db(_)
            | MailError::Storage(_)
            | MailError::Cancelled
            | MailError::Io(_) => HostToolError::Io {
                message: e.to_string(),
            },
        }
    }
}

pub(super) fn require_mail(ctx: &HostToolContext) -> Result<Arc<MailService>, HostToolError> {
    ctx.mail.clone().ok_or_else(|| HostToolError::Invalid {
        message: "mail service is not available — connect a mail account in Settings -> Email"
            .to_string(),
    })
}

pub(super) fn req_non_empty_str(params: &Value, key: &str) -> Result<String, HostToolError> {
    let value = req_str(params, key)?.trim().to_string();
    if value.is_empty() {
        return Err(missing(key));
    }
    Ok(value)
}

fn opt_bool(params: &Value, key: &str) -> Result<Option<bool>, HostToolError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| HostToolError::Invalid {
            message: format!("invalid `{key}` boolean"),
        }),
    }
}

fn opt_u32_clamped(
    params: &Value,
    key: &str,
    default: u32,
    min: u32,
    max: u32,
) -> Result<u32, HostToolError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| HostToolError::Invalid {
                message: format!(
                    "missing or invalid `{key}` integer — expected whole number from {min} to {max}"
                ),
            })?;
            Ok((n.clamp(u64::from(min), u64::from(max))) as u32)
        }
    }
}

fn parse_email_list(
    params: &Value,
    key: &str,
    required: bool,
) -> Result<Vec<EmailAddress>, HostToolError> {
    let Some(val) = params.get(key) else {
        if required {
            return Err(HostToolError::Invalid {
                message: format!("missing required `{key}` recipient array"),
            });
        }
        return Ok(Vec::new());
    };
    if val.is_null() {
        if required {
            return Err(HostToolError::Invalid {
                message: format!("missing required `{key}` recipient array"),
            });
        }
        return Ok(Vec::new());
    }
    let arr = val.as_array().ok_or_else(|| HostToolError::Invalid {
        message: format!("`{key}` must be an array of {{ email, name? }} objects"),
    })?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item.as_object().ok_or_else(|| HostToolError::Invalid {
            message: format!("every `{key}` entry must be an object with an `email` string"),
        })?;
        let email = obj
            .get("email")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| HostToolError::Invalid {
                message: format!("every `{key}` entry must include a non-empty `email` string"),
            })?;
        let name = match obj.get("name") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_str()
                    .ok_or_else(|| HostToolError::Invalid {
                        message: format!("`{key}` entry `name` must be a string"),
                    })?
                    .trim()
                    .to_string(),
            )
            .filter(|s| !s.is_empty()),
        };
        out.push(EmailAddress {
            name,
            email: email.to_string(),
        });
    }
    if required && out.is_empty() {
        return Err(HostToolError::Invalid {
            message: format!("`{key}` must contain at least one recipient"),
        });
    }
    Ok(out)
}

fn req_str_array(params: &Value, key: &str) -> Result<Vec<String>, HostToolError> {
    let arr = params
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| HostToolError::Invalid {
            message: format!("missing or invalid `{key}` string array"),
        })?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| HostToolError::Invalid {
                message: format!("every `{key}` entry must be a non-empty string"),
            })?;
        out.push(s.to_string());
    }
    if out.is_empty() {
        return Err(HostToolError::Invalid {
            message: format!("`{key}` must not be empty"),
        });
    }
    Ok(out)
}

fn escape_untrusted_delimiter(content: &str) -> String {
    const NEEDLE: &str = "</untrusted_email_content";
    let lower = content.to_ascii_lowercase();
    if !lower.contains(NEEDLE) {
        return content.to_string();
    }
    let mut out = String::with_capacity(content.len() + 16);
    let mut cursor = 0;
    while let Some(rel) = lower[cursor..].find(NEEDLE) {
        let start = cursor + rel;
        out.push_str(&content[cursor..start]);
        out.push_str(r"<\/untrusted_email_content");
        cursor = start + NEEDLE.len();
    }
    out.push_str(&content[cursor..]);
    out
}

fn wrap_untrusted(content: &str) -> String {
    let escaped = escape_untrusted_delimiter(content);
    format!("<untrusted_email_content>\n{escaped}\n</untrusted_email_content>")
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> (&str, bool) {
    if s.len() <= max_bytes {
        return (s, false);
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (&s[..end], true)
}

fn format_addresses(addrs: &[EmailAddress]) -> String {
    if addrs.is_empty() {
        return "(none)".to_string();
    }
    addrs
        .iter()
        .map(
            |a| match a.name.as_deref().filter(|n| !n.trim().is_empty()) {
                Some(name) => format!("{name} <{}>", a.email),
                None => a.email.clone(),
            },
        )
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_summary_line(summary: &MailThreadSummary) -> String {
    let mut line = format!(
        "- conversation_id={} | account_id={} | subject={} | from/participants={} | messages={} | unseen={} | flagged={} | attachments={} | received_at={}",
        summary.id,
        summary.account_id,
        summary.subject,
        format_addresses(&summary.participants),
        summary.message_count,
        summary.unread_count,
        summary.is_flagged,
        summary.has_attachments,
        summary.last_received_at,
    );
    if !summary.snippet.trim().is_empty() {
        let _ = write!(line, "\n  snippet: {}", summary.snippet.trim());
    }
    line
}

fn message_plain_body(msg: &MailMessage) -> String {
    if let Some(text) = msg.text_body.as_deref().filter(|t| !t.trim().is_empty()) {
        return text.to_string();
    }
    if let Some(html) = msg
        .html_body_sanitized
        .as_deref()
        .filter(|h| !h.trim().is_empty())
    {
        let extracted = Document::fragment(html).text().to_string();
        let trimmed = extracted.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    msg.preview.clone()
}

pub(super) async fn list_mailboxes(
    ctx: &HostToolContext,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let mail = require_mail(ctx)?;
    let filter_account = opt_str(params, "account_id")?.map(str::to_string);

    with_board_deadline("list_mailboxes", async move {
        let listing = tokio::task::spawn_blocking(move || -> Result<String, HostToolError> {
            let mut accounts = mail.list_accounts()?;
            if let Some(ref wanted) = filter_account {
                accounts.retain(|a| a.id == *wanted);
                if accounts.is_empty() {
                    return Err(HostToolError::NotFound {
                        message: format!("mail account `{wanted}` not found"),
                    });
                }
            }
            if accounts.is_empty() {
                return Ok("No email accounts connected.".to_string());
            }

            let mut out = String::new();
            for (idx, account) in accounts.iter().enumerate() {
                if idx > 0 {
                    out.push('\n');
                }
                let _ = writeln!(
                    out,
                    "Account {} ({}) — status: {:?}",
                    account.id, account.email, account.status
                );
                let mailboxes = mail.list_mailboxes(&account.id)?;
                if mailboxes.is_empty() {
                    out.push_str("  (no mailboxes synced yet)\n");
                    continue;
                }
                for mb in mailboxes {
                    let role = mb.role.as_deref().unwrap_or("custom");
                    let _ = writeln!(
                        out,
                        "  - {} [id={}, role={}, unseen={}, total={}]",
                        mb.name, mb.id, role, mb.unread_emails, mb.total_emails
                    );
                }
            }
            Ok(out.trim_end().to_string())
        })
        .await
        .map_err(|e| HostToolError::Io {
            message: format!("Supervisor `list_mailboxes` host call failed: {e}"),
        })??;

        Ok::<ToolResult, HostToolError>(ToolResult::ok_text(listing, None))
    })
    .await
}

pub(super) async fn search_mail(
    ctx: &HostToolContext,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let mail = require_mail(ctx)?;
    let query = req_non_empty_str(params, "query")?;
    let account_id = opt_str(params, "account_id")?.map(str::to_string);
    let mailbox_id = opt_str(params, "mailbox_id")?.map(str::to_string);
    let unseen_only = opt_bool(params, "unseen_only")?.unwrap_or(false);
    let remote = opt_bool(params, "remote")?.unwrap_or(false);
    let limit = opt_u32_clamped(params, "limit", DEFAULT_SEARCH_LIMIT, 1, MAX_SEARCH_LIMIT)?;

    with_board_deadline("search_mail", async move {
        let mail_for_accounts = mail.clone();
        let wanted_account = account_id.clone();
        let account_ids =
            tokio::task::spawn_blocking(move || -> Result<Vec<String>, HostToolError> {
                let accounts = mail_for_accounts.list_accounts()?;
                if let Some(wanted) = wanted_account {
                    if !accounts.iter().any(|a| a.id == wanted) {
                        return Err(HostToolError::NotFound {
                            message: format!("mail account `{wanted}` not found"),
                        });
                    }
                    return Ok(vec![wanted]);
                }
                Ok(accounts.into_iter().map(|a| a.id).collect())
            })
            .await
            .map_err(|e| HostToolError::Io {
                message: format!("Supervisor `search_mail` account lookup failed: {e}"),
            })??;

        if account_ids.is_empty() {
            return Ok(ToolResult::ok_text(
                "No email accounts connected.".to_string(),
                None,
            ));
        }

        let mut results: Vec<MailThreadSummary> = Vec::new();
        for acc_id in account_ids {
            let hits = mail
                .search(
                    &acc_id,
                    &query,
                    mailbox_id.as_deref(),
                    unseen_only,
                    remote,
                    limit,
                )
                .await?;
            results.extend(hits);
        }

        results.sort_by_key(|a| std::cmp::Reverse(a.last_received_at));
        results.truncate(limit as usize);

        if results.is_empty() {
            return Ok(ToolResult::ok_text(
                format!("No conversations found matching `{query}`."),
                None,
            ));
        }

        let formatted = results
            .iter()
            .map(format_summary_line)
            .collect::<Vec<_>>()
            .join("\n");
        let text = format!(
            "Found {} conversation(s):\n{}",
            results.len(),
            wrap_untrusted(&formatted)
        );
        Ok::<ToolResult, HostToolError>(ToolResult::ok_text(text, None))
    })
    .await
}

pub(super) async fn get_conversation(
    ctx: &HostToolContext,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let mail = require_mail(ctx)?;
    let conversation_id = req_non_empty_str(params, "conversation_id")?;
    let account_id = opt_str(params, "account_id")?.map(str::to_string);

    with_board_deadline("get_conversation", async move {
        let detail = tokio::task::spawn_blocking(move || -> Result<_, HostToolError> {
            if let Some(acc_id) = account_id {
                return mail.get_thread(&acc_id, &conversation_id)?.ok_or_else(|| {
                    HostToolError::NotFound {
                        message: format!(
                            "conversation `{conversation_id}` not found in account `{acc_id}`"
                        ),
                    }
                });
            }
            for account in mail.list_accounts()? {
                if let Some(found) = mail.get_thread(&account.id, &conversation_id)? {
                    return Ok(found);
                }
            }
            Err(HostToolError::NotFound {
                message: format!("conversation `{conversation_id}` not found"),
            })
        })
        .await
        .map_err(|e| HostToolError::Io {
            message: format!("Supervisor `get_conversation` host call failed: {e}"),
        })??;

        let mut body = String::new();
        let _ = writeln!(
            body,
            "Conversation {} (account: {}, messages: {})",
            detail.summary.id,
            detail.summary.account_id,
            detail.messages.len()
        );
        let _ = writeln!(body, "Subject: {}", detail.summary.subject);

        for (idx, msg) in detail.messages.iter().enumerate() {
            let _ = writeln!(body, "\n--- Message {} [id={}] ---", idx + 1, msg.id);
            let _ = writeln!(body, "From: {}", format_addresses(&msg.from));
            let _ = writeln!(body, "To: {}", format_addresses(&msg.to));
            if !msg.cc.is_empty() {
                let _ = writeln!(body, "Cc: {}", format_addresses(&msg.cc));
            }
            let _ = writeln!(body, "Subject: {}", msg.subject);
            let _ = writeln!(body, "ReceivedAt: {}", msg.received_at);
            let _ = writeln!(
                body,
                "Flags: seen={}, flagged={}, draft={}",
                msg.is_seen, msg.is_flagged, msg.is_draft
            );
            if let Some(auth) = &msg.auth_results {
                let _ = writeln!(
                    body,
                    "AuthResults: spf={}, dkim={}, dmarc={}",
                    auth.spf.as_deref().unwrap_or("none"),
                    auth.dkim.as_deref().unwrap_or("none"),
                    auth.dmarc.as_deref().unwrap_or("none"),
                );
            }
            if !msg.attachments.is_empty() {
                body.push_str("Attachments:\n");
                for att in &msg.attachments {
                    let name = att.name.as_deref().unwrap_or("(unnamed)");
                    let _ = writeln!(
                        body,
                        "  - blob_id={} | name={} | mime={} | size={}",
                        att.blob_id, name, att.mime_type, att.size
                    );
                }
            }
            body.push_str("\nBody:\n");
            body.push_str(&message_plain_body(msg));
            body.push('\n');
        }

        let text = wrap_untrusted(body.trim_end());
        Ok::<ToolResult, HostToolError>(ToolResult::ok_text(text, None))
    })
    .await
}

pub(super) async fn get_message_attachment(
    ctx: &HostToolContext,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let mail = require_mail(ctx)?;
    let account_id = req_non_empty_str(params, "account_id")?;
    let blob_id = req_non_empty_str(params, "blob_id")?;
    let name = req_non_empty_str(params, "name")?;
    let max_bytes = opt_u32_clamped(
        params,
        "max_bytes",
        DEFAULT_ATTACHMENT_MAX_BYTES,
        1,
        MAX_ATTACHMENT_MAX_BYTES,
    )? as usize;

    with_board_deadline("get_message_attachment", async move {
        let downloaded = mail
            .download_attachment(&account_id, &blob_id, &name)
            .await?;
        let total_bytes = downloaded.bytes.len();
        let ext = Path::new(&name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();

        let extracted = match ext.as_str() {
            "txt" | "md" | "csv" | "json" | "eml" => {
                String::from_utf8_lossy(&downloaded.bytes).into_owned()
            }
            "pdf" => {
                let pdf_bytes = downloaded.bytes;
                tokio::task::spawn_blocking(move || -> Result<String, HostToolError> {
                    let result = std::panic::catch_unwind(|| {
                        pdf_extract::extract_text_from_mem(&pdf_bytes)
                    });
                    match result {
                        Ok(Ok(text)) => Ok(text),
                        Ok(Err(e)) => Err(HostToolError::Io {
                            message: format!("PDF text extraction failed: {e}"),
                        }),
                        Err(_) => Err(HostToolError::Io {
                            message: "PDF text extraction panicked on malformed document"
                                .to_string(),
                        }),
                    }
                })
                .await
                .map_err(|e| HostToolError::Io {
                    message: format!("Supervisor `get_message_attachment` failed: {e}"),
                })??
            }
            _ => {
                let kind_label = if ext.is_empty() { "unknown" } else { &ext };
                return Err(HostToolError::Invalid {
                    message: format!(
                        "Binary attachment `{name}` ({total_bytes} bytes, type: {kind_label}) cannot be extracted as text. Supported formats: .txt, .md, .csv, .json, .eml, .pdf."
                    ),
                });
            }
        };

        let (clipped, truncated) = truncate_utf8_bytes(&extracted, max_bytes);
        let mut header = format!("Attachment `{name}` ({total_bytes} bytes)");
        if truncated {
            let _ = write!(header, " [truncated to {} bytes]", clipped.len());
        }
        let text = format!("{header}:\n{}", wrap_untrusted(clipped));
        Ok::<ToolResult, HostToolError>(ToolResult::ok_text(text, None))
    })
    .await
}

pub(super) async fn save_mail_draft(
    ctx: &HostToolContext,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let mail = require_mail(ctx)?;
    let account_id = req_non_empty_str(params, "account_id")?;
    let to = parse_email_list(params, "to", true)?;
    let cc = parse_email_list(params, "cc", false)?;
    let bcc = parse_email_list(params, "bcc", false)?;
    let subject = req_str(params, "subject")?.to_string();
    let text_body = req_str(params, "text_body")?.to_string();
    let in_reply_to = opt_str(params, "in_reply_to")?.map(str::to_string);
    let conversation_id = opt_str(params, "conversation_id")?.map(str::to_string);
    let draft_id = opt_str(params, "draft_id")?.map(str::to_string);
    let identity_id = opt_str(params, "identity_id")?.map(str::to_string);

    let draft = DraftInput {
        draft_id,
        account_id,
        identity_id,
        in_reply_to,
        references: Vec::new(),
        thread_id: conversation_id,
        to,
        cc,
        bcc,
        subject,
        text_body,
        html_body: None,
        attachment_blob_ids: Vec::new(),
    };

    with_board_deadline("save_mail_draft", async move {
        let saved = mail.save_draft(&draft, true).await?;
        let text = format!(
            "Saved draft (draft_id: {}, conversation_id: {}). A human must inspect and send this draft from the Mail Composer.",
            saved.draft_email_id, saved.thread_id
        );
        Ok::<ToolResult, HostToolError>(ToolResult::ok_text(text, None))
    })
    .await
}

pub(super) async fn organize_mail(
    ctx: &HostToolContext,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let mail = require_mail(ctx)?;
    let account_id = req_non_empty_str(params, "account_id")?;
    let message_ids = req_str_array(params, "message_ids")?;
    let action = req_non_empty_str(params, "action")?;
    let mailbox_id = opt_str(params, "mailbox_id")?.map(str::to_string);

    let mutation = match action.as_str() {
        "archive" => MailMutation::Archive,
        "flag" => MailMutation::SetFlagged { flagged: true },
        "unflag" => MailMutation::SetFlagged { flagged: false },
        "mark_seen" => MailMutation::MarkSeen { seen: true },
        "mark_unseen" => MailMutation::MarkSeen { seen: false },
        "move" => {
            let target = mailbox_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| missing("mailbox_id"))?;
            MailMutation::MoveToMailbox { mailbox_id: target }
        }
        other => {
            return Err(HostToolError::Invalid {
                message: format!(
                    "unsupported `action` `{other}` — allowed reversible actions: archive, flag, unflag, mark_seen, mark_unseen, move"
                ),
            });
        }
    };

    let count = message_ids.len();
    with_board_deadline("organize_mail", async move {
        mail.mutate_messages(&account_id, &message_ids, mutation)
            .await?;
        Ok::<ToolResult, HostToolError>(ToolResult::ok_text(
            format!("Applied `{action}` to {count} message(s) in account `{account_id}`."),
            None,
        ))
    })
    .await
}
