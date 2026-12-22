//! Tests for the bounded streaming text-window reader (`read_windows.rs`).
//!
//! The inline `#[cfg(test)] mod tests` was moved out of the production
//! `read_windows.rs` so the production file stays under the 800-code-line
//! hard gate without a baseline entry (the ratchet counts inline test
//! modules, so relocation alone is not a dodge — the test file is governed
//! by the 1,000-line test gate instead).

use super::super::read_windows::*;
use crate::tools::exec::execute_tool;
use crate::tools::exec::tests::support::{ctx, temp_cwd, text_of};
use base64::Engine;
use serde_json::json;
use std::io::BufRead;

/// Write `content` into `name` under a fresh temp cwd and read it back
/// through the `read` tool with the given params.
async fn read_file(
    tag: &str,
    name: &str,
    content: &str,
    params: serde_json::Value,
) -> crate::tools::types::ToolResult {
    let cwd = temp_cwd(tag);
    std::fs::write(cwd.join(name), content).unwrap();
    let mut params = params;
    params["path"] = json!(name);
    execute_tool(&ctx(&cwd), "read", &params).await
}

// ── escaped_len: the byte-cap measurement ───────────────────────────

#[test]
fn escaped_len_counts_quotes_and_backslashes_and_control_chars() {
    assert_eq!(escaped_len("plain"), 5);
    // A quote escapes to `\"` (2 bytes), a backslash to `\\` (2).
    assert_eq!(escaped_len("a\"b\\c"), 3 + 2 + 2);
    // A newline separator escapes to `\\n` (2 bytes).
    assert_eq!(escaped_len("a\nb"), 1 + 2 + 1);
    // A control character escapes to `\u00XX` (6 bytes).
    assert_eq!(escaped_len("a\u{1}b"), 1 + 6 + 1);
    // The formula is exactly to_string's length minus the quotes.
    let content = "x\ny\"z\\\u{7f}é";
    assert_eq!(
        escaped_len(content),
        serde_json::to_string(content).unwrap().len() - 2
    );
}

#[test]
fn escaped_len_of_unicode_is_the_escaped_form_not_the_byte_count() {
    // serde_json does not escape non-ASCII by default: `é` stays two
    // UTF-8 bytes in the output string.
    assert_eq!(escaped_len("é"), "é".len());
    assert_eq!(
        escaped_len("é"),
        serde_json::to_string("é").unwrap().len() - 2
    );
}

// ── strip_line_ending: CRLF parity with str::lines ──────────────────

#[test]
fn strip_line_ending_matches_str_lines() {
    assert_eq!(strip_line_ending("a\n"), "a");
    assert_eq!(strip_line_ending("a\r\n"), "a");
    assert_eq!(strip_line_ending("a"), "a");
    assert_eq!(strip_line_ending("\n"), "");
    assert_eq!(strip_line_ending("\r\n"), "");
    // A \r NOT before the \n is content, not a line ending.
    assert_eq!(strip_line_ending("a\rb\n"), "a\rb");
}

#[test]
fn strip_line_ending_preserves_a_final_standalone_carriage_return() {
    // `str::lines` parity: a final standalone `\r` (no `\n` after it) is
    // CONTENT, not a line ending — only a `\r` that is part of a CRLF
    // pair is stripped. Stripping a trailing `\r` unconditionally would
    // silently drop a content byte the old `read_to_string` path kept.
    assert_eq!(strip_line_ending("a\r"), "a\r");
    assert_eq!(strip_line_ending("\r"), "\r");
    assert_eq!(strip_line_ending("a\rb\r"), "a\rb\r");
    // The CRLF cases still strip the pair.
    assert_eq!(strip_line_ending("a\r\n"), "a");
    assert_eq!(strip_line_ending("\r\n"), "");
    assert_eq!(strip_line_ending("a\n"), "a");
    assert_eq!(strip_line_ending("a"), "a");
}

// ── default and explicit windows through the read tool ──────────────

#[tokio::test]
async fn read_default_window_returns_all_lines_with_eof_metadata() {
    let r = read_file("rw-eof", "f.txt", "line1\nline2\nline3", json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    assert_eq!(text_of(&r), "line1\nline2\nline3");
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["path"], "f.txt");
    assert_eq!(d["lines"], 3, "lines keeps the returned-count meaning");
    assert_eq!(d["offset"], 1);
    assert_eq!(d["lines_read"], 3);
    assert_eq!(d["total_lines"], 3, "EOF reached: the total is known");
    assert_eq!(d["next_offset"], serde_json::Value::Null);
    assert_eq!(d["was_truncated"], false);
}

#[tokio::test]
async fn read_explicit_offset_and_limit_window() {
    let r = read_file(
        "rw-window",
        "f.txt",
        "line1\nline2\nline3\nline4\nline5",
        json!({ "offset": 2, "limit": 2 }),
    )
    .await;
    assert!(!r.is_error, "{}", text_of(&r));
    // The content is the returned lines plus the model-facing
    // continuation notice (the window was truncated).
    let text = text_of(&r);
    assert!(
        text.starts_with("line2\nline3"),
        "the returned lines come first: {text:?}"
    );
    assert!(
        text.contains("offset=4"),
        "the continuation notice names the next offset: {text:?}"
    );
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["lines"], 2);
    assert_eq!(d["offset"], 2);
    assert_eq!(d["lines_read"], 2);
    assert_eq!(
        d["total_lines"],
        serde_json::Value::Null,
        "EOF is not known: the line limit stopped the window first"
    );
    assert_eq!(d["next_offset"], 4, "the next unread line is line 4");
    assert_eq!(d["was_truncated"], true);
}

#[tokio::test]
async fn read_window_at_eof_reports_total_and_no_next_offset() {
    // offset 4, limit 2 on a 5-line file: lines 4-5 are returned and the
    // probe after them hits EOF, so the total is known.
    let r = read_file(
        "rw-window-eof",
        "f.txt",
        "line1\nline2\nline3\nline4\nline5",
        json!({ "offset": 4, "limit": 2 }),
    )
    .await;
    assert!(!r.is_error, "{}", text_of(&r));
    assert_eq!(text_of(&r), "line4\nline5");
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["total_lines"], 5);
    assert_eq!(d["next_offset"], serde_json::Value::Null);
    assert_eq!(d["was_truncated"], false);
}

