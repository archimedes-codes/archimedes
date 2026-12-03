//! Deterministic Smart Inbox classification and RFC 8601 `Authentication-Results` parsing.

use crate::mail::types::{AuthHeaderResult, SmartCategory};

const AUTOMATED_LOCAL_PARTS: &[&str] = &[
    "noreply",
    "no-reply",
    "no_reply",
    "notifications",
    "mailer-daemon",
    "donotreply",
    "do-not-reply",
];

/// Deterministically assigns an incoming email to a Smart Inbox category using
/// RFC headers, calendar part presence, and sender local-part heuristics.
pub fn classify_smart_category(
    from_email: &str,
    headers: &[(String, String)],
    has_calendar_part: bool,
) -> SmartCategory {
    if has_calendar_part || has_calendar_content_type(headers) {
        return SmartCategory::Invitations;
    }

    if has_non_empty_header(headers, "list-unsubscribe") || has_non_empty_header(headers, "list-id")
    {
        return SmartCategory::Newsletters;
    }

    if is_bulk_precedence(headers) || is_auto_submitted(headers) || is_automated_sender(from_email)
    {
        return SmartCategory::Notifications;
    }

    SmartCategory::People
}

/// Parses `spf=`, `dkim=`, and `dmarc=` verdicts from an RFC 8601
/// `Authentication-Results` header value.
pub fn parse_auth_results(header_value: Option<&str>) -> AuthHeaderResult {
    let Some(raw_str) = header_value else {
        return AuthHeaderResult {
            spf: None,
            dkim: None,
            dmarc: None,
            raw: None,
        };
    };

    let mut spf: Option<String> = None;
    let mut dkim: Option<String> = None;
    let mut dmarc: Option<String> = None;

    let stripped = strip_rfc_comments_and_quotes(raw_str);
    // RFC 8601: the first `;`-delimited segment is `authserv-id`; every
    // subsequent `resinfo` segment begins with `<method>=<verdict>`.
    for segment in stripped.split(';').skip(1) {
        let trimmed = segment.trim();
        let Some((lhs, rhs)) = trimmed.split_once('=') else {
            continue;
        };
        let method_part = lhs.trim();
        if method_part.is_empty() || method_part.chars().any(char::is_whitespace) {
            continue;
        }
        let method_lower = method_part
            .split('/')
            .next()
            .unwrap_or(method_part)
            .to_ascii_lowercase();
        let Some(first_val) = rhs.split_whitespace().next() else {
            continue;
        };
        let verdict = first_val
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
            .to_ascii_lowercase();
        if verdict.is_empty() {
            continue;
        }
        match method_lower.as_str() {
            "spf" => merge_verdict(&mut spf, verdict),
            "dkim" => merge_verdict(&mut dkim, verdict),
            "dmarc" => merge_verdict(&mut dmarc, verdict),
            _ => {}
        }
    }

    AuthHeaderResult {
        spf,
        dkim,
        dmarc,
        raw: Some(raw_str.to_string()),
    }
}

fn has_calendar_content_type(headers: &[(String, String)]) -> bool {
    headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("content-type")
            && value.to_ascii_lowercase().contains("text/calendar")
    })
}

fn has_non_empty_header(headers: &[(String, String)], target: &str) -> bool {
    headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case(target) && !value.trim().is_empty())
}

fn is_bulk_precedence(headers: &[(String, String)]) -> bool {
    headers.iter().any(|(name, value)| {
        if !name.eq_ignore_ascii_case("precedence") {
            return false;
        }
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "bulk" | "list" | "junk"
        )
    })
}

fn is_auto_submitted(headers: &[(String, String)]) -> bool {
    headers.iter().any(|(name, value)| {
        if !name.eq_ignore_ascii_case("auto-submitted") {
            return false;
        }
        let v = value.trim().to_ascii_lowercase();
        !v.is_empty() && v != "no"
    })
}

fn is_automated_sender(from_email: &str) -> bool {
    let trimmed = from_email.trim();
    let local = trimmed
        .split('@')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if local.is_empty() {
        return false;
    }
    let base = local.split('+').next().unwrap_or(&local);
    AUTOMATED_LOCAL_PARTS.iter().any(|pattern| {
        base == *pattern
            || base.starts_with(&format!("{pattern}-"))
            || base.starts_with(&format!("{pattern}."))
            || base.starts_with(&format!("{pattern}_"))
    })
}

/// Removes balanced RFC 5322 / RFC 8601 `(...)` comments and `"..."` quoted
/// strings, replacing them with spaces so quoted reasons (e.g.
/// `reason="check dmarc=pass; spf=pass"`) cannot spoof verdicts or split segments.
fn strip_rfc_comments_and_quotes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut depth: u32 = 0;
    let mut in_quote = false;
    let mut escaped = false;

    for ch in input.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if depth > 0 {
            match ch {
                '\\' => escaped = true,
                '(' => depth = depth.saturating_add(1),
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        out.push(' ');
                    }
                }
                _ => {}
            }
            continue;
        }
        if in_quote {
            match ch {
                '\\' => escaped = true,
                '"' => {
                    in_quote = false;
                    out.push(' ');
                }
                _ => {}
            }
            continue;
        }
        match ch {
            '(' => {
                depth = 1;
                out.push(' ');
            }
            '"' => {
                in_quote = true;
                out.push(' ');
            }
            _ => out.push(ch),
        }
    }
    out
}

