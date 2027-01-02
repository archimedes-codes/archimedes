//! End-to-end tests for ACP subagents (native/ACP parent → ACP subagent),
//! ACP parent → Archimedes subagents via `AcpMcpBridge`, and ACP
//! `elicitation/create` ↔ native `ask` round-tripping.

use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::oneshot;

use crate::agent::acp::mcp_bridge::{AcpMcpBridge, RegisteredAcpSession};
use crate::agent::acp::protocol::AcpMcpServer;
use crate::agent::events::EventSink;
use crate::agent::harness::{Model, ModelCatalog, ModelKey, DEFAULT_CONTEXT_WINDOW};
use crate::agent::persist::TranscriptPersister;
use crate::agent::session::builder::SessionManagerBuilder;
use crate::agent::session::external::SessionAcpSubagentBridge;
use crate::agent::subagent::{
    AgentNameResolution, LaunchConfig, SubagentFailureReason, SubagentOutcome,
};
use crate::agent::worker::protocol::{StartEnv, StartMode, SubagentDispatchWire};
use crate::storage::Db;
use crate::types::SessionInfo;

#[derive(Default)]
pub(super) struct RecordingSink(StdMutex<Vec<(String, Value)>>);

impl EventSink for RecordingSink {
    fn emit(&self, event: &str, payload: Value) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((event.to_string(), payload));
    }
}

