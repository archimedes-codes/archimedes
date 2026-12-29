// Test module for subagent_flow's settled-outcome tests (extracted to keep
// the production file within its file-size baseline — context-controls Task 4).
use super::*;
fn metrics() -> SubagentMetrics {
    SubagentMetrics {
        output: String::new(),
        input_tokens: 77,
        output_tokens: 21,
        cost: Some(0.0042),
        duration_ms: 10,
    }
}

/// A child whose turn hit the agent's own turn limit is `Failed`, NOT
/// `Completed { output: "" }` — even though it ANNOUNCED a tool call, which is
/// the exemption that made the truncation route a false success.
///
/// The three flags are set the way production sets them, through
/// `observe_event`, so this exercises the recording path and the decision in
/// one pass: the announce (`tool_execution_start`) sets `saw_tool_activity`,
/// and `turn_capped` sets `saw_cap`. Without the cap flag the child below is
/// exempt from the #122 guard (it announced a tool) and hands its parent the
/// empty `Completed` that puts `"content": ""` on the parent's next request.
#[test]
fn a_capped_child_that_announced_a_tool_is_not_completed_empty() {
    let capture = SubagentCapture::new();
    capture.observe_event(&RpcEvent::tool_execution_start {
        tool_call_id: "t1".to_string(),
        tool_name: "bash".to_string(),
        args: serde_json::json!({ "command": "echo hi" }),
    });
    capture.observe_event(&RpcEvent::turn_capped);

    // The witnesses that this is the both-armed shape: exempt by the announce,
    // bounded by the cap.
    assert!(
        capture.saw_tool_activity(),
        "the announce set the #122 exemption flag — this is the case that \
             used to slip through"
    );
    assert!(capture.saw_cap(), "`turn_capped` set the cap flag");
    assert!(
        !capture.saw_truncation(),
        "and NOT the truncation flag — the cap is a different fact with a \
             different error, and reusing that flag would tell the parent the \
             provider's output cap did this"
    );

    let outcome = settled_outcome(&capture, String::new(), metrics());
    match outcome {
        SubagentOutcome::Completed { output, metrics } => panic!(
            "a capped child is never `Completed` — its loop was bounded and it \
                 settled with no closing message, so an empty `Completed` is the \
                 #122 shape arriving by a new door. Got output {output:?} with \
                 metrics {metrics:?}",
        ),
        SubagentOutcome::Failed {
            reason,
            error,
            output,
            metrics,
        } => {
            assert_eq!(
                reason,
                SubagentFailureReason::Other,
                "`Other` — the child was not reaped, did not crash, and was \
                     NOT cancelled (`Cancelled` is the parent/user-Stop meaning, \
                     ADR 0055), got {reason:?}"
            );
            assert!(
                error.contains("turn limit"),
                "the error names the agent's OWN limit, not the provider's \
                     output cap, got {error:?}"
            );
            assert!(
                !error.contains("output cap"),
                "and it must not read as the truncation, got {error:?}"
            );
            assert!(
                output.is_empty(),
                "nothing streamed, so nothing to salvage, got {output:?}"
            );
            assert_eq!(
                (metrics.input_tokens, metrics.output_tokens),
                (77, 21),
                "the child's real usage rides the `Failed` path — a bounded \
                     child spent real tokens"
            );
            assert_eq!(
                metrics.cost,
                Some(0.0042),
                "and its real money rides it unchanged"
            );
        }
    }
}

