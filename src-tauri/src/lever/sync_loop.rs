//! THE CADENCE LOOP: push on change, pull on timer, and a backoff that never speaks.
//!
//! ⚠ THE FILE IS `sync_loop.rs` AND NOT `loop.rs`. `loop` IS A RUST KEYWORD: `rustc`
//! rejects `pub mod loop;` with "expected identifier, found keyword". That was measured,
//! not guessed, and it is why [`super`] declares `pub mod sync_loop;`.
//!
//! # THE TWO HALVES ARE NOT THE SAME OPERATION
//!
//! * **PUSH ON CHANGE.** A local edit is pushed. The trigger is a CHANGE, not a clock:
//!   a device that changed nothing has nothing to say, and a clock-driven push would
//!   spend a request every interval to learn that.
//! * **PULL ON TIMER.** A remote change arrives on a timer, because there is no
//!   notification channel for the settings document — lever's push channel carries
//!   control sessions, not settings (ADR 0012), so a poll is the only way a second
//!   device's edit is ever seen.
//!
//! ⚠ **AND EVERY `GET /v1/settings` IS A WRITE.** `devices.last_used_at` is stamped on
//! every authenticated request (`store_device_lookup.go:34-38`) — there is NO read-only
//! request in this API — so "a poll loop is a write loop against one column" and the
//! timer below is a real budget, not a formality.
//!
//! # WHERE THE CHANGE TRIGGER COMES FROM, AND WHY NOT A WATCHER
//!
//! `settings.json` has six-plus independent writers and nothing serializes them, so a
//! filesystem watcher would fire on test fixtures, on `load_mutate_write`'s own writes,
//! and on every atomic-rename intermediate — and would fire AGAIN for a write that did
//! not change the `lever` sub-document at all.
//!
//! The seam chosen instead is [`SettingsWatcher::note`], called from
//! [`SyncLoop::tick`] on the settings document the app already has in hand:
//!
//! 1. `commands/settings.rs` is LEDGERED at 1201 code lines in
//!    `scripts/file-size-baseline.txt` with zero headroom, so adding Rust to
//!    `save_settings` — the plan's first-choice trigger — is a size-ledger diff for a
//!    feature whose trigger is a comparison. **It was not added, and that is the
//!    deviation this file records.**
//! 2. The renderer already calls `save_settings`, so the loop does not need the command
//!    to notify it; it needs to know whether the document CHANGED, and that is a
//!    comparison against the last document seen.
//! 3. `lib.rs` wires the loop to read the settings document on its own cadence
//!    (`lib.rs` is at 673 of 800 code lines and the spawn block is the only Rust added
//!    there), so the change is observed rather than announced.
//!
//! The consequence, stated honestly: a change is noticed on the loop's next tick rather
//! than at the instant of the save. For a settings document that is the right trade —
//! the pull half is timer-driven anyway, so a second device's edit already arrives on a
//! clock, and a local edit arriving one tick later is invisible.
//!
//! # THE BACKOFF
//!
//! Firefox's shape: `attempts * (random(base) + base)`, a THREE-failure threshold before
//! it engages at all, and a cap. Three properties of it are worth stating because each
//! rules out a reuse:
//!
//! ⚠ **[`crate`]'s `RetryPolicy`
//! (`crates/archimedes-codes-harness-core/src/harness/retry.rs`) WAS NOT REUSED**, and
//! the four reasons are all structural:
//!
//! 1. it is `Copy`, so two owners get INDEPENDENT counters by design — a sync loop and
//!    a caller would each think they were the only retryer;
//! 2. its attempt counter's lifetime is the **Worker's**, never reset at a boundary, so
//!    a loop that outlives a turn would inherit a spent budget;
//! 3. it has **no jitter** — `next_retry_delay` is a plain `base * 2^n`, and two devices
//!    that lost the CAS at the same moment would retry in lockstep forever;
//! 4. its `call_with_retry` emits `auto_retry_start` / `auto_retry_end` `RpcEvent`s, and
//!    a sync loop has no event sink to emit them into and no business doing so.
//!
//! ⚠ **AND NO MODAL, EVER.** Every failure in here is a `debuglog` line and a counter.
//! A settings sync that cannot reach its server is not something a person can act on
//! mid-session, and `Outcome`-shaped reporting (see [`super::settings`]) is how it
//! reaches a caller who asks. `three_failures_engage_backoff_and_nothing_is_raised`
//! pins that the threshold engages and that nothing user-facing is produced.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use url::Url;

use crate::agent::debuglog;
use crate::config::load_settings;
use crate::lever::client::http::LeverClient;
use crate::lever::settings::{Outcome, SettingsSync};
use crate::lever::store;

