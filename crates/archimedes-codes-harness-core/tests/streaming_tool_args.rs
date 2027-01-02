use std::collections::HashMap;
use std::sync::Mutex as StdMutex;

use archimedes_codes_harness_core::events::RpcEvent;
use archimedes_codes_harness_core::normalize::{
    compute_display_rows, normalize, ThoughtState, TurnState,
};
use archimedes_codes_harness_core::streaming_tool_args::{
    extract_streaming_args, toolcall_delta_frames, BYTE_FALLBACK_THRESHOLD, MAX_PREVIEW_BYTES,
    MAX_PREVIEW_CHARS, STREAM_BYTE_STEP, STREAM_THROTTLE_MS,
};
use serde_json::{json, Value};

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
    let single =
        extract_streaming_args(r#"{"path":"src/a.rs","old_text":"a\nb","new_text":"x\ny\nz\nw"#)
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
    let read_half_num = extract_streaming_args(r#"{"path":"a.rs","offset":10,"limit":2"#).unwrap();
    assert_eq!(read_half_num.raw_input["offset"], json!(10));
    assert!(read_half_num.raw_input.get("limit").is_none());

    let ask = extract_streaming_args(r#"{"questions":[{"question":"Which option?"#).unwrap();
    assert_eq!(
        ask.raw_input["questions"][0]["question"],
        json!("Which option?")
    );

    let mcp =
        extract_streaming_args(r#"{"server":"archimedes","tool":"list_board","args":{"#).unwrap();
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
fn multi_edit_and_nested_objects_share_one_preview_byte_budget() {
    // 60 edits * ~2 KiB each = ~120 KiB total; preview must stay bounded by the
    // shared budget while line metrics still reflect all 60 edits.
    let mut raw = String::from(r#"{"path":"big.rs","edits":["#);
    let chunk = "x".repeat(1_000);
    let num_edits = 60usize;
    for i in 0..num_edits {
        if i > 0 {
            raw.push(',');
        }
        raw.push_str(&format!(
            r#"{{"old_text":"{}\nold","new_text":"{}\nnew1\nnew2"}}"#,
            chunk, chunk
        ));
    }
    let extracted = extract_streaming_args(&raw).unwrap();
    assert_eq!(extracted.removed_lines, Some(num_edits * 2));
    assert_eq!(extracted.added_lines, Some(num_edits * 3));
    let serialized = serde_json::to_string(&extracted.raw_input).unwrap();
    assert!(
        serialized.len() <= MAX_PREVIEW_BYTES + 2_048,
        "multi-edit preview exceeded shared ceiling: {} bytes",
        serialized.len()
    );

    // Closed nested object must also respect the shared preview ceiling.
    let huge_nested = format!(
        r#"{{"server":"archimedes","tool":"big","args":{{"blob":"{}","extra":"{}"}},"tail":"ok""#,
        "a".repeat(MAX_PREVIEW_BYTES * 2),
        "b".repeat(MAX_PREVIEW_BYTES)
    );
    let nested_extracted = extract_streaming_args(&huge_nested).unwrap();
    let nested_serialized = serde_json::to_string(&nested_extracted.raw_input).unwrap();
    assert!(
        nested_serialized.len() <= MAX_PREVIEW_BYTES + 2_048,
        "nested object preview exceeded shared ceiling: {} bytes",
        nested_serialized.len()
    );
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

    // Tiny delta 10ms later -> throttled before extraction.
    let f2 = toolcall_delta_frames("tc1", r#"{"path":"a.ts","content":"ab"#, &mut gates, 1_020);
    assert!(f2.is_empty());

    // Byte-step jump inside the time window -> emits immediately.
    let big_body = format!(
        r#"{{"path":"a.ts","content":"a{}"#,
        "z".repeat(STREAM_BYTE_STEP)
    );
    let f_step = toolcall_delta_frames("tc1", &big_body, &mut gates, 1_025);
    assert_eq!(f_step.len(), 1);

    // Delta after throttle window -> emits updated line count.
    let f3 = toolcall_delta_frames(
        "tc1",
        r#"{"path":"a.ts","content":"ab\ncd"#,
        &mut gates,
        1_025 + STREAM_THROTTLE_MS,
    );
    assert_eq!(f3.len(), 1);
    assert_eq!(f3[0]["streamingArgs"]["lines"], json!(2));

    // Complete JSON -> emits canonical non-streaming frame (no streamingArgs) and clears gate
    // even inside the throttle window.
    let f4 = toolcall_delta_frames(
        "tc1",
        r#"{"path":"a.ts","content":"ab\ncd"}"#,
        &mut gates,
        1_025 + STREAM_THROTTLE_MS + 5,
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
