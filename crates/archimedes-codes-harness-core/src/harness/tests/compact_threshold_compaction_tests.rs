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
