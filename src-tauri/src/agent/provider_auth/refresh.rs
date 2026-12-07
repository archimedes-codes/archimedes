//! The per-flow refresh dispatcher + the Supervisor's background credential
//! refresher (issue #125, Task 1).
//!
//! [`refresh`] is the per-attempt dispatcher: one stored credential in, one
//! credential (or an `Err`) out. It NEVER persists — the caller persists on
//! success (the MCP `refresh_and_persist` detach pattern is T5/T6's concern),
//! and the transient-failure policy (backoff, keep serving) lives in the LOOP,
//! not here.
//!
//! [`SupervisorRefresher`] is the app's FIRST production interval loop (the
//! pattern T7 copies): it sleeps until the earliest `expires_at` minus the
//! 5-minute lead, retries transient failures with 5 s exponential backoff while
//! the still-valid stored token keeps serving, persists a successful refresh
//! and pushes the new bearer to live sessions. It is stoppable (its handle is
//! kept reachable — ADR 0078: an un-joined loop outliving its test is the
//! census-leak route) and suppressible from the `setup_dirs` seam: the
//! test-facing entries pass `None` for the `RefresherFactory`, so a test app
//! starts no loop at all.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::budget::{self, BudgetPoller};
use super::litellm_oauth;
use super::oidc;
use super::store::{self, ProviderAuthStore, ProviderCredential};
use crate::agent::debuglog;
use crate::agent::session::SessionManager;

/// Cap the sleep at 1 minute (never sleep longer than that with a `None` /
/// absent `expires_at` — the re-scan is cheap; MCP's guidance: `expires_at:
/// None` means never expires, so do NOT guess a wake-up time for it).
const MAX_SLEEP_MILLIS: u64 = 60_000;

/// The floor on a computed sleep: a target that has already passed (or is
/// already inside the lead) must not turn the loop into a busy spin.
const MIN_SLEEP_MILLIS: u64 = 1_000;

