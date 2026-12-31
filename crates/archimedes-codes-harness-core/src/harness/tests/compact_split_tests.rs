use super::*;

fn text_msg(t: &str) -> ChatMessage {
    ChatMessage {
        role: ChatRole::User,
        content: MessageContent::Text(t.to_string()),
        tool_call_id: None,
        tool_calls: None,
    }
}

#[test]
fn split_keeps_the_recent_tail() {
    let msgs = vec![
        text_msg("aaaaaaaaaa"),
        text_msg("bbbbbbbbbb"),
        text_msg("cccccccccc"),
    ];
    let (older, recent) = split_for_compaction(&msgs, 3);
    assert_eq!(older.len(), 2, "the older messages are summarized");
    assert_eq!(recent.len(), 1, "the recent tail is kept");
}

#[test]
fn split_keeps_at_least_the_last_message() {
    // A zero budget must not drop the latest user message (the
    // model would have no context at all).
    let msgs = vec![text_msg("a"), text_msg("b"), text_msg("c")];
    let (older, recent) = split_for_compaction(&msgs, 0);
    assert_eq!(older.len(), 2);
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].content, MessageContent::Text("c".to_string()));
}

#[test]
fn split_of_a_single_message_keeps_it() {
    let msgs = vec![text_msg("only")];
    let (older, recent) = split_for_compaction(&msgs, 5);
    assert!(older.is_empty());
    assert_eq!(recent.len(), 1);
}

/// (finding 5) The kept tail must NEVER start on a `tool` message:
/// with a tail of `[assistant(tool_calls), tool]`, the token budget
/// may land the boundary ON the `tool` message — the boundary must
/// snap back so the assistant `tool_calls` parent is kept with its
/// result (an orphaned `tool` message whose `tool_call_id` has no
/// assistant `tool_calls` parent 400s on conformant APIs).
#[test]
fn split_never_starts_the_kept_tail_on_a_tool_message() {
    let asst = ChatMessage {
        role: ChatRole::Assistant,
        content: MessageContent::Text(String::new()),
        tool_call_id: None,
        tool_calls: Some(vec![crate::harness::provider::ToolCall {
            id: "t1".to_string(),
            name: "bash".to_string(),
            arguments: serde_json::json!({ "command": "ls" }),
            defect: None,
        }]),
    };
    let tool = ChatMessage {
        role: ChatRole::Tool,
        content: MessageContent::Text("result".to_string()),
        tool_call_id: Some("t1".to_string()),
        tool_calls: None,
    };
    let msgs = vec![
        text_msg("a".repeat(40000).as_str()),
        text_msg("b".repeat(40000).as_str()),
        asst,
        tool,
    ];
    let (older, recent) = split_for_compaction(&msgs, 10);
    assert_eq!(older.len(), 2, "the older messages are summarized");
    assert_eq!(
        recent.len(),
        2,
        "the assistant `tool_calls` message is kept with its result"
    );
    assert!(
        matches!(recent[0].role, ChatRole::Assistant),
        "the kept tail starts on the assistant message, not an orphaned tool"
    );
    assert!(matches!(recent[1].role, ChatRole::Tool));
}

/// (ADR 0047) The recent END of the summarized range is what a summary
/// must not lose, so the trim drops from the OLD end.
#[test]
fn the_trim_keeps_the_newest_slice_that_fits() {
    // Each message: "m{i}" + 3 999 x's = 4 001 chars → 4 001/4 + 1 = 1_001.
    let msgs: Vec<ChatMessage> = (0..4)
        .map(|i| text_msg(&format!("m{i}{}", "x".repeat(3_999))))
        .collect();
    // 2_100 fits two (2_002) but not three (3_003).
    let (kept, dropped) = trim_for_summary_budget(&msgs, 2_100);
    assert_eq!(dropped, 2, "the two oldest are dropped");
    assert_eq!(kept.len(), 2, "the newest two are summarized");
    assert!(
        matches!(&kept[0].content, MessageContent::Text(t) if t.starts_with("m2")),
        "the slice starts at the newest end, got {:?}",
        kept[0].content
    );
}

