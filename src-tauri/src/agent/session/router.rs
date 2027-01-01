//! The Worker event router + the crash / stalled / pending-modal cluster
//! (ADR 0025) — a CHILD module of `session`, so it sees the parent's private
//! items (`SessionManager`'s `sessions` map and the `with_session` accessors,
//! the private `LiveWorkerSession` / `CloseKind`) with no visibility widening.

use serde_json::json;
use std::collections::HashSet;

use crate::agent::crashlog::find_crash_log_for_pid;
use crate::agent::events::RpcEvent;
use crate::agent::normalize::now_ms;
use crate::agent::worker::client::WorkerInboundEvent;

use super::{CloseKind, ClosedReason, SessionManager, StalledInfo, StopReason, TurnDisposition};

impl SessionManager {
    // ── The Worker event router (ADR 0025 Task 4) ──────────────────────────
    // The `WorkerManager`'s `on_event` callback (wired in `lib.rs` with the
    // `OnceLock` late-wire). The reviewer-corrected routing: the UI's contract
    // is the `SinkFrame`s (re-emitted verbatim); the store frames drive
    // persistence only; the raw `RpcEvent` stream drives internal bookkeeping
    // only (settle detection + the `pending_turn` resolution — NEVER the UI, to
    // avoid double-delivering the `session-update` frames); the
    // `PermissionRequest` / `InteractiveRequest` frames are re-emitted with the
    // payload UNCHANGED (the frontend contract preserved by construction).
    pub fn route_event(&self, session_id: &str, is_subagent: bool, evt: WorkerInboundEvent) {
        match evt {
            WorkerInboundEvent::Store(frame) => {
                // Persistence ONLY (not the UI — the `TranscriptPersister` applies
                // the store frame to SQLite, the sole writer).
                if let Some(p) = self.persister.get() {
                    p.apply(is_subagent, &frame);
                }
                // AFTER `p.apply`, because the child's row is created INSIDE the
                // crate (`persist.rs:279` `ensure_session_row`) and `SessionInfo`
                // is the crate's type — the parent cannot travel with the row, so
                // it is stamped on afterwards. OUTSIDE the `if let` above on
                // purpose: the two writes are independent, and with no persister
                // there is no `Db` either (`attach_db` sets both), so this is a
                // no-op there. `frame` is still borrowed, not moved — `p.apply`
                // takes `&StoreFrame` (`persist.rs:117`).
                self.link_subagent_parent(session_id, is_subagent, Self::frame_child_id(&frame));
            }
            WorkerInboundEvent::SinkFrame { event, payload } => {
                // The interactive-persistence gate, narrowed PER EVENT (issue
                // #105). `!is_subagent` stays for `todos_update` /
                // `todos_clear`: the todo panel is a MAIN-session surface, so
                // a child's todo frames must never reach the DB (pinned by
                // `sink_frame_interactive_event_todos_update_persists_for_main_not_subagent`).
                // `cost_update` is the one exception — a child's spend is its
                // OWN money and must land on the child's row, or the child's
                // stored figure disagrees with its own card. The discriminator
                // is the payload's inner `event` field, in scope here.
                if event == "interactive-event" {
                    let inner = payload.get("event").and_then(|v| v.as_str());
                    if !is_subagent || inner == Some("cost_update") {
                        // WHICH row owns the money. A subagent's frames are
                        // delivered under the PARENT's delivery id (the pump
                        // re-targets them so the child's UI lives in the
                        // parent's scope — `pump.rs`'s `delivery_id`), but the
                        // ROW belongs to the CHILD. This is the same
                        // distinction `TranscriptPersister::apply` documents
                        // for `StoreFrame`s, and it is load-bearing here:
                        // writing a child's own `cost_update` to the delivery
                        // id would put the child's TOTAL on the PARENT's row,
                        // and since the write is a SNAPSHOT that OVERWRITES it
                        // would replace the parent's own figure with the child's
                        // — the parent reporting a child's spend as its own. The
                        // payload's `sessionId` is the emitting loop's own id
                        // (pinned loop-side by
                        // `a_priced_call_emits_one_cost_update_frame_carrying_that_calls_cost`),
                        // so it is the child id for a child frame. The parent's
                        // own frames — including the one `fold_child_cost` emits
                        // when a child returns — arrive with `is_subagent: false`
                        // under the parent's id and so take the `else` branch:
                        // the parent's row, written by ONE producer.
                        //
                        // Inert for `todos_*`: a subagent's todo frames never
                        // reach this branch at all.
                        let target = if is_subagent {
                            payload
                                .get("sessionId")
                                .and_then(|v| v.as_str())
                                // ⚠ This fallback is DELIBERATELY UNREACHABLE:
                                // the loop always stamps its own id on the frame
                                // (pinned loop-side by
                                // `a_priced_call_emits_one_cost_update_frame_carrying_that_calls_cost`),
                                // so a child frame never arrives WITHOUT
                                // `sessionId`. Do not read it as a safe default —
                                // it writes the child's money to the PARENT's row,
                                // which is precisely the double-count the branch
                                // above exists to prevent. If the loop ever stops
                                // stamping, this must SKIP the write (a frame with
                                // no owner is unpersistable), NOT fall back.
                                .unwrap_or(session_id)
                        } else {
                            session_id
                        };
                        if let Some(p) = self.persister.get() {
                            p.apply_interactive_event(target, is_subagent, &payload);
                            // (#155, Task 3) Flush the row this frame just
                            // wrote. THREE reasons this is a flush point when the
                            // `Store` arm above deliberately is not:
                            //
                            // * `cost_update` / `todos_update` arrive a few times
                            //   per TURN, not ~60/sec — flushing here costs a
                            //   handful of commits per turn, so it does not
                            //   re-create the pressure the batching removes.
                            // * The stored figure is READ BACK on paths that do
                            //   not go through this decorator: `list_sessions`
                            //   after a close, and `resume_session` seeding
                            //   `StartEnv.cost_usd`. A buffered cost would make a
                            //   closed session's row disagree with the card the
                            //   user just watched — the exact contract
                            //   `a_stored_cost_survives_a_close_and_a_list` pins.
                            // * `target`, NOT `session_id`: a child's frames are
                            //   delivered under the PARENT's delivery id, so
                            //   flushing `session_id` here would drain the
                            //   parent's buffer and leave the child's money
                            //   sitting there. `target` is the row that was just
                            //   written — the same distinction the block above
                            //   exists to make.
                            self.flush_batched(target, "after apply_interactive_event");
                            // The OTHER arm that creates a child's row:
                            // `apply_interactive_event` calls `ensure_session_row`
                            // itself (`persist.rs:239`), and a child's first priced
                            // call can arrive before any of its `StoreFrame`s.
                            // `target` is the row that was just written — the
                            // CHILD's — so it is the child id this branch already
                            // computed. For a main frame `target == session_id` and
                            // the guard skips.
                            self.link_subagent_parent(session_id, is_subagent, target);
                        }
                    }
                }
                // The ENTIRE UI contract — re-emitted VERBATIM (the same event name +
                // payload; the frontend is unchanged).
                if let Some(sink) = self.sink.get() {
                    sink.emit(&event, payload);
                }
            }
            WorkerInboundEvent::Event(e) => {
                // (issues #190 + #193) STASH THE DISPOSITION before anything can
                // settle. The engine emits `turn_truncated` / `turn_capped`
                // BEFORE `turn_end` / `agent_settled` on the SAME pipe (both
                // frames' contract), so this arm always runs before the
                // `resolve_turn` below reads the slot. MAIN sessions only, for
                // exactly the reason the `agent_settled` arm documents: a child's
                // frames arrive under the PARENT's delivery id, and a child's
                // cut-off reply must not mark the parent's turn truncated.
                // Neither turn is a success — `resolve_turn` maps `Truncated` to
                // `StopReason::MaxTokens` and `Capped` to
                // `StopReason::MaxTurnRequests` (ADR 0108).
                //
                // A `turn_capped` on the SAME turn as a `turn_truncated` is
                // IMPOSSIBLE by construction, so the last-writer-wins below is
                // not a real hazard: the cap fires at the TOP of a loop iteration
                // — before any provider stream is opened — while the truncation
                // is a fact ABOUT a stream that ran and hit the output cap. A
                // turn that never opened a stream cannot have been cut off in
                // one, and a turn whose stream ended `length` settles on that
                // stream and never reaches the next iteration's bound check. If
                // that ever changed, `Truncated` would WIN: it is the more
                // specific provider fact (it names what the provider did), and
                // the identical-refusal run firing afterwards would be describing
                // a turn we already know the reason for. Implementing that
                // preference needs a compare, not an assign — so it stays a
                // documented impossibility rather than a branch no event sequence can reach.
                if !is_subagent {
                    let stashed = match e {
                        RpcEvent::turn_truncated => Some(TurnDisposition::Truncated),
                        RpcEvent::turn_capped => Some(TurnDisposition::Capped),
                        RpcEvent::turn_failed => Some(TurnDisposition::Failed),
                        _ => None,
                    };
                    if let Some(disposition) = stashed {
                        // UNSEQUENCED against the forced clear (issue #190, round-2
                        // finding): this SET and `resolve_turn_forced`'s clear run
                        // on DIFFERENT tasks (this pump vs the crash-watch) with no
                        // ordering between them, so a dying Worker's posthumous
                        // disposition frame can arrive AFTER the crash cleared the
                        // slot — the slot goes back to `Some(_)`, the row stays live,
                        // and the NEXT turn's claim→clear window inherits a stale
                        // `MaxTokens` / `MaxTurnRequests`. Before the forced clear
                        // existed this direction of the race could not happen. The
                        // consequence is BOUNDED and wrong-direction only — one dead
                        // Worker, one turn, an over-reported disposition — and it
                        // cannot chain, because every turn-start clears the slot. The
                        // real fix sequences this stash and that clear through ONE
                        // lock; that is a separate change, not this one. A reviewer's
                        // suggested `!stalled` gate was REJECTED on evidence:
                        // `stalled` is written only by `handle_crash` and NEVER
                        // removed (ADR 0025; pinned by
                        // `a_stalled_row_is_frozen_until_the_next_crash`), while a
                        // resumed session re-uses the SAME id with a fresh live
                        // Worker — gating here would silently drop a legitimate
                        // truncation on a session that has every right to hit the
                        // output cap again, reintroducing the silent `EndTurn` this
                        // slot exists to eliminate.
                        //
                        // Clone the `Arc` OUT under the `sessions` lock and lock it
                        // AFTER the lock is released — the `cancel_requested`
                        // discipline, and a poisoned lock is RECOVERED (the registry
                        // guards independent per-key rows).
                        let slot = self
                            .with_session(session_id, |s| {
                                s.live.as_ref().map(|live| live.disposition.clone())
                            })
                            .flatten();
                        if let Some(slot) = slot {
                            *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(disposition);
                        }
                    }
                }
                // Internal bookkeeping ONLY (NOT the `TauriSink` — forwarding would
                // DOUBLE-DELIVER every `session-update` the loop emits both as an
                // `RpcEvent` and as a `session-update` `SinkFrame`): the
                // `agent_settled` settle detection (the session's "busy" state) + the
                // `pending_turn` resolution. MAIN sessions only: a child subagent's
                // `agent_settled` arrives under the parent's delivery id with
                // `is_subagent: true` and must NEVER settle the parent turn early.
                if !is_subagent && matches!(e, RpcEvent::agent_settled) {
                    // (#155, Task 3) THE TURN-BOUNDARY FLUSH — and it must run
                    // BEFORE `resolve_turn`, which is the load-bearing detail.
                    // `resolve_turn` completes the `send_prompt` oneshot, and a
                    // test (or a user's next command) that reads the transcript
                    // after `send_prompt` returns is therefore reading AFTER this
                    // point and not before it. Flush after the resolve and the
                    // read can land inside the window, which is the failure mode
                    // the plan warns about: a test that passes because the write
                    // was deferred, and a UI that shows a transcript the disk has
                    // not got yet.
                    //
                    // Why the settle and not every frame: "everything the app was
                    // told about this turn is on disk" is the contract a reader
                    // can actually rely on, it fires once per turn (not ~60/sec),
                    // and it is the point after which nothing about the turn can
                    // change the buffered rows.
                    self.flush_batched(session_id, "agent_settled");
                    self.resolve_turn(session_id);
                }
                // Session naming: `agent_end` is the turn's last frame
                // (`agent_settled` is the settle signal the turn resolver
                // waits on). MAIN sessions only — a subagent's transcript is
                // hidden (`is_subagent` rows are filtered out of
                // `list_sessions`). The hook guards and spawns: the model
                // call never blocks this router.
                if !is_subagent && matches!(e, RpcEvent::agent_end { .. }) {
                    self.maybe_name_session(session_id);
                }
            }
            WorkerInboundEvent::PermissionRequest { id, payload } => {
                // Re-emit as the `permission-request` Tauri event with the payload
                // UNCHANGED (the frontend contract preserved by construction —
                // `PermissionPrompt.tsx` / `store/permissions.ts` consume the
                // payload's `requestId` / `toolTitle` / `options` verbatim).
                if let Some(sink) = self.sink.get() {
                    sink.emit("permission-request", payload);
                }
                self.track_modal(session_id, &id);
            }
            WorkerInboundEvent::InteractiveRequest { id, payload } => {
                // Re-emit as the `interactive-request` Tauri event with the payload
                // UNCHANGED (same reasoning — `store/interactive.ts` consumes
                // `method` + `params`).
                if let Some(sink) = self.sink.get() {
                    sink.emit("interactive-request", payload);
                }
                self.track_modal(session_id, &id);
            }
            WorkerInboundEvent::FetchRenderRequest { id, payload } => {
                // Internal machine call (ADR 0058 Task 7): do NOT call track_modal!
                let session_id = payload
                    .get("sessionId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(session_id)
                    .to_string();
                let wm = self.worker_manager.get().cloned();
                let app = self.app_handle.get().cloned();
                tokio::spawn(async move {
                    let reply_value = match app {
                        Some(app_handle) => {
                            let req = crate::agent::web::render::RenderRequest {
                                session_id: session_id.clone(),
                                request_id: id.clone(),
                                url: payload
                                    .get("url")
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or_default()
                                    .to_string(),
                                timeout_ms: payload
                                    .get("timeoutMs")
                                    .and_then(serde_json::Value::as_u64)
                                    .unwrap_or(30_000),
                            };
                            let reply = crate::agent::web::render::render(&app_handle, req).await;
                            if let Some(err) = reply.error {
                                json!({ "error": err })
                            } else {
                                json!({
                                    "html": reply.html.unwrap_or_default(),
                                    "status": reply.status,
                                    "finalUrl": reply.final_url.unwrap_or_default(),
                                })
                            }
                        }
                        None => {
                            json!({ "error": "Supervisor AppHandle not available" })
                        }
                    };
                    if let Some(wm) = wm {
                        if let Some(handle) = wm.handle_for(&session_id) {
                            let _ = handle.send_fetch_render_response(&id, &reply_value);
                        }
                    }
                });
            }
            WorkerInboundEvent::HostToolCall {
                request_id,
                session_id: origin_id,
                tool,
                params,
            } => {
                self.dispatch_host_tool_call(
                    session_id,
                    is_subagent,
                    request_id,
                    origin_id,
                    tool,
                    params,
                );
            }
            WorkerInboundEvent::Exited(code) => {
                // (#155, Task 3) The LAST frame this session will ever produce.
                // Drain it before anything else in this arm — the teardown below
                // removes the session's registry row, and `RunEvent::Exit`'s
                // whole-buffer flush is then the only thing left between these
                // rows and the disk. Flushing here costs one commit per session
                // per lifetime.
                //
                // THIS LINE ALSO DRAINS A CHILD'S BUFFER — but under which KEY is
                // a RACE in the crate, and it is worth naming rather than
                // guessing, because it decides whether a child's last display
                // rows wait for this line or for the interval. `finish_subagent`
                // calls `reap_worker(handle).await` and only THEN does
                // `drives.remove(child_id)` (`subagent_flow.rs:1681` then `:1688`), while
                // the child's `Exited` reaches the pump as soon as the process is
                // gone — so the pump's `drives` lookup either still HITS (the
                // delivery id is the PARENT's, `pump.rs:81-90`) or already MISSES
                // (the fallback is the CHILD's own id). Both are possible.
                //
                // That is acceptable here, and the reason is worth keeping:
                // NOTHING a test or the UI asserts about a child's row waits on
                // it. The child's `native_messages` are pass-through (written
                // immediately), its `cost_update` flushes with its own frame, and
                // its `ensure_session_row` is immediate — so the ephemeral row,
                // the transcript and the money are all on disk before
                // `subagent-closed` fires. What a race over the key can delay is
                // the child's buffered DISPLAY rows, and the bound on that is the
                // interval, or the next whole-buffer flush. `RunEvent::Exit`'s
                // `flush()` takes the WHOLE map precisely because it never has to
                // know which key a row is under.
                self.flush_batched(session_id, "Exited");
                // EXPECTED (a `detach` / `reap_all` was in flight) → the
                // `session-closed` cleanup. UNEXPECTED (a crash — the `WorkerManager`
                // fired `on_crash`) → `is_exit_expected` is `false` → no-op (the
                // `on_crash` path handles the stalled marking + the same cleanup).
                // MAIN sessions only: a child subagent's exit is managed by the
                // drive task and must never close the parent session.
                if !is_subagent {
                    if let Some(wm) = self.worker_manager.get() {
                        if wm.is_exit_expected(session_id) {
                            self.on_session_exited_expected(session_id);
                        }
                    }
                }
                let _ = code;
            }
            WorkerInboundEvent::Ready { .. }
            | WorkerInboundEvent::WorkerError { .. }
            | WorkerInboundEvent::SubagentDispatch(_)
            | WorkerInboundEvent::SubagentCancel { .. } => {
                // The `WorkerManager`'s pump owns these: the `SubagentDispatch`
                // (the Supervisor-side `dispatch_subagent` flow) and the
                // `SubagentCancel` (a parent turn abort → `cancel_drive` — the
                // frame arrives on the PARENT's pump, which holds the `drives`
                // map). The `Ready` / `WorkerError` frames are bookkeeping.
                // Nothing UI-facing to do here.
            }
        }
    }

    /// The `WorkerManager`'s `on_crash` callback (the UNEXPECTED `Exited` — a Worker
    /// crash): mark the session STALLED (the `stalled` slice of the session's
    /// `SessionState` row + the `session-stalled` event + the `stalled_info`
    /// query), perform the pending-modal
    /// cleanup (the `interactive-request-close` frames — a crashed session's open
    /// permission / interactive modals are dismissed, no stuck modal alongside the
    /// banner), resolve the in-flight `send_prompt` (the crash outcome — the
    /// composer unlocks; it never stays locked forever), and drop the session's
    /// NAMING slice (a resumed session re-uses the same id — see the site).
    ///
    /// `pid` is the DEAD child's pid (the handle's, captured at spawn); `None`
    /// when the Supervisor never saw one. It selects the crash log — see
    /// `find_crash_log_for_pid` (private; the banner's link is `None` when the
    /// pid names no log).
    pub fn handle_crash(&self, session_id: &str, code: Option<i32>, pid: Option<u32>) {
        let at = now_ms();
        // The crash log for THIS Worker, resolved ONCE and then frozen. A
        // second lookup for the emit below is what let the pushed
        // `session-stalled` event and the pulled `stalled_info` name
        // different files for ONE crash — a second Worker crashing in between
        // moved the banner's link out from under the registry.
        let crash_log = self
            .crash_log_dir
            .get()
            .and_then(|d| find_crash_log_for_pid(d, pid));
        // Mark the session STALLED (the row's `stalled` slice — the frontend
        // reads it via `stalled_info` + the `session-stalled` event) and drop
        // the NAMING slice in the same lock acquisition. The other two slices
        // are LEFT ALONE — that is today's crash-path shape, and it is a
        // contract, not an oversight:
        //
        // - `naming` goes because a crashed-then-resumed session re-uses the
        //   SAME id, so a stale `in_flight` would block naming for ever and a
        //   stale `fails == MAX_FAILURES` would silently kill it;
        // - `live` / `config_state` stay, so a stalled session still passes the
        //   `close_session` / `cancel_session` `live` guards (the frontend's
        //   `store/sessions.ts` documents exactly that: a crash "removes no
        //   `live` entry", so Stop answers `Ok(())` instead of erroring, and the
        //   row stays resumable). Blanking them here would turn those `Ok`s into
        //   `UnknownSession` errors — a behaviour change this merge forbids
        //   ("Repairing that row's liveness bookkeeping is its own decision, not
        //   a tidy-up to fold in here").
        //
        // A crash for an id that was never started CREATES the row holding ONLY
        // the `stalled` slice (the same thing the standalone `stalled` map did
        // today) — which is why the write goes through the entry-or-default
        // helper rather than a `get_mut`.
        self.with_session_entry(session_id, |row| {
            row.stalled = Some(StalledInfo {
                at,
                crash_log: crash_log.clone(),
            });
            row.naming = None;
        });
        // The pending-modal cleanup (the `interactive-request-close` frames — the
        // unanswered-request-id diff: a crashed session's open permission / interactive
        // modals are dismissed, no stuck modal alongside the banner).
        self.cleanup_pending_modals(session_id);
        // Resolve the in-flight `send_prompt` (the crash outcome — the turn is
        // incomplete; `Cancelled` unlocks the composer. The `StopReason` has no error
        // variant — the `session-stalled` event is the frontend's crash signal).
        self.resolve_turn_forced(session_id, StopReason::Cancelled);
        // Emit the `session-stalled` event (the frontend's banner — the `StalledInfo`
        // shape: `at` + `crash_log`). The path is the one the registry just froze —
        // NEVER a second glob (that is what let the push and the pull disagree).
        if let Some(sink) = self.sink.get() {
            sink.emit(
                "session-stalled",
                json!({
                    "sessionId": session_id,
                    "at": at,
                    "crashLog": crash_log,
                }),
            );
        }
        let _ = code;
    }

    /// The `stalled_info` query (the frontend's banner query — the `SessionManager`
    /// exposes it; the `get_stalled_info` command wraps it). The row's `stalled`
    /// slice CLONED out under the one lock, released before this returns.
    pub fn stalled_info(&self, session_id: &str) -> Option<StalledInfo> {
        self.with_session(session_id, |s| s.stalled.clone())
            .flatten()
    }

    /// Resolve the session's in-flight turn (the `pending_turn` oneshot) on an
    /// `agent_settled` (the `cancel_requested` flag maps the settle to `Cancelled`,
    /// the `disposition` slot to `MaxTokens` / `MaxTurnRequests`, else `EndTurn` —
    /// the existing settle semantics plus the issue #190 / #193 dispositions). A
    /// no-op when no turn is in flight (the slot is empty) or the session is gone.
    ///
    /// This is an exhaustive `match` and that is the point. It used to be
    /// `if cancelled / else if was_truncated / else`, which is a chain that
    /// silently drops a disposition it has no arm for: a fifth one would resolve
    /// as `EndTurn` — the composer unlocks, no footer line appears, and
    /// `attention.ts` announces a turn that never finished as "finished — waiting
    /// for you". That is precisely the silent-success bug #190 and #193 each
    /// shipped, and a chain cannot be warned about. Matching on
    /// `Option<TurnDisposition>` turns the next one into an `E0004` here.
    fn resolve_turn(&self, session_id: &str) {
        // Copy out the three SHARED `Arc` slots (the `Arc`s are cloned, not the
        // slot contents — resolving through the clone resolves the session's
        // real slot) and act OUTSIDE the `sessions` lock, exactly as the
        // borrowed `live` reference did under the old map lock.
        let slots = self
            .with_session(session_id, |s| {
                s.live.as_ref().map(|live| {
                    (
                        live.cancel_requested.clone(),
                        live.disposition.clone(),
                        live.pending_turn.clone(),
                    )
                })
            })
            .flatten();
        let Some((cancel_requested, disposition, pending_turn)) = slots else {
            return;
        };
        let cancelled = *cancel_requested.lock().unwrap_or_else(|p| p.into_inner());
        // (issues #190 + #193) `Cancelled` > the engine's disposition > `EndTurn`.
        // Both guards drop at their semicolons BEFORE `pending_turn` is locked.
        let stashed = *disposition.lock().unwrap_or_else(|p| p.into_inner());
        let reason = match (cancelled, stashed) {
            (true, _) => StopReason::Cancelled,
            (false, Some(TurnDisposition::Truncated)) => StopReason::MaxTokens,
            (false, Some(TurnDisposition::Capped)) => StopReason::MaxTurnRequests,
            (false, Some(TurnDisposition::Failed)) => StopReason::Error,
            (false, None) => StopReason::EndTurn,
        };
        let mut pending_guard = pending_turn.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(tx) = pending_guard.take() {
            let _ = tx.send(reason);
        }
    }

    /// Resolve the session's in-flight turn with a FORCED reason (the `Exited`
    /// / crash path — the turn is over regardless of the `cancel_requested` flag;
    /// a mid-turn death / a close must not tell `send_prompt` "turn ended normally").
    fn resolve_turn_forced(&self, session_id: &str, reason: StopReason) {
        let slots = self
            .with_session(session_id, |s| {
                s.live
                    .as_ref()
                    .map(|live| (live.pending_turn.clone(), live.disposition.clone()))
            })
            .flatten();
        if let Some((pending_turn, disposition)) = slots {
            let mut pending_guard = pending_turn.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(tx) = pending_guard.take() {
                let _ = tx.send(reason);
            }
            drop(pending_guard);
            // (issues #190 + #193) Retire the disposition with the turn it
            // describes. `resolve_turn` is the slot's only consumer and
            // `send_prompt` its only clearer, so a turn that ends WITHOUT a
            // settle strands it — and a settle really can go missing: the
            // per-Worker transport is a 256-slot `tokio::sync::broadcast` whose
            // `Lagged` arm logs and `continue`s (`worker/client.rs`), silently
            // dropping frames. This path already ends the turn regardless of
            // `cancel_requested`, so the disposition must not outlive it either:
            // the next `send_prompt` clears it only AFTER claiming
            // `pending_turn`, so a late settle arriving in that window would
            // resolve the NEW turn with THIS turn's `MaxTokens` /
            // `MaxTurnRequests`. Clearing it here closes that window on the
            // shapes this helper actually runs on — the crash and the close. The
            // third no-settle shape (a settle dropped off a LIVING Worker's
            // broadcast) never reaches this path, so it stays open; see the note
            // in `send_prompt_with_images`.
            //
            // The WHOLE slot goes to `None`, not one variant: this clear is
            // about the turn ending, not about which disposition was stashed, so
            // it must not grow a match that has to be revisited for every new
            // variant (the same exhaustiveness reasoning that made `resolve_turn`
            // a `match` — but inverted: here a missed arm would be a silent
            // strand, and an unconditional clear cannot have one).
            //
            // `cancel_requested` is deliberately LEFT ALONE: `close_session`
            // sets it BEFORE forcing `Cancelled` and its docblock documents that
            // pairing as the close-reason contract. Clearing it here is provably
            // harmless for THIS call (the forced reason ignores the flag, and the
            // next `send_prompt` resets it), but the flag's contract belongs to
            // `close_session`, not to every caller of this helper — this clear is
            // about removing a stranded disposition, not auditing a different
            // flag's contract.
            *disposition.lock().unwrap_or_else(|p| p.into_inner()) = None;
        }
    }

    /// The EXPECTED `Exited` handling (a `detach` / `reap_all` was in flight — the
    /// `close_session` / `reap_all` path): emit `session-closed` (the `ClosedReason`
    /// payload — the `close_kind`: `User` for a `close_session`, `AgentExited` for a
    /// clean self-exit), resolve the in-flight `pending_turn` → `Cancelled`, perform
    /// the pending-modal cleanup (the `interactive-request-close` frames), and remove
    /// the live-session bookkeeping.
    ///
    /// `pub(crate)`: the ONE close / clean-self-exit teardown — `close_session`
    /// only marks the close kind and `detach`s, reaching this site through the
    /// Worker's EXPECTED `Exited` — so it is also what a test asserts the
    /// per-session cleanup against.
    pub(crate) fn on_session_exited_expected(&self, session_id: &str) {
        // The `ClosedReason` mapping (the current `session.rs:876` shape): a
        // `close_session` (`CloseKind::User`) → `User`; a clean self-exit
        // (`None` — the Worker exited on its own) → `AgentExited`. Read OUTSIDE
        // the lock below (the `close_kind` `Arc` is copied out under it), so the
        // idempotent early-return for a session with no `live` slice stays
        // exactly where the old `live`-map `get` put it.
        let reason = self
            .with_session(session_id, |s| {
                s.live.as_ref().map(|live| {
                    let kind_guard = live.close_kind.lock().unwrap_or_else(|p| p.into_inner());
                    match *kind_guard {
                        Some(CloseKind::User) => ClosedReason::User,
                        None => ClosedReason::AgentExited,
                    }
                })
            })
            .flatten();
        let Some(reason) = reason else {
            return; // the session is already gone (idempotent).
        };
        // Resolve the in-flight `pending_turn` → `Cancelled` (a close / a clean self-
        // exit kills the turn — the composer unlocks; it never stays locked forever).
        self.resolve_turn_forced(session_id, StopReason::Cancelled);
        // The pending-modal cleanup (the `interactive-request-close` frames — the
        // unanswered-request-id diff: a session ending with an open prompt must NOT
        // leave a stuck modal).
        self.cleanup_pending_modals(session_id);
        // Remove the session's per-session state (`live` / `config_state` /
        // `naming` — a stalled-less row is removed wholesale; the `stalled` slice
        // is deliberately NEVER removed: ADR 0025 makes it the crash-attribution
        // source — the pushed `session-stalled` event and the pulled `stalled_info`
        // both read it, and the frontend banner may still be reading it).
        //
        // This is the ONE place the merge could have erased that attribution, and
        // the prohibition is pinned: a crash marks the session stalled and the
        // user then closes it, so the `detach` removes the `workers` entry first
        // and this teardown runs on a row that HOLDS a `stalled` slice. A
        // blanket "remove the row" here would delete the crash record mid-read,
        // so the stalled-bearing case clears the three slices IN PLACE and leaves
        // the row (grow-only, bounded by DISTINCT crashed sessions); a
        // stalled-less row goes wholesale — for a plain close the two shapes are
        // indistinguishable, and dropping the row keeps the map from holding
        // state for a session that is over.
        //
        // The naming semantics the deleted per-field comment used to explain are
        // preserved by this: an in-flight title request of a closing session
        // finds NO naming slice afterwards (`InFlightClaim::drop`,
        // `note_failure` and `note_success` all treat "missing → do not
        // re-create"), so nothing is resurrected for a session that is over.
        // The two lock acquisitions below are SEQUENTIAL (no guard is held into
        // the second call — the merge's lock discipline), and the invariant
        // survives either interleaving with a concurrent crash: if a crash
        // writes `stalled` BEFORE the read, this clears in place; if it writes
        // AFTER the read and this removes the row, the crash's own write goes
        // through the entry-or-default helper and re-creates the row holding its
        // `stalled` — so the attribution is never the loser.
        let stalled_row = self
            .with_session(session_id, |s| s.stalled.is_some())
            .unwrap_or(false);
        if stalled_row {
            self.with_session_mut(session_id, |row| {
                row.live = None;
                row.config_state = None;
                row.naming = None;
                row.enabled_tools = None;
                row.directory = None; // LIVE state, not resume persistence
            });
        } else {
            self.remove_session(session_id);
        }
        // Emit the `session-closed` event (the `ClosedReason` payload — the frontend's
        // close handling).
        if let Some(sink) = self.sink.get() {
            sink.emit(
                "session-closed",
                json!({
                    "sessionId": session_id,
                    "reason": reason.as_str(),
                }),
            );
        }
    }

    /// The pending-modal cleanup (the round-3 fix — the Worker's pending maps die with
    /// it, so the Supervisor tracks the cleanup state itself: per session, the
    /// `PermissionRequest` / `InteractiveRequest` frames it relayed MINUS the
    /// `*Response`s it sent = the UNANSWERED request ids — the Supervisor sees both
    /// halves of every round-trip, so the diff is exact). Emits the same
    /// `interactive-request-close` frames the in-process teardown emits for unanswered
    /// prompts (keyed by the unanswered ids; a session ending with an open
    /// permission / interactive prompt must NOT leave a stuck modal).
    fn cleanup_pending_modals(&self, session_id: &str) {
        let unanswered = self
            .with_session(session_id, |s| {
                s.live.as_ref().map(|live| {
                    live.pending_modal_ids
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .clone()
                })
            })
            .flatten();
        let Some(unanswered) = unanswered else {
            return;
        };
        if unanswered.is_empty() {
            return;
        }
        // The EMIT runs OUTSIDE the `sessions` lock (the sink is a re-emitting
        // `TauriSink` — an emit must never re-enter these maps under a guard).
        let Some(sink) = self.sink.get() else {
            return;
        };
        for request_id in unanswered {
            sink.emit(
                "interactive-request-close",
                json!({
                    "sessionId": session_id,
                    "requestId": request_id,
                }),
            );
        }
    }

    /// Track a relayed `PermissionRequest` / `InteractiveRequest` frame (the
    /// `pending_modal_ids` set — the pending-modal cleanup's source). The `id` is the
    /// request's `requestId` (the payload's key — the `interactive-request-close`
    /// frame's `requestId` field).
    ///
    /// A SUBAGENT's gates are NOT closed here: this set is reached only through
    /// `on_session_exited_expected` → `cleanup_pending_modals`, which a child's
    /// `Exited` never reaches (the arm is gated `!is_subagent`) and which returns
    /// without a `live` entry that a child never has. A torn-down child closes
    /// its OWN cards from `finish_subagent` (`worker/manager.rs`, ADR 0055).
    fn track_modal(&self, session_id: &str, id: &str) {
        self.with_session_mut(session_id, |row| {
            if let Some(live) = row.live.as_mut() {
                let mut ids_guard = live
                    .pending_modal_ids
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                ids_guard.insert(id.to_string());
            }
        });
    }
    // ── (Fulcrum T3) The `config-update` push (live-reload) ────────────────

    /// Push the three live-reload desktop-config fields to every LIVE Worker
    /// (Fulcrum T3) — the frame that REPLACED the Worker's per-turn
    /// `settings.json` read, so "edit Settings, it applies at the next prompt,
    /// no restart" survives the removal of that read.
    ///
    /// Called from `commands::settings::save_settings` after the file is
    /// written: the Supervisor is the only process that reads desktop config,
    /// and it hands the result down. Without this trigger the frame exists but
    /// nothing sends it, and a green suite would claim live-reload works.
    ///
    /// All THREE fields go on every push (the caller just saved the whole
    /// `Settings`, so all three are fresh). `None` would mean "leave it alone"
    /// — used by a partial push, which the frame supports for an older
    /// Supervisor; here there is no such caller, and sending all three is what
    /// keeps the Workers' packaged state equal to the file that was just saved.
    ///
    /// Best-effort per session, the `refresh_live_models` discipline verbatim:
    /// a dead / mid-teardown Worker is SKIPPED, never an error — the save
    /// already succeeded and must not be reported as failed because one
    /// session is going away. The `sessions` lock is collected BEFORE any send
    /// so it is never held across an `await` / a pipe write.
    ///
    /// On a DELIVERED frame the registry's STORED env is mirrored too
    /// (`mirror_stored_desktop_config`) — that copy is what each child's
    /// packaged five are read from, so the push reaches subagents dispatched
    /// after this point (ADR 0023's next-dispatch property). A failed send
    /// mirrors NOTHING: the loop never applied it, and a child must not inherit
    /// a policy its parent is not running (finding 12's rule).
    ///
    /// `providers` / `mcp_servers` are deliberately NOT pushed — the recorded
    /// residual hole (both stay session-construction snapshots).
    ///
    /// Returns the number of Workers the frame was DELIVERED to.
    pub async fn push_config_update(&self, settings: &crate::config::Settings) -> usize {
        let Some(wm) = self.worker_manager.get().cloned() else {
            // No `WorkerManager` wired (the pre-`setup_dirs` state, or a test
            // harness): nothing is running, so there is nothing to push to.
            return 0;
        };
        // The live MAIN session ids with a live `live` slice, collected
        // BEFORE any send (a stored session has no handle to push to).
        let ids: Vec<String> = {
            let m = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
            m.iter()
                .filter(|(_, r)| r.live.is_some())
                .map(|(i, _)| i.clone())
                .collect()
        };
        // THE ONE SITE WHERE THIS ERROR CANNOT REACH A USER, so it is logged
        // rather than propagated (#155 Task 4). Propagating it here would mean
        // changing `push_config_update`'s `usize` return, and the chain above it
        // forbids that twice over: `save_settings_and_push` returns
        // `Result<usize, SettingsError>` and `save_settings` (`commands/settings.rs`)
        // docblocks the push as BEST-EFFORT and deliberately unchecked — the file is
        // already written by the time the push runs, so a session whose Worker is
        // mid-teardown must not turn a SAVE that SUCCEEDED into an error the
        // Settings UI reports — while `src/lib/tauri/commands/settings.ts` records
        // that `saveSettings`' rejection is contractually unobserved, so surfacing
        // one would make every `patch` call an unhandled rejection in the webview.
        //
        // WHAT THE DEGRADATION IS, stated rather than left to the empty set: an
        // empty `chat_ids` does NOT hide anything — it makes `file_policy_for_push`'s
        // `contains` branch never fire, so every live Chat Worker is pushed the
        // user's GLOBAL `file_policy` instead of its narrowed `settings.chat` one.
        // That is the SECURITY direction (ADR 0135's closed window), not the privacy
        // one, and it is why the read is now logged with the failing read named:
        // silent fail-open is the defect, and a logged, attributable fail-open is
        // the most this call site can do.
        let chat_ids = match self.live_chat_session_ids().await {
            Ok(ids) => ids,
            Err(e) => {
                eprintln!(
                    "push_config_update: the Chat session id snapshot failed ({e}); \
                     degrading to the GLOBAL file policy for every live Chat Worker \
                     instead of its narrowed `settings.chat.file_policy`"
                );
                HashSet::new()
            }
        };
        // (ADR 0142) The tool allowlist + rendered prompt per live session,
        // derived ONCE for the whole push. The two tenant values are
        // loop-invariant and the main-session prompt is memoised per cwd, so
        // an unrelated Settings save does not re-walk the filesystem per
        // session — see the module's cost rule.
        let push_values =
            super::push_values::push_values_for(self, settings, &chat_ids, &ids).await;
        let (web, overrides) = (&settings.web, &settings.agent_overrides);
        let threshold_tokens = archimedes_codes_harness::catalog::normalize_auto_compact_threshold(
            settings.auto_compact_threshold_tokens,
        );
        let threshold_deliveries = wm.send_compaction_update_to_all(threshold_tokens);
        let mut delivered = 0;
        for id in ids {
            // Main-session config updates keep their per-session policy values.
            let Some(handle) = wm.handle_for(&id) else {
                // A row with no live Worker (already reaped) — skip.
                continue;
            };
            // (ADR 0142) The allowlist + prompt for THIS session. A session
            // with no recorded cwd has no values; it gets the policy and no
            // prompt rather than an empty one. The POLICY is derived from the
            // allowlist being PUSHED, not from the row's start-time snapshot
            // (Greptile #281 P1): `effective_file_policy_for_tools` substitutes
            // `Allow` for a capability the list lacks so a disabled verb cannot
            // hang on a prompt — reading the stale start-time list while sending
            // a new one would relax the policy for a tool the frame is about to
            // enable. A session with NO values pushed (`None` — no cwd) keeps
            // the start-time derivation, which is what its frame carries.
            let values = push_values.get(&id);
            let policy = match values {
                Some(v) => self.file_policy_for_push_tools(
                    &id,
                    &chat_ids,
                    settings,
                    v.enabled_tools.as_deref(),
                ),
                None => self.file_policy_for_push(&id, &chat_ids, settings),
            };
            if handle
                .send_config_update(
                    Some(policy.clone()),
                    Some(web.clone()),
                    Some(overrides.clone()),
                    values.and_then(|v| v.enabled_tools.clone()),
                    values.map(|v| v.system_prompt.clone()),
                )
                .is_ok()
            {
                wm.mirror_stored_desktop_config(&id, Some(&policy), Some(web), Some(overrides));
                delivered += 1;
            }
            if threshold_deliveries.get(&id) == Some(&true) {
                wm.mirror_stored_compaction_threshold(&id, threshold_tokens);
            }
        }
        delivered
    }
}

#[cfg(test)]
#[path = "tests/router_turn.rs"]
pub(super) mod tests;
