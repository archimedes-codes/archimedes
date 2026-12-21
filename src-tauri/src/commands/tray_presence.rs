//! Pure tray-presence decisions, with no `App`, no window and no D-Bus.
//!
//! This module holds the pure decision surfaces the tray feature shares:
//!
//! * the reduced close table — [`close_action`] over [`ProbeOutcome`]; and
//! * the handle adapter ([`probe_outcome_from_handle`]) that turns a decision-time
//!   `tray_by_id(TRAY_ID).is_some()` lookup into the table's tray input.
//!
//! There is deliberately no `Failed` state: `tray_by_id` returns an
//! `Option<TrayIcon>`, so "the lookup could not be answered" is not a state the
//! decision can represent — a missing handle is `Absent`, and `Absent` fails
//! closed (Close quits). The cached install-outcome record that used to feed
//! this table is gone; nothing here reads install history.
//!
//! No zbus import lives here: every function is pure data, so the whole table and
//! the structural watcher probe are unit-tested on any host, including the Windows
//! cross-check build.

/// The bus name owned by a StatusNotifier watcher.
pub(crate) const STATUS_NOTIFIER_WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";

/// The structural answer to one watcher-ownership question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WatcherAnswer {
    Owned,
    Unowned,
    Error(String),
}

/// What the install-time probe measured, without inferring meaning from prose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InitialWatcherProbe {
    NotRun,
    Owned,
    MeasuredAbsent,
    ProbeFailed,
}

/// Keep the boolean answer structural; only the legacy adapter folds it into `()`.
pub(crate) fn watcher_answer_from_name_has_owner(result: &Result<bool, String>) -> WatcherAnswer {
    match result {
        Ok(true) => WatcherAnswer::Owned,
        Ok(false) => WatcherAnswer::Unowned,
        Err(reason) => WatcherAnswer::Error(reason.clone()),
    }
}

/// Classify the install probe without inspecting an error string.
pub(crate) fn classify_initial_watcher_probe(probe: Option<&WatcherAnswer>) -> InitialWatcherProbe {
    match probe {
        None => InitialWatcherProbe::NotRun,
        Some(WatcherAnswer::Owned) => InitialWatcherProbe::Owned,
        Some(WatcherAnswer::Unowned) => InitialWatcherProbe::MeasuredAbsent,
        Some(WatcherAnswer::Error(_)) => InitialWatcherProbe::ProbeFailed,
    }
}

/// The legacy install gate's answer, shared by every platform's pure tests.
pub(crate) fn host_answer_to_outcome(owned: bool) -> Result<(), String> {
    if owned {
        return Ok(());
    }
    Err(format!(
        "no process owns {STATUS_NOTIFIER_WATCHER_NAME} on the session bus \
         (NameHasOwner answered false)"
    ))
}

/// Adapt a structural answer to the legacy gate without matching error prose.
pub(crate) fn legacy_probe_from_watcher_answer(answer: &WatcherAnswer) -> Result<(), String> {
    match answer {
        WatcherAnswer::Owned => host_answer_to_outcome(true),
        WatcherAnswer::Unowned => host_answer_to_outcome(false),
        WatcherAnswer::Error(reason) => Err(reason.clone()),
    }
}

/// What Close does: quit the app, or hide the window and wait.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CloseAction {
    /// Let the close proceed — today's behaviour, unchanged.
    Quit,
    /// Refuse the close and hide the window.
    Hide,
}

/// The tray half of [`close_action`], from a decision-time handle lookup.
///
/// A two-way `enum` rather than a `bool`, because the table reads better as a
/// named state and because the shape is what the handle adapter produces.
/// There is deliberately NO `Failed` variant: `tray_by_id` returns an
/// `Option<TrayIcon>`, so "the lookup could not be answered" is not a state the
/// decision can represent — a missing handle is `Absent`, and `Absent` fails
/// closed (Close quits). The cached install-outcome record that used to fold
/// into this table is gone; nothing here reads install history.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ProbeOutcome {
    /// A tray icon handle exists in tauri's resource table RIGHT NOW.
    Present,
    /// No tray handle exists right now.
    Absent,
}

/// Adapt a decision-time `tray_by_id(TRAY_ID).is_some()` lookup into the
/// table's tray input.
///
/// PURE — one `bool` in, no `App`, no bus — so the adaptation is unit-tested on
/// any host. The mapping is total: a present handle is `Present`, a missing one
/// is `Absent`. There is no third answer to invent, because the lookup itself
/// cannot return "unconfirmed".
pub(crate) fn probe_outcome_from_handle(handle_present: bool) -> ProbeOutcome {
    if handle_present {
        ProbeOutcome::Present
    } else {
        ProbeOutcome::Absent
    }
}

