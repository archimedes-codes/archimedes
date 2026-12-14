//! A causal-ordering instrument over the PARENT's inbound log — the one
//! measurement that separates the two surviving explanations for the empty
//! subagent capture (card #116).
//!
//! # The two candidates, and why this file exists
//!
//! `the_definition_permission_deny_refuses_the_child_real_worker` and
//! `subagent_dispatch_end_to_end_real_workers` fail intermittently with "the
//! subagent settled with no output". Two feed-side mechanisms still explain it
//! and are consistent with everything measured so far:
//!
//! **(A) `Lagged` on the parent's 256-slot broadcast.** `run_pump_loop`'s
//! `RecvError::Lagged` arm is the only place a frame is discarded in normal
//! operation. Its `diagnostics::record` line names a *count* and a session id —
//! never which frame — and the channel is unarmed in these tests, so nothing
//! observes it.
//!
//! **(B) The child's two stdout writers reorder.** `write_frame`
//! (`src/worker/mod.rs`) calls `stamp_outbound` — which takes the next value
//! from a shared `Arc<AtomicU64>` — **outside** the per-line stdout mutex, and
//! the spawned pump task stamps before it locks too. The numbers are unique and
//! the counter is monotonic, but **enqueue order is not write order**: task X can
//! take `frameSeq=7`, task Y can take `8`, and Y can write first. The `SinkFrame`
//! carrying the answer text (written by the main loop's `outbound_rx` arm) and
//! the `Event` carrying `agent_settled` (written by the pump task) travel through
//! two different channels into the same stdout.
//!
//! **(A) and (B) make opposite predictions**, and that is the discriminator: a
//! lag *discards* a frame (it is absent from the parent's feed), while a
//! reordering *preserves every frame but changes their order* — the answer frame
//! is present, and numbered *after* the settle frame. No existing test can see
//! either: the monotonicity pin in `worker_smoke.rs`
//! (`every_frame_after_start_carries_a_monotonic_frame_seq`) asserts contiguity,
//! which a reordering preserves (writing 7 then 8 in either order still yields the
//! set {7,8}), and nothing at all asserts that a causally-preceding frame precedes
//! its successor on the wire. **So this file must not assert contiguity as its
//! headline** — that would be a duplicate pin proving nothing.
//!
//! # Why the vantage point is the PARENT's inbound log, not a reader on the
//! child's stdout
//!
//! Both halves matter; without them the design looks either magical or unrelated
//! to the bug.
//!
//! **(1) The validity inference — log order IS the capture feed's order.** The
//! parent's stdout read task (`src/worker/client.rs`, inside
//! `WorkerHandle::spawn`) is **one sequential loop**: read a line →
//! `decode_outbound` → `route_outbound` → `events_tx2.send(evt)`, in read order,
//! with no reordering between the read and the send; and a `broadcast` with a
//! single receiver preserves order. The same task logs **every inbound line
//! verbatim** (`debuglog::log_truncated("←", &l)`, where `l` is the child's raw
//! stdout line) at the top of that iteration. So **the order lines appear in
//! `supervisor.log` is the order `feed_capture` processes them**, and an ordering
//! violation there is an ordering violation in the capture feed. That is an
//! inference from a measured fact, not an assumption, and `debuglog::init` being
//! `pub` is why no harness surgery or engine change is needed.
//!
//! **(2) Teeing the child's stdout would be worse, not just harder.** It would
//! need a second reader on a pipe the engine already owns (a custom
//! `WorkerFactory`), and it would sit *upstream* of the very stage this instrument
//! cannot observe — so the log site is both simpler and strictly better placed.
//! This file therefore tees nothing, duplicates no pipe, and defines no factory
//! beyond the real-binary one. It also does NOT go through
//! `src-tauri/src/bin/fake_worker.rs`: that file's module header claims this
//! flake family spawns it, which is a documentation defect — both flaking tests
//! spawn the REAL binary (`env!("CARGO_BIN_EXE_archimedes")`), so aiming at
//! `fake_worker`'s scripted scenarios would aim at the wrong process.
//!
//! # The instrument's honest blind spot
//!
//! Both mechanisms that *discard* a frame do so **after** this log point:
//! `Lagged` on the parent's 256-slot broadcast, and `feed_capture`'s silent
//! `let Some(drive) = drives.get_mut(session_id) else { return; };` (no log on any
//! channel — the least-instrumented drop site in the engine). So this instrument
//! sees **reordering** (candidate B) and **cannot** see a **drop**. That is not a
//! defect to hide; it is the other half of the discriminator: **a clean inbound log
//! paired with an empty parent outcome localises the loss INSIDE the parent, past
//! the log point.** The three-way reading (B = an ordering violation; A and the
//! silent-drop site = a clean log but an empty outcome) is what the plan's
//! prediction table encodes, and a reordering alone must never be read as
//! "case closed".
//!
//! # Sensitivity
//!
//! A pin that passes on the broken thing is worse than no pin, so this file's
//! assertion is mutated before it is trusted: inverting its comparison reddens a
//! correctly-ordered wire (mutation 1, local to this file, reverted). The
//! engine-side mutation that forces stamp order to equal write order is NOT run
//! here — it needs a `[patch.crates-io]` redirect over shared host state, and
//! wave 1 has a sibling building.
//!
//! # Why a NEW file rather than a test in `worker_e2e.rs`
//!
//! `worker_e2e.rs` is at its ratchet ceiling: `scripts/file-size-baseline-test.txt`
//! ledgered it at 2496 code lines and it measures exactly that, so the
//! "a baselined file may not grow by even one code line" rule leaves no room. A
//! new auto-discovered integration target is the shape the flake registry already
//! recommends for this family, and it leaves the reddening file untouched.
//!
//! # What this run says, and what it does not
//!
//! Ten consecutive local runs (one recorded loop command) each saw BOTH kinds and
//! found NO violation: the child's two answer chunks were logged at `frameSeq`
//! 8 and 11/12, and its `agent_settled` at 21 — 13 to 9 higher — with `frameSeq`
//! 37 for the parent's own settle. `skipped = 0` every time, i.e. no inbound line
//! was cut mid-JSON on this fixture's wire, so the skip path is implemented and
//! counted but was **not exercised by a real truncated line** here.
//!
//! So the honest reading of a green run is narrow. This instrument is proven
//! able to FIRE (mutation 1 reddens it) and proven to have seen both kinds, which
//! is the first line of defence against a vacuous green — but it is NOT proven
//! sensitive to candidate (B), because nothing here forces the child to reorder.
//! That proof is the engine-side mutation (forcing `stamp_outbound` inside the
//! stdout lock via a temporary `[patch.crates-io]` over a writable copy of the
//! extract), and it is deliberately NOT run in this file: it mutates state shared
//! by every cargo build on the host, and wave 1 has a sibling building.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use archimedes_lib::agent::debuglog;
use archimedes_lib::agent::harness::catalog::{Model, ModelCatalog};
use archimedes_lib::agent::worker::client::{WorkerError, WorkerHandle, WorkerInboundEvent};
use archimedes_lib::agent::worker::manager::{WorkerFactory, WorkerManager};
use archimedes_lib::agent::worker::protocol::{DesktopConfig, StartEnv};
use archimedes_lib::agent::{EventSink, TranscriptPersister};
use archimedes_lib::storage::Db;
use serde_json::Value;
use tokio::sync::mpsc;
use wiremock::matchers::{body_string_contains, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The REAL-binary factory (the production factory shape — the `exe` path is the
/// built `archimedes` binary, NOT the `fake_worker`). Copied from
/// `worker_e2e.rs`; the two flaking tests this instrument serves spawn exactly
/// this process.
struct RealWorkerFactory;

impl WorkerFactory for RealWorkerFactory {
    fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
        WorkerHandle::spawn(Path::new(env!("CARGO_BIN_EXE_archimedes")))
    }
}

/// A unique temp dir, OWNED (#96 task 06): the dir and everything in it is
/// removed when the guard drops.
fn temp_dir() -> archimedes_lib::test_support::ScratchDir {
    archimedes_lib::test_support::ScratchDir::in_env_temp("capture-ordering-", "scratch")
}

/// A wiremock-backed OpenAI-compatible model.
///
/// ⚠ THE CASING TRAP (`worker_smoke.rs`'s doc records it): `StartEnv` is
/// camelCase on the wire but `Model` / `ModelCatalog` carry **no** `rename_all`,
/// so their fields are snake_case. A camelCase `model` block fails to decode, the
/// Worker drops the line permissively, and the test silently sees ZERO frames —
/// a vacuous green. Building the struct and letting serde emit it is why this
/// helper exists.
fn wire_model(server: &MockServer, id: &str) -> Model {
    Model {
        id: id.to_string(),
        provider: "fake".to_string(),
        base_url: server.uri(),
        api_key: "sk-test".to_string(),
        context_window: 128_000,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: false,
        thinking_levels: Vec::new(),
        api: Some("openai-completions".to_string()),
    }
}

/// Mount a canned `text/event-stream` response on the mock server.
///
/// DUPLICATED, NOT EXTRACTED, on purpose (Decision 7): `mount_sse` is already
/// defined file-locally in both `worker_e2e.rs` and `provider.rs`. A shared
/// test-util crate would touch two more existing test files and their ledger
/// entries, so this is a third small copy.
async fn mount_sse(server: &MockServer, body: &str) {
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(body.to_string(), "text/event-stream"),
        )
        .mount(server)
        .await;
}

