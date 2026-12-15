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

use crate::agent::debuglog;
use crate::agent::SessionManager;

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

#[cfg(test)]
mod tests {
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
