//! One-shot MCP server test and OAuth entry points used outside a session.
//!
//! These functions intentionally do not own a [`McpManager`]: the Settings
//! page has no per-session manager. The session manager and these entry points
//! share the same identity-aware transport and OAuth implementations.

use std::path::Path;
use std::time::Duration;

use archimedes_codes_harness_core::ClientIdentity;
use tokio_util::sync::CancellationToken;

use super::http::HttpClient;
use super::manager::usable_token_seams;
use super::oauth;
use super::stdio::StdioClient;
use super::types::{AuthSpec, ServerDef};

/// A one-shot test of a server definition (the Settings page's Test action):
/// build a fresh client, call `tools/list`, and drop the client.
pub async fn test_server(
    server_name: Option<&str>,
    def: &ServerDef,
    project_cwd: &Path,
    timeout: Duration,
) -> Result<usize, String> {
    test_server_with_identity(
        server_name,
        def,
        project_cwd,
        timeout,
        &super::identity::default_client_identity(),
    )
    .await
}

/// [`test_server`] with the identity sent by the one-shot handshake.
pub async fn test_server_with_identity(
    server_name: Option<&str>,
    def: &ServerDef,
    project_cwd: &Path,
    timeout: Duration,
    identity: &ClientIdentity,
) -> Result<usize, String> {
    let cancel = CancellationToken::new();
    let tools = match def {
        ServerDef::Stdio(def) => {
            let client =
                StdioClient::connect_with_identity(def, project_cwd, timeout, &cancel, identity)
                    .await?;
            let tools = client.list_tools(timeout, &cancel).await?;
            drop(client);
            tools
        }
        ServerDef::Http(def) => {
            let seams = match (server_name, &def.auth) {
                (Some(name), AuthSpec::OAuth { .. }) => {
                    usable_token_seams(name, &oauth::auth_file_path()).await
                }
                _ => None,
            };
            let (get_token, refresher) = match seams {
                Some((provider, refresher)) => (Some(provider), Some(refresher)),
                None => (None, None),
            };
            let mut http =
                HttpClient::connect_with_identity(def, timeout, &cancel, get_token, identity)
                    .await?;
            if let Some(refresher) = refresher {
                http.with_token_refresher(refresher);
            }
            let tools = http.list_tools(&cancel).await?;
            drop(http);
            tools
        }
    };
    Ok(tools.len())
}

/// Run the interactive OAuth flow for a server outside an agent session.
pub async fn authenticate_server(
    server_name: &str,
    def: &ServerDef,
    open_requester: &dyn crate::OpenRequester,
) -> Result<String, String> {
    authenticate_server_inner(server_name, def, open_requester, None).await
}

/// [`authenticate_server`] with an injected OAuth client identity.
pub async fn authenticate_server_with_identity(
    server_name: &str,
    def: &ServerDef,
    open_requester: &dyn crate::OpenRequester,
    identity: &ClientIdentity,
) -> Result<String, String> {
    authenticate_server_inner(server_name, def, open_requester, Some(identity)).await
}

async fn authenticate_server_inner(
    server_name: &str,
    def: &ServerDef,
    open_requester: &dyn crate::OpenRequester,
    identity: Option<&ClientIdentity>,
) -> Result<String, String> {
    let ServerDef::Http(http_def) = def else {
        return Err(format!("{server_name} is not an HTTP server (no OAuth)"));
    };
    if !matches!(http_def.auth, AuthSpec::OAuth { .. }) {
        return Err(format!("{server_name} is not an OAuth server"));
    }
    let auth_server_url = match &http_def.auth {
        AuthSpec::OAuth {
            authorization_server_url,
            ..
        } => authorization_server_url.clone(),
        _ => None,
    };
    let cancel = CancellationToken::new();
    let open_browser: Box<dyn Fn(&str) + Send + Sync> = Box::new(|url: &str| {
        let _ = open_requester.open(url);
    });
    let stored = match identity {
        Some(identity) => {
            oauth::authenticate_with_identity(
                http_def,
                auth_server_url.as_deref(),
                &cancel,
                &open_browser,
                identity,
            )
            .await
        }
        None => {
            oauth::authenticate(http_def, auth_server_url.as_deref(), &cancel, &open_browser).await
        }
    }
    .map_err(|e| format!("{server_name}: {e}"))?;
    oauth::store_credentials(&oauth::auth_file_path(), server_name, stored)?;
    Ok(format!("{server_name}: authenticated"))
}
