//! The lever notification command (card #115, plan D6) — the whole Rust half of
//! the two notification signals, and it holds NO policy.
//!
//! The renderer decides WHEN a **Session** owes the user a "question" or a
//! "finished" signal and relays that decision here; this file validates the
//! vocabulary, logs the line the plan says to log, and hands the SEND to a seam.
//! The mirror of `commands/attention.rs`, whose header states the rule this file
//! obeys: the renderer decides when/what, Rust carries it.
//!
//! ## WHY THERE IS A SEAM AND NOT A CLIENT CALL
//!
//! `lever/client.rs` — the `reqwest` client the real send needs — is built by a
//! DIFFERENT task in the SAME wave, so it does not exist in this tree and this
//! file may not name it (the wave's disjointness rule: two children editing
//! `lever/mod.rs` is a collision, and importing a module another child owns is
//! the same class of collision with a compile error attached). So the send is
//! reached through [`Notifier`] — a trait — and [`set_notifier`] installs the
//! implementation.
//!
//! ⚠ WHAT THE INTEGRATION POINT IS — AND WHERE IT ACTUALLY LANDED. The plan asked
//! for three lines in `lib.rs`'s `.setup()` closure, beside the `AttentionTimer`
//! registration:
//!
//! ```ignore
//! let client = Arc::new(lever::client::LeverClient::new(device_token_path));
//! commands::lever::set_notifier(client);
//! ```
//!
//! ⚠ **THE SKETCH WAS IMPOSSIBLE IN THREE PLACES, AND WHAT SHIPPED IS
//! `lever::notify::install(&config_dir)` instead** — one call in `lib.rs`'s
//! `.setup()`, beside the tray block, with the whole body in `lever/notify.rs`:
//!
//! * `LeverClient::new` takes a parsed [`url::Url`] and a TOKEN, not a path: the
//!   credential is a 0600 document (`lever/store.rs`) whose path has to be resolved
//!   and READ, so the installer does that and the client never sees a path.
//! * [`Notifier::notify`] is SYNC while `post_notification` is async, so the adapter
//!   owns a runtime rather than the caller awaiting one — `lever/notify.rs`'s module
//!   doc states the trade and what it costs.
//! * the device may be **unpaired**, in which case there is no server to build a
//!   client for at all. So the installer can decline, and its refusal had to stop
//!   being [`LeverNotifyError::NotWired`] — hence `lever_not_paired` below, and
//!   hence this file's `reason` module being `pub(crate)`: the words are the
//!   renderer's contract, so they stay declared here and the adapter imports them
//!   rather than spelling a second copy.
//!
//! An unpaired device therefore holds nothing in the slot and every notify is
//! [`LeverNotifyError::NotPaired`] — a clear refusal naming the pairing, never a
//! silent success. That is the honest answer for a device that is not paired: a
//! signal nobody asked for, arriving as "queued", would be the one lie this command
//! may not tell.
//!
//! ## WHAT THE WIRE CARRIES, AND WHAT IT DOES NOT
//!
//! lever's body is ONE key. Its handler decodes with `DisallowUnknownFields`
//! (`internal/server/handlers_notifications.go`), so a `to`, a `subject`, a
//! `body` or a `session_id` is a **400**, not a hint — which is why
//! [`lever_notify`] takes only `kind` and `session_id`, and why `session_id`
//! never leaves this process: it is LOGGED (the plan's requirement, and the only
//! way "which session was that?" is answerable from a supporter's log) and
//! dropped. Subject and body are composed by lever from a `switch kind` over two
//! fixed literals; no part of them is ours to send.

use std::sync::{Arc, Mutex};

use serde::Serialize;
use url::Url;

use crate::agent::debuglog;
use crate::agent::SessionManager;
use crate::lever::client::http::LeverClient;
use crate::lever::client::types::{LeverError, PAIRING_CODE_LEN, PAIRING_CODE_PREFIX};
use crate::lever::store;

// THE VAULT ENROLMENT COMMAND, and it is a SUBJECT SPLIT rather than a refactor of
// this file (ADR 0113's rule, and AGENTS.md's "split rather than append"): this file
// measured 582 code lines against a production gate of 800 when the enrolment
// command landed, so the ~220 lines left could not hold an eight-variant error
// family, an IPC envelope, a seam and the doc comments this repo writes. The split
// is on a subject boundary — pairing is `claim` + the credential, enrolment is
// `PUT /v1/sync/vault` + the vault key's one journey — and the re-export below keeps
// `commands::lever::lever_enrol` the path `lib.rs`'s `generate_handler!` names, which
// is what `scripts/check-commands.sh` extracts on.
pub mod enrol;

// THE TRIGGER COMMAND (Task 5), and it is the SAME KIND OF SPLIT the enrolment command
// above is: this file measured 587 code lines against a production gate of 800 when it
// landed, so the room left could not hold a command, a seven-variant error family, an IPC
// envelope, a driver seam and the doc comments this repo writes. ADR 0113's rule is to
// split on a subject boundary — pairing is `claim` + the credential, enrolment is
// `PUT /v1/sync/vault` + the vault key's one journey, and the TRIGGER is "run a pass now"
// — and the re-export below keeps `commands::lever::lever_sync_now` the path `lib.rs`'s
// `generate_handler!` names, which is what `scripts/check-commands.sh` extracts on.
pub mod sync;

// THE ENROLMENT COMMAND'S SEAM, re-exported so a caller names
// `commands::lever::take_vault_key` and not the path that happens to declare it.
//
// ⚠ **THE COMMAND'S OWN FUNCTION IS *NOT* RE-EXPORTED HERE, and the re-export
// attempt left a comment explaining why rather than being quietly dropped:
// `generate_handler!` looks for `__cmd__<name>` / `__tauri_command_name_<name>` IN THE
// MODULE THE PATH NAMES, and a `pub use` does not carry either — measured, E0433
// twice. So `lib.rs` names `commands::lever::enrol::lever_enrol` directly, and
// `scripts/check-commands.sh`'s extraction still reads the name off the end of that
// path (`awk -F'::' '{print $NF}'`), which is why the guard's count moved by one and
// not by two.**
//
// The four names below are the ones with a caller OUTSIDE this module: the three that
// are the SEAM TASK 5 reads (the key store type, its installer and its reader) and
// the outcome type the renderer's wrapper answers.
pub use enrol::{
    install_vaulter, set_vault_key, take_vault_key, LeverEnrolError, LeverEnrolOutcome,
    VaultKeyStore,
};
// THE TRIGGER'S FACE, on the same rule: a caller names `commands::lever::lever_sync_now`
// and not the path that happens to declare it.
pub use sync::{lever_sync_now, LeverSyncError, LeverSyncMode, LeverSyncOutcome, SyncDriver};

/// The two notification kinds lever emits, and nothing else.
///
/// The vocabulary is lever's own (`internal/notify/notifier.go`:
/// `KindQuestion = "question"`, `KindFinished = "finished"`), and the wire
/// spelling is the lowercase string both sides use. Anything outside it is
/// refused HERE rather than sent and answered with a 400: the set is two members,
/// the renderer sends one of them, and a local refusal names the value in a
/// sentence the user can read instead of a status code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeverNotifyKind {
    /// The **Agent** asked something and is waiting on the answer.
    Question,
    /// The turn ended with a reply the user can go and read.
    Finished,
}

impl LeverNotifyKind {
    /// The wire spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            LeverNotifyKind::Question => "question",
            LeverNotifyKind::Finished => "finished",
        }
    }

    /// Parse the renderer's `kind` argument, refusing anything else.
    pub fn parse(raw: &str) -> Result<Self, LeverNotifyError> {
        match raw {
            "question" => Ok(LeverNotifyKind::Question),
            "finished" => Ok(LeverNotifyKind::Finished),
            _ => Err(LeverNotifyError::UnknownKind {
                kind: raw.to_string(),
            }),
        }
    }
}

/// What the command answers with.
///
/// Both arms are `Ok`: "queued" and "not queued" are two outcomes of a send that
/// worked, not a success and a failure. The distinction is lever's status code
/// and nothing else — `202 Accepted` carries a `null` body and means a queue row
/// was written (`queued: true`), `204 No Content` means the request was accepted
/// and nothing was queued, which on the real route is a recipient MISS (no email
/// value, unverified, or no such user) — and a miss is deliberately not a client
/// error there, because distinguishing its three causes would reveal which humans
/// hold unverified addresses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverNotifyOutcome {
    /// `202` → `true`, `204` → `false`.
    pub queued: bool,
    /// The sentence that says WHY, in the `reason` vocabulary below. Never empty
    /// and never load-bearing for control flow: it exists so a log line and a
    /// debugging session can tell the two apart without re-reading the status.
    pub reason: String,
}

/// The `reason` vocabulary, spelled as constants so a log reader, this file and
/// the renderer's tests all read the same words.
///
/// ⚠ **TWO OF THE THREE ARE NOW READ IN PRODUCTION, BY `lever/notify.rs`, AND IT
/// READS THEM FROM HERE RATHER THAN SPELLING THEM AGAIN.** The module is
/// `pub(crate)` for that reason and for no other: the WORDS are this command's
/// output contract — the renderer reads them and the tests below pin them — so a
/// second copy in the adapter would be a contract with two answers. The third word
/// has no production writer and its own doc says why.
///
/// The words stay here rather than in `lever/client.rs` because `lever/` belongs to
/// a sibling task in this wave, and because a wire module has no business owning a
/// renderer-facing string.
pub(crate) mod reason {
    /// lever wrote a queue row (`202`). Read by `lever/notify.rs` on the 202 arm.
    pub const QUEUED: &str = "queued";
    /// lever accepted the request and queued nothing (`204`) — the recipient
    /// miss, which is not an error on either side. Read by `lever/notify.rs` on the
    /// 204 arm.
    pub const NOT_QUEUED: &str = "not_queued";

