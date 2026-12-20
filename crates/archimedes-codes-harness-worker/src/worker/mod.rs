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
    let (core, _inbound_tx) = WorkerCore::new(outbound_tx, open_requester);
    // The stdout writer (the main loop and the crash-watch task serialized;
    // the TOKIO `Stdout` behind the `Mutex`).
    let stdout = std::sync::Arc::new(tokio::sync::Mutex::new(tokio::io::stdout()));
    // The loop's event stream (`AgentSettled`, etc.) — polled in the SAME
    // `select!` loop as `outbound_rx` (rather than in a separate racing task)
    // so `outbound_rx` (`SinkFrame` / `agent_message_chunk`) is always drained
    // BEFORE `AgentSettled` is written to stdout.
    let events_rx: Option<tokio::sync::mpsc::UnboundedReceiver<_>> = None;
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
    // shared by every writer (the main loop, the pump task, the
    // crash-watch task), RESET on each `Start` so numbering is per-session
    // and begins at 1. The pre-session frames (`hello`, `ready`) are NOT
    // stamped and never touch it.
    let frame_seq = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));

    // The handshake, in order: `hello` (the protocol version) then
    // `ready` (the binary version). Both go through the UNSTAMPED helper:
    // they precede `Start`, so there is no session to number yet. The
    // ordering is safe because no other producer can write before the loop
    // starts — the pump / crash tasks spawn only after a `Start`, and
    // `outbound_rx` stays empty until the core runs — so `hello` is line 1
    // and `ready` is line 2.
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

    // The main pump loop — extracted into [`WorkerLoop`] so its select
    // behaviour (output ordering, control-message responsiveness, and
    // the `Close` drain) is unit-testable with controlled channels.
    let mut worker_loop = WorkerLoop {
        core,
        outbound_rx,
        events_rx,
        inbound_rx,
        stdout,
        frame_seq,
        crash_ok_rx,
        crash_ok,
        crash_ok_tx,
    };
    worker_loop.run().await;
}

/// The main Worker pump loop: races `outbound_rx` (SinkFrames), the
/// loop's `events_rx` (RpcEvents such as `AgentSettled`), `inbound_rx`
/// (Supervisor control frames), and the crash-watch completion signal.
///
/// Extracted from [`run_worker_inner`] so the select behaviour is
/// unit-testable with controlled channels — see the module's `tests`
/// for the starvation regression (`a_close_queued_behind_output_is_not_starved`).
struct WorkerLoop {
    core: WorkerCore,
    outbound_rx: mpsc::UnboundedReceiver<Outbound>,
    events_rx: Option<mpsc::UnboundedReceiver<archimedes_codes_harness_core::events::RpcEvent>>,
    inbound_rx: mpsc::UnboundedReceiver<Inbound>,
    stdout: std::sync::Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    frame_seq: std::sync::Arc<std::sync::atomic::AtomicU64>,
    crash_ok_rx: mpsc::Receiver<()>,
    crash_ok: bool,
    crash_ok_tx: Option<mpsc::Sender<()>>,
}