/// Mount two canned streams: the `tool-result` turn's request (whose body carries
/// a `"role":"tool"` message) gets `second`, the FIRST request gets `first`.
/// Wiremock 0.6 routes an overlapping match to the FIRST mounted mock, so the
/// body-matched mock is mounted first.
///
/// DUPLICATED, NOT EXTRACTED — same reason as `mount_sse`.
async fn mount_two_request_streams(server: &MockServer, first: &str, second: &str) {
    // The tool-result turn (mounted FIRST — wins the overlapping match).
    Mock::given(method("POST"))
        .and(body_string_contains("\"role\":\"tool\""))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(second.to_string(), "text/event-stream"),
        )
        .mount(server)
        .await;
    // The first request (no tool message in the body yet).
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(first.to_string(), "text/event-stream"),
        )
        .mount(server)
        .await;
}

/// A recording `EventSink` (the parent-scope sink test double).
#[derive(Clone)]
struct RecSink {
    tx: mpsc::UnboundedSender<(String, Value)>,
}

impl EventSink for RecSink {
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.tx.send((event.to_string(), payload));
    }
}

/// The run's collectors: every routed inbound frame of the PARENT process (tagged
/// with the delivery id `worker_e2e.rs`'s harness calls `is_subagent`) and the
/// parent-scope sink emissions.
struct Harness {
    manager: WorkerManager,
    /// The transcript `Db`, held so its SQLite handle OUTLIVES the persister and
    /// the dir it lives in — nothing in this file reads it back, and that is
    /// deliberate (the instrument observes the inbound log, not the transcript).
    #[allow(dead_code)]
    db: Arc<Db>,
    persister: Arc<TranscriptPersister>,
    events: mpsc::UnboundedReceiver<(String, bool, WorkerInboundEvent)>,
    sink: mpsc::UnboundedReceiver<(String, Value)>,
    collected_events: Vec<(String, bool, WorkerInboundEvent)>,
    collected_sink: Vec<(String, Value)>,
    /// The `Db` dir, LAST field on purpose (#96 task 06): struct fields drop in
    /// DECLARATION order, so this goes after `db` — the SQLite handle living
    /// inside the dir closes BEFORE the dir holding it is removed.
    _dir: archimedes_lib::test_support::ScratchDir,
}

