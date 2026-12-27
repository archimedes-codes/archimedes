//! Shared test support for the worker manager's regression tests.
//!
//! Extracted from the inline `#[cfg(test)] mod tests` of `worker/client.rs`
//! (the fixtures, the `WorkerFactory` seam, the sink collectors, the
//! `StartEnv` builder and the bounded-wait helpers) so that file stays under
//! its size-ratchet baseline. The subject is UNCHANGED — the same fixtures
//! and helpers, only the module home moved. The manager's own tests
//! (`tests/mod.rs`) import these through `super::support`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::Value;

use crate::harness::catalog::{Model, ModelCatalog};
use crate::subagent::{AgentNameResolution, LaunchConfig, SubagentOutcome};
use crate::worker::client::{WorkerError, WorkerHandle, WorkerInboundEvent};
use crate::worker::manager::{WorkerFactory, WorkerManager};
use crate::worker::protocol::{StartEnv, StartMode, SubagentDispatchWire};
use archimedes_codes_harness_core::events::EventSink;

/// The test logging type aliases (the `clippy::type_complexity`
/// bound — the `Arc<StdMutex<...>>` shapes are repeated across
/// the test helpers).
pub(crate) type CrashLog = Arc<StdMutex<Vec<(String, Option<i32>, Option<u32>)>>>;
pub(crate) type EventLog = Arc<StdMutex<Vec<(String, bool, WorkerInboundEvent)>>>;
pub(crate) type SinkMap = Arc<StdMutex<HashMap<String, Arc<CollectorSink>>>>;
pub(crate) type SinkEvents = Arc<StdMutex<Vec<(String, Value)>>>;

/// The crate's OWN `fake_worker_core` fixture (S8b.1 — the body lives in
/// `crate::fixtures::worker`, the bin in `src/bin/`) — resolved through the
/// crate's ONE `target/debug` resolver (S8.3, the same re-point
/// `worker/client.rs::fixture_path` carries).
///
/// The old body derived the root from `env!("CARGO_MANIFEST_DIR").parent()`,
/// which was right in `src-tauri/` (one level under the root) and is WRONG here:
/// this crate is TWO levels down, so that expression names
/// `<root>/crates/target/debug/fake_worker`, which no build writes to. All 30
/// tests in this module spawn the fixture, so every one of them would fail with
/// `SpawnFailed(Io(ENOENT))`. `test_support::target_debug_dir()` walks up TWO
/// levels and is pinned against `current_exe()` by
/// `childproc::target_debug_dir_is_where_cargo_actually_builds`; the equality +
/// `current_exe()` asserts in `fixture_root_is_where_cargo_actually_builds` pin
/// THIS helper to it, so a wrong level count fails loudly rather than silently
/// green.
pub(crate) fn fixture_path() -> std::path::PathBuf {
    archimedes_codes_harness_core::test_support::fixture_bin("fake_worker_core")
}

/// The vacuity guard this module did not have (the lesson `childproc.rs`
/// teaches: a fixture spawner with no guard is a spawner that fails quietly).
///
/// Three halves, because a single `starts_with(<some root>)` is satisfied by the
/// broken path too — `client.rs`'s original pin proved that by passing on
/// `<root>/crates/target/debug/fake_worker`:
///   1. EQUALITY against the crate's one resolver (not a prefix);
///   2. the directory `current_exe()` proves cargo actually built into, so the
///      claim is measured against reality and not against another guess;
///   3. `is_file()`, the existence witness.
#[test]
pub(crate) fn fixture_root_is_where_cargo_actually_builds() {
    let p = fixture_path();
    // The name cargo builds on THIS platform — see the same note in
    // `worker/client.rs::fixture_path_resolves_to_the_workspace_root_target`.
    // `is_file()` below does not append an exe suffix the way `CreateProcess`
    // does, which is what reddened this witness on `windows-latest`.
    let want_name = format!("fake_worker_core{}", std::env::consts::EXE_SUFFIX);
    assert_eq!(
        p,
        archimedes_codes_harness_core::test_support::target_debug_dir().join(&want_name),
        "the fixture must resolve through the crate's ONE resolver"
    );
    let exe = std::env::current_exe().expect("a test binary has a path");
    let built_into = exe
        .parent()
        .and_then(|deps| deps.parent())
        .expect("the test binary sits under target/debug/deps");
    assert_eq!(
        p.parent(),
        Some(built_into),
        "the fixture resolves to {p:?}, but cargo built THIS test binary into \
         {built_into:?} — a fixture path that is not a sibling of the built \
         binaries spawns ENOENT (`crates/target/…` is exactly that)"
    );
    assert!(p.is_file(), "the fixture must exist: {p:?}");
}

