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
//!   ⚠ **AND THE TIMER NOW PULLS THE CORPUS TOO, which is the half this file's own header
//!   used to advertise and not perform.** A tick is four steps: the gate, the change
//!   detection, the settings push, and — since Task 5 — ONE CORPUS CYCLE after it, whose
//!   counts come back on [`Tick::Corpus`]. Before that landing the loop pushed the
//!   settings document and stopped, so a second device's edits arrived on nothing but the
//!   next device's own writes. ⚠ **AND THE CYCLE IS FAILURE-BLIND HERE ON PURPOSE**:
//!   `Tick::Failed` and the backoff are about the SETTINGS push, so folding a corpus blip
//!   into it would grow a delay ladder against a deployment that is answering fine. A
//!   cycle that cannot run is a log line and the ordinary cadence.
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
//!    (`lib.rs` is at **697** of 800 code lines and the spawn block is the only Rust
//!    added there — re-measured with `bash scripts/check-lib-size.sh` at the commit that
//!    landed the trigger; the figure this comment used to carry was 673 and it had gone
//!    stale twice, which is why the instrument is named rather than the number trusted),
//!    so the change is observed rather than announced.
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
//! 2. its budget is reset per **prompt** at `begin_turn`, but a settings-sync
//!    loop has no prompt boundary at all and would inherit a spent budget;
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
//!
//! # REMOTE-MODE DURABILITY POLICY
//!
//! This background device `SyncLoop` intentionally **keeps running while the desktop is
//! connected to a Remote target**, so this machine's local corpus and settings stay
//! durable without waiting for a disconnect. Webview `lever-sync-applied` delivery is
//! suppressed while Remote inside [`crate::lever::sync::events::TauriSyncEventSink`]
//! (via `crate::lever::remote::events::with_local`) and guarded on the frontend in
//! `useTaskBoardAutoRefresh`, so local durability sync never disturbs a Remote view.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use url::Url;

