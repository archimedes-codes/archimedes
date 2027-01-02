//! The Settings IPC surface: the `#[tauri::command]` wrappers over the
//! `crate::config` service (the `settings.json` model + I/O live there —
//! this module is the IPC layer only) + the wire DTOs (`ModelDto`,
//! `KnownProviderDto`, `ProviderBudgetDto`, `ProviderBudgetDtoResponse`).

use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use tauri::State;

use crate::agent::harness::{tool_specs, Model};
use crate::agent::provider_auth::{budget, BudgetPoller};
use crate::agent::{SessionManager, SettingsError};
use crate::config::{load_settings, write_settings, KnownProvider, Settings, KNOWN_PROVIDERS};

/// Read the settings. Always succeeds (see `load_settings`); the `Result`
/// is kept for command-shape stability but is never `Err`.
#[tauri::command]
pub async fn get_settings(
    state: State<'_, Arc<SessionManager>>,
) -> Result<Settings, SettingsError> {
    Ok(load_settings(state.config_dir()))
}

/// Persist the settings (overwrites the file).
///
/// (Fulcrum T3) After a SUCCESSFUL write, the three live-reload fields are
/// PUSHED to every live Worker (`push_config_update`). This is the production
/// trigger for the `config-update` frame, and it is the reason the Worker was
/// allowed to stop reading `settings.json`: the per-turn
/// `PermissionContext::refresh` re-read (ADR 0030 Deviation 4) and the
/// per-dispatch `agentOverrides` re-read (ADR 0023) are replaced by this push,
/// so "edit Settings, it applies at the next prompt, no restart" still holds.
/// Without this call the frame exists and nothing sends it — every test of the
/// frame would pass while the property stayed broken.
///
/// BEST-EFFORT and deliberately unchecked: the file is already written by the
/// time the push runs, so a session whose Worker is mid-teardown must not turn
/// a SAVE that succeeded into an error the Settings UI reports. A Worker that
/// is not running has nothing to reload; it picks the values up from the
/// envelope when its next session starts.
#[tauri::command]
pub async fn save_settings(
    state: State<'_, Arc<SessionManager>>,
    settings: Settings,
) -> Result<(), SettingsError> {
    // The delivered-count is discarded: a save must not fail because a Worker
    // was mid-teardown (see the doc above).
    save_settings_and_push(&state, &settings).await.map(|_| ())
}

/// The `save_settings` body, factored out so the PUSH TRIGGER is testable:
/// `tauri::State` cannot be constructed in a unit test (the repo's own note in
/// `commands::update`'s tests records the same wall), and "the save actually
/// pushes" is exactly the property a green suite would otherwise fake. A test
/// calls THIS with a real `SessionManager` and a real attached Worker.
///
/// Returns the number of Workers the push reached — discarded by the command
/// (best-effort), asserted on by the test.
pub(crate) async fn save_settings_and_push(
    state: &Arc<SessionManager>,
    settings: &Settings,
) -> Result<usize, SettingsError> {
    write_settings(state.config_dir(), settings).map_err(SettingsError::SaveFailed)?;
    Ok(state.push_config_update(settings).await)
}

/// The effective catalog's models (the frontend's Default-model select +
/// the provider rows' discovery status).
/// `force_refresh` = a provider id whose discovery cache entry is bypassed
/// (the settings page's refresh affordance); `None` = cached.
#[tauri::command]
pub async fn list_models(
    state: State<'_, Arc<SessionManager>>,
    force_refresh: Option<String>,
) -> Result<Vec<ModelDto>, SettingsError> {
    // (issue #129) `execute_helpers = false`: the BOOT seed never spawns a
    // `!command` key helper; every interactive caller passes `true`.
    let catalog = state
        .effective_catalog(force_refresh.as_deref(), false)
        .await;
    // (#85) A refresh must reach LIVE sessions, not just new ones: the context
    // window is copied into each session's `AgentLoop` at spawn, so without this
    // a corrected window is invisible to every running session (and, since that
    // same window is the compaction threshold's input, the session silently
    // over-compacts). Scoped to the refreshed provider — a plain cached read
    // (`force_refresh: None`, the settings page's initial load) pushes nothing.
    if let Some(provider_id) = force_refresh.as_deref() {
        let refreshed: Vec<crate::agent::harness::catalog::Model> = catalog
            .models
            .iter()
            .filter(|m| m.provider == provider_id)
            .cloned()
            .collect();
        state.refresh_live_models(&refreshed).await;
    }
    Ok(catalog.models.iter().map(ModelDto::from).collect())
}

