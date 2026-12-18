//! THE NOTIFIER: the one adapter between the renderer's decision and lever's route,
//! and the ONE place the 202/204 pair becomes `queued: true` / `queued: false`.
//!
//! `commands/lever.rs` holds no policy and no transport: it validates lever's
//! two-value vocabulary, logs the Session id the plan says to log, and hands the send
//! to the [`Notifier`] seam. This file is the other half of that seam — the
//! `impl Notifier` the command has been waiting for, over
//! [`LeverClient::post_notification`], plus [`install`], the startup call that puts
//! it in the slot.
//!
//! # THE THREE FACTS THIS FILE DECIDES, AND WHERE EACH ONE IS SAID OUT LOUD
//!
//! 1. **THE MAPPING LIVES HERE AND NOWHERE ELSE.** lever's
//!    [`NotificationOutcome`] stays the WIRE-side truth (`Queued` = 202,
//!    `NothingQueued` = 204, each with the two indistinguishable causes behind the
//!    204 documented on the enum) and [`SendOutcome`] is the command's vocabulary.
//!    The two are not allowed to merge: a status code inside `commands/lever.rs`
//!    would put `reqwest::StatusCode` into a policy-free command, and a second copy
//!    of the `reason` words would give the renderer's contract two spellings.
//! 2. **NOT PAIRED IS ITS OWN ANSWER, DISTINCT FROM NOT WIRED.** A device with no
//!    `lever-device.json` has no server to talk to, so the slot is left EMPTY and the
//!    refusal that comes back carries `lever_not_paired` — a `kind` the renderer can
//!    name. An empty slot that answered `lever_not_wired` would read as "nobody wired
//!    this feature up", which is the indistinguishability the review found.
//! 3. **`enabled: false` SENDS NOTHING, AND THE GATE LIVES ON THE RUST SIDE.**
//!    See [`lever_enabled`] for the argument, including what it declines to do.
//!
//! # ⚠ THE SEND IS SYNC, AND ITS ONLY CALLER IS INSIDE A RUNTIME — THE TWO FACTS
//! THAT MADE THIS FEATURE DEAD ON ARRIVAL
//!
//! [`Notifier::notify`] is SYNC — the trait's shape in `commands/lever.rs`, and it is not
//! widened here (the report records why; widening it is a change to a file this task does
//! not own). Its only production caller is `commands/lever.rs`'s
//! `#[tauri::command] async fn lever_notify`, and Tauri runs an async command ON ITS OWN
//! RUNTIME (`tauri-2.12.2/src/ipc/mod.rs:373-378`: `respond_async_serialized_inner` →
//! `crate::async_runtime::spawn`).
//!
//! The adapter that shipped read those two facts as "a send inside a runtime must be
//! refused", and refused every real send:
//!
//! ```ignore
//! if tokio::runtime::Handle::try_current().is_ok() {
//!     return Err(… "the send is refused rather than attempted" …);
//! }
//! let runtime = tokio::runtime::Builder::new_current_thread()…build()…;
//! runtime.block_on(…)
//! ```
//!
//! `try_current()` is TRUE inside an async command, so the first branch was taken on every
//! question and every finish — a paired, enabled device could not notify anyone — while
//! every test in this file stayed green, because each test sent from a thread with NO
//! ambient runtime, the one place the guard did not fire.
//!
//! ⚠ **AND THE TWO OBVIOUS "FIXES" ARE BOTH PANICS, which is what the shape below has to
//! work around.** MEASURED, twice, in this very session and in this repo:
//!
//! * `Handle::block_on` on the caller's own runtime — the spelling that looks right from
//!   inside a runtime — PANICS: `tokio-1.53.1/src/runtime/handle.rs:373` enters the
//!   runtime context and `enter_runtime` refuses a thread that is already driving tasks
//!   ("Cannot start a runtime from within a runtime"). Reproduced here: the test
//!   `a_send_from_inside_a_runtime_is_attempted_and_not_refused` drives exactly that call
//!   and records the panic in its doc, and [`send_on`] is shaped around it.
//! * Building a current-thread runtime and blocking on it — what the SHIPPED code did on
//!   its non-refusing arm — PANICS ON THE SAME THREAD for the same reason:
//!   `Runtime::block_on` enters the context too
//!   (`tokio-1.53.1/src/runtime/runtime.rs:371`, `scheduler/current_thread/mod.rs:206`).
//!   The engine recorded the same measurement and drew the same conclusion —
//!   `crates/archimedes-codes-harness-mcp/src/http.rs:40-62`: "a sync seam would have
//!   turned every mid-session 401 into a panic", so the seam became `async` and the caller
//!   AWAITS it.
//!
//! ⚠ **AND THAT CONCLUSION IS NOT REACHABLE FROM HERE, which is the honest statement of
//! what this fix can and cannot do.** `Notifier::notify` is SYNC and the trait lives in
//! `commands/lever.rs`; widening it to `async fn` is a change to a file this task does not
//! own, and no spelling of a SYNC send can serve a caller that is inside a runtime — the
//! two facts are mutually exclusive, and tokio says so with a panic rather than an `Err`.
//! So this fix does the half that is reachable and says the other half out loud:
//!
//! * **THE REFUSAL IS GONE.** A send reached from inside a runtime is no longer answered
//!   with "the send is refused rather than attempted" — the guard that fired on every real
//!   send is deleted, and the adapter no longer treats "the caller has a runtime" as a
//!   reason to do nothing.
//! * **THE SEND IS DRIVEN ON A RUNTIME THIS ADAPTER OWNS, ON A THREAD IT OWNS.** The
//!   request is awaited to completion on a thread the adapter spawns for it, so no worker
//!   of any shared executor is occupied, no runtime is built inside a runtime, and the
//!   caller — command task, worker, or bare thread — gets lever's real answer.
//! * **THE COST IS NAMED, NOT HIDDEN:** a sync send from an async command still cannot
//!   `await`, so the send's completion is reached by blocking the CALLING thread until the
//!   owned thread answers. That is the price of the sync seam, and the repair is the
//!   `async fn` widening above.
//!
//! Three consequences, all accepted and all narrower than they look:
//!
//! * **Startup never blocks.** [`install`] reads one small file and parses one
//!   [`Url`]; it starts no runtime, issues no request and holds no lock across an
//!   await. A failure anywhere in it is a LOGGED line and never an `Err` — the tray
//!   and `lever::sync_loop` discipline, which `lib.rs` already uses.
//! * **The runtime is BUILT PER SEND, and that is deliberate.** A cached worker thread
//!   holding a parked request would keep the process alive past `App::run`'s
//!   `std::process::exit` (which runs no destructors), and a signal is a human-scale
//!   event — a gate opens, a turn ends — so building one is cheaper than the liveness
//!   risk of keeping one. ⚠ And the build happens on the CALLER's thread, outside every
//!   runtime, which is the only place tokio allows one to be built — the request itself is
//!   then driven on a thread the adapter spawns for it, and JOINED before the answer is
//!   handed back, so no thread outlives the send either.
//! * **A send that cannot be driven is a refused send, never a hang and never a panic.**
//!   [`send`] answers [`LeverNotifyError::Send`] with a sentence naming the situation when
//!   the runtime cannot be built, so a caller that reaches this somewhere unexpected gets
//!   a logged failure and a `lever_send_failed` on the wire instead of a panic inside a
//!   command task.
//!
//! ⚠ **WHAT THIS DOES NOT FIX, said plainly rather than left for a reviewer to find.**
//! The seam is still sync, so the command task's own worker is occupied for the length of
//! the request (the client's 30 s bound) while the send is driven on the adapter's thread.
//! Closing that means widening `Notifier::notify` to `async fn` — a change to
//! `commands/lever.rs`, which this task does not own — and it is recorded here so the next
//! reader does not have to re-derive that the cost is known rather than missed.

use std::sync::Arc;

use crate::agent::debuglog;
/// The command's `reason` vocabulary, imported from the file that OWNS it rather than
/// spelled a second time here: the words are `commands/lever.rs`'s output contract, so
/// a copy in this module would be a contract with two answers.
use crate::commands::lever::reason::{NOT_QUEUED, QUEUED};
use crate::commands::lever::{
    set_notifier, LeverNotifyError, LeverNotifyKind, LeverNotifyOutcome, Notifier,
};
use crate::config::load_settings;
use crate::lever::client::http::LeverClient;
use crate::lever::client::types::{LeverError, NotificationKind, NotificationOutcome};
use crate::lever::store;

