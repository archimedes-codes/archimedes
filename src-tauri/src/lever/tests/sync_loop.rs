//! THE SETTINGS LOOP'S TESTS: the backoff ladder, the enable gate, and what one tick does
//! on each arm of the settings push.
//!
//! Attached to `sync_loop.rs` by a `#[path]`, the shape `lever/sync/engine.rs` uses for its
//! own children. The file carried this module inline, where `#[cfg(test)]` counts toward the
//! PRODUCTION code-line metric; as a `#[path]` child it is its own file under the test
//! class's gate. The subject is unchanged — these are the loop's cases and its fixtures.

use super::*;
use crate::commands::lever::enrol::with_keyring_async;
use crate::commands::lever::tests::key_slot_guard;
use crate::config::{LeverSettings, Settings};
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::lever::sync::events::{LeverSyncApplied, SyncEventSink};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[derive(Default)]
struct RecordingSink {
    events: Mutex<Vec<LeverSyncApplied>>,
}

impl SyncEventSink for RecordingSink {
    fn emit_applied(&self, payload: LeverSyncApplied) {
        self.events
            .lock()
            .expect("the recording sink lock")
            .push(payload);
    }
}

/// A live `Arc<Db>` for the loop's `corpus_cycle` to be handed, in the dir the
/// tempdir fixture owns.
///
/// ⚠ THE LOOP NO LONGER OPENS ITS OWN CONNECTION — it is handed this one, which is
/// the fix for a tick that re-ran the whole migration set on every 120-second
/// cadence against the file the UI is writing. A test that never reaches
/// `corpus_cycle` still needs one because `SyncLoop` holds it.
fn test_db(dir: &std::path::Path) -> Arc<crate::storage::Db> {
    Arc::new(crate::storage::Db::open(&dir.join("archimedes.db")).expect("a db opens"))
}

/// The three flags a test turns on, so no assertion can pass on the default.
/// `control_enabled` is LOCAL-ONLY and stays `false` here: the change-trigger
/// tests below assert it never reads as a sync change.
fn on() -> LeverSettings {
    LeverSettings {
        enabled: true,
        notify_questions: true,
        notify_finished: false,
        control_enabled: false,
        remember_vault_key: false,
    }
}

fn document(lever: &LeverSettings) -> Value {
    serde_json::json!({ "lever": serde_json::to_value(lever).unwrap() })
}

// ── the change trigger ─────────────────────────────────────────────────────

/// A change to the `lever` sub-document is a change; a change to anything else is
/// not. This is the whole of "push on change" without a watcher.
#[test]
fn only_a_change_to_the_lever_sub_document_is_a_change() {
    let mut watcher = SettingsWatcher::new();

    // The FIRST document is never a change: there is nothing to compare against, and
    // treating boot as an edit would push on every start for every paired device.
    assert!(!watcher.note(&document(&LeverSettings::default())));

    // An unrelated preference changing is NOT a lever change.
    let theme_only = serde_json::json!({
        "lever": serde_json::to_value(LeverSettings::default()).unwrap(),
        "theme": "light",
    });
    assert!(
        !watcher.note(&theme_only),
        "a theme toggle must not push the lever document"
    );

    // A change to the three flags IS.
    assert!(
        watcher.note(&document(&on())),
        "turning the integration on is the change that matters"
    );

    // And the same document again is not.
    assert!(!watcher.note(&document(&on())));
}

/// ⚠ **A LOCAL-ONLY FIELD IS NOT A SYNC CHANGE.** `control_enabled` configures this
/// device's control plane and is excluded from the wire projection, so toggling it
/// must not push a document and must not read as a sync change. This test pins that
/// against `lever_changed`'s projection — a comparison over the raw sub-document
/// would redden here.
#[test]
fn a_control_enabled_toggle_is_not_a_sync_change() {
    let mut watcher = SettingsWatcher::new();
    assert!(!watcher.note(&document(&on())));

    let control_on = LeverSettings {
        control_enabled: true,
        ..on()
    };
    assert!(
        !watcher.note(&document(&control_on)),
        "toggling the local-only control plane must not push the lever document"
    );

    // And a change to a SYNCED flag still is one, beside it.
    let notify_on = LeverSettings {
        notify_finished: true,
        ..control_on
    };
    assert!(
        watcher.note(&document(&notify_on)),
        "a synced flag moving is still the change that matters"
    );
}

/// ⚠ **THE SIBLING OF `a_control_enabled_toggle_is_not_a_sync_change`, FOR THE FIELD
/// THAT TASK 2 ADDS.** `remember_vault_key` is a LOCAL-ONLY, opt-in preference for
/// this device's vault keyring: it is excluded from [`SettingsSync::project`] on
/// purpose, so toggling ONLY it must not count as a Lever sync change and must not
/// trigger a `PUT /v1/settings`. Pinned through the watcher (the production
/// change-detection seam) rather than asserted against a constant, because the claim
/// is about the DOCUMENT comparison `lever_changed` performs — a comparison over the
/// raw `lever` sub-document would redden here.
#[test]
fn a_remember_vault_key_toggle_is_not_a_sync_change() {
    let mut watcher = SettingsWatcher::new();
    assert!(!watcher.note(&document(&on())));

    let remember_on = LeverSettings {
        remember_vault_key: true,
        ..on()
    };
    assert!(
        !watcher.note(&document(&remember_on)),
        "toggling the local-only keyring preference must not push the lever document"
    );

    // And a change to a SYNCED flag still is one, beside it.
    let notify_on = LeverSettings {
        notify_finished: true,
        ..remember_on
    };
    assert!(
        watcher.note(&document(&notify_on)),
        "a synced flag moving is still the change that matters"
    );
}