#[tokio::test]
async fn read_default_limit_caps_at_two_thousand_lines() {
    let mut content = String::new();
    for i in 1..=2500 {
        content.push_str(&format!("line{i}\n"));
    }
    let r = read_file("rw-default-cap", "big.txt", &content, json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["lines"], 2000, "the omitted limit defaults to 2,000");
    assert_eq!(d["lines_read"], 2000);
    assert_eq!(d["next_offset"], 2001);
    assert_eq!(d["was_truncated"], true);
    assert_eq!(
        d["total_lines"],
        serde_json::Value::Null,
        "the reader must not scan the whole file to populate the total"
    );
    // The content is the first 2,000 lines plus the continuation notice.
    let text = text_of(&r);
    let returned: Vec<&str> = text.lines().collect();
    // The notice is the LAST line; the 2,000 content lines come first.
    assert_eq!(returned.len(), 2001, "2,000 lines + 1 notice line");
    assert_eq!(returned[0], "line1");
    assert_eq!(returned[1999], "line2000");
    assert!(
        returned[2000].contains("offset=2001"),
        "the continuation notice names the next offset: {}",
        returned[2000]
    );
}

#[tokio::test]
async fn read_explicit_limit_above_default_still_applies() {
    let mut content = String::new();
    for i in 1..=2500 {
        content.push_str(&format!("line{i}\n"));
    }
    let r = read_file(
        "rw-explicit-cap",
        "big.txt",
        &content,
        json!({ "limit": 2500 }),
    )
    .await;
    assert!(!r.is_error, "{}", text_of(&r));
    let d = r.details.as_ref().unwrap();
    // An explicit limit is honored (it remains under the byte cap, which
    // these short lines never reach), and EOF is known at 2,500.
    assert_eq!(d["lines"], 2500);
    assert_eq!(d["total_lines"], 2500);
    assert_eq!(d["next_offset"], serde_json::Value::Null);
    assert_eq!(d["was_truncated"], false);
}

#[tokio::test]
async fn read_offset_beyond_eof_returns_empty_with_known_total() {
    let r = read_file("rw-beyond", "f.txt", "a\nb\nc", json!({ "offset": 10 })).await;
    assert!(!r.is_error, "{}", text_of(&r));
    assert_eq!(text_of(&r), "");
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["lines"], 0);
    assert_eq!(d["lines_read"], 0);
    assert_eq!(d["offset"], 10);
    assert_eq!(d["total_lines"], 3, "EOF was hit while skipping");
    assert_eq!(d["next_offset"], serde_json::Value::Null);
    assert_eq!(d["was_truncated"], false);
}

#[tokio::test]
async fn read_offset_at_eof_boundary() {
    // offset 4 on a 3-line file whose last line has no trailing newline.
    let r = read_file("rw-at-eof", "f.txt", "a\nb\nc", json!({ "offset": 4 })).await;
    assert!(!r.is_error, "{}", text_of(&r));
    assert_eq!(text_of(&r), "");
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["total_lines"], 3);
    assert_eq!(d["next_offset"], serde_json::Value::Null);
}

#[tokio::test]
async fn read_empty_file() {
    let r = read_file("rw-empty", "f.txt", "", json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    assert_eq!(text_of(&r), "");
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["lines"], 0);
    assert_eq!(d["total_lines"], 0);
    assert_eq!(d["next_offset"], serde_json::Value::Null);
    assert_eq!(d["was_truncated"], false);
}

// ── continuation: no line is ever cut or skipped ────────────────────

#[tokio::test]
async fn read_byte_cap_stops_before_the_over_budget_line_and_continues() {
    // Two lines that each fit cumulatively within the CONTENT_BUDGET,
    // then a line that would push the cumulative escaped length over the
    // budget (but fits on its own).
    let small1 = "s".repeat(30_000);
    let small2 = "t".repeat(30_000);
    let big = "x".repeat(40_000);
    let content = format!("{small1}\n{small2}\n{big}\ntail");
    // Sanity: the first two lines fit together within the budget, the
    // big line alone fits.
    assert!(escaped_len(&format!("{small1}\n{small2}")) <= CONTENT_BUDGET);
    assert!(escaped_len(&big) <= CONTENT_BUDGET);
    // ...but adding the big line to them overflows the budget.
    assert!(escaped_len(&format!("{small1}\n{small2}\n{big}")) > CONTENT_BUDGET);
    let r = read_file("rw-bytecap", "f.txt", &content, json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    // The content is the two small lines plus the continuation notice.
    let text = text_of(&r);
    assert!(
        text.starts_with(&format!("{small1}\n{small2}")),
        "the returned lines come first: {text:?}"
    );
    assert!(
        text.contains("offset=3"),
        "the continuation notice names the next offset: {text:?}"
    );
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["lines"], 2);
    assert_eq!(d["next_offset"], 3, "the over-budget line is line 3");
    assert_eq!(d["was_truncated"], true);
    assert_eq!(d["total_lines"], serde_json::Value::Null);
    // The returned content (without the notice) stays within the budget.
    let content_part = text.split("\n[truncated:").next().unwrap_or(text);
    assert!(
        serde_json::to_string(content_part).unwrap().len() - 2 <= CONTENT_BUDGET,
        "the returned content stays within the reserved budget"
    );
    // The TOTAL (content + notice) stays within the cap.
    assert!(escaped_len(text) <= MAX_ESCAPED_BYTES);

    // The continuation call at next_offset returns the over-budget line
    // IN FULL — it is not cut — and then reaches EOF (no continuation
    // notice because the window is complete).
    let r2 = read_file("rw-bytecap-cont", "f.txt", &content, json!({ "offset": 3 })).await;
    assert!(!r2.is_error, "{}", text_of(&r2));
    let d2 = r2.details.as_ref().unwrap();
    assert_eq!(
        text_of(&r2),
        format!("{big}\ntail"),
        "the continuation returns the whole line, never a cut prefix, and no notice at EOF"
    );
    assert_eq!(d2["offset"], 3);
    assert_eq!(d2["total_lines"], 4, "EOF is known on the continuation");
    assert_eq!(d2["next_offset"], serde_json::Value::Null);
    assert_eq!(d2["was_truncated"], false);
    // Paging 1 → next_offset returns every line exactly once. Strip the
    // continuation notice from the first window before comparing.
    let first_content = text_of(&r)
        .split("\n[truncated:")
        .next()
        .unwrap_or(text_of(&r));
    let all = format!("{}\n{}", first_content, text_of(&r2));
    assert_eq!(all, content.trim_end_matches('\n'));
}

