//! The Worker engine: the stdio JSONL protocol + the Worker-side Ipc
//! store / sink / dispatcher + the Supervisor-side client + manager.
//!
//! Moved from `src-tauri/src/agent/worker/` in T8 (S8.1–S8.4); the desktop
//! keeps a re-export shell at `src-tauri/src/agent/worker/mod.rs`, so every
//! `archimedes_lib::agent::worker::…` spelling — the 11 two-sided integration
//! targets, `bin/fake_worker.rs` and `session/mod.rs` — resolves with zero
//! edits. After S8.3 the whole `worker/` tree lives HERE; the desktop's shell
//! declares no modules at all, only re-exports — the wrapper S8.2 left there to
//! supply the two injected arguments is gone; `src-tauri/src/lib.rs::run_worker`
//! passes them to [`run_worker`] itself.
//!
//! S8.1 moved the LEAF of the dependency closure: the wire vocabulary
//! (`protocol`), and the two Worker-side trait implementations (`store`,
//! `sink`). Everything else in the desktop's `worker/` depends on these three
//! and nothing in the crate yet needs anything they do not already reach. S8.2
//! added the composition point (`core` + `dispatch`) and moved `run_worker_inner`
//! here with the two injected seams; S8.3 added the Supervisor-side half
//! (`client` + the whole `manager/` directory); S8.4 added [`run_worker`], the
//! synchronous `--worker` entry (runtime + `block_on`), re-exported at the crate
//! root as `archimedes_codes_harness::run_worker`.

pub mod client;
pub mod core;
pub mod dispatch;
/// (ADR 0102 / issue #183 F2) The generic host-tool requester — the twin of the
/// `task_store` module that carries NO tool vocabulary. F2 added this one and left
/// that one standing; F3 deleted `task_store`, so this is now the only requester
/// of its shape in the crate.
pub mod host_tools;
pub mod manager;
pub mod protocol;
pub mod sink;
pub mod store;

pub use client::{WorkerError, WorkerErrorKind, WorkerHandle, WorkerInboundEvent};
pub use core::{default_build_loop, LoopControl, LoopHandles, WorkerCore};
pub use dispatch::IpcDispatcher;
pub use host_tools::{
    host_entries_attached, HostToolChannel, HostToolCleanup, PendingHostToolCalls,
};
pub use manager::{
    ClosureHooks, SubagentCapture, WorkerFactory, WorkerHooks, WorkerManager,
    DEFAULT_SUBAGENT_DEAD_BOUND,
};
pub use protocol::{
    decode_inbound, decode_outbound, encode_inbound, encode_outbound, stamp_outbound, Inbound,
    Outbound, ProtoError, PROTOCOL_VERSION,
};
pub use sink::IpcEventSink;
pub use store::IpcStore;

// ── The Worker main (moved from the desktop's `worker/mod.rs` in S8.2) ──────
//
// The body below is VERBATIM — the pump task, the crash-watch task, the stdin
// reader thread, the `frame_seq` handling (reset BEFORE `Start`), the
// `write_frame` / `write_frame_unstamped` / `write_line` helpers and the exact
// `tokio::select!` arm order. The documented `worker_e2e` flake
// (`subagent_dispatch_end_to_end_real_workers`) measures the settle-to-output
// rendezvous on this path, so S8.2 adds NO await, NO sleep, NO barrier and NO
// reordering here; the only edits are the two injected parameters and
// `WorkerCore::new`'s extra argument.

use std::io::BufRead;

use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

