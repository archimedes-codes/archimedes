use super::*;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::core_tool::{CoreToolExecutor, ScriptAccess};
use crate::harness::catalog::CompactionConfig;
use crate::harness::provider::Usage;

struct ScriptedCoreProvider {
    calls: Arc<AtomicUsize>,
    scripts: Vec<Vec<ProviderEvent>>,
    seen_tools: Arc<StdMutex<Vec<Vec<String>>>>,
}

#[async_trait::async_trait]
impl Provider for ScriptedCoreProvider {
    async fn complete(
        &self,
        req: &ModelRequest,
    ) -> Result<futures_util::stream::BoxStream<'static, ProviderEvent>, ProviderError> {
        tokio::task::yield_now().await;
        self.seen_tools
            .lock()
            .unwrap()
            .push(req.tools.iter().map(|t| t.name.clone()).collect());
        let idx = self.calls.fetch_add(1, Ordering::SeqCst);
        let events = self
            .scripts
            .get(idx)
            .or_else(|| self.scripts.last())
            .cloned()
            .unwrap_or_default();
        Ok(futures_util::stream::iter(events).boxed())
    }
}

struct MailSearchTool {
    calls: Arc<AtomicUsize>,
}

impl CoreToolExecutor for MailSearchTool {
    fn execute(
        &self,
        ctx: &ToolContext,
        params: Value,
    ) -> Pin<Box<dyn Future<Output = ToolResult> + Send>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        ctx.emit_tool_execution_update(
            "mail-1",
            "search_mail",
            params.clone(),
            json!({ "progress": "scanning inbox" }),
        );
        let q = params
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Box::pin(async move {
            if q.is_empty() {
                ToolResult::fail("search_mail: missing `query` parameter".into(), None)
            } else {
                ToolResult::ok_text(format!("Found 2 messages matching '{q}'"), None)
            }
        })
    }
}

struct DenySendMailGate;

impl ToolGate for DenySendMailGate {
    fn check(
        &self,
        call: &ToolCall,
        _turn: &CancellationToken,
    ) -> Pin<Box<dyn Future<Output = GateVerdict> + Send>> {
        let deny = call.name == "send_mail";
        Box::pin(async move {
            if deny {
                GateVerdict::Deny(ToolResult::fail("user declined sending mail".into(), None))
            } else {
                GateVerdict::Allow
            }
        })
    }
}

fn test_model() -> Model {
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
        thinking_levels: vec![],
        api: Some("openai-completions".into()),
    }
}

fn test_catalog() -> ModelCatalog {
    ModelCatalog {
        models: vec![test_model()],
        default_model: Some("test/test-model".into()),
        compaction: CompactionConfig::default(),
    }
}

fn mail_search_entry(calls: Arc<AtomicUsize>) -> CoreToolEntry {
    CoreToolEntry::new(
        ToolSpec {
            name: "search_mail".into(),
            description: "Search user's mail inbox.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" }
                },
                "required": ["query"]
            }),
        },
        Arc::new(MailSearchTool { calls }),
        ScriptAccess::Allowed,
    )
}

#[tokio::test]
async fn in_process_mobile_chat_and_mail_tool_round_trip() {
    let provider_calls = Arc::new(AtomicUsize::new(0));
    let mail_calls = Arc::new(AtomicUsize::new(0));
    let seen_tools = Arc::new(StdMutex::new(Vec::new()));

    let provider = ScriptedCoreProvider {
        calls: Arc::clone(&provider_calls),
        seen_tools: Arc::clone(&seen_tools),
        scripts: vec![
            vec![
                ProviderEvent::ToolCall(ToolCall {
                    id: "tc-1".into(),
                    name: "search_mail".into(),
                    arguments: json!({ "query": "flight" }),
                    defect: None,
                }),
                ProviderEvent::Usage(
                    Usage {
                        input_tokens: 100,
                        output_tokens: 20,
                    },
                    Some(0.002),
                ),
                ProviderEvent::Done(FinishReason::ToolCalls),
            ],
            vec![
                ProviderEvent::TextDelta("You have 2 flight emails.".into()),
                ProviderEvent::Usage(
                    Usage {
                        input_tokens: 150,
                        output_tokens: 10,
                    },
                    Some(0.001),
                ),
                ProviderEvent::Done(FinishReason::Stop),
            ],
        ],
    };

    let (loop_, mut handles) =
        CoreAgentLoop::builder("mob-1", test_model(), Box::new(provider), test_catalog())
            .system_prompt("You are Archimedes Mobile.")
            .tool(mail_search_entry(Arc::clone(&mail_calls)))
            .with_todo(Arc::new(TodoStore::new()))
            .build();

    let task = tokio::spawn(loop_.run());
    handles
        .send_prompt("Find my flight emails", vec![])
        .await
        .unwrap();
    handles.settle_rx.changed().await.unwrap();
    assert_eq!(*handles.settle_rx.borrow(), 1);
    handles.close();
    task.await.unwrap();

    assert_eq!(provider_calls.load(Ordering::SeqCst), 2);
    assert_eq!(mail_calls.load(Ordering::SeqCst), 1);

    let mut saw_text = false;
    let mut saw_update = false;
    while let Ok(ev) = handles.events_rx.try_recv() {
        match ev {
            RpcEvent::message_update {
                assistant_message_event,
                ..
            } if assistant_message_event["delta"] == "You have 2 flight emails." => {
                saw_text = true;
            }
            RpcEvent::tool_execution_update { tool_name, .. } if tool_name == "search_mail" => {
                saw_update = true;
            }
            _ => {}
        }
    }
    assert!(saw_text, "expected final assistant text delta");
    assert!(saw_update, "expected live tool_execution_update");
    let tools_seen = seen_tools.lock().unwrap();
    assert!(tools_seen[0].contains(&"search_mail".to_string()));
    assert!(tools_seen[0].contains(&"manage_todo_list".to_string()));
}

