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
//! * [`TeeEventSink`] — an [`EventSink`] decorator: every `emit` goes to the inner
//!   sink AND to the bus, non-blocking. This is the decorator `lib.rs` installs
//!   around `TauriSink`, so the webview path is unchanged and the control plane
//!   gets a tap.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;

use crate::agent::EventSink;

/// How many frames the bus holds before a slow subscriber starts lagging.
///
/// 256 frames is generous for an observability tap: a session burst is dozens of
/// events, and a subscriber that falls behind by more than this has already missed
/// the interesting part. Lagging is reported, never blocking.
pub const BUS_CAPACITY: usize = 256;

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
/// receiver. The bus is a BEST-EFFORT tap: a subscriber that is too slow lags and
/// misses frames rather than blocking the emitter. That is the correct behaviour
/// for an observability channel — it is not a queue and it never applies
/// backpressure to the session router.
#[derive(Clone)]
pub struct RemoteEventBus {
    sender: broadcast::Sender<RemoteEventFrame>,
}

impl RemoteEventBus {
    /// A new bus with the standard capacity.
    pub fn new() -> Self {
        let (sender, _) = broadcast::channel(BUS_CAPACITY);
        Self { sender }
    }

    /// Publish a frame to every current subscriber, non-blocking.
    ///
    /// Returns the number of receivers the frame reached. `0` means nobody was
    /// subscribed — which is the normal state before a controller bridge exists,
    /// and is NOT an error.
    pub fn publish(&self, frame: RemoteEventFrame) -> usize {
        // `broadcast::Sender::send` fails only when there are no receivers, which
        // is the normal "nobody listening" state — not an error to propagate.
        self.sender.send(frame).unwrap_or(0)
    }

    /// Subscribe to new frames. The receiver lags (misses frames) rather than
    /// blocking when it falls too far behind.
    pub fn subscribe(&self) -> broadcast::Receiver<RemoteEventFrame> {
        self.sender.subscribe()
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

/// An [`EventSink`] decorator that forwards every event to BOTH the inner sink
/// and a [`RemoteEventBus`].
///
/// The inner sink is the existing path (in production, `TauriSink`); the bus is
/// the new tap. Both halves are best-effort: the inner sink's result is discarded
/// exactly as the existing `TauriSink` discards it, and the bus send never blocks.
///
/// `emit_local_only` is the path a later controller bridge uses to inject an event
/// that must reach the webview WITHOUT being echoed onto the bus — so a local
/// action never comes back as a "remote" frame. It forwards to the inner sink
/// only.
pub struct TeeEventSink {
    inner: Arc<dyn EventSink>,
    bus: RemoteEventBus,
}

impl TeeEventSink {
    /// Wrap `inner`, tapping every event onto `bus`.
    pub fn new(inner: Arc<dyn EventSink>, bus: RemoteEventBus) -> Self {
        Self { inner, bus }
    }

    /// The bus this tee taps onto, for a caller that wants to subscribe.
    pub fn bus(&self) -> &RemoteEventBus {
        &self.bus
    }

    /// Emit to the inner sink ONLY — no bus echo.
    ///
    /// This is the path for a later controller bridge: an event that originated
    /// LOCALLY must reach the webview without coming back as a remote frame. It
    /// forwards to the inner sink and stops there.
    pub fn emit_local_only(&self, event: &str, payload: Value) {
        self.inner.emit(event, payload);
    }
}

impl EventSink for TeeEventSink {
    fn emit(&self, event: &str, payload: Value) {
        // (1) The inner sink FIRST — the existing path, byte-identical.
        self.inner.emit(event, payload.clone());
        // (2) The bus SECOND, non-blocking. The frame's kind is the event name;
        // the payload is carried verbatim. A bus with no subscribers is the
        // normal state and costs nothing.
        self.bus
            .publish(RemoteEventFrame::new(event.to_string(), payload));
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
