//! Integration test pinning the per-PROMPT retry-budget contract of the core
//! `CoreAgentLoop` through its PUBLIC builder/API: `RetryPolicy::reset_for_prompt`
//! is called at the top of `begin_turn`, so every prompt starts with a fresh
//! `attempt` counter and fresh report state — a LATER prompt can retry again
//! after an earlier prompt exhausted the budget.
//!
//! The counter's lifetime is ONE prompt: every model round INSIDE a prompt (the
//! ladder, the mid-stream-error route, the emptiness route) shares the ONE
//! counter, so the exhaust-and-recover shape below spends exactly `max_attempts`
//! calls on prompt 1 and gets a fresh budget for prompt 2. This test fails if
//! the `begin_turn` reset is removed from `CoreAgentLoop`: prompt 2 would
//! inherit `attempt == 2`, its single empty reply would find `next_retry_delay`
//! exhausted, and it would settle as an error instead of recovering.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;

use archimedes_codes_harness_core::harness::catalog::{CompactionConfig, Model, ModelCatalog};
use archimedes_codes_harness_core::harness::provider::{
    FinishReason, ModelRequest, Provider, ProviderError, ProviderEvent,
};
use archimedes_codes_harness_core::harness::retry::RetryPolicy;
use archimedes_codes_harness_core::{AgentLoop, PromptTurn, RpcEvent};

/// A local scripted provider: returns the script for the call index, or the
/// LAST script once the scripts run out (the template's pattern — with the
/// call-count assertions below, running past the scripts fails loudly on the
/// count rather than silently on the last script).
struct ScriptedProvider {
    calls: Arc<AtomicUsize>,
    scripts: Vec<Vec<ProviderEvent>>,
}

#[async_trait::async_trait]
impl Provider for ScriptedProvider {
    async fn complete(
        &self,
        _req: &ModelRequest,
    ) -> Result<futures_util::stream::BoxStream<'static, ProviderEvent>, ProviderError> {
        let i = self.calls.fetch_add(1, Ordering::SeqCst);
        let events = self
            .scripts
            .get(i)
            .or_else(|| self.scripts.last())
            .cloned()
            .unwrap_or_default();
        Ok(futures_util::stream::iter(events).boxed())
    }
}

/// `context_window: 200_000` is load-bearing: the exact-four-call assertion
/// below depends on `Compactor::should_compact()` staying false
/// (`context_tokens > context_window − reserve_tokens`, with `reserve_tokens`
/// defaulting to 16 384). The scripted responses carry NO `Usage` events, so
/// `usage_base` stays 0 and the estimate is a few dozen tokens — against
/// 200 000 that cannot trip. A small window copied from another fixture would
/// add a fifth (summary) call.
fn fake_model() -> Model {
    Model {
        id: "test".into(),
        provider: "fake".into(),
        base_url: "https://api.example.invalid".into(),
        api_key: "sk-fake".into(),
        context_window: 200_000,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: false,
        thinking_levels: vec![],
        api: Some("fake".into()),
    }
}

fn drain(events_rx: &tokio::sync::mpsc::UnboundedReceiver<RpcEvent>) -> Vec<RpcEvent> {
    let mut out = Vec::new();
    while let Ok(ev) = events_rx.try_recv() {
        out.push(ev);
    }
    out
}

/// The wire `type` discriminators (for assertion messages — `RpcEvent::kind`).
fn kinds(events: &[RpcEvent]) -> Vec<String> {
    events.iter().map(|e| e.kind().to_string()).collect()
}

/// Two prompts, one exhausted budget between them. Prompt 1 returns EMPTY
/// replies until the budget (`max_attempts = 2`) is spent and settles as an
/// error; prompt 2 gets a fresh budget from `begin_turn`'s
/// `RetryPolicy::reset_for_prompt` and recovers on its second call.
#[tokio::test]
async fn a_later_prompt_retries_with_a_fresh_budget_after_an_exhausted_one() {
    let provider_calls = Arc::new(AtomicUsize::new(0));
    let provider = ScriptedProvider {
        calls: Arc::clone(&provider_calls),
        scripts: vec![
            // Prompt 1, call 1: empty reply (Done(Stop), no text, no tool call).
            vec![ProviderEvent::Done(FinishReason::Stop)],
            // Prompt 1, call 2 (the one retry): empty again — budget spent.
            vec![ProviderEvent::Done(FinishReason::Stop)],
            // Prompt 2, call 1: empty — but the reset gave a FRESH budget.
            vec![ProviderEvent::Done(FinishReason::Stop)],
            // Prompt 2, call 2: the recovered reply.
            vec![
                ProviderEvent::TextDelta("recovered".into()),
                ProviderEvent::Done(FinishReason::Stop),
            ],
        ],
    };

    let catalog = ModelCatalog {
        models: vec![fake_model()],
        default_model: Some("fake/test".into()),
        compaction: CompactionConfig::default(),
    };

    let (mut loop_, mut handles) = AgentLoop::builder(
        "retry-budget",
        fake_model(),
        Box::new(provider),
        catalog,
    )
    .retry(RetryPolicy::new_with(2, Duration::from_millis(1)))
    .build();

    // ── Prompt 1: exhaust the budget on empty replies ──
    loop_
        .handle_prompt(&PromptTurn {
            text: "first".into(),
            images: vec![],
        })
        .await;
    let events = drain(&mut handles.events_rx);

    assert_eq!(
        provider_calls.load(Ordering::SeqCst),
        2,
        "prompt 1 spends exactly max_attempts calls (the counter is per prompt)"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            RpcEvent::auto_retry_end { success: false, .. }
        )),
        "the exhausted budget closes the turn loudly, got {:?}",
        kinds(&events)
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, RpcEvent::agent_settled)),
        "the failed turn still settles, got {:?}",
        kinds(&events)
    );

    // ── Prompt 2: the begin_turn reset gives a fresh budget ──
    loop_
        .handle_prompt(&PromptTurn {
            text: "second".into(),
            images: vec![],
        })
        .await;
    let events = drain(&mut handles.events_rx);

    assert_eq!(
        provider_calls.load(Ordering::SeqCst),
        4,
        "prompt 2 got its OWN budget: two more calls (no compaction, no summary — \
         the 200 000-token window cannot trip should_compact with a usage_base of 0)"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            RpcEvent::auto_retry_start { attempt: 2, .. }
        )),
        "prompt 2 announced its retry, got {:?}",
        kinds(&events)
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            RpcEvent::auto_retry_end {
                success: true,
                attempt: 2,
                ..
            }
        )),
        "prompt 2's recovered turn reports its success, got {:?}",
        kinds(&events)
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, RpcEvent::agent_settled)),
        "the recovered turn settles, got {:?}",
        kinds(&events)
    );
}