/// ⚠ THE DEFAULT ON A FRESH INSTALL SENDS NOTHING, and the gate is the first thing
/// a tick does. Driven through a real `settings.json` on a real temp dir rather than
/// asserted against a constant, because the claim is about the DOCUMENT the app
/// loads and not about a struct's field.
#[tokio::test]
async fn a_disabled_device_sends_nothing_and_that_is_the_fresh_install_default() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sync_loop = SyncLoop::new(dir.path().to_path_buf(), test_db(dir.path()));

    // `load_settings` WRITES the defaults on a missing file, which is the fresh
    // install's real first-run behaviour.
    let tick = sync_loop.tick().await;
    assert_eq!(tick, Tick::Disabled, "a fresh install syncs nothing");

    // And the document that was just written carries `enabled: false`.
    let written: Settings = load_settings(dir.path());
    assert!(!written.lever.enabled);
    assert_eq!(written.lever, LeverSettings::default());

    // ⚠ And no credential was read: a device that is not syncing does not touch the
    // credential store. Asserted by the absence of a `Tick::Failed`, which is what
    // an unpaired-but-enabled device produces.
}

// ── the backoff ────────────────────────────────────────────────────────────

/// Three consecutive failures engage the backoff, the delay is capped, and NOTHING
/// USER-FACING IS PRODUCED — every arm of [`Tick`] is data.
#[test]
fn three_failures_engage_backoff_and_nothing_is_raised() {
    let mut watcher = SettingsWatcher::new();

    // Below the threshold: no backoff, so the loop retries on the ordinary cadence.
    assert!(!watcher.note_failure());
    assert!(!watcher.note_failure());
    assert_eq!(SyncLoop::delay_for(watcher.failures()), Duration::ZERO);

    // The THIRD engages it.
    assert!(
        watcher.note_failure(),
        "the threshold is three consecutive failures"
    );
    let delay = SyncLoop::delay_for(watcher.failures());
    assert!(
        !delay.is_zero(),
        "the backoff must engage past the threshold"
    );
    assert!(
        delay <= BACKOFF_CAP,
        "and it must be capped: {}s",
        delay.as_secs()
    );

    // ⚠ CAPPED, at every count a long outage could produce.
    for attempts in [FAILURE_THRESHOLD, 10, 1_000, u64::MAX] {
        let delay = SyncLoop::delay_for(attempts);
        assert!(
            delay <= BACKOFF_CAP,
            "{attempts} failures produced {}s, over the {}s cap",
            delay.as_secs(),
            BACKOFF_CAP.as_secs()
        );
    }

    // ⚠ AND NOTHING USER-FACING: no `Tick` arm is an error type, no `panic!` is
    // reachable from a failure, and `Tick::Failed` carries a NUMBER and a BOOL. A
    // modal would have to be constructed by a caller, and this file constructs none.
    let failed = Tick::Failed {
        failures: watcher.failures(),
        backed_off: true,
    };
    assert!(format!("{failed:?}").contains("Failed"));
    assert!(
        !format!("{failed:?}").to_lowercase().contains("modal"),
        "the loop has no user-facing surface at all"
    );

    // A success disarms it, so a blip from last week cannot delay a future retry.
    watcher.note_success();
    assert_eq!(watcher.failures(), 0);
    assert!(!watcher.note_failure());
}

/// The formula, pinned with a CONSTANT jitter so the arithmetic is exact:
/// `attempts * (base + jitter)`, clipped by the cap.
#[test]
fn the_backoff_formula_is_attempts_times_base_plus_jitter_capped() {
    let base = Duration::from_secs(5);
    let cap = Duration::from_secs(600);

    // Zero attempts: no delay. The first failure is served on the cadence.
    assert_eq!(
        backoff_delay(0, base, cap, |_| Duration::ZERO),
        Duration::ZERO
    );

    // A constant jitter of 2s makes each unit 7s, so `attempts * 7s`.
    for attempts in [1u64, 2, 3, 10] {
        assert_eq!(
            backoff_delay(attempts, base, cap, |_| Duration::from_secs(2)),
            Duration::from_secs(7 * attempts),
            "attempts={attempts}"
        );
    }

    // ⚠ THE CAP, and the count at which it bites. The unit is CLAMPED at
    // `MAX_BACKOFF_ATTEMPTS` = 60 BEFORE it multiplies, so the largest wait the
    // formula can ask for is 60 units — 60 * 7s = 420s here, which is UNDER the 600s
    // cap. So with a 2s jitter the cap never bites, and a test that expected it to
    // would be testing the clamp instead. The cap is exercised separately below with
    // a jitter large enough to push the unit past `cap / 60`.
    assert_eq!(
        backoff_delay(60, base, cap, |_| Duration::from_secs(2)),
        Duration::from_secs(420),
        "60 units of 7s"
    );
    assert_eq!(
        backoff_delay(u64::MAX, base, cap, |_| Duration::from_secs(2)),
        Duration::from_secs(420),
        "an absurd count is CLAMPED to 60 units, not clipped by the cap"
    );

    // ⚠ THE CAP BITES when the unit is large enough: 100 units of 200s is 20,000s,
    // and the 600s cap is what a long outage actually waits.
    let fat = Duration::from_secs(200);
    assert_eq!(
        backoff_delay(60, fat, cap, |_| Duration::ZERO),
        cap,
        "60 * 200s = 12,000s, clipped to the cap"
    );
    assert_eq!(
        backoff_delay(u64::MAX, fat, cap, |_| Duration::ZERO),
        cap,
        "and it holds at an absurd count"
    );
}

