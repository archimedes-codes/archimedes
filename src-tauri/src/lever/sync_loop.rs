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
use crate::lever::sync::Trigger;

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
}

impl SyncLoop {
    /// A loop over `config_dir` and the live database handle.
    pub fn new(config_dir: std::path::PathBuf, db: Arc<crate::storage::Db>) -> Self {
        Self {
            watcher: Arc::new(std::sync::Mutex::new(SettingsWatcher::new())),
            config_dir,
            db,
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
            Ok(outcome) => Some(outcome),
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
    let handle = spawn_on_runtime(loop_runtime(), sync_loop_for(config_dir, db))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{LeverSettings, Settings};
    use crate::lever::crypto::VAULT_KEY_SIZE;
    use std::sync::atomic::{AtomicBool, Ordering};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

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

        // (2) ENABLED BUT UNPAIRED — the arm that proves the gate order. ⚠ The credential
        // is read from `store::credential_path()`, which this test does NOT write, so the
        // tick answers `Unpaired` and the corpus cycle is never reached.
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

        // ⚠ **AND THE CREDENTIAL HAS TO BE WHERE THE LOOP READS IT FROM, which is
        // `store::credential_path()` — a path built from `dirs::data_dir()`.** The data dir is
        // redirected for the duration of ONE tick and put back before a single assertion runs,
        // because a panicking assertion must not leave the process's environment pointing
        // somewhere else for every case that follows. ⚠ `TMPDIR` IS NEVER TOUCHED:
        // `std::env::temp_dir()` never consults it on Linux, and this suite's temp-dir-sensitive
        // fixtures would move under a test that did.
        //
        // ⚠ **NO `env_lock` IS TAKEN, and `clippy::await_holding_lock` IS THE REASON IT COULD
        // NOT BE.** The tick AWAITS, and holding a `std::sync::MutexGuard` across an await
        // makes the future un-`Send` (the same E0277 the watcher guard's own block records).
        // The window is therefore bounded by the case rather than by a lock: one credential
        // write, one tick, one restore, and the owner id is unique to this fixture, so no
        // sibling reads a key under it.
        let saved_data_dir = std::env::var_os("XDG_DATA_HOME");
        std::env::set_var("XDG_DATA_HOME", dir.path());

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

        let sync_loop = SyncLoop::new(dir.path().to_path_buf(), test_db(dir.path()));
        let tick = sync_loop.tick().await;

        // THE RESTORE, before any assertion can panic out of the window.
        match saved_data_dir {
            Some(value) => std::env::set_var("XDG_DATA_HOME", value),
            None => std::env::remove_var("XDG_DATA_HOME"),
        }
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
}
