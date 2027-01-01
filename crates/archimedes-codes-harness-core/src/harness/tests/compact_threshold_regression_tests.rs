use super::*;
use crate::harness::catalog::{CompactionConfig, Model};
use crate::harness::provider::{
    ChatMessage, ChatRole, FinishReason, MessageContent, ModelRequest, Provider, ProviderError,
    ProviderEvent, Usage,
};
use crate::harness::store::Store;
use crate::test_support::MemoryStore;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

struct RequestRecordingProvider {
    calls: Arc<AtomicU32>,
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    cost: Option<f64>,
}

impl RequestRecordingProvider {
    fn new(cost: Option<f64>) -> (Self, Arc<AtomicU32>, Arc<Mutex<Vec<ModelRequest>>>) {
        let calls = Arc::new(AtomicU32::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                calls: calls.clone(),
                requests: requests.clone(),
                cost,
            },
            calls,
            requests,
        )
    }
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
            ProviderEvent::Usage(
                Usage {
                    input_tokens: 1_000,
                    output_tokens: 10,
                },
                self.cost,
            ),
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

fn model_with(max_output_tokens: Option<u32>, context_window: u32) -> Model {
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
        supports_thinking: false,
        thinking_levels: Vec::new(),
        api: Some("openai-completions".to_string()),
    }
}

#[tokio::test]
async fn a_global_threshold_cannot_oversize_the_summary_for_a_smaller_model() {
    let model = model_with(Some(8_192), 32_000);
    let (provider, calls, requests) = RequestRecordingProvider::new(None);
    let store: Arc<dyn Store> = Arc::new(MemoryStore::new());
    let mut compactor = Compactor::for_model(
        CompactionConfig {
            enabled: true,
            reserve_tokens: 16_384,
            keep_recent_tokens: 0,
            threshold_tokens: Some(128_000),
        },
        &model,
    );
    let mut messages = vec![message(&"o".repeat(100_000)), message(&"r".repeat(100_000))];
    let mut ctx = CompactionCtx {
        session_id: "s1",
        model: &model,
        provider: &provider,
        store: &store,
        keep_recent_tokens: 0,
        instructions: None,
        compactor: &mut compactor,
    };

    let outcome =
        run_threshold_compaction(&mut ctx, &mut messages, &CancellationToken::new()).await;

    assert!(matches!(outcome, CompactionOutcome::Skipped));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_unchanged_transcript_still_preserves_the_summary_cost() {
    let model = model_with(Some(512_000), 512_000);
    let (provider, calls, _requests) = RequestRecordingProvider::new(Some(0.0042));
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

    assert!(matches!(
        outcome,
        CompactionOutcome::SkippedWithCost { cost: 0.0042 }
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(messages, before);
    assert_eq!(compactor.context_tokens(), 1_001);
}