/// The kept slice never STARTS on a `tool` result — the boundary snaps
/// FORWARD past it, and the snapped-past message still counts as dropped
/// (an orphaned `tool` message 400s on conformant APIs).
#[test]
fn the_trim_never_starts_the_kept_slice_on_a_tool_message() {
    let asst = ChatMessage {
        role: ChatRole::Assistant,
        content: MessageContent::Text(String::new()),
        tool_call_id: None,
        tool_calls: Some(vec![crate::harness::provider::ToolCall {
            id: "t1".to_string(),
            name: "bash".to_string(),
            arguments: serde_json::json!({ "command": "ls" }),
            defect: None,
        }]),
    };
    let tool = ChatMessage {
        role: ChatRole::Tool,
        content: MessageContent::Text("result".to_string()),
        tool_call_id: Some("t1".to_string()),
        tool_calls: None,
    };
    // Estimates: "oldest" 2, `asst` 21 (one tool_call = 20, + 1), `tool` 2,
    // "newest" 2. Budget 10 takes newest (2) + tool (4), stops at `asst`
    // (25 > 10), so the RAW boundary lands on the tool result at index 2.
    let msgs = vec![text_msg("oldest"), asst, tool, text_msg("newest")];
    let (kept, dropped) = trim_for_summary_budget(&msgs, 10);
    assert_eq!(dropped, 3, "the snapped-past tool result is still dropped");
    assert_eq!(kept.len(), 1, "only the newest message is summarized");
    assert!(
        !matches!(kept[0].role, ChatRole::Tool),
        "the summarized slice does not start on an orphaned tool result"
    );
}

/// (ADR 0047) The budget measures the request `summarize` ACTUALLY sends,
/// and that request carries the tool-call `arguments` IN FULL. The shared
/// context estimate charges a flat ~20 per call and ignores them, so a
/// file-writing call — thousands of tokens of `content` — passes a budget
/// it cannot fit, and the summary overflows the very window compaction
/// exists to recover (the failure ADR 0047 was written to end).
#[test]
fn the_trim_charges_the_tool_call_arguments_the_summary_sends() {
    use crate::harness::provider::ToolCall;
    // ~10 000 tokens of argument — a large `write`, the call that drives
    // compaction in the first place.
    let big = "x".repeat(40_000);
    let writer = ChatMessage {
        role: ChatRole::Assistant,
        content: MessageContent::Text(String::new()),
        tool_call_id: None,
        tool_calls: Some(vec![ToolCall {
            id: "t1".to_string(),
            name: "write".to_string(),
            arguments: serde_json::json!({ "path": "a.rs", "content": big }),
            defect: None,
        }]),
    };
    // The shared estimate sees ONE tool call here: 21 tokens, which fits
    // 500. The serialized arguments alone are ~10 000, so nothing fits.
    let (kept, dropped) = trim_for_summary_budget(std::slice::from_ref(&writer), 500);
    assert!(
        kept.is_empty(),
        "a call whose arguments alone dwarf the budget is not summarized"
    );
    assert_eq!(dropped, 1, "the unaffordable call counts as dropped");

    // A budget that DOES afford the arguments still keeps the call: the
    // trim measures the payload, it does not veto tool calls.
    let (kept, dropped) = trim_for_summary_budget(&[writer], 20_000);
    assert_eq!(
        kept.len(),
        1,
        "a budget that affords the arguments keeps the call"
    );
    assert_eq!(dropped, 0);
}

/// A budget that fits nothing summarizes nothing: the caller must NOT send
/// a doomed call, so the empty slice is the signal.
#[test]
fn a_budget_that_fits_nothing_trims_everything() {
    let msgs = vec![text_msg("a"), text_msg("b")];
    let (kept, dropped) = trim_for_summary_budget(&msgs, 0);
    assert!(kept.is_empty(), "nothing fits a zero budget");
    assert_eq!(dropped, 2);
}
