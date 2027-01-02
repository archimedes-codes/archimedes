//! Incremental partial-JSON extraction and throttling for streaming tool-call
//! arguments (`toolcall_delta` frames).
//!
//! While the model is still streaming a tool call's JSON arguments, `serde_json`
//! cannot parse the incomplete buffer. This module scans the partial JSON object
//! linearly so the UI can show live progress (file paths once closed, streaming
//! line counts, live `+A -R` edit counts, streaming commands/scripts, and byte
//! fallbacks for unknown tools) without persisting intermediate frames to SQLite.

use std::collections::HashMap;

use serde_json::{json, Value};

/// Maximum characters kept in a streaming preview string field so IPC frames
/// stay bounded even for very large file writes. Exact line/byte counts are
/// always computed over the full decoded buffer before capping.
pub const MAX_PREVIEW_CHARS: usize = 24_576;

/// Minimum accumulated JSON byte length before an unknown/empty-preview tool
/// emits a byte-count progress frame (keeps short incomplete fragments like
/// `{"cmd":` silent, matching Finding 8).
pub const BYTE_FALLBACK_THRESHOLD: usize = 200;

/// Minimum interval (ms) between throttled progress frames when no new
/// structural milestone (e.g. a new top-level key) arrived.
pub const STREAM_THROTTLE_MS: i64 = 60;

/// Minimum accumulated byte delta that allows a progress frame through even
/// within `STREAM_THROTTLE_MS` (keeps tests deterministic and large bursts
/// responsive).
pub const STREAM_BYTE_STEP: usize = 512;

/// Extracted partial arguments and exact streaming metrics from an incomplete
/// JSON object buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedStreamingArgs {
    pub raw_input: Value,
    pub bytes: usize,
    pub lines: Option<usize>,
    pub added_lines: Option<usize>,
    pub removed_lines: Option<usize>,
}

/// Per-tool-call throttle state held in `TurnState`.
#[derive(Debug, Default, Clone)]
pub struct StreamEmitGate {
    pub last_emitted_at_ms: i64,
    pub last_emitted_bytes: usize,
    pub last_key_count: usize,
    pub last_lines: Option<usize>,
}

fn is_streaming_text_key(key: &str) -> bool {
    matches!(
        key,
        "content"
            | "old_text"
            | "new_text"
            | "oldText"
            | "newText"
            | "code"
            | "command"
            | "query"
            | "pattern"
            | "url"
            | "task"
            | "Prompt"
            | "body"
            | "text"
            | "message"
            | "Message"
            | "title"
            | "question"
            | "find_text"
            | "findText"
            | "search"
    )
}

fn count_lines(s: &str) -> usize {
    if s.is_empty() {
        0
    } else {
        s.bytes().filter(|&b| b == b'\n').count() + 1
    }
}

fn cap_preview(s: &str, max_chars: usize) -> String {
    match s.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => s[..byte_idx].to_string(),
        None => s.to_string(),
    }
}

#[derive(Default)]
struct LineMetrics {
    content_lines: Option<usize>,
    code_lines: Option<usize>,
    command_lines: Option<usize>,
    added_lines: Option<usize>,
    removed_lines: Option<usize>,
}

impl LineMetrics {
    fn record_top_level(&mut self, key: &str, full: &str) {
        if full.is_empty() {
            return;
        }
        let n = count_lines(full);
        match key {
            "content" => self.content_lines = Some(n),
            "code" => self.code_lines = Some(n),
            "command" => self.command_lines = Some(n),
            "new_text" | "newText" => self.added_lines = Some(self.added_lines.unwrap_or(0) + n),
            "old_text" | "oldText" => {
                self.removed_lines = Some(self.removed_lines.unwrap_or(0) + n)
            }
            _ => {}
        }
    }

    fn record_edit_item(&mut self, key: &str, full: &str) {
        if full.is_empty() {
            return;
        }
        let n = count_lines(full);
        match key {
            "new_text" | "newText" => self.added_lines = Some(self.added_lines.unwrap_or(0) + n),
            "old_text" | "oldText" => {
                self.removed_lines = Some(self.removed_lines.unwrap_or(0) + n)
            }
            _ => {}
        }
    }

