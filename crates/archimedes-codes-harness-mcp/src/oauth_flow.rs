//! Interactive OAuth orchestration for MCP HTTP servers.
//!
//! Protocol storage and grant helpers remain in [`super::oauth`]; this module
//! owns discovery probing, client registration, and the interactive login
//! entry points. The original `oauth::{authenticate, register_client}` paths
//! are re-exported so existing callers keep their API and default identity.

use archimedes_codes_harness_core::ClientIdentity;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::callback::CallbackServer;
use super::oauth::{
    client_credentials_grant, discover, exchange_code, register_client_with_identity, StoredAuth,
};
use super::types::{AuthSpec, HttpDef};

const LEGACY_PROBE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"archimedes","version":"0.1.0"}}}"#;

/// Resolve the authorization server, probing the MCP server for RFC 9728
/// metadata when the config does not provide a URL.
async fn resolve_auth_server_url(
    def: &HttpDef,
    auth_server_url: Option<&str>,
    client: &reqwest::Client,
    identity: Option<&ClientIdentity>,
) -> Result<(String, Option<String>), String> {
    if let Some(url) = auth_server_url.filter(|url| !url.is_empty()) {
        return Ok((url.to_string(), None));
    }
    let probe = match identity {
        Some(identity) => json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": super::identity::client_info(identity),
            }
        })
        .to_string(),
        None => LEGACY_PROBE.to_string(),
    };
    let response = client
        .post(&def.url)
        .header("Content-Type", "application/json")
        .body(probe)
        .send()
        .await
        .map_err(|error| format!("probing server for auth metadata failed: {error}"))?;
    let www_auth = response
        .headers()
        .get("WWW-Authenticate")
        .or_else(|| response.headers().get("www-authenticate"))
        .and_then(|value| value.to_str().ok());
    if let Some(header) = www_auth {
        if let Some(metadata_url) = super::oauth::from_www_authenticate(header) {
            let discovered_scope = super::oauth_negotiate::scope_from_www_authenticate(header);
            let servers = super::oauth::resource_metadata(&metadata_url, client).await?;
            if let Some(server) = servers.into_iter().next() {
                return Ok((server, discovered_scope));
            }
        }
    }
    Err(
        "no authorization server URL (set `authorizationServerUrl` in the config, \
         or the server's 401 must carry a `WWW-Authenticate` `resource_metadata`)"
            .to_string(),
    )
}

/// The fields used by the interactive OAuth flow.
struct AuthFields {
    grant_type: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    scope: Option<String>,
    client_name: Option<String>,
}

fn auth_fields(def: &HttpDef) -> AuthFields {
    match &def.auth {
        AuthSpec::OAuth {
            grant_type,
            client_id,
            client_secret,
            scope,
            client_name,
            ..
        } => AuthFields {
            grant_type: grant_type.clone(),
            client_id: client_id.clone(),
            client_secret: client_secret.clone(),
            scope: scope.clone(),
            client_name: client_name.clone(),
        },
        _ => AuthFields {
            grant_type: None,
            client_id: None,
            client_secret: None,
            scope: None,
            client_name: None,
        },
    }
}

/// Run the interactive OAuth flow with the legacy default identity.
pub async fn authenticate(
    def: &HttpDef,
    auth_server_url: Option<&str>,
    cancel: &CancellationToken,
    open_browser: &(dyn Fn(&str) + Send + Sync),
) -> Result<StoredAuth, String> {
    authenticate_inner(def, auth_server_url, cancel, open_browser, None).await
}

/// Run the interactive OAuth flow with an injected client identity.
pub async fn authenticate_with_identity(
    def: &HttpDef,
    auth_server_url: Option<&str>,
    cancel: &CancellationToken,
    open_browser: &(dyn Fn(&str) + Send + Sync),
    identity: &ClientIdentity,
) -> Result<StoredAuth, String> {
    authenticate_inner(def, auth_server_url, cancel, open_browser, Some(identity)).await
}

async fn authenticate_inner(
    def: &HttpDef,
    auth_server_url: Option<&str>,
    cancel: &CancellationToken,
    open_browser: &(dyn Fn(&str) + Send + Sync),
    identity: Option<&ClientIdentity>,
) -> Result<StoredAuth, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .expect("the reqwest client builds");
    let (auth_server_url, discovered_scope) =
        resolve_auth_server_url(def, auth_server_url, &client, identity).await?;
    let metadata = discover(&auth_server_url, &client).await?;
    let mut fields = auth_fields(def);
    fields.scope = fields.scope.or(discovered_scope);
    if fields.grant_type.as_deref() == Some("client_credentials") {
        let client_id = fields.client_id.ok_or_else(|| {
            "a `client_credentials` server needs a `clientId` in the config".to_string()
        })?;
        let credentials = super::oauth::Credentials {
            client_id,
            client_secret: fields.client_secret,
        };
        return client_credentials_grant(
            &metadata,
            &credentials,
            fields.scope.as_deref(),
            &auth_server_url,
            &client,
        )
        .await;
    }

    let callback = CallbackServer::bind()
        .await
        .map_err(|error| format!("callback bind failed: {error}"))?;
    let redirect_uri = callback.redirect_uri().to_string();
    let credentials = match fields.client_id {
        Some(client_id) => super::oauth::Credentials {
            client_id,
            client_secret: fields.client_secret,
        },
        None => {
            let default_identity;
            let identity = match identity {
                Some(identity) => identity,
                None => {
                    default_identity = super::identity::default_client_identity();
                    &default_identity
                }
            };
            register_client_with_identity(
                &metadata,
                fields.client_name.as_deref(),
                &redirect_uri,
                &client,
                identity,
            )
            .await?
        }
    };
    let (verifier, challenge) = super::oauth::pkce();
    let mut state_bytes = [0_u8; 16];
    rand::Rng::fill(&mut rand::rng(), &mut state_bytes);
    let state = super::oauth::base64url(&state_bytes);
    let mut auth_url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&code_challenge={}&code_challenge_method=S256&state={}",
        metadata.authorization_endpoint,
        super::oauth::url_encode(&credentials.client_id),
        super::oauth::url_encode(&redirect_uri),
        super::oauth::url_encode(&challenge),
        super::oauth::url_encode(&state),
    );
    if let Some(scope) = &fields.scope {
        auth_url.push_str(&format!("&scope={}", super::oauth::url_encode(scope)));
    }
    open_browser(&auth_url);
    let result = callback
        .wait(&state, std::time::Duration::from_secs(300), cancel)
        .await
        .map_err(|error| {
            format!("the OAuth callback failed: {error} (authorize manually at: {auth_url})")
        })?;
    exchange_code(
        &metadata,
        &credentials,
        &result.code,
        &verifier,
        &redirect_uri,
        fields.scope.as_deref(),
        &auth_server_url,
    )
    .await
}