/// Refresh one stored credential. Each flow module implements its own arm;
/// `refresh::refresh` dispatches on the credential's `flow`.
///
/// T1 implements ONLY the `oauth` arm (the only stored credential type today);
/// T4 adds `gcloud_adc`, T5 adds `litellm_cli_pkce` / `litellm_cli_sso` /
/// `pasted_token`, T6 adds `oidc`.
///
/// An `Err` means "this attempt failed" — the CALLER decides. The refresher
/// loop treats it as transient (back off + keep serving the stored token);
/// nothing here discards or rewrites anything.
pub async fn refresh(
    cred: &ProviderCredential,
    client: &reqwest::Client,
) -> Result<ProviderCredential, String> {
    // The dispatch is an EXHAUSTIVE match on `ProviderCredential`, which is the
    // extension point: adding a variant (T6's `Oidc`) without adding its arm is
    // a COMPILE ERROR here, never a silent no-op that serves a stale token.
    // (A catch-all arm would be the alternative and is deliberately absent —
    // `ProviderCredential` has one variant today, so a catch-all is an
    // unreachable-pattern warning and, later, a hole.)
    match cred {
        // The `gcloud_adc` flow (T4, issue #128) is a LABEL route, not a
        // rotation: an ADC credential carries the user's ADC FILE, not a minted
        // token, and the exchange happens in `resolve_bearer`
        // (`gcloud::token`) against a 50-minute IN-MEMORY cache. There is
        // therefore nothing for the store loop to rotate — and persisting an ADC
        // access token would break T4's central rule (the mint never touches
        // disk), so this arm returns the credential UNCHANGED and never writes.
        ProviderCredential::OAuth(oauth) if oauth.flow == "gcloud_adc" => {
            debuglog::log(
                "provider-refresh: a `gcloud_adc` credential needs no store refresh (the ADC \
                 token is minted per resolve into the in-memory cache) — serving the stored \
                 entry unchanged",
            );
            Ok(cred.clone())
        }
        // The `litellm_cli_pkce` flow (T5, issue #126) is the ONE T5 flow with a
        // real rotation: the PKCE client is PUBLIC (no secret) and LiteLLM
        // rotates the refresh token on every exchange, so this arm exchanges the
        // stored refresh token at the stored `token_endpoint` and persists the
        // NEW pair (a used refresh token is refused with `400 invalid_grant`).
        //
        // ADR 0015's MCP guard (a public client never auto-refreshes) is
        // deliberately NOT applied here — its OPPOSITE is correct for this
        // credential, and that is the decision record the plan §4e names: the
        // acceptance criterion "token refresh automatically executed in
        // background before expiry" is met by refreshing a secret-less client in
        // provider_auth's own code, with `mcp::oauth::refresh` untouched.
        //
        // A missing piece (no refresh token / endpoint / client id) FALLS
        // THROUGH to the generic `oauth` arm below rather than short-circuiting
        // here, and that is deliberate: T1's arm already owns the documented
        // degradation for exactly that shape (`Ok(cred.clone())` when the
        // endpoint or the refresh token is absent, an `Err` when the endpoint
        // answers badly — the loop's backoff policy), and its tests pin it. A
        // `litellm_cli_pkce` row that carries the full triple takes THIS arm.
        // Deviation recorded in the commit message (the plan asked for an
        // in-arm `Ok(clone)` guard; the fall-through yields the same observable
        // outcomes without regressing T1's pins).
        ProviderCredential::OAuth(oauth)
            if oauth.flow == "litellm_cli_pkce"
                && oauth.refresh_token.is_some()
                && oauth.token_endpoint.is_some()
                && oauth.client_id.is_some() =>
        {
            let refreshed = litellm_oauth::refresh_pkce(oauth, client).await?;
            Ok(ProviderCredential::OAuth(refreshed))
        }
        // The `litellm_cli_sso` flow (the LEGACY device flow) is a DELIBERATE
        // NO-OP, and that is a decision, not an omission: the device-flow JWT
        // carries NO refresh token (verified §11b — the ready poll body returns
        // only `key`/`user_id`/`team_id`). Pi re-logins when it expires; here the
        // store holds the JWT's `exp`-derived `expires_at`, the Supervisor lets it
        // expire, and the expiry IS the user-facing re-login (T8 shows the
        // provider as needing sign-in). Pinned by
        // `pasted_token_and_cli_sso_refresh_are_noops` — if the device flow ever
        // DOES advertise a refresh mechanism, that pin fails loudly at the store
        // level instead of this arm quietly becoming wrong.
        ProviderCredential::OAuth(oauth) if oauth.flow == "litellm_cli_sso" => {
            debuglog::log(
                "provider-refresh: a `litellm_cli_sso` credential has no refresh token (the \
                 device-flow JWT is static) — serving the stored entry unchanged; when it \
                 expires the user re-logs in",
            );
            Ok(cred.clone())
        }
        // The `pasted_token` flow is the OTHER deliberate no-op: a pasted SSO
        // token — or the virtual key minted from one — is a static bearer with no
        // refresh token (`GenerateKeyResponse` carries none, §11d). Whether the
        // mint advertised an `expires` or not, there is nothing to rotate, and pi
        // behaves identically (no silent renewal). Same pin as above.
        ProviderCredential::OAuth(oauth) if oauth.flow == "pasted_token" => {
            debuglog::log(
                "provider-refresh: a `pasted_token` credential is a static bearer with no \
                 refresh token — serving the stored entry unchanged",
            );
            Ok(cred.clone())
        }
        // The `oidc` flow (T6, issue #127) is a REAL rotation with the sharpest
        // guard in the suite: `oidc::refresh` re-validates the refreshed
        // `id_token`'s claims and REFUSES the whole refresh when its `sub` names a
        // DIFFERENT account than the stored one (an account swap through a
        // long-lived refresh token must never reach the proxy). On an `Err` —
        // mismatch, a rejected grant, a transient 5xx — this dispatcher returns the
        // error and writes NOTHING: the loop keeps serving the stored, unexpired
        // `id_token` (T1's never-discard-on-refresh-failure discipline) and the user
        // re-logs in when it finally expires.
        ProviderCredential::Oidc(cred) if cred.flow == "oidc" => {
            let refreshed = oidc::refresh(cred, client).await?;
            Ok(ProviderCredential::Oidc(refreshed))
        }
        ProviderCredential::Oidc(cred) => Err(format!(
            "an oidc credential on the unknown flow `{}` cannot be refreshed (re-log in)",
            cred.flow
        )),
        ProviderCredential::OAuth(oauth) => refresh_oauth(oauth, client).await,
    }
}