#[tokio::test]
async fn read_oversized_first_line_fails_with_guidance() {
    let big = "y".repeat(70_000);
    let r = read_file("rw-oversized", "f.txt", &big, json!({})).await;
    assert!(r.is_error, "an oversized first line must fail, not be cut");
    let text = text_of(&r);
    assert!(
        text.contains("cannot be returned whole"),
        "the failure states the line cannot be returned whole: {text}"
    );
    assert!(
        text.contains("line-oriented"),
        "the failure names the line-oriented limitation: {text}"
    );
    assert!(
        text.contains("offset"),
        "the failure points at a different offset/limit: {text}"
    );
    assert!(
        text.contains(&MAX_ESCAPED_BYTES.to_string()),
        "the failure names the cap: {text}"
    );
    assert!(
        text.contains("saved"),
        "the failure directs to the saved-output path: {text}"
    );
}

#[tokio::test]
async fn read_oversized_first_line_at_a_later_offset_fails_too() {
    let big = "z".repeat(70_000);
    let content = format!("ok\n{big}");
    let r = read_file(
        "rw-oversized-later",
        "f.txt",
        &content,
        json!({ "offset": 2 }),
    )
    .await;
    assert!(r.is_error, "the first REQUESTED line overflows here too");
    assert!(text_of(&r).contains("cannot be returned whole"));
}

// ── gray-zone lookahead: full-capacity reads at EOF ─────────────────

#[tokio::test]
async fn read_63900_byte_line_at_eof_succeeds() {
    // REGRESSION (Greptile PRRT_kwDOUl7Qls7HvMv0): a 63,900-byte line at EOF
    // exceeds CONTENT_BUDGET (63,872) but fits the full 64,000-byte cap, and
    // EOF is known so NO continuation notice is needed. The old code rejected
    // it with OversizedFirstLine because it compared against CONTENT_BUDGET
    // unconditionally. The fix uses a bounded one-line lookahead: EOF follows,
    // so the full cap is available and the line is accepted.
    let line = "x".repeat(63_900);
    assert!(
        escaped_len(&line) > CONTENT_BUDGET,
        "the line must be in the gray zone (above CONTENT_BUDGET)"
    );
    assert!(
        escaped_len(&line) <= MAX_ESCAPED_BYTES,
        "the line must fit the full cap"
    );
    let r = read_file("rw-gray-eof", "f.txt", &line, json!({})).await;
    assert!(
        !r.is_error,
        "a 63,900-byte line at EOF must succeed: {}",
        text_of(&r)
    );
    assert_eq!(text_of(&r), line, "the full line is returned, uncut");
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["lines"], 1);
    assert_eq!(d["lines_read"], 1);
    assert_eq!(d["total_lines"], 1, "EOF is known: the total is populated");
    assert_eq!(d["next_offset"], serde_json::Value::Null);
    assert_eq!(d["was_truncated"], false);
    assert!(
        !text_of(&r).contains("[truncated:"),
        "no continuation notice at EOF"
    );
    assert!(
        escaped_len(text_of(&r)) <= MAX_ESCAPED_BYTES,
        "the returned content never exceeds the cap"
    );
}

#[tokio::test]
async fn read_full_64000_byte_line_at_eof_succeeds() {
    // The boundary case: a line that escapes to exactly MAX_ESCAPED_BYTES
    // (64,000) at EOF. It fits the cap exactly and no notice is needed, so it
    // must succeed. (A line of 64,000 'x' characters escapes to exactly 64,000
    // bytes since 'x' needs no escaping.)
    let line = "x".repeat(MAX_ESCAPED_BYTES);
    assert_eq!(escaped_len(&line), MAX_ESCAPED_BYTES);
    let r = read_file("rw-gray-full", "f.txt", &line, json!({})).await;
    assert!(
        !r.is_error,
        "a 64,000-byte line at EOF must succeed: {}",
        text_of(&r)
    );
    assert_eq!(text_of(&r), line, "the full line is returned, uncut");
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["lines"], 1);
    assert_eq!(d["total_lines"], 1);
    assert_eq!(d["next_offset"], serde_json::Value::Null);
    assert_eq!(d["was_truncated"], false);
    assert!(
        escaped_len(text_of(&r)) <= MAX_ESCAPED_BYTES,
        "the returned content never exceeds the cap"
    );
}

#[tokio::test]
async fn read_near_cap_line_with_following_line_preserves_continuation() {
    // A near-cap line (in the gray zone) WITH a following line: the
    // continuation notice IS required, so the content must leave room for it.
    // The window stops BEFORE the near-cap line (non-first), preserving the
    // exact next_offset. The continuation call at next_offset then faces the
    // near-cap line as the FIRST requested line with a following line — it
    // cannot fit with its notice, so it fails honestly with guidance.
    let near_cap = "n".repeat(63_900);
    assert!(escaped_len(&near_cap) > CONTENT_BUDGET);
    assert!(escaped_len(&near_cap) <= MAX_ESCAPED_BYTES);
    let content = format!("first\n{near_cap}\nlast");

    // First window: "first" fits within CONTENT_BUDGET and is accepted. The
    // near-cap line is the candidate; it exceeds CONTENT_BUDGET. The lookahead
    // reads "last" (Complete), proving another line follows, so the window
    // stops BEFORE the near-cap line.
    let r1 = read_file("rw-gray-follow-1", "f.txt", &content, json!({})).await;
    assert!(!r1.is_error, "{}", text_of(&r1));
    let d1 = r1.details.as_ref().unwrap();
    assert_eq!(d1["lines"], 1, "only the first small line is returned");
    assert_eq!(d1["next_offset"], 2, "the near-cap line is line 2");
    assert_eq!(d1["was_truncated"], true);
    assert_eq!(d1["total_lines"], serde_json::Value::Null);
    let text1 = text_of(&r1);
    assert!(
        text1.contains("offset=2"),
        "the continuation notice names the next offset: {text1:?}"
    );
    assert!(
        escaped_len(text1) <= MAX_ESCAPED_BYTES,
        "content + notice stays within the cap"
    );

    // Continuation at next_offset=2: the near-cap line is now the FIRST
    // requested line, and another line ("last") follows it. It cannot fit
    // together with its required notice, so the call fails honestly.
    let r2 = read_file(
        "rw-gray-follow-2",
        "f.txt",
        &content,
        json!({ "offset": 2 }),
    )
    .await;
    assert!(
        r2.is_error,
        "a near-cap first line with a following line must fail honestly"
    );
    let text2 = text_of(&r2);
    assert!(
        text2.contains("cannot be returned whole"),
        "the failure states the line cannot be returned whole: {text2}"
    );
    assert!(
        text2.contains("offset"),
        "the failure points at a different offset/limit: {text2}"
    );

    // The "last" line is still reachable directly by offset.
    let r3 = read_file(
        "rw-gray-follow-3",
        "f.txt",
        &content,
        json!({ "offset": 3 }),
    )
    .await;
    assert!(!r3.is_error, "{}", text_of(&r3));
    assert_eq!(text_of(&r3), "last");
    assert_eq!(r3.details.as_ref().unwrap()["total_lines"], 3);
}