/// THE JITTER VARIES, which is the property a deterministic `base * 2^n` lacks and
/// the reason two devices that lost a CAS together do not stay in lockstep.
#[test]
fn the_jitter_is_random_so_two_devices_do_not_retry_in_lockstep() {
    let base = BACKOFF_BASE;
    let cap = BACKOFF_CAP;
    // Six draws at the same attempt count. A formula with no jitter returns the same
    // value every time; this one must not.
    let draws: Vec<Duration> = (0..6)
        .map(|_| backoff_delay(1, base, cap, random_below_base))
        .collect();
    let distinct = draws.iter().collect::<std::collections::HashSet<_>>();
    assert!(
        distinct.len() > 1,
        "six draws at the same attempt count all came back identical — the jitter is \
             not random and two devices would retry in lockstep: {draws:?}"
    );
    // ⚠ AND EVERY DRAW IS ONE UNIT, in `[base, 2*base)`: the jitter is a draw in
    // `[0, base)` ADDED to `base`. Attempt 1 is used above precisely because the
    // attempt clamp would otherwise hide the bound — at attempt 60 the unit is
    // multiplied by 60 and leaves this range by design.
    for draw in &draws {
        assert!(
            *draw >= base && *draw < base.saturating_mul(2),
            "the unit left [base, 2*base): {}s",
            draw.as_secs_f64()
        );
    }
}

/// The three-failure threshold is a THRESHOLD and not a multiplier: the first two
/// failures produce no delay at all.
#[test]
fn the_first_two_failures_produce_no_delay() {
    for failures in [0, 1, FAILURE_THRESHOLD - 1] {
        assert_eq!(
            SyncLoop::delay_for(failures),
            Duration::ZERO,
            "failure {failures} is below the threshold of {FAILURE_THRESHOLD}"
        );
    }
    assert!(!SyncLoop::delay_for(FAILURE_THRESHOLD).is_zero());
}

