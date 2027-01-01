//! The control plane's event vocabulary and the tee that feeds it.
//!
//! THREE types, one subject each:
//!
//! * [`RemoteEventFrame`] — the wire shape of one frame on lever's control event
//!   stream. It carries the event `kind` and an opaque `payload`, because the
//!   control plane's payload vocabulary belongs to lever and this client does not
//!   interpret it.
//! * [`RemoteEventBus`] — a tokio `broadcast` channel of frames. Cheap to clone
//!   (it is an `Arc` over the sender), and every clone can `subscribe()` for its
//!   own receiver.
//! * [`TeeEventSink`] — an [`EventSink`] decorator: local events go to the bus
//!   in both modes, while the inner webview sink receives them only in Local.
//!   A production tee is bound to [`ActiveTargetState`] so a target switch
//!   cannot deliver a local event into the target-scoped renderer.

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{broadcast, mpsc};

use crate::agent::EventSink;
use crate::lever::remote::controller::ActiveTargetState;

pub const SESSION_RECEIVED_EVENT: &str = "session-received";

/// Deliver one OS attention notification only while this installation is Local.
///
/// This intentionally holds the lifecycle lock across the OS delivery so a
/// target switch cannot slip between the state check and the notification.
pub(crate) fn deliver_local<R, T>(
    app: &tauri::AppHandle<R>,
    deliver: impl FnOnce() -> T,
) -> Option<T>
where
    R: tauri::Runtime,
{
    with_local(app, deliver)
}

/// Run `action` only while this app handle is Local.
///
/// Missing managed state is treated as Local, preserving standalone attention
/// and unit tests. The lifecycle lock is held across `action` so a target
/// switch cannot occur between the check and delivery. Callers must not invoke
/// another lifecycle-guarded helper from inside `action`.
pub(crate) fn with_local<R, T>(app: &tauri::AppHandle<R>, action: impl FnOnce() -> T) -> Option<T>
where
    R: tauri::Runtime,
{
    use tauri::Manager;
    let Some(state) = app.try_state::<Arc<ActiveTargetState>>() else {
        return Some(action());
    };
    state.inner().with_local(action)
}

/// Deliver a local attention event only while this installation is Local.
///
/// Attention delivery predates the session tee and emits directly through
/// `AppHandle`; use the same lifecycle state so those events cannot populate
/// the target-scoped renderer stores on Remote.
pub(crate) fn emit_local_attention<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    event: &str,
    payload: serde_json::Value,
) {
    use tauri::Emitter;
    with_local(app, || {
        let _ = app.emit(event, payload);
    });
}

/// How many frames the bus holds before a slow subscriber starts lagging.
///
/// 4096 frames accommodates high-rate streaming bursts (~1000 chunks/sec during
/// heavy thinking) without prematurely disconnecting a healthy LAN controller.
/// Lagging is reported, never blocking.
pub const BUS_CAPACITY: usize = 4096;

/// Whether a frame belongs on the dedicated task-lifecycle queue.
fn is_lifecycle_frame(frame: &RemoteEventFrame) -> bool {
    match frame.kind.as_str() {
        "session-closed" | "session-stalled" | "agent_settled" => frame
            .payload
            .get("sessionId")
            .and_then(Value::as_str)
            .is_some(),
        "interactive-event" => {
            frame
                .payload
                .get("sessionId")
                .and_then(Value::as_str)
                .is_some()
                && frame.payload.get("event").and_then(Value::as_str) == Some("idle")
        }
        _ => false,
    }
}

/// One frame of lever's control event stream.
///
/// The `kind` is the frame's type discriminator (snake_case on the wire, matching
/// the `RpcEvent` convention), and `payload` is an OPAQUE JSON value: the control
/// plane's payload vocabulary belongs to lever, and this client does not interpret
/// it. A frame this version does not understand still arrives — the payload is
/// carried verbatim, never dropped.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteEventFrame {
    /// The frame's type discriminator, snake_case on the wire.
    pub kind: String,
    /// The frame's payload, opaque to this client.
    pub payload: Value,
}

impl RemoteEventFrame {
    /// Build a frame from a kind and a payload.
    pub fn new(kind: impl Into<String>, payload: Value) -> Self {
        Self {
            kind: kind.into(),
            payload,
        }
    }

    /// The frame as it would appear on the wire (camelCase field names are NOT
    /// used here — `kind` and `payload` are already the wire spellings).
    pub fn to_wire(&self) -> Value {
        serde_json::json!({ "kind": self.kind, "payload": self.payload })
    }
}