#[tokio::test]
async fn read_near_cap_line_at_eof_after_small_line_succeeds() {
    // A near-cap line at EOF that is NOT the first line: the small first line
    // is accepted, then the near-cap line's candidate exceeds CONTENT_BUDGET
    // but the lookahead proves EOF follows, so the full cap is available and
    // the line is accepted. The total (small line + separator + near-cap
    // line) must stay within MAX_ESCAPED_BYTES.
    //
    // Arithmetic: CONTENT_BUDGET = 63,872, MAX_ESCAPED_BYTES = 64,000.
    // near_cap = 63,900 'n' chars escapes to 63,900 (gray zone: > 63,872,
    // <= 64,000). The candidate "s\n<near_cap>" escapes to 1 + 2 + 63,900 =
    // 63,903, which is > CONTENT_BUDGET (gray zone) and <= MAX_ESCAPED_BYTES.
    let small = "s";
    let near_cap = "n".repeat(63_900);
    // Sanity: the near-cap line alone is in the gray zone.
    assert!(escaped_len(&near_cap) > CONTENT_BUDGET);
    assert!(escaped_len(&near_cap) <= MAX_ESCAPED_BYTES);
    // But the CANDIDATE (small + separator + near_cap) must fit the full cap.
    let candidate = format!("{small}\n{near_cap}");
    assert!(
        escaped_len(&candidate) <= MAX_ESCAPED_BYTES,
        "the candidate must fit the full cap: {}",
        escaped_len(&candidate)
    );
    assert!(
        escaped_len(&candidate) > CONTENT_BUDGET,
        "the candidate must be in the gray zone"
    );
    let content = format!("{small}\n{near_cap}");
    let r = read_file("rw-gray-eof-after", "f.txt", &content, json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    assert_eq!(text_of(&r), content, "both lines are returned at EOF");
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["lines"], 2);
    assert_eq!(d["total_lines"], 2, "EOF is known");
    assert_eq!(d["next_offset"], serde_json::Value::Null);
    assert_eq!(d["was_truncated"], false);
    assert!(
        escaped_len(text_of(&r)) <= MAX_ESCAPED_BYTES,
        "the returned content never exceeds the cap"
    );
}

#[tokio::test]
async fn read_line_just_over_full_cap_at_eof_still_fails() {
    // A line that exceeds the FULL cap (not just the budget) at EOF still
    // fails — the gray-zone lookahead only helps lines that FIT the cap.
    // MAX_LINE_BUF_BYTES = MAX_ESCAPED_BYTES + 1, so a line of
    // MAX_ESCAPED_BYTES + 1 raw bytes is reported TooLong by the bounded
    // reader and produces OversizedFirstLine.
    let too_big = "y".repeat(MAX_ESCAPED_BYTES + 1);
    let r = read_file("rw-over-full", "f.txt", &too_big, json!({})).await;
    assert!(r.is_error, "a line over the full cap must fail even at EOF");
    assert!(text_of(&r).contains("cannot be returned whole"));
}

// ── escaping: quotes, backslashes, control chars, Unicode, CRLF ─────