impl Harness {
    async fn new() -> Self {
        let dir = temp_dir();
        let db: Arc<Db> = Arc::new(Db::open(&dir.join("ordering.db")).unwrap());
        let persister = Arc::new(TranscriptPersister::new(db.clone()));
        let persister_clone = Arc::clone(&persister);
        let (evt_tx, events) = mpsc::unbounded_channel();
        let (sink_tx, sink) = mpsc::unbounded_channel();
        let manager = WorkerManager::new(
            Arc::new(RealWorkerFactory),
            Arc::new(|_sid: String, _code: Option<i32>, _pid: Option<u32>| {}),
            Arc::new(
                move |sid: String, is_subagent: bool, evt: WorkerInboundEvent| {
                    // The Supervisor's sole-writer persistence, so the store
                    // frames do not go unapplied.
                    if let WorkerInboundEvent::Store(frame) = &evt {
                        persister_clone.apply(is_subagent, frame);
                    }
                    let _ = evt_tx.send((sid, is_subagent, evt));
                },
            ),
            Arc::new(move |_id: &str| {
                Some(Arc::new(RecSink {
                    tx: sink_tx.clone(),
                }) as Arc<dyn EventSink>)
            }),
        );
        Self {
            manager,
            db,
            persister,
            events,
            sink,
            collected_events: Vec::new(),
            collected_sink: Vec::new(),
            _dir: dir,
        }
    }

    /// Attach a session (a REAL Worker) with the given `StartEnv`, BOUNDED.
    ///
    /// `WorkerManager::attach` spawns the child and then awaits its `ready`
    /// handshake; the handshake has its own 5 s bound inside the engine, but the
    /// SPAWN is unbounded, so the whole call is wrapped here. CI has no
    /// `timeout-minutes` on any job, so an unbounded await burns the 6 h default
    /// instead of reddening.
    async fn attach(&self, env: StartEnv) {
        self.persister.set_cwd(&env.session_id, &env.cwd);
        let session_id = env.session_id.clone();
        tokio::time::timeout(
            Duration::from_secs(60),
            self.manager.attach(&session_id, &env),
        )
        .await
        .unwrap_or_else(|_| {
            panic!(
                "the attach of `{session_id}` (child spawn + `ready` handshake) did not \
                     complete within 60 s — a spawn that never becomes ready is a test failure, \
                     never a hang"
            )
        })
        .expect("the attach completes (ready handshake + start)");
    }

    /// Drain the event collector until `pred` matches (BOUNDED — a stall fails
    /// with a named predicate, never a hang). Frames accumulate, so a frame
    /// consumed by an earlier step is still visible to a later one.
    async fn wait(
        &mut self,
        timeout: Duration,
        what: &str,
        pred: impl Fn(&[(String, bool, WorkerInboundEvent)]) -> bool,
    ) -> Vec<(String, bool, WorkerInboundEvent)> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if pred(&self.collected_events) {
                return self.collected_events.clone();
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                panic!(
                    "{what} did not arrive within {timeout:?}; the frames seen so far: {:?}",
                    self.collected_events
                        .iter()
                        .map(|(_, is_sub, e)| (*is_sub, describe_event(e)))
                        .collect::<Vec<_>>()
                );
            }
            match tokio::time::timeout(remaining, self.events.recv()).await {
                Ok(Some(e)) => self.collected_events.push(e),
                Ok(None) => panic!("{what} never arrived — the event channel closed"),
                Err(_) => panic!("{what} did not arrive within {timeout:?} (a recv timeout)"),
            }
        }
    }

    /// Drain the parent-scope sink collector until `pred` matches (BOUNDED).
    async fn wait_sink(
        &mut self,
        timeout: Duration,
        what: &str,
        pred: impl Fn(&[(String, Value)]) -> bool,
    ) -> Vec<(String, Value)> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if pred(&self.collected_sink) {
                return self.collected_sink.clone();
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                panic!(
                    "{what} did not arrive within {timeout:?}; the sink emissions seen so far: {:?}",
                    self.collected_sink.iter().map(|(e, _)| e).collect::<Vec<_>>()
                );
            }
            match tokio::time::timeout(remaining, self.sink.recv()).await {
                Ok(Some(e)) => self.collected_sink.push(e),
                Ok(None) => panic!("{what} never arrived — the sink channel closed"),
                Err(_) => panic!("{what} did not arrive within {timeout:?} (a recv timeout)"),
            }
        }
    }
}

