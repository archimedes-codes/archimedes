//! The refresher's OWN subject: its sleep MATH, its stoppability, and the OAuth
//! token-endpoint exchange — `refresh.rs`'s inline test region, relocated VERBATIM
//! (only the module wrapper and the `use` block changed, because a child module's
//! `super::*` is `tests`, not `refresh`).
//!
//! WHY THE REGION MOVED AT ALL is told by [`super`]'s module docs: `refresh.rs` is
//! carried by a `scripts/file-size-baseline.txt` entry that
//! `check-file-size.sh` reads as "grandfathered, may not grow", and the instrument
//! counts an inline `#[cfg(test)] mod tests` (ADR 0112). PR #257's two log-locking
//! fixes needed 8 code lines in that file and the ratchet refused them.
//!
//! The helpers below are the region's OWN, kept local rather than shared: every one
//! of them has consumers only in this child, and `refresh.rs`'s production code
//! names none of them.

use super::super::{
    backoff_millis, earliest_expiry_within_lead, next_sleep_millis, refresh, spawn_loop,
    MAX_SLEEP_MILLIS, MIN_SLEEP_MILLIS,
};
use crate::agent::provider_auth::store::{
    self, OAuthCredential, ProviderAuthStore, ProviderCredential,
};
use crate::agent::SessionManager;
use std::sync::Arc;
use std::time::Duration;

/// A bare `OAuthCredential` (what the store holds is the enum-wrapped
/// variant below; this is the shape a struct-update (`..`) can start from).
fn oauth_struct(expires_at: Option<i64>) -> OAuthCredential {
    OAuthCredential {
        flow: "litellm_cli_pkce".to_string(),
        access_token: "tok".to_string(),
        refresh_token: Some("rt".to_string()),
        expires_at,
        base_url: "https://gw.example/v1".to_string(),
        client_id: None,
        token_endpoint: Some("https://auth.example/token".to_string()),
        resource: None,
    }
}

/// The same credential in the variant the store and the dispatcher speak.
fn oauth(expires_at: Option<i64>) -> ProviderCredential {
    ProviderCredential::OAuth(oauth_struct(expires_at))
}

/// A store carrying `provider id → expiry`.
fn store_with(entries: &[(&str, Option<i64>)]) -> ProviderAuthStore {
    ProviderAuthStore {
        version: 1,
        providers: entries
            .iter()
            .map(|(id, at)| (id.to_string(), oauth(*at)))
            .collect(),
    }
}

#[test]
fn earliest_expiry_within_lead_targets_an_expiry_inside_the_horizon() {
    // The target math: an expiry inside the horizon is targeted (including
    // one already inside the lead, and one already past), the EARLIEST one
    // wins, and anything beyond the horizon is left for a later scan.
    let now = 1_700_000_000_000_i64;
    let horizon = now + MAX_SLEEP_MILLIS as i64;

    // Inside the horizon (20 s out) → targeted.
    let soon = now + 20_000;
    let store = store_with(&[("a", Some(soon))]);
    assert_eq!(earliest_expiry_within_lead(&store, horizon), Some(soon));

    // Two entries → the earlier one decides the wake-up.
    let later = now + 40_000;
    let store = store_with(&[("late", Some(later)), ("early", Some(soon))]);
    assert_eq!(
        earliest_expiry_within_lead(&store, horizon),
        Some(soon),
        "the earliest expiry decides the wake-up"
    );

    // Beyond the horizon (10 minutes out) → nothing targeted.
    let store = store_with(&[("a", Some(now + 10 * 60_000))]);
    assert_eq!(earliest_expiry_within_lead(&store, horizon), None);

    // §5's pairing: an expiry INSIDE the 5-minute lead is targeted even
    // though its raw `expires_at` is beyond the 1-minute horizon — the
    // target is when the entry ENTERS the lead, not when it dies. (A
    // predicate on the raw `expires_at` fails exactly here.)
    let inside_lead = now + 4 * 60_000;
    let store = store_with(&[("a", Some(inside_lead))]);
    assert_eq!(
        earliest_expiry_within_lead(&store, horizon),
        Some(inside_lead),
        "an expiry inside the 5-minute lead is targeted although it is beyond MAX_SLEEP"
    );

    // Already expired → still targeted (the loop's floor bounds it).
    let past = now - 60_000;
    let store = store_with(&[("a", Some(past))]);
    assert_eq!(earliest_expiry_within_lead(&store, horizon), Some(past));

    // `expires_at: None` is NEVER targeted (never guess a deadline).
    let store = store_with(&[("a", None)]);
    assert_eq!(
        earliest_expiry_within_lead(&store, horizon),
        None,
        "an advertised expiry of None means never expires"
    );

    // An empty store targets nothing.
    assert_eq!(
        earliest_expiry_within_lead(&ProviderAuthStore::default(), horizon),
        None
    );
}