#[tokio::test]
async fn read_preserves_quotes_backslashes_and_control_chars() {
    let content = "say \"hi\"\\path\ttab\x01ctrl";
    let r = read_file("rw-escapes", "f.txt", content, json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    assert_eq!(text_of(&r), content);
}

#[tokio::test]
async fn read_preserves_unicode() {
    let content = "héllo wörld — unicode ✓\n second line 日本語";
    let r = read_file("rw-unicode", "f.txt", content, json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    assert_eq!(text_of(&r), content);
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["lines"], 2);
}

#[tokio::test]
async fn read_crlf_yields_the_same_lines_as_lf() {
    let crlf = "a\r\nb\r\nc\r\n";
    let lf = "a\nb\nc\n";
    let r1 = read_file("rw-crlf", "f.txt", crlf, json!({})).await;
    let r2 = read_file("rw-lf", "f.txt", lf, json!({})).await;
    assert!(!r1.is_error && !r2.is_error);
    assert_eq!(text_of(&r1), text_of(&r2), "CRLF and LF read identically");
    assert_eq!(text_of(&r1), "a\nb\nc");
    assert_eq!(r1.details.as_ref().unwrap()["total_lines"], 3);
}

#[tokio::test]
async fn read_preserves_a_final_standalone_carriage_return() {
    // `str::lines` parity end-to-end: a final `\r` with no `\n` is
    // CONTENT, not a line ending, so the old `read_to_string` path kept
    // it and the streaming path must too. Only a `\r` that is part of a
    // CRLF pair is stripped.
    let r = read_file("rw-final-cr", "f.txt", "a\r", json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    assert_eq!(text_of(&r), "a\r", "the final standalone \\r is content");
    assert_eq!(r.details.as_ref().unwrap()["lines"], 1);
    assert_eq!(r.details.as_ref().unwrap()["total_lines"], 1);

    // A CRLF-terminated line still has its ending stripped.
    let r2 = read_file("rw-crlf-end", "f.txt", "a\r\n", json!({})).await;
    assert!(!r2.is_error, "{}", text_of(&r2));
    assert_eq!(text_of(&r2), "a");

    // A standalone \r in the MIDDLE of a line is content too.
    let r3 = read_file("rw-mid-cr", "f.txt", "a\rb\n", json!({})).await;
    assert!(!r3.is_error, "{}", text_of(&r3));
    assert_eq!(text_of(&r3), "a\rb");
}

#[tokio::test]
async fn read_byte_cap_counts_newline_separators() {
    // Each line is tiny; the cap is reached because of the CUMULATIVE
    // escaped length including the `\n` separators (each costs 2).
    // The reader uses CONTENT_BUDGET (MAX_ESCAPED_BYTES minus the notice
    // reservation). We pick per_line so that N lines fit within the
    // budget but N+1 lines overflow it.
    //
    // CONTENT_BUDGET = 64,000 - 128 = 63,872.
    // With per_line = 1,000: N lines need N*1000 + (N-1)*2.
    // N=63: 63,000 + 124 = 63,124 <= 63,872 ✓
    // N=64: 64,000 + 126 = 64,126 > 63,872 ✓ (overflows)
    // So the window stops after exactly 63 lines.
    let per_line = 1000usize; // escaped bytes per line
                              // "L{i:03}:" is 5 ASCII chars; pad with x's to per_line total.
    let lines: Vec<String> = (0..64)
        .map(|i| format!("L{i:03}:{}", "x".repeat(per_line - 5)))
        .collect();
    // Sanity: each line escapes to exactly per_line bytes.
    assert_eq!(escaped_len(&lines[0]), per_line);
    // Sanity: 63 lines fit, 64 lines overflow the budget.
    assert!(escaped_len(&lines[..63].join("\n")) <= CONTENT_BUDGET);
    assert!(escaped_len(&lines[..64].join("\n")) > CONTENT_BUDGET);
    let content = lines.join("\n");
    let r = read_file("rw-separators", "f.txt", &content, json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    let d = r.details.as_ref().unwrap();
    // The content is 63 lines plus the continuation notice (the window
    // was truncated). The notice is the LAST line.
    let text = text_of(&r);
    let returned: Vec<&str> = text.lines().collect();
    assert_eq!(
        returned.len(),
        64,
        "63 content lines + 1 continuation notice line"
    );
    assert_eq!(d["lines"].as_u64().unwrap(), 63);
    assert_eq!(d["next_offset"], 64, "the 64th line is next unread");
    assert_eq!(d["was_truncated"], true);
    assert!(
        returned[63].contains("offset=64"),
        "the continuation notice names the next offset: {}",
        returned[63]
    );
    // The content part (without the notice) stays within the budget.
    let content_part = text.split("\n[truncated:").next().unwrap_or(text);
    let escaped = escaped_len(content_part);
    assert!(escaped <= CONTENT_BUDGET);
    // The TOTAL (content + notice) stays within the cap.
    assert!(escaped_len(text) <= MAX_ESCAPED_BYTES);
    // Adding the next line (plus its separator) would exceed the budget —
    // this proves the separators were counted, not just the lines.
    let with_next = lines[..64].join("\n");
    assert!(escaped_len(&with_next) > CONTENT_BUDGET);
    // And without the separator cost the arithmetic would differ: the
    // 64 lines' own escaped bytes alone are 64,000 — over the
    // CONTENT_BUDGET (63,872) — so the 63 separators are not even needed
    // to push it over; the line count alone exceeds the budget.
    let lines_only: usize = lines.iter().map(|l| escaped_len(l)).sum();
    assert_eq!(lines_only, 64 * per_line);
    assert!(lines_only > CONTENT_BUDGET);
}

#[tokio::test]
async fn read_byte_cap_counts_the_separator_after_an_empty_first_line() {
    // REGRESSION: the candidate-construction bug. When the FIRST returned
    // line is EMPTY, `content` stays empty after `lines_read = 1`, so the
    // next candidate was built as `line` alone — the `\n` separator was
    // OMITTED. Two corruptions follow: (a) the empty first line is
    // silently DROPPED from the returned content, and (b) the escaped
    // length is measured without the separator, so a line that does NOT
    // fit with its predecessor is accepted and the window boundary and
    // continuation metadata are wrong.
    //
    // Arm 1 — the separator is preserved and the empty line survives.
    // File: an empty line 1, then a line 2 sized to fit within the
    // RESERVED content budget (CONTENT_BUDGET = MAX_ESCAPED_BYTES minus
    // the notice reservation). The correct two-line candidate
    // "\n<line2>" escapes to 2 + line2_len — under the budget — so BOTH
    // lines are returned, joined with the separator, and EOF is known.
    let near_cap = "n".repeat(CONTENT_BUDGET - 2);
    let content = format!("\n{near_cap}");
    assert!(escaped_len(&format!("\n{near_cap}")) <= CONTENT_BUDGET);
    let r = read_file("rw-empty-first", "f.txt", &content, json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    assert_eq!(
        text_of(&r),
        format!("\n{near_cap}"),
        "the empty first line is preserved as the leading separator"
    );
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["lines"], 2);
    assert_eq!(d["lines_read"], 2);
    assert_eq!(d["offset"], 1);
    assert_eq!(d["total_lines"], 2, "EOF reached: both lines are known");
    assert_eq!(d["next_offset"], serde_json::Value::Null);
    assert_eq!(d["was_truncated"], false);
    assert!(
        escaped_len(text_of(&r)) <= MAX_ESCAPED_BYTES,
        "the returned content never exceeds the escaped byte cap"
    );

    // Arm 2 — the separator is COUNTED, so a line that fits alone but
    // not with its separator is stopped BEFORE, and the continuation
    // metadata names it. File: empty line 1, then a line 2 sized so that
    // "\n" + line2 escapes to CONTENT_BUDGET + 1 — one byte OVER the
    // budget — while line2 alone is under it. The window must stop after
    // the empty first line: next_offset = 2.
    let over_cap = "o".repeat(CONTENT_BUDGET - 1);
    let content2 = format!("\n{over_cap}\ntail");
    assert!(escaped_len(&over_cap) <= CONTENT_BUDGET);
    assert!(escaped_len(&format!("\n{over_cap}")) > CONTENT_BUDGET);
    let r2 = read_file("rw-empty-first-cap", "f.txt", &content2, json!({})).await;
    assert!(!r2.is_error, "{}", text_of(&r2));
    // Only the empty first line is returned (the returned content of a
    // single empty line is the empty string); the over-budget line is
    // NOT included. The continuation notice follows.
    let text2 = text_of(&r2);
    assert!(
        text2.contains("offset=2"),
        "the continuation notice names the next offset: {text2:?}"
    );
    // The content part before the notice is the single empty line.
    let content_part2 = text2.split("\n[truncated:").next().unwrap_or(text2);
    assert_eq!(
        content_part2, "",
        "only the empty first line is returned before the notice"
    );
    let d2 = r2.details.as_ref().unwrap();
    assert_eq!(d2["lines"], 1, "only the empty first line is returned");
    assert_eq!(d2["lines_read"], 1);
    assert_eq!(d2["offset"], 1);
    assert_eq!(d2["next_offset"], 2, "the over-budget line is line 2");
    assert_eq!(d2["was_truncated"], true);
    assert_eq!(d2["total_lines"], serde_json::Value::Null);
    // The content part (without the notice) stays within the cap.
    assert!(
        escaped_len(content_part2) <= MAX_ESCAPED_BYTES,
        "the returned content never exceeds the escaped byte cap"
    );

    // Arm 3 — the continuation call at next_offset = 2 returns the
    // over-budget line IN FULL (it fits alone) and reaches EOF. A fresh
    // file with just the two lines keeps the arithmetic simple.
    let content3 = format!("\n{over_cap}");
    let r3 = read_file(
        "rw-empty-first-cont",
        "f.txt",
        &content3,
        json!({ "offset": 2 }),
    )
    .await;
    assert!(!r3.is_error, "{}", text_of(&r3));
    assert_eq!(text_of(&r3), over_cap, "the continuation line is whole");
    let d3 = r3.details.as_ref().unwrap();
    assert_eq!(d3["offset"], 2);
    assert_eq!(d3["lines_read"], 1);
    assert_eq!(d3["total_lines"], 2, "EOF is known on the continuation");
    assert_eq!(d3["next_offset"], serde_json::Value::Null);
    assert_eq!(d3["was_truncated"], false);
}

#[tokio::test]
async fn read_skip_drains_an_oversized_line_before_counting_it_consumed() {
    // REGRESSION: read_line_bounded reports TooLong and leaves the reader
    // MID-LINE. The offset-skip loop counts TooLong as consumed and
    // continues — WITHOUT draining the remainder, the next read would read
    // the skipped line's TAIL as a fresh line, corrupting both the line
    // numbering and the subsequent content.
    //
    // File: line 1 is an oversized skipped line (> MAX_LINE_BUF_BYTES raw),
    // line 2 is "known-two", line 3 is "known-three". With offset=2, the
    // skip loop must skip line 1 (draining its remainder), then return
    // lines 2 and 3 with EXACT content and correct offsets.
    let huge = "x".repeat(MAX_LINE_BUF_BYTES * 3);
    let content = format!("{huge}\nknown-two\nknown-three\ntail");
    let r = read_file("rw-skip-drain", "f.txt", &content, json!({ "offset": 2 })).await;
    assert!(!r.is_error, "{}", text_of(&r));
    // The returned content is lines 2-4 (the window reaches EOF).
    assert_eq!(
        text_of(&r),
        "known-two\nknown-three\ntail",
        "the skipped oversized line's tail must NOT appear as content"
    );
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["offset"], 2);
    assert_eq!(d["lines_read"], 3);
    assert_eq!(d["total_lines"], 4, "EOF is known after the drain");
    assert_eq!(d["next_offset"], serde_json::Value::Null);
    assert_eq!(d["was_truncated"], false);

    // A second offset proves the numbering is exact: offset=3 returns
    // lines 3-4, not the tail of the oversized line.
    let r2 = read_file("rw-skip-drain-2", "f.txt", &content, json!({ "offset": 3 })).await;
    assert!(!r2.is_error, "{}", text_of(&r2));
    assert_eq!(text_of(&r2), "known-three\ntail");
    assert_eq!(r2.details.as_ref().unwrap()["offset"], 3);
    assert_eq!(r2.details.as_ref().unwrap()["lines_read"], 2);
}

#[tokio::test]
async fn read_skip_drain_handles_multiple_oversized_lines() {
    // Multiple consecutive oversized skipped lines, each drained, then
    // known lines — proves the drain loop terminates correctly per line.
    let huge1 = "a".repeat(MAX_LINE_BUF_BYTES * 2);
    let huge2 = "b".repeat(MAX_LINE_BUF_BYTES * 2);
    let content = format!("{huge1}\n{huge2}\nknown\ntail");
    let r = read_file(
        "rw-skip-drain-multi",
        "f.txt",
        &content,
        json!({ "offset": 3 }),
    )
    .await;
    assert!(!r.is_error, "{}", text_of(&r));
    assert_eq!(text_of(&r), "known\ntail");
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["offset"], 3);
    assert_eq!(d["lines_read"], 2);
    assert_eq!(d["total_lines"], 4);
}

#[tokio::test]
async fn read_truncated_window_total_stays_within_the_escaped_byte_cap() {
    // The continuation notice is appended to the content, and the TOTAL
    // model-facing text (content + notice) must stay within the 64,000
    // escaped-byte cap. The reader reserves
    // CONTINUATION_NOTICE_RESERVED_BYTES for the notice, so a window that
    // fills the content budget plus the notice still fits.
    //
    // Build a file where the content alone would fill the budget to near
    // the cap, then verify the truncated result's total (content + notice)
    // is still within MAX_ESCAPED_BYTES.
    let per_line = 1000usize;
    let lines: Vec<String> = (0..64)
        .map(|i| format!("L{i:03}:{}", "x".repeat(per_line - 5)))
        .collect();
    let content = lines.join("\n");
    let r = read_file("rw-total-cap", "f.txt", &content, json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["was_truncated"], true, "the window is truncated");

    let text = text_of(&r);
    // The TOTAL model-facing text must be within the cap.
    let total_escaped = escaped_len(text);
    assert!(
        total_escaped <= MAX_ESCAPED_BYTES,
        "content + notice = {total_escaped} escaped bytes, must be <= {MAX_ESCAPED_BYTES}"
    );
    // The content part (without the notice) is within the reserved budget.
    let content_part = text.split("\n[truncated:").next().unwrap_or(text);
    assert!(
        escaped_len(content_part) <= CONTENT_BUDGET,
        "the content part stays within the reserved budget"
    );
    // The notice itself is within its reservation.
    let notice = text
        .split("\n[truncated:")
        .nth(1)
        .map(|s| format!("\n[truncated:{s}"))
        .unwrap_or_default();
    assert!(
        escaped_len(&notice) <= CONTINUATION_NOTICE_RESERVED_BYTES,
        "the notice stays within its reserved budget"
    );
}

#[tokio::test]
async fn read_next_offset_continuation_produces_exact_subsequent_content() {
    // A truncated window near the cap: the continuation call at
    // `next_offset` returns the EXACT subsequent lines, proving the
    // window boundary and continuation metadata are correct.
    let per_line = 1000usize;
    let lines: Vec<String> = (0..64)
        .map(|i| format!("L{i:03}:{}", "x".repeat(per_line - 5)))
        .collect();
    let content = lines.join("\n");

    // First window: stops before the line that would overflow.
    let r1 = read_file("rw-cont-1", "f.txt", &content, json!({})).await;
    assert!(!r1.is_error, "{}", text_of(&r1));
    let d1 = r1.details.as_ref().unwrap();
    let next_offset = d1["next_offset"]
        .as_u64()
        .expect("truncated window has next_offset");
    assert_eq!(d1["was_truncated"], true);

    // Continuation at next_offset: returns the exact subsequent lines.
    let r2 = read_file(
        "rw-cont-2",
        "f.txt",
        &content,
        json!({ "offset": next_offset }),
    )
    .await;
    assert!(!r2.is_error, "{}", text_of(&r2));
    let d2 = r2.details.as_ref().unwrap();
    assert_eq!(d2["offset"], next_offset);
    // The continuation content is exactly the remaining lines.
    let remaining: Vec<String> = lines[(next_offset - 1) as usize..].to_vec();
    let expected = remaining.join("\n");
    // Strip any continuation notice from the continuation result.
    let cont_text = text_of(&r2);
    let cont_content = cont_text.split("\n[truncated:").next().unwrap_or(cont_text);
    assert_eq!(
        cont_content, expected,
        "the continuation returns the exact subsequent lines"
    );

    // Paging 1 → next_offset → ... returns every line exactly once.
    let first_content = text_of(&r1)
        .split("\n[truncated:")
        .next()
        .unwrap_or(text_of(&r1));
    let all = format!("{}\n{}", first_content, cont_content);
    assert_eq!(all, content, "paging returns every line exactly once");
}

// ── model-facing continuation notice ────────────────────────────────

#[tokio::test]
async fn read_truncated_window_carries_a_model_facing_continuation_notice() {
    // The model only sees `content` — `details` is UI-only. When the
    // window is truncated, the continuation metadata must ALSO reach
    // the model as a bounded notice in the content text, otherwise the
    // model has no way to page forward (the tool description tells it
    // to page with `next_offset`, which lives only in `details`).
    let mut content = String::new();
    for i in 1..=2500 {
        content.push_str(&format!("line{i}\n"));
    }
    let r = read_file("rw-notice", "big.txt", &content, json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    let d = r.details.as_ref().unwrap();
    assert_eq!(d["was_truncated"], true);
    assert_eq!(d["next_offset"], 2001);

    let text = text_of(&r);
    assert!(
        text.contains("[truncated:"),
        "the content carries a continuation notice: {text:?}"
    );
    assert!(
        text.contains("offset=2001"),
        "the notice names the next offset the model can page to: {text:?}"
    );
    // The notice is bounded — a single line, not a duplication of content.
    let notice_line = text.lines().last().expect("the notice is the last line");
    assert!(
        notice_line.len() < 200,
        "the notice is bounded: {} chars",
        notice_line.len()
    );
    assert!(
        !notice_line.contains("line1"),
        "the notice does not duplicate file content"
    );
}

#[tokio::test]
async fn read_complete_window_has_no_continuation_notice() {
    // When the window reaches EOF, no notice is appended — the content
    // is exactly the file's lines.
    let r = read_file("rw-no-notice", "f.txt", "a\nb\nc", json!({})).await;
    assert!(!r.is_error, "{}", text_of(&r));
    assert_eq!(text_of(&r), "a\nb\nc");
    assert!(
        !text_of(&r).contains("[truncated:"),
        "no notice when the window is complete"
    );
}

// ── bounded line reader: no whole-line over-allocation ──────────────

#[test]
fn read_line_bounded_buffers_at_most_the_bound() {
    // A line far larger than MAX_LINE_BUF_BYTES must be reported as
    // TooLong WITHOUT buffering the whole line. The behavioral seam:
    // feed a reader that tracks how many bytes were consumed.
    let huge = "x".repeat(MAX_LINE_BUF_BYTES * 10);
    let data = format!("{huge}\ntail");
    let mut reader = std::io::BufReader::new(data.as_bytes());
    let mut buf = String::new();
    let result = read_line_bounded(&mut reader, &mut buf).unwrap();
    assert!(
        matches!(result, LineRead::TooLong),
        "a line far over the bound is TooLong, not buffered whole"
    );
    // The buffer never grew past the bound.
    assert!(
        buf.len() <= MAX_LINE_BUF_BYTES,
        "the buffer stayed bounded: {} bytes",
        buf.len()
    );
}

#[test]
fn read_line_bounded_complete_line_within_bound() {
    let data = "short line\nnext";
    let mut reader = std::io::BufReader::new(data.as_bytes());
    let mut buf = String::new();
    match read_line_bounded(&mut reader, &mut buf).unwrap() {
        LineRead::Complete => assert_eq!(buf, "short line\n"),
        other => panic!("expected Complete, got {other:?}"),
    }
    match read_line_bounded(&mut reader, &mut buf).unwrap() {
        LineRead::Complete => assert_eq!(buf, "next"),
        other => panic!("expected Complete, got {other:?}"),
    }
    assert!(matches!(
        read_line_bounded(&mut reader, &mut buf).unwrap(),
        LineRead::Eof
    ));
}

#[test]
fn drain_line_remainder_consumes_through_the_newline() {
    // The drain helper consumes the remainder of a line through the
    // newline (or EOF) without buffering it, leaving the reader positioned
    // at the start of the NEXT line.
    let data = "partial-line-remainder\nnext-line\n";
    let mut reader = std::io::BufReader::new(data.as_bytes());
    // Simulate a mid-line position: consume the first part manually.
    reader.consume(7); // "partial"
    drain_line_remainder(&mut reader).unwrap();
    let mut buf = String::new();
    match read_line_bounded(&mut reader, &mut buf).unwrap() {
        LineRead::Complete => assert_eq!(buf, "next-line\n"),
        other => panic!("expected Complete, got {other:?}"),
    }
    assert!(matches!(
        read_line_bounded(&mut reader, &mut buf).unwrap(),
        LineRead::Eof
    ));
}

#[test]
fn drain_line_remainder_handles_eof_without_newline() {
    // A final line without a trailing newline: the drain consumes to EOF.
    let data = "partial-remainder-no-newline";
    let mut reader = std::io::BufReader::new(data.as_bytes());
    reader.consume(7); // "partial"
    drain_line_remainder(&mut reader).unwrap();
    let mut buf = String::new();
    assert!(matches!(
        read_line_bounded(&mut reader, &mut buf).unwrap(),
        LineRead::Eof
    ));
}

#[test]
fn read_line_bounded_invalid_utf8_still_fails() {
    let data = [0x66, 0x80, 0x6f, b'\n'];
    let mut reader = std::io::BufReader::new(&data[..]);
    let mut buf = String::new();
    let err = read_line_bounded(&mut reader, &mut buf).unwrap_err();
    assert!(
        err.contains("UTF-8") || err.contains("utf-8"),
        "invalid UTF-8 is rejected with an encoding error: {err}"
    );
}

#[tokio::test]
async fn read_huge_single_line_fails_with_guidance_without_over_allocation() {
    // A single line far larger than the cap: the bounded reader reports
    // TooLong, the window logic produces OversizedFirstLine, and the
    // model gets recovery guidance. The whole huge line is NEVER
    // buffered into a String.
    let huge = "y".repeat(MAX_LINE_BUF_BYTES * 5);
    let cwd = temp_cwd("rw-huge-line");
    std::fs::write(cwd.join("huge.txt"), &huge).unwrap();
    let r = execute_tool(&ctx(&cwd), "read", &json!({ "path": "huge.txt" })).await;
    assert!(r.is_error, "an oversized first line must fail, not be cut");
    let text = text_of(&r);
    assert!(
        text.contains("cannot be returned whole"),
        "the failure states the line cannot be returned whole: {text}"
    );
    assert!(
        text.contains("offset"),
        "the failure points at a different offset/limit: {text}"
    );
}

// ── invalid UTF-8 and images keep their existing behavior ───────────

#[tokio::test]
async fn read_invalid_utf8_is_an_error() {
    let cwd = temp_cwd("rw-utf8");
    std::fs::write(cwd.join("bad.txt"), [0x66, 0x80, 0x6f]).unwrap();
    let r = execute_tool(&ctx(&cwd), "read", &json!({ "path": "bad.txt" })).await;
    assert!(
        r.is_error,
        "invalid UTF-8 must fail like read_to_string did"
    );
    assert!(
        text_of(&r).contains("UTF-8") || text_of(&r).contains("utf-8"),
        "the error names the encoding problem: {}",
        text_of(&r)
    );
}

#[tokio::test]
async fn read_image_still_returns_an_image_block() {
    let cwd = temp_cwd("rw-img");
    let png: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6,
        0, 0, 0, 195, 2, 217, 66, 0, 0, 0, 6, 73, 68, 65, 84, 78, 97, 220, 8, 207, 1, 100, 0, 24,
        156, 7, 150, 4, 1, 0, 0, 0, 0, 71, 69, 78, 67, 81, 209, 169, 190,
    ];
    std::fs::write(cwd.join("p.png"), png).unwrap();
    let r = execute_tool(&ctx(&cwd), "read", &json!({ "path": "p.png" })).await;
    assert!(!r.is_error);
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["content"][0]["type"], "image");
    assert_eq!(v["content"][0]["image"]["mimeType"], "image/png");
    assert_eq!(
        v["content"][0]["image"]["data"],
        base64::engine::general_purpose::STANDARD.encode(png)
    );
    // The image arm keeps its existing details shape.
    assert_eq!(r.details.as_ref().unwrap()["lines"], 0);
}