/// The Worker mode entry (the `--worker` flag path): a fresh multi-thread
/// tokio runtime + the stdio JSONL `run_worker_inner`. Moved verbatim from
/// the desktop's `lib.rs::run_worker` (T8/S8.4).
///
/// The runtime construction is BYTE-IDENTICAL to the desktop's — the
/// multi-thread builder, `enable_all()`, the same `expect` message and the
/// `block_on` — because the documented `worker_e2e` flake
/// (`subagent_dispatch_end_to_end_real_workers`) measures the settle-to-output
/// rendezvous on this path: no await, no sleep, no barrier and no reordering
/// was added here, and the `expect` message is unchanged.
///
/// The two parameters are the desktop-only behaviours the crate may not name
/// (see [`run_worker_inner`]); both are crate types, so the crate stays
/// standalone. `src-tauri/src/lib.rs::run_worker` is the thin shim that
/// supplies them — that hand-off is what
/// `open.rs::the_production_loop_caller_passes_the_desktop_opener` pins.
pub fn run_worker(
    open_requester: std::sync::Arc<dyn archimedes_codes_harness_mcp::OpenRequester>,
    install_crash_hook: Option<std::sync::Arc<dyn Fn(std::path::PathBuf) + Send + Sync>>,
) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("the worker tokio runtime");
    runtime.block_on(run_worker_inner(open_requester, install_crash_hook));
}

/// The Worker main (the `run_worker` entry's async half — the stdio
/// JSONL loop over the `WorkerCore`).
///
/// (T8/S8.2) The two desktop-only behaviours are now PARAMETERS, per ADR 0091
/// (the shape crosses, the substance stays):
///
///   * `open_requester` — the browser opener. `open.rs` is `tauri`
///     (`tauri::Url`, `tauri_plugin_opener`) and cannot move here, so the
///     desktop hands over its own; it reaches `AgentLoop::new` through
///     `WorkerCore::new` → `default_build_loop`.
///   * `install_crash_hook` — the crash-logging panic hook.
///     `agent/crashlog.rs` stays desktop (the crate has ZERO need for it — the
///     Supervisor's own `install_panic_hook("supervisor", …)` call in
///     `lib.rs::run` never moves), so the desktop passes the hook as a closure.
///     The BASE DIR stays resolved here, because the crate already resolves
///     platform dirs elsewhere (`debuglog.rs`) and `dirs::data_dir()` is not the
///     desktop's `settings.json`; only the hook itself is injected. `None` means
///     "no hook" — the shape a non-desktop host passes.
pub async fn run_worker_inner(
    open_requester: std::sync::Arc<dyn archimedes_codes_harness_mcp::OpenRequester>,
    install_crash_hook: Option<std::sync::Arc<dyn Fn(std::path::PathBuf) + Send + Sync>>,
) {
    // The directory is resolved HERE, at install time, and handed to the
    // hook — the hook resolves nothing during the panic. A `None` data
    // dir is not a supported state (the Supervisor's `setup()` hard-fails
    // on it), so skipping the hook here is belt-and-braces, not a mode.
    if let (Some(base), Some(hook)) = (dirs::data_dir(), install_crash_hook) {
        hook(base.join("archimedes"));
    }
    let (outbound_tx, outbound_rx) = tokio::sync::mpsc::unbounded_channel::<Outbound>();
    let (core, _inbound_tx) = WorkerCore::new(outbound_tx.clone(), open_requester);
    // The stdout writer is a separate task. The control loop never awaits a
    // write, so a slow Supervisor cannot postpone Abort or Close.
    let stdout = std::sync::Arc::new(tokio::sync::Mutex::new(tokio::io::stdout()));
    // The crash-watch's normal-end signal (the `JoinHandle` resolved
    // `Ok(())` — the normal loop end, e.g. after `Close`; a no-op: the
    // `closed` / stdin-EOF conditions decide exit — do NOT exit on
    // `Ok`). The `Err` (panic) path exits directly (the frame +
    // `std::process::exit(1)`).
    let (crash_ok_tx, crash_ok_rx) = tokio::sync::mpsc::channel(1);
    let crash_ok_tx = Some(crash_ok_tx);
    let crash_ok = false;

    // The per-session frame cursor (Fulcrum T1) — the `frameSeq` a later
    // task's `attach { afterSeq }` replay reads. ONE counter per Worker,
    // shared by the writer task, RESET on each `Start` so numbering is
    // per-session and begins at 1. The pre-session frames (`hello`, `ready`)
    // are NOT stamped and never touch it.
    let frame_seq = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));

    // The handshake, in order: `hello` (the protocol version) then
    // `ready` (the binary version). Both go through the UNSTAMPED helper:
    // they precede `Start`, so there is no session to number yet. The
    // ordering is safe because no other producer can write before the loop
    // starts — the crash-watch task spawns only after a `Start`, and the
    // writer owns stdout — so `hello` is line 1 and `ready` is line 2.
    write_frame_unstamped(
        &stdout,
        &Outbound::Hello {
            protocol_version: PROTOCOL_VERSION,
            client_version: env!("CARGO_PKG_VERSION").to_string(),
        },
    )
    .await;
    // The `Ready` frame (the binary version — emitted at startup,
    // BEFORE `Start`).
    write_frame_unstamped(
        &stdout,
        &Outbound::Ready {
            version: env!("CARGO_PKG_VERSION").to_string(),
            session_id: None,
        },
    )
    .await;

    // The inbound frames come from the `spawn_stdin_reader` THREAD — the
    // `read_line` deliberately does NOT live in this `select!` (see the
    // helper). The channel is unbounded: the only writer is the
    // Supervisor, and the OS pipe (64 KiB) bounds what can be in flight.
    let (inbound_tx, inbound_rx) = mpsc::unbounded_channel::<Inbound>();
    spawn_stdin_reader(std::io::stdin(), inbound_tx);

    // The main control loop — extracted into [`WorkerLoop`] so its select
    // behaviour (output ordering, control-message responsiveness, and
    // the `Close` drain) is unit-testable with controlled channels.
    let mut worker_loop = WorkerLoop {
        core,
        outbound_tx,
        outbound_rx,
        inbound_rx,
        stdout,
        frame_seq,
        crash_ok_rx,
        crash_ok,
        crash_ok_tx,
        loop_started: false,
    };
    worker_loop.run().await;
}