#[test]
fn backoff_is_5s_doubling_capped_at_80_s() {
    // The §2b pseudocode's `5 * 2^i` with the counter capped at 4: 5, 10,
    // 20, 40, 80, then FLAT 80 (a long outage must not put the loop to sleep
    // for hours while a gateway is down, and the shift must not overflow).
    assert_eq!(backoff_millis(0), 5_000);
    assert_eq!(backoff_millis(1), 10_000);
    assert_eq!(backoff_millis(2), 20_000);
    assert_eq!(backoff_millis(3), 40_000);
    assert_eq!(backoff_millis(4), 80_000);
    assert_eq!(
        backoff_millis(5),
        80_000,
        "the cap is flat, not overflow-prone"
    );
    assert_eq!(
        backoff_millis(u32::MAX),
        80_000,
        "and it survives a huge counter"
    );
}

#[test]
fn loop_sleeps_max_when_empty() {
    let now = 1_700_000_000_000_i64;
    // An empty store: the full cap (a cheap re-scan, no guessed deadline).
    assert_eq!(
        next_sleep_millis(&ProviderAuthStore::default(), now),
        MAX_SLEEP_MILLIS,
        "an empty store sleeps the full cap"
    );
    // Nothing expiring inside the horizon → the same cap.
    let store = store_with(&[("a", Some(now + 10 * 60_000))]);
    assert_eq!(next_sleep_millis(&store, now), MAX_SLEEP_MILLIS);
    // An entry 55 minutes out → outside the 1-minute horizon → the cap.
    let store = store_with(&[("a", Some(now + 55 * 60_000))]);
    assert_eq!(next_sleep_millis(&store, now), MAX_SLEEP_MILLIS);
    // An entry already INSIDE the lead (4 minutes out): the lead subtraction
    // is negative, so the floor applies — the loop wakes, refreshes, and
    // re-scans, at the floor rate rather than at 0 (no spin).
    let store = store_with(&[("a", Some(now + 4 * 60_000))]);
    assert_eq!(
        next_sleep_millis(&store, now),
        MIN_SLEEP_MILLIS,
        "an expiry already inside the lead wakes the loop at the floor, not at 0"
    );
    // An entry 2 minutes out → also inside the lead → the floor.
    let store = store_with(&[("a", Some(now + 120_000))]);
    assert_eq!(next_sleep_millis(&store, now), MIN_SLEEP_MILLIS);
}

#[tokio::test(start_paused = true)]
async fn cancel_breaks_the_loop() {
    // The stoppability guarantee (interface §7 / ADR 0078): the loop's sleep
    // is a `select!` against the cancel, so a stop returns promptly instead
    // of waiting out a sleep it would then act on. An EMPTY store is the
    // worst case here (the loop parks on the full 60 s cap), and `stop()`
    // JOINS — so a loop that ignored the cancel would hang rather than pass.
    let dir = tempfile::tempdir().expect("a temp dir");
    let auth_file = dir.path().join("provider-auth.json");
    let session_manager = Arc::new(SessionManager::new(dir.path().to_path_buf()));

    let refresher =
        spawn_loop(auth_file.clone(), session_manager).expect("a runtime holds the loop");
    let exited = tokio::time::timeout(Duration::from_secs(5), refresher.stop()).await;
    assert!(
        exited.is_ok(),
        "the refresher's task exited on its own after the cancel (a timeout would mean the \
             loop ignored it and only `Drop`'s abort would have ended it)"
    );
    assert!(
        !auth_file.exists(),
        "a scan of a missing store never WRITES it (an empty read must not create a file)"
    );
}