impl RecordingSink {
    fn snapshot(&self) -> Vec<(String, Value)> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

pub(super) fn acp_model(provider: &str, id: &str) -> Model {
    Model {
        id: id.to_string(),
        provider: provider.to_string(),
        base_url: format!("acp://{provider}"),
        api_key: String::new(),
        context_window: DEFAULT_CONTEXT_WINDOW,
        max_output_tokens: None,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: true,
        thinking_levels: vec!["low".to_string(), "high".to_string()],
        api: Some("openai-completions".to_string()),
    }
}

fn fake_acp_harness_entry(id: &str, mode: &str) -> Value {
    json!({
        "id": id,
        "name": "Fake ACP",
        "command": std::env::current_exe().expect("test exe").display().to_string(),
        "args": [
            "--exact",
            "agent::session::external::tests::subagent::fake_acp_subagent_child",
            "--nocapture"
        ],
        "env": {
            "ARCHIMEDES_FAKE_ACP_SUBAGENT_MODE": mode
        },
        "enabled": true,
        "autoApprove": false,
        "models": ["gemini-4-neon"]
    })
}

/// Cross-platform fake ACP subprocess re-entered by the tests below.
#[test]
fn fake_acp_subagent_child() {
    let Ok(mode) = std::env::var("ARCHIMEDES_FAKE_ACP_SUBAGENT_MODE") else {
        return;
    };
    use std::io::{BufRead, Write};

    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut input = stdin.lock();
    let mut line = String::new();
    let mut seen_model = String::new();
    let mut seen_thought = String::new();
    let mut advertised_elicitation_form = false;
    let mut mcp_http_url: Option<(String, String)> = None;

    let write_msg = |out: &mut std::io::Stdout, msg: &Value| {
        writeln!(out, "{msg}").expect("write ACP stdout");
        out.flush().expect("flush ACP stdout");
    };

    loop {
        line.clear();
        if input.read_line(&mut line).expect("read ACP stdin") == 0 {
            return;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = serde_json::from_str(trimmed).expect("valid JSON-RPC");
        let method = msg
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let id = msg.get("id").cloned();

        match method {
            "initialize" => {
                advertised_elicitation_form =
                    msg["params"]["clientCapabilities"]["elicitation"]["form"].is_object();
                write_msg(
                    &mut stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "protocolVersion": 1,
                            "agentCapabilities": {
                                "loadSession": false,
                                "promptCapabilities": { "image": false },
                                "mcpCapabilities": { "http": true }
                            }
                        }
                    }),
                );
            }
            "session/new" => {
                if let Some(servers) = msg["params"]["mcpServers"].as_array() {
                    if let Some(s) = servers.first() {
                        let url = s["url"].as_str().unwrap_or_default().to_string();
                        let auth = s["headers"]
                            .as_array()
                            .and_then(|h| h.first())
                            .and_then(|h| h["value"].as_str())
                            .unwrap_or_default()
                            .to_string();
                        mcp_http_url = Some((url, auth));
                    }
                }
                write_msg(
                    &mut stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "sessionId": "ext-child-1",
                            "configOptions": [
                                {
                                    "id": "model",
                                    "category": "model",
                                    "currentValue": "gemini-4-neon",
                                    "options": [{ "value": "gemini-4-neon", "name": "Gemini 4 Neon" }]
                                },
                                {
                                    "id": "thought_level",
                                    "category": "thought_level",
                                    "currentValue": "low",
                                    "options": [
                                        { "value": "low", "name": "Low" },
                                        { "value": "high", "name": "High" }
                                    ]
                                }
                            ]
                        }
                    }),
                );
            }
            "session/set_config_option" => {
                let cid = msg["params"]["configId"].as_str().unwrap_or_default();
                let val = msg["params"]["value"].as_str().unwrap_or_default();
                if cid == "model" {
                    seen_model = val.to_string();
                } else if cid == "thought_level" {
                    seen_thought = val.to_string();
                }
                write_msg(
                    &mut stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": { "configOptions": [] }
                    }),
                );
            }
            "session/prompt" => {
                let prompt_id = id.unwrap();
                let prompt_text = msg["params"]["prompt"][0]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();

                if mode == "cancel" {
                    // Wait until `session/cancel` notification arrives.
                    loop {
                        line.clear();
                        if input.read_line(&mut line).expect("read cancel") == 0 {
                            return;
                        }
                        let next: Value = serde_json::from_str(line.trim()).unwrap();
                        if next.get("method").and_then(Value::as_str) == Some("session/cancel") {
                            write_msg(
                                &mut stdout,
                                &json!({
                                    "jsonrpc": "2.0",
                                    "id": prompt_id,
                                    "result": { "stopReason": "cancelled" }
                                }),
                            );
                            break;
                        }
                    }
                    continue;
                }

                if mode == "ask" {
                    assert!(
                        advertised_elicitation_form,
                        "client must advertise elicitation.form"
                    );
                    // Emit `agy acp`-shaped `elicitation/create`.
                    write_msg(
                        &mut stdout,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": "ask-req-1",
                            "method": "elicitation/create",
                            "params": {
                                "sessionId": "ext-child-1",
                                "toolCallId": "call_1",
                                "mode": "form",
                                "message": "The agent has 2 questions.",
                                "requestedSchema": {
                                    "type": "object",
                                    "properties": {
                                        "q1": {
                                            "type": "string",
                                            "title": "Pick a color",
                                            "oneOf": [
                                                { "const": "1", "title": "(Recommended) Red" },
                                                { "const": "2", "title": "Blue" }
                                            ]
                                        },
                                        "q1_other": {
                                            "type": "string",
                                            "title": "Other"
                                        },
                                        "q2": {
                                            "type": "array",
                                            "title": "Pick toppings",
                                            "items": {
                                                "anyOf": [
                                                    { "const": "1", "title": "Cheese" },
                                                    { "const": "2", "title": "Pepperoni" }
                                                ]
                                            }
                                        },
                                        "q2_other": {
                                            "type": "string",
                                            "title": "Other"
                                        }
                                    }
                                }
                            }
                        }),
                    );
                    // Read client's elicitation response.
                    line.clear();
                    input.read_line(&mut line).expect("read elicitation reply");
                    let reply: Value = serde_json::from_str(line.trim()).unwrap();
                    assert_eq!(reply["id"], "ask-req-1");
                    let reply_str = serde_json::to_string(&reply["result"]).unwrap();
                    write_msg(
                        &mut stdout,
                        &json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "ext-child-1",
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": format!("ASK_RESULT:{reply_str}") }
                                }
                            }
                        }),
                    );
                    write_msg(
                        &mut stdout,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": prompt_id,
                            "result": { "stopReason": "end_turn" }
                        }),
                    );
                    continue;
                }

                // Default `echo` mode: also verify MCP bridge recursion guard when attached.
                let mut mcp_tools_note = String::new();
                if let Some((url, auth)) = &mcp_http_url {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap();
                    let names: Vec<String> = rt.block_on(async {
                        let resp = reqwest::Client::new()
                            .post(url)
                            .header("Authorization", auth)
                            .json(&json!({
                                "jsonrpc": "2.0",
                                "id": 1,
                                "method": "tools/list",
                                "params": {}
                            }))
                            .send()
                            .await
                            .unwrap()
                            .json::<Value>()
                            .await
                            .unwrap();
                        resp["result"]["tools"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter_map(|t| t["name"].as_str().map(str::to_string))
                            .collect()
                    });
                    mcp_tools_note = format!(
                        "|mcp_has_subagent={}",
                        names.contains(&"subagent".to_string())
                    );
                }

                let reply_text = format!(
                    "REVIEW_OK|model={seen_model}|thought={seen_thought}|elicitation={advertised_elicitation_form}{mcp_tools_note}|prompt={prompt_text}"
                );
                write_msg(
                    &mut stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": "ext-child-1",
                            "update": {
                                "sessionUpdate": "agent_message_chunk",
                                "content": { "type": "text", "text": reply_text }
                            }
                        }
                    }),
                );
                write_msg(
                    &mut stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": prompt_id,
                        "result": { "stopReason": "end_turn" }
                    }),
                );
            }
            "session/close" => return,
            _ => {}
        }
    }
}