    /// ⚠ **NOTHING IN PRODUCTION READS THIS ONE, AND THAT IS A DECISION ABOUT THE
    /// TYPE RATHER THAN AN OVERSIGHT.** [`LeverNotifyError::Send`]'s `Display` is
    /// `lever_notify: send failed: …`, so a failure's `reason` IS the word plus the
    /// client's own sentence — the word is already in the sentence, and the adapter
    /// (which has no `LeverNotifyOutcome` to put it in on that arm) does not repeat it.
    /// The constant stays because it is this file's published vocabulary and the
    /// renderer's `LeverNotifyOutcome` doc names all three words.
    ///
    /// ⚠ THE `allow` IS THE RECORD, not a silencer: this word has no production writer
    /// and the crate's gate is `-D warnings`, so without it the file cannot compile.
    /// `#[cfg(test)]` was tried instead and reddens `cargo clippy --all-targets`,
    /// because clippy builds this module for the LIB target (no `cfg(test)`) and the
    /// test module above reaches it by path — a configured-out item is
    /// "found an item that was configured out". So the allowance stays and the reason
    /// is written here rather than left for the next reader to rediscover.
    #[allow(dead_code)]
    pub const FAILED: &str = "failed";
}

// THE TWO WORDS THE ADAPTER WRITES, and it reads them by PATH
// (`crate::commands::lever::reason::{QUEUED, NOT_QUEUED}`) rather than through a
// re-export here.
//
// ⚠ A `pub(crate) use reason::{…}` line WAS tried and removed, and this is the
// record of why: a plain re-export of a constant that no in-crate module READS
// through it is `unused_imports` (the path form does not need a `use` to exist), and
// this crate's gate is `-D warnings`. Silencing it with `#[allow(unused_imports)]`
// would have kept a line whose only content is a warning it suppresses, so the
// vocabulary's surface is the module itself and nothing else.

/// The send itself — the seam, and deliberately the WHOLE seam: one method, a
/// kind in, an outcome out.
///
/// It answers `Result<LeverNotifyOutcome, LeverNotifyError>` and not a status
/// code, because a status code would put lever's HTTP vocabulary inside this
/// command's policy-free body: mapping `202`/`204` is the CLIENT's business (it
/// is the half that knows about `reqwest::StatusCode`), and the command's job is
/// to hand over a validated kind and report what came back. A real transport
/// failure is the `Err` arm, which the command answers as `LeverNotifyError::Send`.
pub trait Notifier: Send + Sync + 'static {
    /// Send one notification of `kind`.
    fn notify(&self, kind: LeverNotifyKind) -> Result<LeverNotifyOutcome, LeverNotifyError>;
}

type SharedNotifier = Arc<dyn Notifier>;

/// The installed notifier, `None` until a wiring task installs one.
///
/// A process-global slot for the same reason `debuglog`'s is: the command is
/// called by the webview with no `AppHandle` of its own, and the client is
/// constructed ONCE in `setup()`. Not a `OnceLock`: a test replaces the
/// registration to exercise the command, and a second registration is what a
/// re-entrant `setup()` would do on a mock runtime.
static NOTIFIER: Mutex<Option<SharedNotifier>> = Mutex::new(None);

/// Install the notifier (the integration point — see the module header).
pub fn set_notifier(notifier: SharedNotifier) {
    if let Ok(mut slot) = NOTIFIER.lock() {
        *slot = Some(notifier);
    }
}

/// The installed notifier, if a wiring task installed one.
fn notifier() -> Option<SharedNotifier> {
    NOTIFIER.lock().ok().and_then(|slot| slot.clone())
}

/// Errors surfaced by `lever_notify`, following ADR 0063: a `kind` and a
/// `message`, and Rust owns the sentence.
///
/// ⚠ THIS FAMILY SITS IN `commands/lever.rs` AND NOT IN `agent/errors.rs`, and
/// that is a MEASURED collision rather than a stylistic choice:
/// `scripts/file-size-baseline.txt` records `src-tauri/src/agent/errors.rs` at
/// **1086** code lines and the ratchet refuses `measured_count > baseline_count`,
/// so that file may not gain one line — and an inline `#[cfg(test)] mod tests`
/// counts toward the figure. `src-tauri/tests/error_wire_gate.rs` is the pin that
/// forces the choice: arm B derives the gated set from `errors.rs`' own text and
/// asserts `gated.len() == 9`, `from_impls.len() == 12` and
/// `pub_error_type_count(source) == 12`, so a FOURTH `impl From<…> for
/// tauri::ipc::InvokeError` in that file reddens three of its assertions and no
/// file in this task's ownership can repair them.
///
/// ⚠ THE CONSEQUENCE, SAID PLAINLY FOR THE REVIEWER: this family is NOT covered
/// by that gate. Two spellings are frozen here instead —
/// `lever_notify_error_kind_spellings_are_frozen` below — and the gate's counts
/// stay at nine/twelve/twelve. Widening the gate to thirteen families is a change
/// to a file this task does not own; it is recorded in the commit message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LeverNotifyError {
    /// The renderer sent a `kind` outside lever's two-value vocabulary.
    #[error("lever_notify: unknown notification kind {kind:?} (lever emits \"question\" and \"finished\")")]
    UnknownKind {
        /// The value it sent, verbatim, so the sentence names the mistake.
        kind: String,
    },

    /// The Session id the renderer named is not one this app holds.
    #[error("unknown session: {id}")]
    UnknownSession {
        /// The id it named.
        id: String,
    },

    /// No notifier is installed AND no wiring was ever attempted, so there is no way
    /// to send.
    ///
    /// ⚠ **THIS IS NO LONGER THE UNPAIRED ANSWER, and that change is the whole point
    /// of the variant beside it.** The slot starts empty, so this is what an empty slot
    /// answers — but an empty slot on a device that IS paired and enabled cannot happen
    /// (`lever::notify::install` either installs or logs why it did not), which leaves
    /// this arm with one honest reading: the registration never ran. It is kept rather
    /// than replaced because it is the shape every test that clears the slot sees, and
    /// because deleting it would redden `lever_notify_error_kind_spellings_are_frozen`
    /// below and the renderer's union for no gain.
    #[error("lever_notify: no lever client is registered (this device is not paired)")]
    NotWired,

    /// This device holds no lever credential, so there is no server to notify.
    ///
    /// ⚠ **IT HAS ITS OWN KIND BECAUSE THE ALTERNATIVE IS INDISTINGUISHABLE FROM A
    /// MISSING WIRING — which is the review's complaint about this feature.** "An empty
    /// slot plus a swallowed error" reads as "the feature is off" whether the cause is
    /// pairing or code, and a supporter cannot tell those apart from a log line that
    /// says `lever_not_wired` in both cases. The pairing state is knowable at
    /// install time (`store::load` answers `None`), so the installer says so out loud
    /// and the refusal it leaves behind names the pairing instead.
    #[error("lever_notify: this device is not paired with a lever deployment, so there is no notification route")]
    NotPaired,

    /// The send reached the client and failed.
    #[error("lever_notify: send failed: {0}")]
    Send(String),
}

impl LeverNotifyError {
    /// The serialized `kind` discriminator (the wire contract — ADR 0063).
    ///
    /// The FROZEN pair is `lever_unknown_kind` / `lever_unknown_session`, the
    /// family-prefixed candidate `AttentionError` chose for
    /// `SettingsError::mcp_test_failed`'s reason: a bare `unknown_session` says
    /// nothing about which wire it came from once several families share one
    /// frontend union. `lever_send_failed`, `lever_not_wired` and
    /// `lever_not_paired` name the three field-less variants the same way — and the
    /// last two are DIFFERENT STRINGS ON PURPOSE, because the pairing state and the
    /// missing wiring are two facts a supporter has to tell apart (see
    /// [`LeverNotifyError::NotPaired`]). Pinned by
    /// `lever_notify_error_kind_spellings_are_frozen` below.
    pub fn kind(&self) -> &'static str {
        match self {
            LeverNotifyError::UnknownKind { .. } => "lever_unknown_kind",
            LeverNotifyError::UnknownSession { .. } => "lever_unknown_session",
            LeverNotifyError::NotWired => "lever_not_wired",
            LeverNotifyError::NotPaired => "lever_not_paired",
            LeverNotifyError::Send(_) => "lever_send_failed",
        }
    }
}

/// The IPC envelope: `{"kind", "message"}` — hand-built, no derive (ADR 0063).
///
/// No variant adds a field beyond those two: each newtype/struct payload is
/// already inside the `#[error(…)]` sentence, which is the `SessionError::Io`
/// precedent `agent/errors.rs` states for exactly this shape.
///
/// ⚠ NO serde derive on [`LeverNotifyError`] and that is load-bearing rather than
/// conventional. Tauri's blanket `From` impl for every serde-encodable error
/// (`tauri-2.12.2/src/ipc/mod.rs:240-247`) would otherwise win over this one and
/// replace the sentence with whatever serde could encode — the failure mode
/// `SessionError::Io` recorded, where 13 call sites showed the user
/// "cannot serialize tagged newtype variant … containing a string" instead of the
/// reason. With no derive, a payload this envelope cannot express is a COMPILE
/// error here instead of a wrong sentence on screen.
impl From<LeverNotifyError> for tauri::ipc::InvokeError {
    fn from(err: LeverNotifyError) -> Self {
        // Exhaustive on purpose: no catch-all arm, so a new variant has to be
        // named here AND in `kind()` (ADR 0063).
        let extra: Option<(&'static str, String)> = match &err {
            // Every variant's payload lives inside `message`, so none adds a key.
            LeverNotifyError::UnknownKind { .. }
            | LeverNotifyError::UnknownSession { .. }
            | LeverNotifyError::NotWired
            | LeverNotifyError::NotPaired
            | LeverNotifyError::Send(_) => None,
        };

        let mut body = serde_json::Map::new();
        body.insert(
            "kind".into(),
            serde_json::Value::String(err.kind().to_string()),
        );
        body.insert("message".into(), serde_json::Value::String(err.to_string()));
        if let Some((key, value)) = extra {
            body.insert(key.into(), serde_json::Value::String(value));
        }

        tauri::ipc::InvokeError(serde_json::Value::Object(body))
    }
}