/// The pure decision: does a close request hide the window, or quit the app?
///
/// PURE — no `App`, no window, no bus, no settings file — so the whole
/// fail-closed contract is unit-tested, in the same data-passing shape the
/// install-time gate uses.
///
/// `Hide` is reached by exactly ONE of the three input pairs. The others are
/// `Quit`, which is what the app does today, so a bug in any of them ships the
/// status quo rather than a broken app: the cost of guessing wrong toward
/// `Hide` is a user with no window and no tray icon, and the cost of guessing
/// wrong toward `Quit` is a window that closed.
pub(crate) fn close_action(close_to_tray: bool, tray: ProbeOutcome) -> CloseAction {
    match (close_to_tray, tray) {
        // THE DEFAULT (D5). Off means the setting was never opted into, so the
        // close is a quit and nothing below is consulted.
        (false, _) => CloseAction::Quit,
        // On, and there is no icon to come back to. FAIL CLOSED: a missing
        // handle is not "there is a tray".
        (true, ProbeOutcome::Absent) => CloseAction::Quit,
        // On, and a tray handle exists right now — the ONE pair that hides.
        (true, ProbeOutcome::Present) => CloseAction::Hide,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        classify_initial_watcher_probe, close_action, host_answer_to_outcome,
        legacy_probe_from_watcher_answer, probe_outcome_from_handle,
        watcher_answer_from_name_has_owner, CloseAction, InitialWatcherProbe, ProbeOutcome,
        WatcherAnswer,
    };

    #[test]
    fn structured_watcher_answers_preserve_presence_absence_and_errors() {
        assert!(matches!(
            watcher_answer_from_name_has_owner(&Ok(true)),
            WatcherAnswer::Owned
        ));
        assert!(matches!(
            watcher_answer_from_name_has_owner(&Ok(false)),
            WatcherAnswer::Unowned
        ));
        assert!(matches!(
            watcher_answer_from_name_has_owner(&Err("bus refused".to_string())),
            WatcherAnswer::Error(reason) if reason == "bus refused"
        ));
    }

    #[test]
    fn only_a_measured_unowned_name_is_measured_absence() {
        assert!(matches!(
            classify_initial_watcher_probe(None),
            InitialWatcherProbe::NotRun
        ));
        assert!(matches!(
            classify_initial_watcher_probe(Some(&WatcherAnswer::Owned)),
            InitialWatcherProbe::Owned
        ));
        assert!(matches!(
            classify_initial_watcher_probe(Some(&WatcherAnswer::Unowned)),
            InitialWatcherProbe::MeasuredAbsent
        ));
        assert!(matches!(
            classify_initial_watcher_probe(Some(&WatcherAnswer::Error("bus refused".into()))),
            InitialWatcherProbe::ProbeFailed
        ));
    }

    #[test]
    fn the_legacy_adapter_preserves_the_old_gate_result_without_parsing_prose() {
        assert_eq!(
            legacy_probe_from_watcher_answer(&WatcherAnswer::Owned),
            host_answer_to_outcome(true)
        );
        assert_eq!(
            legacy_probe_from_watcher_answer(&WatcherAnswer::Unowned),
            host_answer_to_outcome(false)
        );
        assert_eq!(
            legacy_probe_from_watcher_answer(&WatcherAnswer::Error("bus refused".into())),
            Err("bus refused".to_string())
        );
    }

    /// The decision-time handle adapter, in both directions and with nothing
    /// else: a present handle reads as `Present`, a missing one as `Absent`.
    ///
    /// The load-bearing half is that the adapter does NOT invent a third state:
    /// `tray_by_id` answers `Option<TrayIcon>`, so a missing handle is a known
    /// `Absent`, not an unanswered question — and `Absent` is the arm that
    /// fails closed.
    #[test]
    fn a_decision_time_handle_lookup_adapts_to_present_or_absent() {
        assert_eq!(
            probe_outcome_from_handle(true),
            ProbeOutcome::Present,
            "a tray handle in the resource table right now is Present"
        );
        assert_eq!(
            probe_outcome_from_handle(false),
            ProbeOutcome::Absent,
            "a missing tray handle is Absent — the fail-closed arm"
        );
    }

    /// Close's whole decision, asserted with no `App`, no tray and no bus.
    ///
    /// The load-bearing half is the NEGATIVE half: `Hide` is the one answer, and
    /// it is reached by exactly ONE input pair. The others are `Quit`, which is
    /// today's behaviour verbatim — so a bug in any of them ships the status quo
    /// rather than a broken app.
    ///
    /// ⚠ There is deliberately NO test that the app hides at RUNTIME. The setting
    /// is real — `close_to_tray_setting` reads `Settings::close_to_tray` from
    /// disk — but there is no tray daemon in this repository's checks, so a
    /// runtime assertion would be asserting something nobody can observe. What is
    /// testable here is the decision, the same way the install-time gate's table
    /// is.
    #[test]
    fn close_hides_only_when_the_setting_is_on_and_a_tray_is_provably_there() {
        // (a) THE DEFAULT, and the state a default install actually runs in: the
        //     setting is off. Quit, whatever the tray is doing.
        assert_eq!(
            close_action(false, ProbeOutcome::Present),
            CloseAction::Quit,
            "the setting off must leave Close as a quit — that is today's behaviour \
             and D5's default-OFF"
        );
        assert_eq!(close_action(false, ProbeOutcome::Absent), CloseAction::Quit);
        // (b) The setting is on but there is NO tray handle. Hiding here would
        //     strand the user: no window and no icon to bring it back.
        assert_eq!(
            close_action(true, ProbeOutcome::Absent),
            CloseAction::Quit,
            "a setting-on close with no tray must NOT hide — there would be nothing \
             to restore it from"
        );
        // (c) The ONE pair that hides.
        assert_eq!(
            close_action(true, ProbeOutcome::Present),
            CloseAction::Hide,
            "hide is reachable only with the setting on AND a tray provably there"
        );
    }
}
