use std::time::Duration;

use serde_json::{json, Value};

use super::*;
use crate::harness::compact::CompactionOutcome;
use crate::harness::provider::ArgumentDefect;

fn sample_image() -> ImageRef {
    ImageRef {
        mime_type: "image/png".into(),
        data: "aGVsbG8=".into(),
    }
}

#[test]
fn user_turn_message_handles_text_only_text_with_images_and_images_only() {
    let text_only = user_turn_message("hello", &[]);
    assert_eq!(text_only.role, ChatRole::User);
    assert!(matches!(text_only.content, MessageContent::Text(ref t) if t == "hello"));
    assert!(text_only.tool_call_id.is_none());
    assert!(text_only.tool_calls.is_none());

    let img = sample_image();
    let with_images = user_turn_message("caption", std::slice::from_ref(&img));
    match with_images.content {
        MessageContent::Blocks(blocks) => {
            assert_eq!(blocks.len(), 2);
            assert!(matches!(&blocks[0], ContentBlock::Text { text } if text == "caption"));
            assert!(matches!(&blocks[1], ContentBlock::Image { image } if image == &img));
        }
        other => panic!("expected Blocks, got {other:?}"),
    }

    let images_only = user_turn_message("", std::slice::from_ref(&img));
    match images_only.content {
        MessageContent::Blocks(blocks) => {
            assert_eq!(blocks.len(), 1);
            assert!(matches!(&blocks[0], ContentBlock::Image { image } if image == &img));
        }
        other => panic!("expected Blocks, got {other:?}"),
    }
}

#[test]
fn replace_leading_system_message_guards_empty_non_system_summary_and_unchanged() {
    let mut empty: Vec<ChatMessage> = Vec::new();
    assert!(!replace_leading_system_message(&mut empty, "p".into()));

    let mut user_head = vec![user_turn_message("hi", &[])];
    assert!(!replace_leading_system_message(&mut user_head, "p".into()));

    // Legacy compaction summary stored as a System message must never be clobbered.
    let mut summary_head = vec![ChatMessage {
        role: ChatRole::System,
        content: MessageContent::Text(format!("{}\nsummary", compact::SUMMARY_PREFIX)),
        tool_call_id: None,
        tool_calls: None,
    }];
    assert!(!replace_leading_system_message(
        &mut summary_head,
        "new prompt".into()
    ));

    let mut normal = vec![ChatMessage {
        role: ChatRole::System,
        content: MessageContent::Text("old prompt".into()),
        tool_call_id: None,
        tool_calls: None,
    }];
    assert!(!replace_leading_system_message(
        &mut normal,
        "old prompt".into()
    ));
    assert!(replace_leading_system_message(
        &mut normal,
        "new prompt".into()
    ));
    assert!(
        matches!(&normal[0].content, MessageContent::Text(t) if t == "new prompt"),
        "expected replaced system text"
    );
}

#[test]
fn plan_compaction_end_covers_skipped_compacted_and_failed_across_reasons() {
    assert!(overflow_compaction_skipped(
        CompactionReason::Overflow,
        CompactionRan::Skipped
    ));
    assert!(!overflow_compaction_skipped(
        CompactionReason::Threshold,
        CompactionRan::Skipped
    ));
    assert!(!overflow_compaction_skipped(
        CompactionReason::Overflow,
        CompactionRan::Failed
    ));

    // Overflow + Skipped reconciles will_retry -> false and carries actionable guidance.
    let plan = plan_compaction_end(CompactionReason::Overflow, true, CompactionOutcome::Skipped);
    assert_eq!(plan.ran, CompactionRan::Skipped);
    assert_eq!(plan.context_tokens, None);
    assert_eq!(plan.cost, None);
    match plan.event {
        RpcEvent::compaction_end {
            reason,
            result,
            aborted,
            will_retry,
            error_message,
        } => {
            assert_eq!(reason, CompactionReason::Overflow);
            assert!(result.is_none());
            assert!(!aborted);
            assert!(!will_retry);
            assert!(error_message
                .as_deref()
                .unwrap_or("")
                .contains("larger-context model"));
        }
        other => panic!("expected compaction_end, got {other:?}"),
    }

    // Threshold + Skipped carries no error_message and preserves will_retry.
    let plan = plan_compaction_end(
        CompactionReason::Threshold,
        false,
        CompactionOutcome::Skipped,
    );
    match plan.event {
        RpcEvent::compaction_end {
            aborted,
            error_message,
            ..
        } => {
            assert!(!aborted);
            assert!(error_message.is_none());
        }
        other => panic!("expected compaction_end, got {other:?}"),
    }

    // Compacted carries context_tokens, cost, and summary result.
    let plan = plan_compaction_end(
        CompactionReason::Manual,
        false,
        CompactionOutcome::Compacted {
            context_tokens: 4200,
            summary: "condensed".into(),
            cost: Some(0.012),
        },
    );
    assert_eq!(plan.ran, CompactionRan::Compacted);
    assert_eq!(plan.context_tokens, Some(4200));
    assert_eq!(plan.cost, Some(0.012));
    match plan.event {
        RpcEvent::compaction_end {
            result,
            aborted,
            error_message,
            ..
        } => {
            assert_eq!(result, Some(json!({ "summary": "condensed" })));
            assert!(!aborted);
            assert!(error_message.is_none());
        }
        other => panic!("expected compaction_end, got {other:?}"),
    }

    // Overflow + Failed keeps will_retry = true (turn re-issues) and wraps error message.
    let plan = plan_compaction_end(
        CompactionReason::Overflow,
        true,
        CompactionOutcome::Failed {
            error: "timeout".into(),
        },
    );
    assert_eq!(plan.ran, CompactionRan::Failed);
    match plan.event {
        RpcEvent::compaction_end {
            aborted,
            will_retry,
            error_message,
            ..
        } => {
            assert!(aborted);
            assert!(will_retry);
            assert_eq!(
                error_message.as_deref(),
                Some(
                    "Context overflow: the summary call failed (timeout) — the transcript was left unchanged."
                )
            );
        }
        other => panic!("expected compaction_end, got {other:?}"),
    }
}

