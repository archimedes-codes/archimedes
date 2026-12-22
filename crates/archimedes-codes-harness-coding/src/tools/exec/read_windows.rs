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

/// The worst-case escaped-byte size of the model-facing continuation
/// notice. The notice is appended to the content when the window is
/// truncated, and the TOTAL model-facing text (content + notice) must stay
/// within [`MAX_ESCAPED_BYTES`]. The notice names the next offset, which is
/// at most 20 decimal digits for a `u64`, plus fixed wrapper text — so a
/// 128-byte reservation covers every possible offset value with generous
/// margin.
pub(crate) const CONTINUATION_NOTICE_RESERVED_BYTES: usize = 128;

/// The effective content budget used by the reader: [`MAX_ESCAPED_BYTES`]
/// minus the space reserved for the continuation notice. The reader stops
/// before a line that would exceed this budget. When the window is
/// truncated, the notice (at most [`CONTINUATION_NOTICE_RESERVED_BYTES`]
/// escaped bytes) is appended, keeping the total within
/// [`MAX_ESCAPED_BYTES`]. When the window reaches EOF, no notice is
/// appended and the content is still within the budget (hence within the
/// cap).
pub(crate) const CONTENT_BUDGET: usize = MAX_ESCAPED_BYTES - CONTINUATION_NOTICE_RESERVED_BYTES;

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
/// The recovery path is HONEST about the limitation: a single oversized line
/// cannot be returned whole by the line-oriented `read` or `grep` tools,
/// because both return whole lines and the line exceeds the cap. There is
/// no offset-based or partial-line resume. The model is directed to the
/// saved-output path: if the oversized line came from a large tool output
/// that was saved, the saved file holds the full bytes and targeted recovery
/// can be done against that file with `grep`/`read` on OTHER lines. For a
/// line that is oversized in the file itself, the model must accept that it
/// cannot be retrieved whole through the line-oriented tools.
pub(crate) fn oversized_first_line_message(line: u64) -> String {
    format!(
        "read: line {line} exceeds the {MAX_ESCAPED_BYTES}-byte output cap and cannot be \
         returned whole by the line-oriented `read` or `grep` tools — a single oversized \
         line cannot be retrieved whole. A line offset cannot resume a single oversized \
         line. If this line came from a large saved tool output, recover it from the saved \
         file path named in the receipt; otherwise read a different `offset`/`limit` to \
         reach smaller lines."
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
    // counts as consumed and skipping continues. The reader is left MID-LINE
    // by `read_line_bounded`, so the remainder of that skipped line is
    // DRAINED (through the newline or EOF, in fixed chunks) before the
    // next read — otherwise the offset-skip loop would count the partial
    // line as consumed and then read the line's TAIL as the next line,
    // corrupting both the line numbering and the subsequent content.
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
            LineRead::Complete => consumed += 1,
            LineRead::TooLong => {
                drain_line_remainder(&mut reader).map_err(WindowError::Failed)?;
                consumed += 1;
            }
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
                if escaped_len(&candidate) > CONTENT_BUDGET {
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
    /// length definitely exceeds [`MAX_ESCAPED_BYTES`]. The reader is left
    /// positioned MID-LINE; the window-phase callers return immediately and
    /// drop it, while the offset-skip loop drains the remainder with
    /// [`drain_line_remainder`] before counting the line as consumed.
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
pub(crate) fn read_line_bounded(
    reader: &mut impl BufRead,
    buf: &mut String,
) -> Result<LineRead, String> {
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

/// Drain the remainder of the current line through the next newline (or
/// EOF), in fixed-size chunks, WITHOUT buffering it.
///
/// `read_line_bounded` reports `TooLong` when a line exceeds
/// [`MAX_LINE_BUF_BYTES`] and leaves the reader positioned MID-LINE (the
/// bytes up to that point have been consumed, the rest have not). The
/// window-phase callers return immediately and drop the reader, so the
/// mid-line position does not matter there — but the OFFSET-SKIP loop
/// continues reading after a `TooLong` line, so it must first drain the
/// skipped line's remainder. Without the drain, the next
/// `read_line_bounded` call would read the line's TAIL as if it were a
/// fresh line, corrupting both the line numbering (`consumed`) and the
/// subsequent content.
///
/// The drain uses `fill_buf`/`consume` and allocates nothing proportional
/// to the line length — it is safe for a multi-gigabyte single-line file.
pub(crate) fn drain_line_remainder(reader: &mut impl BufRead) -> Result<(), String> {
    loop {
        let (consumed, found_newline) = {
            let available = reader.fill_buf().map_err(|e| format!("read: {e}"))?;
            if available.is_empty() {
                // EOF: the line ended without a trailing newline.
                return Ok(());
            }
            match available.iter().position(|&b| b == b'\n') {
                Some(pos) => (pos + 1, true),
                None => (available.len(), false),
            }
        };
        reader.consume(consumed);
        if found_newline {
            return Ok(());
        }
    }
}

/// Strip the line ending the way `str::lines` does: a trailing `\n`, and a
/// trailing `\r` ONLY as part of a CRLF pair. A final standalone `\r` (no
/// `\n` after it) is CONTENT, not a line ending — `str::lines` preserves it,
/// and so must this: stripping it unconditionally would silently drop a
/// content byte the old `read_to_string` path kept.
pub(crate) fn strip_line_ending(raw: &str) -> &str {
    match raw.strip_suffix('\n') {
        Some(without_lf) => without_lf.strip_suffix('\r').unwrap_or(without_lf),
        None => raw,
    }
}
