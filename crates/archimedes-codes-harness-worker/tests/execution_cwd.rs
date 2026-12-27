use archimedes_codes_harness_core::catalog::{Model, ModelCatalog};
use archimedes_codes_harness_core::events::EventSink;
use archimedes_codes_harness_worker::harness::dispatch::{ParentDirectories, SubagentDispatcher};
use archimedes_codes_harness_worker::subagent::{AgentNameResolution, LaunchConfig};
use archimedes_codes_harness_worker::worker::dispatch::{IpcDispatcher, SubagentWaiters};
use archimedes_codes_harness_worker::worker::protocol::{
    decode_inbound, decode_outbound, encode_inbound, encode_outbound, Inbound, Outbound,
};
use archimedes_codes_harness_worker::worker_types::{StartEnv, StartMode, SubagentDispatchWire};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

struct NoopSink;

impl EventSink for NoopSink {
    fn emit(&self, _event: &str, _payload: serde_json::Value) {}
}

fn model() -> Model {
    Model {
        id: "m1".to_string(),
        provider: "fake".to_string(),
        base_url: "http://fake/v1".to_string(),
        api_key: "k".to_string(),
        context_window: 100_000,
        max_output_tokens: None,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: false,
        thinking_levels: Vec::new(),
        api: Some("openai-completions".to_string()),
    }
}

fn start_env() -> StartEnv {
    StartEnv::from_parts(
        "s1".to_string(),
        "/identity".to_string(),
        StartMode::Fresh,
        None,
        model(),
        ModelCatalog {
            models: vec![model()],
            ..Default::default()
        },
        None,
        true,
        None,
        "/config".to_string(),
        true,
        None,
        None,
    )
}

fn dispatch_wire() -> SubagentDispatchWire {
    SubagentDispatchWire {
        id: "d1".to_string(),
        parent_session_id: "p1".to_string(),
        parent_cwd: "/identity".to_string(),
        parent_execution_cwd: Some("/execution".to_string()),
        parent_enabled_tools: Vec::new(),
        agent_name: "tester".to_string(),
        name_resolution: AgentNameResolution::Matched,
        launch: LaunchConfig::default(),
        task: "task".to_string(),
        model_key: "fake/m1".to_string(),
    }
}

#[test]
fn start_env_execution_directory_is_builder_only_and_camel_case() {
    let env = start_env();
    assert_eq!(env.execution_cwd, None);

    let env = env.with_execution_cwd(Some("/execution".to_string()));
    assert_eq!(env.cwd, "/identity");
    assert_eq!(env.execution_cwd.as_deref(), Some("/execution"));

    let line = encode_inbound(&Inbound::Start(Box::new(env.clone())));
    assert!(line.contains(r#""executionCwd":"/execution""#), "{line}");
    assert!(!line.contains("execution_cwd"), "{line}");

    let old = line.replace(r#","executionCwd":"/execution""#, "");
    assert_ne!(old, line);
    match decode_inbound(&old).expect("an old start envelope decodes") {
        Inbound::Start(old_env) => assert_eq!(old_env.execution_cwd, None),
        other => panic!("expected Start, got {other:?}"),
    }

    let misnamed = line.replace(
        r#""executionCwd":"/execution""#,
        r#""execution_cwd":"/other""#,
    );
    match decode_inbound(&misnamed).expect("unknown keys remain permissive") {
        Inbound::Start(old_env) => assert_eq!(old_env.execution_cwd, None),
        other => panic!("expected Start, got {other:?}"),
    }

    assert_eq!(
        env.with_execution_cwd(None).execution_cwd,
        None,
        "the builder replaces rather than merges the optional value"
    );
}

#[tokio::test]
async fn ipc_dispatch_populates_identity_and_execution() {
    let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel();
    let waiters: SubagentWaiters = Arc::new(Mutex::new(HashMap::new()));
    let dispatcher = IpcDispatcher::new(out_tx, waiters);
    let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
    let (_rx, _cancel) = dispatcher.dispatch(
        "p1",
        ParentDirectories {
            identity: Path::new("/identity"),
            execution: Path::new("/execution"),
        },
        &model(),
        Vec::new(),
        "tester".to_string(),
        AgentNameResolution::Matched,
        LaunchConfig::default(),
        "task".to_string(),
        &sink,
    );
    match out_rx.recv().await.expect("IPC dispatch frame") {
        Outbound::SubagentDispatch {
            parent_cwd,
            parent_execution_cwd,
            ..
        } => {
            assert_eq!(parent_cwd, "/identity");
            assert_eq!(parent_execution_cwd.as_deref(), Some("/execution"));
        }
        other => panic!("expected SubagentDispatch, got {other:?}"),
    }
}

#[test]
fn dispatch_wire_parent_execution_directory_round_trips_and_defaults() {
    let wire = dispatch_wire();
    let json = serde_json::to_string(&wire).expect("the dispatch wire encodes");
    assert!(json.contains(r#""parentCwd":"/identity""#), "{json}");
    assert!(
        json.contains(r#""parentExecutionCwd":"/execution""#),
        "{json}"
    );
    assert!(!json.contains("parent_execution_cwd"), "{json}");
    assert_eq!(
        serde_json::from_str::<SubagentDispatchWire>(&json).expect("round trip"),
        wire
    );

    let old = json.replace(r#","parentExecutionCwd":"/execution""#, "");
    assert_ne!(old, json);
    let decoded: SubagentDispatchWire =
        serde_json::from_str(&old).expect("an old dispatch wire decodes");
    assert_eq!(decoded.parent_cwd, "/identity");
    assert_eq!(decoded.parent_execution_cwd, None);

    let outbound = Outbound::SubagentDispatch {
        id: wire.id.clone(),
        parent_session_id: wire.parent_session_id.clone(),
        parent_cwd: wire.parent_cwd.clone(),
        parent_execution_cwd: wire.parent_execution_cwd.clone(),
        parent_enabled_tools: wire.parent_enabled_tools.clone(),
        agent_name: wire.agent_name.clone(),
        name_resolution: wire.name_resolution,
        launch: Box::new(wire.launch.clone()),
        task: wire.task.clone(),
        model_key: wire.model_key.clone(),
    };
    let line = encode_outbound(&outbound);
    assert!(
        line.contains(r#""parentExecutionCwd":"/execution""#),
        "{line}"
    );
    match decode_outbound(&line).expect("the dispatch frame decodes") {
        Outbound::SubagentDispatch {
            parent_cwd,
            parent_execution_cwd,
            ..
        } => {
            assert_eq!(parent_cwd, "/identity");
            assert_eq!(parent_execution_cwd.as_deref(), Some("/execution"));
        }
        other => panic!("expected SubagentDispatch, got {other:?}"),
    }

    let old_outbound = line.replace(r#","parentExecutionCwd":"/execution""#, "");
    assert_ne!(old_outbound, line);
    match decode_outbound(&old_outbound).expect("an old dispatch frame decodes") {
        Outbound::SubagentDispatch {
            parent_execution_cwd,
            ..
        } => assert_eq!(parent_execution_cwd, None),
        other => panic!("expected SubagentDispatch, got {other:?}"),
    }
}