    fn primary_lines(&self) -> Option<usize> {
        self.content_lines
            .or(self.code_lines)
            .or(self.command_lines)
    }
}

struct Scanner<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> Scanner<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn next_char(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.peek() {
            if ch.is_ascii_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    /// Parse a JSON string starting at the opening `"`. Returns `(decoded, closed)`.
    fn parse_string(&mut self) -> Option<(String, bool)> {
        if self.peek() != Some('"') {
            return None;
        }
        self.next_char();
        let mut out = String::new();
        while let Some(ch) = self.next_char() {
            match ch {
                '"' => return Some((out, true)),
                '\\' => {
                    let Some(esc) = self.next_char() else {
                        return Some((out, false));
                    };
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000C}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let Some(code) = self.parse_hex4() else {
                                return Some((out, false));
                            };
                            if (0xD800..=0xDBFF).contains(&code) {
                                // High surrogate: look ahead for \uXXXX low surrogate.
                                let saved = self.pos;
                                if self.rest().starts_with("\\u") {
                                    self.pos += 2;
                                    if let Some(low) = self.parse_hex4() {
                                        if (0xDC00..=0xDFFF).contains(&low) {
                                            let cp = 0x10000
                                                + (((code as u32 - 0xD800) << 10)
                                                    | (low as u32 - 0xDC00));
                                            if let Some(c) = char::from_u32(cp) {
                                                out.push(c);
                                                continue;
                                            }
                                        }
                                    } else {
                                        self.pos = saved;
                                        return Some((out, false));
                                    }
                                }
                                self.pos = saved;
                                out.push('\u{FFFD}');
                            } else if let Some(c) = char::from_u32(code as u32) {
                                out.push(c);
                            } else {
                                out.push('\u{FFFD}');
                            }
                        }
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
        Some((out, false))
    }

    fn parse_hex4(&mut self) -> Option<u16> {
        let rest = self.rest();
        if rest.len() < 4 || !rest.is_char_boundary(4) {
            return None;
        }
        let hex = &rest[..4];
        let val = u16::from_str_radix(hex, 16).ok()?;
        self.pos += 4;
        Some(val)
    }

    /// Parse a scalar token (number / bool / null) only if terminated by a
    /// structural delimiter so partial tokens never flicker.
    fn parse_terminated_scalar(&mut self) -> Option<Value> {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if matches!(ch, ',' | '}' | ']') || ch.is_ascii_whitespace() {
                break;
            }
            self.pos += ch.len_utf8();
        }
        // Must have reached a delimiter (not EOF) to know the token is complete.
        self.peek()?;
        let token = &self.src[start..self.pos];
        serde_json::from_str::<Value>(token).ok()
    }

    /// Skip a balanced `{...}` or `[...]` container. Returns `true` if closed.
    fn skip_balanced(&mut self, open: char, close: char) -> bool {
        if self.peek() != Some(open) {
            return false;
        }
        self.next_char();
        let mut depth = 1usize;
        while let Some(ch) = self.peek() {
            if ch == '"' {
                let Some((_, closed)) = self.parse_string() else {
                    return false;
                };
                if !closed {
                    return false;
                }
                continue;
            }
            self.next_char();
            if ch == open {
                depth += 1;
            } else if ch == close {
                depth -= 1;
                if depth == 0 {
                    return true;
                }
            }
        }
        false
    }

    fn parse_object(
        &mut self,
        allow_arrays: bool,
        in_edits_array: bool,
        metrics: &mut LineMetrics,
    ) -> (serde_json::Map<String, Value>, bool) {
        let mut map = serde_json::Map::new();
        self.skip_ws();
        if self.peek() != Some('{') {
            return (map, false);
        }
        self.next_char();
        loop {
            self.skip_ws();
            match self.peek() {
                Some('}') => {
                    self.next_char();
                    return (map, true);
                }
                Some(',') => {
                    self.next_char();
                    continue;
                }
                Some('"') => {}
                _ => return (map, false),
            }
            let Some((key, key_closed)) = self.parse_string() else {
                return (map, false);
            };
            if !key_closed {
                return (map, false);
            }
            self.skip_ws();
            if self.peek() != Some(':') {
                return (map, false);
            }
            self.next_char();
            self.skip_ws();
            let Some(val_start) = self.peek() else {
                return (map, false);
            };
            match val_start {
                '"' => {
                    let Some((decoded, closed)) = self.parse_string() else {
                        return (map, false);
                    };
                    if closed || (is_streaming_text_key(&key) && !decoded.is_empty()) {
                        if in_edits_array {
                            metrics.record_edit_item(&key, &decoded);
                        } else if allow_arrays {
                            metrics.record_top_level(&key, &decoded);
                        }
                        map.insert(key, Value::String(cap_preview(&decoded, MAX_PREVIEW_CHARS)));
                    }
                    if !closed {
                        return (map, false);
                    }
                }
                '[' if allow_arrays => {
                    let (arr, closed) = self.parse_array(&key, metrics);
                    if !arr.is_empty() {
                        map.insert(key, Value::Array(arr));
                    }
                    if !closed {
                        return (map, false);
                    }
                }
                '[' => {
                    if !self.skip_balanced('[', ']') {
                        return (map, false);
                    }
                }
                '{' => {
                    let start = self.pos;
                    if !self.skip_balanced('{', '}') {
                        return (map, false);
                    }
                    if let Ok(v) = serde_json::from_str::<Value>(&self.src[start..self.pos]) {
                        map.insert(key, v);
                    }
                }
                _ => {
                    let Some(val) = self.parse_terminated_scalar() else {
                        return (map, false);
                    };
                    map.insert(key, val);
                }
            }
        }
    }

    fn parse_array(&mut self, parent_key: &str, metrics: &mut LineMetrics) -> (Vec<Value>, bool) {
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() != Some('[') {
            return (items, false);
        }
        self.next_char();
        let is_edits = parent_key == "edits";
        loop {
            self.skip_ws();
            match self.peek() {
                Some(']') => {
                    self.next_char();
                    return (items, true);
                }
                Some(',') => {
                    self.next_char();
                    continue;
                }
                Some('{') => {
                    let (obj, closed) = self.parse_object(false, is_edits, metrics);
                    if !obj.is_empty() || closed {
                        items.push(Value::Object(obj));
                    }
                    if !closed {
                        return (items, false);
                    }
                }
                Some('"') => {
                    let Some((s, closed)) = self.parse_string() else {
                        return (items, false);
                    };
                    if closed {
                        items.push(Value::String(cap_preview(&s, MAX_PREVIEW_CHARS)));
                    } else {
                        return (items, false);
                    }
                }
                Some('[') => {
                    if !self.skip_balanced('[', ']') {
                        return (items, false);
                    }
                }
                Some(_) => {
                    let Some(val) = self.parse_terminated_scalar() else {
                        return (items, false);
                    };
                    items.push(val);
                }
                None => return (items, false),
            }
        }
    }
}

/// Extract partial arguments and live line/byte stats from a streaming JSON
/// object fragment. Returns `None` if `raw` does not start with `{`.
pub fn extract_streaming_args(raw: &str) -> Option<ExtractedStreamingArgs> {
    let trimmed = raw.trim_start();
    if !trimmed.starts_with('{') {
        return None;
    }
    let mut scanner = Scanner::new(trimmed);
    let mut metrics = LineMetrics::default();
    let (map, _) = scanner.parse_object(true, false, &mut metrics);
    Some(ExtractedStreamingArgs {
        raw_input: Value::Object(map),
        bytes: raw.len(),
        lines: metrics.primary_lines(),
        added_lines: metrics.added_lines,
        removed_lines: metrics.removed_lines,
    })
}

/// Build outbound `session-update` frames for one `toolcall_delta` chunk after
/// `acc` has been appended.
///
/// - Complete JSON (`serde_json::from_str::<Value>(acc)` succeeds) emits the
///   canonical non-streaming `tool_call_update` frame and clears any throttle
///   gate for `id`.
/// - Incomplete JSON extracts partial fields + `streamingArgs` stats, throttled
///   per `id` via `gates`.
pub fn toolcall_delta_frames(
    id: &str,
    acc: &str,
    gates: &mut HashMap<String, StreamEmitGate>,
    now_ms: i64,
) -> Vec<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(acc) {
        gates.remove(id);
        return vec![json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": id,
            "rawInput": v,
        })];
    }
    let Some(extracted) = extract_streaming_args(acc) else {
        return Vec::new();
    };
    let key_count = extracted
        .raw_input
        .as_object()
        .map(|m| m.len())
        .unwrap_or(0);
    if key_count == 0 && extracted.bytes < BYTE_FALLBACK_THRESHOLD {
        return Vec::new();
    }
    let should_emit = match gates.get(id) {
        None => true,
        Some(prev) => {
            let keys_grew = key_count > prev.last_key_count;
            let elapsed = now_ms.saturating_sub(prev.last_emitted_at_ms);
            let byte_delta = extracted.bytes.saturating_sub(prev.last_emitted_bytes);
            keys_grew || elapsed >= STREAM_THROTTLE_MS || byte_delta >= STREAM_BYTE_STEP
        }
    };
    if !should_emit {
        return Vec::new();
    }
    gates.insert(
        id.to_string(),
        StreamEmitGate {
            last_emitted_at_ms: now_ms,
            last_emitted_bytes: extracted.bytes,
            last_key_count: key_count,
            last_lines: extracted.lines,
        },
    );
    vec![json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": id,
        "rawInput": extracted.raw_input,
        "streamingArgs": streaming_args_value(&extracted),
    })]
}