#[tokio::test]
async fn refusal_cap_stops_repeated_bad_calls_but_never_caps_user_gate_denial() {
    // 1) Repeated missing required param -> capped after 4 provider calls
    let provider_calls = Arc::new(AtomicUsize::new(0));
    let mail_calls = Arc::new(AtomicUsize::new(0));
    let provider = ScriptedCoreProvider {
        calls: Arc::clone(&provider_calls),
        seen_tools: Arc::new(StdMutex::new(Vec::new())),
        scripts: vec![vec![
            ProviderEvent::ToolCall(ToolCall {
                id: "tc-bad".into(),
                name: "search_mail".into(),
                arguments: json!({}),
                defect: None,
            }),
            ProviderEvent::Done(FinishReason::ToolCalls),
        ]],
    };
    let (loop_, mut handles) =
        CoreAgentLoop::builder("mob-cap", test_model(), Box::new(provider), test_catalog())
            .tool(mail_search_entry(mail_calls))
            .build();
    let task = tokio::spawn(loop_.run());
    handles.send_prompt("loop", vec![]).await.unwrap();
    handles.settle_rx.changed().await.unwrap();
    handles.close();
    task.await.unwrap();

    assert_eq!(
        provider_calls.load(Ordering::SeqCst),
        (MAX_IDENTICAL_REFUSAL_RUNS + 1) as usize
    );
    let mut saw_capped = false;
    while let Ok(ev) = handles.events_rx.try_recv() {
        if matches!(ev, RpcEvent::turn_capped) {
            saw_capped = true;
        }
    }
    assert!(
        saw_capped,
        "identical missing-param loop must emit turn_capped"
    );

    // 2) Repeated gate denials -> NOT capped
    let provider_calls = Arc::new(AtomicUsize::new(0));
    let send_mail_entry = CoreToolEntry::new(
        ToolSpec {
            name: "send_mail".into(),
            description: "Send email".into(),
            parameters: json!({
                "type": "object",
                "properties": { "to": { "type": "string" } },
                "required": ["to"]
            }),
        },
        Arc::new(crate::core_tool::DetachedHostTool::new("send_mail")),
        ScriptAccess::Allowed,
    );
    let deny_call = vec![
        ProviderEvent::ToolCall(ToolCall {
            id: "tc-send".into(),
            name: "send_mail".into(),
            arguments: json!({}),
            defect: None,
        }),
        ProviderEvent::Done(FinishReason::ToolCalls),
    ];
    let provider = ScriptedCoreProvider {
        calls: Arc::clone(&provider_calls),
        seen_tools: Arc::new(StdMutex::new(Vec::new())),
        scripts: vec![
            deny_call.clone(),
            deny_call.clone(),
            deny_call.clone(),
            deny_call.clone(),
            deny_call,
            vec![
                ProviderEvent::TextDelta("Okay, I will not send it.".into()),
                ProviderEvent::Done(FinishReason::Stop),
            ],
        ],
    };
    let (loop_, mut handles) =
        CoreAgentLoop::builder("mob-gate", test_model(), Box::new(provider), test_catalog())
            .tool(send_mail_entry)
            .gate(Arc::new(DenySendMailGate))
            .build();
    let task = tokio::spawn(loop_.run());
    handles.send_prompt("send", vec![]).await.unwrap();
    handles.settle_rx.changed().await.unwrap();
    handles.close();
    task.await.unwrap();

    assert_eq!(provider_calls.load(Ordering::SeqCst), 6);
    while let Ok(ev) = handles.events_rx.try_recv() {
        assert!(
            !matches!(ev, RpcEvent::turn_capped),
            "gate denial must never trigger turn_capped"
        );
    }
}
