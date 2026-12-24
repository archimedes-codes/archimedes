//! `TeeEventSink` delivery and no-echo behavior.

use std::sync::Arc;

use serde_json::json;

use super::StdRecorder;
use crate::agent::EventSink;
use crate::lever::remote::events::{RemoteEventBus, TeeEventSink};

#[test]
fn emit_local_only_reaches_inner_sink_without_bus_echo() {
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let mut receiver = bus.subscribe();
    let tee = TeeEventSink::new(recorder.clone(), bus);

    tee.emit_local_only("remote_event", json!({"foo": "bar"}));

    assert_eq!(
        recorder.seen(),
        vec![("remote_event".to_string(), json!({"foo": "bar"}))],
        "inner sink saw the event"
    );
    assert!(
        receiver.try_recv().is_err(),
        "the event must NOT be echoed onto the bus"
    );
}

#[test]
fn tee_emit_publishes_to_bus_and_inner_sink() {
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let mut receiver = bus.subscribe();
    let tee = TeeEventSink::new(recorder.clone(), bus);

    tee.emit("local_event", json!({"foo": "bar"}));

    assert_eq!(
        recorder.seen(),
        vec![("local_event".to_string(), json!({"foo": "bar"}))],
        "inner sink saw the event"
    );
    let frame = receiver.try_recv().expect("bus got the frame");
    assert_eq!(frame.kind, "local_event");
    assert_eq!(frame.payload, json!({"foo": "bar"}));
}

#[test]
fn multiple_emit_local_only_calls_all_reach_inner_sink() {
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = TeeEventSink::new(recorder.clone(), bus);

    tee.emit_local_only("event1", json!(1));
    tee.emit_local_only("event2", json!(2));
    tee.emit_local_only("event3", json!(3));

    assert_eq!(recorder.seen().len(), 3, "all three events arrived");
}