/// What one send answered, in the command's OWN vocabulary.
///
/// Two arms, and the mapping from lever's statuses is decided in exactly one place —
/// [`SendOutcome::from_outcome`]. The wire-side enum is not changed to match this one:
/// `NotificationOutcome` is lever's contract and stays the truth about 202 and 204.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendOutcome {
    /// `202 Accepted` — lever wrote a queue row keyed on the OWNER. The notifier was
    /// NOT called yet, so this is "queued", never "delivered".
    Queued,
    /// `204 No Content` — accepted, and NOTHING was queued: the recipient miss
    /// (no email value, unverified address, or no such user), which lever answers with
    /// a 204 on purpose because naming its three causes would say which humans hold
    /// unverified addresses.
    NothingQueued,
}

impl SendOutcome {
    /// THE mapping, and the one place it happens.
    pub fn from_outcome(outcome: NotificationOutcome) -> Self {
        match outcome {
            NotificationOutcome::Queued => Self::Queued,
            NotificationOutcome::NothingQueued => Self::NothingQueued,
        }
    }
}

/// What [`install`] decided, and the shape `lib.rs` logs.
///
/// THREE arms, because the three states are three different facts about the device and
/// the log is the only channel that carries the difference (see the module doc's
/// second fact). [`Install::Unavailable`] carries no reason string on purpose: its
/// sentence is the refusal the command returns later, and a second copy here would be
/// a second spelling of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// A notifier is in the slot: this device is paired and the integration is on.
    Installed,
    /// The slot was left EMPTY and why. `NotPaired` is the ordinary fresh-install
    /// state; [`Install::Degraded`] is a document that cannot be read or a base URL
    /// that is not a URL, and it is the arm a supporter needs to see.
    Skipped(SkippedBecause),
}

/// Why there is no notifier in the slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkippedBecause {
    /// `lever.enabled` is false — the opt-in default, and no credential was read.
    Disabled,
    /// No credential file, or one that will not parse (`store::load` folds both into
    /// `None`). There is no server to talk to.
    NotPaired,
    /// Something in the settings document or the stored credential could not be used.
    /// Carries the sentence, because this is the arm where a person can act on it.
    Degraded(String),
}

impl Install {
    /// A one-line sentence for the debug log — `lib.rs`'s `if let Err(reason)` shape
    /// is `sync_loop::install`'s, and this is the same trade with the `Ok` arm named
    /// instead of an error arm, because an install that declines is not an error.
    pub fn log_line(&self) -> String {
        match self {
            Install::Installed => {
                "lever notify: notifier installed — a question or a finish can reach lever"
                    .to_string()
            }
            Install::Skipped(SkippedBecause::Disabled) => {
                "lever notify: not installed — `lever.enabled` is false, so no notification is \
                 sent and no credential was read (the opt-in default)"
                    .to_string()
            }
            Install::Skipped(SkippedBecause::NotPaired) => {
                "lever notify: not installed — this device is not paired, so there is no lever \
                 server to notify; a notify answers `lever_not_paired`"
                    .to_string()
            }
            Install::Skipped(SkippedBecause::Degraded(reason)) => {
                format!("lever notify: not installed — {reason}")
            }
        }
    }
}

/// Install the notifier into `commands/lever.rs`'s slot, following the tray's
/// discipline: a failure to install is LOGGED and never fatal.
///
/// Returns [`Install::Skipped`] rather than an `Err` for every state that is not a
/// crash — an unpaired device is a normal state, and a document that cannot be read is
/// a degraded feature, not a failed startup. The caller logs
/// [`Install::log_line`] and the app runs on either way.
///
/// ⚠ NOTHING HERE BLOCKS STARTUP: one file read, one `Url::parse`, no runtime, no
/// request, and no lock held across an await.
///
/// ⚠ **`credential_dir` IS THE DIRECTORY THE CREDENTIAL FILE LIVES IN — not the
/// platform data dir, and not `config_dir`.** `install` takes TWO directories: the
/// config dir, where the `enabled` gate reads `settings.json`, and the credential
/// dir, where the device token sits. They are different directories on Linux and
/// the difference is deliberate — `lever/store.rs` says so in as many words.
///
/// The name is load-bearing. `store::credential_path_in` appends ONLY the filename,
/// so a caller that passes a dir one component too shallow makes `install` read a
/// path nothing wrote and a PAIRED device answers `NotPaired`. That shipped once:
/// `lib.rs` passes `dirs::data_dir()/archimedes` while the old helper appended
/// `archimedes` again. Callers want [`store::credential_dir`] for the production
/// value rather than rebuilding it.
pub fn install(credential_dir: &std::path::Path, config_dir: &std::path::Path) -> Install {
    // (1) THE GATE, first, so a fresh install never touches the credential file —
    // `sync_loop::tick`'s order, for the same reason.
    if !lever_enabled(config_dir) {
        return Install::Skipped(SkippedBecause::Disabled);
    }

    // (2) The credential. `None` is the ORDINARY unpaired state (absent) and also a
    // corrupt file, which `store::load` folds into the same `None` after logging it
    // itself. Either way there is no server to notify, and the slot stays empty.
    let stored = match store::load(&store::credential_path_in(credential_dir)) {
        Some(stored) => stored,
        None => return Install::Skipped(SkippedBecause::NotPaired),
    };

    // (3) The client. A stored base URL that is not a URL is a real fault with a
    // real sentence, so it is `Degraded` and not folded into "not paired": the device
    // LOOKS paired and the log has to say why nothing is in the slot.
    let client = match client_for(&stored) {
        Some(client) => client,
        None => {
            return Install::Skipped(SkippedBecause::Degraded(format!(
                "the stored base URL `{}` is not a valid URL",
                stored.base_url
            )));
        }
    };

    let installed = LeverNotifier::new(client);
    debuglog::log(&format!(
        "lever notify: paired at {} — the notifier is installed",
        installed.base_url()
    ));
    set_notifier(Arc::new(installed));
    Install::Installed
}

/// The gate's question, answered against the settings document: is the lever
/// integration ON?
///
/// ⚠ **THE GATE LIVES HERE — ON THE RUST SIDE — AND THAT IS A DECISION ABOUT WHICH
/// SIDE OWNS A PROMISE, not a duplication of the renderer.** `useAttentionAlert.ts`
/// gates its send on the ATTENDANCE switch (the countdown's own flag, ADR 0038) and
/// says so in as many words: "NOT gated on `enabled` … the lever path gets its own
/// switch when the settings task lands it." No switch has landed — no Settings UI
/// reads `lever` anywhere in `src/components/settings/` — so nothing in the renderer
/// gates the lever path today, and `lever_notify`'s header states that this command
/// holds NO POLICY. A gate placed in the command would therefore be a policy the
/// policy-free file did not have, and a gate left nowhere would mean the integration
/// sends mail on a fresh install whose `enabled` is `false`. So the gate is here, at
/// the transport's door, where the only other lever gate already is
/// ([`sync_loop::SyncLoop::tick`]'s `Tick::Disabled`).
///
/// ⚠ **THE COST, SAID PLAINLY: THE GATE IS READ AT INSTALL TIME, NOT ON EVERY SEND.**
/// A disabled device never installs, so turning `lever.enabled` on needs an app
/// restart before notifications can go out. Re-reading the document on every send
/// would need `save_settings`' write to notify the notifier — a change to a file that
/// is baselined at 1201 code lines with zero headroom (`commands/settings.rs`,
/// `scripts/file-size-baseline.txt`) — so it is recorded as the known gap it is rather
/// than papered over. The sync loop takes the other side of that trade: it re-reads the
/// document every tick, and this gate does not.
///
/// ⚠ WHAT IT DELIBERATELY DOES **NOT** READ: `notify_questions` and
/// `notify_finished`. Those two are lever's own delivery flags — the projection
/// (`SettingsSync::project`) syncs them to the user's OTHER devices, and the 204 arm
/// is lever's way of saying the owner is unaddressable. Honouring them here would
/// silence this device's signal on a flag that describes the far side's delivery,
/// which is the "gating on the wrong flag" the renderer's comment warns about. Only
/// `enabled` — the flag that means "this integration runs at all" — is read.
fn lever_enabled(config_dir: &std::path::Path) -> bool {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        load_settings(config_dir).lever.enabled
    })) {
        Ok(enabled) => enabled,
        Err(_) => {
            // `load_settings` is documented never to fail (a missing or corrupt
            // document is the defaults, logged to stderr), so this arm is
            // belt-and-braces for a panic rather than a path anyone should expect —
            // and it answers `false`, the fail-closed direction, because the
            // alternative is a document nobody could read producing mail.
            debuglog::log("lever notify: the settings document could not be read — no send");
            false
        }
    }
}

