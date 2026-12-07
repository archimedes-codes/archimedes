//! The budget-poller CADENCE tests for `refresh.rs` (issue #132) — one subject out of
//! that file's inline test region, relocated VERBATIM rather than trimmed or rewritten.
//!
//! WHY THE MOVE HAPPENED, and it is not a taste call. `refresh.rs` is carried by its
//! `scripts/file-size-baseline.txt` entry, and `scripts/check-file-size.sh` says what
//! such an entry buys and what it forbids: *"grandfathered, may not grow"* (the
//! comment above `exemption_table`). The inline region stood at exactly its
//! 866-code-line baseline, and the instrument COUNTS an inline `#[cfg(test)] mod
//! tests` (ADR 0112) — so PR #257's two log-locking fixes for
//! `commands/tasks/tests/stages.rs`' compaction guard, 8 code lines in this file,
//! could not land without `bash scripts/check-file-size.sh` refusing the tree.
//! `AGENTS.md`'s size bullet allows exactly two answers to a baselined file that
//! gained code lines: justify an `--update` diff, or undo. The ledger comment closes
//! the first, so the region shrank instead — by moving out the one subject the file
//! already delimited with its own `── T7's budget-poller cadence ──` banner.
//!
//! The children of this tree are named BY SUBJECT, which is ADR 0113's rule for a
//! production unit that is ONE file ("Where production is **one** file, the test
//! children are named by subject and there is nothing to mirror file-for-file").
//!
//! TEST COUNT DID NOT DRIVE THIS: this child holds 5 `#[test]` / `#[tokio::test]`
//! attributes and its sibling [`super::loop_and_oauth`] holds 8, both far under
//! `docs/agents/test-counts-and-splits.md`'s ~25-per-block tripwire. The driver is
//! the code-line ratchet and nothing else.
//!
//! The two fixtures moved with their tests, because each has exactly this set of
//! consumers: `write_litellm_settings` writes the `settings.json` the poller's
//! `ProviderSource` reads, and `poller_in` builds the poller through the shell's
//! `budget_poller_for` so the fixture drives the SAME disk-reading path production
//! does. `store_with` is the ONE fixture COPIED rather than moved, because
//! `loop_and_oauth.rs` still has 11 consumers of it and widening it to
//! `pub(crate)` to serve one test in another file is the trade this repo's test
//! trees already refuse (`commands/tasks/tests/stages.rs`' four local helpers, for
//! the same reason).

use super::super::{
    backoff_millis, next_sleep_millis_with_budget, spawn_loop_with, MAX_SLEEP_MILLIS,
    MIN_SLEEP_MILLIS,
};
use crate::agent::debuglog;
use crate::agent::provider_auth::budget::{self, BudgetPoller};
use crate::agent::provider_auth::store::{self, ProviderAuthStore, ProviderCredential};
use crate::agent::SessionManager;
use std::sync::Arc;
use std::time::Duration;

/// A store carrying `provider id → expiry` — `loop_and_oauth.rs`'s copy,
/// re-declared here rather than shared (see the module docs for why).
fn store_with(entries: &[(&str, Option<i64>)]) -> ProviderAuthStore {
    ProviderAuthStore {
        version: 1,
        providers: entries
            .iter()
            .map(|(id, at)| {
                (
                    id.to_string(),
                    ProviderCredential::OAuth(
                        crate::agent::provider_auth::store::OAuthCredential {
                            flow: "litellm_cli_pkce".to_string(),
                            access_token: "tok".to_string(),
                            refresh_token: Some("rt".to_string()),
                            expires_at: *at,
                            base_url: "https://gw.example/v1".to_string(),
                            client_id: None,
                            token_endpoint: Some("https://auth.example/token".to_string()),
                            resource: None,
                        },
                    ),
                )
            })
            .collect(),
    }
}

