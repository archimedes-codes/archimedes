//! R1 remote-permission and R2 disconnect-tracker tests.

use serde_json::json;

use crate::agent::PermissionOutcome;
use crate::lever::remote::permission::{DisconnectTracker, RemoteDecision};

// ── R1: the closed decision vocabulary ───────────────────────────────────────

/// `allow` and `reject` deserialize; nothing else does.
#[test]
fn remote_decision_deserializes_only_allow_and_reject() {
    let allow: RemoteDecision = serde_json::from_value(json!("allow")).expect("allow parses");
    let reject: RemoteDecision = serde_json::from_value(json!("reject")).expect("reject parses");
    assert_eq!(allow, RemoteDecision::Allow);
    assert_eq!(reject, RemoteDecision::Reject);
}

/// A body carrying an `option_id` is REFUSED — `deny_unknown_fields` makes
/// the smuggled key unrepresentable.
#[test]
fn remote_decision_refuses_an_option_id_key() {
    let result = serde_json::from_value::<RemoteDecision>(json!({
        "decision": "allow",
        "option_id": "trust-space"
    }));
    assert!(
        result.is_err(),
        "a body with option_id must not deserialize into RemoteDecision"
    );
}

/// A body carrying a `value` is REFUSED for the same reason.
#[test]
fn remote_decision_refuses_a_value_key() {
    let result = serde_json::from_value::<RemoteDecision>(json!({
        "decision": "allow",
        "value": "/home/user/.ssh"
    }));
    assert!(
        result.is_err(),
        "a body with value must not deserialize into RemoteDecision"
    );
}

/// A body with an unknown `decision` spelling is REFUSED.
#[test]
fn remote_decision_refuses_an_unknown_decision_spelling() {
    let result = serde_json::from_value::<RemoteDecision>(json!({ "decision": "trust-space" }));
    assert!(
        result.is_err(),
        "trust-space is not a RemoteDecision spelling"
    );
}

/// The translation produces `Selected { option_id: "allow"/"reject", value: None }`
/// and NOTHING else — no arm can produce `trust-space` or a `Some(value)`.
#[test]
fn the_translation_produces_only_allow_or_reject_with_no_value() {
    let allow = RemoteDecision::Allow.into_outcome();
    assert_eq!(
        allow,
        PermissionOutcome::Selected {
            option_id: "allow".to_string(),
            value: None,
        },
        "allow translates to Selected{{allow, None}}"
    );
    let reject = RemoteDecision::Reject.into_outcome();
    assert_eq!(
        reject,
        PermissionOutcome::Selected {
            option_id: "reject".to_string(),
            value: None,
        },
        "reject translates to Selected{{reject, None}}"
    );
    // The forbidden outcomes are unrepresentable: there is no arm that
    // produces them, and the type system makes that structural.
    assert!(
        !matches!(
            allow,
            PermissionOutcome::Selected {
                ref option_id,
                ..
            } if option_id == "trust-space" || option_id == "allow-directory"
        ),
        "the translation can never produce a trust-space or allow-directory id"
    );
}

// ── R2: the disconnect tracker ───────────────────────────────────────────────

/// A stream that owned a pending request and disconnects drains it.
#[test]
fn a_disconnect_drains_every_unanswered_request_the_stream_owned() {
    let tracker = DisconnectTracker::new();
    let stream = tracker.register_stream();
    tracker.claim(stream, "session-1", "request-1");
    tracker.claim(stream, "session-1", "request-2");
    let drained = tracker.drain(stream);
    assert_eq!(drained.len(), 2, "both pending requests are drained");
    assert!(
        drained.contains(&("session-1".to_string(), "request-1".to_string())),
        "request-1 is in the drain"
    );
    assert!(
        drained.contains(&("session-1".to_string(), "request-2".to_string())),
        "request-2 is in the drain"
    );
    assert_eq!(tracker.stream_count(), 0, "the stream is gone after drain");
}

/// An answered request is NOT drained on disconnect.
#[test]
fn an_answered_request_is_not_cancelled_on_disconnect() {
    let tracker = DisconnectTracker::new();
    let stream = tracker.register_stream();
    tracker.claim(stream, "session-1", "request-1");
    tracker.claim(stream, "session-1", "request-2");
    // request-1 was answered before the disconnect.
    tracker.answered("session-1", "request-1");
    let drained = tracker.drain(stream);
    assert_eq!(drained.len(), 1, "only the unanswered request is drained");
    assert_eq!(
        drained[0],
        ("session-1".to_string(), "request-2".to_string()),
        "request-2 is the one still pending"
    );
}

/// A drain on a stream that was never registered is a no-op, not a panic.
#[test]
fn draining_an_unknown_stream_is_a_no_op() {
    let tracker = DisconnectTracker::new();
    let drained = tracker.drain(999);
    assert!(drained.is_empty(), "an unknown stream drains nothing");
}

/// A claim on a stream that was drained (disconnected) is a no-op.
#[test]
fn claiming_on_a_drained_stream_is_a_no_op() {
    let tracker = DisconnectTracker::new();
    let stream = tracker.register_stream();
    tracker.claim(stream, "session-1", "request-1");
    tracker.drain(stream);
    tracker.claim(stream, "session-1", "request-2");
    assert_eq!(tracker.stream_count(), 0, "the stream stays gone");
}
