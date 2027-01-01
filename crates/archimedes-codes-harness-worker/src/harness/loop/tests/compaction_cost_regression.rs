use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::super::*;
use super::support::*;
use crate::harness::catalog::CompactionConfig;
use crate::harness::compact::Compactor;
use crate::harness::provider::{
    ChatMessage, ChatRole, FinishReason, MessageContent, ProviderEvent, Usage,
};
use crate::harness::retry::RetryPolicy;
use archimedes_codes_harness_core::events::{CompactionReason, EventSink};

fn message(text: String) -> ChatMessage {
    ChatMessage {
        role: ChatRole::User,
        content: MessageContent::Text(text),
        tool_call_id: None,
        tool_calls: None,
    }
}

fn cost_frames(events: &StdMutex<Vec<(String, Value)>>) -> Vec<Value> {
    events
        .lock()
        .unwrap()
        .iter()
        .filter(|(name, frame)| name == "interactive-event" && frame["event"] == "cost_update")
        .map(|(_, frame)| frame.clone())
        .collect()
}

#[tokio::test]
async fn an_unchanged_threshold_compaction_still_emits_the_summary_cost() {
    let events = Arc::new(StdMutex::new(Vec::new()));
    let sink: Arc<dyn EventSink> = Arc::new(AllEventsSink {
        events: events.clone(),
    });
    let (provider, _calls) = ScriptedProvider::new(vec![Some(vec![
        ProviderEvent::TextDelta("the summary".to_string()),
        ProviderEvent::Usage(
            Usage {
                input_tokens: 1_000,
                output_tokens: 50,
            },
            Some(0.0042),
        ),
        ProviderEvent::Done(FinishReason::Stop),
    ])]);
    let (_space, mut loop_) = build_loop_with_dispatcher(
        Box::new(provider),
        mpsc::unbounded_channel().0,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
        sink,
        None,
        vec![fake_model("m1")],
        None,
    );
    loop_.compactor = Compactor::new(
        CompactionConfig {
            enabled: true,
            reserve_tokens: 16_384,
            keep_recent_tokens: 0,
            threshold_tokens: Some(127_000),
        },
        128_000,
    );
    loop_.load_transcript(vec![message("o".repeat(40)), message("r".repeat(3_956))]);
    let before = loop_.messages.clone();

    let ran = loop_
        .run_compaction_with_automatic_flag(
            CompactionReason::Threshold,
            false,
            None,
            &CancellationToken::new(),
            true,
        )
        .await;

    assert_eq!(ran, CompactionRan::Skipped);
    assert_eq!(loop_.messages, before);
    let frames = cost_frames(&events);
    assert_eq!(
        frames.len(),
        1,
        "the summary cost must not be lost: {frames:?}"
    );
    assert_eq!(frames[0]["payload"]["costUsd"], 0.0042);
}