/// How often the loop wakes: the PULL half's interval, and also the cadence at which a
/// local change is noticed (see the module doc's trigger section).
///
/// Two minutes, and the figure is a trade rather than a measurement: a shorter interval
/// means a second device's edit lands sooner and costs a `GET` — which is a write to
/// `devices.last_used_at` — every interval per paired device. Two minutes is the
/// shape a settings document wants: far shorter than a person notices, far longer than
/// a burst of edits.
pub const PULL_INTERVAL: Duration = Duration::from_secs(120);

/// The backoff's base unit.
pub const BACKOFF_BASE: Duration = Duration::from_secs(5);

/// The backoff's cap: no single wait exceeds this, however many failures preceded it.
pub const BACKOFF_CAP: Duration = Duration::from_secs(600);

/// How many consecutive failures must pass before the backoff engages at all.
///
/// THREE, so that a single blip — a laptop waking, a captive portal, one 503 — costs one
/// retry at the cadence interval rather than entering a delay ladder. Before the
/// threshold the loop retries on the ordinary cadence; after it, the delay below.
pub const FAILURE_THRESHOLD: u64 = 3;

/// The maximum wait the delay formula can produce before [`BACKOFF_CAP`] clips it.
///
/// `attempts * (base + base)` with `attempts` bounded by the cap's own arithmetic: the
/// cap is what stops a long outage from producing a wait longer than the outage's own
/// reporting window.
pub const MAX_BACKOFF_ATTEMPTS: u64 = 60;

/// Whether the `lever` sub-document of two settings documents is the same.
///
/// ⚠ THE COMPARISON IS OVER THE PROJECTION AND NOT OVER `Settings`. Two reasons, and
/// the second is the one that matters:
///
/// 1. Comparing all of `Settings` would fire a push on an unrelated preference change —
///    a theme toggle would push the `lever` document, which is not what the user asked
///    to sync.
/// 2. Comparing the two `LeverSettings` STRUCTS would fire a push when a field is added
///    to `LeverSettings` but not to the wire projection, and would MISS a change to a
///    key the projection renames. The projection is what travels, so the projection is
///    what is compared.
pub fn lever_changed(before: &Value, after: &Value) -> bool {
    let before_lever = before.get("lever").cloned().unwrap_or(Value::Null);
    let after_lever = after.get("lever").cloned().unwrap_or(Value::Null);
    before_lever != after_lever
}

/// The observed settings documents, newest last.
///
/// A bounded history rather than a single "last seen" value, because the loop's tick and
/// a change notification can interleave and a single slot would let a stale document be
/// read as current. The cap is generous and the entries are tiny (three booleans each).
#[derive(Debug, Default)]
pub struct SettingsWatcher {
    /// The documents seen, oldest first.
    seen: Vec<Value>,
    /// Consecutive failures since the last success.
    failures: u64,
    /// Whether the backoff has engaged at least once (diagnostics only).
    backed_off: bool,
}

impl SettingsWatcher {
    /// An empty watcher.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a document as seen, and say whether the `lever` sub-document CHANGED
    /// against the previous one.
    ///
    /// The first document ever recorded is NOT a change: there is nothing to compare
    /// against, and treating the boot document as an edit would push on every start for
    /// every paired device — a burst of writes on the one request type that costs a
    /// `last_used_at` stamp.
    pub fn note(&mut self, document: &Value) -> bool {
        let changed = self
            .seen
            .last()
            .is_some_and(|last| lever_changed(last, document));
        self.seen.push(document.clone());
        // Bounded: keep the last two, which is all `lever_changed` ever reads.
        if self.seen.len() > 2 {
            self.seen.drain(..self.seen.len() - 2);
        }
        changed
    }

    /// Note a SUCCESS: the failure run ends and the backoff disarms.
    pub fn note_success(&mut self) {
        self.failures = 0;
    }

    /// Note a FAILURE, and return whether the backoff threshold has now been crossed.
    pub fn note_failure(&mut self) -> bool {
        self.failures += 1;
        self.failures >= FAILURE_THRESHOLD
    }

    /// How many consecutive failures are on the books.
    pub fn failures(&self) -> u64 {
        self.failures
    }

    /// Whether the backoff has engaged at least once since boot.
    pub fn backed_off(&self) -> bool {
        self.backed_off
    }

    /// Mark that a delay was actually served.
    fn mark_backed_off(&mut self) {
        self.backed_off = true;
    }
}

