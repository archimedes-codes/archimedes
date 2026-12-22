//! The Worker's host-tool requester (ADR 0102 / issue #183 F2): frames ONE tool
//! call over the protocol as [`Outbound::HostToolCall`] and parks until the
//! Supervisor answers with [`Inbound::HostToolResponse`].
//!
//! This carries **all four** of the mechanisms the deleted
//! `worker/task_store.rs` carried — not as a stylistic echo, but because every one
//! of them exists to close a hang or a leak this seam would otherwise reopen. ADR
//! 0092 mandated the first three for the task frame pair and ADR 0102 §2.5 restates
//! them for this one verbatim. F3 deleted that file, so this module is now the only
//! requester of the shape in the crate, and these four rules are the ONLY record of
//! it: a fifth rule nobody has to pay for is not the loss, a rule quietly dropped is.
//!
//! 1. **Register the oneshot BEFORE emitting the frame.** An `HostToolResponse` that
//!    arrives between "emit" and "insert" finds no entry, is (correctly) ignored, and
//!    the caller parks on a oneshot nobody can ever resolve. Emit-first is the order
//!    [`IpcDispatcher::dispatch`](crate::worker::dispatch::IpcDispatcher) uses and it
//!    survives there only because that flow has a second path to resolution; here it
//!    is a hang. Pinned by `register_happens_before_the_frame_is_emitted`.
//! 2. **Dropping the parked future removes the pending entry.** The park races the
//!    turn token, so a Stop drops this future mid-park — and a map entry whose
//!    `Sender` is gone stays for the life of the Worker: one leaked `oneshot::Sender`
//!    per cancelled host call per session. [`HostToolCleanup`] is the guard; pinned
//!    by `dropping_the_parked_call_removes_the_pending_entry` and
//!    `a_cancelled_turn_leaves_the_pending_map_empty`.
//! 3. **Race the TURN token** (`ctx.cancel`), not the session-teardown token. A
//!    Supervisor that never answers — e.g. an older peer whose decoder drops the
//!    frame — must cost a cancelled tool, not a hung turn. Pinned
//!    by `the_cancel_arm_returns_promptly_when_the_turn_token_fires`.
//! 4. **The pending map is keyed by the BARE `request_id`.** See
//!    [`PendingHostToolCalls`] for why the compound `"{session_id}/{request_id}"`
//!    shape that `permission_key` and `render_key` use would miss every answer here.
//!
//! # Where the TURN token is voted, and why that is this file's problem
//!
//! For the seven task verbs the token vote used to live in the executor ARM
//! (`task_tools::parked`), one level ABOVE the store. A host tool has no arm —
//! [`HostTool`](archimedes_codes_harness_coding::tools::exec::HostTool) IS the whole executor — so the vote
//! lives here, in [`call_host_tool`], reading [`ToolCtx::cancel`]. That is the field
//! `PermissionContext::to_tool_ctx` fills with the per-turn token, and it is exactly
//! why [`ToolExecutor::execute`](archimedes_codes_harness_coding::tools::exec::ToolExecutor) still takes a
//! `ctx`: an executor with no token cannot be stopped. The session token (the one
//! `Close` fires) would NOT do — a Stop does not set it, so a park that voted it
//! hangs on precisely the input a Stop is. The hang pin therefore holds TWO distinct
//! tokens and cancels only the turn one.
//!
//! # The ORIGIN address, and the hang it exists to prevent
//!
//! A Subagent's frames are delivered under the PARENT's session id: the manager's
//! pump re-keys them so the child's UI renders in the parent's scope. ADR 0117's rule
//! is that that id is a UI-scope key and **never a reply address**, so the frame
//! carries its own origin — the id of the Worker that emitted it, taken from
//! `StartEnv::session_id` at the construction site in `core.rs`. This is not
//! theoretical: the recorded 255m55s `get_artifact` stall was a reply sent at the
//! delivery id, which for a subagent is the PARENT's, so the child's oneshot was
//! never resolved. The origin goes on the FRAME only; the map stays keyed by the bare
//! id (rule 4).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tokio::sync::{mpsc, oneshot, Mutex as TokioMutex};

use crate::worker::protocol::Outbound;
use archimedes_codes_harness_coding::tools::exec::{
    host_entries, HostTool, HostToolTransport, ToolEntry, ToolExecutor,
};
use archimedes_codes_harness_coding::tools::types::{ContentBlock, ToolCtx, ToolResult};
use archimedes_codes_harness_core::provider_types::ToolSpec;