/// Handle one `toolcall_delta` `assistant_message_event` for `normalize.rs`.
pub fn handle_toolcall_delta(
    ev: &Value,
    toolcall_args: &mut HashMap<String, String>,
    announced_tool_calls: &std::collections::HashSet<String>,
    gates: &mut HashMap<String, StreamEmitGate>,
    now_ms: i64,
) -> Vec<Value> {
    let Some(id) = ev.get("id").and_then(Value::as_str) else {
        return Vec::new();
    };
    let delta = ev.get("delta").and_then(Value::as_str).unwrap_or_default();
    let acc = toolcall_args.entry(id.to_string()).or_default();
    acc.push_str(delta);
    if !announced_tool_calls.contains(id) {
        return Vec::new();
    }
    toolcall_delta_frames(id, acc, gates, now_ms)
}

/// Construct the `streamingArgs` payload object from extracted metrics.
pub fn streaming_args_value(extracted: &ExtractedStreamingArgs) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("bytes".to_string(), json!(extracted.bytes));
    if let Some(lines) = extracted.lines {
        obj.insert("lines".to_string(), json!(lines));
    }
    if let Some(added) = extracted.added_lines {
        obj.insert("addedLines".to_string(), json!(added));
    }
    if let Some(removed) = extracted.removed_lines {
        obj.insert("removedLines".to_string(), json!(removed));
    }
    Value::Object(obj)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_holds_half_typed_path_until_closed_then_streams_content_and_lines() {
        // Half-typed path: do not flicker a broken filename into FileChip.
        let half_path = extract_streaming_args(r#"{"path":"src/comp"#).unwrap();
        assert_eq!(half_path.raw_input, json!({}));
        assert_eq!(half_path.lines, None);

        // Closed path + streaming content with escaped newlines.
        let streaming =
            extract_streaming_args(r#"{"path":"src/foo.ts","content":"line 1\nline 2\nline 3"#)
                .unwrap();
        assert_eq!(streaming.raw_input["path"], json!("src/foo.ts"));
        assert_eq!(
            streaming.raw_input["content"],
            json!("line 1\nline 2\nline 3")
        );
        assert_eq!(streaming.lines, Some(3));
    }

    #[test]
    fn edit_single_and_multi_compute_live_added_and_removed_lines() {
        let single = extract_streaming_args(
            r#"{"path":"src/a.rs","old_text":"a\nb","new_text":"x\ny\nz\nw"#,
        )
        .unwrap();
        assert_eq!(single.raw_input["path"], json!("src/a.rs"));
        assert_eq!(single.removed_lines, Some(2));
        assert_eq!(single.added_lines, Some(4));

        let multi = extract_streaming_args(
            r#"{"path":"src/b.rs","edits":[{"oldText":"one\ntwo","newText":"1\n2\n3"},{"old_text":"old","new_text":"new1\nnew2"#,
        )
        .unwrap();
        assert_eq!(multi.raw_input["path"], json!("src/b.rs"));
        assert_eq!(multi.removed_lines, Some(3));
        assert_eq!(multi.added_lines, Some(5));
        assert_eq!(multi.raw_input["edits"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn bash_codemode_subagent_read_mcp_and_ask_extract_streaming_fields() {
        let bash = extract_streaming_args(r#"{"command":"cargo test\n--workspace"#).unwrap();
        assert_eq!(bash.raw_input["command"], json!("cargo test\n--workspace"));
        assert_eq!(bash.lines, Some(2));

        let codemode = extract_streaming_args(r#"{"code":"const x = 1;\nreturn x;"#).unwrap();
        assert_eq!(codemode.raw_input["code"], json!("const x = 1;\nreturn x;"));
        assert_eq!(codemode.lines, Some(2));

        let subagent = extract_streaming_args(
            r#"{"tasks":[{"agent":"researcher","task":"inspect streaming"},{"agent":"coder","task":"wire it"#,
        )
        .unwrap();
        assert_eq!(subagent.raw_input["tasks"].as_array().unwrap().len(), 2);

        // Numbers only emit once terminated by delimiter so `12` doesn't flicker before `120`.
        let read_half_num =
            extract_streaming_args(r#"{"path":"a.rs","offset":10,"limit":2"#).unwrap();
        assert_eq!(read_half_num.raw_input["offset"], json!(10));
        assert!(read_half_num.raw_input.get("limit").is_none());

        let ask = extract_streaming_args(r#"{"questions":[{"question":"Which option?"#).unwrap();
        assert_eq!(
            ask.raw_input["questions"][0]["question"],
            json!("Which option?")
        );

        let mcp = extract_streaming_args(r#"{"server":"archimedes","tool":"list_board","args":{"#)
            .unwrap();
        assert_eq!(mcp.raw_input["server"], json!("archimedes"));
        assert_eq!(mcp.raw_input["tool"], json!("list_board"));
    }

    #[test]
    fn truncated_escape_sequences_and_unicode_decode_safely() {
        // Ends right on a trailing backslash or incomplete \u00 — must not panic or fail.
        let trailing_bs = extract_streaming_args(r#"{"content":"hello \"world\" \"#).unwrap();
        assert_eq!(trailing_bs.raw_input["content"], json!("hello \"world\" "));

        let unicode = extract_streaming_args(r#"{"content":"arrow \u2192 ok\u21"#).unwrap();
        assert_eq!(unicode.raw_input["content"], json!("arrow → ok"));
    }

    #[test]
    fn large_content_caps_preview_while_preserving_exact_line_count() {
        let mut raw = String::from(r#"{"path":"big.txt","content":""#);
        let total_lines = 1_500;
        for i in 0..total_lines {
            if i > 0 {
                raw.push_str(r#"\n"#);
            }
            raw.push_str("012345678901234567890123456789");
        }
        let extracted = extract_streaming_args(&raw).unwrap();
        assert_eq!(extracted.lines, Some(total_lines));
        let preview = extracted.raw_input["content"].as_str().unwrap();
        assert!(preview.chars().count() <= MAX_PREVIEW_CHARS);
    }

    #[test]
    fn delta_frames_silent_for_short_empty_fragment_then_emit_and_throttle() {
        let mut gates = HashMap::new();

        // Short fragment with no extractable value stays silent (Finding 8).
        let f0 = toolcall_delta_frames("tc1", r#"{"cmd":"#, &mut gates, 1_000);
        assert!(f0.is_empty());

        // Path completes -> structural milestone emits immediately.
        let f1 = toolcall_delta_frames("tc1", r#"{"path":"a.ts","content":"a"#, &mut gates, 1_010);
        assert_eq!(f1.len(), 1);
        assert_eq!(f1[0]["rawInput"]["path"], json!("a.ts"));
        assert_eq!(f1[0]["streamingArgs"]["lines"], json!(1));

        // Tiny delta 10ms later -> throttled.
        let f2 = toolcall_delta_frames("tc1", r#"{"path":"a.ts","content":"ab"#, &mut gates, 1_020);
        assert!(f2.is_empty());

        // Delta after throttle window -> emits updated line count.
        let f3 = toolcall_delta_frames(
            "tc1",
            r#"{"path":"a.ts","content":"ab\ncd"#,
            &mut gates,
            1_080,
        );
        assert_eq!(f3.len(), 1);
        assert_eq!(f3[0]["streamingArgs"]["lines"], json!(2));

        // Complete JSON -> emits canonical non-streaming frame (no streamingArgs) and clears gate.
        let f4 = toolcall_delta_frames(
            "tc1",
            r#"{"path":"a.ts","content":"ab\ncd"}"#,
            &mut gates,
            1_085,
        );
        assert_eq!(f4.len(), 1);
        assert!(f4[0].get("streamingArgs").is_none());
        assert_eq!(
            f4[0]["rawInput"],
            json!({"path": "a.ts", "content": "ab\ncd"})
        );
        assert!(!gates.contains_key("tc1"));
    }

    #[test]
    fn unknown_tool_emits_byte_fallback_once_over_threshold() {
        let mut gates = HashMap::new();
        let big_unknown = format!(
            r#"{{"custom_blob":"{}"#,
            "x".repeat(BYTE_FALLBACK_THRESHOLD)
        );
        let frames = toolcall_delta_frames("tc2", &big_unknown, &mut gates, 2_000);
        assert_eq!(frames.len(), 1);
        assert!(
            frames[0]["streamingArgs"]["bytes"].as_u64().unwrap() >= BYTE_FALLBACK_THRESHOLD as u64
        );
    }

    #[test]
    fn normalize_emits_ephemeral_streaming_update_that_skips_display_persistence() {
        use crate::events::RpcEvent;
        use crate::normalize::{compute_display_rows, normalize, ThoughtState, TurnState};
        use std::sync::Mutex as StdMutex;

        let mut st = TurnState::stamped("t");
        let text_acc = StdMutex::new(HashMap::new());
        let tool_state = StdMutex::new(HashMap::new());
        let thought_state = StdMutex::new(ThoughtState::default());

        let start = normalize(
            &RpcEvent::message_update {
                usage: Value::Null,
                assistant_message_event: json!({
                    "type": "toolcall_start",
                    "contentIndex": 0,
                    "id": "tc-stream-1",
                    "toolName": "write",
                }),
            },
            &mut st,
        );
        assert_eq!(start.len(), 1);
        assert_eq!(start[0]["sessionUpdate"], json!("tool_call"));
        assert_eq!(
            compute_display_rows(&start[0], &text_acc, &tool_state, &thought_state).len(),
            1,
            "initial tool_call announce persists"
        );

        let delta = normalize(
            &RpcEvent::message_update {
                usage: Value::Null,
                assistant_message_event: json!({
                    "type": "toolcall_delta",
                    "contentIndex": 0,
                    "id": "tc-stream-1",
                    "delta": r#"{"path":"src/app.ts","content":"a\nb\nc"#,
                }),
            },
            &mut st,
        );
        assert_eq!(delta.len(), 1);
        assert_eq!(delta[0]["sessionUpdate"], json!("tool_call_update"));
        assert_eq!(delta[0]["rawInput"]["path"], json!("src/app.ts"));
        assert_eq!(delta[0]["streamingArgs"]["lines"], json!(3));
        assert!(
            compute_display_rows(&delta[0], &text_acc, &tool_state, &thought_state).is_empty(),
            "ephemeral streamingArgs frame must NOT write a DisplayRow to SQLite"
        );
    }
}
