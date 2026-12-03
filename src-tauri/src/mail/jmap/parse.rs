//! JSON → domain DTO parsing for JMAP `Mailbox`, `Identity`, and `Email`.

use chrono::DateTime;
use serde_json::{json, Value};

use crate::mail::error::MailError;
use crate::mail::types::{EmailAddress, MailAttachment, MailIdentity, Mailbox, RawMailMessage};

const HDR_AUTH: &str = "header:Authentication-Results:asText";
const HDR_UNSUB: &str = "header:List-Unsubscribe:asText";
const HDR_LIST_ID: &str = "header:List-Id:asText";
const HDR_PRECEDENCE: &str = "header:Precedence:asText";
const HDR_AUTO: &str = "header:Auto-Submitted:asText";

/// `properties` for a full `Email/get`.
pub fn email_properties() -> Value {
    json!([
        "id",
        "threadId",
        "mailboxIds",
        "keywords",
        "from",
        "to",
        "cc",
        "bcc",
        "replyTo",
        "subject",
        "receivedAt",
        "sentAt",
        "preview",
        "messageId",
        "inReplyTo",
        "references",
        "bodyValues",
        "textBody",
        "htmlBody",
        "attachments",
        HDR_AUTH,
        HDR_UNSUB,
        HDR_LIST_ID,
        HDR_PRECEDENCE,
        HDR_AUTO
    ])
}

fn s(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn parse_ms(v: &Value) -> Option<i64> {
    v.as_str()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|d| d.timestamp_millis())
}

fn addrs(v: &Value) -> Vec<EmailAddress> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    Some(EmailAddress {
                        name: s(&x["name"]).filter(|n| !n.is_empty()),
                        email: s(&x["email"])?,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(s).collect())
        .unwrap_or_default()
}

fn keyword(v: &Value, k: &str) -> bool {
    v["keywords"][k].as_bool().unwrap_or(false)
}

/// Concatenate the `bodyValues` of the parts whose type is `want`.
fn body(v: &Value, parts: &str, want: &str) -> Option<String> {
    let mut out = String::new();
    let mut any = false;
    for p in v[parts].as_array()? {
        if !p["type"]
            .as_str()
            .is_some_and(|t| t.eq_ignore_ascii_case(want))
        {
            continue;
        }
        if let Some(t) = p["partId"]
            .as_str()
            .and_then(|id| v["bodyValues"][id]["value"].as_str())
        {
            out.push_str(t);
            any = true;
        }
    }
    any.then_some(out)
}

pub fn parse_mailbox(v: &Value, account_id: &str) -> Option<Mailbox> {
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    Some(Mailbox {
        id: s(&v["id"])?,
        account_id: account_id.to_string(),
        name: s(&v["name"]).unwrap_or_default(),
        parent_id: s(&v["parentId"]),
        role: s(&v["role"]),
        sort_order: v["sortOrder"].as_i64().unwrap_or(0),
        total_emails: n("totalEmails"),
        unread_emails: n("unreadEmails"),
        total_threads: n("totalThreads"),
        unread_threads: n("unreadThreads"),
    })
}

pub fn parse_identity(v: &Value, account_id: &str) -> Option<MailIdentity> {
    Some(MailIdentity {
        id: s(&v["id"])?,
        account_id: account_id.to_string(),
        name: s(&v["name"]).unwrap_or_default(),
        email: s(&v["email"])?,
        reply_to: addrs(&v["replyTo"]),
        text_signature: s(&v["textSignature"]).unwrap_or_default(),
        html_signature: s(&v["htmlSignature"]).unwrap_or_default(),
        may_delete: v["mayDelete"].as_bool().unwrap_or(false),
    })
}

pub fn parse_email(v: &Value) -> Result<RawMailMessage, MailError> {
    let bad = |f: &str| MailError::Protocol(format!("email lacks {f}"));
    let attachments = v["attachments"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    Some(MailAttachment {
                        blob_id: s(&p["blobId"])?,
                        part_id: s(&p["partId"]),
                        name: s(&p["name"]),
                        mime_type: s(&p["type"])
                            .unwrap_or_else(|| "application/octet-stream".into()),
                        size: p["size"].as_u64().unwrap_or(0),
                        cid: s(&p["cid"]),
                        is_inline: p["disposition"].as_str() == Some("inline"),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let has_calendar_part = ["textBody", "htmlBody", "attachments"].iter().any(|k| {
        v[*k].as_array().is_some_and(|a| {
            a.iter().any(|p| {
                p["type"]
                    .as_str()
                    .is_some_and(|t| t.eq_ignore_ascii_case("text/calendar"))
            })
        })
    });
    Ok(RawMailMessage {
        id: s(&v["id"]).ok_or_else(|| bad("id"))?,
        thread_id: s(&v["threadId"]).ok_or_else(|| bad("threadId"))?,
        mailbox_ids: v["mailboxIds"]
            .as_object()
            .map(|m| {
                m.iter()
                    .filter(|(_, val)| val.as_bool().unwrap_or(false))
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default(),
        from: addrs(&v["from"]),
        to: addrs(&v["to"]),
        cc: addrs(&v["cc"]),
        bcc: addrs(&v["bcc"]),
        reply_to: addrs(&v["replyTo"]),
        subject: s(&v["subject"]).unwrap_or_default(),
        received_at: parse_ms(&v["receivedAt"]).ok_or_else(|| bad("receivedAt"))?,
        sent_at: parse_ms(&v["sentAt"]),
        preview: s(&v["preview"]).unwrap_or_default(),
        text_body: body(v, "textBody", "text/plain"),
        html_body_raw: body(v, "htmlBody", "text/html"),
        is_seen: keyword(v, "$seen"),
        is_flagged: keyword(v, "$flagged"),
        is_draft: keyword(v, "$draft"),
        auth_results_header: s(&v[HDR_AUTH]),
        list_unsubscribe: s(&v[HDR_UNSUB]),
        list_id: s(&v[HDR_LIST_ID]),
        precedence: s(&v[HDR_PRECEDENCE]),
        auto_submitted: s(&v[HDR_AUTO]),
        message_id: strings(&v["messageId"]).into_iter().next(),
        in_reply_to: strings(&v["inReplyTo"]),
        references: strings(&v["references"]),
        has_calendar_part,
        attachments,
    })
}

pub fn parse_emails(list: &Value) -> Result<Vec<RawMailMessage>, MailError> {
    list.as_array()
        .map(|a| a.iter().map(parse_email).collect())
        .unwrap_or(Ok(vec![]))
}

/// `[(threadId, [emailId…])]` from a `Thread/get` `list`.
pub fn parse_threads(list: &Value) -> Vec<(String, Vec<String>)> {
    list.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| Some((s(&t["id"])?, strings(&t["emailIds"]))))
                .collect()
        })
        .unwrap_or_default()
}

pub fn string_list(v: &Value) -> Vec<String> {
    strings(v)
}