/// The production factory's RUNTIME FALLBACK, pinned in isolation (the
/// deviation [`production_refresher_factory`] documents: the `setup` hook is
/// not a tokio context, so `try_current` alone would decline in production
/// and the refresher would never run).
///
/// A plain `#[test]` body runs on a thread with NO current runtime — the same
/// condition Tauri's `Ready` handler presents — so this asserts both halves:
/// the probe fails, and Tauri's singleton handle still spawns (the loop would
/// start). Hermetic: no `AppHandle` is needed to reach the mechanism.
#[test]
fn the_production_runtime_fallback_spawns_where_try_current_declines() {
    assert!(
        tokio::runtime::Handle::try_current().is_err(),
        "the premise: a plain test thread has no current runtime (the `setup`-hook \
             condition the plan's `try_current`-only sketch would decline on)"
    );
    let handle = tauri::async_runtime::handle().inner().clone();
    let ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = ran.clone();
    let task = handle.spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    // Drive the singleton to completion for this task (the loop's own future
    // is endless, so a real stop goes through the `CancellationToken`; here
    // the question is only WHETHER the spawn runs at all).
    tauri::async_runtime::block_on(task).expect("the spawned task ran");
    assert!(
        ran.load(std::sync::atomic::Ordering::SeqCst),
        "Tauri's singleton runtime executes the task, so the production loop starts \
             where a bare `Handle::try_current()` would have declined"
    );
}

#[test]
fn start_declines_without_a_runtime_instead_of_panicking() {
    // The `attention::arm` guard, pinned: a sync caller with no tokio
    // runtime gets `None` (a decline), never the `tokio::spawn` panic. A
    // plain `#[test]` runs on NO runtime, which is exactly the condition the
    // sync `setup_dirs` core can meet (`tests/ipc.rs`'s `tauri::test` mock
    // runtime is the sibling case the `attention` guard documents).
    let dir = tempfile::tempdir().expect("a temp dir");
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        spawn_loop(
            dir.path().join("provider-auth.json"),
            Arc::new(SessionManager::new(dir.path().to_path_buf())),
        )
    }));
    assert!(
        matches!(&result, Ok(None)),
        "no runtime ⇒ None (declined), never a panic: {:?}",
        result.as_ref().map(Option::is_some)
    );
}

/// A raw HTTP server that answers ONE request with a canned status + body
/// (the `catalog.rs::raw_json_server` pattern, extended to RECORD the
/// request — the refresh test asserts the POST target and the form fields,
/// not only the response handling).
async fn canned_token_server(
    listener: tokio::net::TcpListener,
    status: u16,
    body: &str,
) -> tokio::task::JoinHandle<String> {
    let body = body.to_string();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let Ok((mut stream, _)) = listener.accept().await else {
            return String::new();
        };
        let mut buf = [0u8; 4096];
        let mut data = Vec::new();
        // Read the headers, then the declared body, so the form is
        // observable.
        // The byte offset just past the header block (the `while` below
        // either sets it and breaks, or returns — so it is always assigned
        // before the read).
        let header_end;
        loop {
            let Ok(n) = stream.read(&mut buf).await else {
                return String::new();
            };
            if n == 0 {
                return String::new();
            }
            data.extend_from_slice(&buf[..n]);
            if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = pos + 4;
                break;
            }
        }
        let headers = String::from_utf8_lossy(&data).to_string();
        let content_length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        let mut body_bytes = data[header_end..].to_vec();
        while body_bytes.len() < content_length {
            let Ok(n) = stream.read(&mut buf).await else {
                break;
            };
            if n == 0 {
                break;
            }
            body_bytes.extend_from_slice(&buf[..n]);
        }
        let reason = if status == 200 {
            "OK"
        } else {
            "Too Many Requests"
        };
        let resp = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: \
                 {}\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        format!("{headers}\nBODY:{}", String::from_utf8_lossy(&body_bytes))
    })
}

