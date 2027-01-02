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

/// Maximum bytes kept across a streaming preview `rawInput` payload so IPC
/// frames stay bounded even for very large file writes, multi-edit calls, or
/// nested objects. Exact line/byte counts are always computed over the full
/// decoded buffer before capping.
pub const MAX_PREVIEW_CHARS: usize = 24_576;

/// Shared preview byte ceiling for an entire extracted `rawInput` payload.
pub const MAX_PREVIEW_BYTES: usize = MAX_PREVIEW_CHARS;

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

struct PreviewBudget {
    remaining: usize,
}

impl PreviewBudget {
    fn new(limit: usize) -> Self {
        Self { remaining: limit }
    }

    fn is_exhausted(&self) -> bool {
        self.remaining == 0
    }

    fn try_charge(&mut self, bytes: usize) -> bool {
        if self.remaining == 0 {
            return false;
        }
        self.remaining = self.remaining.saturating_sub(bytes);
        true
    }

    fn take_str(&mut self, s: &str) -> String {
        if self.remaining == 0 || s.is_empty() {
            return String::new();
        }
        if s.len() <= self.remaining {
            self.remaining -= s.len();
            return s.to_string();
        }
        let mut end = self.remaining;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        self.remaining -= end;
        s[..end].to_string()
    }

    fn cap_value(&mut self, value: Value) -> Value {
        match value {
            Value::String(s) => Value::String(self.take_str(&s)),
            Value::Array(items) => {
                let mut out = Vec::new();
                for item in items {
                    if !self.try_charge(2) {
                        break;
                    }
                    out.push(self.cap_value(item));
                }
                Value::Array(out)
            }
            Value::Object(map) => {
                let mut out = serde_json::Map::new();
                for (k, v) in map {
                    if !self.try_charge(k.len().saturating_add(4)) {
                        break;
                    }
                    let capped = self.cap_value(v);
                    out.insert(k, capped);
                }
                Value::Object(out)
            }
            other => {
                let cost = match &other {
                    Value::Null => 4,
                    Value::Bool(_) => 5,
                    Value::Number(n) => n.to_string().len(),
                    _ => 0,
                };
                self.remaining = self.remaining.saturating_sub(cost);
                other
            }
        }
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
        budget: &mut PreviewBudget,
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
                        if budget.try_charge(key.len().saturating_add(4)) {
                            let preview = budget.take_str(&decoded);
                            map.insert(key, Value::String(preview));
                        }
                    }
                    if !closed {
                        return (map, false);
                    }
                }
                '[' if allow_arrays => {
                    let (arr, closed) = self.parse_array(&key, metrics, budget);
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
                    if !budget.is_exhausted() {
                        if let Ok(v) = serde_json::from_str::<Value>(&self.src[start..self.pos]) {
                            if budget.try_charge(key.len().saturating_add(4)) {
                                map.insert(key, budget.cap_value(v));
                            }
                        }
                    }
                }
                _ => {
                    let Some(val) = self.parse_terminated_scalar() else {
                        return (map, false);
                    };
                    if budget.try_charge(key.len().saturating_add(4)) {
                        map.insert(key, budget.cap_value(val));
                    }
                }
            }
        }
    }

    fn parse_array(
        &mut self,
        parent_key: &str,
        metrics: &mut LineMetrics,
        budget: &mut PreviewBudget,
    ) -> (Vec<Value>, bool) {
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
                    let (obj, closed) = self.parse_object(false, is_edits, metrics, budget);
                    if !obj.is_empty() || (closed && budget.try_charge(2)) {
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
                        if budget.try_charge(2) {
                            items.push(Value::String(budget.take_str(&s)));
                        }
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
                    if budget.try_charge(2) {
                        items.push(budget.cap_value(val));
                    }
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
    let mut budget = PreviewBudget::new(MAX_PREVIEW_BYTES);
    let (map, _) = scanner.parse_object(true, false, &mut metrics, &mut budget);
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
/// - Incomplete JSON checks time and byte throttle limits BEFORE scanning so
///   throttled chunks on large payloads stay O(1) without reparsing `acc`.
pub fn toolcall_delta_frames(
    id: &str,
    acc: &str,
    gates: &mut HashMap<String, StreamEmitGate>,
    now_ms: i64,
) -> Vec<Value> {
    if matches!(acc.trim_end().as_bytes().last(), Some(b'}' | b']')) {
        if let Ok(v) = serde_json::from_str::<Value>(acc) {
            gates.remove(id);
            return vec![json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": id,
                "rawInput": v,
            })];
        }
    }
    if let Some(prev) = gates.get(id) {
        let elapsed = now_ms.saturating_sub(prev.last_emitted_at_ms);
        let byte_delta = acc.len().saturating_sub(prev.last_emitted_bytes);
        if elapsed < STREAM_THROTTLE_MS && byte_delta < STREAM_BYTE_STEP {
            return Vec::new();
        }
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