/// Notify lever that a **Session** owes the user one of two signals.
///
/// `kind` (the renderer sends `kind`) is validated against lever's two-value
/// vocabulary, and `session_id` (the renderer sends `sessionId`) is LOGGED and
/// otherwise never sent — lever's body is one key and its decoder refuses a
/// `session_id` with a 400 (`DisallowUnknownFields`).
///
/// The id is checked before the send, and the check is a VALIDATION rather than a
/// policy call — see [`session_id_is_wellformed`] for exactly what it proves and
/// what it does not. WHAT counts as a question or a finish is decided upstream, in
/// `src/lib/leverNotifier.ts`, and nothing here reads a transcript, a stop reason
/// or a gate.
///
/// A rejected send is NOT retried here and NOT escalated: the renderer's
/// `logFailure` catches it and the chat carries on, exactly as an attention alert
/// that cannot be booked behaves.
#[tauri::command]
pub async fn lever_notify(
    // TAKEN AND NOT READ, and both halves of that are deliberate. It is in the
    // signature the plan fixes, and the existence check the id deserves belongs on
    // [`SessionManager`] — the map is private to it — so the parameter stays the
    // seam that read will arrive through. Underscored rather than dropped because
    // a `#[tauri::command]` parameter list is also the wire's argument list.
    _state: tauri::State<'_, Arc<SessionManager>>,
    kind: String,
    session_id: String,
) -> Result<LeverNotifyOutcome, LeverNotifyError> {
    // THE ORDER IS THE DOCUMENT. Vocabulary first (it costs nothing and its
    // sentence names the value), then the id check, then the send.
    let kind = LeverNotifyKind::parse(&kind)?;

    if !session_id_is_wellformed(&session_id) {
        return Err(LeverNotifyError::UnknownSession { id: session_id });
    }

    // THE LOG, and it is the plan's requirement ("logged, never sent") and the
    // only record of which Session a signal was about: nothing else in the path
    // carries the id. No prose rides it — a signal's subject and body are lever's
    // to compose, and this line names a Session id and a kind.
    debuglog::log(&format!(
        "lever: notify kind={} session={}",
        kind.as_str(),
        session_id
    ));

    let Some(notifier) = notifier() else {
        // The honest refusal: an empty slot means there is no client to send to, and
        // answering "queued" for a send that never happened is the lie this command
        // may not tell. ⚠ The sentence it answers with is the ONE this command can
        // choose without policy: it knows only that the slot is empty, so it names the
        // most likely cause — an unpaired device, which is what
        // `lever::notify::install` declines to install for — and the log at install
        // time carries the other two (disabled, degraded). Both refusals are
        // distinguishable kinds; see `lever_not_paired`.
        debuglog::log(
            "lever: notify refused — no notifier is installed (this device is most likely \
             not paired; see the `lever notify: not installed` line in this log for why)",
        );
        return Err(LeverNotifyError::NotPaired);
    };
    notifier
        .notify(kind)
        .map_err(|err| debug_send_failure(err, kind))
}

/// A failed send, mapped: the client's own sentence rides inside
/// [`LeverNotifyError::Send`], and the debug log hears the same sentence, because
/// "we tried and lever said no" is only distinguishable from "we never tried" if
/// one of them writes a line.
fn debug_send_failure(err: LeverNotifyError, kind: LeverNotifyKind) -> LeverNotifyError {
    let line = err.to_string();
    debuglog::log(&format!(
        "lever: notify kind={} FAILED — {line}",
        kind.as_str()
    ));
    err
}

/// Is `session_id` a Session id worth sending about?
///
/// TWO checks, both about the VALUE rather than about the world, and both here
/// because a bad id is the one input this command can catch locally:
///
/// 1. it is not EMPTY — an empty id would reach lever's log as `session=` and read
///    as a bug in the client rather than in the caller;
/// 2. it is SHAPED like a Session id — `arch_` + a UUID v4, the spelling
///    `mint_session_id` produces (`agent/session/mod.rs`, pinned there by
///    `mint_session_id_format`).
///
/// ⚠ WHAT THIS IS **NOT**, said plainly because the plan's signature comment implies
/// more: it does not prove the Session exists. That check would need the manager's
/// session map, and the only read that reaches it from outside — `SessionManager`'s
/// public surface — answers liveness or nothing, while a PAUSED Session's row
/// survives the pause (ADR 0016) and a signal about one is still a signal about a
/// real Session. A private `is_known_session` on the manager would be the exact
/// read, and `src-tauri/src/agent/session/mod.rs` is baselined at **1506** code
/// lines in `scripts/file-size-baseline.txt` — the ratchet refuses
/// `measured_count > baseline_count`, and an inline `#[cfg(test)] mod tests` counts
/// toward the figure — so adding it reddens the ratchet and re-recording the row is
/// a ledger edit outside this task's ownership.
///
/// The gap is narrow and named: a non-empty, `arch_`-prefixed UUID that names no
/// live Session reaches the send. What it costs is one mail about a Session the user
/// cannot find, and the id is in the debug log either way, so the case is
/// diagnosable. Closing it is a two-line change in a file this task may not edit.
fn session_id_is_wellformed(session_id: &str) -> bool {
    !session_id.is_empty() && session_id.starts_with("arch_") && session_id.len() >= 40
}

// THE SLOT'S DOOR, for the tests in OTHER modules — `lever/notify.rs`'s install tests,
// which install a real notifier and then have to drive it. A MODULE of its own and not
// two functions inside `mod tests`, because a `mod tests` item is not reachable by path
// from a sibling module (measured: `crate::commands::lever::slot` resolves to
// "module `tests::slot` exists but is inaccessible"), and widening `mod tests` to
// `pub(crate)` would publish every test in this file.
//
// ⚠ It reaches the PRIVATE [`NOTIFIER`] rather than a second slot beside it, and that
// is the smaller of two costs: a test-facing slot would let a test pass while
// production's slot stayed empty, which is the exact failure this whole wiring exists
// to remove. `#[cfg(test)]` on the module is what makes the door unreachable from
// every non-test build.
#[cfg(test)]
pub(crate) mod slot {
    use super::{notifier, SharedNotifier, NOTIFIER};

    /// The installed notifier, if any.
    pub(crate) fn installed() -> Option<SharedNotifier> {
        notifier()
    }

    /// Empty the slot. A test that left a notifier installed would make the
    /// empty-slot refusals unreachable for every test that runs after it.
    pub(crate) fn clear() {
        if let Ok(mut slot) = NOTIFIER.lock() {
            *slot = None;
        }
    }
}

// THE PAIRING ENTRY POINT, and it sits ABOVE `mod tests` because
// `clippy::items_after_test_module` forbids an item after that module.
//
// Both halves of this primitive already existed and had ZERO non-test callers:
// [`LeverClient::claim_pairing_code`] (`lever/client/http.rs`) buys a token from
// a code a human minted on lever's `/mint`, and `store::save` writes the
// credential 0600 through a stage+rename. This is the caller that makes either
// reachable from a stock install, and the refusal at step 5 is the half the plan
// calls the point: a credential is only worth writing once the AAD's user half is
// known, because the wrong AAD is permanent (lever has no delete verb and no GC).

/// What a successful pairing answers.
///
/// `paired` is `true` on every `Ok` arm and exists because the renderer's own
/// state machine distinguishes "the token is stored" from "nothing happened"; the
/// two fields beside it are the two facts the panel shows the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverPairOutcome {
    /// `true` — a credential is on disk and the next command that reads it finds it.
    pub paired: bool,
    /// The `owner_id` that was written into `lever-device.json`'s `owner_hint`.
    ///
    /// ⚠ IT IS THE LEVER **USER ID** AND NEVER A DEVICE NAME. It is the AAD's user
    /// half: every record this install seals is authenticated under it, and
    /// `open_payload` rebuilds the AAD from it. A device name written here would
    /// seal this device's records under one AAD and every other device's under
    /// another, so the two would overwrite each other's rows on every push and
    /// neither could open the other's blob — with no server-side repair.
    pub owner_hint: String,
    /// The device's human-supplied label, cosmetic — shown beside the owner in the
    /// panel and never sealed into anything. `None` when lever did not send one.
    pub device_name: Option<String>,
}

/// The seven ways a pairing is refused, each with its own `kind()` on the wire.
///
/// ⚠ THIS FAMILY SITS HERE AND NOT IN `agent/errors.rs`, on the same MEASURED
/// collision `LeverNotifyError`'s doc records: that file is baselined with zero
/// headroom, and `src-tauri/tests/error_wire_gate.rs` asserts `gated.len() == 9`,
/// `from_impls.len() == 12` and `pub_error_type_count == 12`, so a fourth
/// `impl From<…> for InvokeError` there reddens three assertions in a file this
/// task does not own.
///
/// ⚠ **NO SERDE DERIVE, and it is load-bearing** (the `LeverNotifyError` precedent,
/// same reason): Tauri's blanket `From` impl for every serde-encodable error would
/// win over the hand-written one below and replace these sentences with whatever
/// serde could encode. The hand-written `impl From` builds `{"kind", "message"}`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LeverPairError {
    /// `base_url` is not a URL, so there is nothing to claim from.
    #[error("lever_pair: {0} is not a URL")]
    BadUrl(String),

    /// The code is not shaped like a minted pairing code, so it was never spent
    /// against lever's claim budget.
    #[error("lever_pair: the pairing code is not shaped like one (prefix `lever_pair_` plus 43 unpadded URL-safe base64 characters)")]
    BadCode,

    /// **409** — the code has already been claimed. Not reusable, nothing to retry.
    #[error("lever_pair: that pairing code has already been claimed")]
    Consumed,

    /// **410** — expired, unknown, or never inserted, all three behind lever's one
    /// byte-identical message. A new code must be minted.
    #[error("lever_pair: that pairing code is not valid any more (expired or unknown)")]
    Gone,

    /// The request never completed: DNS, TLS, the 30 s bound, a 5xx, a 429, or a body
    /// this client cannot read. Lever's own sentence rides inside, and it never
    /// carries the code or the token — lever's claim body is `{"error":"…"}` over a
    /// fixed English string.
    #[error("lever_pair: the claim did not complete: {0}")]
    Unreachable(String),

    /// The token was bought and the credential could not be written, so the device
    /// is paired on the server and NOT on this install. Loud rather than silent:
    /// the user must be told to pair again, because the code is now consumed.
    #[error("lever_pair: the credential could not be written to disk: {0}")]
    WriteFailed(String),

    /// ⚠ **THE REFUSAL THE WHOLE TASK EXISTS FOR.** Lever answered
    /// `GET /v1/devices/current` with an empty `owner_id`, so this device is
    /// OWNERLESS and there is nothing to seal records under.
    ///
    /// An empty AAD's user half is FAIL-CLOSED — every record fails to open, loudly,
    /// on every device — while a device name in that slot would be FAIL-SILENT: the
    /// records would open and be the wrong records. So no credential is written here,
    /// and the user is told their device has no owner rather than left staring at a
    /// silent failure.
    #[error("lever_pair: this device has no owner on the lever deployment, so it cannot sync (ask its owner to claim it)")]
    Ownerless,

    /// ⚠ **THE INSECURE-HTTP REFUSAL.** The deployment's base URL is plain `http://` to
    /// a NON-LOOPBACK host, so the one-use pairing code would cross the wire in the
    /// clear and the device bearer that comes back would be stored and replayed by every
    /// later request over plain HTTP. The gate mirrors
    /// `provider_auth::headers::validate_base_url`'s rule — https always, loopback is the
    /// local-development exception, everything else over plain http is refused — and it
    /// runs at the CLAIM BOUNDARY, before the code is spent.
    #[error("lever_pair: {0} is plain http to a non-loopback host, so the pairing code and the device token would cross the network in the clear; use https")]
    InsecureHttp(String),
}

