//! The R1/R2 permission adapter for the Target LAN server.
//!
//! Two rules, one file, and they are deliberately separate types so the
//! compiler — not a review comment — is what keeps them apart:
//!
//! * **R1 — the decision vocabulary is CLOSED.** A remote controller may
//!   answer a permission prompt with `allow` or `reject` and NOTHING ELSE.
//!   [`RemoteDecision`] deserializes only those two spellings and carries
//!   `deny_unknown_fields`, so a body that smuggles an `option_id`, a `value`,
//!   a `trust-space` id, an `allow-directory` path or any other field the
//!   type does not declare is a **400/422 at the extractor, before any
//!   handler runs**. The translation to the in-process
//!   [`PermissionOutcome`] is a pure function with no side effect: it can
//!   only ever produce `Selected { option_id: "allow" | "reject", value: None }`.
//!   There is NO route in this module — and none may be added — that reaches
//!   `set_space_trusted`, `save_settings`, `delete_space` or a policy edit.
//!
//! * **R2 — a disconnect cancels every unanswered request it owned.** The
//!   controller's SSE stream ([`super::server`]'s `/remote/v1/events`) is the
//!   ownership claim: while a stream is held, the requests the session
//!   emitted through that stream belong to that stream. When the stream
//!   closes — cleanly or by a dropped connection — [`DisconnectTracker`]
//!   answers `PermissionOutcome::Cancelled` to every request still pending
//!   on it, immediately, through the same `SessionManager::respond_permission`
//!   path the local UI uses. A permission that was never answered is a deny,
//!   never a hang and never an allow.
//!
//! # WHY A CLOSED TYPE AND NOT A VALIDATOR
//!
//! A validator that *checks* a free-form `serde_json::Value` for forbidden
//! keys is one missed key away from shipping `trust-space`. Serde's
//! `deny_unknown_fields` on a two-variant enum makes the forbidden shape
//! unrepresentable: there is no field to put the smuggled value in, so the
//! extractor refuses the body. The malicious-body tests in
//! [`super::tests`] drive the real HTTP route and assert the 400/422 AND
//! that no trust/settings write happened — the structural guarantee and its
//! behavioural proof, side by side.

use serde::Deserialize;

use crate::agent::PermissionOutcome;

/// The controller's answer to a permission prompt — **allow or reject, and
/// nothing else**.
///
/// ⚠ **`deny_unknown_fields` IS THE R1 ENFORCEMENT.** With it, a body such as
/// `{"decision":"allow","option_id":"trust-space"}` or
/// `{"decision":"allow","value":"/home/user"}` fails to deserialize with
/// "unknown field", and axum's `Json` extractor answers **400/422** before the
/// handler body runs. Without it, serde would silently drop the extra keys and
/// the smuggled `option_id`/`value` would reach the translation below as if
/// they were legitimate — which is exactly the trust-space / allow-directory
/// escape R1 exists to close.
///
/// The wire spelling is lowercase (`allow` / `reject`), matching the two
/// option ids the local UI offers for a mutating tool (`allow`/`reject`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum RemoteDecision {
    /// Allow the mutating tool to run once. Translates to
    /// `Selected { option_id: "allow", value: None }`.
    Allow,
    /// Reject the mutating tool. Translates to
    /// `Selected { option_id: "reject", value: None }`.
    Reject,
}

impl RemoteDecision {
    /// The wire spelling of this decision (`"allow"` / `"reject"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Reject => "reject",
        }
    }

    /// Translate to the in-process [`PermissionOutcome`].
    ///
    /// ⚠ **THIS IS THE ONLY TRANSLATION IN THE MODULE, AND IT IS TOTAL.**
    /// There is no arm that can produce `Selected { option_id: "trust-space" }`,
    /// no arm that can produce `value: Some(…)`, and no arm that writes a trust
    /// flag or a settings document. `value` is `None` on BOTH arms because the
    /// remote vocabulary carries no option payload — a remote controller cannot
    /// name a directory to allow, because it cannot name one at all.
    pub fn into_outcome(self) -> PermissionOutcome {
        PermissionOutcome::Selected {
            option_id: self.as_str().to_string(),
            value: None,
        }
    }
}

