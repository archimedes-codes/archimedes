//! Bounded streaming text windows for the `read` tool (context-controls Task 3).
//!
//! `exec_read` used to load the WHOLE file through `FsBackend::read`
//! (`fs::read_to_string`) and slice lines out of the in-memory string. This
//! module replaces that text path with a STREAMING window reader: the file is
//! opened through the same validated `FsBackend` seam and consumed line by line
//! through a `BufReader` on a blocking thread, so a multi-gigabyte file is never
//! loaded whole before a 2,000-line window is cut from it.
//!
//! The window contract:
//!
//! * `offset` is ONE-BASED (the existing parameter shape is preserved; an
//!   omitted `limit` defaults to [`DEFAULT_WINDOW_LINES`] = 2,000 lines).
//! * The model-facing content is capped at [`MAX_ESCAPED_BYTES`] = 64,000
//!   JSON-ESCAPED bytes. The escaped length of the final candidate content is
//!   `serde_json::to_string(&content).len() - 2` — the surrounding quotes are
//!   excluded and the `\n` separators between the returned lines ARE counted
//!   (each separator escapes to the two characters `\\n`). The length is
//!   computed on the WHOLE candidate content, never as a sum of independently
//!   escaped lines, so a window that fits line-by-line but not cumulatively is
//!   stopped before the line that would overflow.
//! * A line is never cut, never has its suffix discarded, and the reader never
//!   advances past an unreturned line: when the next complete line would exceed
//!   the remaining byte budget the window stops BEFORE that line and
//!   `next_offset` names it (one-based), so the next call with
//!   `offset = next_offset` returns that very line.
//! * If the FIRST requested line alone exceeds the cap there is no preceding
//!   line to return, so the call fails with guidance to use a targeted `grep`
//!   or a different `offset`/`limit` instead of pretending the line can be
//!   resumed by offset.
//! * `total_lines` is `None` until EOF is actually known; the reader never
//!   scans the whole file merely to populate it. `next_offset` is `None` at
//!   EOF. `was_truncated` is true when the line count, the byte cap, or another
//!   limit prevented reaching EOF.
//!
//! Invalid UTF-8 fails the same way `fs::read_to_string` did (the bounded
//! line reader validates each complete line as UTF-8 and rejects non-UTF-8
//! bytes with the same `InvalidData`-style error text), and image handling
//! stays in `exec_read` untouched.
//!
//! Per-line allocation is BOUNDED: [`read_line_bounded`] buffers at most
//! [`MAX_LINE_BUF_BYTES`] raw bytes per line. A line whose raw length
//! exceeds [`MAX_ESCAPED_BYTES`] definitely has an escaped length above the
//! cap (JSON escaping only adds bytes), so buffering more cannot change the
//! window decision — the reader reports `TooLong` and the caller applies
//! the same oversized-line logic without ever allocating the whole line.

use std::io::BufRead;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::fs_backend::FsBackend;

/// The default line cap when `limit` is omitted (2,000 lines).
pub(crate) const DEFAULT_WINDOW_LINES: u64 = 2000;

/// The model-facing content cap, in JSON-escaped bytes (64,000).
pub(crate) const MAX_ESCAPED_BYTES: usize = 64_000;

/// A returned text window plus the continuation metadata the model needs to
/// page through the rest of the file without another whole-file load.
pub(crate) struct TextWindow {
    /// The returned lines joined with `\n` (the model-facing content).
    pub content: String,
    /// The one-based `offset` the window starts at.
    pub offset: u64,
    /// The number of lines RETURNED (`details.lines` keeps this meaning).
    pub lines_read: usize,
    /// The total line count of the file, `None` until EOF is known.
    pub total_lines: Option<u64>,
    /// The one-based next UNREAD line, `None` at EOF.
    pub next_offset: Option<u64>,
    /// True when a line count, byte cap, or other limit prevented EOF.
    pub was_truncated: bool,
}

/// Why a streaming window read did not produce a window.
pub(crate) enum WindowError {
    /// The read failed (I/O, invalid UTF-8, sandbox escape). The message is
    /// ready to prefix with `read: ` and return as a tool failure.
    Failed(String),
    /// The first requested line alone exceeds [`MAX_ESCAPED_BYTES`]: there is
    /// no preceding complete line to return, so the call fails with recovery
    /// guidance instead of cutting the line.
    OversizedFirstLine { line: u64 },
}