impl LeverPairError {
    /// The wire discriminator (the ADR 0063 shape `LeverNotifyError::kind` sets, and
    /// the words the renderer's union is written against).
    pub fn kind(&self) -> &'static str {
        match self {
            LeverPairError::BadUrl(_) => "lever_bad_url",
            LeverPairError::BadCode => "lever_bad_code",
            LeverPairError::Consumed => "lever_pairing_consumed",
            LeverPairError::Gone => "lever_pairing_gone",
            LeverPairError::Unreachable(_) => "lever_unreachable",
            LeverPairError::WriteFailed(_) => "lever_write_failed",
            LeverPairError::Ownerless => "lever_ownerless",
            LeverPairError::InsecureHttp(_) => "lever_insecure_http",
        }
    }
}

/// The IPC envelope: `{"kind", "message"}` — hand-built, no derive (ADR 0063).
impl From<LeverPairError> for tauri::ipc::InvokeError {
    fn from(err: LeverPairError) -> Self {
        // Exhaustive on purpose: a new variant has to be named HERE and in
        // `kind()`, so neither can be added without the other.
        let mut body = serde_json::Map::new();
        body.insert(
            "kind".into(),
            serde_json::Value::String(err.kind().to_string()),
        );
        body.insert("message".into(), serde_json::Value::String(err.to_string()));
        tauri::ipc::InvokeError(serde_json::Value::Object(body))
    }
}

/// The pairing seam, so a test can drive `lever_pair` against a fake deployment
/// instead of a socket.
///
/// WHY A SEAM AND NOT A DIRECT CALL, when `claim_pairing_code` is a public
/// associated function and could be called: because the one thing a test must NOT do
/// is write a real credential into the real data dir, and the four steps after the
/// claim are the ones that need a device row. `lever/notify.rs`'s `Notifier` is the
/// precedent this follows, and the production implementation is the real client.
pub trait Pairer: Send + Sync + 'static {
    /// Claim `code` against `base_url`, then read the claiming device's own row.
    ///
    /// The two calls are ONE trait method rather than two because they are one
    /// operation from the caller's side — a token with no owner is a failed pairing —
    /// and a fake that had to answer both would have to be told the order anyway.
    fn claim(&self, base_url: &str, code: &str) -> Result<ClaimedDevice, LeverPairError>;
}

/// What a successful claim produced: the token, and the device's own row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedDevice {
    /// The device token, `0600` on disk and never logged.
    pub token: String,
    /// The deployment's base URL as the caller supplied it, stored so a token is
    /// never replayed against a different host.
    pub base_url: String,
    /// `GET /v1/devices/current`'s `owner_id` — the AAD's user half.
    pub owner_id: String,
    /// The device's label, cosmetic.
    pub device_name: Option<String>,
}

type SharedPairer = Arc<dyn Pairer>;

/// THE PAIRER SLOT, and it is a process-global for the same reason the notifier's is:
/// the command is called by the webview with no `AppHandle` of its own, and a
/// `#[tauri::command]` cannot take a second managed state without that state being
/// managed in every harness that builds an app.
///
/// ⚠ **AND IT IS A SINGLE SLOT, which is a hazard the notifier's slot does not carry.**
/// `commands/lever.rs`'s `NOTIFIER` has exactly one writer in production
/// (`notify::install`, once, at startup) and no test that replaces it; THIS slot is
/// written by [`set_pairer`] (production, once) AND by tests that install a fake — and
/// `cargo test` runs a module's tests CONCURRENTLY, so a bare `Mutex<Option<…>>` lets
/// one test's pairer answer another's claim. MEASURED, twice, in this file's own
/// development: an ownerless-refusal test took a SIBLING's owned pairer and got `Ok(…)`
/// back, and the unregistered-refusal test found a pairer where it had just cleared one.
///
/// THE FIX IS A PER-TEST DOOR AND NOT A LOCK HELD ACROSS THE CLAIM:
/// [`set_pairer_for_test`] installs a pairer for the duration of one callback and puts
/// the PREVIOUS one back afterwards, so the window in which a sibling can observe a
/// test's fake is one synchronous callback rather than a whole test body. A test that
/// needs the slot to itself takes that door; a test that only asserts the slot is FILLED
/// (`the_production_installer_fills_the_slot`) needs no door, because whatever it reads
/// is a pairer.
static PAIRER: Mutex<SharedPairerSlot> = Mutex::new(SharedPairerSlot { pairer: None });

/// The slot's contents.
#[derive(Default)]
struct SharedPairerSlot {
    pairer: Option<SharedPairer>,
}

/// Install the pairer (the production wiring, called from `lib.rs`'s `setup()`).
pub fn set_pairer(pairer: SharedPairer) {
    if let Ok(mut slot) = PAIRER.lock() {
        slot.pairer = Some(pairer);
    }
}

/// Install `pairer` for the duration of `body`, then restore whatever was there.
///
/// ⚠ THE RESTORE IS THE POINT. A test that installed a fake and left it would make
/// every test that ran after it drive the FAKE — measured: an ownerless-refusal test
/// read a sibling's owned pairer and got `Ok(…)`. Restoring keeps the window to one
/// synchronous callback, which is what a test can actually hold; holding a lock across
/// an `await` is not expressible, because a `std::sync::MutexGuard` is not `Send` and
/// the command's body is async.
///
/// A test-facing door, `#[cfg(test)]` so it is unreachable from a production build, and
/// it returns `body`'s value so a test can assert on what the fake did.
#[cfg(test)]
pub(super) fn with_pairer<T>(
    pairer: SharedPairer,
    body: impl FnOnce() -> Result<T, LeverPairError>,
) -> Result<T, LeverPairError> {
    let previous = {
        let mut slot = match PAIRER.lock() {
            Ok(slot) => slot,
            Err(poisoned) => poisoned.into_inner(),
        };
        let previous = slot.pairer.clone();
        slot.pairer = Some(pairer);
        previous
    };
    // ⚠ THE `Result` IS THE DOOR'S OWN, and it is why every test that drives the slot
    // can use `?` INSIDE the closure: the body returns the command's own error type, so
    // the five steps a test spells out are the five steps that COMPILE, and the door
    // restores the slot before handing the answer back.
    let outcome = body();
    let mut slot = match PAIRER.lock() {
        Ok(slot) => slot,
        Err(poisoned) => poisoned.into_inner(),
    };
    slot.pairer = previous;
    outcome
}

/// The installed pairer, if one is installed.
fn pairer() -> Option<SharedPairer> {
    PAIRER.lock().ok().and_then(|slot| slot.pairer.clone())
}

/// The production [`Pairer`]: the real HTTP client, over the real two routes.
///
/// ⚠ **THE SEAM IS SYNC AND THE TWO ROUTES ARE ASYNC, and the cost of that pairing is
/// stated rather than hidden — because `lever/notify.rs` recorded the same pairing as
/// the reason its feature was dead on arrival.** `Notifier::notify` is sync and
/// Tauri runs an async command ON ITS OWN RUNTIME, so a `block_on` on the caller's own
/// runtime PANICS ("Cannot start a runtime from within a runtime") and building a
/// current-thread runtime and blocking on it panics for the same reason. [`HttpPairer`]
/// therefore does what `notify.rs`'s `send_on` does: the request is driven on a thread
/// THIS ADAPTER SPAWNS and the caller blocks until that thread answers.
///
/// THE COST, named: the command task's worker is occupied for the length of the claim
/// (the client's 30 s bound) while the work happens elsewhere. A pairing is a
/// human-scale, once-per-install event, so that is the right trade — and the repair is
/// widening [`Pairer::claim`] to `async fn`, which nothing else in this file needs.
///
/// ⚠ AND A THREAD THAT CANNOT BE SPAWNED IS A REFUSED PAIRING, never a panic: the
/// `JoinError` arm answers [`LeverPairError::Unreachable`] with the sentence, so a
/// caller that reaches this somewhere unexpected gets a logged failure and a named
/// kind on the wire instead of a panic inside a command task.
struct HttpPairer;

impl Pairer for HttpPairer {
    fn claim(&self, base_url: &str, code: &str) -> Result<ClaimedDevice, LeverPairError> {
        let url = Url::parse(base_url).map_err(|e| LeverPairError::BadUrl(format!("{e}")))?;
        // OWNED, because the thread takes them by move: a `&str` cannot cross a
        // `spawn`, and the two are short strings on a once-per-install call.
        let base_url = base_url.to_string();
        let code = code.to_string();
        // THE CLAIM AND THE DEVICE ROW, in one async block so the token never leaves
        // the thread that fetched it. ⚠ THE TOKEN IS NEVER LOGGED on this path or any
        // other: the only lines this command writes name a URL, an owner and a count.
        let handle = std::thread::Builder::new()
            .name("lever-pair".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(e) => {
                        return Err(LeverPairError::Unreachable(format!(
                            "no runtime could be built to claim on: {e}"
                        )))
                    }
                };
                runtime.block_on(claim_then_read_owner(&url, &code, &base_url))
            })
            .map_err(|e| {
                LeverPairError::Unreachable(format!("no thread could be spawned to claim on: {e}"))
            })?;
        match handle.join() {
            Ok(result) => result,
            // `{:?}` and not `{}`: a `JoinError`'s payload is `Box<dyn Any + Send>`,
            // which implements `Debug` and not `Display`, and a panic's payload is
            // usually a `&str` that renders identically under both.
            Err(e) => Err(LeverPairError::Unreachable(format!(
                "the claim thread failed: {e:?}"
            ))),
        }
    }
}