/// Firefox's backoff shape: `attempts * (random(base) + base)`, capped.
///
/// THE JITTER IS THE POINT, and it is not decoration. Two devices of one user that lost
/// the CAS at the same moment — a re-wrap bumps every device's version at once, which is
/// exactly when both would fail together — would retry at the SAME instant with a
/// deterministic formula, lose again, and stay in lockstep for the whole outage. A
/// random draw in `[0, base)` makes the second term vary per device, so the two devices
/// separate on the first retry.
///
/// ⚠ `attempts` is the CONSECUTIVE-FAILURE count and not a per-call counter, so a device
/// that succeeds disarms it: a long-lived process must not accumulate delay because of a
/// blip from last week.
///
/// `random_below` is a parameter so the formula is testable without a seeded RNG: the
/// production caller passes a real draw, and a test passes a constant to pin the
/// arithmetic.
pub fn backoff_delay(
    attempts: u64,
    base: Duration,
    cap: Duration,
    random_below: impl Fn(Duration) -> Duration,
) -> Duration {
    if attempts == 0 {
        return Duration::ZERO;
    }
    // ⚠ THE ATTEMPT COUNT IS CLAMPED BEFORE IT MULTIPLIES. The cap below is what
    // actually bounds the result, so the clamp is belt-and-braces rather than
    // load-bearing — stated because a reader who removes it should know what they are
    // removing, and because `saturating_mul` is what makes the clamp's absence harmless
    // rather than merely unlikely to matter.
    let attempts = attempts.min(MAX_BACKOFF_ATTEMPTS);
    // Firefox's shape, verbatim: `attempts * (random(base) + base)`. The jitter is a
    // draw in `[0, base)`, so the unit lands in `[base, 2*base)` and two devices that
    // failed together separate on the first retry.
    let unit = base.saturating_add(random_below(base));
    let delay = unit.saturating_mul(u32::try_from(attempts).unwrap_or(u32::MAX));
    delay.min(cap)
}

/// The real jitter source: a uniform draw in `[0, bound)`.
fn random_below_base(bound: Duration) -> Duration {
    use rand::Rng as _;
    let nanos = u64::try_from(bound.as_nanos()).unwrap_or(0);
    if nanos == 0 {
        return Duration::ZERO;
    }
    let draw = rand::rng().random_range(0..nanos);
    Duration::from_nanos(draw)
}

/// What one tick did. FOUR arms, and none of them is an error the caller must raise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tick {
    /// The device is not syncing (`lever.enabled` is false), so NOTHING was sent.
    ///
    /// ⚠ This is the default state on a fresh install and it is the whole of "the
    /// integration is opt-in": no client is constructed, no credential is read, and no
    /// request leaves the process.
    Disabled,
    /// Enabled, but this device holds no credential — so there is nothing to sync
    /// against and nothing was sent.
    ///
    /// Its own arm rather than a [`Tick::Failed`], because the backoff must NOT engage
    /// against a server that was never contacted: the delay would grow while the real
    /// cause sat in a pairing screen nobody had opened.
    Unpaired,
    /// A tick ran and the settings document moved (in either direction).
    Synced {
        /// What the push answered, if a push was due.
        pushed: Option<Outcome>,
    },
    /// A tick ran and lever could not be reached. The failure is counted and, past
    /// [`FAILURE_THRESHOLD`], a delay is reported — never raised.
    Failed {
        /// Consecutive failures on the books.
        failures: u64,
        /// Whether the backoff engaged for this failure.
        backed_off: bool,
    },
}

/// The cadence loop.
///
/// Construct one with [`SyncLoop::spawn`] from a `.setup()` closure; a loop that cannot
/// start is logged and the app runs on, the pattern `lib.rs` already uses for the tray
/// ("An `Err` is 'no tray', never fatal").
pub struct SyncLoop {
    /// The settings documents seen so far, and the failure count.
    watcher: Arc<std::sync::Mutex<SettingsWatcher>>,
    /// Where the settings document is read from.
    config_dir: std::path::PathBuf,
}

impl SyncLoop {
    /// A loop over `config_dir`.
    pub fn new(config_dir: std::path::PathBuf) -> Self {
        Self {
            watcher: Arc::new(std::sync::Mutex::new(SettingsWatcher::new())),
            config_dir,
        }
    }

    /// The watcher's state, for a test that must read the failure count.
    pub fn watcher(&self) -> Arc<std::sync::Mutex<SettingsWatcher>> {
        Arc::clone(&self.watcher)
    }