#[test]
fn finalize_stream_error_only_fabricates_when_no_real_error_arrived() {
    let real = ProviderError::ContextOverflow("too big".into());
    assert!(matches!(
        finalize_stream_error(Some(real), Some(FinishReason::Error)),
        Some(ProviderError::ContextOverflow(m)) if m == "too big"
    ));

    assert!(matches!(
        finalize_stream_error(None, Some(FinishReason::Error)),
        Some(ProviderError::Retryable(m)) if m.contains("without a finish_reason")
    ));

    assert!(finalize_stream_error(None, Some(FinishReason::Stop)).is_none());
    assert!(finalize_stream_error(None, None).is_none());
}

#[test]
fn tool_call_announced_events_enforces_three_key_whitelist_never_leaking_defect() {
    let tc = ToolCall {
        id: "tc-99".into(),
        name: "bash".into(),
        arguments: json!({ "command": "ls" }),
        defect: Some(ArgumentDefect {
            raw: "{secret-raw-malformed".into(),
            error: "unexpected eof".into(),
        }),
    };
    let [end_ev, start_ev] =
        tool_call_announced_events(&tc, json!({ "inputTokens": 10, "outputTokens": 5 }));

    match end_ev {
        RpcEvent::message_update {
            assistant_message_event,
            ..
        } => {
            assert_eq!(assistant_message_event["type"], "toolcall_end");
            let obj = assistant_message_event["toolCall"]
                .as_object()
                .expect("toolCall object");
            assert_eq!(obj.len(), 3, "exact 3-key whitelist");
            assert_eq!(obj["id"], "tc-99");
            assert_eq!(obj["name"], "bash");
            assert_eq!(obj["arguments"], json!({ "command": "ls" }));
            assert!(!obj.contains_key("defect"));
        }
        other => panic!("expected message_update, got {other:?}"),
    }

    match start_ev {
        RpcEvent::tool_execution_start {
            tool_call_id,
            tool_name,
            args,
        } => {
            assert_eq!(tool_call_id, "tc-99");
            assert_eq!(tool_name, "bash");
            assert_eq!(args, json!({ "command": "ls" }));
        }
        other => panic!("expected tool_execution_start, got {other:?}"),
    }
}

#[test]
fn turn_accumulator_has_partial_output_tracks_all_three_channels() {
    let empty = TurnAccumulator::default();
    assert!(!empty.has_partial_output());

    let mut with_text = TurnAccumulator::default();
    with_text.text.push('a');
    assert!(with_text.has_partial_output());

    let mut with_thinking = TurnAccumulator::default();
    with_thinking.thinking.push('t');
    assert!(with_thinking.has_partial_output());

    let mut with_call = TurnAccumulator::default();
    with_call.tool_calls.push(ToolCall {
        id: "1".into(),
        name: "read".into(),
        arguments: json!({}),
        defect: None,
    });
    assert!(with_call.has_partial_output());
}

