use super::*;
use std::sync::{Arc, Mutex as StdMutex};

use crate::harness::catalog::{CompactionConfig, Model, ModelCatalog};
use crate::harness::compact::Compactor;
use crate::harness::provider::Usage;

struct CostSink {
    frames: Arc<StdMutex<Vec<Value>>>,
}

impl EventSink for CostSink {
    fn emit(&self, event: &str, payload: Value) {
        if event == "interactive-event" && payload["event"] == "cost_update" {
            self.frames.lock().unwrap().push(payload);
        }
    }
}

struct SummaryProvider;

#[async_trait::async_trait]
impl Provider for SummaryProvider {
    async fn complete(
        &self,
        _req: &ModelRequest,
    ) -> Result<futures_util::stream::BoxStream<'static, ProviderEvent>, ProviderError> {
        Ok(futures_util::stream::iter(vec![
            ProviderEvent::TextDelta("the summary".to_string()),
            ProviderEvent::Usage(
                Usage {
                    input_tokens: 1_000,
                    output_tokens: 50,
                },
                Some(0.0042),
            ),
            ProviderEvent::Done(FinishReason::Stop),
        ])
        .boxed())
    }
}

fn model() -> Model {
    Model {
        id: "test-model".into(),
        provider: "test".into(),
        base_url: "http://127.0.0.1:0".into(),
        api_key: "sk-test".into(),
        context_window: 128_000,
        max_output_tokens: None,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: false,
        thinking_levels: Vec::new(),
        api: Some("openai-completions".into()),
    }
}

#[tokio::test]
async fn an_unchanged_threshold_compaction_still_emits_the_summary_cost() {
    let frames = Arc::new(StdMutex::new(Vec::new()));
    let sink: Arc<dyn EventSink> = Arc::new(CostSink {
        frames: frames.clone(),
    });
    let model = model();
    let catalog = ModelCatalog {
        models: vec![model.clone()],
        default_model: None,
        compaction: CompactionConfig {
            enabled: true,
            reserve_tokens: 16_384,
            keep_recent_tokens: 0,
            threshold_tokens: Some(127_000),
        },
    };
    let transcript = vec![
        ChatMessage {
            role: ChatRole::User,
            content: MessageContent::Text("o".repeat(40)),
            tool_call_id: None,
            tool_calls: None,
        },
        ChatMessage {
            role: ChatRole::User,
            content: MessageContent::Text("r".repeat(3_956)),
            tool_call_id: None,
            tool_calls: None,
        },
    ];
    let (mut loop_, _handles) =
        CoreAgentLoop::builder("mob-cost", model, Box::new(SummaryProvider), catalog)
            .sink(sink)
            .transcript(transcript)
            .build();
    loop_.compactor = Compactor::for_model(loop_.catalog.compaction, &loop_.model);
    let before = loop_.messages().to_vec();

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
    assert_eq!(loop_.messages(), before);
    let frames = frames.lock().unwrap();
    assert_eq!(frames.len(), 1, "the summary cost must not be lost");
    assert_eq!(frames[0]["payload"]["costUsd"], 0.0042);
}