/// The main Worker control loop. Producers feed one outbound queue; a
/// dedicated writer task owns stdout. This keeps inbound Abort/Close
/// independent of output backpressure and preserves producer order.
struct WorkerLoop<W>
where
    W: tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    core: WorkerCore,
    outbound_tx: mpsc::UnboundedSender<Outbound>,
    outbound_rx: mpsc::UnboundedReceiver<Outbound>,
    inbound_rx: mpsc::UnboundedReceiver<Inbound>,
    stdout: std::sync::Arc<tokio::sync::Mutex<W>>,
    frame_seq: std::sync::Arc<std::sync::atomic::AtomicU64>,
    crash_ok_rx: mpsc::Receiver<()>,
    crash_ok: bool,
    crash_ok_tx: Option<mpsc::Sender<()>>,
    loop_started: bool,
}

impl<W> WorkerLoop<W>
where
    W: tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    async fn run(&mut self) {
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let writer = tokio::spawn({
            let rx = std::mem::replace(&mut self.outbound_rx, mpsc::unbounded_channel().1);
            let stdout = self.stdout.clone();
            let frame_seq = self.frame_seq.clone();
            async move {
                run_writer(rx, shutdown_rx, stdout, frame_seq).await;
            }
        });

        loop {
            tokio::select! {
                msg = self.inbound_rx.recv() => {
                    let Some(msg) = msg else { break };
                    if let Inbound::Start(_) = &msg {
                        self.frame_seq.store(0, std::sync::atomic::Ordering::SeqCst);
                        self.loop_started = true;
                    }
                    for frame in self.core.handle(msg).await {
                        let _ = self.outbound_tx.send(frame);
                    }
                    if let Some(task) = self.core.take_loop_task() {
                        let outbound = self.outbound_tx.clone();
                        let crash_ok_tx = self.crash_ok_tx.take().expect(
                            "the crash-watch sender is taken once",
                        );
                        tokio::spawn(async move {
                            match task.await {
                                Ok(()) => {
                                    drop(crash_ok_tx.send(()));
                                }
                                Err(e) => {
                                    let _ = outbound.send(Outbound::WorkerError {
                                        code: "worker_panic".to_string(),
                                        message: e.to_string(),
                                        backtrace: None,
                                    });
                                    drop(crash_ok_tx.send(()));
                                }
                            }
                        });
                    }
                    if self.core.is_closed() {
                        break;
                    }
                }
                _ = self.crash_ok_rx.recv(), if !self.crash_ok => {
                    self.crash_ok = true;
                }
            }
        }
        self.shutdown(writer, shutdown_tx).await;
    }

    async fn shutdown(
        &mut self,
        writer: tokio::task::JoinHandle<()>,
        shutdown_tx: tokio::sync::oneshot::Sender<()>,
    ) {
        // Close cancels the loop in WorkerCore::handle. Wait for its
        // completion notification so cancellation output is queued before
        // the writer is asked to drain. The bound prevents a stuck loop from
        // hanging the Worker forever. EOF is not a Close and must not wait.
        if self.loop_started && self.core.is_closed() && !self.crash_ok {
            let _ =
                tokio::time::timeout(std::time::Duration::from_secs(2), self.crash_ok_rx.recv())
                    .await;
        }
        let _ = shutdown_tx.send(());
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), writer).await;
    }
}