/// Snapshot of per-provider discovery reachability (`provider_id -> reachable`),
/// populated by `list_models`. Distinguishes a connected provider returning
/// 0 models (`true`) from an unreachable provider (`false`).
#[tauri::command]
pub async fn list_provider_statuses(
    state: State<'_, Arc<SessionManager>>,
) -> Result<std::collections::HashMap<String, bool>, SettingsError> {
    Ok(provider_discovery_statuses(&state).await)
}

pub(crate) async fn provider_discovery_statuses(
    state: &SessionManager,
) -> std::collections::HashMap<String, bool> {
    let cache = state.discovery_cache.lock().await;
    cache
        .iter()
        .map(|(k, v)| (k.clone(), v.succeeded))
        .collect()
}

/// The camelCase wire shape (the `Model` struct itself is NOT renamed —
/// `capabilities_json` embeds composed keys, not `Model`, so a DTO here
/// is the safe choice over renaming the struct). Wire-out-only by design
/// (no `Deserialize` — the command only returns it).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDto {
    pub id: String,
    pub provider: String,
    pub context_window: u32,
    pub supports_thinking: bool,
    pub thinking_levels: Vec<String>,
    /// The tool-support marker — the picker's REASON cue (an unselectable model on a
    /// supported wire is a different sentence from one with no tool support).
    pub supports_tools: bool,
    /// `Model::is_selectable()` — the STATE. Projected, never recomputed here: a second
    /// copy of the predicate is how a picker starts offering a model the catalog refuses.
    pub selectable: bool,
}

impl From<&Model> for ModelDto {
    fn from(m: &Model) -> Self {
        Self {
            id: m.id.clone(),
            provider: m.provider.clone(),
            context_window: m.context_window,
            supports_thinking: m.supports_thinking,
            thinking_levels: m.thinking_levels.clone(),
            supports_tools: m.supports_tools,
            selectable: m.is_selectable(),
        }
    }
}

/// The tool names a Session can be advertised, sorted (the Settings page's
/// enabled-tools checkbox list) — the COMPOSED set, both owners.
///
/// ADR 0102 §2.3 names this as one of the two read sites that must switch to the
/// composed set or the ownership claim is a slogan. The other is the engine's
/// `advertised_tool_specs`. Composition is `tool_specs()` (the crate's 19
/// **Engine tool**s) ++ [`crate::agent::host_tools::host_tool_specs`] (this repo's
/// 9 **Host tool**s) — the same two halves the engine composes onto a Session's
/// advertised set from `StartEnv.host_tools`. Reading only the crate's list here
/// silently omitted every host tool: the "advertised to the model, invisible to
/// Settings" split, and board verbs a user could not disable through
/// `enabled_tools`.
///
/// STATELESS (no `tauri::State` param — the command needs no state: BOTH halves are
/// free functions, and a host spec is a static description, not a handle on the
/// `Db`; the host tool's SUBSTANCE reaches the `Db` at call time, over the
/// `HostToolCall` frame). That is also why the frontend's `listTools()` wrapper and
/// `App.tsx`'s boot `Promise.all` do not move with this change.
#[tauri::command]
pub async fn list_tools() -> Result<Vec<String>, SettingsError> {
    let mut names: Vec<String> = tool_specs()
        .into_iter()
        .chain(crate::agent::host_tools::host_tool_specs())
        .map(|t| t.name)
        .collect();
    names.sort(); // deterministic UI order
    Ok(names)
}

/// The camelCase wire shape (the `KnownProvider` itself is NOT renamed —
/// a DTO, the `ModelDto` pattern). Wire-out-only by design (no
/// `Deserialize` — the command only returns it).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownProviderDto {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api: String,
    pub key_url: String,
}

impl From<&KnownProvider> for KnownProviderDto {
    fn from(k: &KnownProvider) -> Self {
        Self {
            id: k.id.into(),
            name: k.name.into(),
            base_url: k.base_url.into(),
            api: k.api.as_str().into(),
            key_url: k.key_url.into(),
        }
    }
}

/// The known-providers catalog (the Settings' picker's data source —
/// ADR 0024). STATELESS (no `tauri::State` param — the `list_tools`
/// pattern: the command needs no state).
#[tauri::command]
pub async fn list_known_providers() -> Result<Vec<KnownProviderDto>, SettingsError> {
    Ok(KNOWN_PROVIDERS.iter().map(KnownProviderDto::from).collect())
}

