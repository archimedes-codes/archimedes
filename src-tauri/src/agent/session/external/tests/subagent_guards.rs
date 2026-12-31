//! Guard and edge-case tests for external ACP subagent dispatch and MCP bridge.

use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use archimedes_codes_harness::definition_permission::{Action, PermissionBlock, Rules, ToolKey};
use serde_json::{json, Value};
use tokio::sync::{oneshot, watch};

use crate::agent::acp::mcp_bridge::AcpSubagentBridge;
use crate::agent::events::EventSink;
use crate::agent::harness::ModelKey;
use crate::agent::session::external::subagent::{
    build_acp_subagent_prompt, AcpChildLiveness, SubagentAcpSink,
};
use crate::agent::session::external::SessionAcpSubagentBridge;
use crate::agent::subagent::{
    AgentNameResolution, LaunchConfig, SubagentFailureReason, SubagentOutcome,
};
use crate::agent::worker::protocol::{StartEnv, StartMode, SubagentDispatchWire};
use crate::types::SessionInfo;

use super::subagent::{acp_model, setup_session_manager, TestHarness};

#[test]
fn acp_subagent_prompt_frames_system_prompt_only_when_non_empty() {
    assert_eq!(
        build_acp_subagent_prompt(None, "review diff"),
        "review diff"
    );
    assert_eq!(
        build_acp_subagent_prompt(Some("   "), "review diff"),
        "review diff"
    );
    assert_eq!(
        build_acp_subagent_prompt(Some("You are a strict reviewer."), "review diff"),
        "<instructions>\nYou are a strict reviewer.\n</instructions>\n\nreview diff"
    );
}

#[test]
fn subagent_acp_sink_captures_text_suppresses_session_closed_and_ignores_late_tool_updates() {
    let forwarded: Arc<StdMutex<Vec<(String, Value)>>> = Arc::new(StdMutex::new(Vec::new()));
    struct VecSink(Arc<StdMutex<Vec<(String, Value)>>>);
    impl EventSink for VecSink {
        fn emit(&self, event: &str, payload: Value) {
            self.0.lock().unwrap().push((event.to_string(), payload));
        }
    }

    let (liveness_tx, liveness_rx) = watch::channel(AcpChildLiveness::default());
    let sink = SubagentAcpSink::new(
        "child-1".to_string(),
        Some(Arc::new(VecSink(Arc::clone(&forwarded)))),
        liveness_tx,
    );

    sink.emit(
        "session-update",
        json!({
            "sessionId": "child-1",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "messageId": "m1",
                "content": { "type": "text", "text": "Hello reviewer!" }
            }
        }),
    );
    sink.emit(
        "session-update",
        json!({
            "sessionId": "child-1",
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc-1",
                "status": "in_progress"
            }
        }),
    );
    assert!(sink.saw_tool_activity());
    assert!(liveness_rx.borrow().in_flight.contains("tc-1"));

    sink.emit(
        "session-update",
        json!({
            "sessionId": "child-1",
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tc-1",
                "status": "completed"
            }
        }),
    );
    assert!(!liveness_rx.borrow().in_flight.contains("tc-1"));

    // A late content-only `tool_call_update` with no `status` must NOT reopen `tc-1`.
    sink.emit(
        "session-update",
        json!({
            "sessionId": "child-1",
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tc-1",
                "content": [{ "type": "text", "text": "trailing stdout" }]
            }
        }),
    );
    assert!(
        !liveness_rx.borrow().in_flight.contains("tc-1"),
        "status-less update must not reopen a finished tool in `in_flight`"
    );

    sink.emit(
        "session-closed",
        json!({ "sessionId": "child-1", "reason": "agent-exited" }),
    );
    assert_eq!(sink.captured_text(), "Hello reviewer!");
    let events = forwarded.lock().unwrap();
    assert!(!events.iter().any(|(name, _)| name == "session-closed"));
}