/// The `oauth` arm: exchange the stored refresh token at the stored
/// `token_endpoint` for a new access token.
async fn refresh_oauth(
    oauth: &store::OAuthCredential,
    client: &reqwest::Client,
) -> Result<ProviderCredential, String> {
    // No endpoint = nothing to ask. A no-op, not an error: an entry that cannot
    // be refreshed is served as-is by `resolve_bearer`, and the loop must not
    // spend a backoff on a credential it was never going to refresh.
    let Some(token_endpoint) = oauth.token_endpoint.as_deref() else {
        debuglog::log(
            "provider-refresh: an oauth credential with no stored token endpoint — nothing to \
             refresh (serving the stored token)",
        );
        return Ok(ProviderCredential::OAuth(oauth.clone()));
    };
    // Same for a missing refresh token: the access token is all we hold and the
    // server has nothing to exchange it for.
    let Some(refresh_token) = oauth.refresh_token.as_deref() else {
        debuglog::log(
            "provider-refresh: an oauth credential with no stored refresh token — nothing to \
             refresh (serving the stored token)",
        );
        return Ok(ProviderCredential::OAuth(oauth.clone()));
    };
    // T1 keeps the form MINIMAL: the two RFC 6749 refresh fields only. The
    // `scope` / `resource` policy belongs to the flows that mint them (T5 / T6)
    // — sending a `resource` the IdP was never asked for is a decision, not a
    // default.
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
    ];
    let resp = client
        .post(token_endpoint)
        .form(&form)
        .send()
        .await
        .map_err(|e| format!("the token endpoint request failed: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        // The status is carried in the message so a log reader can tell a
        // rejected grant (400/401 — the refresh token is gone) from a transient
        // one (429/5xx — the loop backs off). The POLICY is identical for both
        // at this level: fail the attempt, keep the stored credential (a failed
        // refresh never discards a still-valid access token).
        return Err(format!("the token endpoint answered {status}"));
    }
    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("the token endpoint response was not JSON: {e}"))?;
    let new_access = body
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "the token response carried no `access_token`".to_string())?;
    // `expires_in` is SECONDS on the wire (RFC 6749); this store's unit is
    // MILLISECONDS (interface §3 — never "unify" with `mcp::oauth::StoredAuth`,
    // whose expiry is seconds). An absent `expires_in` KEEPS the stored expiry
    // rather than inventing one (`None` = never expires: the loop must not
    // guess a deadline the auth server never advertised).
    let expires_at = match body.get("expires_in").and_then(|v| v.as_i64()) {
        Some(secs) => Some(store::now_epoch_millis().saturating_add(secs.saturating_mul(1000))),
        None => oauth.expires_at,
    };
    // A rotated refresh token replaces the stored one; an absent one keeps the
    // stored value (a server that does not rotate must not cost us the token we
    // still hold).
    let refresh_token = body
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| oauth.refresh_token.clone());
    Ok(ProviderCredential::OAuth(store::OAuthCredential {
        access_token: new_access.to_string(),
        refresh_token,
        expires_at,
        ..oauth.clone()
    }))
}

/// The earliest stored expiry the loop should act on within `horizon` (epoch
/// millis), or `None` when nothing in the store needs attention that soon.
///
/// `horizon` is compared against the moment an entry ENTERES the refresh lead
/// (`expires_at - REFRESH_LEAD_MILLIS`), not against its raw expiry: a token
/// that is already inside the 5-minute lead is due NOW, and one that enters the
/// lead within the horizon is due on the next scan (§5's target math — "an
/// expiry inside the 5-minute lead is targeted; one beyond MAX_SLEEP is not").
///
/// An already-expired entry counts: the loop's [`MIN_SLEEP_MILLIS`] floor is
/// what turns "refresh that one now" into a bounded re-scan rather than a spin.
/// An entry with `expires_at: None` never appears here — MCP's rule: the auth
/// server never advertised an expiry, so we do not invent one.
fn earliest_expiry_within_lead(store: &ProviderAuthStore, horizon: i64) -> Option<i64> {
    store
        .providers
        .values()
        .filter_map(|cred| match cred {
            ProviderCredential::OAuth(oauth) => oauth.expires_at,
            // An `oidc` credential's `expires_at` is the SAME unit (millis) and
            // means the same thing (when the stored `id_token` dies), so the loop
            // targets it exactly like an OAuth entry (issue #127).
            ProviderCredential::Oidc(oidc) => oidc.expires_at,
        })
        // The LEAD-aware horizon: an entry is targeted when the moment it
        // ENTERES the lead (`expires_at - REFRESH_LEAD_MILLIS`) is at or before
        // the horizon — which includes an entry already inside the lead (that
        // boundary is in the past). Targeting on the raw `expires_at` instead
        // would let a token that is already inside the 5-minute lead wait for a
        // later scan.
        .filter(|at| at.saturating_sub(store::REFRESH_LEAD_MILLIS) <= horizon)
        .min()
}

