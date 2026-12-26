//! R1 remote-permission decision mapping tests.

use crate::agent::PermissionOutcome;
use crate::lever::remote::permission::RemoteDecision;

#[test]
fn remote_decision_allow_maps_to_selected_allow() {
    let outcome = RemoteDecision::Allow.into_outcome();
    assert_eq!(
        outcome,
        PermissionOutcome::Selected {
            option_id: "allow".to_string(),
            value: None,
        }
    );
}

#[test]
fn remote_decision_reject_maps_to_selected_reject() {
    let outcome = RemoteDecision::Reject.into_outcome();
    assert_eq!(
        outcome,
        PermissionOutcome::Selected {
            option_id: "reject".to_string(),
            value: None,
        }
    );
}

#[test]
fn remote_decision_cannot_produce_trust_space() {
    for decision in [RemoteDecision::Allow, RemoteDecision::Reject] {
        let outcome = decision.into_outcome();
        if let PermissionOutcome::Selected { option_id, value } = outcome {
            assert!(
                option_id != "trust-space" && option_id != "allow-directory",
                "must never produce trust-space or allow-directory"
            );
            assert!(value.is_none(), "value must always be None");
        }
    }
}

#[test]
fn remote_decision_as_str_returns_wire_spelling() {
    assert_eq!(RemoteDecision::Allow.as_str(), "allow");
    assert_eq!(RemoteDecision::Reject.as_str(), "reject");
}