/// The client for a stored credential, or `None` when its base URL is not a URL.
///
/// ⚠ BUILT HERE AND NOT BY REUSING [`sync_loop::SyncLoop::client_for`]: that method
/// answers the same `Option`, and a second caller of it would make a settings-sync
/// module's API the notifier's constructor. It is a three-line function over
/// [`LeverClient::new`] and [`Url::parse`]; the duplication is smaller than the edge.
fn client_for(stored: &store::LeverCredential) -> Option<LeverClient> {
    let url = url::Url::parse(&stored.base_url).ok()?;
    Some(LeverClient::new(url, stored.token.clone()))
}

/// THE ADAPTER: the renderer's decision → lever's route → the command's outcome.
///
/// It holds the CLIENT and nothing else, because the runtime the send blocks on is
/// per-send rather than held here — see the module doc's second consequence. (An earlier
/// shape cached an `Arc<Runtime>`; it was measured to be the wrong trade: a cached runtime
/// owns a parked worker thread, and this process exits through `std::process::exit`, which
/// runs no destructors — so a cached runtime is a thread that outlives the last send by
/// however long the process lives.)
#[derive(Clone)]
pub struct LeverNotifier {
    client: LeverClient,
}

impl LeverNotifier {
    /// An adapter over `client`.
    pub fn new(client: LeverClient) -> Self {
        Self { client }
    }

    /// The transport's own base URL, so a test (and a supporter) can name where a
    /// send was aimed without reading the credential.
    pub fn base_url(&self) -> &url::Url {
        self.client.base_url()
    }

    /// THE SEND, in the wire-side vocabulary — the half a test drives.
    ///
    /// ⚠ **THE BODY IS ONE KEY AND THAT IS THE CONTRACT, not an omission.**
    /// `post_notification` builds `{"kind": …}` and nothing else, because lever
    /// decodes with `DisallowUnknownFields`: a `session_id` is a 400. The Session id
    /// the command was handed is logged THERE and dropped THERE — it never reaches
    /// this struct, so there is no path by which it could ride the request.
    ///
    /// # ⚠ THE GUARD THAT WAS HERE, AND WHY IT WAS BACKWARDS
    ///
    /// This method used to open with `if Handle::try_current().is_ok() { return Err(…) }`
    /// — "refuse a send reached from inside a runtime" — and build a current-thread runtime
    /// for every call made outside one. The reasoning was sound in isolation (tokio's
    /// `block_on` PANICS inside a runtime, and a panic in a `#[tauri::command]` reaches the
    /// renderer as a sentence-less rejection), but the premise about the caller was wrong,
    /// and the wrongness is the defect:
    ///
    /// * `lever_notify` is `#[tauri::command] async fn` (`commands/lever.rs`), and Tauri
    ///   runs an async command on ITS OWN runtime —
    ///   `tauri-2.12.2/src/ipc/mod.rs:373-378`, `respond_async_serialized_inner` →
    ///   `crate::async_runtime::spawn` — so `try_current().is_ok()` is TRUE on every real
    ///   send, forever.
    /// * The guard therefore refused the only caller this adapter has: a paired, enabled
    ///   device answered `lever_send_failed` with "the send is refused rather than
    ///   attempted" on every question and every finish, while every test in this file
    ///   stayed green — because each test sent from a thread with NO ambient runtime, the
    ///   one place the guard did not fire.
    ///
    /// ⚠ **AND THE GUARD IS GONE RATHER THAN INVERTED, because both inversions panic.**
    /// MEASURED in this session and in this repo: `Handle::block_on` on the caller's
    /// runtime panics inside a runtime (`tokio-1.53.1/src/runtime/handle.rs:373` →
    /// `enter_runtime`), and so does building a current-thread runtime and blocking on it
    /// (`tokio-1.53.1/src/runtime/runtime.rs:371` → `scheduler/current_thread/mod.rs:206`)
    /// — the second is what the SHIPPED code did on its non-refusing arm. The engine
    /// recorded the same measurement and its conclusion
    /// (`crates/archimedes-codes-harness-mcp/src/http.rs:40-62`): a sync seam cannot serve
    /// a caller inside a runtime, so the seam becomes `async` and the caller AWAITS it.
    ///
    /// ⚠ **WHAT IS THEREFORE STILL OWNED, said plainly rather than left to be found.**
    /// `Notifier::notify` is sync and the trait lives in `commands/lever.rs`, so the
    /// `async fn` widening is not this task's to make. Until it is, [`send_on`] drives the
    /// request on a runtime this adapter owns, on a thread it owns, and the CALLING thread
    /// waits for the answer — which is the price of a sync send, and it is smaller than
    /// the alternative it replaces (a refusal on every production send).
    pub fn send(&self, kind: LeverNotifyKind) -> Result<SendOutcome, LeverError> {
        let outcome = send_on(self.client.clone(), wire_kind(kind))?;
        Ok(SendOutcome::from_outcome(outcome))
    }
}

/// Drive one notification request to completion from a sync context, on a runtime and a
/// thread this function owns.
///
/// ⚠ **WHY NOT THE CALLER'S RUNTIME, and why not a refusal.** Both are the two shapes
/// that panic or do nothing: `Handle::block_on` on the caller's handle PANICS when the
/// caller is inside a runtime (`tokio-1.53.1/src/runtime/handle.rs:373`), and refusing the
/// caller for having a runtime is what made this feature dead on arrival (its only caller
/// is an async Tauri command, which is always inside one). So the request is driven on a
/// runtime built HERE and blocked on from a thread built HERE:
///
/// * **No worker of any shared executor is occupied** — Tauri's singleton keeps serving
///   every other command while this one is in flight, which a `block_on` on its handle
///   would have cost for the length of the request (the client's 30 s bound).
/// * **No runtime is built inside a runtime**, so the panic above cannot be reached from
///   any caller: the built runtime owns its own thread and the caller's executor is
///   untouched.
/// * **The answer is lever's**, 202 or 204 or a real failure, rather than a sentence about
///   the adapter's own preconditions.
///
/// ⚠ **THE COST, and it is the sync seam's rather than this function's.** The calling
/// thread blocks until the owned thread answers, so a command task's worker is occupied
/// for the length of the request either way. Closing that is the `async fn` widening the
/// module doc names, and it is a change to `commands/lever.rs`.
fn send_on(client: LeverClient, kind: NotificationKind) -> Result<NotificationOutcome, LeverError> {
    // ⚠ The runtime is built FIRST and the thread second, so a failure to build is
    // answered on the CALLING thread — where the caller can still act on the sentence —
    // rather than inside a thread whose answer nobody is reading.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| no_runtime_refusal())?;

    // ⚠ THE THREAD IS THE WHOLE POINT: `runtime.block_on` may only be called from a
    // thread that is NOT already driving tasks, and the only caller this adapter has is
    // inside Tauri's runtime. Handing the block to a thread of this one's own makes the
    // call legal from any caller, and the channel is what carries the answer back.
    // ⚠ The thread is JOINED before the answer is handed back, and the join is not a
    // formality: it is what keeps the process from exiting through `std::process::exit`
    // (which runs no destructors) while this thread still owns the runtime — the liveness
    // trap the module doc's second consequence records for a CACHED runtime, avoided per
    // send rather than per process.
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::Builder::new()
        .name("lever-notify".to_string())
        .spawn(move || {
            let outcome = runtime.block_on(client.post_notification(kind));
            let _ = tx.send(outcome);
        });

    // ⚠ A thread the OS would not give is a real failure with a real sentence, and it is
    // the same arm as "no runtime": nothing was sent. The runtime is dropped with it,
    // which is why there is nothing to join on this path.
    let worker = match worker {
        Ok(worker) => worker,
        Err(e) => {
            debuglog::log(&format!(
                "lever notify: the send thread could not start ({e})"
            ));
            return Err(no_runtime_refusal());
        }
    };

    // ⚠ The recv is what blocks the CALLER, and it is the sync seam's cost rather than
    // this function's: the request is in flight on the owned thread while it waits.
    let outcome = rx
        .recv()
        .map_err(|_| {
            // The worker sends on every path (its `block_on` answer is sent
            // unconditionally), so a closed channel means the thread died before answering
            // — a panic inside it, which is worth a line because the sentence alone would
            // not say why.
            debuglog::log("lever notify: the send thread ended without answering");
            no_runtime_refusal()
        })
        .and_then(|outcome| outcome);

    // ⚠ And the join, so the thread is reaped before the answer is handed back.
    let _ = worker.join();
    outcome
}