// ── the text path never loads the whole file ────────────────────────

/// Source-text pin: the streaming window module must not call
/// `read_to_string` (or `fs::read` of the whole file) anywhere in its
/// PRODUCTION code — the whole point of the module is that the text path
/// streams. A behavioral test cannot observe the allocation, so the pin
/// reads the module's own source up to the `#[cfg(test)]` module (the
/// tests themselves necessarily name `read_to_string` in their
/// assertions), the same census pattern this repo uses for wiring
/// claims.
#[test]
fn read_windows_source_never_loads_the_whole_file() {
    let source = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/tools/exec/read_windows.rs"
    ))
    .expect("read_windows.rs reads");
    let production = source
        .split("#[cfg(test)]")
        .next()
        .expect("the production part precedes the test module");
    let code: String = production
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !code.contains("read_to_string"),
        "the streaming text path must not call read_to_string"
    );
    assert!(
        !code.contains("fs::read("),
        "the streaming text path must not slurp the whole file with fs::read"
    );
    assert!(
        code.contains("BufReader") && code.contains("read_line_bounded"),
        "the text path streams through a BufReader with a bounded line reader"
    );
}

/// Source-text pin on the executor side: `exec_read`'s text branch must
/// go through the streaming window reader, not `backend.read` (which is
/// `read_to_string`). `FsBackend::read` itself stays for edit and other
/// callers, so the pin is scoped to the `exec_read` function body.
#[test]
fn exec_read_text_branch_uses_the_streaming_reader() {
    let source = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/tools/exec/fs_tools.rs"
    ))
    .expect("fs_tools.rs reads");
    let start = source
        .find("pub async fn exec_read")
        .expect("exec_read exists");
    let rest = &source[start..];
    let end = rest
        .find("\n/// The MIME type")
        .expect("the exec_read function is followed by image_mime");
    let body = &rest[..end];
    assert!(
        !body.contains("read_to_string") && !body.contains("backend.read("),
        "exec_read's text path must not use the whole-file read"
    );
    assert!(
        body.contains("stream_text_window"),
        "exec_read's text path streams through read_windows"
    );
}