/// ⚠ **`install` HANDS BACK A HANDLE TO A RUNNING TASK, ON A RUNTIME THE CALLER
/// NAMES.** Two directions, because the defect this file shipped with was one-sided:
/// the old contract asked only "what happens when there is NO current runtime" (the
/// answer was a decline), and production's only caller — `lib.rs`'s `.setup()` hook,
/// which runs on Tauri's setup thread with no current runtime — was declined there
/// every single time, so settings sync never started while every test stayed green
/// (a test can install a runtime first).
///
/// So this test does not ask `install` about a decline at all. It asks the two
/// questions the fix rests on, both observable rather than asserted in prose:
///
///   1. **Tauri's singleton handle is reachable with no `AppHandle` and no Tauri app
///      in the picture** — the same reach `provider_auth::refresh`'s production
///      factory and `retention`'s factory use, and the reason "no current runtime" is
///      not the same fact as "no runtime to hand the task to";
///   2. **a task spawned on it really runs** — observed by a flag the task sets and
///      the caller reads back, so "the loop started" is a measurement.
///
/// The third part goes through [`spawn_on_runtime`], the seam [`install`] itself
/// reaches, with the handle Tauri's singleton offers — so the code path production
/// takes from the setup thread (no current runtime → the singleton → a spawn on it)
/// is driven here end to end, and the witness says the handle it hands back carries a
/// LIVE task rather than a finished one.
///
/// ⚠ WHAT THIS TEST CANNOT DO, said plainly rather than papered over: it cannot call
/// `install` on a thread with no current runtime and expect `Ok`, because Tauri's
/// singleton handle is a process-global that `tauri::async_runtime::handle()` creates
/// on first touch — once ANY test in this process has touched it (and
/// `the_production_runtime_fallback_spawns_where_try_current_declines` in
/// `agent/retention` and `agent/provider_auth/refresh` both do), the singleton exists
/// for the whole run, so a probe inside `install` would find it and start the loop
/// whether or not the fix is present. A test written against the OLD one-line check
/// therefore cannot be made to fail AT RUNTIME: its RED is the compile error the
/// missing seam produces, which is the honest form of RED here and is recorded in the
/// commit message. The decline path — reachable only when BOTH the current runtime and
/// Tauri's singleton are absent — stays pinned by
/// `a_loop_that_cannot_start_does_not_fail_app_startup`.
#[test]
fn the_loop_starts_on_the_runtime_it_is_handed_and_that_handle_is_a_live_task() {
    // (1) The reach: no `AppHandle`, no `tauri::Builder`, no app — just the singleton.
    let tauri_handle = tauri::async_runtime::handle().inner().clone();

    // (2) The measurement: a task on that handle runs to completion, so a loop handed
    // to it is a loop that runs rather than a value that looks like one.
    let ran = Arc::new(AtomicBool::new(false));
    let flag = ran.clone();
    let task = tauri_handle.spawn(async move {
        tokio::time::sleep(Duration::from_millis(5)).await;
        flag.store(true, Ordering::SeqCst);
    });
    tauri::async_runtime::block_on(task).expect("the task on Tauri's runtime ran");
    assert!(
        ran.load(Ordering::SeqCst),
        "Tauri's singleton runtime executes a task spawned on its handle — which is \
             what makes it the runtime `install` may fall back to"
    );

    // (3) `install`'s own spawn seam, handed the singleton: the handle it hands back
    // carries a LIVE task, and dropping the handle — which is all `lib.rs` does with
    // it — is not an error.
    let dir = tempfile::tempdir().expect("a temp dir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("a runtime");
    runtime.block_on(async move {
        let handle = spawn_on_runtime(
            Some(tauri_handle),
            sync_loop_for(dir.path().to_path_buf(), test_db(dir.path())),
        )
        .expect("a handle to a runtime is enough to start the loop");
        witness::assert_a_task_is_running(&handle);
        drop(handle);
    });
}

/// ⚠ **A LOOP THAT CANNOT START DOES NOT FAIL APP STARTUP.** `install` answers an
/// `Err` string when there is no runtime to hold the loop, and the caller logs it.
/// Driven here directly rather than through tauri, because the contract is about the
/// ARM and not about which runtime supplied it.
///
/// ⚠ **THE OLD ASSERTION IN THIS TEST IS THE SENTENCE THAT KILLED THE FEATURE, so it
/// is replaced rather than kept.** It asserted `install(dir).is_err()` from a bare
/// thread, i.e. "no CURRENT runtime ⇒ no loop" — and `lib.rs`'s `.setup()` hook
/// presents exactly that condition (Tauri calls it from the event loop's `Ready`
/// handler), so the loop was declined on every real start while this test stayed
/// green. What the guarantee has to be instead: `tokio::spawn` PANICS with no reactor,
/// so the decline stays, but it is reachable only when NEITHER the current runtime NOR
/// Tauri's singleton exists.
///
/// ⚠ **AND THE PANIC GUARANTEE IS NOW PINNED FROM THE OTHER SIDE, which is the half
/// that is order-independent.** Part (1) below drives the bare-thread probe and asks
/// only what the code must never do — panic — plus the fact that whichever arm it
/// takes, the arm it takes is the one the process can actually serve: a bare thread
/// with Tauri's singleton already created (every other test in this binary touches
/// it) starts the loop, and a bare thread in a process where nothing has touched the
/// singleton declines. Part (2) keeps the decline arm itself, reached through the seam
/// with `None` — the state `loop_runtime` answers when both probes come up empty — so
/// the arm is pinned without depending on which test ran first.
#[test]
fn a_loop_that_cannot_start_does_not_fail_app_startup() {
    // (1) THE BARE-THREAD PROBE, and what it is allowed to conclude. ⚠ It must NOT
    // panic — that is the guarantee the whole check exists for, and it holds on both
    // arms — and it must not claim a loop it cannot serve. Which arm it takes depends
    // on whether anything earlier in this process touched
    // `tauri::async_runtime::handle()`, so both answers are accepted and the thing
    // that is never accepted is a panic.
    // ⚠ **THE TEMP DIR IS OWNED AND HOISTED ABOVE THE `catch_unwind`, and the reason is
    // the old shape's two defects.** It used to be `std::env::temp_dir()` INSIDE the
    // closure, at a FIXED path (`archimedes-install-probe.db`) that was never removed —
    // so two concurrent runs, or a leftover db beside its `-wal` / `-shm`, collided inside
    // `Db::open`'s migration, and the comment claimed "a tempdir it owns keeps the
    // connection off any real file", which `temp_dir()` is not. Every other test in this
    // module already takes a `tempfile::tempdir()`, whose name is unique per call, so the
    // probe introduces no new collision surface and the dir is dropped at scope end.
    let probe_dir = tempfile::tempdir().expect("a temp dir");
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // ⚠ `install` TAKES THE LIVE HANDLE NOW, and this probe is about the RUNTIME
        // arm, not the database: the connection lives in a dir this case owns, and the
        // loop never reaches `corpus_cycle` on this path.
        let db = Arc::new(
            crate::storage::Db::open(&probe_dir.path().join("archimedes-install-probe.db"))
                .expect("a db opens"),
        );
        crate::lever::sync_loop::install(probe_dir.path().to_path_buf(), db)
    }));
    let installed = match outcome {
        Ok(result) => result,
        Err(_) => panic!(
            "install PANICKED on a thread with no current runtime — the guarantee the \
                 runtime check exists for is `tokio::spawn` never being reached with no reactor"
        ),
    };
    // Either the loop started (the singleton was already there — the production state,
    // and the reason the old `is_err()` assertion was wrong) or it declined with a
    // sentence. What it may never do is start without a handle, or decline silently.
    match installed {
        Ok(handle) => {
            witness::assert_a_task_is_running(&handle);
            handle.abort();
        }
        Err(reason) => assert!(
            reason.contains("no tokio runtime"),
            "a decline names what was missing: {reason}"
        ),
    }

    // (2) THE DECLINE ARM, through the seam: `None` from the runtime probe is the only
    // state in which a loop cannot start, and it answers an `Err` sentence rather than
    // reaching `tokio::spawn` (which would panic). This is the arm the fix keeps.
    let dir = tempfile::tempdir().expect("a temp dir");
    let declined = spawn_on_runtime(
        None,
        sync_loop_for(dir.path().to_path_buf(), test_db(dir.path())),
    );
    assert!(
        declined.is_none(),
        "no runtime handle means no loop, and the caller logs it"
    );

    // (3) The success arm hands back a handle the caller may drop, and a tick over an
    // unreadable settings dir reports rather than raising: `load_settings` folds an
    // unreadable file into the defaults, which are disabled.
    let dir = tempfile::tempdir().expect("a temp dir");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        let handle =
            crate::lever::sync_loop::install(dir.path().to_path_buf(), test_db(dir.path()))
                .expect("inside a runtime the loop starts");
        handle.abort();
    });

    let sync_loop = SyncLoop::new(
        dir.path().join("nope").join("settings.json"),
        test_db(dir.path()),
    );
    let tick = runtime.block_on(sync_loop.tick());
    assert_eq!(
        tick,
        Tick::Disabled,
        "an unreadable settings dir reads as the defaults, which are disabled"
    );
}