/// Tracks which controller SSE stream owns which pending permission requests,
/// and cancels them all when the owning stream disconnects (R2).
///
/// The ownership claim is made when a request is observed on a stream: the
/// stream's subscribe handle registers the request id under that stream. When
/// the stream's receiver is dropped (the controller went away, the connection
/// broke, the server shut down), [`DisconnectTracker::on_disconnect`] drains
/// every request still registered under that stream and answers
/// `PermissionOutcome::Cancelled` to each through the `SessionManager`.
///
/// The tracker holds no permission state of its own — it holds only the
/// (session id, request id, stream id) triples the server observed, and the
/// `SessionManager` handle it answers through. A request the controller
/// answered before disconnecting is removed from the registry at answer time,
/// so a disconnect can never cancel an already-answered request.
#[derive(Clone, Default)]
pub struct DisconnectTracker {
    inner: std::sync::Arc<std::sync::Mutex<Registry>>,
    /// Cancels every live controller stream when the owning listener stops.
    /// Kept on the tracker so `ServerState` keeps its existing public shape.
    shutdown: tokio_util::sync::CancellationToken,
}

/// The registry: stream id → the pending requests that stream owns.
#[derive(Default)]
struct Registry {
    /// One entry per live controller stream. The key is the stream's
    /// subscribe ordinal, assigned by the server when the SSE connection
    /// opens; the value is the set of `(session_id, request_id)` pairs that
    /// stream has been observed owning and has not yet answered.
    streams: std::collections::HashMap<u64, std::collections::HashSet<(String, String)>>,
    /// The next stream ordinal to hand out.
    next: u64,
}

impl DisconnectTracker {
    /// A new, empty tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a new controller stream and return its ordinal.
    ///
    /// Called once when an SSE connection opens. The ordinal is the stream's
    /// identity for the rest of its life; it is never reused.
    pub fn register_stream(&self) -> u64 {
        let mut registry = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        registry.next += 1;
        let ordinal = registry.next;
        registry.streams.insert(ordinal, Default::default());
        ordinal
    }

    /// Record that `stream` owns the pending request `(session_id, request_id)`.
    ///
    /// Called when the server observes a `permission-request` event addressed
    /// to a session while `stream` is subscribed. Idempotent: observing the
    /// same request twice is the same ownership claim.
    pub fn claim(&self, stream: u64, session_id: &str, request_id: &str) {
        let mut registry = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(owned) = registry.streams.get_mut(&stream) {
            owned.insert((session_id.to_string(), request_id.to_string()));
        }
    }

    /// Record that the request `(session_id, request_id)` was ANSWERED, so a
    /// later disconnect of any stream cannot cancel it.
    ///
    /// Called on every successful `POST /remote/v1/permissions/{request_id}`.
    /// The claim is removed from whichever stream owns it; a request with no
    /// owner is a no-op.
    pub fn answered(&self, session_id: &str, request_id: &str) {
        let mut registry = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let key = (session_id.to_string(), request_id.to_string());
        for owned in registry.streams.values_mut() {
            owned.remove(&key);
        }
    }

    /// The pending requests owned by `stream`, drained.
    ///
    /// Called when the stream disconnects. Returns every `(session_id,
    /// request_id)` the stream owned and has not answered, and removes the
    /// stream's registry entry so a late `claim` for a dead stream is a no-op.
    pub fn drain(&self, stream: u64) -> Vec<(String, String)> {
        let mut registry = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        registry
            .streams
            .remove(&stream)
            .map(|owned| owned.into_iter().collect())
            .unwrap_or_default()
    }

    /// Cancel every live controller stream. Dropping each stream's guard then
    /// drains its unanswered claims and fires R2.
    pub fn cancel_streams(&self) {
        self.shutdown.cancel();
    }

    /// The token every controller stream selects on.
    pub fn stream_shutdown(&self) -> tokio_util::sync::CancellationToken {
        self.shutdown.clone()
    }

    /// How many streams are currently registered (diagnostics / tests).
    pub fn stream_count(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .streams
            .len()
    }
}