use crate::agent::debuglog;
use crate::config::load_settings;
use crate::lever::client::http::LeverClient;
use crate::lever::settings::{Outcome, SettingsSync};
use crate::lever::store;
use crate::lever::sync::{NoopSyncEventSink, SyncEventSink, Trigger};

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
/// ⚠ THE COMPARISON IS OVER THE PROJECTION AND NOT OVER `Settings` OR THE RAW
/// SUB-DOCUMENT. Three reasons, and the last is the one that matters now:
///
/// 1. Comparing all of `Settings` would fire a push on an unrelated preference change —
///    a theme toggle would push the `lever` document, which is not what the user asked
///    to sync.
/// 2. Comparing the two `LeverSettings` STRUCTS would fire a push when a field is added
///    to `LeverSettings` but not to the wire projection, and would MISS a change to a
///    key the projection renames. The projection is what travels, so the projection is
///    what is compared.
/// 3. Comparing the RAW `lever` sub-document would fire a push when a LOCAL-ONLY field
///    changes — `control_enabled` configures THIS device's control plane and is
///    deliberately excluded from [`crate::lever::settings::SettingsSync::project`].
///    Toggling it must not push a document and must not read as a sync change, so the
///    comparison projects each side down to the three synced keys before comparing.
pub fn lever_changed(before: &Value, after: &Value) -> bool {
    // Project each side down to the SYNCED keys only. A local-only field such as
    // `control_enabled` lives in the sub-document but not in the projection, so it
    // cannot move this predicate — which is the whole of "a local switch is not a
    // sync change".
    let project = |doc: &Value| {
        let lever = doc.get("lever").cloned().unwrap_or(Value::Null);
        let mut projected = serde_json::Map::new();
        for key in ["enabled", "notifyQuestions", "notifyFinished"] {
            if let Some(value) = lever.get(key) {
                projected.insert(key.to_string(), value.clone());
            }
        }
        Value::Object(projected)
    };
    project(before) != project(after)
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

/// What one tick did. FIVE arms, and none of them is an error the caller must raise.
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
    /// ⚠ **A tick ran, the settings document moved, AND one corpus cycle ran after it** —
    /// the fifth arm, and the one that makes this file's own header's "PULL ON TIMER"
    /// true rather than aspirational.
    ///
    /// It is a SEPARATE arm rather than a field on [`Tick::Synced`] because the two are
    /// different facts with different costs: `Synced` says a settings document travelled,
    /// and `Corpus` says a page of the user's own data arrived. A caller reporting on a
    /// sync has to be able to say which of them moved, and the counts are the corpus's
    /// own — `pushed`, `applied` and the cursor the pass was left at.
    ///
    /// ⚠ **AND IT CARRIES NO KEY, NO BLOB AND NO RECORD ID**, on the reason
    /// [`SyncOutcome`] states: a type with a field is a thing a logger can render, and
    /// there is no logger in this tree that may hold a password or a key.
    Corpus {
        /// What the settings push answered, if a push was due.
        pushed: Option<Outcome>,
        /// How many records the corpus cycle pushed.
        records_pushed: usize,
        /// How many records the corpus cycle APPLIED — the far side's edits arriving.
        records_applied: usize,
        /// The cursor the cycle was left at.
        cursor: i64,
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
    /// ⚠ **THE LIVE DATABASE HANDLE, AND IT IS A HANDLE RATHER THAN A PATH.** The corpus
    /// cycle used to `Db::open` the file itself on every tick, and `Db::open` runs the
    /// FULL migration set — so a loop on a 120-second cadence re-ran the migrations
    /// against the file the UI is writing, forever. Handing it the one `Arc<Db>` that
    /// `lib.rs` already `manage`s (the same value the retention loop is given) means the
    /// migrations run once, at startup, on the connection everything else uses.
    db: Arc<crate::storage::Db>,
    /// WHERE THE CREDENTIAL FILE LIVES — an ARGUMENT, not a process-global read.
    ///
    /// `tick()` used to call `store::credential_path()`, which resolves
    /// `dirs::data_dir()` and is therefore PLATFORM-VARIABLE: `XDG_DATA_HOME` on
    /// Linux, `$HOME/Library/Application Support` on macOS, `SHGetKnownFolderPath`
    /// on Windows. A test that steered it with `std::env::set_var("XDG_DATA_HOME", …)`
    /// passed on Linux and reddened CI's macOS leg (run 50427895529), and it races
    /// every other test that reads the data dir on the way through. The default is
    /// the production resolution and a test overrides it through
    /// [`with_credential_dir`] — the lesson `notify.rs`'s header records: **a path
    /// argument removes a race; a lock only schedules it.**
    credential_dir: std::path::PathBuf,
    /// Where a completed corpus cycle reports its UI refresh payload.
    sink: Arc<dyn SyncEventSink>,
    /// The credential directory used by the startup-restore fallback.
    restore_credential_dir: Option<std::path::PathBuf>,
}

impl SyncLoop {
    /// A loop over `config_dir` and the live database handle.
    pub fn new(config_dir: std::path::PathBuf, db: Arc<crate::storage::Db>) -> Self {
        Self {
            watcher: Arc::new(std::sync::Mutex::new(SettingsWatcher::new())),
            config_dir,
            db,
            // The PRODUCTION resolution, so `install` and every caller that does not
            // name a credential dir keep reading `store::credential_path()`'s directory
            // — the value is pinned equal to it by
            // `the_default_credential_dir_is_what_credential_path_reads`.
            credential_dir: store::credential_dir().unwrap_or_default(),
            sink: Arc::new(NoopSyncEventSink),
            restore_credential_dir: None,
        }
    }

    /// A loop with an explicit sink for applied corpus changes.
    pub fn with_sink(mut self, sink: Arc<dyn SyncEventSink>) -> Self {
        self.sink = sink;
        self
    }

    /// Enable the startup-restore fallback using this loop's credential directory.
    pub fn with_restore_fallback(mut self, credential_dir: std::path::PathBuf) -> Self {
        self.restore_credential_dir = Some(credential_dir);
        self
    }

    /// Override WHERE the loop reads the credential from.
    ///
    /// Production passes the directory resolved during setup so the loop and the startup
    /// restore fallback use one path. Tests use the same builder with a tempdir. Consumes
    /// `self` so no partially built loop escapes.
    pub fn with_credential_dir(mut self, credential_dir: std::path::PathBuf) -> Self {
        self.credential_dir = credential_dir;
        self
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
        let stored = match store::load(&store::credential_path_in(&self.credential_dir)) {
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

        // ⚠ **THE CLIENT IS BORROWED AND NOT MOVED, because the corpus cycle needs the
        // same one.** `LeverClient` is `Clone` (its only field beyond the URL is a
        // `reqwest::Client`, which is itself an `Arc` over a connection pool), so the
        // settings push keeps its own and the cycle gets the second — one pool, two
        // owners, no second TLS handshake.
        let sync = SettingsSync::new(client.clone());
        let pushed = sync.push(&lever).await;
        // ⚠ **THE GUARD IS IN ITS OWN BLOCK, and the reason is that the
        // corpus cycle below AWAITS.** `std::sync::MutexGuard` is not `Send`,
        // so a guard held across an `await` makes this whole future un-`Send`
        // — and `spawn_on_runtime` hands it to `Handle::spawn`, which requires
        // it. MEASURED: E0277, "future cannot be sent between threads safely …
        // not `Send` as this value is used across an await". The critical
        // section is one field write, so the block costs nothing.
        if pushed.is_ok() {
            let mut watcher = self.watcher.lock().unwrap_or_else(|p| p.into_inner());
            watcher.note_success();
        }
        if let Ok(outcome) = &pushed {
            debuglog::log(&format!("lever sync: pushed ({outcome:?})"));
        }
        // ⚠ **AND NOW THE CORPUS CYCLE, which is what this file's header has been
        // advertising since Task 5 landed.** The settings document is not the
        // user's data: a tick that pushed the document and stopped left a second
        // device's edits to arrive on nothing but the next device's own writes.
        //
        // ⚠ **THE CYCLE RUNS ON A FAILURE-BLIND PATH, and the reason is the
        // asymmetry the backoff exists for.** A corpus failure is counted by the
        // ENGINE's own caller (the panel's `lever_sync_now`, which answers a
        // `Result`), not here: this loop's `Tick::Failed` is about the SETTINGS
        // push, and folding a corpus blip into it would engage a delay ladder
        // against a deployment that is answering fine. So a cycle that cannot run
        // is a log line and the ordinary cadence, exactly like a disabled device.
        //
        // ⚠ **AND THE CYCLE RUNS ON BOTH ARMS OF THE SETTINGS PUSH, which is the
        // same sentence read from the other side.** The cycle used to live inside
        // the `Ok` arm only, so a SETTINGS-ONLY failure — a `GET /v1/settings` that
        // answers 200 with no `ETag` header, a settings 5xx — skipped it entirely
        // AND counted into the shared ladder whose backoff sleeps the WHOLE loop.
        // One broken settings route therefore left a perfectly healthy records
        // route unsynced for the entire ladder, which is the delay ladder this
        // file's header says the corpus side must not engage. The failure count and
        // the opt-in / credential gating above are unchanged: this is about what
        // runs, not about what is counted.
        // A startup restore is asynchronous. Before this cycle can use the key, give
        // the same restore one blocking-worker attempt; `put_if_missing` makes a late
        // startup result unable to overwrite a newer in-memory key.
        if crate::commands::lever::take_vault_key(&stored.owner_hint).is_none() {
            if let Some(credential_dir) = self.restore_credential_dir.clone() {
                let config_dir = self.config_dir.clone();
                if tauri::async_runtime::spawn_blocking(move || {
                    crate::commands::lever::restore_remembered_key_at_startup(
                        &config_dir,
                        &credential_dir,
                    )
                })
                .await
                .is_err()
                {
                    debuglog::log("lever sync: the restore fallback task failed");
                }
            }
        }
        let cycle = self.corpus_cycle(&stored, &client).await;
        match pushed {
            Ok(outcome) => match cycle {
                Some(cycle) => Tick::Corpus {
                    pushed: if changed { Some(outcome) } else { None },
                    records_pushed: cycle.pushed,
                    records_applied: cycle.applied,
                    cursor: cycle.cursor,
                },
                None => Tick::Synced {
                    pushed: if changed { Some(outcome) } else { None },
                },
            },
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
                // ⚠ **AND THE CYCLE'S OWN RESULT IS FOLDED INTO THE REPORT RATHER THAN
                // DROPPED**, because the counts are the one thing a reader of this arm can
                // act on. `Tick::Failed` stays the arm — the failure count, the backoff and
                // the "no modal" rule are about the settings push and none of them move —
                // and a cycle that ran anyway is the log line `corpus_cycle` already writes.
                // Inventing a sixth arm for it would put the corpus's health on a type whose
                // every other arm answers a SETTINGS question.
                if let Some(cycle) = cycle {
                    debuglog::log(&format!(
                        "lever sync: the corpus cycle ran anyway ({} pushed, {} applied, \
                         cursor {})",
                        cycle.pushed, cycle.applied, cycle.cursor
                    ));
                }
                Tick::Failed {
                    failures,
                    backed_off,
                }
            }
        }
    }

    /// ONE corpus cycle for this tick, or `None` when it could not run.
    ///
    /// ⚠ **THE THREE REFUSALS ARE ALL `None`, and each is a state a person can act on
    /// rather than a failure to count:** an OWNERLESS credential (the AAD's user half
    /// would be empty and `kdf_salt` is never rotated), a process that holds NO vault key
    /// — which is every restart, because a key lives in memory only (ADR 0149) — and a
    /// deployment that could not be reached. The first two are answered by the panel's
    /// enrolment form and the third costs one tick.
    ///
    /// ⚠ **AND THE KEY IS READ HERE AND NOWHERE ELSE IN THIS FILE.** It comes out of
    /// `commands::lever::take_vault_key` — the store `lever_enrol` writes — and it is
    /// passed straight into `SyncEngine::new` as an argument. It is not a field of
    /// anything this module declares, it is not logged, and no arm of [`Tick`] can carry
    /// it: `SyncEngine::new`'s doc says why a key is not a field of any store, and
    /// [`crate::commands::lever::sync`]'s header says what a restart costs.
    ///
    /// ⚠ **THE DATABASE IS THE ONE THIS PROCESS MANAGES**, reached the same way the
    /// credential is: `store::credential_dir()`'s parent, with `archimedes.db` appended —
    /// the pairing `lib.rs`'s `setup()` uses, and the one
    /// `commands::lever::LeverCredentialDir`'s doc warns about a doubled component for.
    async fn corpus_cycle(
        &self,
        stored: &store::LeverCredential,
        client: &crate::lever::client::http::LeverClient,
    ) -> Option<crate::lever::sync::SyncOutcome> {
        let owner_hint = stored.owner_hint.as_str();
        // ⚠ THE INVARIANT IS READ FROM ITS ONE HOME (`commands::lever::has_owner`) rather
        // than re-spelled here as a bare `is_empty()`.
        if !crate::commands::lever::has_owner(owner_hint) {
            debuglog::log(
                "lever sync: the corpus cycle did not run — this device's credential has no \
                 owner, so the AAD's user half would be empty (re-pair it)",
            );
            return None;
        }
        let vault_key = crate::commands::lever::take_vault_key(owner_hint)?;
        // ⚠ THE HANDED HANDLE, NOT A SECOND `Db::open`. `Db::open` runs the whole
        // migration set on every call, so re-opening here re-ran them against the file
        // the UI is writing on every tick of a 120-second cadence. One `Arc<Db>` is
        // managed by `lib.rs` and shared with every other writer.
        match crate::lever::sync::run_once(&self.db, client, owner_hint, vault_key, Trigger::Cycle)
            .await
        {
            Ok(outcome) => {
                if let Some(event) = outcome.applied_event.clone() {
                    self.sink.emit_applied(event);
                }
                Some(outcome)
            }
            Err(error) => {
                // ⚠ NO MODAL AND NO FAILURE COUNT: the cycle is best-effort on this path,
                // and `run`'s own comment says why — the backoff belongs to the settings
                // push, not to a page that could not be fetched.
                debuglog::log(&format!(
                    "lever sync: the corpus cycle did not complete ({error}) — the settings \
                     push already succeeded, so the cadence is unchanged"
                ));
                None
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
/// ⚠ **THE FACTORY IS SYNC AND ITS `Err` IS "NO LOOP", NEVER FATAL** — the pattern
/// `lib.rs` already uses for the tray ("An `Err` is 'no tray', never fatal"). The caller
/// logs the reason and the app runs on: a settings sync that cannot start is a degraded
/// feature, and a degraded feature must not stop an app whose every other setting still
/// applies. (`tokio::spawn` itself CANNOT FAIL — it hands back an infallible `JoinHandle`
/// — so the only reachable `Err` is the runtime question below, and it is a real one:
/// with no reactor `tokio::spawn` PANICS rather than answering.)
///
/// # ⚠ WHICH RUNTIME, AND WHY `try_current` ALONE WAS A DEAD-ON-ARRIVAL DEFECT
///
/// The loop is handed to [`loop_runtime`], not to "whatever happens to be current". The
/// reason is a measurement about this repo's own boot path, and the shape is
/// `provider_auth::refresh::production_refresher_factory` (`refresh.rs:430-432`) — the
/// precedent `AGENTS.md` names, whose doc records that Tauri calls `.setup()` from the
/// event loop's `RuntimeRunEvent::Ready` arm (`tauri-2.12.2/src/app.rs`), so the setup
/// thread has **no current Tokio runtime**. A `try_current`-only `install` therefore
/// declined on EVERY production start and settings sync never began, while every test in
/// this file stayed green — a test can install a runtime first, which is exactly the
/// production condition it could not reproduce.
///
/// So the probe is widened rather than deleted: CURRENT runtime first, Tauri's singleton
/// second, and the decline kept for the case where neither exists. That keeps the
/// guarantee the check was there for (`tokio::spawn` must never be reached with no
/// reactor) and stops it reading "no runtime entered on THIS thread" as "no runtime
/// exists".
pub fn install(
    config_dir: std::path::PathBuf,
    db: Arc<crate::storage::Db>,
) -> Result<tokio::task::JoinHandle<()>, String> {
    install_with_sink(config_dir, db, Arc::new(NoopSyncEventSink))
}

/// Install the loop with a sink for `lever-sync-applied` events.
pub fn install_with_sink(
    config_dir: std::path::PathBuf,
    db: Arc<crate::storage::Db>,
    sink: Arc<dyn SyncEventSink>,
) -> Result<tokio::task::JoinHandle<()>, String> {
    install_with_sink_and_restore(config_dir, db, sink, None)
}

/// Install the loop with an optional credential directory for restore fallback.
pub fn install_with_sink_and_restore(
    config_dir: std::path::PathBuf,
    db: Arc<crate::storage::Db>,
    sink: Arc<dyn SyncEventSink>,
    restore_credential_dir: Option<std::path::PathBuf>,
) -> Result<tokio::task::JoinHandle<()>, String> {
    let mut sync_loop = sync_loop_for(config_dir, db).with_sink(sink);
    if let Some(credential_dir) = restore_credential_dir.clone() {
        sync_loop = sync_loop.with_credential_dir(credential_dir);
    }
    sync_loop.restore_credential_dir = restore_credential_dir;
    let handle = spawn_on_runtime(loop_runtime(), sync_loop)
        // ⚠ THE SENTENCE IS WRITTEN HERE AND ONCE, and it names BOTH probes rather than
        // the current one alone: the old sentence ("no tokio runtime is current") was
        // true of every production start, because the setup thread never has a current
        // runtime — which is how a declined loop shipped as a working feature.
        .ok_or_else(|| {
            "no tokio runtime is current and Tauri's async runtime has no handle to spawn on, \
              so the loop cannot be started"
                .to_string()
        })?;
    // ⚠ THE WITNESS IS A TEST-ONLY SEAM and it exists so a test can prove the handle it
    // was handed really carries a running task: `run` never returns, so a finished
    // handle means the spawn never happened, and that is the one question a test cannot
    // ask of a `JoinHandle` from outside this module. It is `cfg(test)` because
    // production has no way to observe a live task either — `abort()` is the whole of
    // what the caller does with the handle.
    #[cfg(test)]
    witness::assert_a_task_is_running(&handle);
    Ok(handle)
}

/// Install the production loop with the Tauri event sink.
pub fn install_tauri<R: tauri::Runtime>(
    config_dir: std::path::PathBuf,
    db: Arc<crate::storage::Db>,
    app: &tauri::App<R>,
    restore_credential_dir: std::path::PathBuf,
) -> Result<tokio::task::JoinHandle<()>, String> {
    let handle = install_with_sink_and_restore(
        config_dir.clone(),
        db,
        crate::lever::sync::events::tauri_sink(app.handle()),
        Some(restore_credential_dir.clone()),
    )?;
    crate::commands::lever::schedule_startup_restore(&config_dir, &restore_credential_dir);
    Ok(handle)
}

/// The loop, built from a config dir — the half [`install`] and the tests share, so
/// neither has to know what the other is doing with it.
fn sync_loop_for(config_dir: std::path::PathBuf, db: Arc<crate::storage::Db>) -> SyncLoop {
    SyncLoop::new(config_dir, db)
}

/// The runtime the loop is handed: the CURRENT one when there is one, Tauri's singleton
/// otherwise, and `None` when there is no runtime at all.
///
/// **`None` IS THE DECLINE, AND IT IS THE ONLY ONE LEFT.** Both arms are ways of having a
/// reactor: a thread that entered one (an `async fn` command, a worker task), and
/// Tauri's process-global singleton — the runtime Tauri itself runs async commands on,
/// created on first touch by `tauri::async_runtime::handle()` and reachable with no
/// `AppHandle`, which is why the setup hook can use it. Neither existing is the only
/// state in which `tokio::spawn` would panic, so that is the state `install` answers
/// `Err` for.
///
/// ⚠ **THE ORDER IS DELIBERATE AND IT IS THE PRECEDENT'S, not a coin flip.** A current
/// runtime wins because the caller is already inside one and the task belongs next to
/// the work that asked for it; Tauri's singleton is the FALLBACK, and it is what a
/// `setup`-thread call reaches. Both are documented in
/// `refresh::production_refresher_factory`, which states the same rule for the same
/// reason: the `setup` hook is not a tokio context, and the plan's `try_current`-only
/// sketch "would DECLINE in production".
fn loop_runtime() -> Option<tokio::runtime::Handle> {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => Some(handle),
        Err(current) => {
            // ⚠ `tauri::async_runtime::handle()` CREATES the singleton on first touch and
            // does not fail, so this arm cannot itself answer `Err` — the `None` above is
            // the whole of the decline. The `debuglog` line is what a supporter reads when
            // there is no loop, and it says which probe failed rather than that one did.
            debuglog::log(&format!(
                "lever sync: no current tokio runtime ({current}); falling back to Tauri's \
                 async runtime, which is the runtime the setup hook has"
            ));
            Some(tauri::async_runtime::handle().inner().clone())
        }
    }
}

/// Spawn the loop ON a named runtime handle — the seam both [`install`] and the tests
/// drive, and the reason the fix is testable at all.
///
/// `install` reaches it through [`loop_runtime`]; a test reaches it with a handle of its
/// choosing, which is the only way to drive "a thread with no current runtime, handed
/// Tauri's singleton" from inside a test binary whose singleton may already exist (see
/// `the_loop_starts_on_the_runtime_it_is_handed_and_that_handle_is_a_live_task`).
///
/// ⚠ **`Option`, NOT `Result`, and that is the precedent's shape rather than an
/// oversight**: `refresh::spawn_loop_on` and `retention::spawn_loop_on` both answer
/// `Option` because `Handle::spawn` CANNOT FAIL — an infallible spawn wrapped in a
/// `Result` would have an unreachable `Err` arm, and the one reachable failure (no
/// runtime at all) is decided UPSTREAM by [`loop_runtime`], not here. [`install`] turns
/// the `None` into the sentence `lib.rs` logs.
fn spawn_on_runtime(
    handle: Option<tokio::runtime::Handle>,
    sync_loop: SyncLoop,
) -> Option<tokio::task::JoinHandle<()>> {
    let handle = handle?;
    // ⚠ THE SPAWN IS ON THE HANDLE AND NOT ON `tokio::spawn`: the two differ by exactly
    // the defect this file shipped with. `handle.spawn` puts the task on the runtime the
    // caller named, which is the only spelling that works from the setup thread.
    Some(handle.spawn(run(sync_loop)))
}

/// The witness seam, test-only.
#[cfg(test)]
mod witness {
    /// Assert the handle carries a LIVE task — the spawn really happened, on the runtime
    /// the caller named. A handle to a task that already finished is a no-loop, so this
    /// is the check that separates "a loop started" from "a value that looks like one".
    pub fn assert_a_task_is_running(handle: &tokio::task::JoinHandle<()>) {
        debug_assert!(
            !handle.is_finished(),
            "the handle reports its task finished, so no loop was spawned"
        );
    }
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

// THE TIMER'S TESTS LIVE IN `tests/sync_loop.rs`, attached by the `#[path]` below — the
// shape `lever/sync/engine.rs` uses for `dirty_push` and `park_drain`. This file sat at
// the 700-code-line production seed with the whole module inline, and inline `#[cfg(test)]
// COUNTS toward the production metric while a `#[path]` child is its own file under the
// test class's gate. The subject did not change: these are the settings loop's cases.
#[cfg(test)]
#[path = "tests/sync_loop.rs"]
mod tests;