// ── T7's budget-poller cadence (issue #132) ─────────────────────────────
//
// These drive the SAME loop T1 shipped: the budget work is a body of it, so
// the cadence tests are sleep-MATH tests plus one live-suppression test. No
// test here starts a second loop, and every spawned handle is `stop()`ed
// (ADR 0078's census rule: an un-joined loop is how a suite leaks dirs).

/// A `settings.json` carrying ONE litellm row (the poller's only input).
fn write_litellm_settings(config_dir: &std::path::Path, base_url: &str) {
    std::fs::write(
        config_dir.join("settings.json"),
        serde_json::json!({
            "providers": [{
                "id": "gw",
                "name": "GW",
                "baseUrl": base_url,
                "apiKey": "sk-live",
                "api": "litellm"
            }]
        })
        .to_string()
        .as_bytes(),
    )
    .expect("the settings file is written");
}

/// A poller over a scratch settings dir (no real dirs involved).
///
/// S7.2: the poller no longer takes a settings dir — it takes a
/// `ProviderSource`. This goes through the shell's `budget_poller_for`,
/// which wraps the desktop's real `load_settings`, so the fixture drives the
/// SAME disk-reading path production does (the scratch `settings.json` the
/// tests above write is exactly what that read parses).
fn poller_in(dir: &std::path::Path, interval_millis: u64) -> BudgetPoller {
    crate::agent::provider_auth::budget_poller_for(
        dir.to_path_buf(),
        dir.join("provider-auth.json"),
        interval_millis,
    )
}

#[test]
fn poller_re_arms_denial_after_the_poll_interval() {
    // The invalidation rule, in one test: a denial is good until the poll
    // interval ELAPSES (then the scoreboard is forgotten and the endpoint is
    // probed once more), and an arm inside the interval does not poll at all.
    let dir = tempfile::tempdir().expect("a temp dir");
    write_litellm_settings(dir.path(), "https://gw.example/v1");
    let mut poller = poller_in(dir.path(), 15_000);
    let now = store::now_epoch_millis();

    // The FIRST arm is always due (`last_arm_millis` starts at 0).
    assert!(poller.arm_tick(now), "the first tick polls");
    assert_eq!(
        poller.provider_ids(),
        vec!["gw".to_string()],
        "the row was read"
    );
    poller
        .denial_memory_mut()
        .deny("https://gw.example/v1", budget::BudgetEndpoint::UserInfo);

    // Inside the interval: NOT due, so no request and no re-probe.
    assert!(
        !poller.arm_tick(now + 14_999),
        "a wake inside the interval skips the whole budget pass"
    );
    assert!(
        poller
            .denial_memory()
            .is_denied("https://gw.example/v1", budget::BudgetEndpoint::UserInfo),
        "a denial survives until the interval elapses (that is the suppression)"
    );
    assert_eq!(
        poller.millis_until_next_arm(now + 14_999),
        Some(1),
        "the loop is told exactly how long is left"
    );

    // The interval elapses: due again AND the scoreboard is re-armed, so a
    // forbidden endpoint costs ONE request per interval and a proxy that
    // granted the entitlement mid-interval is heard again.
    assert!(poller.arm_tick(now + 15_000), "the interval elapsed ⇒ poll");
    assert!(
        poller.denial_memory().is_empty(),
        "the re-arm forgets every denial"
    );
    assert_eq!(poller.millis_until_next_arm(now + 15_000), Some(15_000));
}