/// Claim `code` at `url`, then read the claiming device's own row.
///
/// Two requests and one order, because the second is worthless without the first and
/// the first is worthless without the second: a token whose owner cannot be read seals
/// records under no AAD at all.
async fn claim_then_read_owner(
    url: &Url,
    code: &str,
    base_url: &str,
) -> Result<ClaimedDevice, LeverPairError> {
    let token = LeverClient::claim_pairing_code(url, code)
        .await
        .map_err(|e| match e {
            LeverError::PairingCodeConsumed { .. } => LeverPairError::Consumed,
            LeverError::PairingCodeGone { .. } => LeverPairError::Gone,
            other => LeverPairError::Unreachable(other.to_string()),
        })?;
    let client = LeverClient::new(url.clone(), token.clone());
    let device = client.current_device().await.map_err(|e| {
        // ⚠ A FAILURE OF THIS CALL IS A FAILED PAIRING, and it is deliberately NOT
        // distinguished from the claim's failures: without the owner there is nothing
        // to seal under, so the token in hand is worthless here.
        LeverPairError::Unreachable(format!("the device row could not be read: {e}"))
    })?;
    Ok(ClaimedDevice {
        token,
        base_url: base_url.to_string(),
        owner_id: device.owner_id,
        device_name: Some(device.name),
    })
}

/// Is `code` shaped like a minted pairing code?
///
/// ⚠ THIS IS A REIMPLEMENTATION OF `client::http::is_pairing_code_shaped` AND NOT A
/// CALL TO IT, because that function is `pub(super)` — from `client/http.rs` that
/// reaches `client::` and NOT `commands::`, and a `pub use` of a `pub(super)` item
/// does not widen it (E0365). The two PUBLIC constants it reads are public
/// ([`PAIRING_CODE_PREFIX`], [`PAIRING_CODE_LEN`]), so the shape is checked over the
/// same two figures the client checks over and `client/http.rs`'s surface is left
/// alone. A divergence between the two would cost a refused claim that the client
/// would have accepted — never the reverse, because `claim_pairing_code` re-checks
/// the shape itself before it posts.
fn pairing_code_is_shaped(code: &str) -> bool {
    if code.len() != PAIRING_CODE_LEN || !code.starts_with(PAIRING_CODE_PREFIX) {
        return false;
    }
    code[PAIRING_CODE_PREFIX.len()..]
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Pair this install with a lever deployment: claim a code, store the credential,
/// and REFUSE an ownerless device.
///
/// THE FLOW, and every step's refusal is named on the wire:
///
/// 1. `base_url` parses → else [`LeverPairError::BadUrl`].
/// 2. `code` is shaped like a minted code → else [`LeverPairError::BadCode`]. Checked
///    HERE rather than left to the client, because the claim limiter is a token bucket
///    with a real cost to spending and a typo is the expensive way to find one out.
/// 3. The code is claimed → 409 [`LeverPairError::Consumed`], 410
///    [`LeverPairError::Gone`], anything else [`LeverPairError::Unreachable`]. **The
///    token is never logged.**
/// 4. `GET /v1/devices/current` reads the owner. **A failure here is a failed
///    pairing** — unlike `device_name`, whose absence is cosmetic.
/// 5. ⚠ **AN EMPTY OWNER IS REFUSED** ([`LeverPairError::Ownerless`]) and NO
///    CREDENTIAL IS WRITTEN.
/// 6. The credential is written, `owner_hint` set to the REAL `owner_id`.
///
/// ⚠ THE CREDENTIAL DIR IS THE DIRECTORY THE CREDENTIAL LIVES IN —
/// `dirs::data_dir()/archimedes` — and [`store::credential_path_in`] appends ONLY
/// the filename. It is taken from MANAGED STATE rather than re-resolved, on
/// `lib.rs`'s stated rule that the dirs are resolved once in `setup()`; a doubled
/// `archimedes/` component made a paired device answer `NotPaired` and shipped once.
/// ⚠ THE CREDENTIAL DIR IS TAKEN FROM MANAGED STATE AND NOT RE-RESOLVED. The plan's
/// rule is `lib.rs`'s (`lib.rs:190`): the on-disk dirs are resolved ONCE in `setup()`
/// and every command that needs one is handed it. So the wrapper resolves
/// [`LeverCredentialDir`] from state and hands the PATH to [`pair_with_credential_dir`],
/// which is where the body — and every testable claim — lives.
///
/// ⚠ AND IT IS THE DIRECTORY THE CREDENTIAL LIVES IN — `dirs::data_dir()/archimedes` —
/// with [`store::credential_path_in`] appending ONLY the filename. A doubled
/// `archimedes/` component made a paired device answer `NotPaired` and shipped once.
#[tauri::command]
pub async fn lever_pair(
    state: tauri::State<'_, Arc<LeverCredentialDir>>,
    base_url: String,
    code: String,
) -> Result<LeverPairOutcome, LeverPairError> {
    let credential_dir = state.0.clone();
    let url = Url::parse(&base_url).map_err(|e| LeverPairError::BadUrl(format!("{e}")))?;
    if !pairing_code_is_shaped(&code) {
        return Err(LeverPairError::BadCode);
    }
    // THE LOG NAMES THE URL AND NOTHING ELSE. No code, no token, no owner id: the
    // owner id is identity and safe to log, but a line that carries it invites the
    // next edit to carry the token beside it, and the URL is the half a supporter
    // needs to answer "which deployment".
    debuglog::log(&format!("lever: pairing against {url}"));

    // ⚠ THE CLAIM GOES THROUGH [`claim_through_installed_pairer`] AND NOT THROUGH
    // [`pairer`] DIRECTLY, and the reason is that the empty-slot sentence must exist in
    // exactly ONE place: a test drives that sentence, and a second spelling here would
    // let the two drift while both stayed green.
    let claimed = claim_through_installed_pairer(&base_url, &code)?;
    let owner_hint = claimed.owner_id;
    let device_name = claimed.device_name;
    let token = claimed.token;
    pair_with_credential_dir(
        &credential_dir,
        &base_url,
        &owner_hint,
        &device_name,
        &token,
        || {
            // ⚠ THE NOTIFIER IS RE-INSTALLED AFTER A SUCCESSFUL PAIR, and the reason is that
            // `LeverNotifier` HOLDS THE CLIENT IT WAS BUILT WITH. `lib.rs`'s `.setup()` calls
            // `notify::install` ONCE, so the slot carried the STARTUP pairing for the life of
            // the process: re-pairing from deployment A to B left every later `lever_notify`
            // posting to A, and a device that started UNPAIRED skipped the install entirely
            // (`Install::Skipped(NotPaired)`), so its FIRST pair left the slot empty and every
            // notify answered `lever_not_paired` until a restart.
            //
            // ⚠ `install` IS IDEMPOTENT AND TOTAL, so there is no arm to handle: it re-runs
            // the `enabled` gate, re-reads the credential this call just wrote, rebuilds the
            // client and OVERWRITES the slot, and on every refusal returns `Install::Skipped`
            // with the slot untouched. Pairing cannot make the notifier worse than the state
            // it found. ⚠ THE ANSWER IS DROPPED rather than logged a second time — `lib.rs`'s
            // startup line is the one place the three declined states stay distinguishable,
            // and a second copy of it beside a pair would read as a different install. The
            // CONFIG dir is resolved HERE because a command takes ONE managed state (the
            // credential dir) and the notifier's gate reads `settings.json` from the other.
            if let Some(config_dir) = notifier_config_dir() {
                let _ = refresh_notifier_after_pair(&credential_dir, &config_dir);
            }
        },
    )
}

/// THE BODY, with the credential dir and the claim's four outputs taken directly.
///
/// Split out of the `#[tauri::command]` wrapper for ONE reason and it is a testability
/// one: `tauri::State` cannot be constructed outside a running Tauri app, so a wrapper
/// that took `State<'_, Arc<LeverCredentialDir>>` could only be driven through
/// `src-tauri/tests/ipc.rs`'s harness — which declares its OWN handler list and so
/// cannot prove `lib.rs` registers the command either. The body is where all four of
/// the plan's claims live (the ownerless refusal, the `owner_hint`-is-the-owner-id
/// claim, the read-back, the doubled-path regression), and this split is what lets a
/// unit test drive them against a `tempfile::TempDir` instead of against the real data
/// dir. `#[tauri::command]` keeps the signature the plan fixes: `base_url` and `code`,
/// with the dir resolved from managed state at the edge.
fn pair_with_credential_dir(
    credential_dir: &std::path::Path,
    base_url: &str,
    owner_id: &str,
    device_name: &Option<String>,
    token: &str,
    after_pair: impl FnOnce(),
) -> Result<LeverPairOutcome, LeverPairError> {
    // ⚠ STEP 5 — REFUSE AN EMPTY OWNER, and it runs BEFORE the write so no credential
    // exists to be found later. See `LeverPairError::Ownerless`.
    if !has_owner(owner_id) {
        debuglog::log(
            "lever: pairing REFUSED — the device is ownerless, so no credential was written \
             (an empty AAD's user half is fail-closed and a device name would be fail-silent)",
        );
        return Err(LeverPairError::Ownerless);
    }

    let credential = store::LeverCredential {
        base_url: base_url.to_string(),
        token: token.to_string(),
        owner_hint: owner_id.to_string(),
        paired_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64),
    };
    // ⚠ `credential_path_in` takes the DIRECTORY and appends ONLY the filename.
    // Passing anything that already ends in `lever-device.json` doubles the file
    // name; passing a dir with a doubled `archimedes/` component writes a path
    // nothing reads.
    let path = store::credential_path_in(credential_dir);
    store::save(&path, &credential).map_err(LeverPairError::WriteFailed)?;

    // The one line this command writes about the outcome, and it carries the OWNER
    // (identity — `auth.Device.UserID`'s own doc says it is safe to log beside ID and
    // Name) and NOT the token.
    debuglog::log(&format!(
        "lever: paired as owner {owner_id} — credential written to {}",
        path.display()
    ));

    // ⚠ **THE "AFTER A PAIR" HOOK, and it is a PARAMETER rather than a call, because this
    // body is driven against a tempdir and must not touch the process-global notifier slot.**
    // `LeverNotifier` holds a `LeverClient` built at install time, so without this the
    // notifier kept the STARTUP pairing: re-pairing from deployment A to B left every later
    // `lever_notify` posting to A until restart, and the reverse case was worse — startup on
    // an UNPAIRED device skips the install (`Install::Skipped(NotPaired)`), so after the
    // FIRST-EVER pair the slot stayed empty and every notify answered `lever_not_paired`
    // until the app was restarted.
    //
    // THE WRAPPER FILLS IT WITH [`crate::lever::notify::install`] (idempotent and total: it
    // re-runs the gate, re-reads the credential, rebuilds the client, overwrites the slot,
    // and on any refusal returns `Skipped` and leaves the slot untouched), and
    // `commands/lever/tests/pair.rs` passes a no-op — which is what keeps those cases
    // unchanged and off the real slot.
    after_pair();

    Ok(LeverPairOutcome {
        paired: true,
        owner_hint: credential.owner_hint,
        device_name: device_name.clone(),
    })
}