/// How long the loop sleeps before its next scan: until the earliest targeted
/// expiry minus the refresh lead, clamped into
/// [`MIN_SLEEP_MILLIS`]..=[`MAX_SLEEP_MILLIS`].
///
/// An empty store (or one with nothing expiring inside the horizon) sleeps the
/// full cap — the re-scan is a cheap small-file read, and `expires_at: None`
/// must not be turned into a guessed deadline.
fn next_sleep_millis(store: &ProviderAuthStore, now: i64) -> u64 {
    let horizon = now.saturating_add(MAX_SLEEP_MILLIS as i64);
    earliest_expiry_within_lead(store, horizon).map_or(MAX_SLEEP_MILLIS, |at| {
        let lead = at
            .saturating_sub(store::REFRESH_LEAD_MILLIS)
            .saturating_sub(now);
        lead.clamp(MIN_SLEEP_MILLIS as i64, MAX_SLEEP_MILLIS as i64) as u64
    })
}

/// The transient-failure backoff for one failed refresh attempt: 5 s doubled
/// per consecutive failure, capped at 80 s (`5 * 2^i` with `i` capped at 4).
///
/// The cap exists because a gateway that is down for ten minutes must not put
/// the loop to sleep for hours: the stored token keeps serving and a re-scan is
/// cheap. `failures` counts CONSECUTIVE failures — a success resets the counter
/// (the loop's `transient_failures`).
fn backoff_millis(failures: u32) -> u64 {
    // The counter is capped BEFORE the shift so a long outage cannot overflow
    // the shift (and the saturating multiply is the belt to that brace).
    let shift = failures.min(4);
    5_000u64.saturating_mul(1u64 << shift)
}

/// The deps the refresher loop needs, owned by the `setup_dirs` seam (so a test
/// decides whether a loop starts at all — never an unconditional spawn that
/// tests inherit).
pub struct SupervisorRefresherDeps<R: tauri::Runtime> {
    /// The store path. Production fills it with [`store::auth_file_path`] (the
    /// platform DATA dir, beside `mcp-auth.json` — ruling R3; never
    /// `config_dir`); a test injects a scratch path (the `mcp::manager`
    /// `with_auth_file` shape).
    pub auth_file_path: PathBuf,
    /// The live-session push target: the SAME `Arc<SessionManager>` the app
    /// manages, so the loop never depends on a state lookup that can silently
    /// miss (a miss would leave live sessions on a stale bearer with no trace).
    pub session_manager: Arc<SessionManager>,
    /// The app handle, carried for the later waves that need managed state or
    /// an event emit from the loop (T7's budget loop is the named consumer).
    /// T1's push goes through `session_manager`, so this field is deliberately
    /// unread on the T1 path — see [`production_refresher_factory`].
    pub app_handle: tauri::AppHandle<R>,
    /// T7's budget poller (issue #132): the SHARED ledger the loop's add-on
    /// populates and the `get_provider_budget` command reads — the same
    /// `Arc<Mutex<BudgetPoller>>` the app manages, so there is ONE denial
    /// scoreboard and ONE facts view, never two that can disagree.
    ///
    /// `None` (the test-facing shape) means NO budget pass at all: the loop's
    /// add-on is skipped entirely and the sleep math is exactly T1's, so a test
    /// that does not build a poller inherits neither the polling nor a shortened
    /// wake. This is an ADD-ON by data, not a rewrite of T1's loop.
    pub budget_poller: Option<Arc<std::sync::Mutex<budget::BudgetPoller>>>,
}

/// The refresher's handle, kept REACHABLE so a test (or the app's exit path)
/// can stop the loop.
///
/// `Drop` is the census backstop (cancel + abort), which is why a value that is
/// merely dropped can never outlive its scope. Prefer [`Self::stop`] when the
/// caller can await: it proves the task exited instead of being killed.
pub struct SupervisorRefresher {
    // The parts are `Option` so BOTH [`Self::stop`] (which takes `self` by
    // value — the plan's helper shape) and the `Drop` backstop can take them:
    // a type that implements `Drop` cannot have its fields moved out, and
    // `stop` takes what it needs first so `Drop` finds `None` and no-ops.
    cancel: Option<CancellationToken>,
    handle: Option<JoinHandle<()>>,
}

