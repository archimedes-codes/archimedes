//! Linux StatusNotifier watcher recovery.
//!
//! A measured absence at install starts one dedicated watcher owner after the
//! login decision. The owner subscribes before it snapshots, then reconciles on
//! the main thread through the one shared tray builder.

use std::sync::Mutex;

use tauri::{AppHandle, Wry};

use crate::agent::debuglog;
use crate::commands::tray::{build_tray_guarded, initial_watcher_measured_absent, TRAY_ID};
use crate::commands::tray_presence::{
    watcher_answer_from_name_has_owner, WatcherAnswer, STATUS_NOTIFIER_WATCHER_NAME,
};

static START_STATE: Mutex<StartState> = Mutex::new(StartState::NotStarted);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartState {
    NotStarted,
    Starting,
    /// The named thread was spawned successfully. This does NOT mean its D-Bus
    /// connection or subscription is live; `watch` may exit immediately after
    /// a terminal setup error, and this state deliberately permits no retry.
    Spawned,
}

/// The latest validated answer retained across a failed main-thread dispatch.
///
/// This is NOT a queue-coalescing mechanism: every validated item replaces the
/// slot and attempts one dispatch. The main-thread `tray_by_id` check and the
/// process-wide construction guard are the duplicate-construction defenses.
#[derive(Default)]
struct PendingAnswer(Option<WatcherAnswer>);

pub(crate) fn start_after_login(app_handle: &AppHandle<Wry>) {
    if !initial_watcher_measured_absent() {
        return;
    }
    if let Err(reason) = start(app_handle.clone()) {
        debuglog::log(&format!("tray watcher: not started ({reason})"));
    }
}

fn start(app_handle: AppHandle<Wry>) -> Result<(), String> {
    let should_spawn = {
        let mut state = START_STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        begin_start(&mut state)
    };
    if !should_spawn {
        return Ok(());
    }
    let spawned = std::thread::Builder::new()
        .name("archimedes-tray-watcher".to_string())
        .spawn(move || watch(app_handle))
        .map(|_handle| ())
        .map_err(|error| format!("the watcher thread could not be spawned: {error}"));
    let mut state = START_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    finish_start(&mut state, spawned)
}

fn begin_start(state: &mut StartState) -> bool {
    if matches!(*state, StartState::NotStarted) {
        *state = StartState::Starting;
        true
    } else {
        false
    }
}

fn finish_start(state: &mut StartState, spawned: Result<(), String>) -> Result<(), String> {
    match spawned {
        Ok(()) => {
            *state = StartState::Spawned;
            Ok(())
        }
        Err(error) => {
            *state = StartState::NotStarted;
            Err(error)
        }
    }
}

fn watch(app_handle: AppHandle<Wry>) {
    let connection = match zbus::blocking::Connection::session() {
        Ok(connection) => connection,
        Err(error) => {
            debuglog::log(&format!(
                "tray watcher: no session bus: {error}; recovery is stopped permanently and will not retry"
            ));
            return;
        }
    };
    let rule = match watcher_match_rule() {
        Ok(rule) => rule,
        Err(error) => {
            debuglog::log(&format!(
                "tray watcher: invalid match rule: {error}; recovery is stopped permanently and will not retry"
            ));
            return;
        }
    };
    let messages = match zbus::blocking::MessageIterator::for_match_rule(
        rule,
        &connection,
        Some(64),
    ) {
        Ok(messages) => messages,
        Err(error) => {
            debuglog::log(&format!(
                    "tray watcher: subscription failed: {error}; recovery is stopped permanently and will not retry"
                ));
            return;
        }
    };

    // Subscription is installed before this snapshot, so an appearance cannot
    // slip between the initial answer and the signal stream.
    let snapshot = snapshot_watcher_answer(&connection);
    let mut pending = PendingAnswer::default();
    dispatch_pending_answer(&mut pending, snapshot, |answer| {
        dispatch_reconciliation(&app_handle, answer)
    });

    for item in messages {
        let message = match item {
            Ok(message) => message,
            Err(error) => {
                debuglog::log(&format!("tray watcher: message error: {error}"));
                continue;
            }
        };
        let Some(signal) = zbus::fdo::NameOwnerChanged::from_message(message) else {
            debuglog::log("tray watcher: ignored an unexpected message");
            continue;
        };
        let args = match signal.args() {
            Ok(args) => args,
            Err(error) => {
                debuglog::log(&format!(
                    "tray watcher: could not decode signal args: {error}"
                ));
                continue;
            }
        };
        if args.name().as_str() != STATUS_NOTIFIER_WATCHER_NAME {
            continue;
        }
        let answer = if args.new_owner().as_ref().is_some() {
            WatcherAnswer::Owned
        } else {
            let old_owner = args.old_owner().as_ref().is_some();
            debuglog::log(&format!(
                "tray watcher: owner changed (old owner present: {old_owner})"
            ));
            WatcherAnswer::Unowned
        };
        dispatch_pending_answer(&mut pending, answer, |answer| {
            dispatch_reconciliation(&app_handle, answer)
        });
    }
    debuglog::log(
        "tray watcher: message iterator ended permanently; recovery is stopped and will not retry",
    );
}