/// A capped child WITH a partial answer keeps the text on the `Failed` path
/// (the disposition changes, the salvage does not) — and the cap notice itself
/// never reaches the parent, because `is_bookkeeping_message_id` answers true
/// for the `cap` word.
#[test]
fn a_capped_child_keeps_its_partial_text_and_never_its_notice() {
    let capture = SubagentCapture::new();
    capture.observe_event(&RpcEvent::turn_capped);
    // The child's real answer, on a model message id.
    capture.observe_sink_frame(
        "session-update",
        &json!({
            "sessionId": "child-1",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "messageId": "t:m1",
                "content": { "type": "text", "text": "Half an answer, then the bound." }
            }
        }),
    );
    // The cap notice, on the id `normalize` mints for it.
    capture.observe_sink_frame(
        "session-update",
        &json!({
            "sessionId": "child-1",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "messageId": "t:cap:0",
                "content": {
                    "type": "text",
                    "text": "The turn was stopped by the agent's own turn limit before it finished."
                },
                "disposition": "max_turn_requests"
            }
        }),
    );

    assert_eq!(
        capture.captured_text(),
        "Half an answer, then the bound.",
        "the notice is bookkeeping and is never the child's answer"
    );

    let output = capture.captured_text();
    match settled_outcome(&capture, output, metrics()) {
        SubagentOutcome::Completed { .. } => {
            panic!("a capped turn is NOT a success, with text or without")
        }
        SubagentOutcome::Failed { output, .. } => {
            assert_eq!(
                output, "Half an answer, then the bound.",
                "the text the child DID stream is salvaged onto the `Failed` \
                     path, got {output:?}"
            );
        }
    }
}

/// The precedence rail: a capture that saw BOTH dispositions reports the
/// truncation. That state is unreachable today (`handle_truncated_turn` ends in
/// `settle_truncated` + `TurnFlow::Return`, so a truncated turn never lives long
/// enough to hit the bound), and this pins the arm ORDER anyway — an edit that
/// moved the cap arm above the truncation arm would otherwise be silent, and it
/// would start reporting the wrong ceiling the day `handle_truncated_turn`'s
/// dead-but-present `Continue` arm wakes.
#[test]
fn the_truncation_arm_outranks_the_cap_arm() {
    let capture = SubagentCapture::new();
    capture.observe_event(&RpcEvent::turn_truncated);
    capture.observe_event(&RpcEvent::turn_capped);
    match settled_outcome(&capture, String::new(), metrics()) {
        SubagentOutcome::Failed { error, .. } => assert!(
            error.contains("output cap") && !error.contains("turn limit"),
            "the truncation arm wins, got {error:?}",
        ),
        other => panic!("a doubly-disposed child is `Failed`, got {other:?}"),
    }
}

/// The rails the cap arm must NOT widen: a child that announced nothing and
/// streamed nothing is still the #122 `Failed`, and a child that did real
/// work and had something to say is still a `Completed`.
///
/// What it does NOT own: the `Completed` leg below is the tool-activity
/// EXEMPTION's disposition (`settled_outcome`'s
/// `!capture.saw_tool_activity()` condition), which belongs to the
/// #122/#148 fix, not to the cap arm. It is asserted here only as the rail
/// the cap arm must leave alone, and it is pinned in its own right — for
/// that disposition — end-to-end by
/// `manager::tests::a_child_that_ran_a_tool_and_settled_empty_is_completed`,
/// which also reads the `subagent-closed` `status` off the second channel.
#[test]
fn the_cap_arm_leaves_the_other_two_dispositions_alone() {
    // Silent, no announce, no cap → the #122 guard.
    let silent = SubagentCapture::new();
    match settled_outcome(&silent, String::new(), metrics()) {
        SubagentOutcome::Failed { error, .. } => {
            assert_eq!(error, "the subagent settled with no output")
        }
        other => panic!("the #122 guard still fires, got {other:?}"),
    }
    // Announced a tool, no cap → ADR 0055's legitimate empty `Completed`.
    let worker = SubagentCapture::new();
    worker.observe_event(&RpcEvent::tool_execution_start {
        tool_call_id: "t1".to_string(),
        tool_name: "bash".to_string(),
        args: serde_json::json!({ "command": "cargo test" }),
    });
    match settled_outcome(&worker, String::new(), metrics()) {
        SubagentOutcome::Completed { .. } => {}
        other => panic!(
            "a child that ran a tool and had nothing to say is STILL a \
                 `Completed` (ADR 0055) — the cap arm must not reach it, got \
                 {other:?}",
        ),
    }
}
