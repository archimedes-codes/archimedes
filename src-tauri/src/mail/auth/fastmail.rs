//! Fastmail OAuth2: RFC 8414 discovery, RFC 7591 dynamic client registration,
//! PKCE S256 over a loopback `CallbackServer`, and a single-flight refreshing
//! `TokenSource`.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use fulcrum_harness::mcp::callback::CallbackServer;
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use super::secret_store::{SecretStore, StoredCredential};
use super::TokenSource;
use crate::mail::error::MailError;
use crate::mail::types::AuthKind;

pub const FASTMAIL_DISCOVERY_URL: &str =
    "https://api.fastmail.com/.well-known/oauth-authorization-server";
pub const FASTMAIL_OAUTH_SCOPE: &str = "urn:ietf:params:oauth:scope:mail offline_access";
/// Refresh proactively when the access token expires within this window.
const REFRESH_SKEW_MS: i64 = 120_000;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct OAuthServerMetadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    #[serde(default)]
    pub registration_endpoint: Option<String>,
    #[serde(default)]
    pub revocation_endpoint: Option<String>,
}

fn net<E: std::fmt::Display>(e: E) -> MailError {
    MailError::Network(e.to_string())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// A client that never follows redirects (tokens must not be replayed).
pub fn no_redirect_client() -> Result<reqwest::Client, MailError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(net)
}

fn require_https(url: &str) -> Result<(), MailError> {
    let parsed = url::Url::parse(url).map_err(|e| MailError::InvalidInput(e.to_string()))?;
    if parsed.scheme() == "https" {
        return Ok(());
    }
    #[cfg(test)]
    if parsed.scheme() == "http" && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost")) {
        return Ok(());
    }
    Err(MailError::InvalidInput(format!(
        "OAuth endpoint must be https: {url}"
    )))
}

pub async fn discover_oauth_metadata(
    client: &reqwest::Client,
    discovery_url: &str,
) -> Result<OAuthServerMetadata, MailError> {
    require_https(discovery_url)?;
    let resp = client.get(discovery_url).send().await.map_err(net)?;
    if !resp.status().is_success() {
        return Err(MailError::Network(format!(
            "OAuth discovery failed: HTTP {}",
            resp.status()
        )));
    }
    let meta: OAuthServerMetadata = resp
        .json()
        .await
        .map_err(|e| MailError::Protocol(format!("bad discovery document: {e}")))?;
    require_https(&meta.token_endpoint)?;
    Ok(meta)
}

#[derive(Deserialize)]
struct RegistrationResponse {
    client_id: String,
}

pub async fn register_dynamic_client(
    client: &reqwest::Client,
    registration_endpoint: &str,
    redirect_uri: &str,
) -> Result<String, MailError> {
    require_https(registration_endpoint)?;
    let body = serde_json::json!({
        "client_name": "Archimedes Desktop",
        "software_id": "com.archimedes.desktop",
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "scope": FASTMAIL_OAUTH_SCOPE,
    });
    let resp = client
        .post(registration_endpoint)
        .json(&body)
        .send()
        .await
        .map_err(net)?;
    if !resp.status().is_success() {
        return Err(MailError::Network(format!(
            "client registration failed: HTTP {}",
            resp.status()
        )));
    }
    let reg: RegistrationResponse = resp
        .json()
        .await
        .map_err(|e| MailError::Protocol(format!("bad registration response: {e}")))?;
    Ok(reg.client_id)
}

/// `(code_verifier, S256 code_challenge)`.
pub fn generate_pkce() -> (String, String) {
    let verifier = random_token(32);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

pub fn generate_state() -> String {
    random_token(16)
}

fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
}

#[derive(Deserialize)]
struct OAuthErrorBody {
    #[serde(default)]
    error: String,
    #[serde(default)]
    temporary: bool,
}

async fn token_request(
    client: &reqwest::Client,
    endpoint: &str,
    form: &[(&str, &str)],
) -> Result<TokenResponse, MailError> {
    let resp = client.post(endpoint).form(form).send().await.map_err(net)?;
    let status = resp.status();
    if status.is_success() {
        return resp
            .json()
            .await
            .map_err(|e| MailError::Protocol(format!("bad token response: {e}")));
    }
    let text = resp.text().await.unwrap_or_default();
    if status == reqwest::StatusCode::BAD_REQUEST || status == reqwest::StatusCode::UNAUTHORIZED {
        if let Ok(body) = serde_json::from_str::<OAuthErrorBody>(&text) {
            if body.error == "invalid_grant" {
                return Err(if body.temporary {
                    MailError::TemporaryAuthLocked("Fastmail temporarily locked the grant".into())
                } else {
                    MailError::AuthRequired("refresh token rejected (invalid_grant)".into())
                });
            }
        }
        return Err(MailError::AuthRequired(format!(
            "token endpoint rejected request: HTTP {status}"
        )));
    }
    Err(MailError::Network(format!("token endpoint: HTTP {status}")))
}