/// A tokio `broadcast` channel of [`RemoteEventFrame`], shared by `Arc`.
///
/// Cloning is cheap (one `Arc`), and every clone can `subscribe()` for its own
/// receiver. The bus is a BEST-EFFORT tap for live frames: a subscriber that is
/// too slow lags and misses frames rather than blocking the emitter. It also
/// retains the latest unanswered permission/interactive request per kind and
/// session so a newly opened controller stream can replay pending questions.
#[derive(Clone)]
pub struct RemoteEventBus {
    sender: broadcast::Sender<RemoteEventFrame>,
    lifecycle_subscribers: Arc<std::sync::Mutex<Vec<mpsc::UnboundedSender<RemoteEventFrame>>>>,
    pending_requests: crate::lever::remote::pending_requests::PendingRequestLog,
    handoff: Arc<Mutex<()>>,
}

impl RemoteEventBus {
    /// A new bus with the standard capacity.
    pub fn new() -> Self {
        let (sender, _) = broadcast::channel(BUS_CAPACITY);
        Self {
            sender,
            lifecycle_subscribers: Arc::new(std::sync::Mutex::new(Vec::new())),
            pending_requests: crate::lever::remote::pending_requests::PendingRequestLog::new(),
            handoff: Arc::new(Mutex::new(())),
        }
    }

    fn handoff(&self) -> std::sync::MutexGuard<'_, ()> {
        // This mutex guards ONE shared resource: the atomic relationship between
        // the pending snapshot and the live subscription. A panic can leave the
        // two views disagreeing, so recover neither silently nor partially.
        self.handoff
            .lock()
            .expect("remote event handoff mutex poisoned: atomic snapshot required")
    }

    /// Publish a frame while the handoff lock is held. The lock makes the
    /// pending snapshot and the live subscription one atomic operation.
    fn publish_locked(&self, frame: RemoteEventFrame) -> usize {
        // Transfer receipts are renderer-only, never LAN control frames.
        if frame.kind == SESSION_RECEIVED_EVENT {
            return 0;
        }
        self.pending_requests.observe(&frame);
        // `broadcast::Sender::send` fails only when there are no receivers, which
        // is the normal "nobody listening" state — not an error to propagate.
        self.sender.send(frame).unwrap_or(0)
    }

    /// Publish a frame to every current subscriber, non-blocking.
    ///
    /// Returns the number of receivers the frame reached. `0` means nobody was
    /// subscribed — which is the normal state before a controller bridge exists,
    /// and is NOT an error.
    pub fn publish(&self, frame: RemoteEventFrame) -> usize {
        // This is the single shared handoff resource. A panic while it is held
        // can leave a publisher and a subscriber with different snapshots, so
        // do not silently recover and continue with a partial handoff.
        let _handoff = self.handoff();
        self.publish_locked(frame)
    }

    /// Publish a frame to the general bus and, when it is a lifecycle status,
    /// the dedicated lossless queue as one ordered handoff.
    pub fn publish_with_lifecycle(&self, frame: RemoteEventFrame) -> usize {
        let _handoff = self.handoff();
        self.publish_lifecycle(&frame);
        self.publish_locked(frame)
    }

    /// Publish only the local task-lifecycle projection.
    ///
    /// This path deliberately does not call [`Self::publish`]: direct prompt
    /// projections must not become new controller SSE frames. Frames emitted by
    /// `TeeEventSink` go through both paths, preserving the existing SSE stream.
    pub fn publish_lifecycle_only(&self, frame: RemoteEventFrame) {
        let _handoff = self.handoff();
        self.publish_lifecycle(&frame);
    }

    /// Subscribe to the dedicated, ordered task-lifecycle stream.
    ///
    /// Unlike the general broadcast bus, this receiver never skips frames. Only
    /// lifecycle statuses are published here; high-frequency session updates
    /// remain exclusively on the general observability bus.
    pub fn subscribe_lifecycle(&self) -> mpsc::UnboundedReceiver<RemoteEventFrame> {
        let _handoff = self.handoff();
        let (sender, receiver) = mpsc::unbounded_channel();
        self.lifecycle_subscribers
            .lock()
            .expect("lifecycle subscribers mutex poisoned")
            .push(sender);
        receiver
    }

    fn publish_lifecycle(&self, frame: &RemoteEventFrame) {
        if !is_lifecycle_frame(frame) {
            return;
        }
        let mut subscribers = self
            .lifecycle_subscribers
            .lock()
            .expect("lifecycle subscribers mutex poisoned");
        subscribers.retain(|subscriber| subscriber.send(frame.clone()).is_ok());
    }

    /// Subscribe to new frames. The receiver lags (misses frames) rather than
    /// blocking when it falls too far behind.
    pub fn subscribe(&self) -> broadcast::Receiver<RemoteEventFrame> {
        self.sender.subscribe()
    }

    /// Subscribe to new frames and return the requests pending at this instant.
    ///
    /// Subscribe FIRST so a request emitted between the snapshot and this
    /// receiver cannot be lost. The stream sends the snapshot and then follows
    /// this receiver; duplicate pending frames are harmless because the request
    /// id is stable.
    pub fn subscribe_with_pending(
        &self,
    ) -> (broadcast::Receiver<RemoteEventFrame>, Vec<RemoteEventFrame>) {
        let _handoff = self.handoff();
        let receiver = self.sender.subscribe();
        let pending = self.pending_requests.replay();
        (receiver, pending)
    }

    /// Forget a request after its answer has been delivered and tell connected
    /// controllers through the existing kind-agnostic close frame.
    pub fn answered(&self, kind: &str, session_id: &str, request_id: &str) {
        // Removing the pending entry and publishing its close frame must be one
        // handoff, or subscribe_with_pending can replay an already-answered
        // request between those two operations.
        let _handoff = self.handoff();
        self.pending_requests.answered(kind, session_id, request_id);
        self.publish_locked(RemoteEventFrame::new(
            "interactive-request-close",
            serde_json::json!({ "sessionId": session_id, "requestId": request_id }),
        ));
    }

    /// How many receivers are currently subscribed.
    pub fn receiver_count(&self) -> usize {
        self.sender.receiver_count()
    }
}