// ── The `StartEnv` builder (copied from `worker_e2e.rs`) ──────────────

/// The `StartEnv` builder: a wiremock provider model + a catalog of the given
/// models + a temp `config_dir`; `enabled_tools` rides the HARNESS convention
/// verbatim (`Some(v)` = exactly `v`). NO `settings.json` is written, so the
/// Worker runs on the all-`Allow` file-access default (ADR 0030).
///
/// Returns the scratch-dir guard WITH the env (#96 task 06): `StartEnv` carries
/// only the `config_dir` `display()` string, so the dir needs an owner.
fn start_env(
    session_id: &str,
    cwd: &Path,
    model: Model,
    catalog: ModelCatalog,
    trusted: bool,
    enabled_tools: Option<Vec<String>>,
    subagent_enabled: bool,
) -> (StartEnv, archimedes_lib::test_support::ScratchDir) {
    start_env_with_file_policy(
        session_id,
        cwd,
        model,
        catalog,
        trusted,
        enabled_tools,
        subagent_enabled,
        None,
    )
}

/// The `StartEnv` builder with a file-access policy. Copied from `worker_e2e.rs`
/// because THIS is where `with_host_tools` is applied — a copy that dropped it
/// would build a Worker that no Session ever starts (the engine composes its
/// advertised set as `builtins() ++ host_entries(env.host_tools)`).
#[allow(clippy::too_many_arguments)]
fn start_env_with_file_policy(
    session_id: &str,
    cwd: &Path,
    model: Model,
    catalog: ModelCatalog,
    trusted: bool,
    enabled_tools: Option<Vec<String>>,
    subagent_enabled: bool,
    file_policy: Option<archimedes_lib::agent::policy::FilePolicy>,
) -> (StartEnv, archimedes_lib::test_support::ScratchDir) {
    let config_dir = temp_dir();
    let env = StartEnv::from_parts(
        session_id.to_string(),
        cwd.display().to_string(),
        archimedes_lib::agent::worker::protocol::StartMode::Fresh,
        None,
        model,
        catalog,
        None,
        trusted,
        enabled_tools,
        config_dir.display().to_string(),
        subagent_enabled,
        None,
        None,
    );
    let env = match file_policy {
        Some(policy) => env.with_desktop_config(DesktopConfig {
            file_policy: policy,
            ..DesktopConfig::default()
        }),
        None => env,
    };
    // (ADR 0102 / issue #183 D1) EVERY fixture carries the SAME host tools the
    // ONE production envelope carries, reached through the production
    // `host_tool_specs()` and NOT re-spelled here.
    let env = env.with_host_tools(archimedes_lib::agent::host_tools::host_tool_specs());
    (env, config_dir)
}

// ── The instrument itself ─────────────────────────────────────────────

/// One parsed inbound line of the PARENT's `supervisor.log`.
struct Logged {
    /// The `frameSeq` the child stamped, or `None` for the two pre-session
    /// handshake frames (`hello` / `ready`), which carry no cursor by design.
    seq: Option<u64>,
    /// The wire discriminator — the `type` tag, e.g. `sink-frame`, `event`.
    kind: String,
    /// The child's `sessionId` when the frame carries one. A subagent's frames
    /// are re-keyed to the PARENT's id on DELIVERY, but the wire still names the
    /// child's own id, so this is what tells a parent chunk from a child chunk.
    /// Read only in the census / failure output — it is the evidence that the
    /// ordered pair really is the CHILD's, not the parent's.
    #[allow(dead_code)]
    session: Option<String>,
    /// The kind within the frame: `event` frames name an `RpcEvent` type
    /// (`agent_settled`), `sink-frame` frames name a `sessionUpdate`
    /// (`agent_message_chunk`). Empty when the frame is neither.
    sub: String,
    /// An `agent_message_chunk`'s text, read off the wire. Empty for every other
    /// frame kind. This is what makes the census say the CHILD's answer text was
    /// logged rather than merely "some chunk was".
    text: String,
    /// The 0-based index of this line in the log — the log POSITION. The failure
    /// message names positions as well as `frameSeq` values, because "it came
    /// first" is only meaningful against a position.
    position: usize,
    /// The raw logged line (bounded — `debuglog` cut it at `MAX_LINE_BYTES`).
    raw: String,
}

impl Logged {
    /// `true` for the frame the assertion orders: a `sink-frame` whose payload
    /// carries `sessionUpdate: "agent_message_chunk"`.
    fn is_answer_chunk(&self) -> bool {
        self.kind == "sink-frame" && self.sub == "agent_message_chunk"
    }