/// The Worker's parked host-tool calls: `request_id` → the oneshot to resolve.
///
/// Keyed by the BARE `request_id`, exactly like the deleted
/// `task_store::PendingTaskRequests` was, and for the
/// same three reasons: the map is per-Worker (one session per Worker), the id is a
/// fresh uuid v4 this file mints so the inserter and the handler agree on its spelling
/// without either one needing a session id, and the `Inbound::HostToolResponse` carries
/// ONLY that bare id — so a compound `"{session_id}/{request_id}"` key (the
/// `permission_key` / `render_key` shape) could not be built by the answering side and
/// would miss every call. A missed answer is a hang, not an error.
///
/// Pinned from both sides: `the_frame_names_the_worker_that_emitted_it_and_the_map_
/// stays_bare_keyed` (the insert side, with a non-`None` origin) and `core.rs`'s
/// `a_host_tool_response_resolves_by_the_bare_request_id` (the remove side, with
/// `WorkerCore::session_id` still `None` because no `Start` was handled).
///
/// It used to be one of TWO maps, kept separate from `pending_task_requests` because
/// the value types differed (`Result<ToolResult, String>` vs
/// `Result<Value, TaskStoreError>`). F3 deleted the task half, so this is the only
/// pending-tool map on `WorkerCore` — and the `host-` id prefix stays, because a
/// Worker log still has to say which family an id belongs to, and the prefix is what
/// `mint_request_id` exists to provide.
pub type PendingHostToolCalls =
    Arc<TokioMutex<HashMap<String, oneshot::Sender<Result<ToolResult, String>>>>>;

/// What a [`HostTool`] needs to actually speak: the origin to stamp on the frame, the
/// Worker's outbound channel, and the map its answer lands in.
///
/// A struct rather than three constructor arguments for the same reason
/// `SudoDeps` exists: the handle is built once per Worker in `default_build_loop` and
/// cloned onto every host entry, and a named bundle keeps the three from being
/// reordered at the one call site that has all of them. `Clone` is cheap — a `String`
/// bump, a sender clone and an `Arc` bump.
#[derive(Clone)]
pub struct HostToolChannel {
    /// (ADR 0117) The ORIGIN address stamped on every frame: the id of THIS Worker —
    /// the CHILD for a Subagent — so the Supervisor can address its answer back here
    /// instead of to the pump's parent-scoped delivery id. Frame freight ONLY: it is
    /// deliberately not part of the pending map's key ([`PendingHostToolCalls`]).
    ///
    /// `Option` for the same additive reason as the frame's field: `core.rs` passes
    /// `Some(env.session_id)` (the non-optional envelope value), and a channel built
    /// without one is an honest absence rather than an empty string.
    pub session_id: Option<String>,
    /// The Worker's outbound frame channel (the same sender every other `Ipc*` handle
    /// in `core.rs` holds).
    pub outbound: mpsc::UnboundedSender<Outbound>,
    /// The map the `Inbound::HostToolResponse` handler resolves. MUST be the SAME map
    /// the WorkerCore holds — a map built here would mean answers nobody receives,
    /// which is a hang and not an error.
    pub pending: PendingHostToolCalls,
}

impl HostToolChannel {
    pub fn new(
        session_id: Option<String>,
        outbound: mpsc::UnboundedSender<Outbound>,
        pending: PendingHostToolCalls,
    ) -> Self {
        Self {
            session_id,
            outbound,
            pending,
        }
    }
}

/// Mint a request id. The `host-` prefix is what makes one recognisable in a Worker
/// log and — since F3 deleted the `task-` family it was one of two — keeps a stale or
/// hand-inserted answer from resolving an entry of a family this build no longer has.
fn mint_request_id() -> String {
    format!("host-{}", uuid::Uuid::new_v4())
}