impl Default for RemoteEventBus {
    fn default() -> Self {
        Self::new()
    }
}

/// An [`EventSink`] decorator that taps local events onto a [`RemoteEventBus`]
/// and, in Local mode, forwards them to the inner webview sink.
///
/// A standalone tee (the Target server and small unit tests) has no lifecycle
/// binding and preserves the original both-destinations behavior. Production
/// binds the tee to [`ActiveTargetState`], so local events remain observable on
/// the bus but do not enter the Remote webview.
///
/// [`TeeEventSink::emit_local_only`] is the controller lifecycle path: notices
/// must reach the renderer after Rust has returned to Local, without an echo
/// onto the local bus.
pub struct TeeEventSink {
    inner: Arc<dyn EventSink>,
    bus: RemoteEventBus,
    active_target: Option<std::sync::Weak<ActiveTargetState>>,
}

impl TeeEventSink {
    /// Wrap `inner`, tapping every event onto `bus`.
    pub fn new(inner: Arc<dyn EventSink>, bus: RemoteEventBus) -> Self {
        Self {
            inner,
            bus,
            active_target: None,
        }
    }

    /// Bind the tee to the lifecycle state used by the controller.
    ///
    /// The weak reference avoids an ownership cycle: `ActiveTargetState` owns
    /// the controller, and the controller owns this tee. Production wires this
    /// in `manage_controller_state`; the optional form keeps small event-sink
    /// unit tests independent of a live connection.
    pub fn with_active_target(mut self, active_target: &Arc<ActiveTargetState>) -> Self {
        self.active_target = Some(Arc::downgrade(active_target));
        self
    }

    /// The bus this tee taps onto, for a caller that wants to subscribe.
    pub fn bus(&self) -> &RemoteEventBus {
        &self.bus
    }

    /// Emit a frame from the installed Remote connection to the inner sink.
    ///
    /// Unlike `emit_local_only`, this path checks the lifecycle before delivery.
    /// A reader that loses a target switch between parsing a frame and emitting
    /// it is dropped instead of contaminating the newly selected workspace. The
    /// frame is never echoed onto the local bus.
    pub fn emit_remote(&self, device_id: &str, connection_id: u64, event: &str, payload: Value) {
        if event == SESSION_RECEIVED_EVENT {
            return;
        }
        let Some(active) = self
            .active_target
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
        else {
            return;
        };
        active.with_current_connection(device_id, connection_id, || {
            self.inner.emit(event, payload);
        });
    }