/// The JSON-escaped length of `content` as it appears inside a JSON string:
/// `serde_json::to_string(&content).len() - 2`, excluding the surrounding
/// quotes and INCLUDING the escaping of every character (so a `\n`
/// separator costs two bytes, a quote or backslash two, a control character
/// six as `\u00XX`, and a multi-byte UTF-8 scalar its escaped form).
pub(crate) fn escaped_len(content: &str) -> usize {
    // A `&str` always serializes, so the unwrap cannot fail.
    serde_json::to_string(content).unwrap().len() - 2
}

/// The `details` object for a text window: the existing `path` and `lines`
/// fields (with `lines` = the returned line count, unchanged in meaning) plus
/// the continuation metadata `offset`, `lines_read`, `total_lines`,
/// `next_offset`, and `was_truncated`.
pub(crate) fn window_details(path: &str, window: &TextWindow) -> Value {
    json!({
        "path": path,
        "lines": window.lines_read,
        "offset": window.offset,
        "lines_read": window.lines_read,
        "total_lines": window.total_lines,
        "next_offset": window.next_offset,
        "was_truncated": window.was_truncated,
    })
}

/// The guidance text for an oversized first requested line: the line cannot
/// be returned whole under the byte cap, and a line offset cannot resume it,
/// so the model is sent to targeted recovery.
///
/// The recovery path is TRUTHFUL: `grep` with a targeted pattern returns
/// whole matching lines — if the match line itself exceeds the cap, grep's
/// own saved-output receipt bounds it and the model recovers via the saved
/// file. A `grep` for a pattern that matches a SHORTER portion of the line
/// (or a different line) also works. There is no offset-based resume for a
/// single oversized line because offsets address whole lines only.
pub(crate) fn oversized_first_line_message(line: u64) -> String {
    format!(
        "read: line {line} exceeds the {MAX_ESCAPED_BYTES}-byte output cap and cannot be \
         returned whole. Recover it with a targeted `grep` (a pattern matching a shorter \
         portion of the line, or a different line), or read a different `offset`/`limit` \
         to reach smaller lines. A line offset cannot resume a single oversized line."
    )
}

/// Stream a bounded text window out of a validated file.
///
/// `backend` is the read-direction [`FsBackend`] (the same one `exec_read`
/// validated through); `resolved` is the canonical path `validate` returned.
/// The whole loop runs on the blocking thread pool (`spawn_blocking`), because
/// a line-at-a-time read of a large file must not stall a tokio worker.
///
/// `offset` is one-based (values below 1 are normalized to 1, matching the
/// old `offset.saturating_sub(1)` start). `limit`, when given, caps the
/// returned line count but remains under the same [`MAX_ESCAPED_BYTES`] byte
/// cap; when omitted it defaults to [`DEFAULT_WINDOW_LINES`].
pub(crate) async fn stream_text_window(
    backend: FsBackend,
    resolved: PathBuf,
    offset: u64,
    limit: Option<u64>,
) -> Result<TextWindow, WindowError> {
    match tokio::task::spawn_blocking(move || {
        read_window_blocking(&backend, &resolved, offset, limit)
    })
    .await
    {
        Ok(result) => result,
        Err(_) => Err(WindowError::Failed(
            "the file read failed (blocking task join error)".to_string(),
        )),
    }
}