pub async fn run_fastmail_oauth_flow(
    client: &reqwest::Client,
    discovery_url: &str,
    open_browser: impl Fn(&str) + Send + Sync,
    cancel: CancellationToken,
    timeout: Duration,
) -> Result<StoredCredential, MailError> {
    let meta = discover_oauth_metadata(client, discovery_url).await?;
    let registration = meta
        .registration_endpoint
        .as_deref()
        .ok_or_else(|| MailError::Protocol("server offers no dynamic registration".into()))?;
    let callback = CallbackServer::bind_with(0, "/callback")
        .await
        .map_err(MailError::Io)?;
    let redirect_uri = callback.redirect_uri().to_string();
    // RFC 8252 §7.3: register the port-agnostic loopback redirect.
    let client_id =
        register_dynamic_client(client, registration, "http://127.0.0.1/callback").await?;
    let (verifier, challenge) = generate_pkce();
    let state = generate_state();
    let mut auth_url = url::Url::parse(&meta.authorization_endpoint)
        .map_err(|e| MailError::Protocol(format!("bad authorization endpoint: {e}")))?;
    auth_url
        .query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("scope", FASTMAIL_OAUTH_SCOPE)
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    open_browser(auth_url.as_str());
    let result = callback.wait(&state, timeout, &cancel).await.map_err(|e| {
        if e == "cancelled" {
            MailError::Cancelled
        } else {
            MailError::AuthRequired(e)
        }
    })?;
    let tokens = token_request(
        client,
        &meta.token_endpoint,
        &[
            ("grant_type", "authorization_code"),
            ("code", &result.code),
            ("code_verifier", &verifier),
            ("client_id", &client_id),
            ("redirect_uri", &redirect_uri),
        ],
    )
    .await?;
    Ok(StoredCredential {
        auth_kind: AuthKind::OAuth,
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        expires_at_ms: tokens.expires_in.map(|s| now_ms() + s * 1000),
        client_id: Some(client_id),
        token_endpoint: Some(meta.token_endpoint),
        revocation_endpoint: meta.revocation_endpoint,
    })
}

/// Refreshing OAuth token source; refreshes are serialized (single-flight) so
/// a rotated refresh token is never spent twice.
pub struct FastmailOAuthTokenSource {
    account_id: String,
    store: Arc<dyn SecretStore>,
    client: reqwest::Client,
    refresh_lock: Mutex<()>,
}

impl FastmailOAuthTokenSource {
    pub fn new(
        account_id: impl Into<String>,
        store: Arc<dyn SecretStore>,
        client: reqwest::Client,
    ) -> Self {
        Self {
            account_id: account_id.into(),
            store,
            client,
            refresh_lock: Mutex::new(()),
        }
    }

    fn load(&self) -> Result<StoredCredential, MailError> {
        self.store
            .get(&self.account_id)?
            .ok_or_else(|| MailError::AuthRequired("no stored credential".into()))
    }

    fn is_fresh(cred: &StoredCredential) -> bool {
        match cred.expires_at_ms {
            Some(at) => at - now_ms() > REFRESH_SKEW_MS,
            None => true,
        }
    }

    /// `stale` is the access token the caller found unusable; if another task
    /// already replaced it while we waited for the lock, reuse that result.
    async fn refresh(&self, stale: &str) -> Result<String, MailError> {
        let _guard = self.refresh_lock.lock().await;
        let mut cred = self.load()?;
        if cred.access_token != stale && Self::is_fresh(&cred) {
            return Ok(cred.access_token);
        }
        let (Some(refresh), Some(endpoint), Some(client_id)) = (
            cred.refresh_token.clone(),
            cred.token_endpoint.clone(),
            cred.client_id.clone(),
        ) else {
            return Err(MailError::AuthRequired("no refresh token stored".into()));
        };
        let tokens = token_request(
            &self.client,
            &endpoint,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &refresh),
                ("client_id", &client_id),
            ],
        )
        .await?;
        cred.access_token = tokens.access_token;
        if let Some(rotated) = tokens.refresh_token {
            cred.refresh_token = Some(rotated);
        }
        cred.expires_at_ms = tokens.expires_in.map(|s| now_ms() + s * 1000);
        // Persist (incl. any rotated refresh token) BEFORE handing out the token.
        self.store.set(&self.account_id, &cred)?;
        Ok(cred.access_token)
    }
}