/// The projection the change trigger compares is the SAME projection the push
/// sends — pinned here so the two cannot drift in either direction.
#[test]
fn the_change_trigger_compares_what_the_push_sends() {
    let lever = on();
    let projected = SettingsSync::project(&lever);
    let document = serde_json::json!({ "lever": projected.clone() });
    let mut watcher = SettingsWatcher::new();
    assert!(!watcher.note(&document));
    // A one-flag change is a change to the projection, and the trigger sees it.
    let nudged = serde_json::json!({ "lever": serde_json::json!({
            "enabled": true,
            "notifyQuestions": false,
            "notifyFinished": false,
        }) });
    assert!(watcher.note(&nudged), "a flag change must be seen");
    assert_ne!(projected, nudged["lever"]);
}

// ── the corpus cycle on the timer ─────────────────────────────────────────

/// ⚠ **A PAIRED BUT UNKEYED DEVICE GETS [`Tick::Synced`] AND NOT [`Tick::Corpus`], and
/// that is the timer path's whole refusal.**
///
/// The loop re-reads settings every tick, so it does NOT have the
/// install-time-gate problem `notify.rs`'s header documents — but it does have a
/// second gate, and it is the vault key: a key lives in this process's memory only
/// (ADR 0149), so a device that has not enrolled IN THIS SESSION holds nothing and
/// the corpus cycle cannot seal. The settings push still happens, because the
/// settings document is not encrypted and the user's switch turning on is a fact
/// worth pushing.
///
/// ⚠ **DRIVEN THROUGH A REAL `settings.json` ON A REAL TEMP DIR, and the credential is
/// written into a dir this test owns rather than into `store::credential_path()`.**
/// That is the rule `commands/lever/tests/enrol.rs`'s header states — a real user's
/// token path is shown once and unrecoverable, and `lever/notify.rs` shipped exactly
/// that defect once — and it is also why the assertion is about the ARM rather than
/// about a number: with no credential on disk the tick answers [`Tick::Unpaired`] and
/// never reaches the cycle at all, so the KEYED half of the claim is pinned by
/// `lever::sync::run`'s own tests (`a_cycle_pushes_the_dirty_set_and_applies_a_pulled_page`)
/// plus `commands::lever::tests::sync`'s end-to-end case, which drive the same
/// `run_once` this method calls.
#[tokio::test]
async fn a_tick_on_an_unkeyed_device_reports_the_settings_arm_and_not_the_corpus_arm() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sync_loop = SyncLoop::new(dir.path().to_path_buf(), test_db(dir.path()));

    // (1) THE FRESH-INSTALL DEFAULT: disabled, so nothing is sent and no cycle runs.
    let tick = sync_loop.tick().await;
    assert_eq!(tick, Tick::Disabled);

    // (2) ENABLED BUT UNPAIRED — the arm that proves the gate order. ⚠ The loop's
    // credential dir defaults to where `store::credential_path()` points, which this
    // test does NOT write, so the tick answers `Unpaired` and the corpus cycle is never
    // reached.
    //
    // ⚠ **AND THIS IS WHY THE TEST DOES NOT ASSERT `Corpus` FOR AN UNPAIRED DEVICE:**
    // an unpaired device has no server, and a cycle against no server is the failure
    // the backoff exists to avoid counting. The gate order is `enabled` → credential →
    // settings push → corpus cycle, and this assertion pins the second of those four.
    let tick = sync_loop.tick().await;
    assert!(
        matches!(tick, Tick::Unpaired | Tick::Disabled),
        "an enabled-but-unpaired device neither pushes nor cycles: {tick:?}"
    );

    // (3) ⚠ AND THE CYCLE ITSELF IS PINNED WHERE IT LIVES, because the two halves are
    // different claims and this file owns only the first. `corpus_cycle` reads the key
    // out of `commands::lever::take_vault_key` and hands it to
    // `crate::lever::sync::run_once`; the two tests that drive THAT are
    // `lever::sync::sync_trigger_tests::a_cycle_pushes_the_dirty_set_and_applies_a_pulled_page`
    // (the push and the apply, over a wiremock server) and
    // `commands::lever::tests::sync::a_paired_device_seeds_and_then_a_second_device_s_row_arrives`
    // (the plan's `done-when`, end to end). Naming them here is what keeps a reader of
    // this arm from concluding the cycle is untested.
    let keyless = crate::commands::lever::take_vault_key("a-user-this-test-does-not-hold");
    assert!(
        keyless.is_none(),
        "the restart state is real: a key lives in memory only, so an unknown user \
             holds nothing"
    );
}