#[test]
fn poller_sleeps_max_when_no_providers() {
    // The idle-cost rule: the budget cadence may SHORTEN T1's wake, but a
    // poller with NOTHING to poll must not buy a wake every interval.
    let dir = tempfile::tempdir().expect("a temp dir");
    let now = store::now_epoch_millis();
    let empty_store = ProviderAuthStore::default();

    // (a) no poller at all ⇒ exactly T1's number.
    assert_eq!(
        next_sleep_millis_with_budget(&empty_store, now, None),
        MAX_SLEEP_MILLIS,
        "no poller ⇒ T1's sleep untouched"
    );
    // (b) a poller with no provider rows ⇒ the same (the load-bearing case).
    let idle = std::sync::Arc::new(std::sync::Mutex::new(poller_in(dir.path(), 15_000)));
    assert_eq!(
        next_sleep_millis_with_budget(&empty_store, now, Some(&idle)),
        MAX_SLEEP_MILLIS,
        "an idle poller never shortens the sleep"
    );
    // (c) WITH a provider, the budget arm shortens it — and a provider whose
    // arm is 15 s out lands at 15 s, not at T1's 60 s cap.
    write_litellm_settings(dir.path(), "https://gw.example/v1");
    let busy = std::sync::Arc::new(std::sync::Mutex::new(poller_in(dir.path(), 15_000)));
    {
        // Arm it once so the next arm is a full interval out.
        busy.lock().unwrap().arm_tick(now);
    }
    assert_eq!(
        next_sleep_millis_with_budget(&empty_store, now, Some(&busy)),
        15_000,
        "the budget cadence drives the wake when it is the sooner target"
    );
    // (d) clamped at the floor: an injectable 1 ms interval must not turn the
    // loop into a busy spin.
    let spin = std::sync::Arc::new(std::sync::Mutex::new(poller_in(dir.path(), 1)));
    {
        spin.lock().unwrap().arm_tick(now);
    }
    assert_eq!(
        next_sleep_millis_with_budget(&empty_store, now, Some(&spin)),
        MIN_SLEEP_MILLIS,
        "the floor bounds a fast injectable interval (no spin)"
    );
    // (e) and it never LENGTHENS T1's wake: a credential due in 2 s still
    // wins over a budget arm 15 s out.
    let due_soon = store_with(&[("gw", Some(now + 2_000 + store::REFRESH_LEAD_MILLIS))]);
    assert_eq!(
        next_sleep_millis_with_budget(&due_soon, now, Some(&busy)),
        2_000,
        "the credential lead (2 s out) still wins over a budget arm 15 s out — \
             the add-on can only SHORTEN, never lengthen, T1's target"
    );
}

#[tokio::test(start_paused = true)]
async fn poller_select_cancel_breaks_the_wake() {
    // T1's stoppability guarantee, re-pinned WITH the budget add-on attached
    // (the whole point of riding the existing loop: one cancel governs both
    // bodies). `stop()` JOINS, so a loop that slept through the cancel — or
    // that blocked in a budget pass the cancel cannot reach — times out
    // here instead of passing.
    let dir = tempfile::tempdir().expect("a temp dir");
    let auth_file = dir.path().join("provider-auth.json");
    let session_manager = Arc::new(SessionManager::new(dir.path().to_path_buf()));
    // An EMPTY settings dir: the budget pass has nothing to poll, so this
    // test stays hermetic (no HTTP) while still exercising the add-on's arm
    // on every wake.
    let poller = std::sync::Arc::new(std::sync::Mutex::new(poller_in(dir.path(), 15_000)));
    let refresher = spawn_loop_with(auth_file, session_manager, Some(poller.clone()))
        .expect("a runtime holds the loop");
    let exited = tokio::time::timeout(Duration::from_secs(5), refresher.stop()).await;
    assert!(
        exited.is_ok(),
        "the loop broke on the cancel with the budget add-on attached"
    );
    assert!(
        poller.lock().unwrap().facts("gw").is_none(),
        "a poller with no rows stores no facts"
    );
}