/// The blocking half of [`stream_text_window`]: open the file through the
/// backend seam and consume it line by line with a `BufReader`.
fn read_window_blocking(
    backend: &FsBackend,
    resolved: &Path,
    offset: u64,
    limit: Option<u64>,
) -> Result<TextWindow, WindowError> {
    let file = backend
        .open_text(resolved)
        .map_err(|e| WindowError::Failed(format!("read: {e}")))?;
    let mut reader = std::io::BufReader::new(file);
    let offset = offset.max(1);
    let max_lines = limit.unwrap_or(DEFAULT_WINDOW_LINES);

    // Skip the lines before `offset`. Hitting EOF while skipping means the
    // offset is at or beyond the end of the file: EOF is KNOWN, so
    // `total_lines` is populated and there is nothing to return.
    //
    // A line that exceeds the raw buffer bound during the skip phase is
    // still just a skipped line — its content is never used, so `TooLong`
    // counts as consumed and skipping continues.
    let mut consumed: u64 = 0;
    let mut raw = String::new();
    while consumed < offset - 1 {
        match read_line_bounded(&mut reader, &mut raw).map_err(WindowError::Failed)? {
            LineRead::Eof => {
                return Ok(TextWindow {
                    content: String::new(),
                    offset,
                    lines_read: 0,
                    total_lines: Some(consumed),
                    next_offset: None,
                    was_truncated: false,
                });
            }
            LineRead::Complete | LineRead::TooLong => consumed += 1,
        }
    }

    let mut content = String::new();
    let mut lines_read: usize = 0;
    loop {
        // The line cap is reached: probe ONE more line to learn whether EOF
        // follows (then `total_lines` is known and the window is complete)
        // or another line exists (then the window is truncated and
        // `next_offset` names the first unreturned line). One probe line is
        // not a whole-file scan. A `TooLong` probe line means another line
        // exists — the window is truncated.
        if lines_read as u64 == max_lines {
            match read_line_bounded(&mut reader, &mut raw).map_err(WindowError::Failed)? {
                LineRead::Eof => {
                    return Ok(TextWindow {
                        content,
                        offset,
                        lines_read,
                        total_lines: Some(consumed),
                        next_offset: None,
                        was_truncated: false,
                    });
                }
                LineRead::Complete | LineRead::TooLong => {
                    return Ok(TextWindow {
                        content,
                        offset,
                        lines_read,
                        total_lines: None,
                        next_offset: Some(offset + lines_read as u64),
                        was_truncated: true,
                    });
                }
            }
        }

        match read_line_bounded(&mut reader, &mut raw).map_err(WindowError::Failed)? {
            LineRead::Eof => {
                // EOF reached before either limit: the window is complete.
                return Ok(TextWindow {
                    content,
                    offset,
                    lines_read,
                    total_lines: Some(consumed),
                    next_offset: None,
                    was_truncated: false,
                });
            }
            LineRead::TooLong => {
                // The raw line exceeds MAX_LINE_BUF_BYTES, so its escaped
                // length definitely exceeds MAX_ESCAPED_BYTES. Apply the
                // same oversized-line logic as the byte-cap path. (`consumed`
                // is not incremented here — every return path below ignores
                // it, so incrementing would be a dead store.)
                if lines_read == 0 {
                    // The first requested line alone overflows: there is no
                    // preceding line to return, and an offset cannot resume a
                    // line, so this is a failure with recovery guidance.
                    return Err(WindowError::OversizedFirstLine { line: offset });
                }
                // Stop BEFORE the over-budget line: it is returned in full by
                // the next call at `next_offset`; nothing is cut or discarded.
                return Ok(TextWindow {
                    content,
                    offset,
                    lines_read,
                    total_lines: None,
                    next_offset: Some(offset + lines_read as u64),
                    was_truncated: true,
                });
            }
            LineRead::Complete => {
                consumed += 1;
                let line = strip_line_ending(&raw);

                // The candidate content is the returned lines plus this one, joined
                // with `\n`; its escaped length is measured on the WHOLE string.
                // The separator decision keys off `lines_read`, NOT `content`
                // emptiness: a returned line can be EMPTY (a blank line in the
                // file), which leaves `content` empty after `lines_read = 1`. Using
                // `content.is_empty()` there would omit the required `\n` separator,
                // dropping the empty first line from the join and measuring the
                // candidate without the separator's escaped bytes — so a window could
                // be returned whose true escaped length exceeds the cap.
                let candidate = if lines_read == 0 {
                    line.to_string()
                } else {
                    let mut c = content.clone();
                    c.push('\n');
                    c.push_str(line);
                    c
                };
                if escaped_len(&candidate) > MAX_ESCAPED_BYTES {
                    if lines_read == 0 {
                        // The first requested line alone overflows: there is no
                        // preceding line to return, and an offset cannot resume a
                        // line, so this is a failure with recovery guidance.
                        return Err(WindowError::OversizedFirstLine { line: offset });
                    }
                    // Stop BEFORE the over-budget line: it is returned in full by
                    // the next call at `next_offset`; nothing is cut or discarded.
                    return Ok(TextWindow {
                        content,
                        offset,
                        lines_read,
                        total_lines: None,
                        next_offset: Some(offset + lines_read as u64),
                        was_truncated: true,
                    });
                }
                content = candidate;
                lines_read += 1;
            }
        }
    }
}