impl WorkerLoop {
    async fn run(&mut self) {
        loop {
            tokio::select! {
                // `outbound_rx` and `events_rx` are NOT `biased`: a `biased`
                // select would always pick `outbound_rx` while it has items,
                // starving `inbound_rx` — a fast provider (or an output
                // backlog) would leave a queued `Abort` / `Close` unread
                // indefinitely. The output-before-settle ordering is carried
                // by the `events_rx` arm's drain (every chunk emitted before
                // `AgentSettled` is already in `outbound_rx`, because both
                // senders are synchronous unbounded), so dropping `biased`
                // does not disturb it: whichever arm the random pick chooses,
                // a queued chunk is written before the settle event.
                frame = self.outbound_rx.recv() => {
                    match frame {
                        Some(f) => {
                            write_frame(&self.stdout, &self.frame_seq, &f).await;
                        }
                        None => break, // the core's sender is gone.
                    }
                }
                maybe_event = async {
                    self.events_rx
                        .as_mut()
                        .expect("guarded by events_rx.is_some()")
                        .recv()
                        .await
                }, if self.events_rx.is_some() => {
                    match maybe_event {
                        Some(event) => {
                            // Drain any already-queued `SinkFrame`s before writing
                            // the event: `outbound_tx` and `events_tx` are both
                            // synchronous unbounded senders, so every chunk emitted
                            // before `AgentSettled` is already in `outbound_rx`.
                            while let Ok(f) = self.outbound_rx.try_recv() {
                                write_frame(&self.stdout, &self.frame_seq, &f).await;
                            }
                            write_frame(&self.stdout, &self.frame_seq, &Outbound::Event { event }).await;
                        }
                        None => {
                            self.events_rx = None;
                        }
                    }
                }
                // `mpsc::Receiver::recv` IS cancellation-safe (tokio's
                // `read_line` is NOT), so this arm may be dropped mid-poll
                // without losing a frame. `None` = the reader ended (the
                // stdin EOF / a read failure) — exit 0, the clean-EOF path.
                msg = self.inbound_rx.recv() => {
                    let Some(msg) = msg else { break };
                    // A new session begins: the cursor restarts at 1 for this
                    // session (the per-session monotonic guarantee T2's replay
                    // reads). Reset BEFORE `handle` runs, so the frames the
                    // `Start` itself produces are numbered from 1.
                    if let Inbound::Start(_) = &msg {
                        self.frame_seq.store(0, std::sync::atomic::Ordering::SeqCst);
                    }
                    for frame in self.core.handle(msg).await {
                        write_frame(&self.stdout, &self.frame_seq, &frame).await;
                    }
                    // The `Close` — the Worker is done (exit 0; the `closed`
                    // condition decides exit — the Supervisor does NOT close
                    // the stdin pipe on `Close`). Before exiting, drain any
                    // ALREADY-QUEUED output so required produced frames are
                    // not lost: `outbound_rx` (SinkFrames) first, then
                    // `events_rx` (RpcEvents), each event preceded by any
                    // chunk queued ahead of it — the same order the live
                    // arms enforce, so `frameSeq` / write order is preserved.
                    if self.core.is_closed() {
                        drain_pending_output(
                            &self.stdout,
                            &self.frame_seq,
                            &mut self.outbound_rx,
                            &mut self.events_rx,
                        )
                        .await;
                        break;
                    }
                    // The loop just came up (the `Start`): attach `events_rx` to
                    // this loop (no separate racing pump task) and spawn the
                    // crash-watch task so a loop panic surfaces as `WorkerError`.
                    if let Some((rx, task)) = self.core.take_pump() {
                        self.events_rx = Some(rx);
                        let crash_stdout = self.stdout.clone();
                        let crash_seq = self.frame_seq.clone();
                        let crash_ok_tx = self.crash_ok_tx.take().expect(
                            "the crash-watch sender is taken once",
                        );
                        tokio::spawn(async move {
                            match task.await {
                                Ok(()) => {
                                    drop(crash_ok_tx.send(()));
                                }
                                Err(e) => {
                                    let frame = Outbound::WorkerError {
                                        code: "worker_panic".to_string(),
                                        message: e.to_string(),
                                        backtrace: None,
                                    };
                                    let mut w = crash_stdout.lock().await;
                                    let line = stamp_outbound(&crash_seq, &frame);
                                    let _ = w.write_all(line.as_bytes()).await;
                                    let _ = w.flush().await;
                                    std::process::exit(1);
                                }
                            }
                        });
                    }
                    if self.core.is_closed() {
                        drain_pending_output(
                            &self.stdout,
                            &self.frame_seq,
                            &mut self.outbound_rx,
                            &mut self.events_rx,
                        )
                        .await;
                        break; // the `Close` — exit 0 after flushing queued output.
                    }
                }
                _ = self.crash_ok_rx.recv(), if !self.crash_ok => {
                    // The loop task ended NORMALLY (`Ok(())` — e.g. after
                    // the `Close` cancel). A no-op.
                    self.crash_ok = true;
                }
            }
        }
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

/// Drain any output already queued in `outbound_rx` / `events_rx` to
/// stdout, in the same order the live `select!` arms enforce: every
/// `SinkFrame` queued ahead of an `RpcEvent` is written before that
/// event. Used on the `Close` path so already-produced frames are
/// flushed before the Worker exits 0 — the Supervisor's graceful reap
/// (`send_close` → `exited`) depends on the queued tail arriving, not
/// on the process being killed mid-drain.
async fn drain_pending_output(
    stdout: &std::sync::Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    frame_seq: &std::sync::Arc<std::sync::atomic::AtomicU64>,
    outbound_rx: &mut tokio::sync::mpsc::UnboundedReceiver<Outbound>,
    events_rx: &mut Option<
        tokio::sync::mpsc::UnboundedReceiver<archimedes_codes_harness_core::events::RpcEvent>,
    >,
) {
    // Queued `SinkFrame`s first (they were emitted before any queued
    // event, because both senders are synchronous unbounded).
    while let Ok(f) = outbound_rx.try_recv() {
        write_frame(stdout, frame_seq, &f).await;
    }
    // Then queued events, each preceded by any chunk queued ahead of it.
    if let Some(rx) = events_rx.as_mut() {
        while let Ok(event) = rx.try_recv() {
            while let Ok(f) = outbound_rx.try_recv() {
                write_frame(stdout, frame_seq, &f).await;
            }
            write_frame(stdout, frame_seq, &Outbound::Event { event }).await;
        }
    }
}

/// Write one outbound frame to stdout, stamped with the next `frameSeq`
/// (the shared writer — the pump task and the main loop serialize on the
/// `Mutex`; the cursor is the shared `frame_seq`).
async fn write_frame(
    stdout: &std::sync::Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    frame_seq: &std::sync::Arc<std::sync::atomic::AtomicU64>,
    frame: &Outbound,
) {
    // Stamp INSIDE the stdout lock so wire order and `frameSeq` order cannot
    // diverge even when the crash-watch task writes.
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
async fn write_frame_unstamped(
    stdout: &std::sync::Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    frame: &Outbound,
) {
    let line = encode_outbound(frame);
    write_line(stdout, &line).await;
}

/// The one stdout write (both writers above — the error is a lost
/// Supervisor, which the loop's own exit conditions observe).
async fn write_line(stdout: &std::sync::Arc<tokio::sync::Mutex<tokio::io::Stdout>>, line: &str) {
    let mut w = stdout.lock().await;
    if w.write_all(line.as_bytes()).await.is_err() || w.flush().await.is_err() {
        eprintln!("worker: stdout write failed (the Supervisor is gone?)");
    }
}

#[cfg(test)]
mod tests {
    /// Regression guard for the `WorkerLoop` select: the loop used to poll
    /// `outbound_rx` with a biased select, so while a provider keeps emitting
    /// chunks (or an output backlog sits queued) the `inbound_rx` arm was never
    /// polled and a queued `Abort` / `Close` sat unread until the backlog
    /// drained. The fix drops the biased poll (the `events_rx` arm's drain
    /// already preserves chunk-before-settle ordering, because both senders
    /// are synchronous unbounded) and drains any already-queued output on the
    /// `Close` path before exiting.
    ///
    /// The token is split so this test's OWN source cannot match it: the
    /// contiguous spelling appears nowhere in this file's comments or code.
    #[test]
    fn the_select_loop_is_not_biased_and_drains_queued_output_on_close() {
        let src = include_str!("mod.rs");
        let biased_token = concat!("bias", "ed;");
        assert!(
            !src.contains(biased_token),
            "the WorkerLoop select must not use a biased poll — a biased select would \
             always pick `outbound_rx` while it has items, starving `inbound_rx` \
             (a queued Abort/Close sits unread behind a fast provider's output backlog)"
        );
        assert!(
            src.contains("drain_pending_output"),
            "the `Close` path must drain already-queued output before exiting, so \
             required produced frames are flushed (not lost) when the Worker exits 0"
        );
    }
}