    /// Emit to the inner sink ONLY — no bus echo.
    ///
    /// This is the path for controller lifecycle notices, which must still reach
    /// the renderer when Rust has already returned to Local.
    pub fn emit_local_only(&self, event: &str, payload: Value) {
        if event == SESSION_RECEIVED_EVENT {
            self.emit(event, payload);
            return;
        }
        self.inner.emit(event, payload);
    }

    /// Emit a transfer notification through the normal local-event path.
    /// `TeeEventSink` special-cases this event so it never enters the LAN bus.
    pub fn emit_transfer_received(&self, session_id: &str) {
        self.emit(
            SESSION_RECEIVED_EVENT,
            serde_json::json!({ "sessionId": session_id }),
        );
    }
}

impl EventSink for TeeEventSink {
    fn emit(&self, event: &str, payload: Value) {
        // A transfer notification belongs only to the receiving app's local
        // renderer. Never publish it to the LAN bus: another connected remote
        // could otherwise replay it into the wrong workspace.
        if event == SESSION_RECEIVED_EVENT {
            let Some(active) = self
                .active_target
                .as_ref()
                .and_then(std::sync::Weak::upgrade)
            else {
                self.inner.emit(event, payload);
                return;
            };
            active.with_local(|| self.inner.emit(event, payload));
            return;
        }

        // Keep the local control-plane tap in both modes. A Remote workspace is
        // a view of the Target, not permission to stop observing this device's
        // own sessions.
        self.bus
            .publish_with_lifecycle(RemoteEventFrame::new(event.to_string(), payload.clone()));

        // The inner sink is the local webview bus. While Remote, local agent
        // events must not enter the target-scoped renderer stores; the selected
        // Target's SSE frames are delivered separately by `emit_remote`.
        let Some(active) = self
            .active_target
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
        else {
            // A standalone tee (used by the Target server and small unit tests)
            // has no controller lifecycle. Preserve its original Local behavior.
            self.inner.emit(event, payload);
            return;
        };
        active.with_local(|| self.inner.emit(event, payload));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// A recording sink: every event it receives, in order.
    #[derive(Default)]
    struct Recorder {
        events: Mutex<Vec<(String, Value)>>,
    }

    impl EventSink for Recorder {
        fn emit(&self, event: &str, payload: Value) {
            self.events
                .lock()
                .unwrap()
                .push((event.to_string(), payload));
        }
    }

    impl Recorder {
        fn seen(&self) -> Vec<(String, Value)> {
            self.events.lock().unwrap().clone()
        }
    }

    #[test]
    fn the_tee_forwards_every_event_to_the_inner_sink_and_the_bus() {
        let recorder = Arc::new(Recorder::default());
        let bus = RemoteEventBus::new();
        let mut receiver = bus.subscribe();
        let tee = TeeEventSink::new(recorder.clone(), bus);

        tee.emit("agent_start", serde_json::json!({ "sessionId": "s1" }));
        tee.emit("turn_end", serde_json::json!({ "message": { "id": "m1" } }));

        // (1) The inner sink saw BOTH events, in order, payloads verbatim.
        assert_eq!(
            recorder.seen(),
            vec![
                (
                    "agent_start".to_string(),
                    serde_json::json!({ "sessionId": "s1" })
                ),
                (
                    "turn_end".to_string(),
                    serde_json::json!({ "message": { "id": "m1" } })
                ),
            ],
            "the inner sink must see every event the tee was given"
        );

        // (2) The bus saw BOTH frames, in order, as RemoteEventFrames.
        let first = receiver.try_recv().expect("the first frame is on the bus");
        let second = receiver.try_recv().expect("the second frame is on the bus");
        assert_eq!(first.kind, "agent_start");
        assert_eq!(first.payload, serde_json::json!({ "sessionId": "s1" }));
        assert_eq!(second.kind, "turn_end");
        assert_eq!(
            second.payload,
            serde_json::json!({ "message": { "id": "m1" } })
        );
        assert!(
            receiver.try_recv().is_err(),
            "exactly two frames were published — no more, no fewer"
        );
    }

    #[test]
    fn transfer_received_reaches_the_local_sink_without_a_bus_echo() {
        let recorder = Arc::new(Recorder::default());
        let bus = RemoteEventBus::new();
        let mut receiver = bus.subscribe();
        let tee = TeeEventSink::new(recorder.clone(), bus);

        tee.emit_transfer_received("session-1");

        assert_eq!(
            recorder.seen(),
            vec![(
                "session-received".to_string(),
                serde_json::json!({ "sessionId": "session-1" }),
            )]
        );
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn transfer_received_is_not_published_to_the_lan_bus() {
        let bus = RemoteEventBus::new();
        let mut receiver = bus.subscribe();

        bus.publish(RemoteEventFrame::new(
            SESSION_RECEIVED_EVENT,
            serde_json::json!({ "sessionId": "session-1" }),
        ));

        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn a_bus_with_no_subscribers_costs_nothing_and_does_not_block() {
        let recorder = Arc::new(Recorder::default());
        let bus = RemoteEventBus::new();
        let tee = TeeEventSink::new(recorder.clone(), bus.clone());

        // No subscriber exists. The emit must still reach the inner sink and must
        // not panic or block — `publish` on an empty bus is a no-op.
        tee.emit("agent_settled", Value::Null);
        assert_eq!(
            recorder.seen().len(),
            1,
            "the inner sink still saw the event"
        );
        assert_eq!(bus.receiver_count(), 0, "nobody was subscribed");
    }

    #[test]
    fn emit_local_only_reaches_the_inner_sink_without_a_bus_echo() {
        let recorder = Arc::new(Recorder::default());
        let bus = RemoteEventBus::new();
        let mut receiver = bus.subscribe();
        let tee = TeeEventSink::new(recorder.clone(), bus);

        // A LOCAL action: it must reach the webview (inner sink) and must NOT
        // appear on the bus as a remote frame.
        tee.emit_local_only(
            "session_info_changed",
            serde_json::json!({ "name": "local" }),
        );

        assert_eq!(
            recorder.seen(),
            vec![(
                "session_info_changed".to_string(),
                serde_json::json!({ "name": "local" })
            )],
            "the inner sink saw the local event"
        );
        assert!(
            receiver.try_recv().is_err(),
            "the local event must NOT be echoed onto the bus"
        );
    }

    #[test]
    fn the_bus_delivers_to_every_subscriber_independently() {
        let bus = RemoteEventBus::new();
        let mut a = bus.subscribe();
        let mut b = bus.subscribe();

        bus.publish(RemoteEventFrame::new("ping", Value::Null));

        assert_eq!(a.try_recv().expect("subscriber A got it").kind, "ping");
        assert_eq!(b.try_recv().expect("subscriber B got it").kind, "ping");
        assert_eq!(bus.receiver_count(), 2);
    }

    #[test]
    fn the_dedicated_channel_ignores_non_lifecycle_frames() {
        let recorder = Arc::new(Recorder::default());
        let bus = RemoteEventBus::new();
        let mut lifecycle = bus.subscribe_lifecycle();
        let mut general = bus.subscribe();
        let tee = TeeEventSink::new(recorder, bus);

        tee.emit(
            "session-update",
            serde_json::json!({ "sessionId": "s1", "update": "chunk" }),
        );
        tee.emit(
            "interactive-event",
            serde_json::json!({ "sessionId": "s1", "event": "permission-request" }),
        );
        tee.emit("session-stalled", serde_json::json!({ "sessionId": "s1" }));
        tee.emit(
            "interactive-event",
            serde_json::json!({ "sessionId": "s1", "event": "idle" }),
        );

        assert_eq!(
            lifecycle.try_recv().expect("stalled").kind,
            "session-stalled"
        );
        assert_eq!(
            lifecycle.try_recv().expect("idle settle").kind,
            "interactive-event"
        );
        assert!(lifecycle.try_recv().is_err());
        assert_eq!(
            general.try_recv().expect("session update").kind,
            "session-update"
        );
        assert_eq!(
            general.try_recv().expect("interactive event").kind,
            "interactive-event"
        );
    }

    #[test]
    fn a_frame_round_trips_through_serde_with_opaque_payload() {
        let frame = RemoteEventFrame::new(
            "remote_command",
            serde_json::json!({ "command": "stop", "sessionId": "s9", "extra": [1, 2, 3] }),
        );
        let wire = frame.to_wire();
        assert_eq!(wire["kind"], "remote_command");
        assert_eq!(wire["payload"]["command"], "stop");

        let back: RemoteEventFrame = serde_json::from_value(wire).expect("the frame round-trips");
        assert_eq!(
            back, frame,
            "kind and opaque payload survive the round trip"
        );
    }
}