#[tokio::test]
async fn chat_parent_is_blocked_from_launching_acp_subagent() {
    let TestHarness {
        dir: _dir,
        space,
        db,
        sink: _sink,
        sm: _sm,
        wm,
        catalog,
    } = setup_session_manager("echo", json!({}));

    let chat_parent_id = "chat-parent-1";
    db.record_session(&SessionInfo {
        session_id: chat_parent_id.to_string(),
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
    db.record_chat_session(chat_parent_id).unwrap();

    let model = acp_model("test-acp", "gemini-4-neon");
    let parent_env = StartEnv::from_parts(
        chat_parent_id.to_string(),
        space.display().to_string(),
        StartMode::Fresh,
        None,
        model.clone(),
        catalog,
        None,
        false,
        None,
        _dir.path().display().to_string(),
        true,
        None,
        None,
    );
    let (tx, rx) = oneshot::channel();
    let wire = SubagentDispatchWire {
        id: "disp-chat-1".to_string(),
        parent_session_id: chat_parent_id.to_string(),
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
        task: "Try running external harness from Chat".to_string(),
        model_key: ModelKey::from(&model).to_string(),
    };

    wm.dispatch_subagent_with_env(
        chat_parent_id,
        parent_env,
        wire,
        "child-from-chat".to_string(),
        tx,
    );

    let outcome = tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .unwrap()
        .unwrap();
    match outcome {
        SubagentOutcome::Failed { error, reason, .. } => {
            assert_eq!(reason, SubagentFailureReason::Other);
            assert!(
                error.contains("Chat sessions"),
                "expected Chat restriction error, got: {error}"
            );
        }
        other => panic!("expected Failed for Chat parent, got {other:?}"),
    }
}

#[tokio::test]
async fn acp_subagent_with_frontmatter_permission_block_is_refused_fail_closed() {
    let TestHarness {
        dir: _dir,
        space,
        db,
        sink: _sink,
        sm: _sm,
        wm,
        catalog,
    } = setup_session_manager("echo", json!({}));

    let parent_id = "parent-perm-1";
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

    let model = acp_model("test-acp", "gemini-4-neon");
    let parent_env = StartEnv::from_parts(
        parent_id.to_string(),
        space.display().to_string(),
        StartMode::Fresh,
        None,
        model.clone(),
        catalog,
        None,
        false,
        None,
        _dir.path().display().to_string(),
        true,
        None,
        None,
    );
    let (tx, rx) = oneshot::channel();
    let wire = SubagentDispatchWire {
        id: "disp-perm-1".to_string(),
        parent_session_id: parent_id.to_string(),
        parent_cwd: space.display().to_string(),
        parent_execution_cwd: Some(space.display().to_string()),
        parent_enabled_tools: Vec::new(),
        agent_name: "restricted-reviewer".to_string(),
        name_resolution: AgentNameResolution::Matched,
        launch: LaunchConfig {
            system_prompt: None,
            model: Some("test-acp/gemini-4-neon".to_string()),
            thinking: None,
            frontmatter_thinking: None,
            tools: None,
            permission: Some(Box::new(PermissionBlock {
                tools: vec![(ToolKey::Bash, Rules::whole_tool(Action::Deny))],
            })),
        },
        task: "Inspect code".to_string(),
        model_key: ModelKey::from(&model).to_string(),
    };

    wm.dispatch_subagent_with_env(
        parent_id,
        parent_env,
        wire,
        "child-perm-blocked".to_string(),
        tx,
    );

    let outcome = tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .unwrap()
        .unwrap();
    match outcome {
        SubagentOutcome::Failed { error, .. } => {
            assert!(
                error.contains("permission rules"),
                "expected permission refusal, got: {error}"
            );
        }
        other => panic!("expected Failed for permission-restricted ACP child, got {other:?}"),
    }
}

#[tokio::test]
async fn stopping_acp_parent_cancels_mcp_dispatched_child_immediately() {
    let TestHarness {
        dir: _dir,
        space,
        db,
        sink: _sink,
        sm,
        wm,
        catalog: _catalog,
    } = setup_session_manager("cancel", json!({}));

    let parent_id = "acp-parent-stop-1";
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

    let bridge = SessionAcpSubagentBridge::new(Arc::downgrade(&sm));
    let space_clone = space.clone();
    let dispatch_task = tokio::spawn(async move {
        bridge
            .dispatch_subagent(
                parent_id,
                &space_clone,
                &space_clone,
                &[],
                json!({
                    "task": "Run forever until parent cancels",
                    "model": "test-acp/gemini-4-neon"
                }),
            )
            .await
    });

    // Wait until the child drive is registered in WorkerManager.
    tokio::time::timeout(Duration::from_secs(5), async {
        while wm.test_drive_count() == 0 {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("child drive registered");

    // Simulate parent cancellation / close via `AcpSessionManager`.
    sm.acp_manager.notify_parent_cancelled(parent_id);

    let err = tokio::time::timeout(Duration::from_secs(10), dispatch_task)
        .await
        .expect("dispatch returned promptly after parent cancel")
        .unwrap()
        .expect_err("expected parent-cancelled error");
    assert!(err.contains("parent session was cancelled"), "err={err}");

    // Ensure the child drive cleans up and does not outlive the parent.
    tokio::time::timeout(Duration::from_secs(5), async {
        while wm.test_drive_count() > 0 {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("child drive torn down after parent cancel");
}