/// The OFF check, run BEFORE `classify_server`.
///
/// `classify_server` returns `None` for three different reasons — `disabled:
/// true`, a legacy `type: "sse"`, and an entry with neither a `url` nor a
/// `command` — and both MCP commands below collapsed all three into "need a
/// `url` or a `command`". That sentence is FALSE about a deliberately
/// switched-off entry: it reports the user's own choice as a broken config.
/// `SettingsError::Other` renders `{0}` bare, so the sentence stands alone —
/// `InvalidMcpServer` would wrap it in "invalid MCP server entry (…)", which
/// is the very claim this check exists to stop making. The predicate mirrors
/// `classify_server`'s `as_bool() == Some(true)`, so a non-bool
/// `"disabled": "yes"` is NOT off — and the Settings row agrees.
///
/// `auth_mcp_server` shares this check, and its copy is REACHABLE without the
/// OAuth stack: the pre-check returns BEFORE `classify_server`, so a
/// `disabled: true` entry never reaches `authenticate_server`, never opens a
/// browser and never touches a socket. `auth_mcp_server` is a plain `async fn`
/// (the `test_mcp_server` precedent — `#[tauri::command]` does not prevent
/// direct invocation), so the second call site is pinned too, by
/// `the_off_precheck_runs_in_auth_mcp_server_too_before_any_oauth_call`. That
/// test matters because a shared helper invites exactly the copy-paste
/// regression it now catches: a pre-check pushed below `classify_server` here,
/// or dropped from this call site alone, leaves every `test_mcp_server` test
/// green.
fn disabled_mcp_server_error(entry: &Value) -> Option<SettingsError> {
    let off = entry
        .as_object()
        .and_then(|m| m.get("disabled"))
        .and_then(Value::as_bool)
        == Some(true);
    off.then(|| {
        SettingsError::Other("this server is switched off — turn it on to test it".to_string())
    })
}

/// Test ONE MCP server definition (the Settings page's Test action, ADR
/// 0019): a one-shot bounded connect + `tools/list`. `Ok` = the tool
/// count; `Err` = the error text (surfaced verbatim in the row — a
/// `needs-auth` / a network failure). The entry is the `settings.json`
/// `mcpServers` entry VERBATIM (pi's shape — classified, not re-shaped).
#[tauri::command]
pub async fn test_mcp_server(name: Option<String>, entry: Value) -> Result<u32, SettingsError> {
    if let Some(err) = disabled_mcp_server_error(&entry) {
        return Err(err);
    }
    let def = crate::agent::mcp::types::classify_server(&entry).ok_or_else(|| {
        SettingsError::InvalidMcpServer("need a `url` or a `command`".to_string())
    })?;
    let timeout = std::time::Duration::from_secs(10);
    crate::agent::mcp::manager::test_server(name.as_deref(), &def, Path::new("."), timeout)
        .await
        .map(|n| n as u32)
        .map_err(|err| {
            if err == crate::agent::mcp::http::NEEDS_AUTH {
                SettingsError::McpNeedsAuth(err)
            } else {
                SettingsError::McpTestFailed(err)
            }
        })
}

/// Run interactive OAuth authentication for an MCP server (Settings UI).
#[tauri::command]
pub async fn auth_mcp_server(name: String, entry: Value) -> Result<String, SettingsError> {
    if let Some(err) = disabled_mcp_server_error(&entry) {
        return Err(err);
    }
    let def = crate::agent::mcp::types::classify_server(&entry).ok_or_else(|| {
        SettingsError::InvalidMcpServer("need a `url` or a `command`".to_string())
    })?;
    // (T5/S3, edge E6) `authenticate_server` moved to `fulcrum-core` with `mcp`
    // and the browser-opening step became an injected `OpenRequester`, because
    // `crate::open` is `tauri` and cannot move. This is the seam's ONLY
    // out-of-`agent/` call site, so it is the one file outside `agent/` this
    // sub-step touches — the plan's acceptance line ("zero edits to the 20
    // outside-`agent/` files") cannot survive a signature change on a function
    // this file calls, and passing the desktop's own opener is the minimal edit
    // that keeps the behaviour: the Settings page's Authenticate button still
    // reaches `crate::open::open(url, None)`, the ONE External-open policy.
    crate::agent::mcp::manager::authenticate_server(
        &name,
        &def,
        crate::open::desktop_open_requester().as_ref(),
    )
    .await
    .map_err(SettingsError::McpAuthFailed)
}