    /// `true` for the frame the assertion orders against: an `event` frame whose
    /// `RpcEvent` is `agent_settled`.
    ///
    /// ⚠ There is deliberately NO sink-frame form of `agent_settled` to look
    /// for. `normalize()` classifies it as bookkeeping and returns an empty
    /// `Vec` (the engine pins this in `normalize.rs`'s
    /// `bookkeeping_events_and_one_liners`), so the ordered pair is always ONE
    /// `sink-frame` line and ONE `event` line, never two sink frames. A test that
    /// hunted for a `sink-frame` settle would find none and pass vacuously.
    fn is_settle(&self) -> bool {
        self.kind == "event" && self.sub == "agent_settled"
    }
}

/// The parsed log: every `← ` line, in log order, plus the counts that make a
/// vacuous run visible instead of green.
struct InboundLog {
    lines: Vec<Logged>,
    /// `← ` lines that did not parse as JSON, or carried no `type`. These are the
    /// TRUNCATED ones: `debuglog` caps a line at `MAX_LINE_BYTES` (2048) and cuts
    /// BYTES, so a long chunk can be cut mid-JSON and stop parsing. **A line that
    /// does not parse is SKIPPED, never guessed at** — misreading a cut line as a
    /// different frame kind is how a pin goes wrong silently. The count is
    /// reported so a wire that changes shape is visible rather than silently
    /// skipped.
    skipped: usize,
    /// `← ` lines cut mid-JSON (the `"…"` marker `debuglog` appends) — the subset
    /// of `skipped` with a known cause.
    truncated: usize,
}

/// The `← ` prefix the parent's read task logs every inbound line under
/// (`debuglog::log_truncated("←", &l)`).
const INBOUND_PREFIX: &str = "← ";

/// Read `<scratch>/supervisor.log` and parse every `← ` line.
///
/// ⚠ THE LINE SHAPE, measured, not assumed: `debuglog::append_to` writes
/// `format!("{ts} {line}\n")` — an epoch-millis TIMESTAMP PREFIX precedes the
/// payload — so a record reads `<epoch-ms> ← <the child's raw stdout line>` and a
/// `strip_prefix` on the whole line finds NOTHING. The scan therefore looks for
/// the prefix ANYWHERE in the record, which is sound because a logged JSON frame
/// can only contain `"← "` if the child itself wrote it inside a string, and no
/// `Outbound` payload does.
fn read_inbound_log(scratch: &Path) -> InboundLog {
    let path = scratch.join("supervisor.log");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "the parent's inbound log is missing at {} ({e}) — `debuglog::init(true, Some(..))` \
             did not take effect, so the instrument would read nothing and the run would be \
             vacuous rather than green",
            path.display()
        )
    });
    let mut lines = Vec::new();
    let mut skipped = 0usize;
    let mut truncated = 0usize;
    for raw in text.lines() {
        let Some(at) = raw.find(INBOUND_PREFIX) else {
            // Everything the read task does NOT log as an inbound line: the `→ `
            // outbound lines, the `worker-stderr:` drain lines, and the app's own
            // lifecycle records.
            continue;
        };
        let rest = &raw[at + INBOUND_PREFIX.len()..];
        let v: Value = match serde_json::from_str(rest) {
            Ok(v) => v,
            Err(_) => {
                skipped += 1;
                if rest.ends_with('…') {
                    truncated += 1;
                }
                continue;
            }
        };
        let Some(kind) = v.get("type").and_then(Value::as_str) else {
            skipped += 1;
            continue;
        };
        lines.push(Logged {
            seq: v.get("frameSeq").and_then(Value::as_u64),
            kind: kind.to_string(),
            session: v
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_string),
            sub: sub_kind(&v),
            text: chunk_text(&v),
            position: lines.len(),
            raw: raw.to_string(),
        });
    }
    InboundLog {
        lines,
        skipped,
        truncated,
    }
}

/// The kind WITHIN a frame: an `event` frame's `RpcEvent` type, or a
/// `sink-frame`'s `sessionUpdate`. Both are read off the raw wire value rather
/// than through the typed decode, so a frame whose body this build does not know
/// still lands in the census with its `type` intact.
fn sub_kind(v: &Value) -> String {
    if let Some(inner) = v.get("event") {
        if let Some(t) = inner.get("type").and_then(Value::as_str) {
            return t.to_string();
        }
    }
    if let Some(update) = v.get("payload").and_then(|p| p.get("update")) {
        if let Some(u) = update.get("sessionUpdate").and_then(Value::as_str) {
            return u.to_string();
        }
    }
    String::new()
}

