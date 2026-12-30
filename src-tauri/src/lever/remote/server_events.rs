//! Controller SSE stream lifecycle and pending-request replay.
//!
//! The route handler lives in [`super::server`]. This module owns the stream:
//! it subscribes to live frames, replays unanswered requests, claims permission
//! ownership for R2 disconnect cancellation, and fails closed on lifecycle or
//! authorization changes.

use std::convert::Infallible;
use std::sync::Arc;

use axum::response::sse::Event;
use futures_util::StreamExt;
use serde_json::Value;
use tokio::sync::broadcast;

use crate::agent::{PermissionOutcome, SessionManager};
use crate::lever::remote::auth::Verification;
use crate::lever::remote::events::RemoteEventFrame;
use crate::lever::remote::permission::DisconnectTracker;

use super::server::{ServerState, STREAM_GATE_POLL_INTERVAL, STREAM_REVERIFY_INTERVAL};

/// Holds the R2 state for one SSE stream and fires cancellation when dropped.
pub(super) struct StreamGuard {
    tracker: DisconnectTracker,
    ordinal: u64,
    sessions: Arc<SessionManager>,
    bus: crate::lever::remote::events::RemoteEventBus,
}

impl StreamGuard {
    pub(super) fn new(state: &ServerState, ordinal: u64) -> Self {
        Self {
            tracker: state.tracker.clone(),
            ordinal,
            sessions: state.sessions.clone(),
            bus: state.bus.clone(),
        }
    }
}

impl Drop for StreamGuard {
    fn drop(&mut self) {
        // R2: the stream is gone. Cancel every request it owned and had not
        // answered, immediately, through the same path the local UI uses.
        for (session_id, request_id) in self.tracker.drain(self.ordinal) {
            let sessions = self.sessions.clone();
            let bus = self.bus.clone();
            tokio::spawn(async move {
                if sessions
                    .respond_permission(&session_id, &request_id, PermissionOutcome::Cancelled)
                    .await
                    .unwrap_or(false)
                {
                    bus.answered("permission-request", &session_id, &request_id);
                }
            });
        }
    }
}

/// The state carried by one controller SSE stream.
struct EventStreamState {
    receiver: broadcast::Receiver<RemoteEventFrame>,
    pending: std::vec::IntoIter<RemoteEventFrame>,
    guard: StreamGuard,
    state: ServerState,
    authorization: Option<String>,
    shutdown: tokio_util::sync::CancellationToken,
    next_reverify: tokio::time::Instant,
    next_gate_poll: tokio::time::Instant,
}

impl EventStreamState {
    fn new(
        receiver: broadcast::Receiver<RemoteEventFrame>,
        pending: Vec<RemoteEventFrame>,
        guard: StreamGuard,
        state: ServerState,
        authorization: Option<String>,
        shutdown: tokio_util::sync::CancellationToken,
    ) -> Self {
        Self {
            receiver,
            pending: pending.into_iter(),
            guard,
            state,
            authorization,
            shutdown,
            next_reverify: tokio::time::Instant::now() + STREAM_REVERIFY_INTERVAL,
            next_gate_poll: tokio::time::Instant::now() + STREAM_GATE_POLL_INTERVAL,
        }
    }

    /// Return the next replayed or live frame, or end the stream when either
    /// lifecycle check fails. A lagging bus fails closed. Authorization and
    /// the control gate are checked BEFORE yielding each replayed frame: a
    /// slow controller must not drain a backlog of questions after revocation.
    async fn next_event(&mut self) -> Option<Result<Event, Infallible>> {
        // A replay is a backlog of requests, not an idle stream. Check the
        // credential before EVERY replayed frame so revocation during a slow
        // drain cannot reveal queued questions. Live frames retain the normal
        // periodic verification cadence below.
        if self.shutdown.is_cancelled() || !(self.state.control_enabled)() {
            return None;
        }
        if self.pending.len() != 0 && !self.authorized().await {
            return None;
        }
        if let Some(frame) = self.pending.next() {
            return Some(Ok(frame_event(frame, &self.guard)));
        }
        let reverify = tokio::time::sleep_until(self.next_reverify);
        let gate_poll = tokio::time::sleep_until(self.next_gate_poll);
        let shutdown = self.shutdown.cancelled();
        tokio::pin!(reverify);
        tokio::pin!(gate_poll);
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                _ = &mut shutdown => return None,
                _ = &mut reverify => {
                    if !self.authorized().await {
                        return None;
                    }
                    self.next_reverify = tokio::time::Instant::now() + STREAM_REVERIFY_INTERVAL;
                    reverify.as_mut().reset(self.next_reverify);
                }
                _ = &mut gate_poll => {
                    if !(self.state.control_enabled)() {
                        return None;
                    }
                    self.next_gate_poll = tokio::time::Instant::now() + STREAM_GATE_POLL_INTERVAL;
                    gate_poll.as_mut().reset(self.next_gate_poll);
                }
                frame = self.receiver.recv() => {
                    match frame {
                        Ok(frame) => return Some(Ok(frame_event(frame, &self.guard))),
                        Err(broadcast::error::RecvError::Lagged(_)) => return None,
                        Err(broadcast::error::RecvError::Closed) => return None,
                    }
                }
            }
        }
    }

    /// Re-read the gate and verify the original controller bearer.
    async fn authorized(&self) -> bool {
        if !(self.state.control_enabled)() {
            return false;
        }
        let Some(verifier) = self.state.verifier.as_ref() else {
            return false;
        };
        matches!(
            verifier
                .verify_uncached(self.authorization.as_deref())
                .await,
            Verification::Verified { .. }
        )
    }
}

/// Build the safe, `Unpin` stream used by axum's SSE response.
pub(super) fn event_stream(
    receiver: broadcast::Receiver<RemoteEventFrame>,
    pending: Vec<RemoteEventFrame>,
    guard: StreamGuard,
    state: ServerState,
    authorization: Option<String>,
    shutdown: tokio_util::sync::CancellationToken,
) -> futures_util::stream::BoxStream<'static, Result<Event, Infallible>> {
    let stream_state =
        EventStreamState::new(receiver, pending, guard, state, authorization, shutdown);
    futures_util::stream::unfold(stream_state, |mut stream_state| async move {
        let event = stream_state.next_event().await;
        event.map(|event| (event, stream_state))
    })
    .boxed()
}

/// Convert one frame to SSE and claim any permission it owns by this stream.
fn frame_event(frame: RemoteEventFrame, guard: &StreamGuard) -> Event {
    if frame.kind == "permission-request" {
        if let Some((session_id, request_id)) = permission_claim(&frame) {
            guard.tracker.claim(guard.ordinal, &session_id, &request_id);
        }
    }
    Event::default().data(frame.to_wire().to_string())
}

/// Extract the ownership key from a real `permission-request` frame.
fn permission_claim(frame: &RemoteEventFrame) -> Option<(String, String)> {
    let session_id = frame
        .payload
        .get("sessionId")
        .and_then(Value::as_str)?
        .to_string();
    let request_id = frame
        .payload
        .get("requestId")
        .and_then(Value::as_str)?
        .to_string();
    (!session_id.is_empty() && !request_id.is_empty()).then_some((session_id, request_id))
}