/// Test ONE Search provider: one canned query, reporting the hit count or the
/// error. Mirrors `test_mcp_server` — a 10 s bound, the error text
/// surfaced VERBATIM (it is the actionable one: a 401, a 429, a SearXNG
/// instance without `json` in `enabled_formats`).
#[tauri::command]
pub async fn test_search_provider(
    provider: String,
    settings: serde_json::Value,
) -> Result<usize, SettingsError> {
    use crate::agent::web::config::{WebConfig, SEARCH_PROVIDERS};
    use crate::config::WebSettings;

    if !SEARCH_PROVIDERS.contains(&provider.as_str()) {
        return Err(SettingsError::UnknownSearchProvider(
            provider,
            SEARCH_PROVIDERS.join(", "),
        ));
    }

    let web_settings: WebSettings = if let Some(web_val) = settings.get("web") {
        serde_json::from_value(web_val.clone()).unwrap_or_default()
    } else {
        serde_json::from_value(settings.clone()).unwrap_or_default()
    };

    let web_config = WebConfig::from_web_settings(Some(&web_settings));

    let providers = crate::agent::web::providers::registry::all_providers();
    let target = providers
        .iter()
        .find(|p| p.id() == provider)
        .ok_or_else(|| {
            SettingsError::UnknownSearchProvider(provider.clone(), SEARCH_PROVIDERS.join(", "))
        })?;

    if !target.is_available(&web_config) {
        return Err(SettingsError::SearchNotConfigured(provider));
    }

    let timeout = std::time::Duration::from_secs(10);
    let cancel = tokio_util::sync::CancellationToken::new();
    let opts = crate::agent::web::providers::types::SearchOpts {
        provider: Some(provider.clone()),
        ..Default::default()
    };

    let outcome = tokio::time::timeout(
        timeout,
        crate::agent::web::providers::registry::execute_search(
            &["archimedes".to_string()],
            &opts,
            &web_config,
            &cancel,
        ),
    )
    .await
    .map_err(|_| SettingsError::SearchTimeout(provider))?
    .map_err(SettingsError::SearchFailed)?;

    Ok(outcome.results.len())
}

/// (ADR 0030 Task 5) Whether a `Sandboxed` `bash` can actually be confined
/// here: Linux + a kernel that enforces Landlock. Everywhere else `false`
/// (the sandbox module is not even compiled), and the tier FAILS CLOSED — so
/// Settings must grey the option out and say why rather than offer a choice
/// that only produces errors. STATELESS (the `list_tools` pattern).
#[tauri::command]
pub async fn shell_sandbox_available() -> Result<bool, SettingsError> {
    Ok(crate::agent::tools::shell_sandbox_available())
}

// ── the interactive provider login (issue #126, T5) ───────────────────────
//
// The Rust command surface for LiteLLM's three-tier interactive login. The flow
// LOGIC lives in `agent/provider_auth::{litellm_oauth, cli_sso}` (these commands
// are thin wrappers — the `auth_mcp_server` pattern: call the flow, map `Err` →
// `SettingsError::Other`, return the DTO), and the wire DTOs are declared THERE
// and re-exported HERE, so the type the flow produces and the type T8 renders are
// ONE type (the deviation from the plan's "declare the DTO in this module" is
// recorded in the commit message — a DTO declared in the IPC layer would force
// the flow module to depend on the IPC layer).
//
// STATELESS (no `tauri::State` — the `list_tools` pattern): the provider row's
// `baseUrl` comes from the renderer and the store path resolves inside via
// `provider_auth::store::auth_file_path()` (ruling R3: the platform DATA dir,
// beside `mcp-auth.json`). The flow functions take the path as a parameter, so
// the tests drive them against a scratch dir and nothing here can reach the real
// store from a test.

/// The login's wire steps, re-exported as this module's wire surface (the
/// `ModelDto` pattern: camelCase, Serialize-only). T8's TypeScript mirrors THIS.
pub use crate::agent::provider_auth::{ProviderLoginStep, TeamDto};