pub(super) struct TestHarness {
    pub(super) dir: TempDir,
    pub(super) space: PathBuf,
    pub(super) db: Arc<Db>,
    pub(super) sink: Arc<RecordingSink>,
    pub(super) sm: Arc<crate::agent::session::SessionManager>,
    pub(super) wm: Arc<crate::agent::worker::WorkerManager>,
    pub(super) catalog: ModelCatalog,
}

pub(super) fn setup_session_manager(mode: &str, extra_settings: Value) -> TestHarness {
    let dir = TempDir::new().unwrap();
    let space = dir.path().join("space");
    std::fs::create_dir_all(&space).unwrap();
    let db = Arc::new(Db::open(&dir.path().join("db.sqlite")).unwrap());
    let sink = Arc::new(RecordingSink::default());
    let persister = Arc::new(TranscriptPersister::new(
        Arc::clone(&db) as Arc<dyn archimedes_codes_harness::FulcrumPersistence>
    ));

    let mut settings = json!({
        "defaultModel": "test-acp/gemini-4-neon",
        "sessionNamingEnabled": false,
        "externalHarnesses": [fake_acp_harness_entry("test-acp", mode)]
    });
    if let (Some(base), Some(extra)) = (settings.as_object_mut(), extra_settings.as_object()) {
        for (k, v) in extra {
            base.insert(k.clone(), v.clone());
        }
    }
    std::fs::write(
        dir.path().join("settings.json"),
        serde_json::to_string(&settings).unwrap(),
    )
    .unwrap();

    let mut catalog = ModelCatalog::default();
    catalog.models.push(acp_model("test-acp", "gemini-4-neon"));

    let (sm, wm) = SessionManagerBuilder::new(
        dir.path().to_path_buf(),
        Arc::clone(&db),
        sink.clone(),
        persister,
    )
    .build();

    TestHarness {
        dir,
        space,
        db,
        sink,
        sm,
        wm,
        catalog,
    }
}