#[test]
fn classify_mid_stream_error_routes_retryable_overflow_and_fatal() {
    assert_eq!(
        classify_mid_stream_error(&ProviderError::Retryable("502".into()), false, true),
        MidStreamErrorAction::Retry {
            error_message: ProviderError::Retryable("502".into()).to_string()
        }
    );
    assert_eq!(
        classify_mid_stream_error(&ProviderError::ContextOverflow("full".into()), false, true),
        MidStreamErrorAction::RecoverOverflow {
            retract_message: true
        }
    );
    assert_eq!(
        classify_mid_stream_error(&ProviderError::ContextOverflow("full".into()), false, false),
        MidStreamErrorAction::RecoverOverflow {
            retract_message: false
        }
    );
    assert_eq!(
        classify_mid_stream_error(&ProviderError::ContextOverflow("full".into()), true, true),
        MidStreamErrorAction::Fail
    );
    assert_eq!(
        classify_mid_stream_error(&ProviderError::Fatal("boom".into()), false, false),
        MidStreamErrorAction::Fail
    );
}

#[test]
fn plan_truncated_turn_preserves_adr_0108_ordering_and_drops_tool_calls() {
    let acc = TurnAccumulator {
        text: "half answer".into(),
        tool_calls: vec![ToolCall {
            id: "tc-1".into(),
            name: "write".into(),
            arguments: json!({}),
            defect: None,
        }],
        ..TurnAccumulator::default()
    };
    let plan = plan_truncated_turn(&acc, Some(2));
    let msg = plan.assistant_message.expect("assistant message kept");
    assert_eq!(msg.role, ChatRole::Assistant);
    assert!(matches!(msg.content, MessageContent::Text(ref t) if t == "half answer"));
    assert!(
        msg.tool_calls.is_none(),
        "truncated tool calls never persisted"
    );

    assert_eq!(plan.events.len(), 3);
    assert!(matches!(plan.events[0], RpcEvent::message_end { .. }));
    match &plan.events[1] {
        RpcEvent::auto_retry_end {
            success,
            attempt,
            final_error,
        } => {
            assert!(!success);
            assert_eq!(*attempt, 2);
            assert_eq!(final_error.as_deref(), Some(TRUNCATED_RETRY_CLOSE_ERROR));
        }
        other => panic!("expected auto_retry_end, got {other:?}"),
    }
    assert!(matches!(plan.events[2], RpcEvent::turn_truncated));

    // Empty text with no pending retry emits only turn_truncated and persists nothing.
    let empty_plan = plan_truncated_turn(&TurnAccumulator::default(), None);
    assert!(empty_plan.assistant_message.is_none());
    assert_eq!(empty_plan.events.len(), 1);
    assert!(matches!(empty_plan.events[0], RpcEvent::turn_truncated));
}

#[test]
fn plan_retry_attempt_retries_until_budget_exhausted() {
    let mut retry = RetryPolicy::new_with(2, Duration::from_millis(5));
    match plan_retry_attempt(&mut retry, EMPTY_TURN_ERROR, true) {
        RetryAttemptDecision::Retry {
            delay,
            start_event,
            retract_message,
        } => {
            assert_eq!(delay, Duration::from_millis(5));
            assert!(retract_message);
            assert!(matches!(
                start_event,
                RpcEvent::auto_retry_start {
                    attempt: 1,
                    max_attempts: 2,
                    delay_ms: 5,
                    ..
                }
            ));
        }
        other => panic!("expected first Retry, got {other:?}"),
    }

    match plan_retry_attempt(&mut retry, EMPTY_TURN_ERROR, false) {
        RetryAttemptDecision::Retry {
            delay,
            start_event,
            retract_message,
        } => {
            assert_eq!(delay, Duration::from_millis(5));
            assert!(!retract_message);
            assert!(matches!(
                start_event,
                RpcEvent::auto_retry_start {
                    attempt: 2,
                    max_attempts: 2,
                    delay_ms: 5,
                    ..
                }
            ));
        }
        other => panic!("expected second Retry, got {other:?}"),
    }

    match plan_retry_attempt(&mut retry, EMPTY_TURN_ERROR, false) {
        RetryAttemptDecision::Exhausted { events } => {
            assert!(matches!(
                &events[0],
                RpcEvent::auto_retry_end {
                    success: false,
                    attempt: 2,
                    final_error: Some(msg),
                } if msg == EMPTY_TURN_ERROR
            ));
            assert!(matches!(events[1], RpcEvent::turn_failed));
        }
        other => panic!("expected Exhausted, got {other:?}"),
    }
}