/// Run LiteLLM's PKCE DCR login (falling back to the CLI SSO device flow when
/// discovery or dynamic client registration is unavailable).
///
/// BLOCKS until the browser callback completes (up to 10 minutes) — the
/// `auth_mcp_server` shape, which T8's "signing in…" badge pattern already
/// assumes. Returns `Authenticated`, or the `DevicePending` step whose code the
/// UI shows while it polls [`provider_login_sso_poll`].
#[tauri::command]
pub async fn provider_login_oauth(
    provider_id: String,
    base_url: String,
) -> Result<ProviderLoginStep, SettingsError> {
    let cancel = tokio_util::sync::CancellationToken::new();
    // The ADR 0051 opener seam — `crate::open` is the ONE opener policy and it is
    // callable from Rust (the MCP OAuth flow's `production_open_browser`
    // precedent). NO opener plugin is added to Rust for this.
    let open_browser: Box<dyn Fn(&str) + Send + Sync> = Box::new(|url| {
        let _ = crate::open::open(url, None);
    });
    crate::agent::provider_auth::litellm_oauth::login(
        &provider_id,
        &base_url,
        &crate::agent::provider_auth::store::auth_file_path(),
        &open_browser,
        &cancel,
    )
    .await
    .map_err(SettingsError::Other)
}

/// Run the direct OIDC PKCE login for a provider row (Settings UI; the button
/// itself is T8's — this is the command it calls, issue #127).
///
/// `config` is the row's `oidc` object VERBATIM (`{ issuer, clientId, scope?,
/// redirectPorts? }`) rather than a re-read of the saved settings: the flow must
/// run against the exact values the user is looking at, and load-patch-save would
/// round-trip a stale copy.
///
/// BLOCKS until the browser callback completes (up to 10 minutes) — the
/// `auth_mcp_server` shape. `Ok` is the `"{providerId}: authenticated"` string;
/// `Err` is one of the three OIDC `SettingsError` kinds, and an
/// `oidc_auth_failed` message carries the authorize URL when no callback port
/// could bind (ADR 0018's manual-completion path).
#[tauri::command]
pub async fn provider_login_oidc(
    provider_id: String,
    config: Value,
) -> Result<String, SettingsError> {
    // The ADR 0051 opener seam — `crate::open` is the ONE opener policy, and the
    // second argument is `cwd`, so `None` means URL pass-through (a path-join can
    // never mangle an authorize URL).
    let open_browser: Box<dyn Fn(&str) + Send + Sync> = Box::new(|url| {
        let _ = crate::open::open(url, None);
    });
    provider_login_oidc_with(
        &provider_id,
        config,
        &crate::agent::provider_auth::store::auth_file_path(),
        &open_browser,
    )
    .await
}

/// The command's tested CORE (all four artifacts injected: the id, the config,
/// the STORE PATH, the opener). The `#[tauri::command]` wrapper above is the thin
/// shell that supplies the production store path and the real opener — the
/// `auth_mcp_server` / `authenticate_server` split, so NO test path can reach
/// `crate::open::open` or the real data-dir store (ruling R3: the real store is
/// `dirs::data_dir()/archimedes/provider-auth.json`; a test passes a scratch path).
pub(crate) async fn provider_login_oidc_with(
    provider_id: &str,
    config: Value,
    store_path: &Path,
    open_browser: &(dyn Fn(&str) + Send + Sync),
) -> Result<String, SettingsError> {
    use crate::agent::provider_auth::{oidc, store};
    let oidc_config: crate::config::OidcConfig = serde_json::from_value(config)
        .map_err(|e| SettingsError::InvalidOidcConfig(e.to_string()))?;
    let cancel = tokio_util::sync::CancellationToken::new();
    let session = oidc::authenticate_oidc(&oidc_config, &cancel, open_browser)
        .await
        .map_err(SettingsError::OidcAuthFailed)?;
    let credential = oidc::credential_from_session(&session, &oidc_config);
    store::store_credential(
        store_path,
        provider_id,
        store::ProviderCredential::Oidc(credential),
    )
    .map_err(SettingsError::OidcStoreFailed)?;
    Ok(format!("{provider_id}: authenticated"))
}