/// The maximum raw bytes buffered for a single line. A line whose RAW
/// length exceeds [`MAX_ESCAPED_BYTES`] definitely has an escaped length
/// above [`MAX_ESCAPED_BYTES`] too (JSON escaping only ADDS bytes — a
/// control character costs 6 escaped bytes per 1 raw byte, a quote 2 per
/// 1, etc.), so buffering more than `MAX_ESCAPED_BYTES + 1` raw bytes can
/// never change the window decision. This bounds the per-line allocation
/// regardless of how long the line actually is.
pub(crate) const MAX_LINE_BUF_BYTES: usize = MAX_ESCAPED_BYTES + 1;

/// The outcome of reading one line with a bounded buffer.
#[derive(Debug)]
pub(crate) enum LineRead {
    /// The complete line (including its line ending) fit within the bound.
    /// `buf` holds the line as a `String` (UTF-8 validated).
    Complete,
    /// The line's raw length exceeds [`MAX_LINE_BUF_BYTES`]: its escaped
    /// length definitely exceeds [`MAX_ESCAPED_BYTES`]. The reader may be
    /// left mid-line; the caller returns immediately and drops it.
    TooLong,
    /// No more data (EOF before any byte of a new line).
    Eof,
}

/// Read one line into `buf` with a BOUNDED buffer, preserving the
/// `fs::read_to_string` invalid-UTF-8 failure for lines that fit: a line
/// within [`MAX_LINE_BUF_BYTES`] is validated as UTF-8 and rejects
/// non-UTF-8 bytes with the same `InvalidData` error text `read_line`
/// into a `String` produced. A line that exceeds the bound is reported as
/// [`LineRead::TooLong`] WITHOUT buffering the rest — the caller has
/// already proven (raw length > escaped cap ⇒ escaped length > cap) that
/// the line cannot be returned whole.
fn read_line_bounded(reader: &mut impl BufRead, buf: &mut String) -> Result<LineRead, String> {
    buf.clear();
    // Read into a byte buffer first (bounded), then validate UTF-8 once
    // the complete line is known. This preserves the exact InvalidData
    // error that `read_line` into a `String` produces.
    let mut raw: Vec<u8> = Vec::with_capacity(1024);
    loop {
        // Copy the chunk bytes into `raw` INSIDE the fill_buf borrow scope,
        // then consume — `consume` needs its own mutable borrow which
        // conflicts with the borrow `fill_buf` returns.
        let line_done = {
            let available = reader.fill_buf().map_err(|e| format!("read: {e}"))?;
            if available.is_empty() {
                // EOF.
                if raw.is_empty() {
                    return Ok(LineRead::Eof);
                }
                // Final line without a trailing newline.
                break;
            }
            let (chunk, consumed) = match available.iter().position(|&b| b == b'\n') {
                Some(pos) => (&available[..=pos], pos + 1),
                None => (available, available.len()),
            };
            if raw.len() + chunk.len() > MAX_LINE_BUF_BYTES {
                // The line exceeds the raw bound: its escaped length definitely
                // exceeds the cap. Stop buffering; report TooLong. The caller
                // returns immediately and drops the reader, so we do not need
                // to consume the rest of the line.
                return Ok(LineRead::TooLong);
            }
            let line_done = chunk.last() == Some(&b'\n');
            raw.extend_from_slice(chunk);
            reader.consume(consumed);
            line_done
        };
        if line_done {
            break;
        }
    }
    // Validate UTF-8 on the complete line, preserving the exact error.
    match String::from_utf8(raw) {
        Ok(s) => {
            *buf = s;
            Ok(LineRead::Complete)
        }
        Err(e) => {
            // Match the `read_line`-into-`String` error: InvalidData with
            // "invalid utf-8 sequence" style text.
            let utf8_error = e.utf8_error();
            Err(format!(
                "read: stream did not contain valid UTF-8: {utf8_error}"
            ))
        }
    }
}