fn watcher_match_rule() -> Result<zbus::MatchRule<'static>, String> {
    zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .map_err(|error| error.to_string())?
        .path("/org/freedesktop/DBus")
        .map_err(|error| error.to_string())?
        .interface("org.freedesktop.DBus")
        .map_err(|error| error.to_string())?
        .member("NameOwnerChanged")
        .map_err(|error| error.to_string())?
        .arg(0, STATUS_NOTIFIER_WATCHER_NAME)
        .map_err(|error| error.to_string())
        .map(|builder| builder.build())
}

fn snapshot_watcher_answer(connection: &zbus::blocking::Connection) -> WatcherAnswer {
    let result = (|| -> Result<bool, String> {
        let proxy = zbus::blocking::fdo::DBusProxy::new(connection)
            .map_err(|error| format!("the DBus proxy could not be built: {error}"))?;
        let name =
            zbus::names::WellKnownName::from_static_str_unchecked(STATUS_NOTIFIER_WATCHER_NAME);
        proxy
            .name_has_owner(zbus::names::BusName::from(name))
            .map_err(|error| format!("NameHasOwner was refused: {error}"))
    })();
    watcher_answer_from_name_has_owner(&result)
}

fn dispatch_pending_answer<F>(
    pending: &mut PendingAnswer,
    answer: WatcherAnswer,
    dispatch: F,
) -> usize
where
    F: FnOnce(WatcherAnswer) -> Result<(), String>,
{
    pending.0 = Some(answer);
    let Some(answer) = pending.0.clone() else {
        return 0;
    };
    match dispatch(answer) {
        Ok(()) => {
            pending.0 = None;
        }
        Err(reason) => {
            debuglog::log(&format!(
                "tray watcher: main-thread dispatch failed ({reason}); retaining the answer"
            ));
        }
    }
    1
}

fn dispatch_reconciliation(
    app_handle: &AppHandle<Wry>,
    answer: WatcherAnswer,
) -> Result<(), String> {
    let dispatch_handle = app_handle.clone();
    let closure_handle = app_handle.clone();
    dispatch_handle
        .run_on_main_thread(move || {
            reconcile_tray_on_main_thread(&closure_handle, answer);
        })
        .map_err(|error| error.to_string())
}