/// One device-flow poll TICK (the legacy CLI SSO tier): `GET
/// {base}/sso/cli/poll/{login_id}` with the `x-litellm-cli-poll-secret` header.
///
/// ONE tick, deliberately — the 2 s cadence (`cli_sso::SSO_POLL_INTERVAL`) is
/// driven by T8's timer so the user code stays on screen and the invoke never
/// blocks (plan §4f). `team_id` is the SECOND poll that IS the team-selection
/// round-trip (the proxy reads the choice as a `?team_id=` query param on this
/// SAME endpoint — verified against LiteLLM's source; there is no team-choice
/// POST for a desktop client): pass `None` for a plain tick, or the chosen id
/// after a `ChooseTeam` step (or use [`provider_login_sso_choose_team`], which is
/// the same request with the id required).
///
/// An expired/unknown session (`400`) or a rejected secret (`403`) is TERMINAL:
/// the error text says to restart the login, and the UI must stop polling.
///
/// `provider_id` is required (DEVIATION from the plan's §4f signature, which
/// omitted it): the store is keyed by PROVIDER id (`resolve_bearer` looks the row
/// up by `provider.id`), so a credential stored under the device `login_id` could
/// never be served. The UI has the id in hand — it started the login for a row.
#[tauri::command]
pub async fn provider_login_sso_poll(
    provider_id: String,
    login_id: String,
    poll_secret: String,
    base_url: String,
    team_id: Option<String>,
) -> Result<ProviderLoginStep, SettingsError> {
    let client = crate::agent::provider_auth::cli_sso::poll_client();
    let session = crate::agent::provider_auth::cli_sso::DeviceSession {
        login_id: login_id.clone(),
        poll_secret: poll_secret.clone(),
        user_code: String::new(),
        expires_in: None,
        verification_uri_complete: None,
    };
    let outcome = crate::agent::provider_auth::cli_sso::poll_once_typed(
        &base_url,
        &session,
        team_id.as_deref(),
        &client,
    )
    .await
    .map_err(|err| match err {
        crate::agent::provider_auth::cli_sso::PollError::Expired(msg) => {
            SettingsError::SsoSessionExpired(msg)
        }
        crate::agent::provider_auth::cli_sso::PollError::Failed(msg) => SettingsError::Other(msg),
    })?;
    device_step_from_outcome(&base_url, &provider_id, &login_id, &poll_secret, outcome)
}

/// The interactive team choice (a `TeamDto` from the last `ChooseTeam` step):
/// ONE re-poll with `?team_id=<id>` — the verified wire.
#[tauri::command]
pub async fn provider_login_sso_choose_team(
    provider_id: String,
    login_id: String,
    poll_secret: String,
    base_url: String,
    team_id: String,
) -> Result<ProviderLoginStep, SettingsError> {
    let client = crate::agent::provider_auth::cli_sso::poll_client();
    let session = crate::agent::provider_auth::cli_sso::DeviceSession {
        login_id: login_id.clone(),
        poll_secret: poll_secret.clone(),
        user_code: String::new(),
        expires_in: None,
        verification_uri_complete: None,
    };
    let outcome =
        crate::agent::provider_auth::cli_sso::choose_team(&base_url, &session, &team_id, &client)
            .await
            .map_err(SettingsError::Other)?;
    device_step_from_outcome(&base_url, &provider_id, &login_id, &poll_secret, outcome)
}

/// Paste a token from `{base}/sso/key/generate`. With `mint_virtual_key`, FIRST
/// `POST {base}/key/generate` with `Authorization: Bearer <token>` and an EMPTY
/// `{}` body (the verified mint wire) and store the minted key; ANY mint failure
/// degrades to storing the pasted token (a virtual-key generation failure must
/// never fail the paste).
#[tauri::command]
pub async fn provider_login_paste_token(
    provider_id: String,
    base_url: String,
    token: String,
    mint_virtual_key: bool,
) -> Result<ProviderLoginStep, SettingsError> {
    let client = crate::agent::provider_auth::cli_sso::poll_client();
    crate::agent::provider_auth::cli_sso::store_pasted(
        &base_url,
        &provider_id,
        &token,
        mint_virtual_key,
        &crate::agent::provider_auth::store::auth_file_path(),
        &client,
    )
    .await
    .map(|_| ProviderLoginStep::Authenticated)
    .map_err(SettingsError::Other)
}