#[test]
fn poller_backoff_is_5s_doubling_capped_and_the_budget_path_adds_none() {
    // ONE backoff in this loop (T1's): the budget add-on must NOT introduce
    // a second one, or a 429-storm and a token-refresh outage would fight
    // over the wake time. Pinned by the values (the T1 curve, unchanged) and
    // by the budget side's contract: a transient verdict enters NO memory,
    // so the retry cadence for a rate-limited endpoint is the POLL INTERVAL
    // (`millis_until_next_arm`) and never a doubling backoff.
    assert_eq!(backoff_millis(0), 5_000);
    assert_eq!(backoff_millis(3), 40_000);
    assert_eq!(backoff_millis(u32::MAX), 80_000, "the cap is flat");
    // The budget path's counterpart: 429 is transient (no memory), so the
    // loop's next arm is the plain interval regardless of how many 429s ran.
    assert_eq!(
        budget::classify_status(429),
        budget::PollStatus::Transient,
        "the pin: a 429 is not a denial"
    );
    let dir = tempfile::tempdir().expect("a temp dir");
    write_litellm_settings(dir.path(), "https://gw.example/v1");
    let mut poller = poller_in(dir.path(), 15_000);
    let now = store::now_epoch_millis();
    assert!(poller.arm_tick(now));
    for _ in 0..5 {
        // Five consecutive rate-limited ticks change NOTHING about the cadence.
        assert_eq!(poller.millis_until_next_arm(now + 5_000), Some(10_000));
    }
    assert!(
        poller.denial_memory().is_empty(),
        "a rate-limited endpoint is never silenced"
    );
}

#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn poller_ignores_a_denied_endpoint_without_logging() {
    // The suppression's OTHER half (the integration file's named test counts
    // REQUESTS; the log line is only observable where the sink can be wired).
    // The `debuglog::init` + scratch-dir + disable-on-exit shape is
    // `commands::sessions.rs`'s precedent, verbatim.
    struct DisableDebuglogOnExit;
    impl Drop for DisableDebuglogOnExit {
        fn drop(&mut self) {
            debuglog::init(false, None);
        }
    }

    let _log_lock = crate::test_support::env_lock();
    let dir = tempfile::tempdir().expect("a temp dir");
    let _disable = DisableDebuglogOnExit;
    debuglog::init(true, Some(dir.path().to_path_buf()));

    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/key/info"))
        .respond_with(
            wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!({"spend": 1.0})),
        )
        .mount(&server)
        .await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v2/user/info"))
        .respond_with(wiremock::ResponseTemplate::new(403))
        .mount(&server)
        .await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/user/info"))
        .respond_with(wiremock::ResponseTemplate::new(403))
        .mount(&server)
        .await;

    write_litellm_settings(dir.path(), &server.uri());
    let poller = std::sync::Arc::new(std::sync::Mutex::new(poller_in(dir.path(), 15_000)));
    let client = reqwest::Client::new();

    // Tick 1: the forbidden hop is probed, and the denial is narrated ONCE.
    budget::run_budget_tick(&poller, &client, None, true).await;
    let after_first = std::fs::read_to_string(dir.path().join("supervisor.log"))
        .expect("an enabled debug log writes the denial");
    assert!(
        after_first.contains("/v2/user/info"),
        "the hop that got denied IS named once: {after_first}"
    );
    let denial_lines = after_first.lines().filter(|l| l.contains("denied")).count();
    assert_eq!(denial_lines, 1, "exactly one denial line: {after_first}");

    // Tick 2 (same interval, so the loop's own gating applies): the denied
    // hop is skipped BEFORE the request is built ⇒ no request AND no line.
    budget::run_budget_tick(&poller, &client, None, true).await;
    let after_second =
        std::fs::read_to_string(dir.path().join("supervisor.log")).expect("the log still exists");
    assert_eq!(
        after_second
            .lines()
            .filter(|l| l.contains("denied"))
            .count(),
        1,
        "a suppressed hop logs NOTHING (no repeated denial line): {after_second}"
    );
    let requests = server.received_requests().await.expect("recorded requests");
    let hits = |p: &str| requests.iter().filter(|r| r.url.path() == p).count();
    assert_eq!(hits("/key/info"), 1, "the tick was NOT skipped wholesale");
    assert_eq!(
        hits("/v2/user/info"),
        1,
        "the denied hop was not re-requested (and so could not log)"
    );
}