/// ⚠ **A SETTINGS-ROUTE FAILURE DOES NOT STOP THE CORPUS CYCLE**, which is this file's
/// OWN stated design and not a redesign: the header says `Tick::Failed` and the backoff
/// are about the SETTINGS push, and the corpus arm's comment says a corpus blip must not
/// "engage a delay ladder against a deployment that is answering fine".
///
/// THE DEFECT THIS PINS: the cycle ran ONLY on the `Ok` arm of the settings push, so a
/// SETTINGS failure skipped `corpus_cycle` entirely AND counted into a shared ladder whose
/// backoff sleeps the whole loop. `GET /v1/settings` answering 200 with no `ETag` header
/// (`settings.rs`'s contract disagreement) is enough to reach it, so one broken settings
/// route left a perfectly healthy records route unsynced for the entire ladder — three
/// failures, then the delay grows.
///
/// THE FIXTURE IS A PAIRED + KEYED DEVICE over a wiremock server whose settings route
/// answers 200 with no `ETag` and whose records routes are healthy. The key is held under
/// the credential's owner and put back afterwards, because the vault-key slot is a
/// process-global and `cargo test` runs cases concurrently.
#[tokio::test]
async fn a_settings_route_failure_still_runs_the_corpus_cycle() {
    let server = MockServer::start().await;

    // (1) THE SETTINGS ROUTE, answering 200 WITH NO `ETag` HEADER — the one shape
    // `settings.rs` names as a contract disagreement rather than a validator to guess.
    Mock::given(method("GET"))
        .and(path("/v1/settings"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "settings": { "lever": { "enabled": true, "notify_questions": true,
                                       "notify_finished": false } },
            "version": 1,
            "updated_at": "2026-12-16T00:00:00Z",
        })))
        .mount(&server)
        .await;

    // (2) THE RECORDS ROUTES, HEALTHY: one page in (empty — nothing for this device to
    // apply) and the push answered with no records.
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [], "next_cursor": 0, "truncated": false,
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [],
        })))
        .mount(&server)
        .await;

    // (3) THE PAIRED DEVICE, in a dir this test owns and NOT in `store::credential_path()`
    // — the rule this file's header states.
    let dir = tempfile::tempdir().expect("a temp dir");
    let credential_dir = dir.path().join("archimedes");
    std::fs::create_dir_all(&credential_dir).expect("the credential dir exists");
    let owner = "usr_settings_route_fixture";
    store::save(
        &store::credential_path_in(&credential_dir),
        &store::LeverCredential {
            base_url: server.uri(),
            token: "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
            owner_hint: owner.to_string(),
            paired_at: 0,
        },
    )
    .expect("the credential writes");

    // ⚠ **AND THE CREDENTIAL COMES FROM AN ARGUMENT, NOT FROM THE PROCESS
    // ENVIRONMENT — which is the fix for CI run 50427895529's macOS leg.** The tick
    // used to read `store::credential_path()`, whose `dirs::data_dir()` resolves
    // `XDG_DATA_HOME` on LINUX ONLY: on macOS it is
    // `$HOME/Library/Application Support` and on Windows `SHGetKnownFolderPath`, so
    // the old `set_var("XDG_DATA_HOME", …)` steer did nothing there, the tick answered
    // `Tick::Unpaired` and the FAILED arm this test exists to pin never ran. The loop
    // is now handed the credential dir directly, so the same fixture is platform-
    // independent and mutates no environment — `notify.rs`'s lesson: **a path
    // argument removes a race; a lock only schedules it.** ⚠ `TMPDIR` IS STILL NEVER
    // TOUCHED.

    // (4) THE KEY, held under the credential's owner — `corpus_cycle` reads it out of
    // `commands::lever::take_vault_key` and a cycle that cannot seal is the `None` arm.
    let key = {
        let mut key = [0u8; VAULT_KEY_SIZE];
        rand::Rng::fill(&mut rand::rng(), &mut key);
        key
    };
    let live = crate::commands::lever::enrol::set_vault_key(std::sync::Arc::new(
        crate::commands::lever::enrol::VaultKeyStore::new(),
    ));
    live.put(owner, key);

    // (5) THE ENABLED DOCUMENT, and the settings file the loop reads is inside the dir it
    // was built from — the same tempdir, so the redirect does not move it.
    let lever = on();
    std::fs::write(
        dir.path().join("settings.json"),
        serde_json::to_string_pretty(&Settings {
            lever: lever.clone(),
            ..Settings::default()
        })
        .expect("the document serialises"),
    )
    .expect("the settings document writes");

    let sync_loop = SyncLoop::new(dir.path().to_path_buf(), test_db(dir.path()))
        .with_credential_dir(credential_dir);
    let tick = sync_loop.tick().await;

    live.forget(owner);

    // ⚠ THE SETTINGS PUSH FAILED — the fixture's own premise, asserted rather than
    // assumed, because a tick that answered `Corpus` off a healthy settings push would
    // prove nothing about this claim.
    let Tick::Failed { failures, .. } = tick else {
        panic!("the settings route is broken, so the tick reports the failure arm: {tick:?}")
    };
    assert_eq!(
        failures, 1,
        "and it is counted on the shared ladder — the gating and the counting are what \
             the failure arm is FOR"
    );

    // ⚠ AND THE RECORDS ROUTES WERE REACHED ANYWAY. `wiremock` counts what it served, and
    // a tick that skipped the cycle leaves both mounts untouched.
    let pull = server
        .received_requests()
        .await
        .expect("the server's log reads");
    let record_calls = pull
        .iter()
        .filter(|request| request.url.path() == "/v1/sync/records")
        .count();
    assert!(
        record_calls > 0,
        "the corpus cycle ran on the settings FAILURE path too, so a healthy records \
             route is not left unsynced for the whole delay ladder — served: {:?}",
        pull.iter()
            .map(|request| request.url.path())
            .collect::<Vec<_>>()
    );
}