fn reconcile_tray_on_main_thread(app_handle: &AppHandle<Wry>, answer: WatcherAnswer) {
    if app_handle.tray_by_id(TRAY_ID).is_some() {
        return;
    }
    match answer {
        WatcherAnswer::Owned => {
            if let Err(reason) = build_tray_guarded(app_handle) {
                debuglog::log(&format!(
                    "tray watcher: recovery construction failed: {reason}"
                ));
            }
        }
        WatcherAnswer::Unowned => {
            debuglog::log("tray watcher: watcher remains absent; no tray construction");
        }
        WatcherAnswer::Error(reason) => {
            debuglog::log(&format!(
                "tray watcher: ownership answer failed ({reason}); no tray construction"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        begin_start, dispatch_pending_answer, finish_start, watcher_match_rule, PendingAnswer,
        StartState,
    };
    use crate::commands::tray_presence::WatcherAnswer;

    #[test]
    fn the_match_rule_is_scoped_to_the_watcher_name_owner_signal() {
        let rule = watcher_match_rule().expect("the literal D-Bus rule is valid");
        let rendered = rule.to_string();
        assert!(rendered.contains("type='signal'"), "{rendered}");
        assert!(
            rendered.contains("sender='org.freedesktop.DBus'"),
            "{rendered}"
        );
        assert!(
            rendered.contains("path='/org/freedesktop/DBus'"),
            "{rendered}"
        );
        assert!(
            rendered.contains("interface='org.freedesktop.DBus'"),
            "{rendered}"
        );
        assert!(rendered.contains("member='NameOwnerChanged'"), "{rendered}");
        assert!(
            rendered.contains("arg0='org.kde.StatusNotifierWatcher'"),
            "{rendered}"
        );
    }

    #[test]
    fn the_watcher_source_pins_subscription_order_and_main_thread_guards() {
        let source = include_str!("tray_watcher.rs");
        let test_boundary = "#[cfg(test)]\nmod tests";
        assert_eq!(
            source.matches(test_boundary).count(),
            1,
            "the production/test boundary must occur exactly once"
        );
        let (production, tests) = source
            .split_once(test_boundary)
            .expect("the production/test boundary exists");
        assert!(!production.trim().is_empty());
        assert!(!tests.trim().is_empty());

        fn item_body<'a>(production: &'a str, start: &str, end: Option<&str>) -> &'a str {
            assert_eq!(
                production.matches(start).count(),
                1,
                "the item start must occur exactly once in production: {start}"
            );
            let after_start = production
                .split_once(start)
                .expect("the item start exists")
                .1;
            let body = match end {
                Some(end) => {
                    assert_eq!(
                        production.matches(end).count(),
                        1,
                        "the item boundary must occur exactly once in production: {end}"
                    );
                    after_start
                        .split_once(end)
                        .expect("the item boundary exists after the start")
                        .0
                }
                None => after_start,
            };
            assert!(!body.trim().is_empty());
            body
        }

        let watch = item_body(
            production,
            "fn watch(app_handle: AppHandle<Wry>)",
            Some("fn watcher_match_rule()"),
        );
        assert_eq!(watch.matches("MessageIterator::for_match_rule").count(), 1);
        assert_eq!(
            watch
                .matches("snapshot_watcher_answer(&connection)")
                .count(),
            1
        );
        let subscription = watch
            .find("MessageIterator::for_match_rule")
            .expect("the watcher subscribes through MessageIterator");
        let snapshot = watch
            .find("snapshot_watcher_answer(&connection)")
            .expect("the watcher takes a snapshot");
        assert!(subscription < snapshot);
        assert!(watch.contains("zbus::fdo::NameOwnerChanged::from_message(message)"));
        assert!(watch.contains("signal.args()"));
        assert!(watch.contains("args.new_owner().as_ref().is_some()"));
        assert!(watch.contains("args.old_owner().as_ref().is_some()"));
        assert!(!watch.contains("receive_name_owner_changed"));

        let reconcile = item_body(production, "fn reconcile_tray_on_main_thread", None);
        assert_eq!(
            reconcile.matches("tray_by_id(TRAY_ID).is_some()").count(),
            1
        );
        assert_eq!(
            reconcile.matches("build_tray_guarded(app_handle)").count(),
            1
        );
        let handle_check = reconcile
            .find("tray_by_id(TRAY_ID).is_some()")
            .expect("the main thread checks the handle");
        let construction = reconcile
            .find("build_tray_guarded(app_handle)")
            .expect("the main thread uses the shared guarded builder");
        assert!(handle_check < construction);
        assert!(reconcile.contains("WatcherAnswer::Owned"));
        assert!(reconcile.contains("WatcherAnswer::Unowned"));
        assert!(reconcile.contains("WatcherAnswer::Error"));
    }

    #[test]
    fn every_validated_answer_is_dispatched_and_success_clears_the_retained_answer() {
        let mut pending = PendingAnswer::default();
        assert_eq!(
            dispatch_pending_answer(&mut pending, WatcherAnswer::Owned, |answer| {
                assert!(matches!(answer, WatcherAnswer::Owned));
                Ok(())
            },),
            1
        );
        assert!(pending.0.is_none());

        assert_eq!(
            dispatch_pending_answer(&mut pending, WatcherAnswer::Unowned, |_| Err(
                "dispatch refused".to_string()
            ),),
            1
        );
        assert!(matches!(pending.0, Some(WatcherAnswer::Unowned)));

        assert_eq!(
            dispatch_pending_answer(&mut pending, WatcherAnswer::Owned, |answer| {
                assert!(matches!(answer, WatcherAnswer::Owned));
                Ok(())
            },),
            1
        );
        assert!(pending.0.is_none());
    }

    #[test]
    fn the_single_start_gate_allows_only_the_first_not_started_call() {
        let mut state = StartState::NotStarted;
        assert!(begin_start(&mut state));
        assert!(matches!(state, StartState::Starting));
        assert!(!begin_start(&mut state));
        assert!(finish_start(&mut state, Ok(())).is_ok());
        assert!(matches!(state, StartState::Spawned));
        assert!(!begin_start(&mut state));

        state = StartState::Starting;
        assert!(finish_start(&mut state, Err("spawn failed".to_string())).is_err());
        assert!(matches!(state, StartState::NotStarted));
        assert!(begin_start(&mut state));
    }
}