/// The test factory (the `WorkerFactory` seam — the `fake_worker`
/// binary; production is `WorkerHandle::spawn(std::env::
/// current_exe().as_path())`).
pub(crate) struct FakeWorkerFactory;

impl WorkerFactory for FakeWorkerFactory {
    fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
        WorkerHandle::spawn(&fixture_path())
    }
}

/// A UI sink collector (the parent-scope `TauriSink` test double).
#[derive(Clone)]
pub(crate) struct CollectorSink {
    events: Arc<StdMutex<Vec<(String, Value)>>>,
}

impl CollectorSink {
    pub(crate) fn new() -> (Self, SinkEvents) {
        let events = Arc::new(StdMutex::new(Vec::new()));
        (
            Self {
                events: events.clone(),
            },
            events,
        )
    }
}

impl EventSink for CollectorSink {
    fn emit(&self, event: &str, payload: Value) {
        self.events
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((event.to_string(), payload));
    }
}

/// A test `StartEnv` (a fake model the fixture's `SubagentDispatch`
/// `model_key` — `fake/m1` — resolves against).
pub(crate) fn test_env(session_id: &str, enabled_tools: Option<Vec<String>>) -> StartEnv {
    fn model(id: &str) -> Model {
        Model {
            id: id.to_string(),
            provider: "fake".to_string(),
            base_url: "http://fake/v1".to_string(),
            api_key: "k".to_string(),
            context_window: 100_000,
            supports_tools: true,
            api: Some("openai-completions".to_string()),
            ..Default::default()
        }
    }
    StartEnv::from_parts(
        session_id.to_string(),
        "/tmp/space".to_string(),
        StartMode::Fresh,
        None,
        model("m1"),
        ModelCatalog {
            models: vec![model("m1")],
            ..Default::default()
        },
        None,
        true,
        enabled_tools,
        "/tmp/config".to_string(),
        true,
        None,
        // (issue #101) `from_parts`' new trailing arg (test fixture: no block).
        None,
    )
}

/// A `WorkerManager` on the `fake_worker` factory + the collectors
/// (`on_crash` / `on_event` / the parent-scope sink lookup).
pub(crate) fn make_manager(
    dead_bound: Option<Duration>,
) -> (WorkerManager, CrashLog, EventLog, SinkMap) {
    let crashes = Arc::new(StdMutex::new(Vec::new()));
    let events = Arc::new(StdMutex::new(Vec::new()));
    let sinks: SinkMap = Arc::new(StdMutex::new(HashMap::new()));
    let factory: Arc<dyn WorkerFactory> = Arc::new(FakeWorkerFactory);
    let crashes_c = crashes.clone();
    let events_c = events.clone();
    let sinks_c = sinks.clone();
    let manager = WorkerManager::new(
        factory,
        Arc::new(move |id: String, code: Option<i32>, pid: Option<u32>| {
            crashes_c
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push((id, code, pid));
        }),
        Arc::new(
            move |id: String, is_subagent: bool, evt: WorkerInboundEvent| {
                events_c
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push((id, is_subagent, evt));
            },
        ),
        Arc::new(move |id: &str| {
            sinks_c
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(id)
                .cloned()
                .map(|s| s as Arc<dyn EventSink>)
        }),
    );
    let manager = match dead_bound {
        Some(t) => manager.with_dead_bound(t),
        None => manager,
    };
    (manager, crashes, events, sinks)
}

/// The self-releasing PUMP STALL (`make_stalling_manager`): the park length
/// (long enough that the child writes the rest of its burst, its process
/// dies and the `exited` WATCH fires WHILE the pump is parked, short enough
/// that a wrong fix fails an assertion instead of hanging the suite) and the
/// deadline past which the gate stops parking (so a scenario whose stall was
/// never reached cannot stall twice, and cannot park forever).
///
/// `PUMP_STALL` MUST stay SHORTER than the drive's `PUMP_EXIT_GRACE`: the test
/// exists to force the pump's own exit arm, and a stall longer than the grace
/// would drive the wedged-pump FALLBACK instead — which deliberately salvages
/// the capture as-is.
pub(crate) const PUMP_STALL: Duration = Duration::from_millis(250);
pub(crate) const PUMP_STALL_DEADLINE: Duration = Duration::from_secs(10);