/// Strip the line ending the way `str::lines` does: a trailing `\n`, and a
/// trailing `\r` ONLY as part of a CRLF pair. A final standalone `\r` (no
/// `\n` after it) is CONTENT, not a line ending — `str::lines` preserves it,
/// and so must this: stripping it unconditionally would silently drop a
/// content byte the old `read_to_string` path kept.
fn strip_line_ending(raw: &str) -> &str {
    match raw.strip_suffix('\n') {
        Some(without_lf) => without_lf.strip_suffix('\r').unwrap_or(without_lf),
        None => raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::exec::execute_tool;
    use crate::tools::exec::tests::support::{ctx, temp_cwd, text_of};
    use base64::Engine;
    use serde_json::json;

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
        // Two lines that each fit cumulatively, then a line that would push
        // the cumulative escaped length over the cap (but fits on its own).
        let small1 = "s".repeat(30_000);
        let small2 = "t".repeat(30_000);
        let big = "x".repeat(40_000);
        let content = format!("{small1}\n{small2}\n{big}\ntail");
        // Sanity: the first two lines fit together, the big line alone fits.
        assert!(escaped_len(&format!("{small1}\n{small2}")) <= MAX_ESCAPED_BYTES);
        assert!(escaped_len(&big) <= MAX_ESCAPED_BYTES);
        // ...but adding the big line to them overflows.
        assert!(escaped_len(&format!("{small1}\n{small2}\n{big}")) > MAX_ESCAPED_BYTES);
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
        // The returned content (without the notice) stays within the cap.
        let content_part = text.split("\n[truncated:").next().unwrap_or(text);
        assert!(
            serde_json::to_string(content_part).unwrap().len() - 2 <= MAX_ESCAPED_BYTES,
            "the returned content stays within the escaped byte cap"
        );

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
        assert!(text.contains("grep"), "the failure points at grep: {text}");
        assert!(
            text.contains("offset"),
            "the failure points at a different offset/limit: {text}"
        );
        assert!(
            text.contains(&MAX_ESCAPED_BYTES.to_string()),
            "the failure names the cap: {text}"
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
        assert!(text_of(&r).contains("grep"));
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
        // 64 lines of 1,000 escaped bytes each: 64 lines need
        // 64*1000 + 63*2 = 64,126 escaped bytes — over the 64,000 cap —
        // while 63 lines need 63*1000 + 62*2 = 63,124 — under it. So the
        // window stops after exactly 63 lines, and the 64th is the one
        // that would overflow.
        let per_line = 1000usize; // escaped bytes per line
                                  // "L{i:03}:" is 5 ASCII chars; pad with x's to per_line total.
        let lines: Vec<String> = (0..64)
            .map(|i| format!("L{i:03}:{}", "x".repeat(per_line - 5)))
            .collect();
        // Sanity: each line escapes to exactly per_line bytes.
        assert_eq!(escaped_len(&lines[0]), per_line);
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
        // The content part (without the notice) stays within the cap.
        let content_part = text.split("\n[truncated:").next().unwrap_or(text);
        let escaped = escaped_len(content_part);
        assert!(escaped <= MAX_ESCAPED_BYTES);
        // Adding the next line (plus its separator) would exceed the cap —
        // this proves the separators were counted, not just the lines.
        let with_next = lines[..64].join("\n");
        assert!(escaped_len(&with_next) > MAX_ESCAPED_BYTES);
        // And without the separator cost the arithmetic would differ: the
        // 64 lines' own escaped bytes alone are 64,000 — exactly at the
        // cap — so only the 63 separators push it over.
        let lines_only: usize = lines.iter().map(|l| escaped_len(l)).sum();
        assert_eq!(lines_only, 64 * per_line);
        assert!(lines_only <= MAX_ESCAPED_BYTES);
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
        // File: an empty line 1, then a 63,996-byte line 2 (no trailing
        // newline). The correct two-line candidate "\n<line2>" escapes to
        // 2 + 63,996 = 63,998 — under the cap — so BOTH lines are returned,
        // joined with the separator, and EOF is known.
        let near_cap = "n".repeat(63_996);
        let content = format!("\n{near_cap}");
        assert!(escaped_len(&format!("\n{near_cap}")) <= MAX_ESCAPED_BYTES);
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
        // metadata names it. File: empty line 1, then a 63,999-byte line 2,
        // then a tail line. "\n" + line2 escapes to 2 + 63,999 = 64,001 —
        // one byte OVER the cap — while line2 alone is 63,999, under it.
        // The window must stop after the empty first line: next_offset = 2.
        let over_cap = "o".repeat(63_999);
        let content2 = format!("\n{over_cap}\ntail");
        assert!(escaped_len(&over_cap) <= MAX_ESCAPED_BYTES);
        assert!(escaped_len(&format!("\n{over_cap}")) > MAX_ESCAPED_BYTES);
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
        assert!(text.contains("grep"), "the failure points at grep: {text}");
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
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 6, 0, 0, 0, 195, 2, 217, 66, 0, 0, 0, 6, 73, 68, 65, 84, 78, 97, 220, 8, 207, 1,
            100, 0, 24, 156, 7, 150, 4, 1, 0, 0, 0, 0, 71, 69, 78, 67, 81, 209, 169, 190,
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
}