async fn run_writer<W>(
    mut rx: mpsc::UnboundedReceiver<Outbound>,
    shutdown_rx: tokio::sync::oneshot::Receiver<()>,
    stdout: std::sync::Arc<tokio::sync::Mutex<W>>,
    frame_seq: std::sync::Arc<std::sync::atomic::AtomicU64>,
) where
    W: tokio::io::AsyncWrite + Unpin,
{
    tokio::pin!(shutdown_rx);
    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown_rx => {
                // Stop accepting new frames, then drain the finite backlog
                // already queued before shutdown in a separate loop.
                rx.close();
                break;
            }
            frame = rx.recv() => {
                let Some(frame) = frame else { return };
                write_outbound(&stdout, &frame_seq, frame).await;
            }
        }
    }
    while let Some(frame) = rx.recv().await {
        write_outbound(&stdout, &frame_seq, frame).await;
    }
}

async fn write_outbound<W>(
    stdout: &std::sync::Arc<tokio::sync::Mutex<W>>,
    frame_seq: &std::sync::atomic::AtomicU64,
    frame: Outbound,
) where
    W: tokio::io::AsyncWrite + Unpin,
{
    let is_worker_error = matches!(frame, Outbound::WorkerError { .. });
    write_frame(stdout, frame_seq, &frame).await;
    if is_worker_error {
        std::process::exit(1);
    }
}