impl SupervisorRefresher {
    /// Start the loop on the CURRENT tokio runtime.
    ///
    /// `None` (a DECLINE, never a panic) when the calling thread has no runtime
    /// to hold the loop: `tokio::spawn` with no reactor PANICS, so a sync caller
    /// on a bare thread must be turned down rather than crash the app. The
    /// `attention::AttentionTimer::arm` guard is the precedent, including the
    /// wording convention (a refusal is a decision the caller cannot otherwise
    /// explain from the log, so the log says so). Production does not go through
    /// here — see [`production_refresher_factory`], which names why the `setup`
    /// hook is not a tokio context.
    pub fn start<R: tauri::Runtime>(deps: &SupervisorRefresherDeps<R>) -> Option<Self> {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            debuglog::log("provider-refresh: no tokio runtime; skipping");
            return None;
        };
        spawn_loop_on(
            handle,
            deps.auth_file_path.clone(),
            deps.session_manager.clone(),
            deps.budget_poller.clone(),
        )
    }

    /// Stop the loop and AWAIT its exit (the test-facing stop: it proves the
    /// loop broke on the cancel rather than being killed by `Drop`'s abort).
    pub async fn stop(self) {
        let mut this = self;
        if let Some(cancel) = this.cancel.take() {
            cancel.cancel();
        }
        if let Some(handle) = this.handle.take() {
            let _ = handle.await;
        }
    }
}

impl Drop for SupervisorRefresher {
    fn drop(&mut self) {
        // The backstop: cancel first (the graceful break), then abort in case
        // the task is parked somewhere the cancel cannot reach before the scope
        // ends. An aborted task cannot outlive this value, which is the ADR 0078
        // guarantee the temp-dir census relies on.
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}

/// The production factory: start the loop on the app's own runtime.
///
/// THE RUNTIME QUESTION (a deviation from the plan's §2b sketch, recorded
/// because the plan's sketch would not have worked): the `setup` hook is NOT
/// executed inside a tokio context — Tauri calls it from the event loop's
/// `Ready` handler (`tauri-2.12.2/src/app.rs`, the `RuntimeRunEvent::Ready` arm
/// calls `setup(&mut self)` directly), so a bare `Handle::try_current()` probe
/// would DECLINE in production and the refresher would never run. The plan's
/// `attention::arm` precedent does not transfer: that guard's caller is an
/// `async fn` command (inside the runtime), this one is the sync `setup` hook.
/// So production asks `tauri::async_runtime` for the singleton runtime Tauri
/// itself runs commands on — the documented mechanism for spawning from `setup`
/// — and only falls back to the current handle when there is one.
///
/// The decline-on-no-runtime guarantee still holds where it matters: the
/// test-facing [`SupervisorRefresher::start`] keeps the `try_current` probe, and
/// no test path ever reaches this factory (the test-facing `setup_dirs*` entries
/// pass `None` for the refresher, so no loop is started at all).
pub fn production_refresher_factory<R: tauri::Runtime>(
    deps: &SupervisorRefresherDeps<R>,
) -> Option<SupervisorRefresher> {
    // The handle is deliberately unread on the T1 path (the push goes to the
    // manager in `deps`); naming it here keeps the "carried for T7" contract
    // visible instead of looking like an oversight.
    let _ = &deps.app_handle;
    let handle = tokio::runtime::Handle::try_current()
        .unwrap_or_else(|_| tauri::async_runtime::handle().inner().clone());
    spawn_loop_on(
        handle,
        deps.auth_file_path.clone(),
        deps.session_manager.clone(),
        deps.budget_poller.clone(),
    )
}

/// The test-facing spawn: the current-runtime probe (which DECLINES on a bare
/// thread) in front of [`spawn_loop_on`]. `SupervisorRefresher::start` is the
/// same probe, but it needs a full [`SupervisorRefresherDeps`] — i.e. a Tauri
/// app handle — to be called at all, so this is the shape the in-module tests
/// drive.
#[cfg(test)]
fn spawn_loop(
    auth_file: PathBuf,
    session_manager: Arc<SessionManager>,
) -> Option<SupervisorRefresher> {
    spawn_loop_with(auth_file, session_manager, None)
}

/// The test-facing spawn WITH the budget poller (T7's loop-math tests drive the
/// SAME loop T1 shipped — the poller is a parameter, never a second loop).
#[cfg(test)]
fn spawn_loop_with(
    auth_file: PathBuf,
    session_manager: Arc<SessionManager>,
    budget_poller: Option<Arc<std::sync::Mutex<BudgetPoller>>>,
) -> Option<SupervisorRefresher> {
    let handle = tokio::runtime::Handle::try_current()
        .map_err(|_| {
            debuglog::log("provider-refresh: no tokio runtime; skipping");
        })
        .ok()?;
    spawn_loop_on(handle, auth_file, session_manager, budget_poller)
}

/// Spawn the loop on a given runtime handle — the seam both the production
/// factory and the in-module tests use (a test needs no Tauri app to drive the
/// loop, only the store path and a `SessionManager`).
fn spawn_loop_on(
    handle: tokio::runtime::Handle,
    auth_file: PathBuf,
    session_manager: Arc<SessionManager>,
    budget_poller: Option<Arc<std::sync::Mutex<BudgetPoller>>>,
) -> Option<SupervisorRefresher> {
    let cancel = CancellationToken::new();
    let task = handle.spawn(run_loop(
        auth_file,
        session_manager,
        budget_poller,
        cancel.clone(),
    ));
    Some(SupervisorRefresher {
        cancel: Some(cancel),
        handle: Some(task),
    })
}

/// The loop body: scan → sleep (cancellably) → refresh what is due → persist +
/// push → repeat.
///
/// Every sleep is a `select!` against the cancel, so a stop is immediate rather
/// than bounded by the remaining sleep, and every failure path keeps the stored
/// credential (the acceptance rule "a transient failure never invalidates a
/// still-valid access token").
async fn run_loop(
    auth_file: PathBuf,
    session_manager: Arc<SessionManager>,
    budget_poller: Option<Arc<std::sync::Mutex<BudgetPoller>>>,
    cancel: CancellationToken,
) {
    let client = reqwest::Client::new();
    loop {
        if cancel.is_cancelled() {
            break;
        }
        let now = store::now_epoch_millis();
        let snapshot = store::load(&auth_file);
        // T7's cadence rides THIS sleep (no second timer): the wake target is
        // the earlier of T1's credential-lead target and the budget poller's
        // next arm. A `None` poller — or one with nothing to poll — yields
        // T1's number untouched, so the loop's shape and its idle cost are
        // byte-identical to wave 1's.
        let sleep = next_sleep_millis_with_budget(&snapshot, now, budget_poller.as_deref());
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(sleep)) => {}
            _ = cancel.cancelled() => break,
        }

