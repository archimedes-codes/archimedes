use crate::harness::catalog::{CompactionConfig, Model};
use crate::harness::compact::{
    run_threshold_compaction, CompactionCtx, CompactionOutcome, Compactor,
};
use crate::harness::provider::{
    ChatMessage, ChatRole, FinishReason, MessageContent, ModelRequest, Provider, ProviderError,
    ProviderEvent,
};
use crate::harness::store::Store;
use crate::test_support::MemoryStore;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

struct RequestRecordingProvider {
    calls: Arc<AtomicU32>,
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

#[async_trait::async_trait]
impl Provider for RequestRecordingProvider {
    async fn complete(
        &self,
        req: &ModelRequest,
    ) -> Result<futures_util::stream::BoxStream<'static, ProviderEvent>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.requests.lock().unwrap().push(req.clone());
        Ok(Box::pin(futures_util::stream::iter(vec![
            ProviderEvent::TextDelta("summary".to_string()),
            ProviderEvent::Done(FinishReason::Stop),
        ])))
    }
}

fn message(text: &str) -> ChatMessage {
    ChatMessage {
        role: ChatRole::User,
        content: MessageContent::Text(text.to_string()),
        tool_call_id: None,
        tool_calls: None,
    }
}

fn model_with(
    max_output_tokens: Option<u32>,
    context_window: u32,
    api: Option<&str>,
    thinking_levels: &[&str],
) -> Model {
    Model {
        id: "m1".to_string(),
        provider: "fake".to_string(),
        base_url: String::new(),
        api_key: String::new(),
        context_window,
        max_output_tokens,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: !thinking_levels.is_empty(),
        thinking_levels: thinking_levels.iter().map(|s| s.to_string()).collect(),
        api: api.map(str::to_string),
    }
}

#[tokio::test]
async fn a_custom_threshold_sends_a_bounded_summary_instead_of_skipping() {
    let model = model_with(Some(512_000), 512_000, Some("openai-completions"), &[]);
    let calls = Arc::new(AtomicU32::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = RequestRecordingProvider {
        calls: calls.clone(),
        requests: requests.clone(),
    };
    let store: Arc<dyn Store> = Arc::new(MemoryStore::new());
    let mut compactor = Compactor::for_model(
        CompactionConfig {
            enabled: true,
            reserve_tokens: 16_384,
            keep_recent_tokens: 20_000,
            threshold_tokens: Some(448_000),
        },
        &model,
    );
    let mut messages = vec![
        message("older history"),
        message("middle history"),
        message("recent history"),
    ];
    let mut ctx = CompactionCtx {
        session_id: "s1",
        model: &model,
        provider: &provider,
        store: &store,
        keep_recent_tokens: 1,
        instructions: None,
        compactor: &mut compactor,
    };
    let outcome =
        run_threshold_compaction(&mut ctx, &mut messages, &CancellationToken::new()).await;
    assert!(matches!(outcome, CompactionOutcome::Compacted { .. }));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].options.max_tokens, Some(8_192));
}