/// The host half of the composed registry: the SAME [`host_entries`] entries, with
/// each [`HostTool`]'s executor replaced by the WIRED one, so a call to the name
/// frames an `Outbound::HostToolCall` and parks.
///
/// # Why a sibling of `host_entries` and not a change to it
///
/// `host_entries(Vec<ToolSpec>) -> Vec<ToolEntry>` is F1's signature and the registry
/// module's documented composition seam; F2 is forbidden to change it. It also carries
/// a contract of its own, pinned by `tools/exec/tests/registry.rs::
/// host_entries_carry_their_specs_allowed_and_refuse_loudly` and by
/// `harness/loop/tests/codemode.rs::a_nested_call_reaches_a_host_entry`: an entry it
/// builds REFUSES LOUDLY, because it has no channel to speak on. So this function
/// CALLS `host_entries` and replaces only the `executor` field — the spec, the order
/// and the `ScriptAccess::Allowed` reach all keep ONE definition, in `host_entries`,
/// and a drift in any of them reddens F1's own pins as well as this module's census.
///
/// The engine composes `builtins() ++ host_entries_attached(env.host_tools, …)` in
/// `worker/core.rs::default_build_loop`. The desktop never injects an executor, only
/// the specs — a Worker is a second process of the same binary (ADR 0025), so it could
/// not receive one.
pub fn host_entries_attached(tools: Vec<ToolSpec>, channel: HostToolChannel) -> Vec<ToolEntry> {
    host_entries(tools)
        .into_iter()
        .map(|mut entry| {
            // The name rides the executor: one entry, one spec, one frame `tool`
            // value. `ToolCtx` has no notion of the call being made (it is the frozen
            // permission bundle the gate and the executor share), so this is the only
            // place a per-spec executor can learn its own name.
            let name = entry.name().to_string();
            entry.executor =
                Arc::new(HostTool::attached(name, channel.clone())) as Arc<dyn ToolExecutor>;
            entry
        })
        .collect()
}

/// Frame one host-tool call and park until the Supervisor answers.
///
/// THE body behind a wired [`HostTool`]. It lives here rather than inline in
/// `registry.rs` because this is where the pending map's owner lives, and the four
/// mechanisms (module doc) are all about that map. Every rule is pinned by a test in
/// this module that reddens when the rule is removed.
///
/// `ctx` is used for exactly one thing — `ctx.cancel`, the TURN token this park races —
/// and that single use is why the trait signature carries a `ToolCtx` at all.
impl HostToolTransport for HostToolChannel {
    fn call(
        &self,
        tool: String,
        cancel: tokio_util::sync::CancellationToken,
        params: serde_json::Value,
    ) -> Pin<Box<dyn Future<Output = ToolResult> + Send>> {
        call_host_tool_with_cancel(self.clone(), tool, cancel, params)
    }
}

pub fn call_host_tool(
    channel: HostToolChannel,
    tool: String,
    ctx: &ToolCtx,
    params: serde_json::Value,
) -> Pin<Box<dyn Future<Output = ToolResult> + Send>> {
    call_host_tool_with_cancel(channel, tool, ctx.cancel.clone(), params)
}

fn call_host_tool_with_cancel(
    channel: HostToolChannel,
    tool: String,
    turn: tokio_util::sync::CancellationToken,
    params: serde_json::Value,
) -> Pin<Box<dyn Future<Output = ToolResult> + Send>> {
    Box::pin(async move {
        let request_id = mint_request_id();
        let (tx, rx) = oneshot::channel();
        // (ADR 0092 rule 1) THE ORDER: register, THEN emit. A `HostToolResponse` that
        // races the emission must always find the entry — see the module doc for why
        // the reversed order (which `IpcDispatcher::dispatch` gets away with) hangs
        // here.
        //
        // The guard is constructed BEFORE the insert on purpose: if the future is
        // dropped between the lock being acquired and the insert landing, the key is
        // already tracked, so the guard removes either an entry or nothing (both
        // correct). Constructing it after the insert leaves a window whose drop leaks.
        let _cleanup = HostToolCleanup::new(&channel.pending, request_id.clone());
        channel.pending.lock().await.insert(request_id.clone(), tx);

        if channel
            .outbound
            .send(Outbound::HostToolCall {
                request_id: request_id.clone(),
                // (ADR 0117) The ORIGIN address. Frame freight only — the insert above
                // keyed the map by the bare `request_id`, and the handler resolves by
                // that bare id alone.
                session_id: channel.session_id.clone(),
                tool,
                params,
            })
            .is_err()
        {
            // The pipe is gone: nothing can EVER answer this call, so say so now
            // instead of parking on a oneshot whose only remaining writer is about to
            // be dropped. The guard removes the entry on the way out.
            return ToolResult::fail(
                "host tool: the worker outbound channel is closed, so no Supervisor \
                 can answer this call"
                    .to_string(),
                None,
            );
        }

        // (ADR 0092 rule 3) Park, racing the TURN token. This is the arm that keeps a
        // Stop from hanging: a Supervisor that never answers (e.g. an old peer that
        // routes the frame to `Unknown` and ignores it) leaves the turn cancellation
        // as the ONLY thing that ever settles this park.
        let answered = tokio::select! {
            biased;
            // The answer wins when it arrives, which is the normal path.
            rx = rx => rx,
            // The TURN token — NOT the session-teardown token. `dispatch_tool`'s
            // loop-internal arms race this same token, and `task_tools::parked` used
            // to vote it one level up for the seven task verbs; here there is no arm
            // and, since F3, no other family, so the vote is this line alone.
            _ = turn.cancelled() => return cancelled_tool_result(),
        };

        match answered {
            // The Supervisor answered. An `Err` half is prose by design (the frame
            // carries no machine-readable kind, because the crate has no idea what a
            // host tool is) — it becomes a FAILED tool result the model can read.
            Ok(Ok(result)) => result,
            Ok(Err(message)) => ToolResult::fail(message, None),
            // The SENDER was dropped without answering: the Worker is shutting down
            // mid-call. The handler always answers or removes, so this is teardown.
            Err(_) => ToolResult::fail(
                "host tool: the answer channel was dropped before an answer arrived \
                 (the Worker is shutting down)"
                    .to_string(),
                None,
            ),
        }
        // `_cleanup` drops HERE on the settled paths — the handler already removed the
        // entry when it resolved the oneshot, so the guard's removal is a no-op
        // (idempotent). On a cancelled path it drops when the caller drops this future,
        // and that removal is the one that matters.
    })
}