/// Turn one device-flow poll outcome into the step T8 renders, storing the
/// credential when the flow is ready. The `poll_secret` is re-carried on the
/// interactive steps so the UI can round-trip it (it is a bearer for the poll
/// endpoint and it dies with the session — the same trust level as an MCP server
/// entry holding its headers).
fn device_step_from_outcome(
    base_url: &str,
    provider_id: &str,
    login_id: &str,
    poll_secret: &str,
    outcome: crate::agent::provider_auth::cli_sso::PollOutcome,
) -> Result<ProviderLoginStep, SettingsError> {
    use crate::agent::provider_auth::cli_sso::PollOutcome;
    match outcome {
        PollOutcome::Ready { .. } => {
            crate::agent::provider_auth::cli_sso::store_device_token(
                &crate::agent::provider_auth::store::auth_file_path(),
                provider_id,
                base_url,
                &outcome,
            )
            .map_err(SettingsError::Other)?;
            Ok(ProviderLoginStep::Authenticated)
        }
        PollOutcome::NeedsTeam(teams) => Ok(ProviderLoginStep::ChooseTeam {
            login_id: login_id.to_string(),
            poll_secret: poll_secret.to_string(),
            teams: teams
                .into_iter()
                .map(|t| TeamDto {
                    team_id: t.team_id,
                    team_alias: t.team_alias,
                })
                .collect(),
        }),
        // Still waiting on the browser leg: the step re-carries the code + link
        // so a renderer can keep them on screen (the UI holds the state; the
        // command stays stateless). `userCode` is EMPTY here on purpose — the
        // proxy never echoes the code back on a poll (it is issued by `start`
        // only, §11a), so the renderer keeps the one it was given rather than
        // blanking it with a fabricated value.
        PollOutcome::Pending => Ok(ProviderLoginStep::DevicePending {
            login_id: login_id.to_string(),
            poll_secret: poll_secret.to_string(),
            user_code: String::new(),
            verification_url: crate::agent::provider_auth::cli_sso::verification_url(
                base_url, login_id,
            ),
        }),
    }
}

// ── the spend/budget read (issue #132, T7) ─────────────────────────────────
//
// The DTO + command T8's Settings section consumes. The POLLING lives in
// `agent::provider_auth::budget` (the refresher loop's add-on owns the cadence
// and the denial memory); this module only reshapes the ledger into the wire and
// offers the one-hop on-demand refresh. The bearer is T1's resolver, reached
// through `run_budget_tick` — this command re-resolves NO credential itself
// (interface §4).

/// ONE budget figure row the Settings page can render (or hide). Wire-out only
/// (the `ModelDto` pattern: camelCase, `Serialize`-only — no `Deserialize`).
///
/// `entitled` is the load-bearing UI discriminator: `true` means the hop was
/// attempted and READ BACK data. A hop the key may not read is omitted from the
/// wire entirely rather than sent as an `entitled: false` row — "not offered" is
/// the ABSENCE of a row, which is the frontend's existing empty-state pattern
/// and can never be mistaken for a failure the user must react to.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderBudgetDto {
    /// Which endpoint this row describes: `"key"` | `"user"` | `"team"`.
    pub level: String,
    /// The request was attempted and read back data (the entitlement signal).
    pub entitled: bool,
    /// The row's label: the user id or the team alias (`None` for the key row,
    /// whose alias the proxy does not name here).
    pub label: Option<String>,
    pub spend: Option<f64>,
    pub max_budget: Option<f64>,
    /// `maxBudget - spend` — only when BOTH are known and the budget is
    /// positive (an unlimited key has no remaining to show).
    pub remaining: Option<f64>,
    /// The ISO8601 budget-reset instant as the proxy reported it.
    pub budget_reset_at: Option<String>,
}

/// One provider's budget rows.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderBudgetDtoResponse {
    pub provider_id: String,
    pub rows: Vec<ProviderBudgetDto>,
}

/// The facts → wire mapping. A `None` fact (denied, rate-limited, unreachable,
/// or never polled) contributes NO row; a team list contributes one row each.
///
/// **Why this is a function and not the `impl From<&BudgetFacts> for
/// Vec<ProviderBudgetDto>` it used to be (T7/S7.2).** `BudgetFacts` now lives in
/// `archimedes-codes-harness`, so that impl would name a foreign trait (`From`) with a
/// foreign type on the left (`&BudgetFacts`) and only `Vec` — also foreign —
/// before any local type: `E0117`, the orphan rule. Moving a type across a
/// package boundary therefore forbids the desktop from implementing a `From`
/// conversion *for* it. A plain function is the same mapping with the same body;
/// `Vec::from(&f)` becomes `budget_rows(&f)`. Behaviour is identical (both call
/// sites and the pin test below run the same code).
fn budget_rows(facts: &crate::agent::provider_auth::budget::BudgetFacts) -> Vec<ProviderBudgetDto> {
    use crate::agent::provider_auth::budget::BudgetFacts as Facts;
    let mut rows: Vec<ProviderBudgetDto> = Vec::new();
    let Facts { key, user, teams } = facts;
    if let Some(key) = key {
        rows.push(ProviderBudgetDto {
            level: crate::agent::provider_auth::budget::BudgetEndpoint::KeyInfo
                .level()
                .to_string(),
            entitled: true,
            label: None,
            spend: key.spend,
            max_budget: key.max_budget,
            remaining: key.remaining,
            budget_reset_at: key.budget_reset_at.clone(),
        });
    }
    if let Some(user) = user {
        rows.push(ProviderBudgetDto {
            level: crate::agent::provider_auth::budget::BudgetEndpoint::UserInfo
                .level()
                .to_string(),
            entitled: true,
            label: user.user_id.clone(),
            spend: user.spend,
            max_budget: user.max_budget,
            remaining: user.remaining,
            budget_reset_at: user.budget_reset_at.clone(),
        });
    }
    for team in teams {
        rows.push(ProviderBudgetDto {
            level: crate::agent::provider_auth::budget::BudgetEndpoint::TeamInfo
                .level()
                .to_string(),
            entitled: true,
            label: team.team_alias.clone().or_else(|| team.team_id.clone()),
            spend: team.spend,
            max_budget: team.max_budget,
            remaining: team.remaining,
            budget_reset_at: team.budget_reset_at.clone(),
        });
    }
    rows
}