/// The text of an `agent_message_chunk` frame's `session-update` payload, or an
/// empty string. Read off the raw wire value so a chunk is identifiable by its
/// CONTENT on the wire — which is what lets the census say "the CHILD's answer
/// text was logged", not merely "some chunk was".
fn chunk_text(v: &Value) -> String {
    v.get("payload")
        .and_then(|p| p.get("update"))
        .and_then(|u| u.get("content"))
        .and_then(|c| c.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// A one-line census of what the instrument actually saw — the "did it see both
/// kinds?" evidence, printed on EVERY run so a zero-of-either run is visibly
/// vacuous rather than silently green.
fn census(log: &InboundLog) -> String {
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    // The per-kind split by SESSION, so a chunk that belongs to the PARENT is not
    // silently counted as if it were the child's. Frames with no `sessionId`
    // (`hello` / `ready`) land under `pre-session`.
    let mut by_session: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for l in &log.lines {
        let key = if l.sub.is_empty() {
            l.kind.clone()
        } else {
            format!("{}:{}", l.kind, l.sub)
        };
        *kinds.entry(key.clone()).or_default() += 1;
        let session = l
            .session
            .clone()
            .unwrap_or_else(|| "pre-session".to_string());
        *by_session
            .entry(session)
            .or_default()
            .entry(key)
            .or_default() += 1;
    }
    let chunks = log.lines.iter().filter(|l| l.is_answer_chunk()).count();
    let settles = log.lines.iter().filter(|l| l.is_settle()).count();
    // The ordered pairs themselves — `frameSeq` + log position + session for
    // every chunk and every settle. This is the evidence that the instrument saw
    // the CHILD's pair and not the parent's, and it is what makes a failure
    // readable without a re-run.
    let detail = |pick: fn(&Logged) -> bool| -> String {
        log.lines
            .iter()
            .filter(|l| pick(l))
            .map(|l| {
                format!(
                    "frameSeq={} @{} session={} text={:?}",
                    l.seq.map_or_else(|| "-".to_string(), |s| s.to_string()),
                    l.position,
                    l.session.clone().unwrap_or_else(|| "pre-session".into()),
                    l.text
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "inbound census: {} parsed `← ` line(s); skipped {} unparseable ({} cut mid-JSON at \
         MAX_LINE_BYTES=2048); answer chunks (sink-frame/agent_message_chunk) = {chunks}; \
         settles (event/agent_settled) = {settles}; kinds = {kinds:?}; by session = \
         {by_session:?}; chunks [{}]; settles [{}]",
        log.lines.len(),
        log.skipped,
        log.truncated,
        detail(Logged::is_answer_chunk),
        detail(Logged::is_settle),
    )
}

/// A readable one-line description of a routed frame, for a failure message that
/// must not send the next reader back to square one.
fn describe_event(e: &WorkerInboundEvent) -> String {
    match e {
        WorkerInboundEvent::Ready { version } => format!("ready({version})"),
        WorkerInboundEvent::Event(ev) => format!("event({})", ev.kind()),
        WorkerInboundEvent::Store(f) => match f {
            archimedes_lib::agent::worker::protocol::StoreFrame::Insert { seq, role, .. } => {
                format!("store-insert(seq={seq}, role={role})")
            }
            other => format!("store({other:?})"),
        },
        WorkerInboundEvent::PermissionRequest { id, .. } => format!("permission-request({id})"),
        WorkerInboundEvent::InteractiveRequest { id, .. } => format!("interactive-request({id})"),
        WorkerInboundEvent::SubagentDispatch(w) => {
            format!("subagent-dispatch(agent={})", w.agent_name)
        }
        WorkerInboundEvent::SubagentCancel { id } => format!("subagent-cancel({id})"),
        WorkerInboundEvent::SinkFrame { event, payload } => format!(
            "sink-frame({event}, {})",
            payload
                .get("update")
                .and_then(|u| u.get("sessionUpdate"))
                .and_then(Value::as_str)
                .unwrap_or("?")
        ),
        WorkerInboundEvent::FetchRenderRequest { id, .. } => format!("fetch-render-request({id})"),
        WorkerInboundEvent::WorkerError { code, message } => {
            format!("worker-error({code}: {message})")
        }
        WorkerInboundEvent::HostToolCall { tool, .. } => format!("host-tool-call({tool})"),
        WorkerInboundEvent::Exited(code) => format!("exited({code:?})"),
    }
}

/// The causally-preceding frame the assertion orders. `agent_settled` ENDS a turn,
/// so every answer chunk a worker streamed for that turn was produced BEFORE the
/// settle was emitted — in causality, if not always in write order.
fn is_causally_preceding(e: &WorkerInboundEvent) -> bool {
    matches!(
        e,
        WorkerInboundEvent::SinkFrame { event, payload }
            if event == "session-update"
                && payload.get("update").and_then(|u| u.get("sessionUpdate"))
                    .and_then(Value::as_str)
                    == Some("agent_message_chunk")
    )
}

/// The causal-ordering invariant, over the PARENT's inbound log.
///
/// For every `sink-frame`/`agent_message_chunk` line: if an `event`/`agent_settled`
/// line appears LATER IN THE LOG, that settle's `frameSeq` must be GREATER than
/// the chunk's. A violation means the settle was numbered after the chunk but
/// written before it — candidate (B), named by frame number on the wire.
fn assert_causal_ordering(log: &InboundLog) {
    let chunks: Vec<&Logged> = log.lines.iter().filter(|l| l.is_answer_chunk()).collect();
    let settles: Vec<&Logged> = log.lines.iter().filter(|l| l.is_settle()).collect();
    assert!(
        !chunks.is_empty(),
        "VACUOUS RUN — the instrument saw ZERO `sink-frame`/`agent_message_chunk` lines, so the \
         ordering assertion had nothing to order. Most likely causes: `subagentEnabled` was not \
         true, no `prompt` frame was sent (without one no turn runs and no frames stream), or a \
         camelCase `model` block failed to decode (the `Model` fields are snake_case — see \
         `wire_model`). Report this as vacuous, NOT green.\n{}",
        census(log)
    );
    assert!(
        !settles.is_empty(),
        "VACUOUS RUN — the instrument saw ZERO `event`/`agent_settled` lines, so there is no \
         settle to order the chunks against. Report this as vacuous, NOT green.\n{}",
        census(log)
    );
    let mut violations: Vec<String> = Vec::new();
    for chunk in &chunks {
        let Some(cseq) = chunk.seq else {
            continue; // a chunk with no cursor cannot be ordered — it is not evidence.
        };
        for settle in settles.iter().filter(|s| s.position > chunk.position) {
            let Some(sseq) = settle.seq else {
                continue;
            };
            if sseq < cseq {
                violations.push(format!(
                    "answer chunk frameSeq={cseq} at log position {} ({}) was logged BEFORE \
                     agent_settled frameSeq={sseq} at log position {} ({}), so the settle was \
                     NUMBERED AFTER the chunk but WRITTEN BEFORE it — the child's two stdout \
                     writers reordered (candidate B)",
                    chunk.position, chunk.raw, settle.position, settle.raw
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "the causal-ordering invariant is violated: {} occurrence(s)\n{}\ncensus: {}",
        violations.len(),
        violations.join("\n"),
        census(log)
    );
}

/// The one observation this file makes, end to end: mount two providers, spawn
/// the REAL child with subagents enabled, arm `debuglog` at a scratch dir, run one
/// dispatch to completion, then read the PARENT's inbound log and assert the
/// causal-ordering invariant over it.
///
/// Every await is `tokio::time::timeout`-bounded; a missing frame is a test
/// failure with a named frame, never a hang (CI has no `timeout-minutes` on any
/// job, so a hang burns the 6 h default instead of reddening). No sleep, no
/// barrier, no re-ordering on any production path: this test OBSERVES.
// The `ENV_LOCK` (`std::sync::Mutex`) is held across the test's `await` points
// INTENTIONALLY: `debuglog::init` writes two PROCESS-GLOBAL statics and this test
// also mutates `HOME`, so an unlocked sibling's `init(false, None)` or `HOME` write
// would break this reader. Same shape as `worker_e2e.rs`.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn an_answer_chunk_is_never_logged_after_the_settle_that_follows_it_in_causality() {
    let _lock = archimedes_lib::test_support::ENV_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());

    // ── Arm `debuglog` — this IS the instrument ──────────────────────────────
    // FIRST, before any await: `debuglog::init` writes two PROCESS-GLOBAL statics
    // and the read task that logs the inbound lines reads them on every line, so
    // an armed-then-disarmed window would drop lines mid-run. The arming and the
    // disable-on-exit therefore both sit inside the `ENV_LOCK` span taken above,
    // and the disable-on-exit guard is declared BEFORE the log dir's guard so it
    // drops AFTER it: a line written while the dir is being removed would be lost.
    struct DisableDebuglogOnExit;
    impl Drop for DisableDebuglogOnExit {
        fn drop(&mut self) {
            debuglog::init(false, None);
        }
    }
    let _disable = DisableDebuglogOnExit;
    // A scratch dir OUTSIDE any data dir: on CI's macOS leg `HOME` **is** the
    // redirect root, so an arming dir under it makes `check-test-data-dir.sh` fail
    // by construction. This dir is under `std::env::temp_dir()` and nothing is
    // armed inside the redirect root. (`supervisor.log` is the file
    // `check-test-data-dir.sh` deliberately does NOT match — it matches
    // `crash-*.log` and `diagnostics.log`, and this test arms neither.)
    let logs = temp_dir();
    debuglog::init(true, Some(logs.path().to_path_buf()));

    // ── The `HOME` isolation (the `test_support` `ENV_LOCK` pattern) ─────────
    // The canned agent definition lives in the fixture root's `~/.pi/agent/agents`
    // (`resolve_launch` reads discovered agent definitions from the `~/.pi/agent` /
    // `~/.agents` roots, and the Worker process inherits the env).
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match self.0.take() {
                Some(v) => unsafe { std::env::set_var("HOME", v) },
                None => unsafe { std::env::remove_var("HOME") },
            }
        }
    }
    let _restore = RestoreHome(std::env::var_os("HOME"));
    let home = temp_dir();
    std::fs::create_dir_all(home.join(".pi/agent/agents")).unwrap();
    std::fs::write(
        home.join(".pi/agent/agents/scout.md"),
        "---\nname: scout\nmodel: fake/sub-model\ntools: [bash]\n---\nYou are a scout. Answer concisely.\n",
    )
    .unwrap();
    // SAFETY: the `ENV_LOCK` is held for the whole set→assert→restore span (the
    // `_lock` guard); no other thread mutates HOME concurrently.
    unsafe {
        std::env::set_var("HOME", home.path());
    }

    // ── The run ──────────────────────────────────────────────────────────────
    let mut h = Harness::new().await;
    // The main session's wiremock (request 1: a `subagent` tool call; request 2:
    // the final `stop`).
    let main_server = MockServer::start().await;
    mount_two_request_streams(
        &main_server,
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"tc_sub\",\"function\":{\"name\":\"subagent\",\"arguments\":\"{\\\"task\\\":\\\"find the answer\\\",\\\"agentName\\\":\\\"scout\\\"}\"}}]}}]}\n\n\
         data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n\
         data: [DONE]\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"all done\"}}]}\n\n\
         data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n\
         data: [DONE]\n\n",
    )
    .await;
    // The subagent's wiremock — the DISTINCTIVE answer string. It is distinctive
    // so a chunk carrying it can be recognised on the wire by its text alone.
    let sub_server = MockServer::start().await;
    mount_sse(
        &sub_server,
        "data: {\"choices\":[{\"delta\":{\"content\":\"CAPTURE-ORDERING-PROBE-42\"}}]}\n\n\
         data: {\"choices\":[{\"delta\":{\"content\":\" tail\"}}]}\n\n\
         data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n\
         data: [DONE]\n\n",
    )
    .await;
    let cwd = temp_dir();
    let main_model = wire_model(&main_server, "main-model");
    let sub_model = wire_model(&sub_server, "sub-model");
    let catalog = ModelCatalog {
        models: vec![main_model.clone(), sub_model],
        ..Default::default()
    };
    // `subagentEnabled: true` + an `enabledTools` list containing `"subagent"` —
    // BOTH required, and both absent from `worker_smoke.rs`'s `start_line()`
    // (which sends `"subagentEnabled": false` and `["bash"]` and no `prompt` at
    // all, so a worker started that way CANNOT dispatch a subagent).
    let (env, _config_dir) = start_env(
        "ordering-parent",
        &cwd,
        main_model.clone(),
        catalog,
        true,
        Some(vec!["bash".to_string(), "subagent".to_string()]),
        true,
    );
    h.attach(env).await;
    // The `ready` handshake is completed by `attach` itself; the prompt frame is
    // what makes a turn run at all.
    h.manager
        .handle_for("ordering-parent")
        .expect("the session is attached")
        .send_prompt("go", &[])
        .expect("the prompt is sent");

    // The dispatch frame (bounded, and NAMED on a stall).
    h.wait(Duration::from_secs(30), "the SubagentDispatch", |evs| {
        evs.iter()
            .any(|(_, _, e)| matches!(e, WorkerInboundEvent::SubagentDispatch(..)))
    })
    .await;
    // The child session id, from the parent-scope lifecycle event.
    let sink_events = h
        .wait_sink(Duration::from_secs(30), "subagent-session-started", |evs| {
            evs.iter().any(|(e, _)| e == "subagent-session-started")
        })
        .await;
    let started = sink_events
        .iter()
        .find_map(|(e, p)| (e == "subagent-session-started").then_some(p.clone()))
        .expect("the subagent-session-started payload");
    let child_id = started["sessionId"]
        .as_str()
        .expect("the child session id")
        .to_string();
    assert_ne!(
        child_id, "ordering-parent",
        "the child has its own session id, so its frames are separable on the wire"
    );

    // The parent's turn settles — the bound after which the run is complete and
    // the log holds every frame the child managed to write. The predicate matches
    // the MAIN's `agent_settled` (`is_subagent: false`): the child's is delivered
    // under the parent's id with `is_subagent: true` and would match a naive
    // predicate early.
    h.wait(
        Duration::from_secs(60),
        "the main turn's agent_settled",
        |evs| {
            evs.iter().any(|(_, is_sub, e)| {
                !is_sub
                    && matches!(e, WorkerInboundEvent::Event(ev) if ev.kind() == "agent_settled")
            })
        },
    )
    .await;

    // ── The instrument's reading ─────────────────────────────────────────────
    let log = read_inbound_log(logs.path());
    let report = census(&log);
    // The evidence on stdout on EVERY run: the acceptance criterion "the run
    // recorded that it saw at least one of each kind, plus the skip count" has to
    // be readable from the run, not reconstructed afterwards.
    println!("{report}");

    // What the child actually delivered — the sanity that the dispatch really
    // ran, and the per-run observation the plan's prediction table reads beside
    // the log. `is_subagent: true` is the delivery tag, NOT the origin.
    let child_chunks: Vec<String> = h
        .collected_events
        .iter()
        .filter(|(_, is_sub, e)| *is_sub && is_causally_preceding(e))
        .filter_map(|(_, _, e)| match e {
            WorkerInboundEvent::SinkFrame { payload, .. } => Some(
                payload
                    .get("update")
                    .and_then(|u| u.get("content"))
                    .and_then(|c| c.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            ),
            _ => None,
        })
        .collect();
    println!("child answer chunks delivered to the parent: {child_chunks:?}");
    assert!(
        child_chunks
            .iter()
            .any(|t| t.contains("CAPTURE-ORDERING-PROBE-42")),
        "the child's DISTINCTIVE answer text reached the parent's feed, got {child_chunks:?} — \
         without it the subagent never answered and the ordering pair was never produced"
    );

    // The instrument's own assertion.
    assert_causal_ordering(&log);

    // `debuglog` is disabled by `DisableDebuglogOnExit` on scope exit, under the
    // `ENV_LOCK` still held by `_lock`.
}
