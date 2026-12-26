//! Local and remote state behavior for `ActiveTargetState`.

use super::super::ActiveTargetState;

#[test]
fn active_target_state_starts_local() {
    let state = ActiveTargetState::new();
    assert!(!state.is_remote());
    assert!(state.controller().is_none());
    assert!(state.active_summary().is_none());
}

#[test]
fn active_target_state_disconnect_is_noop_when_local() {
    let state = ActiveTargetState::new();
    state.disconnect(); // Should not panic.
    assert!(!state.is_remote());
}

#[test]
fn active_target_state_mark_disconnected_is_noop_when_local() {
    let state = ActiveTargetState::new();
    state.mark_disconnected("dev-1", "test reason");
    assert!(!state.is_remote());
}

#[test]
fn active_target_state_default_is_local() {
    let state = ActiveTargetState::default();
    assert!(!state.is_remote());
}