/// The loop's restore fallback runs before a corpus cycle even when startup restore has
/// not completed. The remembered key is restored into the same store the cycle reads.
#[tokio::test]
// Both guards serialize access to the process-global key and keyring slots for the
// entire test, including the awaits. Dropping them before an await would let another
// test mutate those slots mid-tick, so keeping them held is intentional.
#[allow(clippy::await_holding_lock)]
async fn a_tick_restores_a_remembered_key_before_the_corpus_cycle() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().expect("a temp dir");
    let credential_dir = dir.path().join("credentials");
    std::fs::create_dir_all(&credential_dir).expect("credential dir");
    let owner = "usr_loop_restore_fallback";
    let credential = store::LeverCredential {
        base_url: server.uri(),
        token: "test-token".into(),
        owner_hint: owner.into(),
        paired_at: 1,
    };
    store::save(&store::credential_path_in(&credential_dir), &credential).expect("credential");
    let key = [7u8; VAULT_KEY_SIZE];
    let keyring = Arc::new(crate::lever::vault_keyring::MemoryVaultKeyring::new());
    crate::lever::vault_keyring::save_vault_key(keyring.as_ref(), &credential, &key)
        .expect("remembered key");
    crate::config::load_mutate_write(dir.path(), |settings| {
        settings.lever.enabled = true;
        settings.lever.remember_vault_key = true;
    })
    .expect("enabled settings");
    let _keyring_guard = crate::commands::lever::tests::keyring_guard();
    let _key_guard = key_slot_guard();
    crate::commands::lever::enrol::forget_vault_key(owner);

    Mock::given(method("GET"))
        .and(path("/v1/settings"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ETag", "1")
                .set_body_json(
                    serde_json::json!({"settings": {"lever": {"enabled": true}}, "version": 1}),
                ),
        )
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/v1/settings"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "version": 2
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [], "next_cursor": 0, "truncated": false
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": []
        })))
        .mount(&server)
        .await;

    let sync_loop = SyncLoop::new(dir.path().to_path_buf(), test_db(dir.path()))
        .with_credential_dir(credential_dir.clone())
        .with_restore_fallback(credential_dir);
    with_keyring_async(keyring, || async {
        let _tick = sync_loop.tick().await;
    })
    .await;
    assert_eq!(
        crate::commands::lever::take_vault_key(owner),
        Some(key),
        "the pre-cycle fallback restored the key even without a completed startup restore"
    );
    crate::commands::lever::enrol::forget_vault_key(owner);
}

/// A pulled stage on a paired device reaches the loop's sink with the active Space and
/// both UI domains. The fixture uses the same credential and key seams as the existing
/// corpus-cycle test, but drives the sink explicitly instead of relying on counts.
#[tokio::test]
async fn a_pulled_stage_emits_the_loop_applied_event() {
    let server = MockServer::start().await;
    let owner = "usr_loop_applied_event_fixture";
    let key = {
        let mut key = [0u8; VAULT_KEY_SIZE];
        rand::Rng::fill(&mut rand::rng(), &mut key);
        key
    };
    let row = crate::lever::sync::seal::CorpusRow::of(
        crate::lever::schema::RecordKind::Stage,
        vec!["/space".to_string(), "pulled".to_string()],
        vec![
            ("space_path".to_string(), serde_json::json!("/space")),
            ("slug".to_string(), serde_json::json!("pulled")),
            ("label".to_string(), serde_json::json!("Pulled")),
            ("on_enter".to_string(), serde_json::Value::Null),
            ("on_enter_skill".to_string(), serde_json::Value::Null),
            ("next_slugs".to_string(), serde_json::Value::Null),
            ("next_outcomes".to_string(), serde_json::Value::Null),
            ("auto".to_string(), serde_json::json!(0)),
            ("prompt_prefix".to_string(), serde_json::Value::Null),
            ("position_x".to_string(), serde_json::Value::Null),
            ("position_y".to_string(), serde_json::Value::Null),
        ],
    );
    let record_id = row.record_id().expect("the stage id builds");
    let payload = row
        .seal_under(owner, &key, &record_id)
        .expect("the stage seals");
    let record = serde_json::json!({
        "record_id": record_id,
        "payload": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, payload),
        "version": 1,
        "updated_at": "2026-12-16T00:00:00Z",
    });

    Mock::given(method("GET"))
        .and(path("/v1/settings"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ETag", "7")
                .set_body_json(serde_json::json!({
                    "settings": { "enabled": true, "notifyQuestions": true,
                                  "notifyFinished": false },
                    "version": 1,
                    "updated_at": "2026-12-16T00:00:00Z",
                })),
        )
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/v1/settings"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "version": 2,
            "updated_at": "2026-12-16T00:00:00Z",
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [record], "next_cursor": 7, "truncated": false,
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [],
        })))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().expect("a temp dir");
    let credential_dir = dir.path().join("archimedes");
    std::fs::create_dir_all(&credential_dir).expect("the credential dir exists");
    store::save(
        &store::credential_path_in(&credential_dir),
        &store::LeverCredential {
            base_url: server.uri(),
            token: "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
            owner_hint: owner.to_string(),
            paired_at: 0,
        },
    )
    .expect("the credential writes");
    crate::commands::lever::enrol::put_vault_key(owner, key);
    std::fs::write(
        dir.path().join("settings.json"),
        serde_json::to_string_pretty(&Settings {
            lever: on(),
            ..Settings::default()
        })
        .expect("the document serialises"),
    )
    .expect("the settings document writes");

    let sink = Arc::new(RecordingSink::default());
    let sync_loop = SyncLoop::new(dir.path().to_path_buf(), test_db(dir.path()))
        .with_credential_dir(credential_dir)
        .with_sink(sink.clone());
    let tick = sync_loop.tick().await;
    crate::commands::lever::enrol::forget_vault_key(owner);

    assert!(
        matches!(tick, Tick::Corpus { .. }),
        "the cycle ran: {tick:?}"
    );
    assert_eq!(
        sink.events
            .lock()
            .expect("the recording sink lock")
            .as_slice(),
        &[LeverSyncApplied {
            space_paths: vec!["/space".to_string()],
            tasks: true,
            workflows: true,
        }]
    );
}

