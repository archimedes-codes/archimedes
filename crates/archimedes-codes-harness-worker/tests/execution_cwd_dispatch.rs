use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use archimedes_codes_harness_core::catalog::{Model, ModelCatalog};
use archimedes_codes_harness_core::events::EventSink;
use archimedes_codes_harness_worker::harness::dispatch::ParentDirectories;
use archimedes_codes_harness_worker::subagent::{
    AgentNameResolution, LaunchConfig, SubagentSessionManager,
};
use archimedes_codes_harness_worker::worker::client::{WorkerHandle, WorkerInboundEvent};
use archimedes_codes_harness_worker::worker::manager::{
    ClosureHooks, CwdRegistrar, WorkerFactory, WorkerHooks, WorkerManager,
};
use archimedes_codes_harness_worker::worker::protocol::{
    StartEnv, StartMode, SubagentDispatchWire,
};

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

fn start_env(session_id: &str, identity: &str, execution: Option<&str>) -> StartEnv {
    StartEnv::from_parts(
        session_id.to_string(),
        identity.to_string(),
        StartMode::Fresh,
        None,
        model(),
        ModelCatalog {
            models: vec![model()],
            ..Default::default()
        },
        None,
        true,
        Some(vec!["bash".to_string()]),
        "/config".to_string(),
        true,
        None,
        None,
    )
    .with_execution_cwd(execution.map(str::to_string))
}

fn fixture_path() -> PathBuf {
    let exe = std::env::current_exe().expect("test binary path");
    let debug = exe
        .parent()
        .and_then(|p| p.parent())
        .expect("test binary is under target/debug/deps");
    debug.join(format!("fake_worker_core{}", std::env::consts::EXE_SUFFIX))
}

struct FakeWorker;

impl WorkerFactory for FakeWorker {
    fn spawn(
        &self,
    ) -> Result<WorkerHandle, archimedes_codes_harness_worker::worker::client::WorkerError> {
        WorkerHandle::spawn(&fixture_path())
    }
}

#[derive(Clone, Default)]
struct Events(Arc<Mutex<Vec<(String, bool, WorkerInboundEvent)>>>);

impl WorkerHooks for Events {
    fn on_event(&self, session_id: &str, is_subagent: bool, event: WorkerInboundEvent) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).push((
            session_id.to_string(),
            is_subagent,
            event,
        ));
    }

    fn on_crash(&self, _session_id: &str, _code: Option<i32>, _pid: Option<u32>) {}

    fn sink_for(&self, _parent_session_id: &str) -> Option<Arc<dyn EventSink>> {
        None
    }

    fn register_child_cwd(&self, _session_id: &str, _cwd: &str) {}
}

fn hooks(events: Events) -> Arc<dyn WorkerHooks> {
    hooks_with_registrar(events, None)
}

fn hooks_with_registrar(events: Events, registrar: Option<CwdRegistrar>) -> Arc<dyn WorkerHooks> {
    let cwd_registrar = std::sync::OnceLock::new();
    if let Some(registrar) = registrar {
        let _ = cwd_registrar.set(registrar);
    }
    Arc::new(ClosureHooks {
        on_crash: Box::new(|_, _, _| {}),
        on_event: Box::new(move |session_id, is_subagent, event| {
            events.on_event(session_id, is_subagent, event);
        }),
        sink_for: Box::new(|_| None),
        cwd_registrar,
    })
}

async fn child_session_info(events: &Events) -> serde_json::Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let found = events
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, is_subagent, _)| *is_subagent)
            .find_map(|(_, _, event)| match event {
                WorkerInboundEvent::SinkFrame { event, payload }
                    if event == "session-update"
                        && payload["update"]["sessionUpdate"] == "session_info" =>
                {
                    Some(payload["update"].clone())
                }
                _ => None,
            });
        if let Some(value) = found {
            return value;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "child start echo timed out"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn wire(parent: &str, execution: Option<&str>) -> SubagentDispatchWire {
    SubagentDispatchWire {
        id: "dispatch-1".to_string(),
        parent_session_id: parent.to_string(),
        parent_cwd: "/identity".to_string(),
        parent_execution_cwd: execution.map(str::to_string),
        parent_enabled_tools: vec!["bash".to_string()],
        agent_name: "tester".to_string(),
        name_resolution: AgentNameResolution::Matched,
        launch: LaunchConfig::default(),
        task: "task".to_string(),
        model_key: "fake/m1".to_string(),
    }
}

#[tokio::test]
async fn native_child_carries_identity_and_execution_separately() {
    let events = Events::default();
    let registered = Arc::new(Mutex::new(Vec::new()));
    let registered_hook = registered.clone();
    let registrar: CwdRegistrar = Arc::new(move |session_id, cwd| {
        registered_hook
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((session_id.to_string(), cwd.to_string()));
    });
    let manager = WorkerManager::with_hooks(
        Arc::new(FakeWorker),
        hooks_with_registrar(events.clone(), Some(registrar)),
    );
    manager
        .attach(
            "parent",
            &start_env("parent", "/identity", Some("/retained-parent")),
        )
        .await
        .expect("parent attach");
    let subagents = SubagentSessionManager::new();
    subagents.set_dispatcher(Arc::new(manager));
    let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
    let (_rx, _cancel) = subagents.dispatch_native(
        "parent",
        ParentDirectories {
            identity: Path::new("/identity"),
            execution: Path::new("/wire-execution"),
        },
        &model(),
        Vec::new(),
        "tester".to_string(),
        AgentNameResolution::Matched,
        LaunchConfig::default(),
        "task".to_string(),
        &sink,
    );
    let info = child_session_info(&events).await;
    assert_eq!(info["cwd"], "/identity");
    assert_eq!(info["executionCwd"], "/wire-execution");
    let registered = registered.lock().unwrap_or_else(|p| p.into_inner()).clone();
    assert_eq!(registered.len(), 1, "one child identity registration");
    assert_eq!(
        registered[0].1, "/identity",
        "persistence uses identity cwd"
    );
}

#[tokio::test]
async fn old_wire_uses_retained_parent_execution_then_identity() {
    let events = Events::default();
    let manager = WorkerManager::with_hooks(Arc::new(FakeWorker), hooks(events.clone()));
    manager
        .attach(
            "parent",
            &start_env("parent", "/identity", Some("/retained")),
        )
        .await
        .expect("parent attach");
    manager.dispatch_subagent("parent", wire("parent", None));
    let info = child_session_info(&events).await;
    assert_eq!(info["cwd"], "/identity");
    assert_eq!(info["executionCwd"], "/retained");
}

#[tokio::test]
async fn old_wire_without_parent_execution_falls_back_to_identity() {
    let events = Events::default();
    let manager = WorkerManager::with_hooks(Arc::new(FakeWorker), hooks(events.clone()));
    manager
        .attach("parent", &start_env("parent", "/identity", None))
        .await
        .expect("parent attach");
    manager.dispatch_subagent("parent", wire("parent", None));
    let info = child_session_info(&events).await;
    assert_eq!(info["cwd"], "/identity");
    assert_eq!(info["executionCwd"], "/identity");
}

struct NoopSink;

impl EventSink for NoopSink {
    fn emit(&self, _event: &str, _payload: serde_json::Value) {}
}