#[tokio::test]
async fn refresh_oauth_exchanges_the_token_endpoint_for_a_new_access_token() {
    // The `oauth` arm, and the transient case the loop backs off from, in
    // the two shapes the acceptance criteria name: a canned 200 (new token +
    // `expires_in` SECONDS → `expires_at` MILLIS) and a canned 429 (`Err`,
    // the credential untouched).
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = canned_token_server(
        listener,
        200,
        r#"{"access_token":"fresh-bearer","expires_in":3600}"#,
    )
    .await;

    let endpoint = format!("http://{addr}/token");
    let cred = ProviderCredential::OAuth(OAuthCredential {
        flow: "litellm_cli_pkce".to_string(),
        access_token: "stale-bearer".to_string(),
        refresh_token: Some("stored-rt".to_string()),
        expires_at: Some(store::now_epoch_millis()),
        base_url: "https://gw.example/v1".to_string(),
        client_id: Some("client-1".to_string()),
        token_endpoint: Some(endpoint.clone()),
        resource: Some("https://gw.example".to_string()),
    });

    let before = store::now_epoch_millis();
    let refreshed = refresh(&cred, &reqwest::Client::new())
        .await
        .expect("the exchange succeeds");
    let after = store::now_epoch_millis();

    // This was an IRREFUTABLE `let` while the enum had one variant; T6's
    // `Oidc` variant turned it into a compile error (the extension point
    // behaving exactly as T1's plan describes) and this `let … else` is the
    // checklist item that error demanded: the arm is a PANIC, so a future
    // dispatcher that routed this `oauth` credential into an `Oidc` output
    // reddens here instead of quietly asserting against the wrong variant.
    let ProviderCredential::OAuth(next) = &refreshed else {
        panic!("an oauth credential refreshed into a non-oauth variant: {refreshed:?}");
    };
    assert_eq!(
        next.access_token, "fresh-bearer",
        "the new token is the whole point"
    );
    let expires_at = next.expires_at.expect("`expires_in` became `expires_at`");
    // MILLIS: `expires_in: 3600` is one hour, so the stored expiry is one
    // hour of MILLISECONDS past now — a seconds mixup lands at now+3.6 s and
    // fails the lower bound (interface §3's silent-unit-swap warning).
    assert!(
        expires_at >= before + 3_600_000 && expires_at <= after + 3_600_000,
        "`expires_at` is now + 3600 SECONDS expressed in MILLIS: {expires_at} (before={before})"
    );
    assert_eq!(
        next.refresh_token.as_deref(),
        Some("stored-rt"),
        "a response that does not rotate keeps the stored refresh token"
    );
    // The identity / context fields survive the exchange untouched.
    assert_eq!(next.flow, "litellm_cli_pkce");
    assert_eq!(next.base_url, "https://gw.example/v1");
    assert_eq!(next.client_id.as_deref(), Some("client-1"));
    assert_eq!(next.token_endpoint.as_deref(), Some(endpoint.as_str()));
    assert_eq!(next.resource.as_deref(), Some("https://gw.example"));

    let recorded = server.await.expect("the server task ran");
    assert!(
        recorded.contains("POST /token"),
        "the refresh POSTs the stored token endpoint: {recorded}"
    );
    assert!(
        recorded.contains("grant_type=refresh_token"),
        "the form carries `grant_type`: {recorded}"
    );
    assert!(
        recorded.contains("refresh_token=stored-rt"),
        "the form carries the stored refresh token: {recorded}"
    );

    // The transient case: a 429 is an `Err` (the loop backs off and keeps
    // serving) — never a silent success, and nothing here discards the
    // credential the caller still holds.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = canned_token_server(listener, 429, r#"{"error":"rate_limited"}"#).await;
    let rate_limited = ProviderCredential::OAuth(OAuthCredential {
        token_endpoint: Some(format!("http://{addr}/token")),
        expires_at: None,
        ..oauth_struct(Some(0))
    });
    let err = refresh(&rate_limited, &reqwest::Client::new())
        .await
        .expect_err("a 429 fails the attempt");
    assert!(
        err.contains("429"),
        "the error names the status so a log reader can tell transient from rejected: {err}"
    );
    server.await.expect("the server task ran");
}

#[tokio::test]
async fn refresh_without_an_endpoint_or_refresh_token_is_an_unchanged_no_op() {
    // The no-op arms are NOT errors: an entry that cannot be refreshed is
    // served as-is by `resolve_bearer`, and the loop must not spend a
    // backoff on a credential it was never going to refresh.
    let client = reqwest::Client::new();
    let no_endpoint = ProviderCredential::OAuth(OAuthCredential {
        token_endpoint: None,
        ..oauth_struct(Some(0))
    });
    assert_eq!(
        refresh(&no_endpoint, &client)
            .await
            .expect("a no-op, not an error"),
        no_endpoint,
        "unchanged"
    );
    let no_refresh_token = ProviderCredential::OAuth(OAuthCredential {
        refresh_token: None,
        ..oauth_struct(Some(0))
    });
    assert_eq!(
        refresh(&no_refresh_token, &client)
            .await
            .expect("a no-op, not an error"),
        no_refresh_token,
        "unchanged"
    );
}