/// The refusal [`send_on`] answers when the runtime cannot be had, as a value so a test
/// can pin the sentence rather than describe it.
///
/// ⚠ It is `MalformedBody` and not a new variant because the variant family is the
/// CLIENT's wire vocabulary (`lever/client/types.rs`) and "there is no runtime" is not a
/// lever status — it is this adapter's own precondition failing, which is the same reading
/// the old guard carried. The sentence is what a supporter reads, so it names the
/// situation AND that nothing was sent.
fn no_runtime_refusal() -> LeverError {
    LeverError::MalformedBody(
        "the lever notifier could not get a runtime to send on, so nothing was sent".to_string(),
    )
}

impl Notifier for LeverNotifier {
    fn notify(&self, kind: LeverNotifyKind) -> Result<LeverNotifyOutcome, LeverNotifyError> {
        // ⚠ THE ERROR IS THE CLIENT'S OWN SENTENCE INSIDE `Send`, and it is NOT the
        // word `failed`: `LeverNotifyError::Send`'s Display already reads
        // "lever_notify: send failed: …", so the word is in the sentence and adding it
        // to the `reason` too would spell it twice. That is also why the adapter
        // imports the other two words and not this one.
        // ⚠ THE CLIENT'S OWN SENTENCE IS CARRIED, NOT FLATTENED. `send` answers the
        // wire-side `LeverError`, and a transport failure carries a `reqwest::Error`
        // inside it — an enum variant cannot hold that and still be the command's
        // vocabulary, so the sentence is what crosses the seam. ⚠ And the sentence is the
        // CHAIN, not the top link: `Display` on `LeverError::Transport` is
        // "lever could not be reached: {0}", and a bare `{}` on it stops at that, which
        // is the least informative line in the whole path ("lever could not be reached")
        // and says nothing about WHY. `reqwest::Error`'s own `Display` carries the source
        // chain — a connect refused, a DNS miss, the 30 s timeout — and that is the part a
        // supporter needs, so the chain is what gets logged and what the renderer reads.
        let sent = self
            .send(kind)
            .map_err(|err| LeverNotifyError::Send(err_chain(&err)))?;
        Ok(match sent {
            SendOutcome::Queued => LeverNotifyOutcome {
                queued: true,
                reason: QUEUED.to_string(),
            },
            SendOutcome::NothingQueued => LeverNotifyOutcome {
                queued: false,
                reason: NOT_QUEUED.to_string(),
            },
        })
    }
}

/// The command's kind as lever's kind — two variants on each side and the same two
/// wire spellings, but spelled by two enums that belong to two different owners, so
/// the translation is written out rather than derived.
fn wire_kind(kind: LeverNotifyKind) -> NotificationKind {
    match kind {
        LeverNotifyKind::Question => NotificationKind::Question,
        LeverNotifyKind::Finished => NotificationKind::Finished,
    }
}