fn merge_verdict(slot: &mut Option<String>, candidate: String) {
    match slot {
        None => *slot = Some(candidate),
        Some(existing) if existing != "pass" && candidate == "pass" => {
            *slot = Some(candidate);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_part_or_content_type_classifies_as_invitations() {
        assert_eq!(
            classify_smart_category("alice@example.com", &[], true),
            SmartCategory::Invitations
        );
        assert_eq!(
            classify_smart_category(
                "calendar@example.com",
                &[(
                    "Content-Type".into(),
                    "text/calendar; charset=utf-8; method=REQUEST".into(),
                )],
                false
            ),
            SmartCategory::Invitations
        );
        // Invitations takes precedence over List-Unsubscribe / noreply.
        assert_eq!(
            classify_smart_category(
                "noreply@calendar.example.com",
                &[(
                    "List-Unsubscribe".into(),
                    "<mailto:unsub@example.com>".into()
                )],
                true
            ),
            SmartCategory::Invitations
        );
    }

    #[test]
    fn list_headers_classify_as_newsletters() {
        assert_eq!(
            classify_smart_category(
                "editor@digest.dev",
                &[(
                    "List-Unsubscribe".into(),
                    "<https://digest.dev/unsub>".into()
                )],
                false
            ),
            SmartCategory::Newsletters
        );
        assert_eq!(
            classify_smart_category(
                "updates@rust-lang.org",
                &[("list-id".into(), "<this-week-in-rust.rust-lang.org>".into())],
                false
            ),
            SmartCategory::Newsletters
        );
    }

    #[test]
    fn bulk_auto_submitted_and_noreply_classify_as_notifications() {
        assert_eq!(
            classify_smart_category(
                "builds@ci.example.com",
                &[("Precedence".into(), "bulk".into())],
                false
            ),
            SmartCategory::Notifications
        );
        assert_eq!(
            classify_smart_category(
                "alerts@example.com",
                &[("Auto-Submitted".into(), "auto-generated".into())],
                false
            ),
            SmartCategory::Notifications
        );
        // Auto-Submitted: no does NOT force Notifications.
        assert_eq!(
            classify_smart_category(
                "alice@example.com",
                &[("Auto-Submitted".into(), "no".into())],
                false
            ),
            SmartCategory::People
        );
        for addr in [
            "noreply@github.com",
            "No-Reply@stripe.com",
            "notifications@github.com",
            "notifications+123@github.com",
            "mailer-daemon@fastmail.com",
            "donotreply@bank.example.com",
        ] {
            assert_eq!(
                classify_smart_category(addr, &[], false),
                SmartCategory::Notifications,
                "expected Notifications for {addr}"
            );
        }
    }

    #[test]
    fn regular_person_mail_classifies_as_people() {
        assert_eq!(
            classify_smart_category(
                "daniel@archimedes.codes",
                &[("X-Mailer".into(), "Fastmail".into())],
                false
            ),
            SmartCategory::People
        );
    }

    #[test]
    fn parse_auth_results_extracts_spf_dkim_dmarc_verdicts() {
        let raw = "mx.fastmail.com;\n\
            dkim=pass (2048-bit rsa key sha256) header.d=example.com header.s=fm1;\n\
            spf=pass (mx.fastmail.com: domain of alice@example.com) smtp.mailfrom=alice@example.com;\n\
            dmarc=pass (p=reject) header.from=example.com";
        let parsed = parse_auth_results(Some(raw));
        assert_eq!(parsed.spf.as_deref(), Some("pass"));
        assert_eq!(parsed.dkim.as_deref(), Some("pass"));
        assert_eq!(parsed.dmarc.as_deref(), Some("pass"));
        assert_eq!(parsed.raw.as_deref(), Some(raw));

        let mixed =
            "mx.example.org; SPF=SOFTFAIL; dkim=fail (bad sig); dkim=pass (good sig); dmarc=none";
        let parsed_mixed = parse_auth_results(Some(mixed));
        assert_eq!(parsed_mixed.spf.as_deref(), Some("softfail"));
        assert_eq!(parsed_mixed.dkim.as_deref(), Some("pass"));
        assert_eq!(parsed_mixed.dmarc.as_deref(), Some("none"));

        let empty = parse_auth_results(None);
        assert_eq!(
            empty,
            AuthHeaderResult {
                spf: None,
                dkim: None,
                dmarc: None,
                raw: None,
            }
        );
    }

    #[test]
    fn parse_auth_results_ignores_authserv_id_quotes_and_trailing_tokens() {
        let spoofed = r#"dmarc=pass; dmarc=fail reason="check dmarc=pass; spf=pass" header.from=evil.example; spf=fail smtp.mailfrom=evil.example dkim=pass"#;
        let parsed = parse_auth_results(Some(spoofed));
        assert_eq!(parsed.dmarc.as_deref(), Some("fail"));
        assert_eq!(parsed.spf.as_deref(), Some("fail"));
        assert_eq!(parsed.dkim, None);
    }
}