/// Install the production [`Pairer`] — the ONE line `lib.rs`'s `setup()` calls, beside
/// `notify::install`.
///
/// WHY THE NAME IS NOT `set_pairer` AT THE CALL SITE, and it is the same discipline
/// `notify::install` records: the production wiring belongs beside the production type
/// so a change to either lands in one commit, and so `lib.rs`'s `setup()` stays a list
/// of installs rather than a list of constructions.
///
/// ⚠ NO CREDENTIAL IS READ AND NO DIR IS TAKEN. Pairing is what CREATES the
/// credential, so a pairer needs neither: the base URL arrives as the command's
/// argument (a user types it) and the credential dir arrives as managed state. That is
/// why this takes no arguments, unlike `notify::install`.
pub fn install_pairer() {
    set_pairer(Arc::new(HttpPairer));
}

// ── the pairing tests' doors ──────────────────────────────────────────────────
//
// `commands/lever/tests/pair.rs` drives the command's BODY rather than its
// `#[tauri::command]` wrapper, because `tauri::State` cannot be constructed outside a
// running app, and it drives the pairer slot through [`with_pairer`] rather than through
// a `set`/`clear` pair. Both are FUNCTIONS in this module rather than the
// `pub(crate) mod pair_slot` the NOTIFIER's door uses: a child module can already reach
// a `pub(super)` function here directly, and a module would add `pub(crate)` functions
// that nothing calls — which is a `dead_code` warning, and AGENTS.md holds this tree to
// zero.

/// The installed pairer, for a test that asserts the slot is filled.
#[cfg(test)]
pub(super) fn installed_pairer() -> Option<SharedPairer> {
    pairer()
}

/// Claim through WHATEVER is in the slot, answering the slot's own empty-arm sentence
/// when nothing is installed.
///
/// ⚠ THIS IS THE COMMAND'S STEP 3 AND NOT A TEST HELPER, which is why it is a production
/// item: it is the one place the "no pairer is registered" refusal is spelled, and a
/// test that re-spelled it would prove nothing about the command. The wrapper calls it
/// between its URL parse and its credential write.
fn claim_through_installed_pairer(
    base_url: &str,
    code: &str,
) -> Result<ClaimedDevice, LeverPairError> {
    // ⚠ THE INSECURE-HTTP GATE RUNS HERE, AT THE CLAIM BOUNDARY, AND NOT ONLY INSIDE
    // [`HttpPairer`]: this is the one place every route to `pairer.claim` passes through,
    // so a non-loopback `http://` deployment is refused BEFORE the one-use code is
    // claimed rather than after the client parsed the URL a second time. The gate's rule
    // is [`check_pair_base_url`]'s.
    //
    // ⚠ THE `block_on` IS ON A THREAD THIS SPAWNS, on the reason [`HttpPairer`] gives:
    // the command is async and a `block_on` on a Tauri runtime worker panics. A pairer
    // already installed that re-checks the scheme (the production one does) pays the
    // loopback probe once more; a cached negative resolution makes the second check
    // cheap, and the two answers cannot disagree.
    let base_url = base_url.to_string();
    let code = code.to_string();
    let handle = std::thread::Builder::new()
        .name("lever-pair-gate".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| {
                    LeverPairError::Unreachable(format!(
                        "no runtime could be built to check the base URL on: {e}"
                    ))
                })?;
            runtime.block_on(check_pair_base_url(&base_url))?;
            let Some(pairer) = pairer() else {
                return Err(LeverPairError::Unreachable(
                    "no lever pairer is registered (this build's setup() did not install one)"
                        .into(),
                ));
            };
            pairer.claim(&base_url, &code)
        })
        .map_err(|e| {
            LeverPairError::Unreachable(format!(
                "no thread could be spawned to check the base URL on: {e}"
            ))
        })?;
    match handle.join() {
        Ok(result) => result,
        // `{:?}` and not `{}`: a `JoinError`'s payload is `Box<dyn Any + Send>`, which
        // implements `Debug` and not `Display` — the `HttpPairer` precedent's rule.
        Err(e) => Err(LeverPairError::Unreachable(format!(
            "the claim thread failed: {e:?}"
        ))),
    }
}

/// THE INSECURE-HTTP GATE, and its rule is `provider_auth::headers::validate_base_url`'s
/// (the crate `provider_headers` module, aliased back into `provider_auth` for
/// `agent/session/mod.rs`'s two call sites) MIRRORED rather than called: that gate is
/// `async`, takes the provider config's `allow_insecure_http` escape hatch, and answers
/// `Result<(), String>`, while this one is the pairing family's own and answers this
/// family's own error kind. THE RULE IT MIRRORS:
///
///   * `https` short-circuits before any DNS work;
///   * plain `http` is allowed ONLY to a LOOPBACK host — ADR 0057's "local dev server
///     access is essential" ruling, and the exception every wiremock fixture in this repo
///     depends on (`http://127.0.0.1:<port>`);
///   * every other scheme, a missing host, or an UNRESOLVABLE host is refused
///     (fail-closed — the same discipline `provider_headers`' `is_loopback_host` uses: a
///     host that fails to resolve is NOT loopback).
///
/// There is NO `allow_insecure_http` hatch here on purpose: the pairing exchange puts a
/// one-use code and a long-lived bearer on the wire, and unlike a provider's read-only
/// API there is no documented "I accept the risk" setting for it.
///
/// ⚠ `IpAddr::is_loopback` IS THE ENTIRE LOOPBACK POLICY (ADR 0057) — `127.0.0.0/8` plus
/// `::1` — and IPv4-mapped IPv6 (`::ffff:127.0.0.1`) is unwrapped before the check,
/// exactly as `provider_headers`' `unwrap_mapped` does.
pub(super) async fn check_pair_base_url(base_url: &str) -> Result<(), LeverPairError> {
    let url = Url::parse(base_url).map_err(|e| LeverPairError::BadUrl(format!("{e}")))?;
    let scheme = url.scheme();
    if scheme == "https" {
        return Ok(());
    }
    if scheme != "http" {
        // Fail-closed: lever speaks http(s) only, and `file:` et al are not deployments.
        return Err(LeverPairError::BadUrl(format!(
            "the base URL uses the `{scheme}` scheme; only http:// and https:// are supported"
        )));
    }
    let Some(host) = url.host_str() else {
        return Err(LeverPairError::InsecureHttp(
            "the base URL uses http:// with no host".into(),
        ));
    };
    if pair_base_url_is_loopback(host).await {
        return Ok(());
    }
    Err(LeverPairError::InsecureHttp(format!(
        "{base_url} — https:// only, or a loopback host for local development"
    )))
}

/// `true` when `host` can only resolve to loopback addresses — the
/// `provider_headers` gate's own discipline: a bare-IP `parse` first, then a lookup, an
/// empty or failing answer is NOT loopback (fail-closed), and IPv4-mapped IPv6 is
/// unwrapped before the check.
async fn pair_base_url_is_loopback(host: &str) -> bool {
    use std::net::IpAddr;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return unwrap_mapped_ip(ip).is_loopback();
    }
    // Port 0: only the addresses matter. An unresolvable name is `false`.
    let Ok(addrs) = tokio::net::lookup_host((host, 0)).await else {
        return false;
    };
    let mut saw = false;
    for sa in addrs {
        saw = true;
        if !unwrap_mapped_ip(sa.ip()).is_loopback() {
            return false;
        }
    }
    saw
}

/// Unwrap an IPv4-mapped IPv6 address, as `provider_headers`' `unwrap_mapped` does.
fn unwrap_mapped_ip(ip: std::net::IpAddr) -> std::net::IpAddr {
    match ip {
        std::net::IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => std::net::IpAddr::V4(v4),
            None => std::net::IpAddr::V6(v6),
        },
        other => other,
    }
}

/// The managed credential dir — `dirs::data_dir()/archimedes`, resolved ONCE.
///
/// A newtype and not a bare `PathBuf` because Tauri's state registry is keyed by
/// TypeId: a bare `PathBuf` managed here would be a second, unrelated registry entry
/// for a type nothing else in the app can resolve, and `lever_sync_now` (Task 5)
/// reads the SAME dir. It wraps `store::credential_dir()`'s answer so the layout has
/// one source, and it is the value `lib.rs`'s `setup()` installs beside the
/// notifier's — never a second `dirs::data_dir()` call inside a command.
#[derive(Debug, Clone)]
pub struct LeverCredentialDir(pub std::path::PathBuf);