        // Re-read AFTER the sleep: the store is written by other actors (the
        // Settings page's auth, another process's refresh), so the sleep was
        // sized against a snapshot that may no longer be current.
        let now = store::now_epoch_millis();
        let due_horizon = now.saturating_add(store::REFRESH_LEAD_MILLIS);
        let loaded = store::load(&auth_file);
        let mut transient_failures: u32 = 0;
        for (provider_id, cred) in loaded.providers {
            if cancel.is_cancelled() {
                return;
            }
            // Only a credential inside the lead is worth a token exchange:
            // refreshing a token with hours left would be one request per
            // provider per minute for nothing.
            let due = match &cred {
                ProviderCredential::OAuth(oauth) => {
                    oauth.expires_at.is_some_and(|at| at <= due_horizon)
                }
                // An `oidc` entry is due on the same rule (issue #127): the loop
                // rotates the `id_token` before it dies so the resolve arm rarely
                // has to refresh synchronously.
                ProviderCredential::Oidc(oidc) => {
                    oidc.expires_at.is_some_and(|at| at <= due_horizon)
                }
            };
            if !due {
                continue;
            }
            let refreshed = match refresh(&cred, &client).await {
                Ok(refreshed) => refreshed,
                Err(e) => {
                    // A failed attempt keeps the stored credential AND keeps
                    // that token in service (`resolve_bearer` still reads the
                    // file, and `refresh_live_credentials` is never called).
                    // Back off, then let the next scan try again.
                    debuglog::log(&format!(
                        "provider-refresh: provider `{provider_id}` refresh failed — keeping the \
                         stored token: {e}"
                    ));
                    let backoff = backoff_millis(transient_failures);
                    transient_failures = transient_failures.saturating_add(1);
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(backoff)) => {}
                        _ = cancel.cancelled() => return,
                    }
                    continue;
                }
            };
            transient_failures = 0;
            if refreshed == cred {
                // A no-op arm (no endpoint / no refresh token / a flow with no
                // refresher yet): rewriting the file would be churn with no new
                // bytes, and a push would be a `set_model` for nothing.
                continue;
            }
            if let Err(e) = store::store_credential(&auth_file, &provider_id, refreshed.clone()) {
                // The persist failed: live sessions keep their old bearer and
                // the next scan re-reads the file, so nothing is lost — but the
                // refresh must not be reported as done from here.
                debuglog::log(&format!(
                    "provider-refresh: provider `{provider_id}` refreshed but the store write \
                     failed (the next scan retries): {e}"
                ));
                continue;
            }
            // Push the new bearer to the live sessions on that provider — ONLY
            // after a successful refresh AND a successful persist, so a session
            // is never handed a token the store does not hold.
            // EXHAUSTIVE for the same reason as `refresh`'s match: a new variant
            // must be a compile error here, not a silently-wrong push. T6's
            // `Oidc` variant pushes its VALIDATED `id_token` — the same string
            // `resolve_bearer`'s arm 2 serves (interface §1: both land in
            // `Model.api_key`).
            let api_key = match &refreshed {
                ProviderCredential::OAuth(oauth) => oauth.access_token.clone(),
                ProviderCredential::Oidc(oidc) => oidc.id_token.clone(),
            };
            let pushed = session_manager
                .refresh_live_credentials(&provider_id, &api_key)
                .await;
            debuglog::log(&format!(
                "provider-refresh: provider `{provider_id}` token refreshed ({pushed} live \
                 session(s) updated)"
            ));
        }

        // ── T7's add-on: the budget tick, INSIDE this loop, behind this cancel ──
        //
        // The loop-shape law (budget.rs's module doc): the budget work is a
        // BODY of THIS loop, never a second `tokio::spawn`. `run_budget_tick`
        // does its own interval gating (the denial re-arm) and returns
        // immediately when the interval has not elapsed, so a wake that was
        // only about a credential costs nothing here.
        //
        // `execute_helpers = true`: this is not a seed (the interface §4 gate
        // belongs to the boot-time command path), and a row whose bearer comes
        // from a `!command` helper would otherwise never report a budget. The
        // resolver is T1's — this task re-derives no credential.
        if let Some(poller) = &budget_poller {
            if cancel.is_cancelled() {
                return;
            }
            budget::run_budget_tick(poller, &client, None, true).await;
        }
    }
}