#[async_trait]
impl TokenSource for FastmailOAuthTokenSource {
    async fn access_token(&self) -> Result<String, MailError> {
        let cred = self.load()?;
        if Self::is_fresh(&cred) {
            return Ok(cred.access_token);
        }
        self.refresh(&cred.access_token).await
    }

    async fn force_refresh(&self) -> Result<String, MailError> {
        let cred = self.load()?;
        self.refresh(&cred.access_token).await
    }

    async fn revoke(&self) -> Result<(), MailError> {
        if let Ok(Some(cred)) = self.store.get(&self.account_id) {
            if let (Some(endpoint), Some(client_id)) = (&cred.revocation_endpoint, &cred.client_id)
            {
                let token = cred.refresh_token.as_deref().unwrap_or(&cred.access_token);
                // Best effort: a failed revocation must not block local sign-out.
                let _ = self
                    .client
                    .post(endpoint)
                    .form(&[("token", token), ("client_id", client_id.as_str())])
                    .send()
                    .await;
            }
        }
        self.store.delete(&self.account_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::auth::secret_store::FileSecretStore;
    use serde_json::json;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn mount_metadata(server: &MockServer) -> String {
        let base = server.uri();
        Mock::given(method("GET"))
            .and(path("/.well-known/oauth-authorization-server"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "issuer": base,
                "authorization_endpoint": format!("{base}/oauth/authorize"),
                "token_endpoint": format!("{base}/oauth/refresh"),
                "registration_endpoint": format!("{base}/oauth/register"),
                "revocation_endpoint": format!("{base}/oauth/revoke"),
            })))
            .mount(server)
            .await;
        format!("{base}/.well-known/oauth-authorization-server")
    }

    fn cred(expires_at_ms: i64, endpoint: &str) -> StoredCredential {
        StoredCredential {
            auth_kind: AuthKind::OAuth,
            access_token: "old-access".into(),
            refresh_token: Some("old-refresh".into()),
            expires_at_ms: Some(expires_at_ms),
            client_id: Some("cid".into()),
            token_endpoint: Some(format!("{endpoint}/oauth/refresh")),
            revocation_endpoint: Some(format!("{endpoint}/oauth/revoke")),
        }
    }

    fn source(
        dir: &tempfile::TempDir,
        c: &StoredCredential,
    ) -> (FastmailOAuthTokenSource, Arc<dyn SecretStore>) {
        let store: Arc<dyn SecretStore> = Arc::new(FileSecretStore::new(dir.path().join("a.json")));
        store.set("acc", c).unwrap();
        (
            FastmailOAuthTokenSource::new("acc", store.clone(), no_redirect_client().unwrap()),
            store,
        )
    }

    #[test]
    fn pkce_challenge_is_s256_of_verifier() {
        let (v, c) = generate_pkce();
        assert_eq!(c, URL_SAFE_NO_PAD.encode(Sha256::digest(v.as_bytes())));
        assert!(v.len() >= 43);
        assert_ne!(generate_state(), generate_state());
    }

    #[tokio::test]
    async fn discovery_reads_dynamic_endpoints_and_rejects_http() {
        let server = MockServer::start().await;
        let url = mount_metadata(&server).await;
        let meta = discover_oauth_metadata(&reqwest::Client::new(), &url)
            .await
            .unwrap();
        assert!(meta.token_endpoint.ends_with("/oauth/refresh"));
        assert!(meta.registration_endpoint.is_some());
        let err = discover_oauth_metadata(&reqwest::Client::new(), "http://example.com/x")
            .await
            .unwrap_err();
        assert!(matches!(err, MailError::InvalidInput(_)));
    }