/// The stdin line reader: a DEDICATED OS THREAD (not a task) that blocks
/// in `read_line` and forwards each decoded frame on the channel — the
/// stdin EOF / a read failure ends it, which drops the sender and ends
/// the main loop's arm.
///
/// WHY NOT A `select!` ARM: tokio's `read_line` is NOT cancellation-safe.
/// `read_until_internal` `consume`s every byte it has seen out of the
/// `BufReader` into the FUTURE'S OWN buffer, then returns `Pending` while
/// it waits for the delimiter — so a `select!` that picks another arm
/// mid-read DROPS those bytes with the future (tokio makes no
/// cancellation-safety claim for `read_line` / `read_until`).
/// `mpsc::Receiver::recv`, the arm the main loop races instead, IS
/// cancellation-safe.
///
/// The bug this prevents (a subagent stuck on "Starting…" until the
/// **Dead bound**): the Supervisor writes `start` and `prompt` BACK TO
/// BACK, and handling `start` pushes the seq-0 `transcript-insert` onto
/// `outbound_rx` — the competing arm is ready at exactly the moment a
/// `prompt` frame LARGER than the pipe's atomic-write bound (`PIPE_BUF`,
/// 4 KiB) is mid-delivery. The half-read `prompt` used to vanish with the
/// dropped future: no turn, no `agent_settled`, and no trace either — just
/// a `bad inbound line` on the Worker's stderr, which the Supervisor pipes
/// to `/dev/null`. And only the LONG subagent tasks hit it, which is what
/// made it look intermittent.
///
/// WHY A THREAD AND NOT A TASK: the read must never be cancelled, and
/// tokio's own `stdin` parks a BLOCKING-POOL task per pending read, which
/// `Runtime::drop` then waits for (that hung the Worker's `close` → exit-0
/// contract when this reader was a task). A plain thread blocked in
/// `std::io::stdin()` loses no bytes and does not hold the runtime down.
pub fn spawn_stdin_reader<R>(stdin: R, tx: mpsc::UnboundedSender<Inbound>)
where
    R: std::io::Read + Send + 'static,
{
    let _ = std::thread::Builder::new()
        .name("worker-stdin".to_string())
        .spawn(move || {
            let mut stdin = std::io::BufReader::new(stdin);
            let mut line = String::new();
            loop {
                line.clear();
                match stdin.read_line(&mut line) {
                    // stdin EOF (the clean-EOF path — the main loop exits 0).
                    Ok(0) => break,
                    Ok(_) => {
                        let line = line.trim_end_matches(['\n', '\r']).to_string();
                        if line.is_empty() {
                            continue;
                        }
                        match decode_inbound(&line) {
                            Ok(msg) => {
                                if tx.send(msg).is_err() {
                                    break; // the main loop is gone.
                                }
                            }
                            Err(e) => {
                                eprintln!("worker: bad inbound line: {e}");
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("worker: stdin read failed: {e}");
                        break;
                    }
                }
            }
        });
}

/// Write one outbound frame to stdout, stamped with the next `frameSeq`
/// (the writer task serializes all normal output).
async fn write_frame<W>(
    stdout: &std::sync::Arc<tokio::sync::Mutex<W>>,
    frame_seq: &std::sync::atomic::AtomicU64,
    frame: &Outbound,
) where
    W: tokio::io::AsyncWrite + Unpin,
{
    // Stamp INSIDE the stdout lock so wire order and `frameSeq` order cannot
    // diverge.
    let mut w = stdout.lock().await;
    let line = stamp_outbound(frame_seq, frame);
    if w.write_all(line.as_bytes()).await.is_err() || w.flush().await.is_err() {
        eprintln!("worker: stdout write failed (the Supervisor is gone?)");
    }
}

/// Write one outbound frame to stdout with NO `frameSeq` — the two
/// pre-session handshake frames (`hello`, `ready`). They are emitted
/// before any `Start`, so there is no session to number; keeping them
/// unstamped also keeps the cursor at 1 for the first real frame.
async fn write_frame_unstamped<W>(stdout: &std::sync::Arc<tokio::sync::Mutex<W>>, frame: &Outbound)
where
    W: tokio::io::AsyncWrite + Unpin,
{
    let line = encode_outbound(frame);
    write_line(stdout, &line).await;
}

/// The one stdout write (both writers above — the error is a lost
/// Supervisor, which the loop's own exit conditions observe).
async fn write_line<W>(stdout: &std::sync::Arc<tokio::sync::Mutex<W>>, line: &str)
where
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut w = stdout.lock().await;
    if w.write_all(line.as_bytes()).await.is_err() || w.flush().await.is_err() {
        eprintln!("worker: stdout write failed (the Supervisor is gone?)");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex as StdMutex};
    use std::time::Duration;

    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWrite};
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use super::{WorkerCore, WorkerLoop};
    use crate::harness::catalog::{Model, ModelCatalog};
    use crate::worker::core::LoopHandles;
    use crate::worker::protocol::{Inbound, Outbound, StartEnv, StartMode};
    use archimedes_codes_harness_core::events::RpcEvent;
    use archimedes_codes_harness_mcp::NoOpenRequester;

    fn make_worker<W>(
        stdout: Arc<tokio::sync::Mutex<W>>,
        core: WorkerCore,
        outbound_tx: mpsc::UnboundedSender<Outbound>,
        outbound_rx: mpsc::UnboundedReceiver<Outbound>,
    ) -> (WorkerLoop<W>, mpsc::UnboundedSender<Inbound>)
    where
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (inbound_tx, inbound_rx) = mpsc::unbounded_channel();
        let (crash_ok_tx, crash_ok_rx) = mpsc::channel(1);
        (
            WorkerLoop {
                core,
                outbound_tx,
                outbound_rx,
                inbound_rx,
                stdout,
                frame_seq: Arc::new(std::sync::atomic::AtomicU64::new(0)),
                crash_ok_rx,
                crash_ok: false,
                crash_ok_tx: Some(crash_ok_tx),
                loop_started: false,
            },
            inbound_tx,
        )
    }

    fn default_worker<W>(
        stdout: Arc<tokio::sync::Mutex<W>>,
    ) -> (
        WorkerLoop<W>,
        mpsc::UnboundedSender<Outbound>,
        mpsc::UnboundedSender<Inbound>,
    )
    where
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (outbound_tx, outbound_rx) = mpsc::unbounded_channel();
        let (core, _) = WorkerCore::new(outbound_tx.clone(), Arc::new(NoOpenRequester));
        let (worker, inbound_tx) = make_worker(stdout, core, outbound_tx.clone(), outbound_rx);
        (worker, outbound_tx, inbound_tx)
    }

    fn model() -> Model {
        Model {
            id: "m1".to_string(),
            provider: "fake".to_string(),
            base_url: "http://127.0.0.1:1/v1".to_string(),
            api_key: "k".to_string(),
            context_window: 100_000,
            cost_per_mtok_in: 0.0,
            cost_per_mtok_out: 0.0,
            supports_tools: true,
            supports_thinking: false,
            thinking_levels: Vec::new(),
            api: Some("openai-completions".to_string()),
        }
    }

    fn test_env() -> StartEnv {
        let model = model();
        StartEnv::from_parts(
            "s1".to_string(),
            "/tmp".to_string(),
            StartMode::Fresh,
            None,
            model.clone(),
            ModelCatalog {
                models: vec![model],
                ..Default::default()
            },
            None,
            true,
            Some(Vec::new()),
            "/tmp".to_string(),
            false,
            None,
            None,
        )
    }

    fn custom_core(
        outbound: mpsc::UnboundedSender<Outbound>,
        task: tokio::task::JoinHandle<()>,
        cancel: CancellationToken,
        turn_cancel: Arc<StdMutex<CancellationToken>>,
        started: Arc<std::sync::atomic::AtomicBool>,
    ) -> WorkerCore {
        let task = Arc::new(StdMutex::new(Some(task)));
        let (prompt_tx, _prompt_rx) = mpsc::channel(8);
        let (control_tx, _control_rx) = mpsc::channel(8);
        WorkerCore::new(outbound, Arc::new(NoOpenRequester))
            .0
            .with_build_loop(move |_| {
                started.store(true, std::sync::atomic::Ordering::SeqCst);
                LoopHandles {
                    task: task.lock().unwrap().take().expect("one test loop"),
                    prompt_tx: prompt_tx.clone(),
                    turn_cancel: turn_cancel.clone(),
                    cancel: cancel.clone(),
                    control_tx: control_tx.clone(),
                }
            })
    }

    #[tokio::test]
    async fn output_and_events_keep_their_causal_order() {
        let (stdout, reader) = tokio::io::duplex(64 * 1024);
        let mut reader = tokio::io::BufReader::new(reader);
        let (mut worker, outbound_tx, _inbound_tx) =
            default_worker(Arc::new(tokio::sync::Mutex::new(stdout)));

        outbound_tx
            .send(Outbound::SinkFrame {
                event: "session-update".to_string(),
                payload: serde_json::json!({"update": {"content": {"text": "A1"}}}),
            })
            .unwrap();
        outbound_tx
            .send(Outbound::Event {
                event: RpcEvent::agent_settled,
            })
            .unwrap();
        outbound_tx
            .send(Outbound::SinkFrame {
                event: "session-update".to_string(),
                payload: serde_json::json!({"update": {"content": {"text": "A2"}}}),
            })
            .unwrap();
        outbound_tx
            .send(Outbound::Event {
                event: RpcEvent::turn_start,
            })
            .unwrap();

        let run = tokio::spawn(async move { worker.run().await });
        let mut received = Vec::new();
        for _ in 0..4 {
            let mut line = String::new();
            tokio::time::timeout(Duration::from_secs(2), reader.read_line(&mut line))
                .await
                .expect("the ordered frames arrive")
                .expect("stdout remains readable");
            received.push(serde_json::from_str::<serde_json::Value>(line.trim()).unwrap());
        }
        run.abort();

        let kinds = received
            .iter()
            .map(|frame| {
                if frame["type"] == "event" {
                    format!(
                        "event:{}",
                        frame["event"]["type"].as_str().unwrap_or_default()
                    )
                } else {
                    format!(
                        "sink:{}",
                        frame["payload"]["update"]["content"]["text"]
                            .as_str()
                            .unwrap_or_default()
                    )
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(
            kinds,
            vec![
                "sink:A1",
                "event:agent_settled",
                "sink:A2",
                "event:turn_start"
            ],
            "the outbound stream must preserve causal emission order"
        );
    }

    #[tokio::test]
    async fn abort_is_processed_while_output_is_backlogged() {
        let (stdout, _reader) = tokio::io::duplex(1);
        let (outbound_tx, outbound_rx) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        let turn_cancel = Arc::new(StdMutex::new(CancellationToken::new()));
        let loop_started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let core = custom_core(
            outbound_tx.clone(),
            tokio::spawn(std::future::pending::<()>()),
            cancel,
            turn_cancel.clone(),
            loop_started.clone(),
        );
        let (mut worker, inbound_tx) = make_worker(
            Arc::new(tokio::sync::Mutex::new(stdout)),
            core,
            outbound_tx.clone(),
            outbound_rx,
        );
        let run = tokio::spawn(async move { worker.run().await });

        inbound_tx
            .send(Inbound::Start(Box::new(test_env())))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while !loop_started.load(std::sync::atomic::Ordering::SeqCst) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the test loop starts");

        // Keep the output arm ready continuously. A biased output-first poll
        // never gets to inbound_rx, so Abort remains unprocessed.
        let producer = tokio::spawn(async move {
            for _ in 0..1_000_000 {
                outbound_tx
                    .send(Outbound::SinkFrame {
                        event: "session-update".to_string(),
                        payload: serde_json::json!({}),
                    })
                    .unwrap();
                tokio::task::yield_now().await;
            }
        });
        inbound_tx.send(Inbound::Abort).unwrap();

        let cancelled = tokio::time::timeout(Duration::from_millis(100), async {
            while !turn_cancel.lock().unwrap().is_cancelled() {
                tokio::task::yield_now().await;
            }
        })
        .await;
        producer.abort();
        run.abort();
        assert!(
            cancelled.is_ok(),
            "Abort must be handled while output remains backlogged"
        );
    }

    #[tokio::test]
    async fn close_flushes_cancellation_output_before_exiting() {
        let (stdout, reader) = tokio::io::duplex(64 * 1024);
        let mut reader = tokio::io::BufReader::new(reader);
        let (outbound_tx, outbound_rx) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();
        let task_outbound = outbound_tx.clone();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            task_cancel.cancelled().await;
            let _ = task_outbound.send(Outbound::SinkFrame {
                event: "session-update".to_string(),
                payload: serde_json::json!({"update": {"content": {"text": "cancellation-output"}}}),
            });
            let _ = done_tx.send(());
        });
        let turn_cancel = Arc::new(StdMutex::new(CancellationToken::new()));
        let loop_started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let core = custom_core(
            outbound_tx.clone(),
            task,
            cancel,
            turn_cancel,
            loop_started.clone(),
        );
        let (mut worker, inbound_tx) = make_worker(
            Arc::new(tokio::sync::Mutex::new(stdout)),
            core,
            outbound_tx.clone(),
            outbound_rx,
        );
        let run = tokio::spawn(async move { worker.run().await });

        inbound_tx
            .send(Inbound::Start(Box::new(test_env())))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while !loop_started.load(std::sync::atomic::Ordering::SeqCst) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the test loop starts");
        inbound_tx.send(Inbound::Close).unwrap();
        tokio::time::timeout(Duration::from_secs(2), run)
            .await
            .expect("Close does not hang")
            .expect("the worker loop exits");
        tokio::time::timeout(Duration::from_secs(2), done_rx)
            .await
            .expect("the cancellation output was produced")
            .expect("the cancellation task finished");

        let mut output = String::new();
        tokio::time::timeout(Duration::from_secs(2), reader.read_to_string(&mut output))
            .await
            .expect("stdout closes after the queued output is flushed")
            .expect("stdout is readable");
        assert!(
            output.contains("cancellation-output"),
            "Close must flush cancellation output produced by the loop task"
        );
    }
}