/// The **Dead bound** both ADR 0055 liveness tests inject (`#34`).
///
/// The arithmetic, because it is the whole point of the number:
/// - **15×** the fixture's 100 ms `LONG_STREAM_GAP`, so the drive may lose
///   fifteen consecutive frames — or the parent's read → decode → broadcast →
///   pump chain may stall fifteen frames deep — before a streaming child is
///   reaped. It used to be 300 ms, i.e. 3×, and ONE >300 ms observation gap on a
///   loaded `macos-latest` runner reddened CI with 8 of 15 frames observed.
/// - ~2× the observation lag the one recorded CI failure implies (~700 ms — seven
///   100 ms frames the parent had not seen at 1.9 s), which is the quantity that
///   actually breaks these tests: a bound sized against the CADENCE alone is
///   answering the wrong question.
/// - **HALF** the fixture's legitimate turn (30 chunks × 100 ms, and a 3.0 s
///   `IN_TOOL_HOLD`). This is what keeps both tests RED against the pre-ADR 0055
///   drive — the reaping still lands inside the child's production (streaming) or
///   inside its silent tool hold (in-tool). Raise the bound without raising the
///   fixture and the regression stops being caught — that trade is the reason both
///   moved.
pub(crate) const LIVENESS_DEAD_BOUND: Duration = Duration::from_millis(1500);

/// The one-shot pump-stall gate (the state `make_stalling_manager` closes
/// over): `armed` is flipped to `false` by the ONE frame it holds, and
/// `fired` records that the stall really happened — a test asserts it,
/// because a stall that never engaged forced no ordering at all.
pub(crate) struct StallGate {
    armed: StdMutex<bool>,
    fired: StdMutex<bool>,
    started: StdMutex<Option<std::time::Instant>>,
}

impl StallGate {
    pub(crate) fn new() -> Self {
        Self {
            armed: StdMutex::new(true),
            fired: StdMutex::new(false),
            started: StdMutex::new(None),
        }
    }

    /// Park THIS pump frame: one shot, then disarm; a bounded park, and no
    /// park at all once the deadline has passed. Returns `true` when this is
    /// the frame the gate was armed for.
    pub(crate) fn fire_once(&self) -> bool {
        if !*self.armed.lock().unwrap_or_else(|p| p.into_inner()) {
            return false;
        }
        let started = *self.started.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(t) = started {
            if t.elapsed() > PUMP_STALL_DEADLINE {
                return false;
            }
        } else {
            *self.started.lock().unwrap_or_else(|p| p.into_inner()) =
                Some(std::time::Instant::now());
        }
        *self.armed.lock().unwrap_or_else(|p| p.into_inner()) = false;
        *self.fired.lock().unwrap_or_else(|p| p.into_inner()) = true;
        // The park is BLOCKING inside the synchronous `on_event` callback —
        // the pump's own loop cannot advance while it sits here, which is
        // exactly the point: the child's queued frames stay UNCONSUMED while
        // the drive races.
        std::thread::sleep(PUMP_STALL);
        true
    }