#[test]
fn abandoned_settle_events_closes_announced_tools_before_turn_end_and_settled() {
    let announced = vec![
        ToolCall {
            id: "a".into(),
            name: "read".into(),
            arguments: json!({}),
            defect: None,
        },
        ToolCall {
            id: "b".into(),
            name: "bash".into(),
            arguments: json!({}),
            defect: None,
        },
    ];
    let events = abandoned_settle_events(vec![json!({"ok": true})], &announced);
    assert_eq!(events.len(), 4);
    assert!(matches!(
        &events[0],
        RpcEvent::tool_execution_end {
            tool_call_id,
            tool_name,
            is_error: true,
            ..
        } if tool_call_id == "a" && tool_name == "read"
    ));
    assert!(matches!(
        &events[1],
        RpcEvent::tool_execution_end {
            tool_call_id,
            tool_name,
            is_error: true,
            ..
        } if tool_call_id == "b" && tool_name == "bash"
    ));
    assert!(matches!(
        &events[2],
        RpcEvent::turn_end {
            message: Value::Null,
            tool_results,
        } if tool_results.len() == 1
    ));
    assert!(matches!(events[3], RpcEvent::agent_settled));
}

#[test]
fn next_refusal_run_count_increments_on_match_and_resets_otherwise() {
    assert_eq!(next_refusal_run_count(None, Some("sig-a"), 0), 0);
    assert_eq!(next_refusal_run_count(Some("sig-a"), Some("sig-a"), 0), 1);
    assert_eq!(next_refusal_run_count(Some("sig-a"), Some("sig-a"), 2), 3);
    assert_eq!(next_refusal_run_count(Some("sig-a"), Some("sig-b"), 2), 0);
    assert_eq!(next_refusal_run_count(Some("sig-a"), None, 2), 0);
    assert_eq!(next_refusal_run_count(None, None, 2), 0);
}

#[test]
fn record_tool_call_delta_announces_start_and_correlates_followup_ids_by_index() {
    use crate::provider_types::ToolCallDelta;

    let mut acc = TurnAccumulator::default();
    let e0 = acc.record_tool_call_delta(ToolCallDelta {
        index: 0,
        id: Some("call_1".into()),
        name: Some("write".into()),
        arguments: None,
    });
    assert_eq!(acc.tool_call_deltas, 1);
    assert!(acc.has_partial_output());
    assert_eq!(e0.len(), 1);
    match &e0[0] {
        RpcEvent::message_update {
            assistant_message_event,
            ..
        } => {
            assert_eq!(assistant_message_event["type"], json!("toolcall_start"));
            assert_eq!(assistant_message_event["id"], json!("call_1"));
            assert_eq!(assistant_message_event["toolName"], json!("write"));
        }
        other => panic!("expected toolcall_start, got {other:?}"),
    }

    // Follow-up delta omits id & name (Anthropic / OpenAI / Responses wire shape).
    let e1 = acc.record_tool_call_delta(ToolCallDelta {
        index: 0,
        id: None,
        name: None,
        arguments: Some(r#"{"path":"a.ts","content":"hi"#.into()),
    });
    assert_eq!(acc.tool_call_deltas, 2);
    assert_eq!(e1.len(), 1);
    match &e1[0] {
        RpcEvent::message_update {
            assistant_message_event,
            ..
        } => {
            assert_eq!(assistant_message_event["type"], json!("toolcall_delta"));
            assert_eq!(assistant_message_event["id"], json!("call_1"));
            assert_eq!(
                assistant_message_event["delta"],
                json!(r#"{"path":"a.ts","content":"hi"#)
            );
        }
        other => panic!("expected toolcall_delta, got {other:?}"),
    }

    // Before ToolCall arrives, all_announced_tool_calls & uncompleted_streaming_calls include it.
    let announced = acc.all_announced_tool_calls();
    assert_eq!(announced.len(), 1);
    assert_eq!(announced[0].id, "call_1");
    assert_eq!(announced[0].name, "write");
    assert_eq!(acc.uncompleted_streaming_calls(&[]).len(), 1);

    // Once ToolCall arrives, all_announced_tool_calls deduplicates by id.
    acc.tool_calls.push(ToolCall {
        id: "call_1".into(),
        name: "write".into(),
        arguments: json!({"path": "a.ts", "content": "hi"}),
        defect: None,
    });
    assert_eq!(acc.all_announced_tool_calls().len(), 1);
    assert!(acc.uncompleted_streaming_calls(&acc.tool_calls).is_empty());
}