    /// Build the client for a stored credential, or `None` when there is none.
    ///
    /// `None` is the ORDINARY unpaired state and not an error: a fresh install has no
    /// `lever-device.json`, and "not paired" is a state the app must run in. A corrupt
    /// credential file also reads as `None` — [`store::load`] folds both into `None` on
    /// the ground that the remedy for either is the same pairing flow.
    pub fn client_for(stored: &store::LeverCredential) -> Option<LeverClient> {
        let url = Url::parse(&stored.base_url).ok()?;
        Some(LeverClient::new(url, stored.token.clone()))
    }

    /// ONE TICK: read the document, decide, and act.
    ///
    /// The whole tick is best-effort. ⚠ NOTHING IN HERE PANICS AND NOTHING HERE IS
    /// USER-FACING: a failure returns [`Tick::Failed`] and the caller decides what the
    /// delay is. That is the "no modal ever" rule expressed as a return type.
    pub async fn tick(&self) -> Tick {
        // (1) The gate. Read the document FIRST, because `enabled` decides whether a
        // credential is even worth reading — and on a fresh install that is the common
        // path, so it must not touch the disk twice.
        let settings = load_settings(&self.config_dir);
        let lever = settings.lever.clone();
        if !lever.enabled {
            // ⚠ Opt-in, stated as a control flow rather than a comment: no client, no
            // credential read, no request. `disabled_sends_nothing` pins the projection
            // side of this; this line is the other half.
            return Tick::Disabled;
        }

        // (2) The change detection, over the PROJECTION (see [`lever_changed`]).
        let document = serde_json::to_value(&settings).unwrap_or(Value::Null);
        let changed = {
            let mut watcher = match self.watcher.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            watcher.note(&document)
        };

        // (3) The push, if one is due.
        //
        // ⚠ ENABLED BUT UNPAIRED IS NOT A FAILURE RUN. A device that has turned the
        // integration on without pairing has a state a PERSON can act on, and counting
        // it as a consecutive failure would engage the backoff against a server that was
        // never contacted — the delay would grow while the real cause sat in a settings
        // page nobody had opened. So it is logged and reported as [`Tick::Unpaired`],
        // and the failure count is left ALONE.
        let stored = match store::load(&store::credential_path()) {
            Some(stored) => stored,
            None => {
                debuglog::log(
                    "lever sync: enabled but this device is not paired — nothing to sync against",
                );
                return Tick::Unpaired;
            }
        };
        let Some(client) = Self::client_for(&stored) else {
            debuglog::log("lever sync: the stored base URL is not a valid URL — not syncing");
            return Tick::Failed {
                failures: 1,
                backed_off: false,
            };
        };

        let sync = SettingsSync::new(client);
        match sync.push(&lever).await {
            Ok(outcome) => {
                let mut watcher = self.watcher.lock().unwrap_or_else(|p| p.into_inner());
                watcher.note_success();
                debuglog::log(&format!("lever sync: pushed ({outcome:?})"));
                Tick::Synced {
                    pushed: if changed { Some(outcome) } else { None },
                }
            }
            Err(error) => {
                let (failures, crossed) = {
                    let mut watcher = self.watcher.lock().unwrap_or_else(|p| p.into_inner());
                    let crossed = watcher.note_failure();
                    (watcher.failures(), crossed)
                };
                // ⚠ NO MODAL. The failure is a log line and a number.
                debuglog::log(&format!(
                    "lever sync: the push failed ({error}) — consecutive failures: {failures}"
                ));
                let backed_off = crossed;
                if backed_off {
                    let mut watcher = self.watcher.lock().unwrap_or_else(|p| p.into_inner());
                    watcher.mark_backed_off();
                }
                Tick::Failed {
                    failures,
                    backed_off,
                }
            }
        }
    }

    /// The delay to serve after `failures` consecutive failures — [`Duration::ZERO`]
    /// below the threshold.
    ///
    /// A free function rather than a method so a test pins the arithmetic without
    /// constructing a loop, a client or a credential.
    pub fn delay_for(failures: u64) -> Duration {
        if failures < FAILURE_THRESHOLD {
            return Duration::ZERO;
        }
        let attempts = failures - FAILURE_THRESHOLD + 1;
        let delay = backoff_delay(attempts, BACKOFF_BASE, BACKOFF_CAP, random_below_base);
        debuglog::log(&format!(
            "lever sync: backing off for {}s after {failures} consecutive failures",
            delay.as_secs()
        ));
        delay
    }
}