    pub(crate) fn fired(&self) -> bool {
        *self.fired.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// `make_manager`'s shape + a ONE-SHOT pump stall: the first child frame
/// matching `stall_on` parks the pump inside the router (`on_event` runs
/// BEFORE the pump's own `match`, so parking it leaves the child's remaining
/// frames unconsumed in the client's `broadcast` ring).
///
/// This is how a test FORCES the ordering race ADR 0055 review thread 3
/// names — the client publishes the process exit through the `exited` WATCH,
/// a DIFFERENT channel from the frame `broadcast` — instead of merely
/// observing a favourable interleaving and hoping it recurs.
pub(crate) fn make_stalling_manager(
    dead_bound: Duration,
    stall_on: impl (Fn(&WorkerInboundEvent) -> bool) + Send + Sync + 'static,
    gate: Arc<StallGate>,
) -> (WorkerManager, EventLog, SinkMap) {
    let events = Arc::new(StdMutex::new(Vec::new()));
    let sinks: SinkMap = Arc::new(StdMutex::new(HashMap::new()));
    let factory: Arc<dyn WorkerFactory> = Arc::new(FakeWorkerFactory);
    let events_c = events.clone();
    let sinks_c = sinks.clone();
    let manager = WorkerManager::new(
        factory,
        Arc::new(|_id: String, _code: Option<i32>, _pid: Option<u32>| {}),
        Arc::new(
            move |id: String, is_subagent: bool, evt: WorkerInboundEvent| {
                // ONLY a child frame parks the pump, so the parent's own
                // stream — the `subagent-result-ack` included — keeps flowing
                // while the child's is stuck, and the test can still observe
                // the outcome the drive delivered.
                if is_subagent && stall_on(&evt) {
                    gate.fire_once();
                }
                events_c
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push((id, is_subagent, evt));
            },
        ),
        Arc::new(move |id: &str| {
            sinks_c
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(id)
                .cloned()
                .map(|s| s as Arc<dyn EventSink>)
        }),
    );
    (manager.with_dead_bound(dead_bound), events, sinks)
}

/// A parent-scope sink (registered under `session_id`).
pub(crate) fn register_sink(sinks: &SinkMap, session_id: &str) -> SinkEvents {
    let (sink, events) = CollectorSink::new();
    sinks
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(session_id.to_string(), Arc::new(sink));
    events
}

/// Collect the `on_event` deliveries for `session_id` (no waiting —
/// the callers bounded-wait first).
pub(crate) fn collect_now(events: &EventLog, session_id: &str) -> Vec<(bool, WorkerInboundEvent)> {
    events
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .filter(|(id, _, _)| id == session_id)
        .map(|(_, is_sub, evt)| (*is_sub, evt.clone()))
        .collect()
}

/// Bounded-wait until the `on_event` deliveries for `session_id`
/// contain a frame matching `pred` (a deadline, so a missing frame
/// is a test failure, not a hang).
pub(crate) async fn wait_for_event(
    events: &EventLog,
    session_id: &str,
    pred: impl Fn(&WorkerInboundEvent) -> bool,
) -> Vec<(bool, WorkerInboundEvent)> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let got = collect_now(events, session_id);
        if got.iter().any(|(_, e)| pred(e)) || tokio::time::Instant::now() >= deadline {
            return got;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The `SubagentResult` the supervisor sent to the requester (the
/// fixture's `subagent-result` INBOUND frame → the fixture's
/// `subagent-result-ack` `SinkFrame` — the round-trip observation
/// point; the `outcome` rides verbatim).
pub(crate) fn subagent_result_outcome(
    events: &EventLog,
    session_id: &str,
) -> Option<SubagentOutcome> {
    events
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .filter(|(id, _, _)| id == session_id)
        .find_map(|(_, _, e)| match e {
            WorkerInboundEvent::SinkFrame { event, payload } if event == "subagent-result-ack" => {
                serde_json::from_value::<SubagentOutcome>(payload["outcome"].clone()).ok()
            }
            _ => None,
        })
}

/// Dispatch a child directly with `task` (the ADR 0055 regression
/// harness — the same `dispatch_subagent` entry point the parent's
/// `SubagentDispatch` frame reaches through the pump, so the ONLY thing
/// a test supplies is the child's task; the wire shape mirrors
/// `subagent.rs`'s). The outcome reaches the parent Worker exactly as in
/// the frame-driven tests, so `subagent_result_outcome` stays the
/// observation point.
pub(crate) fn dispatch_child_task(manager: &WorkerManager, parent_session_id: &str, task: &str) {
    dispatch_child_task_with_id(manager, parent_session_id, task, "live-stream");
}

/// The same, with an explicit DISPATCH id. The `__cancel__` fixture emits
/// `SubagentCancel { id: "sub1" }`, so a cancel-driven test must dispatch
/// under `sub1` for that frame to name its drive (the cancel is routed by
/// DISPATCH id, not by child session id — `dispatch_child_task`'s
/// generated ids are unroutable from the fixture).
pub(crate) fn dispatch_child_task_with_id(
    manager: &WorkerManager,
    parent_session_id: &str,
    task: &str,
    dispatch_id: &str,
) {
    manager.dispatch_subagent(
        parent_session_id,
        SubagentDispatchWire {
            id: dispatch_id.to_string(),
            parent_session_id: parent_session_id.to_string(),
            parent_cwd: "/tmp/space".to_string(),
            parent_execution_cwd: None,
            parent_enabled_tools: vec!["bash".to_string(), "read".to_string()],
            agent_name: "tester".to_string(),
            name_resolution: AgentNameResolution::Matched,
            launch: LaunchConfig::default(),
            task: task.to_string(),
            // The RESOLVED `provider/id` key (what `subagent.rs` composes —
            // it resolves against `test_env`'s `fake/m1` catalog entry).
            model_key: "fake/m1".to_string(),
        },
    );
}

/// Bounded-wait for the child's `subagent-result-ack`, then read the
/// `SubagentOutcome` that rode it (the ack-first order is what lets a
/// caller cancel BEFORE the outcome exists).
pub(crate) async fn subagent_result_outcome_after_ack(
    events: &EventLog,
    session_id: &str,
) -> SubagentOutcome {
    let got = wait_for_event(events, session_id, |e| {
            matches!(e, WorkerInboundEvent::SinkFrame { event, .. } if event == "subagent-result-ack")
        })
        .await;
    subagent_result_outcome(events, session_id)
        .unwrap_or_else(|| panic!("the outcome rides the ack verbatim: {got:?}"))
}

/// Bounded-wait for the `subagent-closed` payload on the parent's sink
/// (`finish_subagent` emits it on EVERY exit path; the `SinkEvents`
/// collector is already registered per parent session).
pub(crate) async fn wait_for_closed(sink_events: &SinkEvents) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let got: Vec<(String, Value)> = sink_events
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some((_, payload)) = got.iter().find(|(e, _)| e == "subagent-closed") {
            return payload.clone();
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("the `subagent-closed` event never fired");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Every payload the parent's sink received under `name`, in emission
/// order (the observation point for the frames `finish_subagent` emits
/// BESIDES `subagent-closed` — the ADR 0055 `interactive-request-close`).
pub(crate) fn emitted(sink_events: &SinkEvents, name: &str) -> Vec<Value> {
    sink_events
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .filter(|(e, _)| e == name)
        .map(|(_, p)| p.clone())
        .collect()
}

/// The CHILD session id (the `subagent-session-started` payload — the
/// only frame that names the child before the teardown; a dispatch whose
/// child id the test cannot guess still gets an exact assertion).
pub(crate) async fn wait_for_child_id(sink_events: &SinkEvents) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(p) = emitted(sink_events, "subagent-session-started").first() {
            return p["sessionId"]
                .as_str()
                .expect("the started payload carries the child sessionId")
                .to_string();
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("the `subagent-session-started` event never fired");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The drive's CURRENT unanswered-gate set (sorted) — the same value
/// `finish_subagent` drains at teardown, read through the pump's `watch`.
pub(crate) fn open_gates_view(manager: &WorkerManager, child_id: &str) -> Vec<String> {
    let drives = manager
        .state
        .drives
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut ids: Vec<String> = drives
        .get(child_id)
        .expect("the drive is in flight")
        .liveness_tx
        .borrow()
        .open_gates
        .iter()
        .cloned()
        .collect();
    ids.sort();
    ids
}

/// Bounded-wait until the drive has RECORDED `id` as an unanswered gate
/// (the pump records the frame in its own `match`, which runs AFTER the
/// router delivery a test would otherwise wait on — without this the
/// cancel could win the race against the recording and the test would be
/// flaky rather than false).
pub(crate) async fn wait_for_open_gate(manager: &WorkerManager, child_id: &str, id: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        if open_gates_view(manager, child_id).iter().any(|g| g == id) {
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("the pump never recorded `{id}` as an open gate");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A `session-update` `agent_message_chunk` `SinkFrame` (the pump's
/// `SinkFrame` arm is the ONLY thing that feeds a drive, so the frame
/// shape is the one `the_subagent_capture_captures_the_final_text_from_the_sink_frames`
/// pins — the `sessionId` is the drive's own child id).
pub(crate) fn worker_sink_frame(message_id: &str, text: &str) -> WorkerInboundEvent {
    WorkerInboundEvent::SinkFrame {
        event: "session-update".to_string(),
        payload: serde_json::json!({
            "sessionId": "child-1",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "messageId": message_id,
                "content": { "type": "text", "text": text }
            }
        }),
    }
}

/// The text one `SinkFrame` carries (`None` for any other frame, or for a
/// frame with no text) — the predicate behind the delivered / skipped
/// frame assertions (it reads the frame VERBATIM out of the `EventLog`, so
/// it cannot be satisfied by anything but the frame itself).
pub(crate) fn frame_text(evt: &WorkerInboundEvent) -> Option<&str> {
    match evt {
        WorkerInboundEvent::SinkFrame { payload, .. } => {
            payload.get("update")?.get("content")?.get("text")?.as_str()
        }
        _ => None,
    }
}

/// Does this frame carry exactly `text`?
pub(crate) fn text_is(evt: &WorkerInboundEvent, text: &str) -> bool {
    frame_text(evt) == Some(text)
}

/// The drive's CURRENT captured text — the SAME `SubagentCapture`
/// `failed_with_salvage` hands the parent as the child's salvage, read
/// through the real `drives` entry (`seed_drive`'s).
pub(crate) fn captured_text(manager: &WorkerManager, child_id: &str) -> String {
    let capture = manager
        .state
        .drives
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(child_id)
        .expect("the drive is seeded")
        .capture
        .clone();
    capture.captured_text()
}