#[tokio::test]
async fn a_custom_threshold_with_zero_output_capacity_skips_without_a_request() {
    let model = model_with(Some(0), 512_000, Some("openai-completions"), &[]);
    let calls = Arc::new(AtomicU32::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = RequestRecordingProvider {
        calls: calls.clone(),
        requests: requests.clone(),
    };
    let store: Arc<dyn Store> = Arc::new(MemoryStore::new());
    let mut compactor = Compactor::for_model(
        CompactionConfig {
            enabled: true,
            reserve_tokens: 16_384,
            keep_recent_tokens: 0,
            threshold_tokens: Some(448_000),
        },
        &model,
    );
    let mut messages = vec![
        message("older history that fits"),
        message("recent history"),
    ];
    let before = messages.clone();
    let mut ctx = CompactionCtx {
        session_id: "s1",
        model: &model,
        provider: &provider,
        store: &store,
        keep_recent_tokens: compactor.keep_budget(),
        instructions: None,
        compactor: &mut compactor,
    };
    let outcome =
        run_threshold_compaction(&mut ctx, &mut messages, &CancellationToken::new()).await;
    assert!(matches!(outcome, CompactionOutcome::Skipped));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(requests.lock().unwrap().is_empty());
    assert_eq!(messages, before);
}

#[tokio::test]
async fn a_custom_threshold_skips_when_the_mandatory_tail_cannot_fit() {
    let model = model_with(Some(512_000), 512_000, Some("openai-completions"), &[]);
    let calls = Arc::new(AtomicU32::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = RequestRecordingProvider {
        calls: calls.clone(),
        requests: requests.clone(),
    };
    let store: Arc<dyn Store> = Arc::new(MemoryStore::new());
    let mut compactor = Compactor::for_model(
        CompactionConfig {
            enabled: true,
            reserve_tokens: 16_384,
            keep_recent_tokens: 0,
            threshold_tokens: Some(448_000),
        },
        &model,
    );
    let mut messages = vec![message("older"), message(&"x".repeat(255_992))];
    compactor.reestimate(&messages);
    assert!(compactor.should_compact());
    let before = messages.clone();
    let mut ctx = CompactionCtx {
        session_id: "s1",
        model: &model,
        provider: &provider,
        store: &store,
        keep_recent_tokens: compactor.keep_budget(),
        instructions: None,
        compactor: &mut compactor,
    };
    let outcome =
        run_threshold_compaction(&mut ctx, &mut messages, &CancellationToken::new()).await;
    assert!(matches!(outcome, CompactionOutcome::Skipped));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(messages, before);
}

#[tokio::test]
async fn a_custom_threshold_does_not_report_success_when_summary_overheads_cross_the_threshold() {
    let model = model_with(Some(512_000), 512_000, Some("openai-completions"), &[]);
    let calls = Arc::new(AtomicU32::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = RequestRecordingProvider {
        calls: calls.clone(),
        requests: requests.clone(),
    };
    let store: Arc<dyn Store> = Arc::new(MemoryStore::new());
    let mut compactor = Compactor::for_model(
        CompactionConfig {
            enabled: true,
            reserve_tokens: 16_384,
            keep_recent_tokens: 0,
            threshold_tokens: Some(511_000),
        },
        &model,
    );
    let mut messages = vec![message(&"o".repeat(40)), message(&"r".repeat(3_956))];
    compactor.reestimate(&messages);
    assert!(compactor.should_compact());
    let before = messages.clone();
    let mut ctx = CompactionCtx {
        session_id: "s1",
        model: &model,
        provider: &provider,
        store: &store,
        keep_recent_tokens: compactor.keep_budget(),
        instructions: None,
        compactor: &mut compactor,
    };
    let outcome =
        run_threshold_compaction(&mut ctx, &mut messages, &CancellationToken::new()).await;
    assert!(matches!(outcome, CompactionOutcome::Skipped));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert_eq!(messages, before);
    assert_eq!(compactor.context_tokens(), 1_001);
}

#[tokio::test]
async fn a_custom_threshold_caps_an_oversized_retained_tail_and_compacts() {
    let model = model_with(Some(512_000), 512_000, Some("openai-completions"), &[]);
    let calls = Arc::new(AtomicU32::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = RequestRecordingProvider {
        calls: calls.clone(),
        requests: requests.clone(),
    };
    let store: Arc<dyn Store> = Arc::new(MemoryStore::new());
    let mut compactor = Compactor::for_model(
        CompactionConfig {
            enabled: true,
            reserve_tokens: 16_384,
            keep_recent_tokens: 100_000,
            threshold_tokens: Some(448_000),
        },
        &model,
    );
    let mut messages: Vec<ChatMessage> = (0..8)
        .map(|i| message(&format!("{}{}", "x".repeat(40_000), i)))
        .collect();
    compactor.reestimate(&messages);
    let original_tokens = compactor.context_tokens();
    assert!(original_tokens > 64_000);
    let mut ctx = CompactionCtx {
        session_id: "s1",
        model: &model,
        provider: &provider,
        store: &store,
        keep_recent_tokens: compactor.keep_budget(),
        instructions: None,
        compactor: &mut compactor,
    };
    let outcome =
        run_threshold_compaction(&mut ctx, &mut messages, &CancellationToken::new()).await;
    assert!(matches!(outcome, CompactionOutcome::Compacted { .. }));
    assert!(compactor.context_tokens() < original_tokens);
    assert!(
        compactor.context_tokens() <= 64_000,
        "the compacted transcript must be below the configured target"
    );
    assert!(
        !compactor.should_compact(),
        "a successful custom-threshold compaction must not immediately be due again"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(requests.lock().unwrap()[0].options.max_tokens, Some(8_192));
}

/// Greptile P1: a model whose window is at or below the default headroom
/// (32k) must still auto-compact. The headroom is clamped so the target
/// never saturates to 0 (which would make the output cap 0 and the
/// mandatory-message check always skip).
#[tokio::test]
async fn a_small_model_with_default_headroom_still_compacts() {
    // 32,000-token window with the default 32,000-token headroom: the raw
    // target would be 0. The clamp keeps it at MIN_AUTO_COMPACT_TARGET_TOKENS
    // (100), so the trigger is context >= 100.
    let model = model_with(Some(8_192), 32_000, Some("openai-completions"), &[]);
    let calls = Arc::new(AtomicU32::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = RequestRecordingProvider {
        calls: calls.clone(),
        requests: requests.clone(),
    };
    let store: Arc<dyn Store> = Arc::new(MemoryStore::new());
    let mut compactor = Compactor::for_model(CompactionConfig::default(), &model);
    // The default headroom is 32k, which meets the 32k window.
    assert_eq!(compactor.config().threshold_tokens, Some(32_000));

    // Four small messages (~51 tokens each, ~204 total). The retained tail
    // (last message, ~51 tokens) fits below the clamped 100-token target,
    // so the early "mandatory tail cannot fit" skip does not trigger.
    let mut messages: Vec<ChatMessage> = (0..4)
        .map(|i| message(&format!("{}{}", "x".repeat(200), i)))
        .collect();
    compactor.reestimate(&messages);
    assert!(
        compactor.should_compact(),
        "~204 tokens on a 32k window with a clamped 100 target must be due"
    );

    let mut ctx = CompactionCtx {
        session_id: "s1",
        model: &model,
        provider: &provider,
        store: &store,
        keep_recent_tokens: compactor.keep_budget(),
        instructions: None,
        compactor: &mut compactor,
    };
    let outcome =
        run_threshold_compaction(&mut ctx, &mut messages, &CancellationToken::new()).await;

    assert!(
        matches!(outcome, CompactionOutcome::Compacted { .. }),
        "a small model with default headroom must compact, not skip"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "the summary request was sent"
    );
    assert!(
        compactor.context_tokens() < 32_000,
        "the compacted transcript must shrink below the window"
    );
}

/// Greptile P1: the summary INPUT budget uses the model's available window
/// (window - output - reserve), not the post-compaction target. History that
/// fits in the window is summarized; the target only bounds the retained
/// tail and the final compacted size.
#[tokio::test]
async fn the_summary_input_budget_uses_the_full_window_not_the_target() {
    // 128k window, 8,192 output, 40k headroom -> target = 88,000.
    // The old budget was capped at ~75,712 (target-based: 88,000 - 8,192 -
    // 4,096); the new budget is 128,000 - 8,192 - 4,096 = 115,712
    // (window-based).
    let model = model_with(Some(8_192), 128_000, Some("openai-completions"), &[]);
    let calls = Arc::new(AtomicU32::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = RequestRecordingProvider {
        calls: calls.clone(),
        requests: requests.clone(),
    };
    let store: Arc<dyn Store> = Arc::new(MemoryStore::new());
    let mut compactor = Compactor::for_model(
        CompactionConfig {
            threshold_tokens: Some(40_000),
            ..CompactionConfig::default()
        },
        &model,
    );

    // One large "older" message (~90k tokens) and one "recent" message.
    // The older message fits in the window-based budget (115,712) but NOT in
    // the old target-based budget (~75,712).
    let mut messages = vec![
        message(&"o".repeat(360_000)), // ~90,000 tokens
        message(&"r".repeat(4_000)),   // ~1,000 tokens (retained tail)
    ];
    compactor.reestimate(&messages);
    // ~91,000 tokens >= target 88,000 → due.
    assert!(compactor.should_compact());

    let mut ctx = CompactionCtx {
        session_id: "s1",
        model: &model,
        provider: &provider,
        store: &store,
        keep_recent_tokens: 1, // keep only the last message as the retained tail
        instructions: None,
        compactor: &mut compactor,
    };
    let outcome =
        run_threshold_compaction(&mut ctx, &mut messages, &CancellationToken::new()).await;

    assert!(
        matches!(outcome, CompactionOutcome::Compacted { .. }),
        "the large older message must be summarized, not dropped"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    // The output cap is bounded by target/4 = 88,000/4 = 22,000, capped at
    // the model's advertised 8,192.
    assert_eq!(requests[0].options.max_tokens, Some(8_192));
}