/// The per-provider spend/budget rows (T8's read; the Settings-page MOUNT fetch,
/// not an App-boot fetch).
///
/// `force_refresh = Some(provider_id)` runs ONE on-demand poll of that provider
/// first (the row's refresh affordance); `None` serves the poller's latest
/// facts, which the refresher loop re-arms every
/// [`crate::agent::provider_auth::budget::BUDGET_POLL_INTERVAL_MILLIS`].
///
/// THE degrade contract (interface §1): this command NEVER errors because an
/// endpoint was unentitled — that row is simply absent (and the denial memory
/// keeps the hop quiet). A poller that is not managed at all (a test app built
/// through the `setup_dirs*` test seams, which start no loop) answers
/// `Ok(vec![])`: "nothing offered", never an error the UI would have to explain.
/// `force_refresh` on a provider the poller does not know is likewise a no-op,
/// not an error.
///
/// STATELESS apart from the ledger handle: no `tauri::State<Arc<SessionManager>>`
/// (the `list_tools` precedent — the command needs no session state, only the
/// managed ledger, which it reads through `AppHandle::try_state` BECAUSE that is
/// what makes the absent-ledger degrade expressible: a `State<_>` parameter for
/// state a test app never manages would fail the invoke instead of answering
/// `Ok(vec![])`.
#[tauri::command]
pub async fn get_provider_budget(
    app: tauri::AppHandle,
    force_refresh: Option<String>,
) -> Result<Vec<ProviderBudgetDtoResponse>, SettingsError> {
    use tauri::Manager as _;
    let poller = match app.try_state::<Arc<std::sync::Mutex<BudgetPoller>>>() {
        Some(managed) => managed.inner().clone(),
        // No ledger managed ⇒ no loop ⇒ no facts. The empty answer IS the
        // degrade (a Settings section that renders nothing beats an error).
        None => return Ok(Vec::new()),
    };

    if let Some(provider_id) = force_refresh.as_deref() {
        // ONE bounded client for the on-demand hop (the discovery ladder's
        // shape). `execute_helpers = false`: an on-demand budget read is reached
        // from the Settings page, and interface §4's seeding gate says a read
        // must not spawn a `!command` key helper — a helper-keyed row simply
        // reports no budget until the background loop (which passes `true`)
        // fills it in.
        let client = reqwest::Client::new();
        budget::run_budget_tick(&poller, &client, Some(provider_id), false).await;
    }

    // The rows come from the ledger snapshot taken under a SHORT lock (no
    // `await` inside it — the loop writes the same mutex).
    let provider_ids: Vec<String> = match poller.lock() {
        Ok(guard) => guard.provider_ids(),
        Err(poisoned) => poisoned.into_inner().provider_ids(),
    };
    let mut out = Vec::with_capacity(provider_ids.len());
    for provider_id in provider_ids {
        let rows: Vec<ProviderBudgetDto> = match poller.lock() {
            Ok(guard) => guard
                .facts(&provider_id)
                .map(budget_rows)
                .unwrap_or_default(),
            Err(poisoned) => poisoned
                .into_inner()
                .facts(&provider_id)
                .map(budget_rows)
                .unwrap_or_default(),
        };
        out.push(ProviderBudgetDtoResponse { provider_id, rows });
    }
    Ok(out)
}

#[cfg(test)]
#[path = "tests/settings.rs"]
mod tests;
