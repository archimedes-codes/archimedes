//! Interactive LiteLLM login orchestration.
//!
//! The protocol helpers stay in the parent module; this subject-specific module
//! owns the entry points and keeps the existing `login` signature intact.

use std::path::Path;

use tokio_util::sync::CancellationToken;

use super::super::store::{self, ProviderCredential};
use super::{
    auth_client, authorize_url, discover, exchange_code, pkce, random_state,
    register_public_client, registration_unavailable, start_device_step, ProviderLoginStep,
};
use crate::client_identity::ClientIdentity;
use crate::oauth_callback::CallbackServer;

/// The T5 login entry: PKCE DCR first; on a discovery 404 (or a device-flow
/// start 404/405 handled by the caller's paste path) or a DCR 404/405 →
/// `cli_sso::start_device_flow`. An INVALID discovery document is an `Err`,
/// never a silent downgrade (plan §4a step 1).
///
/// - `store_path` is T1's `store::auth_file_path()` in production (ruling R3:
///   `dirs::data_dir()/archimedes/provider-auth.json`, BESIDE `mcp-auth.json` —
///   never `config_dir`), and a scratch path in tests (the injection shape the
///   `mcp::manager` tests use for `mcp-auth.json`).
/// - `open_browser` is the ADR 0051 seam (production = `crate::open::open(url,
///   None)`; tests = a closure that `reqwest::get`s the authorize URL so the mock
///   proxy's 302 lands on the bound callback — MCP's proven pattern, so NO test
///   ever launches a real browser).
///
/// `code_verifier` NEVER leaves the process: it is held in this stack frame,
/// sent only to `token_endpoint` over the mock/real HTTPS client, and never
/// written to the store (only the exchanged token pair is persisted, via the
/// existing atomic 0600 `store::store_credential`).
pub async fn login(
    provider_id: &str,
    base_url: &str,
    store_path: &Path,
    open_browser: &(dyn Fn(&str) + Send + Sync),
    cancel: &CancellationToken,
) -> Result<ProviderLoginStep, String> {
    login_with_identity(
        provider_id,
        base_url,
        store_path,
        open_browser,
        cancel,
        &ClientIdentity::default(),
    )
    .await
}

/// The identity-aware form of [`login`]. The existing entry point delegates
/// here with [`ClientIdentity::default`], so its signature and default DCR name
/// remain unchanged while callers can inject an identity for another client.
pub async fn login_with_identity(
    provider_id: &str,
    base_url: &str,
    store_path: &Path,
    open_browser: &(dyn Fn(&str) + Send + Sync),
    cancel: &CancellationToken,
    identity: &ClientIdentity,
) -> Result<ProviderLoginStep, String> {
    let base = base_url.trim_end_matches('/');
    let client = auth_client()?;
    let meta = match discover(base, &client).await? {
        Some(meta) => meta,
        // Discovery 404 → the legacy CLI SSO device flow (the tier the issue
        // names). A device-flow start that 404s/405s is the caller's cue to fall
        // to the pasted-token command (T8 surfaces that choice).
        None => return start_device_step(base, &client).await,
    };
    let server = CallbackServer::bind_with(0, "/callback")
        .await
        .map_err(|e| format!("could not bind the OAuth callback listener: {e}"))?;
    let redirect_uri = server.redirect_uri().to_string();
    let creds = match register_public_client(&meta, &redirect_uri, identity, &client).await {
        Ok(creds) => creds,
        // A proxy that serves discovery WITHOUT registration (the DCR endpoint
        // 404s/405s, or is simply absent) → the device flow, per the dispatch's
        // "degrades correctly when DCR 404s". Any other registration failure is
        // surfaced — a 500 from the registration endpoint is a real problem, not
        // a missing feature.
        Err(e) => {
            if registration_unavailable(&e) {
                return start_device_step(base, &client).await;
            }
            return Err(e);
        }
    };
    let (verifier, challenge) = pkce();
    let state = random_state();
    let url = authorize_url(
        &meta.authorization_endpoint,
        &creds.client_id,
        &redirect_uri,
        &state,
        &challenge,
        meta.resource.as_deref(),
    );
    // Fire-and-forget: a failure to launch the browser is NOT fatal — the URL is
    // reported so the user can open it by hand (MCP's manual-URL precedent).
    open_browser(&url);
    let callback = server
        .wait(&state, super::CALLBACK_TIMEOUT, cancel)
        .await
        .map_err(|e| format!("{e} (authorization URL: {url})"))?;
    let cred = exchange_code(
        &meta,
        &creds,
        &callback.code,
        &verifier,
        &redirect_uri,
        &client,
        base,
    )
    .await?;
    store::store_credential(store_path, provider_id, ProviderCredential::OAuth(cred))?;
    Ok(ProviderLoginStep::Authenticated)
}