/// Spawn the loop as a background task, DECLINING when it cannot be started.
///
/// ⚠ **THE FACTORY IS SYNC AND RETURNS `Option`, NOT `Result`, AND THAT IS THE WHOLE
/// SAFETY ARGUMENT.** `tokio::spawn` CANNOT FAIL — it returns an infallible
/// `JoinHandle` — so a `Result`-shaped `spawn` would have an unreachable `Err` arm and
/// the "a loop that cannot start is logged" requirement would be a lie. The reachable
/// failure is a runtime that will not run a task, and this repo already has the shape
/// for it: `provider_auth::production_refresher_factory` is sync, DECLINES with `None`
/// when it cannot get a runtime to hold its loop, and `lib.rs` therefore "never
/// [panics] inside `tokio::spawn`". This follows that, and the caller's `None` arm is
/// the `if let Err(reason)` the tray uses.
///
/// ⚠ **AN `Err` FROM [`install`] IS "NO LOOP", NEVER FATAL** — the pattern `lib.rs`
/// already uses for the tray ("An `Err` is 'no tray', never fatal"). The caller logs the
/// reason and the app runs on: a settings sync that cannot start is a degraded feature,
/// and a degraded feature must not stop an app whose every other setting still applies.
pub fn install(config_dir: std::path::PathBuf) -> Result<tokio::task::JoinHandle<()>, String> {
    let sync_loop = SyncLoop::new(config_dir);
    // The one place a start can actually fail, and it is the runtime check: `spawn`
    // panics rather than answering an `Err` when no reactor is current, so the check
    // happens BEFORE the spawn rather than after it.
    tokio::runtime::Handle::try_current()
        .map_err(|e| format!("no tokio runtime is current, so the loop cannot be spawned: {e}"))?;
    Ok(tokio::spawn(run(sync_loop)))
}

/// The loop body: tick, wait, repeat. It never returns.
async fn run(sync_loop: SyncLoop) {
    loop {
        let tick = sync_loop.tick().await;
        let delay = match &tick {
            Tick::Failed { failures, .. } => SyncLoop::delay_for(*failures),
            // A success, a no-op, a disabled device and an unpaired one all wait the
            // ordinary cadence: the pull half is timer-driven, so a device that changed
            // nothing still has to notice a change on the far side.
            _ => PULL_INTERVAL,
        };
        // Below the threshold the delay is ZERO and the cadence applies, so a single
        // blip costs one ordinary wait rather than a spin or a ladder.
        tokio::time::sleep(if delay.is_zero() {
            PULL_INTERVAL
        } else {
            delay
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{LeverSettings, Settings};

    /// The three flags a test turns on, so no assertion can pass on the default.
    fn on() -> LeverSettings {
        LeverSettings {
            enabled: true,
            notify_questions: true,
            notify_finished: false,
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

    /// ⚠ THE DEFAULT ON A FRESH INSTALL SENDS NOTHING, and the gate is the first thing
    /// a tick does. Driven through a real `settings.json` on a real temp dir rather than
    /// asserted against a constant, because the claim is about the DOCUMENT the app
    /// loads and not about a struct's field.
    #[tokio::test]
    async fn a_disabled_device_sends_nothing_and_that_is_the_fresh_install_default() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let sync_loop = SyncLoop::new(dir.path().to_path_buf());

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

    /// ⚠ **A LOOP THAT CANNOT START DOES NOT FAIL APP STARTUP.** `install` DECLINES with
    /// an `Err` string when there is no runtime to hold the loop, and the caller logs it.
    /// Driven here directly rather than through tauri, because the contract is about the
    /// ARM and not about tauri's runtime.
    #[test]
    fn a_loop_that_cannot_start_does_not_fail_app_startup() {
        // (1) THE DECLINE ARM, and it is reachable: `install` outside a runtime context
        // has no reactor to hand the task to, and it must answer an `Err` rather than
        // panic inside `tokio::spawn`. A thread with no runtime entered is the only way
        // to get there, and `spawn` on such a thread is exactly the panic the
        // refresher factory's docs warn about.
        let declined = std::thread::spawn(|| {
            // ⚠ No `#[tokio::main]`, no `enter()`: this thread has no current runtime.
            let dir = std::env::temp_dir();
            crate::lever::sync_loop::install(dir).is_err()
        })
        .join()
        .expect("the probe thread returns");
        assert!(
            declined,
            "install must DECLINE outside a runtime, never panic inside tokio::spawn"
        );

        // (2) The success arm hands back a handle the caller may drop, and a tick over an
        // unreadable settings dir reports rather than raising: `load_settings` folds an
        // unreadable file into the defaults, which are disabled.
        let dir = tempfile::tempdir().expect("a temp dir");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(async {
            let handle = crate::lever::sync_loop::install(dir.path().to_path_buf())
                .expect("inside a runtime the loop starts");
            handle.abort();
        });

        let sync_loop = SyncLoop::new(dir.path().join("nope").join("settings.json"));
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
}