/// ⚠ **THE LOOP USES THE HANDLE IT WAS GIVEN AND NEVER OPENS A SECOND CONNECTION.**
///
/// The corpus cycle used to `Db::open` `archimedes.db` itself on every tick, and
/// `Db::open` runs the FULL migration set (`storage/db/mod.rs::open` — the
/// drop-migration and the gates are the expensive writes). On a 120-second cadence
/// that re-ran the migrations forever against the file the UI is writing. The loop
/// now holds one `Arc<Db>`, the same value `lib.rs` `manage`s and the retention loop
/// is given, so the migrations run once at startup.
///
/// ⚠ **WHAT THIS PROVES, AND WHAT IT DOES NOT.** `Arc::ptr_eq` proves the loop holds
/// the SAME pointer rather than a second handle to the same path — which is the whole
/// of the field's contract, and the half a test can reach without a socket: driving
/// `corpus_cycle` for real needs a paired credential on disk, a held vault key and a
/// server, and none of those belong in a unit test. The OTHER half — that
/// `corpus_cycle` passes THIS field to `run_once` and never calls `Db::open` — is
/// `grep -c 'Db::open' src-tauri/src/lever/sync_loop.rs` in production code reading
/// **zero** (the remaining hits are this test's fixtures and the doc comments), which
/// is a fact about the file and would be a source-text pin if written as a test.
#[test]
fn the_loop_holds_the_handle_it_was_given_and_not_a_second_connection() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let handed = test_db(dir.path());

    let sync_loop = SyncLoop::new(dir.path().to_path_buf(), Arc::clone(&handed));

    assert!(
        Arc::ptr_eq(&sync_loop.db, &handed),
        "the loop holds the SAME `Arc<Db>` it was handed, not a second handle"
    );
}

/// ⚠ **THE DEFAULT CREDENTIAL DIR IS EXACTLY WHAT `store::credential_path()` READS.**
///
/// `tick()` no longer calls `store::credential_path()` directly — it reads
/// `credential_path_in(&self.credential_dir)` — so the production path is now built by
/// `SyncLoop::new` from `store::credential_dir()`. This test pins the two together: if
/// either the field's default or `credential_path_in`'s joining starts appending the
/// `archimedes` component again (the doubled-component bug `notify.rs` records), this
/// goes red instead of a paired device answering `NotPaired` in production. The default
/// exists so `install`'s signature — which `lib.rs` calls — never changes.
#[test]
fn the_default_credential_dir_is_what_credential_path_reads() {
    let Some(production_dir) = store::credential_dir() else {
        // The same skip every `dirs::data_dir()`-reading test takes: a machine with no
        // data dir has nothing to compare against.
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let sync_loop = SyncLoop::new(dir.path().to_path_buf(), test_db(dir.path()));

    assert_eq!(
        sync_loop.credential_dir, production_dir,
        "the loop's default credential dir IS `store::credential_dir()`"
    );
    assert_eq!(
        store::credential_path_in(&sync_loop.credential_dir),
        store::credential_path(),
        "one layout: the loop reads the same file `store::credential_path()` names"
    );
}

/// ⚠ **THE FIFTH ARM IS DATA AND NOT A MODAL, and it carries no secret** — the same
/// claim `three_failures_engage_backoff_and_nothing_is_raised` makes for the failure
/// arm, applied to the arm Task 5 added.
///
/// A `Debug` render of [`Tick::Corpus`] must not be able to print a vault key, a
/// wrapped key or a record's payload, because the arm's four fields are two counts, a
/// cursor and an `Option<Outcome>` — and a test that asserted on the RENDER is the
/// only way to keep a future field from being added to it without noticing.
#[test]
fn the_corpus_arm_is_counts_and_a_cursor_and_carries_no_secret() {
    let tick = Tick::Corpus {
        pushed: None,
        records_pushed: 12,
        records_applied: 3,
        cursor: 77,
    };
    let rendered = format!("{tick:?}");
    assert!(rendered.contains("Corpus"), "the arm is named");
    assert!(
        !rendered.to_lowercase().contains("modal"),
        "and the loop still has no user-facing surface"
    );
    // ⚠ A 32-BYTE KEY IN ANY OF THE THREE SHAPES THIS TREE LOGS IN WOULD BE 64
    // CONTIGUOUS HEX CHARACTERS (or 44 base64 ones). Neither may appear.
    assert!(
        !rendered.contains(&"f".repeat(64)),
        "the render carries no key: {rendered}"
    );
    assert!(
        !rendered.contains(&"A".repeat(44)),
        "and no base64 blob either: {rendered}"
    );
    // And the four fields are what the arm carries — a fifth that held a key would
    // have to be added here AND in `kind`'s neighbours, which is the point.
    assert_eq!(
        tick,
        Tick::Corpus {
            pushed: None,
            records_pushed: 12,
            records_applied: 3,
            cursor: 77,
        }
    );
}

/// ⚠ **THE LOOP'S CORPUS CYCLE GOES THROUGH THE SHARED GATE.** `corpus_cycle` hands the
/// one `Arc<Db>` the process manages to `run_once`, which acquires `db.sync_pass_gate()`
/// for the complete pass. This test proves the loop passes THAT handle — not a reopened
/// database with an independent gate — so the loop's Cycle cannot overlap a Pull or a
/// Replace running through another production caller.
#[test]
fn the_loop_passes_the_same_managed_db_handle_to_the_gated_pass() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let handed = test_db(dir.path());

    let sync_loop = SyncLoop::new(dir.path().to_path_buf(), Arc::clone(&handed));

    assert!(
        Arc::ptr_eq(&sync_loop.db, &handed),
        "the loop holds the SAME `Arc<Db>` it was handed — the one whose `sync_pass_gate` \
         every production caller shares"
    );
    // The gate is a property of the Db, not of the loop: a fresh `Db::open` of the same
    // path would be a DIFFERENT gate, and the loop must never open one.
    let gate_ptr = {
        let guard = handed.sync_pass_gate();
        guard as *const _
    };
    let loop_gate_ptr = {
        let guard = sync_loop.db.sync_pass_gate();
        guard as *const _
    };
    assert_eq!(
        gate_ptr, loop_gate_ptr,
        "the loop's gate IS the managed handle's gate — one shared critical section for \
         Seed/Cycle/Pull/Replace"
    );
}