#[tokio::test]
async fn native_parent_dispatches_acp_reviewer_subagent_and_persists_hidden_transcript() {
    let TestHarness {
        dir: _dir,
        space,
        db,
        sink,
        sm: _sm,
        wm,
        catalog,
    } = setup_session_manager("echo", json!({}));
    let parent_id = "parent-native-1";
    db.record_session(&SessionInfo {
        session_id: parent_id.to_string(),
        cwd: space.clone(),
        capabilities: json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .unwrap();

    let parent_model = acp_model("test-acp", "gemini-4-neon");
    let parent_env = StartEnv::from_parts(
        parent_id.to_string(),
        space.display().to_string(),
        StartMode::Fresh,
        None,
        parent_model.clone(),
        catalog,
        None,
        false,
        None,
        _dir.path().display().to_string(),
        true,
        None,
        None,
    );

    let child_id = "child-reviewer-1".to_string();
    let (tx, rx) = oneshot::channel();
    let wire = SubagentDispatchWire {
        id: "disp-1".to_string(),
        parent_session_id: parent_id.to_string(),
        parent_cwd: space.display().to_string(),
        parent_execution_cwd: Some(space.display().to_string()),
        parent_enabled_tools: Vec::new(),
        agent_name: "reviewer".to_string(),
        name_resolution: AgentNameResolution::Matched,
        launch: LaunchConfig {
            system_prompt: Some("You are a careful code reviewer.".to_string()),
            model: Some("test-acp/gemini-4-neon".to_string()),
            thinking: Some("high".to_string()),
            frontmatter_thinking: None,
            tools: None,
            permission: None,
        },
        task: "Review src/main.rs".to_string(),
        model_key: ModelKey::from(&parent_model).to_string(),
    };

    wm.dispatch_subagent_with_env(parent_id, parent_env, wire, child_id.clone(), tx);

    let outcome = tokio::time::timeout(Duration::from_secs(15), rx)
        .await
        .expect("subagent settled in time")
        .expect("oneshot resolved");

    let output = match outcome {
        SubagentOutcome::Completed { output, .. } => output,
        other => panic!("expected Completed, got {other:?}"),
    };
    assert!(output.contains("REVIEW_OK"), "output={output}");
    assert!(output.contains("model=gemini-4-neon"), "output={output}");
    assert!(output.contains("thought=high"), "output={output}");
    assert!(output.contains("elicitation=true"), "output={output}");
    assert!(
        output.contains("mcp_has_subagent=false"),
        "ACP subagent must not receive subagent MCP tool: {output}"
    );
    assert!(
        output.contains("<instructions>\nYou are a careful code reviewer."),
        "output={output}"
    );
    assert!(output.contains("Review src/main.rs"), "output={output}");

    // Verify lifecycle events: started + completed, NO session-closed for child.
    let events = sink.snapshot();
    assert!(events.iter().any(|(e, p)| {
        e == "subagent-session-started"
            && p["sessionId"] == child_id
            && p["agentName"] == "reviewer"
            && p["model"] == "test-acp/gemini-4-neon"
    }));
    assert!(events.iter().any(|(e, p)| {
        e == "subagent-closed" && p["sessionId"] == child_id && p["status"] == "completed"
    }));
    assert!(
        !events
            .iter()
            .any(|(e, p)| e == "session-closed" && p["sessionId"] == child_id),
        "session-closed must never fire for a child id"
    );

    // Verify hidden DB session row + parent link + persisted transcript.
    let row = db.session(&child_id).unwrap().expect("child row recorded");
    assert!(row.is_subagent);
    assert!(
        !db.set_session_parent_if_unset(&child_id, "other-parent")
            .unwrap(),
        "parent_session_id must already be stamped to parent_id"
    );
    let binding = db.session_harness(&child_id).unwrap().unwrap();
    assert_eq!(binding.harness_id.as_deref(), Some("test-acp"));
    let msgs = db.messages_for(&child_id).unwrap();
    assert!(
        msgs.iter()
            .any(|m| m.kind == "user" && m.payload_json.contains("Review src/main.rs")),
        "expected persisted child user task row, got {msgs:?}"
    );
    assert!(
        msgs.iter()
            .any(|m| m.kind == "agent-text" && m.payload_json.contains("REVIEW_OK")),
        "expected persisted child transcript row, got {msgs:?}"
    );
}

#[tokio::test]
async fn acp_subagent_elicitation_ask_roundtrips_through_session_manager() {
    let TestHarness {
        dir: _dir,
        space,
        db,
        sink,
        sm,
        wm,
        catalog,
    } = setup_session_manager("ask", json!({}));
    let parent_id = "parent-ask-1";
    db.record_session(&SessionInfo {
        session_id: parent_id.to_string(),
        cwd: space.clone(),
        capabilities: json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .unwrap();

    let parent_model = acp_model("test-acp", "gemini-4-neon");
    let parent_env = StartEnv::from_parts(
        parent_id.to_string(),
        space.display().to_string(),
        StartMode::Fresh,
        None,
        parent_model.clone(),
        catalog,
        None,
        false,
        None,
        _dir.path().display().to_string(),
        true,
        None,
        None,
    );

    let child_id = "child-ask-1".to_string();
    let (tx, rx) = oneshot::channel();
    let wire = SubagentDispatchWire {
        id: "disp-ask-1".to_string(),
        parent_session_id: parent_id.to_string(),
        parent_cwd: space.display().to_string(),
        parent_execution_cwd: Some(space.display().to_string()),
        parent_enabled_tools: Vec::new(),
        agent_name: "reviewer".to_string(),
        name_resolution: AgentNameResolution::Matched,
        launch: LaunchConfig {
            system_prompt: None,
            model: Some("test-acp/gemini-4-neon".to_string()),
            thinking: None,
            frontmatter_thinking: None,
            tools: None,
            permission: None,
        },
        task: "Ask me two questions".to_string(),
        model_key: ModelKey::from(&parent_model).to_string(),
    };

    wm.dispatch_subagent_with_env(parent_id, parent_env, wire, child_id.clone(), tx);

    // Wait for the child's `interactive-request` (`method: "ask"`) to arrive.
    let ask_event = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some((_, payload)) = sink.snapshot().into_iter().find(|(e, p)| {
                e == "interactive-request" && p["sessionId"] == child_id && p["method"] == "ask"
            }) {
                return payload;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("interactive-request emitted for ACP elicitation");

    let request_id = ask_event["requestId"].as_str().unwrap().to_string();
    let questions = ask_event["params"]["questions"].as_array().unwrap();
    assert_eq!(questions.len(), 2);
    assert_eq!(questions[0]["question"], "Pick a color");
    assert_eq!(questions[0]["recommended"], 0);
    assert_eq!(questions[1]["question"], "Pick toppings");
    assert_eq!(questions[1]["multi"], true);

    // Answer through the normal SessionManager interactive response path.
    let hit = sm
        .respond_interactive_request(
            &child_id,
            &request_id,
            json!({
                "cancelled": false,
                "results": [
                    { "id": "q1", "selectedOptions": ["Red - crimson"] },
                    { "id": "q2", "selectedOptions": ["Cheese", "Pepperoni"], "customInput": "Olives" }
                ]
            }),
        )
        .await
        .unwrap();
    assert!(hit, "SessionManager must resolve pending ACP elicitation");

    let outcome = tokio::time::timeout(Duration::from_secs(10), rx)
        .await
        .expect("child completed after answer")
        .unwrap();
    let output = match outcome {
        SubagentOutcome::Completed { output, .. } => output,
        other => panic!("expected Completed, got {other:?}"),
    };
    let json_part = output
        .strip_prefix("ASK_RESULT:")
        .expect("echoed ASK_RESULT prefix");
    let parsed: Value = serde_json::from_str(json_part).unwrap();
    assert_eq!(
        parsed,
        json!({
            "action": "accept",
            "content": {
                "q1": "1",
                "q1_other": "crimson",
                "q2": ["1", "2"],
                "q2_other": "Olives"
            }
        })
    );
    assert!(sink.snapshot().iter().any(|(e, p)| {
        e == "interactive-request-close"
            && p["sessionId"] == child_id
            && p["requestId"] == request_id
    }));
}

#[tokio::test]
async fn cancelling_acp_subagent_stops_child_and_returns_cancelled() {
    let TestHarness {
        dir: _dir,
        space,
        db,
        sink,
        sm: _sm,
        wm,
        catalog,
    } = setup_session_manager("cancel", json!({}));
    let parent_id = "parent-cancel-1";
    db.record_session(&SessionInfo {
        session_id: parent_id.to_string(),
        cwd: space.clone(),
        capabilities: json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .unwrap();

    let parent_model = acp_model("test-acp", "gemini-4-neon");
    let parent_env = StartEnv::from_parts(
        parent_id.to_string(),
        space.display().to_string(),
        StartMode::Fresh,
        None,
        parent_model.clone(),
        catalog,
        None,
        false,
        None,
        _dir.path().display().to_string(),
        true,
        None,
        None,
    );

    let child_id = "child-cancel-1".to_string();
    let (tx, rx) = oneshot::channel();
    let wire = SubagentDispatchWire {
        id: "disp-cancel-1".to_string(),
        parent_session_id: parent_id.to_string(),
        parent_cwd: space.display().to_string(),
        parent_execution_cwd: Some(space.display().to_string()),
        parent_enabled_tools: Vec::new(),
        agent_name: "reviewer".to_string(),
        name_resolution: AgentNameResolution::Matched,
        launch: LaunchConfig {
            system_prompt: None,
            model: Some("test-acp/gemini-4-neon".to_string()),
            thinking: None,
            frontmatter_thinking: None,
            tools: None,
            permission: None,
        },
        task: "Long task".to_string(),
        model_key: ModelKey::from(&parent_model).to_string(),
    };

    wm.dispatch_subagent_with_env(parent_id, parent_env, wire, child_id.clone(), tx);

    // Wait briefly until the child session is live, then cancel via WorkerManager.
    tokio::time::sleep(Duration::from_millis(300)).await;
    wm.cancel_subagent(&child_id);

    let outcome = tokio::time::timeout(Duration::from_secs(10), rx)
        .await
        .expect("cancelled child settled")
        .unwrap();
    assert!(
        matches!(
            outcome,
            SubagentOutcome::Failed {
                reason: SubagentFailureReason::Cancelled,
                ..
            }
        ),
        "expected Cancelled, got {outcome:?}"
    );
    assert!(sink.snapshot().iter().any(|(e, p)| {
        e == "subagent-closed"
            && p["sessionId"] == child_id
            && p["status"] == "failed"
            && p["reason"] == "cancelled"
    }));
}

#[tokio::test]
async fn acp_parent_lists_and_dispatches_reviewer_subagent_via_mcp_bridge() {
    let TestHarness {
        dir: _dir,
        space,
        db,
        sink: _sink,
        sm,
        wm: _wm,
        catalog: _catalog,
    } = setup_session_manager(
        "echo",
        json!({
            "agentOverrides": {
                "acp_test_reviewer": {
                    "model": "test-acp/gemini-4-neon",
                    "thinking": "high"
                }
            }
        }),
    );

    // Create a space-level agent definition with a hermetic name so host
    // user-level agents in `$HOME` never shadow it.
    let agents_dir = space.join(".agents").join("agents");
    std::fs::create_dir_all(&agents_dir).unwrap();
    std::fs::write(
        agents_dir.join("acp_test_reviewer.md"),
        "---\nname: acp_test_reviewer\ndescription: Thorough code reviewer\n---\n\nAlways check edge cases.\n",
    )
    .unwrap();

    let parent_id = "acp-parent-1";
    db.record_session(&SessionInfo {
        session_id: parent_id.to_string(),
        cwd: space.clone(),
        capabilities: json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .unwrap();

    let bridge = AcpMcpBridge::start().await.unwrap();
    let subagent_bridge = Arc::new(SessionAcpSubagentBridge::new(Arc::downgrade(&sm)));
    let (token, AcpMcpServer::Http { url, .. }) = bridge.register(RegisteredAcpSession {
        session_id: parent_id.to_string(),
        identity_cwd: space.clone(),
        execution_cwd: space.clone(),
        db: Arc::clone(&db),
        enabled_tools: Vec::new(),
        sink: None,
        is_subagent: false,
        subagent_bridge: Some(subagent_bridge),
        app_data_dir: None,
        mail_workspace_cwd_keys: None,
    });

    let client = reqwest::Client::new();

    // 1. tools/list exposes both `list_agents` and `subagent`.
    let list_resp: Value = client
        .post(&url)
        .bearer_auth(&token)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let names: Vec<&str> = list_resp["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(
        names.contains(&"list_agents"),
        "missing list_agents: {names:?}"
    );
    assert!(names.contains(&"subagent"), "missing subagent: {names:?}");

    // 2. tools/call `list_agents` reports `acp_test_reviewer` with its ACP model override.
    let agents_resp: Value = client
        .post(&url)
        .bearer_auth(&token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "list_agents", "arguments": {} }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(agents_resp["result"]["isError"], false);
    let list_text = agents_resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(
        list_text.contains("acp_test_reviewer"),
        "list_text={list_text}"
    );
    assert!(
        list_text.contains("test-acp/gemini-4-neon"),
        "list_text={list_text}"
    );

    // 3. tools/call `subagent` dispatches `acp_test_reviewer` on the ACP harness and returns its output.
    let dispatch_resp: Value = client
        .post(&url)
        .bearer_auth(&token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "subagent",
                "arguments": {
                    "agentName": "acp_test_reviewer",
                    "task": "Inspect the ACP subagent diff"
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        dispatch_resp["result"]["isError"], false,
        "resp={dispatch_resp}"
    );
    let out_text = dispatch_resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(out_text.contains("REVIEW_OK"), "out_text={out_text}");
    assert!(
        out_text.contains("model=gemini-4-neon"),
        "out_text={out_text}"
    );
    assert!(out_text.contains("thought=high"), "out_text={out_text}");
    assert!(
        out_text.contains("Always check edge cases."),
        "out_text={out_text}"
    );
    assert!(
        out_text.contains("Inspect the ACP subagent diff"),
        "out_text={out_text}"
    );
}