/// The loop's wake target WITH the budget cadence folded in (pure, so the
/// cadence is testable without a clock): T1's credential-lead sleep, shortened
/// to the budget poller's next arm when that is sooner, clamped into
/// [`MIN_SLEEP_MILLIS`]..=[`MAX_SLEEP_MILLIS`] so a fast injectable interval can
/// never turn the loop into a spin.
///
/// The two `None` cases are the load-bearing ones: no poller at all, and a
/// poller with NO providers to poll, both return T1's sleep unchanged (an idle
/// poller must not buy a wake every 15 s for nothing).
fn next_sleep_millis_with_budget(
    store: &ProviderAuthStore,
    now: i64,
    poller: Option<&std::sync::Mutex<BudgetPoller>>,
) -> u64 {
    let credential_sleep = next_sleep_millis(store, now);
    // The lock is taken and released HERE (a sync fn, no `await` anywhere near
    // it) — the loop never holds a guard across an await.
    let budget_due = poller
        .and_then(|p| p.lock().ok())
        .and_then(|guard| guard.millis_until_next_arm(now));
    match budget_due {
        Some(due) => due
            .clamp(MIN_SLEEP_MILLIS, MAX_SLEEP_MILLIS)
            .min(credential_sleep),
        None => credential_sleep,
    }
}

// T7's budget-poller cadence tests (issue #132) MOVED to
// `tests/cadence.rs`, and this file's whole inline test region moved to
// `tests/` as a SUBJECT-split tree. Nothing was deleted: the region is
// carried by a `scripts/file-size-baseline.txt` entry that
// `check-file-size.sh` reads as "grandfathered, may not grow", and the
// instrument COUNTS an inline `#[cfg(test)] mod tests` (ADR 0112), so the
// 8 code lines PR #257's log-locking fixes needed here could not land
// without the ratchet refusing the tree. See that tree's module docs.

#[cfg(test)]
mod tests;