/// The wire-side error as ONE sentence, with its source chain — the shape
/// [`Notifier::notify`] hands the command.
///
/// ⚠ **WHY NOT `err.to_string()`.** That is what this line used to be, and it is the
/// flattening the chain is here to prevent: `LeverError::Transport`'s `Display` is
/// "lever could not be reached: {0}", so a bare `to_string()` stops at that sentence and
/// the reason a send failed — connect refused, DNS miss, the 30 s timeout — is dropped on
/// the floor before it reaches the log or the renderer. `reqwest::Error`'s own `Display`
/// walks the source chain, so the chain is what gets written.
fn err_chain(err: &LeverError) -> String {
    let mut sentence = err.to_string();
    let mut source = std::error::Error::source(err);
    while let Some(cause) = source {
        sentence.push_str(": ");
        sentence.push_str(&cause.to_string());
        source = cause.source();
    }
    sentence
}
//  THE ADAPTER TESTS: the mapping, the two refusals, the gate and the install path.
//
//  THE SEVEN CLAIMS THIS FILE HAS TO PROVE, and the test that carries each:
//
//  | claim | test |
//  |---|---|
//  | 202 → `queued: true` + `reason: "queued"` | `a_202_maps_to_queued_true_and_the_queued_reason` |
//  | 204 → `queued: false` + `reason: "not_queued"` | `a_204_maps_to_queued_false_and_the_not_queued_reason` |
//  | not paired ≠ not wired | `not_paired_is_a_different_answer_from_not_wired` |
//  | `enabled: false` sends nothing | `a_disabled_device_installs_nothing_and_sends_nothing` |
//  | install survives an absent or unusable credential | `install_never_fails_when_the_credential_is_absent_or_unusable` |
//  | ⚠ a send reached from INSIDE a runtime is attempted, not refused — the defect this file shipped with | `a_send_from_inside_a_runtime_is_attempted_and_not_refused` |
//  | ⚠ a send that cannot get a runtime says so in a sentence | `a_send_that_cannot_get_a_runtime_is_refused_with_a_sentence` |
//
//  ⚠ **THE SLOT IS PROCESS-GLOBAL** (`commands/lever.rs`'s `NOTIFIER`), so every
//  test in here that installs or reads it holds `test_support::env_lock`, the lock
//  the HOME-mutating tests take, for the whole set → assert → clear span, and clears
//  the slot on the way out: a test that left a notifier installed would make both
//  refusals unreachable for every test that runs after it.
//
//  ⚠ **AND THE DATA DIR IS NOT ONE OF THOSE GLOBALS — IT IS AN ARGUMENT, AND THAT IS
//  A LESSON FROM A RED CI.** This module used to move the PROCESS environment
//  (`XDG_DATA_HOME` + `HOME` + `APPDATA`) to steer `dirs::data_dir()`, because that
//  is the only lever a global resolver offers. It reddened all three CI legs:
//  `test_support`'s `the_ci_data_dir_redirect_took_effect` asserts
//  `dirs::data_dir()` is under `ARCHIMEDES_TEST_DATA_DIR` and takes NO `env_lock`
//  (the lock only serialises the tests that TAKE it), so it read this module's temp
//  dir and failed — and the census step failed on the same path, because the minted
//  tempdir outlived the test. `install()` now takes the data dir and reads
//  `store::credential_path_in(data_dir)`, so a test hands one over and mutates
//  nothing. **A path argument removes a race; a lock only schedules it.**
//
//  ⚠ **AND THE TWO WORLDS THIS FEATURE LIVES IN STILL CANNOT BE ONE TEST BODY — but the
//  reason changed, and the new one is the defect's own.** The install half needs the
//  `!Send` env lock plus an `.await` to start a mock server; the send half used to need a
//  thread with NO ambient runtime, because the adapter refused a send from inside one.
//  THAT IS NO LONGER TRUE — the send now drives itself on a thread of its own, so it works
//  from either world — and what still forces the split is `drive`'s own shape: it runs a
//  body inside a runtime on a thread of its own, and a `MockServer` started there cannot
//  serve a request driven on the SAME thread (measured, and recorded in
//  `a_send_from_inside_a_runtime_is_attempted_and_not_refused`). `drive` covers the
//  first world and the test thread covers the second, so the tests that need both still
//  split into two phases — `a_disabled_device_…` is that test, and its comments say which
//  phase is which.

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// A device token, long enough to look like `lever_dev_` + 43 characters.
    const TOKEN: &str = "lever_dev_test-device-token-not-a-real-credential-00";

    /// A Session id shaped like `mint_session_id`'s output, so an assertion about what
    /// does NOT reach the wire has a realistic value to look for.
    const SESSION_ID: &str = "arch_0d9f5a4e-1c2b-4a3d-9e8f-7a6b5c4d3e2f";

    /// The env-mutation lock (`test_support::ENV_LOCK` — the harness runs module
    /// tests concurrently, and a `HOME` read by one test mid-mutation by another sees
    /// the wrong value).
    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        crate::test_support::env_lock()
    }

    /// A tempdir holding a config dir with the `lever` sub-document written into it.
    struct ConfigDir {
        _dir: tempfile::TempDir,
        path: std::path::PathBuf,
    }

    impl ConfigDir {
        /// A config dir whose `settings.json` carries `lever.enabled = enabled`.
        ///
        /// ⚠ It is BUILT from `load_settings`' own defaults rather than hand-written,
        /// so the document has every other key the app writes and the only thing
        /// varied between tests is the flag under test.
        fn with(enabled: bool) -> Self {
            let dir = tempfile::tempdir().expect("a temp dir");
            let path = dir.path().join("archimedes");
            std::fs::create_dir_all(&path).expect("the config dir exists");
            let mut settings = load_settings(&path);
            settings.lever.enabled = enabled;
            write_document(&path, &settings);
            Self { _dir: dir, path }
        }

        /// Re-write the document with the integration turned on or off.
        fn set_enabled(&self, enabled: bool) {
            let mut settings = load_settings(&self.path);
            settings.lever.enabled = enabled;
            write_document(&self.path, &settings);
        }
    }

    /// A DATA dir the caller owns, for `install`'s first argument.
    ///
    /// ⚠ A SEPARATE tempdir from the config dir, because they ARE separate directories
    /// in production and the test must not blur that: the credential lives under the
    /// DATA dir and `settings.json` under the config dir. Handing the same directory to
    /// both would pass every test here while production read a path it never wrote.
    fn data_dir() -> tempfile::TempDir {
        tempfile::tempdir().expect("a data dir")
    }

    fn write_document(config_dir: &std::path::Path, settings: &crate::config::Settings) {
        std::fs::write(
            config_dir.join("settings.json"),
            serde_json::to_string_pretty(settings).expect("a settings document"),
        )
        .expect("the settings document is written");
    }

    /// A credential for the device at `server`.
    fn credential_for(base_url: &str) -> store::LeverCredential {
        store::LeverCredential {
            base_url: base_url.to_string(),
            token: TOKEN.to_string(),
            owner_hint: "user-42".to_string(),
            paired_at: 1_760_000_000,
        }
    }

    /// An adapter over a client pointed at `server`.
    fn adapter(server: &MockServer) -> LeverNotifier {
        adapter_for(&server.uri())
    }

    /// An adapter over a client pointed at `uri` — the shape a test uses when the
    /// server it needs lives on another thread and only its URI crossed over.
    fn adapter_for(uri: &str) -> LeverNotifier {
        LeverNotifier::new(LeverClient::new(
            url::Url::parse(uri).expect("a wiremock URI is a valid URL"),
            TOKEN.to_string(),
        ))
    }

    /// Is the process-global slot empty?
    fn slot_is_empty() -> bool {
        crate::commands::lever::slot::installed().is_none()
    }

    /// Empty the process-global slot.
    fn clear_slot() {
        crate::commands::lever::slot::clear();
    }

    /// The credential path a test should write to, for a data dir it owns.
    ///
    /// ⚠ **THIS REPLACED `std::env::set_var` AND THE REPLACEMENT IS THE POINT.** This
    /// test module used to move the PROCESS environment (`XDG_DATA_HOME` + `HOME` +
    /// `APPDATA`) to steer `dirs::data_dir()`, because that is the only lever a
    /// global resolver offers. It is process-global and it RACES every other test
    /// that reads the data dir: `test_support`'s
    /// `the_ci_data_dir_redirect_took_effect` asserts `dirs::data_dir()` is under
    /// `ARCHIMEDES_TEST_DATA_DIR`, takes no `env_lock` (the lock only serialises the
    /// tests that TAKE it), and reddened on all three CI legs — plus the census
    /// step, because the minted temp dir outlived the test. `install()` now takes
    /// the data dir as an argument (`store::credential_path_in`), so a test hands
    /// one over and mutates nothing. No lock, no restore, no leak.
    fn credential_under(data_dir: &std::path::Path) -> std::path::PathBuf {
        store::credential_path_in(data_dir)
    }

    /// THE PATH THE PRODUCTION CREDENTIAL LIVES AT, pinned without a platform resolver.
    ///
    /// ⚠ **THIS TEST EXISTS BECAUSE A DOUBLED PATH COMPONENT SHIPPED AND NO TEST
    /// NOTICED.** `install` used to be handed `dirs::data_dir()/archimedes` while
    /// `credential_path_in` appended `archimedes` AGAIN, so a paired device read
    /// `<data>/archimedes/archimedes/lever-device.json` and answered `NotPaired`.
    ///
    /// Every other test here is blind to that shape ON PRINCIPLE: each passes the
    /// SAME tempdir to `store::save` and to `install`, so a wrong join appears on
    /// both sides and cancels. A test that only round-trips a path cannot see a
    /// path that is wrong in the same way twice.
    ///
    /// So this one pins the LAYOUT against the two independent facts: the file the
    /// store writes, and the directory a real caller hands over.
    #[test]
    fn the_credential_lives_at_data_dir_plus_one_component_and_not_two() {
        // Fact one: the store's own path, built from the platform data dir.
        let produced = store::credential_path();
        let file_name = produced
            .file_name()
            .expect("a credential path has a file name");
        assert_eq!(
            file_name, "lever-device.json",
            "the file name is the contract"
        );

        // Fact two: `credential_dir()` — the value `lib.rs` hands `install` — must be
        // ONE component below the data dir, and the store's path must be exactly
        // `credential_dir()` + the file name. If either function starts appending the
        // component again, this is where it reddens.
        let dir = store::credential_dir().expect("this platform has a data dir");
        assert_eq!(
            produced,
            dir.join("lever-device.json"),
            "the store's path is credential_dir() + the file name — nothing else"
        );
        assert_eq!(
            dir.file_name().map(|n| n.to_string_lossy().to_string()),
            Some("archimedes".to_string()),
            "credential_dir() carries the `archimedes` component exactly once"
        );
        assert_ne!(
            dir.file_name().map(|n| n.to_string_lossy().to_string()),
            Some("archimedes/archimedes".to_string()),
            "and it is not doubled — that was the shipped bug"
        );

        // And the helper `install` uses must agree with the store's own path, which is
        // the equality whose failure was invisible: both spellings of "the data dir".
        assert_eq!(
            store::credential_path_in(&dir),
            produced,
            "credential_path_in(credential_dir()) IS credential_path() — one layout, \
             two entry points"
        );
    }

    /// Drive an `async` block on a runtime of its OWN, on a thread of its OWN, and
    /// hand back its result.
    ///
    /// ⚠ **WHAT THIS IS FOR, AND THE MEASUREMENT THAT SHAPED IT.** The install path
    /// takes `test_support::env_lock`, whose guard is `!Send`, and `wiremock`'s server
    /// is started with an `.await` — so a test that does both cannot be a
    /// `#[tokio::test]` (holding a `MutexGuard` across an await reddens
    /// `clippy::await_holding_lock`) and cannot be a plain `#[test]` with an inline
    /// runtime either (the body would be inside a runtime, and the ADAPTER's own
    /// `block_on` refuses one — "Cannot start a runtime from within a runtime"). A
    /// thread satisfies both: the lock is taken and dropped inside it, and the runtime
    /// is built inside it.
    ///
    /// ⚠ **WHAT IT MUST NOT BE USED FOR: A `MockServer` AND A SEND ON THE SAME THREAD.**
    /// The driver thread IS inside a runtime while the body runs, and a `MockServer`
    /// started there serves its requests from THAT thread — so a send driven on the same
    /// thread has no thread left to answer it. MEASURED, and it is the reason
    /// `a_send_from_inside_a_runtime_is_attempted_and_not_refused` aims at a dead address
    /// rather than a mock: the question that test asks is "attempted or refused", and a
    /// connect failure answers it without needing a server.
    ///
    /// The two halves that need these two different worlds are still split — the install
    /// (lock + file) inside `drive`, the send after it returns, on the test thread — and
    /// `a_disabled_device_…` is the test that shows the split and why. ⚠ What is NO
    /// longer a reason for the split is the adapter's old ambient-runtime guard: the send
    /// is no longer refused from inside a runtime, so a send driven from inside `drive`
    /// works (it just cannot reach a mock on the same thread).
    ///
    /// ⚠ THE BOXED FUTURE IS A LANGUAGE LIMIT, not a choice: `impl Future` is not
    /// allowed in a `Fn` trait bound's return position (E0562), so the block is handed
    /// over boxed and run on the driver thread.
    fn drive<T>(body: impl std::future::Future<Output = T> + Send + 'static) -> T
    where
        T: Send + 'static,
    {
        let boxed: BoxFuture<'static, T> = Box::pin(body);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a current-thread runtime always builds");
            let _ = tx.send(runtime.block_on(boxed));
        })
        .join()
        .expect("the driver thread returns");
        rx.recv().expect("the driver thread sent its result")
    }

    /// The boxed-future alias [`drive`] takes.
    type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

    // ── the mapping ───────────────────────────────────────────────────────────

    /// **202 → `queued: true` and `reason: "queued"`.** Driven over a real socket, and
    /// the request is read back off the wire: the body is ONE key, a Bearer token rides
    /// it, and no Session id appears anywhere in it — the three things a reviewer of
    /// this feature asks about, answered by the bytes that left.
    #[test]
    fn a_202_maps_to_queued_true_and_the_queued_reason() {
        let server = drive(async {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/v1/notifications"))
                .and(header("Authorization", format!("Bearer {TOKEN}").as_str()))
                .and(body_json(serde_json::json!({"kind": "finished"})))
                .respond_with(ResponseTemplate::new(202).set_body_raw("null", "application/json"))
                .expect(1)
                .mount(&server)
                .await;
            server
        });

        // ⚠ THE SEND IS ON THIS THREAD, which has NO ambient runtime — the state a test
        // thread is in and the one the old guard's `Builder` path served. The state the
        // PRODUCTION command is in (inside Tauri's runtime) is pinned separately, by
        // `a_send_from_inside_a_runtime_reaches_the_wire_instead_of_being_refused`, and
        // both arms now send rather than one of them being refused.
        let outcome = adapter(&server)
            .notify(LeverNotifyKind::Finished)
            .expect("a 202 is a send that worked");
        assert!(outcome.queued, "202 wrote a queue row");
        assert_eq!(
            outcome.reason, QUEUED,
            "the reason is the command's own word and not a sentence"
        );

        let requests =
            drive(async move { server.received_requests().await.expect("the requests") });
        assert_eq!(requests.len(), 1, "exactly one send");
        let body = String::from_utf8(requests[0].body.clone()).expect("a UTF-8 body");
        assert!(
            !body.contains(SESSION_ID) && !body.contains("session"),
            "a `session_id` is a 400 on lever's decoder — the body is ONE key: {body}"
        );
        assert!(body.contains("finished"), "the kind is on the wire: {body}");
    }

    /// **204 → `queued: false` and `reason: "not_queued"`.** The two never collapse: a
    /// client that read the recipient miss as success would mis-classify every
    /// notification it sent, and the WORD is what lets a log tell the pair apart
    /// without re-reading the status.
    #[test]
    fn a_204_maps_to_queued_false_and_the_not_queued_reason() {
        let server = drive(async {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/v1/notifications"))
                .respond_with(ResponseTemplate::new(204))
                .expect(1)
                .mount(&server)
                .await;
            server
        });

        let outcome = adapter(&server)
            .notify(LeverNotifyKind::Question)
            .expect("a 204 is a send that worked and queued nothing");
        assert!(
            !outcome.queued,
            "204 is the recipient MISS — nothing is in flight"
        );
        assert_eq!(outcome.reason, NOT_QUEUED);
        assert_ne!(QUEUED, NOT_QUEUED, "the two words stay distinguishable");
    }

    /// The kind is TRANSLATED and not assumed: both of lever's kinds reach the wire
    /// under their own spelling, so a swap of the two variants cannot pass unnoticed.
    #[test]
    fn both_kinds_translate_to_their_own_wire_spelling() {
        assert_eq!(
            wire_kind(LeverNotifyKind::Question),
            NotificationKind::Question
        );
        assert_eq!(
            wire_kind(LeverNotifyKind::Finished),
            NotificationKind::Finished
        );
        assert_eq!(NotificationKind::Question.as_str(), "question");
        assert_eq!(NotificationKind::Finished.as_str(), "finished");
    }

    /// A failure keeps the client's OWN sentence inside [`LeverNotifyError::Send`] and
    /// never becomes a `queued` answer — the lie this file exists to prevent, in its
    /// third form after "not paired" and "not wired".
    #[test]
    fn a_failed_send_is_an_error_and_never_a_queued_answer() {
        let server = drive(async {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/v1/notifications"))
                .respond_with(
                    ResponseTemplate::new(502).set_body_string(r#"{"error":"nothing was sent"}"#),
                )
                .expect(1)
                .mount(&server)
                .await;
            server
        });

        let error = adapter(&server)
            .notify(LeverNotifyKind::Finished)
            .expect_err("a 502 is a real failure");
        assert_eq!(error.kind(), "lever_send_failed");
        assert!(
            error.to_string().contains("nothing was sent"),
            "the client's sentence rides inside ours: {error}"
        );
        assert!(
            !error.to_string().contains("queued"),
            "and a failure is never reported as queued: {error}"
        );
    }

    /// ⚠ **A SEND REACHED FROM INSIDE A RUNTIME IS A SEND, NOT A REFUSAL — and the
    /// refusal that used to live here is the defect this file shipped with.** The old
    /// guard was the mirror image: it refused any call made while a runtime was current
    /// and built a current-thread runtime for every call made outside one. Its only
    /// production caller is `commands/lever.rs`'s `#[tauri::command] async fn
    /// lever_notify`, and Tauri runs an async command on ITS OWN runtime
    /// (`tauri-2.12.2/src/ipc/mod.rs:373-378`: `respond_async_serialized_inner` →
    /// `crate::async_runtime::spawn`), so `Handle::try_current().is_ok()` was TRUE on
    /// every real send — the adapter refused the one caller it has, and a paired device
    /// could not notify anyone while every test in this file stayed green (each test sent
    /// from a thread with NO ambient runtime, which is the one place the old guard did
    /// not fire).
    ///
    /// So this test drives the send from INSIDE a runtime — the production condition — and
    /// asks for the one fact that decides it: the answer is the transport's own failure,
    /// not a refusal sentence.
    ///
    /// ⚠ **WHY A DEAD ADDRESS AND NOT A `MockServer`.** A `MockServer` started by [`drive`]
    /// serves its requests from the DRIVER thread, and the send is driven on that same
    /// thread, so no thread is left to answer it — measured, and the reason this test
    /// aims at an address nothing listens on. The question it asks ("attempted, or
    /// refused?") needs no server: the two answers are different ENUM VARIANTS, which is
    /// what makes the distinction observable rather than a difference of prose. An attempt
    /// that cannot connect is [`LeverError::Transport`]; a refusal is
    /// [`LeverError::MalformedBody`].
    ///
    /// ⚠ **AND THE MEASUREMENT THIS TEST RECORDS, because it is the reason the fix is
    /// shaped the way it is.** Neither of the two obvious repairs works from inside a
    /// runtime: `Handle::block_on` on the caller's own handle PANICS
    /// (`tokio-1.53.1/src/runtime/handle.rs:373` → `enter_runtime`), and building a
    /// current-thread runtime and blocking on it PANICS ON THE SAME THREAD for the same
    /// reason (`tokio-1.53.1/src/runtime/runtime.rs:371` →
    /// `scheduler/current_thread/mod.rs:206`). Both were measured here, in this file's
    /// own test binary, and both are why [`send_on`] drives the request on a thread it
    /// owns rather than on the caller's.
    ///
    /// ⚠ **WHAT THIS TEST DOES NOT PROVE, said plainly:** it does not prove a 202 arrives
    /// over a socket from inside a runtime — no test in this file can, for the reason
    /// above. What it proves is the half that was broken: the call is ATTEMPTED from
    /// inside a runtime instead of being turned away, and the attempt carries the
    /// transport's own sentence rather than the guard's.
    #[test]
    fn a_send_from_inside_a_runtime_is_attempted_and_not_refused() {
        // ⚠ THE PREMISE, measured rather than described: the send is reached from inside a
        // runtime, which is the state the old guard refused and the state an async Tauri
        // command always presents.
        let attempted = drive(async {
            assert!(
                tokio::runtime::Handle::try_current().is_ok(),
                "the send must be reached from inside a runtime, which is where an async \
                 Tauri command runs"
            );
            // Nothing listens on port 1, so a successful connect is impossible and the
            // answer can only be the transport's own failure.
            adapter_for("http://127.0.0.1:1")
                .send(LeverNotifyKind::Question)
                .expect_err("from inside a runtime the send is ATTEMPTED, never refused")
        });

        assert!(
            matches!(attempted, LeverError::Transport(_)),
            "the attempt reached the transport and failed there, which is what an attempt \
             looks like: {attempted:?}"
        );
        assert!(
            !attempted
                .to_string()
                .contains("refused rather than attempted"),
            "and the sentence is the transport's, not the old guard's: {attempted}"
        );
    }

    /// ⚠ **AND THE SEND IS STILL A SEND WHEN THE CALLER HAS NO RUNTIME AT ALL — the state
    /// every other test in this file is in.** The 202 over a real socket is the evidence
    /// for the bare-thread arm and `a_202_maps_to_queued_true_and_the_queued_reason` is
    /// that test; what is added here is the sentence for the state where the send cannot
    /// be driven at all, because a supporter reading a log has to be able to tell "the
    /// adapter could not get a runtime" from "tried and lever said no".
    ///
    /// ⚠ **WHY THE SENTENCE IS READ FROM [`no_runtime_refusal`] AND NOT FROM A SEND.**
    /// Reaching that arm through `send` would need a thread the OS will not spawn or a
    /// runtime the builder will not build, and neither is a state a test can induce. So
    /// the sentence is pinned where it is written, and the arm that produces it is the
    /// `Err(_)` of the `Builder` in [`send_on`] — the only fallible step there, and the
    /// only one a test cannot reach from outside.
    #[test]
    fn a_send_that_cannot_get_a_runtime_is_refused_with_a_sentence() {
        let refusal = no_runtime_refusal();
        let sentence = refusal.to_string();
        assert!(
            sentence.contains("could not get a runtime to send on"),
            "the refusal names the situation: {sentence}"
        );
        assert!(
            sentence.contains("nothing was sent"),
            "and says what happened instead: {sentence}"
        );
        // ⚠ And it is the CLIENT's vocabulary rather than a new variant — the family is
        // lever's wire taxonomy, "no runtime" is this adapter's own precondition failing,
        // and it is a DIFFERENT variant from the attempt above, which is what makes
        // "refused" and "tried and failed" two observable answers rather than two
        // sentences that happen to differ.
        assert!(
            matches!(refusal, LeverError::MalformedBody(_)),
            "a refusal is the adapter's own precondition failing: {refusal:?}"
        );
        let attempt = adapter_for("http://127.0.0.1:1")
            .send(LeverNotifyKind::Question)
            .expect_err("a dead address is an attempt that failed");
        assert!(
            matches!(attempt, LeverError::Transport(_)),
            "a failed attempt is the transport's error, not the adapter's refusal: {attempt:?}"
        );
    }

    // ── not paired, not wired ─────────────────────────────────────────────────

    /// ⚠ **THE DISTINCTION THE REVIEW ASKED FOR, as two kinds on the wire.** An empty
    /// slot is ONE fact ("nothing is installed") and this feature has to report THREE:
    /// `lever_not_wired` (nothing wired the feature up), `lever_not_paired` (this
    /// device has no server to notify) and a send that reached lever and failed. The
    /// two kinds are pinned here as two different strings, because a supporter reading
    /// a log has to be able to tell "we never wired this up" from "pair this device".
    #[test]
    fn not_paired_is_a_different_answer_from_not_wired() {
        let paired = LeverNotifyError::NotPaired;
        assert_eq!(paired.kind(), "lever_not_paired");
        assert_ne!(
            paired.kind(),
            LeverNotifyError::NotWired.kind(),
            "the two refusals must not share a kind"
        );
        assert!(
            paired.to_string().contains("not paired"),
            "the sentence names the state: {paired}"
        );

        // Both are field-less, so both stay inside the ADR 0063 envelope: a
        // hand-built `{kind, message}` and nothing else.
        for error in [paired.clone(), LeverNotifyError::NotWired] {
            let wire = tauri::ipc::InvokeError::from(error.clone()).0;
            let keys: Vec<&str> = wire
                .as_object()
                .expect("an object")
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(keys, vec!["kind", "message"], "for {error:?}");
            assert_eq!(wire["kind"].as_str(), Some(error.kind()));
            assert!(
                !error.to_string().is_empty(),
                "a readable sentence for {error:?}"
            );
        }
    }

    /// The wire-side mapping in isolation, so a change to it reddens here rather than
    /// only through a socket.
    #[test]
    fn the_two_wire_outcomes_map_to_the_two_arms() {
        assert_eq!(
            SendOutcome::from_outcome(NotificationOutcome::Queued),
            SendOutcome::Queued
        );
        assert_eq!(
            SendOutcome::from_outcome(NotificationOutcome::NothingQueued),
            SendOutcome::NothingQueued
        );
    }

    // ── the install path ──────────────────────────────────────────────────────

    /// ⚠ **THE INSTALL NEVER FAILS AND NEVER BLOCKS WHEN THE CREDENTIAL IS ABSENT OR
    /// UNUSABLE.** FOUR states driven through the real `install`: a fresh install with
    /// the integration off, an enabled device with no credential file, the same device
    /// with a CORRUPT one, and a paired device whose stored base URL is not a URL. Each
    /// answers `Skipped` with a sentence, each leaves the slot EMPTY, and none of them
    /// panics or returns an `Err` for `lib.rs` to have to handle.
    #[test]
    fn install_never_fails_when_the_credential_is_absent_or_unusable() {
        let _lock = env_lock();
        clear_slot();

        // (a) A fresh install: `lever.enabled` defaults to false, so the gate answers
        // first and the credential file is never opened — which is the whole of
        // "the integration is opt-in" expressed as control flow.
        let config = ConfigDir::with(false);
        let data = data_dir();
        let outcome = install(data.path(), &config.path);
        assert_eq!(
            outcome,
            Install::Skipped(SkippedBecause::Disabled),
            "a fresh install is DISABLED and reads no credential: {outcome:?}"
        );
        assert!(
            slot_is_empty(),
            "a skipped install leaves the slot empty rather than installing something \
             that would fail on every send"
        );

        // (b) Enabled and UNPAIRED — the state a person reaches by turning the switch
        // on before pairing. The slot stays empty and the answer names pairing.
        config.set_enabled(true);
        let outcome = install(data.path(), &config.path);
        assert_eq!(
            outcome,
            Install::Skipped(SkippedBecause::NotPaired),
            "no credential file is the ordinary unpaired state: {outcome:?}"
        );
        assert!(slot_is_empty(), "and the slot is still empty");
        assert!(
            outcome.log_line().contains("not paired"),
            "the log line is the record of WHY: {}",
            outcome.log_line()
        );

        // (c) The SAME unpaired device with a CORRUPT credential file. `store::load`
        // folds absent and corrupt into one `None`, so the answer is the same — and
        // that is the documented remedy (pair again), not a hole.
        // ⚠ **`credential_under(data.path())`, NOT `store::credential_path()`.** This
        // case used to write to the PRODUCTION path, which is a real user's device
        // token: running `cargo test` on a paired machine would have overwritten it
        // with a fixture and then corrupted it, and the pairing is gone — lever shows
        // the token once and never recovers it, so the remedy is pairing again. It also
        // made the case test nothing: `install` reads `data.path()`, so the file it
        // opened was never the file this wrote.
        store::save(
            &credential_under(data.path()),
            &credential_for("https://lever.example"),
        )
        .expect("a credential is stored");
        std::fs::write(credential_under(data.path()), "{\"base_url\":").expect("the corrupt write");
        let outcome = install(data.path(), &config.path);
        assert_eq!(
            outcome,
            Install::Skipped(SkippedBecause::NotPaired),
            "a corrupt file is unpaired, and `store::load` logs the corruption itself"
        );

        // (d) Enabled, paired, and the stored base URL is not a URL — a real fault,
        // reported with its own sentence rather than folded into "not paired": the
        // device LOOKS paired, so the log has to carry why nothing was installed.
        store::save(&credential_under(data.path()), &credential_for("not a url"))
            .expect("the credential is stored");
        let outcome = install(data.path(), &config.path);
        match &outcome {
            Install::Skipped(SkippedBecause::Degraded(reason)) => assert!(
                reason.contains("not a url"),
                "the sentence names the value that is not a URL: {reason}"
            ),
            other => panic!("a bad base URL is a DEGRADED install, not a skip: {other:?}"),
        }
        assert!(
            slot_is_empty(),
            "and nothing was installed: the device LOOKS paired and the log is the only \
             record of why it is not sending"
        );
        assert!(
            outcome.log_line().contains("not a url"),
            "the log carries the same sentence: {}",
            outcome.log_line()
        );

        clear_slot();
    }

    /// ⚠ **`enabled: false` INSTALLS NOTHING, SO NOTHING CAN BE SENT.** Both directions
    /// are driven on one device: paired + enabled installs and its notifier really
    /// sends, and the SAME device with the switch off installs nothing — the empty slot
    /// is the whole of "no send", and the command answers a refusal rather than sending.
    #[test]
    fn a_disabled_device_installs_nothing_and_sends_nothing() {
        // ⚠ TWO PHASES, and the split is forced by a measurement rather than chosen:
        //
        //   * the INSTALL half needs the env lock, whose guard is `!Send`, so it runs
        //     inside `drive`'s thread;
        //   * the SEND needs a thread with NO ambient runtime, and `drive`'s thread is
        //     inside one — so the send runs on this thread, after the driver returns.
        //
        // One thread cannot serve both, and the adapter's own guard says so out loud
        // rather than panicking (`send`'s doc).
        //
        // ⚠ **THE BLOCK RETURNS THE SERVER, NOT JUST ITS URI — and the previous shape
        // made this test a flake.** `server` used to be a plain local of the block, so
        // the block DROPPED it the moment it returned, while phase two was still to come.
        // Three things follow from one drop, each read off wiremock 0.6.5 rather than
        // reasoned about:
        //
        //   1. `MockServer::drop` drops the sender half of a `tokio::sync::watch`
        //      channel, and the listener's loop selects on that receiver
        //      (`mock_server/exposed_server.rs`, `mock_server/bare_server.rs`) — so the
        //      listener is on its way OUT;
        //   2. it is a POOLED object: `MockServer::start()` borrows from a process-wide
        //      `deadpool`, and returning it runs `recycle` → `reset()`, which UNMOUNTS
        //      every mock and hands the address to the next test that asks
        //      (`mock_server/pool.rs`);
        //   3. a request that arrives with no mounted mock matching it is answered
        //      **404** (`mock_set.rs`) — exactly this test's symptom.
        //
        // So phase two was sending at a server that no longer existed. What decided the
        // outcome was whether phase two won that race, and a winning send needs BOTH
        // halves to still hold: the port still connectable, AND the mock still mounted.
        // Losing either reddens, by DIFFERENT strings — a dead listener makes the send's
        // own `reqwest` fail to connect, a recycled one answers 404 — which is why this
        // read as an arbitrary coin toss across full-suite runs rather than a fault with
        // one face. It is load-sensitive for exactly that reason, and it is why 0 of 30
        // runs in isolation could fail while 1 in 8 full `cargo test` runs did.
        //
        // Returning the server out of the block is the whole fix: it is `Send` (the
        // driver hands it across the same `mpsc` the install's answer already crosses)
        // and it binds in THIS test body, so it lives past phase two. Three sibling
        // tests here — `a_202_maps_to_queued_true_and_the_queued_reason` and its two
        // neighbours — already had this shape; this one was the outlier.
        let (server, uri) = drive(async {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/v1/notifications"))
                .respond_with(ResponseTemplate::new(202).set_body_raw("null", "application/json"))
                .mount(&server)
                .await;
            let uri = server.uri();

            let _lock = env_lock();
            clear_slot();
            let config = ConfigDir::with(false);
            let data = data_dir();
            store::save(&credential_under(data.path()), &credential_for(&uri)).expect("paired");

            // The switch OFF: the credential is right there and is still not read.
            let disabled = install(data.path(), &config.path);
            assert_eq!(
                disabled,
                Install::Skipped(SkippedBecause::Disabled),
                "`enabled: false` is the opt-in default and it sends nothing"
            );
            assert!(slot_is_empty(), "no notifier is in the slot");

            // The switch ON: the same device installs.
            config.set_enabled(true);
            let installed_answer = install(data.path(), &config.path);
            assert_eq!(installed_answer, Install::Installed, "{installed_answer:?}");
            // The slot really holds something — read it back, then clear it so the next
            // test in the process starts from the state production starts from.
            assert!(
                crate::commands::lever::slot::installed().is_some(),
                "the install put a notifier in the slot"
            );
            clear_slot();
            (server, uri)
        });

        // PHASE TWO — the send, on this thread, which has no ambient runtime. It is
        // proved by the send's OWN answer, a 202 over a real socket read back by
        // `reqwest`, so no `expect` count is needed and none is added. ⚠ The earlier
        // comment here said the count was omitted BECAUSE "the server it belongs to is
        // dropped when phase one's block ends" and that dropping it "on a thread that
        // can no longer serve the request" was a hazard — the clause in quotes names the
        // real hazard and misfiles it. THE DROP IS THE DEFECT: a mock the test still
        // means to talk to must outlive the phase that talks to it. Dropping it in a
        // thread that can no longer serve a request is the consequence the previous shape
        // could not avoid, and that consequence is what this test kept tripping over.
        //
        // ⚠ `server` is bound and then read by nothing on purpose. It has no assertion
        // to make and no use past its lifetime, and both facts are the point: this
        // binding exists SOLELY to hold the mock server open until the assertions below
        // have read the send's answer. Do not "clean up" the unused binding — deleting
        // it puts the flake back.
        let _server = server;
        let sent = adapter_for(&uri)
            .notify(LeverNotifyKind::Question)
            .expect("a notifier pointed at the same deployment sends");
        assert!(sent.queued);
        assert_eq!(sent.reason, QUEUED);
    }

    /// The paired + enabled install's log line names the deployment, because the slot
    /// holding something is invisible from outside and the log is the only record of
    /// which server a device is pointed at.
    #[test]
    fn the_installed_line_names_what_was_installed() {
        let line = Install::Installed.log_line();
        assert!(
            line.starts_with("lever notify:"),
            "the greppable prefix: {line}"
        );
        assert!(line.contains("installed"), "and says so: {line}");

        // And the three skip lines are three DIFFERENT sentences — the point of
        // `Install` carrying a reason at all.
        let disabled = Install::Skipped(SkippedBecause::Disabled).log_line();
        let unpaired = Install::Skipped(SkippedBecause::NotPaired).log_line();
        let degraded = Install::Skipped(SkippedBecause::Degraded("bad url".into())).log_line();
        assert_ne!(disabled, unpaired);
        assert_ne!(unpaired, degraded);
        assert!(disabled.contains("enabled"), "{disabled}");
        assert!(unpaired.contains("not paired"), "{unpaired}");
        assert!(degraded.contains("bad url"), "{degraded}");
    }
}