    #[tokio::test]
    async fn dcr_posts_native_client_with_mail_scope() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/oauth/register"))
            .and(body_string_contains(
                "urn:ietf:params:oauth:scope:mail offline_access",
            ))
            .and(body_string_contains(
                "\"token_endpoint_auth_method\":\"none\"",
            ))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({"client_id": "cid-1"})))
            .expect(1)
            .mount(&server)
            .await;
        let id = register_dynamic_client(
            &reqwest::Client::new(),
            &format!("{}/oauth/register", server.uri()),
            "http://127.0.0.1/callback",
        )
        .await
        .unwrap();
        assert_eq!(id, "cid-1");
    }

    #[tokio::test]
    async fn full_flow_completes_pkce_against_wiremock() {
        let server = MockServer::start().await;
        let url = mount_metadata(&server).await;
        Mock::given(method("POST"))
            .and(path("/oauth/register"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({"client_id": "cid-1"})))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/oauth/refresh"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("code=the-code"))
            .and(body_string_contains("code_verifier="))
            .and(body_string_contains("client_id=cid-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "acc", "refresh_token": "ref", "expires_in": 3600
            })))
            .expect(1)
            .mount(&server)
            .await;
        let seen = Arc::new(std::sync::Mutex::new(String::new()));
        let seen2 = seen.clone();
        let open = move |auth_url: &str| {
            *seen2.lock().unwrap() = auth_url.to_string();
            let u = url::Url::parse(auth_url).unwrap();
            let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
            let cb = format!(
                "{}?code=the-code&state={}",
                q["redirect_uri"],
                urlencoding_state(&q["state"])
            );
            tokio::spawn(async move {
                let _ = reqwest::get(cb).await;
            });
        };
        let cred = run_fastmail_oauth_flow(
            &no_redirect_client().unwrap(),
            &url,
            open,
            CancellationToken::new(),
            Duration::from_secs(10),
        )
        .await
        .unwrap();
        assert_eq!(cred.access_token, "acc");
        assert_eq!(cred.refresh_token.as_deref(), Some("ref"));
        assert_eq!(cred.client_id.as_deref(), Some("cid-1"));
        assert!(cred.expires_at_ms.unwrap() > now_ms());
        let auth = seen.lock().unwrap().clone();
        assert!(auth.contains("code_challenge_method=S256"));
        assert!(auth.contains("response_type=code"));
    }

    // base64url state is already URL-safe.
    fn urlencoding_state(s: &str) -> &str {
        s
    }

    #[tokio::test]
    async fn expiring_token_refreshes_and_persists_rotated_refresh_token() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/oauth/refresh"))
            .and(body_string_contains("refresh_token=old-refresh"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "new-access", "refresh_token": "new-refresh", "expires_in": 3600
            })))
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::TempDir::new().unwrap();
        let (src, store) = source(&dir, &cred(now_ms() + 30_000, &server.uri()));
        assert_eq!(src.access_token().await.unwrap(), "new-access");
        let saved = store.get("acc").unwrap().unwrap();
        assert_eq!(saved.refresh_token.as_deref(), Some("new-refresh"));
        assert_eq!(saved.access_token, "new-access");
    }

    #[tokio::test]
    async fn fresh_token_is_returned_without_network() {
        let dir = tempfile::TempDir::new().unwrap();
        let (src, _) = source(&dir, &cred(now_ms() + 3_600_000, "http://127.0.0.1:1"));
        assert_eq!(src.access_token().await.unwrap(), "old-access");
    }

    #[tokio::test]
    async fn concurrent_force_refresh_is_single_flight() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/oauth/refresh"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_millis(100))
                    .set_body_json(json!({
                        "access_token": "n", "refresh_token": "r2", "expires_in": 3600
                    })),
            )
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::TempDir::new().unwrap();
        let (src, _) = source(&dir, &cred(now_ms() + 3_600_000, &server.uri()));
        let (a, b, c) = tokio::join!(
            src.force_refresh(),
            src.force_refresh(),
            src.force_refresh()
        );
        assert_eq!(
            (a.unwrap(), b.unwrap(), c.unwrap()),
            ("n".into(), "n".into(), "n".into())
        );
    }

    #[tokio::test]
    async fn temporary_invalid_grant_keeps_tokens() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/oauth/refresh"))
            .respond_with(
                ResponseTemplate::new(400)
                    .set_body_json(json!({"error": "invalid_grant", "temporary": true})),
            )
            .mount(&server)
            .await;
        let dir = tempfile::TempDir::new().unwrap();
        let original = cred(now_ms() - 1000, &server.uri());
        let (src, store) = source(&dir, &original);
        assert!(matches!(
            src.access_token().await,
            Err(MailError::TemporaryAuthLocked(_))
        ));
        assert_eq!(store.get("acc").unwrap().unwrap(), original);
    }

    #[tokio::test]
    async fn permanent_invalid_grant_requires_reauth() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/oauth/refresh"))
            .respond_with(
                ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"})),
            )
            .mount(&server)
            .await;
        let dir = tempfile::TempDir::new().unwrap();
        let (src, _) = source(&dir, &cred(now_ms() - 1000, &server.uri()));
        assert!(matches!(
            src.force_refresh().await,
            Err(MailError::AuthRequired(_))
        ));
    }

    #[tokio::test]
    async fn revoke_posts_token_and_deletes_even_if_endpoint_fails() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/oauth/revoke"))
            .and(body_string_contains("token=old-refresh"))
            .and(body_string_contains("client_id=cid"))
            .respond_with(ResponseTemplate::new(500))
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::TempDir::new().unwrap();
        let (src, store) = source(&dir, &cred(now_ms() + 3_600_000, &server.uri()));
        src.revoke().await.unwrap();
        assert!(store.get("acc").unwrap().is_none());
    }
}