/// The cancelled tool result, in the harness's OWN sentence.
///
/// A local copy of `harness::loop::tools::cancelled_tool_result` rather than a reach
/// into it: that function is `pub(super)` inside `harness::loop`, so nothing outside
/// that module can name it, and widening it is a change to a module F3 is about to
/// reorganise. The TEXT is the contract — every cancelled tool in the crate reports
/// exactly `"cancelled"`, and the hang pin asserts it byte-for-byte so a drift here is
/// a red test and not a silently different sentence the model sees.
fn cancelled_tool_result() -> ToolResult {
    ToolResult {
        content: vec![ContentBlock::Text {
            text: "cancelled".to_string(),
        }],
        details: None,
        is_error: true,
    }
}

/// The Drop guard for one parked host-tool call (rule 2).
///
/// A copy of the deleted `task_store::TaskRequestCleanup`
/// with the map alias swapped, and it keeps that guard's one deliberate departure from
/// `SudoPromptCleanup`: the removal tries a synchronous `try_lock` FIRST and only
/// spawns when the lock is contended. The reason is what makes the leak test
/// trustworthy — a spawned removal is a task the test has to wait for, so "assert the
/// map is empty" would depend on the runtime having polled it, which is exactly the
/// kind of assertion that passes under load and flakes later. With the synchronous
/// fast path the entry is gone the instant the future is dropped.
///
/// Idempotent by construction: the `Inbound::HostToolResponse` handler removes the
/// entry when it resolves the oneshot, so on the success path this guard's later
/// removal finds nothing to do.
pub struct HostToolCleanup {
    pending: PendingHostToolCalls,
    /// `None` once taken (a `Drop` runs at most once, but this keeps the field
    /// obviously single-use and makes a double-drop trivially safe).
    key: Option<String>,
}

impl HostToolCleanup {
    pub fn new(pending: &PendingHostToolCalls, key: String) -> Self {
        Self {
            pending: pending.clone(),
            key: Some(key),
        }
    }
}

impl Drop for HostToolCleanup {
    fn drop(&mut self) {
        let Some(key) = std::mem::take(&mut self.key) else {
            return;
        };
        // Fast path: the lock is free (the normal case — the caller is parked on the
        // oneshot, not holding the map) → remove NOW, no scheduling involved.
        if let Ok(mut map) = self.pending.try_lock() {
            map.remove(&key);
            return;
        }
        // Contended: hand it to the runtime. A dropped runtime cannot run it, and the
        // entry then lives as long the Worker does — bounded, and strictly rarer than
        // the fast path.
        let pending = self.pending.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                pending.lock().await.remove(&key);
            });
        }
    }
}

#[cfg(test)]
#[path = "host_tools_tests.rs"]
mod tests;