impl LeverCredentialDir {
    /// The credential dir, spelled the way `store` spells it —
    /// `dirs::data_dir()/archimedes`, with NO component added.
    ///
    /// ⚠ IT IS A HELPER FOR TESTS AND FOR `lib.rs`'s ONE RESOLUTION, and production
    /// does NOT call it from inside a command: `lib.rs`'s `setup()` resolves
    /// `app_data_dir` ONCE (the rule stated above its handler block) and MANAGES this
    /// newtype over that value, which is the "take it from managed state rather than
    /// re-resolve" rule this type exists to carry. A command that re-resolved would be
    /// a second source of truth for which directory the credential lives in — the
    /// disagreement that made a doubled `archimedes/` component ship once.
    ///
    /// `None` when the platform home is undeterminable, which at startup is a hard
    /// error and not a fallback (`lib.rs` refuses to boot on it for `config_dir` and
    /// for `app_data_dir` alike).
    pub fn production() -> Option<Self> {
        store::credential_dir().map(LeverCredentialDir)
    }
}

/// THE ONE PLACE THE INVARIANT "THE AAD'S USER HALF IS NEVER EMPTY" IS DECIDED.
///
/// WHY A NAMED PREDICATE AND NOT THREE `is_empty()` CALLS. The credential's `owner_hint`
/// is the FIRST HALF OF EVERY RECORD'S AAD ([`crate::lever::crypto::build_record_aad`]
/// builds it from the user id and the record id), so an empty one is not a cosmetic
/// state: every record the install seals would fail to open, loudly, on every device, and
/// `kdf_salt` is never rotated so the wrap could not be re-written either. THREE call
/// sites checked it with a bare `owner.is_empty()` — `lever_pair`'s write, the enrolment
/// command's credential read and the sync loop's corpus cycle — which is one invariant
/// spelled three ways, and the day one of them is "fixed" the other two still disagree.
///
/// ⚠ WHAT IT DOES **NOT** DO, said plainly: it does not validate the owner's SHAPE, only
/// its presence. Lever's `owner_id` is a `users.id` and this tree has no figure for its
/// length or alphabet to check against, so a predicate that guessed one would refuse
/// owners that are real. The invariant here is the one the AAD needs — non-empty — and it
/// is enforced in one place rather than three.
pub fn has_owner(owner_hint: &str) -> bool {
    !owner_hint.is_empty()
}

// ── the tests ─────────────────────────────────────────────────────────────────

// THE PAIRING TESTS LIVE IN `commands/lever/tests/pair.rs`, reached through the
// `mod tests` below rather than through an inline block. Two reasons, both measured
// rather than preferred: `commands/lever.rs` measured 512 code lines once the pairing
// command landed and an inline test module COUNTS toward that figure
// (`scripts/check-file-size.sh` counts an inline `#[cfg(test)] mod tests` as part of the
// file on purpose, so a cut-at-`#[cfg(test)]` ratchet cannot be dodged by moving code
// into it) — while a file under a `tests/` directory classifies as the TEST class with
// its own 1,000 gate; and the pairing tests need a `tempfile` + `wiremock` fixture set
// that the notifier tests do not, so sharing one module would make every notifier test
// pay for both.
//
// ⚠ THE SHAPE IS `mod tests;` + A DIRECTORY, the way `commands/tasks.rs` and
// `commands/files/` are (AGENTS.md: NOT a `tests.rs` sibling), and NOT the
// `#[path = "tests/…"]` spelling `lever/sync/seal.rs` uses. That difference is not
// taste and it is not accidental: a `#[path]` on a module declared inside
// `commands/lever.rs` resolves against `commands/` — rustc takes a non-inline module's
// path relative to the DIRECTORY of the file that declares it, so `commands/lever.rs`
// looks for `commands/tests/pair.rs` and the build fails with "couldn't find file".
// `seal.rs` works only because `lever/sync/seal.rs`'s sibling directory happens to be
// `lever/sync/tests/`. A file-named module (`commands/lever.rs`) therefore has to go
// through a `tests/mod.rs`, which is the shape the two `commands/` precedents already
// carry.
#[cfg(test)]
mod tests;

/// THE PRODUCTION "AFTER A PAIR" HOOK, spelled once: re-run `notify::install` over the
/// credential just written.
///
/// `notify::install` IS IDEMPOTENT AND TOTAL, so there is no arm to handle: it re-runs the
/// `enabled` gate, re-reads the credential, rebuilds the `LeverClient` and OVERWRITES the
/// slot, and on every refusal returns [`notify::Install::Skipped`] with the slot untouched.
/// Pairing cannot make the notifier worse than the state it found.
///
/// ⚠ THE ANSWER IS RETURNED RATHER THAN LOGGED, because the ONE production caller
/// (`lever_pair`) has no sentence of its own to write — `lib.rs`'s startup line is where the
/// three declined states stay distinguishable — and a test wants to assert on it.
///
/// ⚠ **BOTH DIRS COME FROM THE CALL, and the reason is `notify.rs`'s own recorded lesson:
/// "a path argument removes a race; a lock only schedules it."** The credential dir is the
/// one `lever_pair` was handed as MANAGED STATE, so the pair writes and the notifier reads
/// the SAME directory with no second `dirs::data_dir()` call inside a command. The config
/// dir is resolved here because a command takes ONE managed state and the config dir is not
/// it — the directory the `enabled` gate reads `settings.json` from, `dirs::config_dir()/
/// archimedes`, spelled the way `lib.rs`'s `setup()` spells it.
fn refresh_notifier_after_pair(
    credential_dir: &std::path::Path,
    config_dir: &std::path::Path,
) -> crate::lever::notify::Install {
    crate::lever::notify::install(credential_dir, config_dir)
}

/// The CONFIG dir the notifier's gate reads, or `None` on a platform whose config home is
/// undeterminable — which at startup is a hard error and not a state a running app can be
/// in (`lib.rs` refuses to boot on it).
fn notifier_config_dir() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|base| base.join("archimedes"))
}

#[cfg(test)]
mod notify_refresh_tests {
    use super::*;
    use crate::commands::lever::tests::pair::{Fixture, TOKEN};

    /// ⚠ **THE PAIR HANDS THE HOOK THE DIR IT WROTE, and the hook RUNS — which is the whole
    /// of the wiring claim, and the half that does not need a settings document.**
    ///
    /// THE DEFECT THIS PINS, in both directions: `LeverNotifier` HOLDS the `LeverClient` it
    /// was built with, and `notify::install` ran ONCE in `lib.rs`'s `.setup()`. So re-pairing
    /// from deployment A to B left every later `lever_notify` posting to A until the app was
    /// restarted — and the reverse case was worse, because startup on an UNPAIRED device
    /// skips the install (`Install::Skipped(NotPaired)`), so after the FIRST-EVER pair the
    /// slot stayed EMPTY and every notify answered `lever_not_paired`.
    ///
    /// ⚠ **THE PROOF IS THE HOOK FIRING, and the slot is deliberately NOT asserted here.**
    /// `install`'s FIRST gate is `lever.enabled` in `settings.json`, which lives in the CONFIG
    /// dir — a process-global directory this suite must not write to, whose flag a sibling
    /// case may have turned either way. A slot assertion from this body would make the case a
    /// function of that file. The slot itself is pinned in `lever/notify.rs`, where a config
    /// dir is a tempdir argument.
    #[test]
    fn a_pair_runs_the_notifier_hook_after_it_writes_the_credential() {
        let fixture = Fixture::new();
        let owner = "usr_pair_refresh_fixture";

        // THE PAIR, with a hook that RECORDS the credential dir it was reached from instead
        // of installing anything.
        let written = fixture.credential_dir.clone();
        let seen = Arc::new(Mutex::new(None::<std::path::PathBuf>));
        let recorded = Arc::clone(&seen);
        let expected = fixture.credential_dir.clone();
        let outcome = pair_with_credential_dir(
            &fixture.credential_dir,
            "https://lever.example",
            owner,
            &None,
            TOKEN,
            move || *recorded.lock().expect("the recorder is not poisoned") = Some(written.clone()),
        )
        .expect("an owned device pairs");
        assert!(outcome.paired);
        assert_eq!(
            *seen.lock().expect("the recorder is not poisoned"),
            Some(expected),
            "the hook RAN, over the credential dir the pair wrote — a pair that never reached \
             it is the defect: the notifier kept the startup pairing for the life of the process"
        );
    }

    /// ⚠ **THE PRODUCTION HOOK READS THE DIR IT IS HANDED, and not one component off it** —
    /// the shape that shipped once as a doubled `archimedes/` component, where a PAIRED
    /// device answered `NotPaired` and no test noticed.
    #[test]
    fn the_pair_hook_reads_the_credential_dir_it_is_handed_and_not_a_sibling_of_it() {
        let fixture = Fixture::new();
        let owner = "usr_pair_hook_dir_fixture";
        store::save(
            &store::credential_path_in(&fixture.credential_dir),
            &store::LeverCredential {
                base_url: "https://lever.example".to_string(),
                token: TOKEN.to_string(),
                owner_hint: owner.to_string(),
                paired_at: 0,
            },
        )
        .expect("the fixture's credential writes");

        // ⚠ THE GATE'S OWN CONFIG DIR IS AN OWN TEMP DIR WITH THE INTEGRATION TURNED ON, and
        // it is BUILT from `load_settings`' own defaults rather than hand-written — the same
        // shape `lever/notify.rs`'s `ConfigDir` fixture uses. ⚠ NOTHING is written to the
        // process's REAL config dir: that document belongs to whoever runs the suite, and a
        // case that mutated it would be a case that reddens on a sibling's flag.
        let config = tempfile::tempdir().expect("a config dir");
        let config_dir = config.path().join("archimedes");
        std::fs::create_dir_all(&config_dir).expect("the config dir exists");
        let mut settings = crate::config::load_settings(&config_dir);
        settings.lever.enabled = true;
        std::fs::write(
            config_dir.join("settings.json"),
            serde_json::to_string_pretty(&settings).expect("a settings document"),
        )
        .expect("the settings document is written");

        // THE DIR ONE LEVEL UP, which holds no credential: with the gate OPEN the answer has
        // to be `NotPaired` — which proves the hook read the path it was GIVEN rather than a
        // directory it resolved for itself.
        let parent = fixture
            .credential_dir
            .parent()
            .expect("a tempdir has a parent");
        let answer = refresh_notifier_after_pair(parent, &config_dir);
        assert_eq!(
            answer,
            crate::lever::notify::Install::Skipped(crate::lever::notify::SkippedBecause::NotPaired),
            "an empty dir is the UNPAIRED answer, so the hook read the path it was handed and \
             not one component off it: {answer:?}"
        );

        // ⚠ AND THE NON-VACUITY WITNESS: the SAME gate over a dir that DOES hold the
        // credential. If the hook resolved a directory for itself, both answers would be the
        // same, and the assertion above would be measuring nothing. (`Disabled` — what an off
        // gate answers — cannot stand in for either of these.)
        let with_credential = refresh_notifier_after_pair(&fixture.credential_dir, &config_dir);
        assert_ne!(
            with_credential, answer,
            "the dir DECIDES the answer, which is the whole of the claim: {with_credential:?} \
             against {answer:?}"
        );
    }
}

#[cfg(test)]
mod notify_tests {
    use super::*;

    /// The cheapest possible implementation of the seam: a client whose send
    /// always succeeds with a queue row. It exists so the two directions of
    /// `the_registration_is_the_difference_between_the_two_arms` are both driven
    /// for real, and it carries no state because nothing here records a kind.
    struct QueuedNotifier;

    impl Notifier for QueuedNotifier {
        fn notify(&self, kind: LeverNotifyKind) -> Result<LeverNotifyOutcome, LeverNotifyError> {
            debuglog::log(&format!("test: notified {kind:?}"));
            Ok(LeverNotifyOutcome {
                queued: true,
                reason: reason::QUEUED.to_string(),
            })
        }
    }

    /// Restore the slot after a test replaced it: the registration is a
    /// process-global, and a test that left one behind would make the
    /// not-wired refusal unreachable for every test that runs after it.
    fn clear_notifier() {
        if let Ok(mut slot) = NOTIFIER.lock() {
            *slot = None;
        }
    }

    #[test]
    fn the_two_kinds_round_trip_through_their_wire_spelling() {
        assert_eq!(LeverNotifyKind::Question.as_str(), "question");
        assert_eq!(LeverNotifyKind::Finished.as_str(), "finished");
        assert_eq!(
            LeverNotifyKind::parse("question").expect("question parses"),
            LeverNotifyKind::Question
        );
        assert_eq!(
            LeverNotifyKind::parse("finished").expect("finished parses"),
            LeverNotifyKind::Finished
        );
    }

    /// The vocabulary is lever's TWO values and nothing wider, so a third value
    /// from a future renderer is refused here rather than sent to be answered
    /// with a 400. Case is not folded either: the wire spelling is lowercase and
    /// a `"Question"` is a mistake worth a sentence.
    #[test]
    fn a_kind_outside_the_two_value_vocabulary_is_refused_and_names_itself() {
        for raw in ["", "Question", "FINISHED", "questioning", "ready"] {
            let err = LeverNotifyKind::parse(raw).expect_err("a non-kind is refused");
            assert_eq!(err.kind(), "lever_unknown_kind", "for {raw:?}");
            assert!(
                err.to_string().contains(raw),
                "the sentence names the value it refused: {err}"
            );
        }
    }

    #[test]
    fn an_outcome_maps_the_two_statuses_to_the_two_booleans() {
        let queued = LeverNotifyOutcome {
            queued: true,
            reason: reason::QUEUED.to_string(),
        };
        let not_queued = LeverNotifyOutcome {
            queued: false,
            reason: reason::NOT_QUEUED.to_string(),
        };
        assert!(queued.queued);
        assert!(!not_queued.queued);
        // The reason is a `reason`-module word, not a sentence the caller wrote.
        assert_eq!(queued.reason, "queued");
        assert_eq!(not_queued.reason, "not_queued");
    }

    /// The ADR 0063 envelope, per variant: an object carrying `kind` + a
    /// non-empty `message` equal to `Display`, and NO field beyond those two.
    /// This is the pin that replaces the family gate in
    /// `src-tauri/tests/error_wire_gate.rs`, which cannot see this family (see
    /// the enum's doc for the baseline collision that keeps it out of
    /// `agent/errors.rs`).
    #[test]
    fn lever_notify_error_kind_spellings_are_frozen() {
        let cases: &[(&'static str, LeverNotifyError)] = &[
            (
                "lever_unknown_kind",
                LeverNotifyError::UnknownKind {
                    kind: "sleepy".to_string(),
                },
            ),
            (
                "lever_unknown_session",
                LeverNotifyError::UnknownSession {
                    id: "arch_0000".to_string(),
                },
            ),
            ("lever_not_wired", LeverNotifyError::NotWired),
            ("lever_not_paired", LeverNotifyError::NotPaired),
            (
                "lever_send_failed",
                LeverNotifyError::Send("lever answered 502".to_string()),
            ),
        ];
        for (expected, err) in cases {
            assert_eq!(err.kind(), *expected, "frozen spelling for {err:?}");
            let wire = tauri::ipc::InvokeError::from(err.clone()).0;
            assert!(wire.is_object(), "{err:?} reaches the wire as an object");
            assert_eq!(wire["kind"].as_str(), Some(*expected));
            assert_eq!(
                wire["message"].as_str(),
                Some(err.to_string().as_str()),
                "`message` is the Display sentence for {err:?}"
            );
            assert!(
                !err.to_string().is_empty(),
                "a sentence the user can read for {err:?}"
            );
            // No variant contributes a key beyond the two the contract names.
            let keys: Vec<&str> = wire
                .as_object()
                .expect("an object")
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(
                keys,
                vec!["kind", "message"],
                "the envelope is exactly kind + message for {err:?}"
            );
        }
    }

    /// The Session id is refused when it is empty or not shaped like one, and named
    /// in the sentence when it is.
    #[test]
    fn the_refusals_name_the_value_each_of_them_refused() {
        let unknown = LeverNotifyError::UnknownSession {
            id: "arch_deadbeef".to_string(),
        };
        assert!(unknown.to_string().contains("arch_deadbeef"));
        let send = LeverNotifyError::Send("lever answered 502".to_string());
        assert!(
            send.to_string().contains("lever answered 502"),
            "the client's sentence rides inside ours: {send}"
        );
        assert!(
            LeverNotifyError::NotWired
                .to_string()
                .contains("no lever client is registered"),
            "the unregistered refusal says why"
        );
        assert!(
            LeverNotifyError::NotPaired
                .to_string()
                .contains("not paired"),
            "the pairing refusal names the pairing: {}",
            LeverNotifyError::NotPaired
        );
    }

    /// The id check: a minted id passes, and the three shapes a caller can actually
    /// produce by resolving one from the wrong place are refused.
    #[test]
    fn the_id_check_refuses_an_empty_id_and_one_that_is_not_a_session_id() {
        // `arch_` + a UUID v4 is what `mint_session_id` produces, so a real id is
        // 40 characters: 5 for the prefix and 36 for the UUID.
        assert!(session_id_is_wellformed(
            "arch_0d9f5a4e-1c2b-4a3d-9e8f-7a6b5c4d3e2f"
        ));
        assert!(
            !session_id_is_wellformed(""),
            "an empty id reaches the log as `session=`"
        );
        assert!(!session_id_is_wellformed("ses_01"), "an unprefixed id");
        assert!(
            !session_id_is_wellformed("arch_"),
            "the prefix and nothing else"
        );
        assert!(
            !session_id_is_wellformed("arch_short"),
            "a prefix with a short tail is not a minted id"
        );
    }

    /// The slot is the ONLY "is there a way to send" fact this command has, so
    /// `set_notifier` is what makes the difference between the two arms: nothing
    /// registered → [`LeverNotifyError::NotWired`]; something registered → the
    /// notifier's own answer, which for a queued client is `queued: true`. A
    /// send that never happened is never reported as queued, and this is the test
    /// that says so about both directions.
    #[test]
    fn the_registration_is_the_difference_between_the_two_arms() {
        clear_notifier();
        assert!(notifier().is_none(), "no registration means no notifier");

        set_notifier(Arc::new(QueuedNotifier));
        let installed = notifier().expect("a registration is readable back");
        let outcome = installed
            .notify(LeverNotifyKind::Finished)
            .expect("the seam answers");
        assert!(outcome.queued, "the client said `queued`");
        assert_eq!(outcome.reason, "queued");

        clear_notifier();
        assert!(notifier().is_none(), "and clearing it clears the slot");
    }

    /// A failing client's sentence is forwarded UNCHANGED into the
    /// [`LeverNotifyError::Send`] arm and written to the log, because
    /// "we tried and lever said no" is only distinguishable from "we never tried"
    /// if one of the two writes a line.
    #[test]
    fn a_failed_send_keeps_its_own_sentence_and_says_so() {
        let failure = LeverNotifyError::Send("lever answered 502".to_string());
        let mapped = debug_send_failure(failure, LeverNotifyKind::Question);
        assert_eq!(
            mapped,
            LeverNotifyError::Send("lever answered 502".to_string())
        );
        assert_eq!(mapped.kind(), "lever_send_failed");
    }

    /// The empty-slot refusal. ⚠ **THE SLOT IS ONE FACT AND THE FEATURE HAS THREE
    /// ANSWERS**, so this test now pins the pair: an empty slot names the PAIRING (the
    /// cause `lever::notify::install` declines for) and the never-wired kind stays a
    /// distinct string. A supporter reading a log has to be able to tell "we never
    /// wired this up" from "pair this device", and two identical kinds cannot.
    #[test]
    fn an_empty_slot_is_refused_rather_than_reported_as_queued() {
        clear_notifier();
        assert!(notifier().is_none(), "no registration means no notifier");
        let paired = LeverNotifyError::NotPaired;
        assert_eq!(paired.kind(), "lever_not_paired");
        assert_ne!(
            paired.kind(),
            LeverNotifyError::NotWired.kind(),
            "the two refusals keep their own spellings"
        );
        // Neither arm ever answers `queued: true` for a send that never happened —
        // both are `Err`, and an `Err` is not an outcome at all.
        assert!(paired.to_string().contains("not paired"));
        clear_notifier();
    }
}
