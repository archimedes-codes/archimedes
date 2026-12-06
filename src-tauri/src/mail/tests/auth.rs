use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::mail::auth::fastmail::{
    discover_oauth_metadata, generate_pkce, generate_state, no_redirect_client, now_ms,
    register_dynamic_client, run_fastmail_oauth_flow, FastmailOAuthTokenSource,
    FASTMAIL_JMAP_RESOURCE,
};
use crate::mail::auth::secret_store::{FileSecretStore, SecretStore, StoredCredential};
use crate::mail::auth::TokenSource;
use crate::mail::error::MailError;
use crate::mail::types::AuthKind;

async fn mount_metadata(server: &MockServer, protected_resources: Option<Vec<&str>>) -> String {
    let base = server.uri();
    let mut doc = json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/refresh"),
        "registration_endpoint": format!("{base}/oauth/register"),
        "revocation_endpoint": format!("{base}/oauth/revoke"),
    });
    if let Some(res) = protected_resources {
        doc["protected_resources"] = json!(res);
    }
    Mock::given(method("GET"))
        .and(path("/.well-known/oauth-authorization-server"))
        .respond_with(ResponseTemplate::new(200).set_body_json(doc))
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
        resource: Some(FASTMAIL_JMAP_RESOURCE.into()),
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
async fn discovery_reads_dynamic_endpoints_resource_and_rejects_http() {
    let server = MockServer::start().await;
    let url = mount_metadata(
        &server,
        Some(vec![
            "https://caldav.fastmail.com/dav",
            "https://api.fastmail.com/jmap/session",
        ]),
    )
    .await;
    let meta = discover_oauth_metadata(&reqwest::Client::new(), &url)
        .await
        .unwrap();
    assert!(meta.token_endpoint.ends_with("/oauth/refresh"));
    assert!(meta.registration_endpoint.is_some());
    assert_eq!(
        meta.jmap_resource(),
        "https://api.fastmail.com/jmap/session"
    );

    let err = discover_oauth_metadata(&reqwest::Client::new(), "http://example.com/x")
        .await
        .unwrap_err();
    assert!(matches!(err, MailError::InvalidInput(_)));

    // Rejects non-HTTPS authorization_endpoint or revocation_endpoint.
    let bad_server = MockServer::start().await;
    let base = bad_server.uri();
    Mock::given(method("GET"))
        .and(path("/bad-auth"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "issuer": base,
            "authorization_endpoint": "http://evil.example/oauth/authorize",
            "token_endpoint": format!("{base}/oauth/refresh"),
        })))
        .mount(&bad_server)
        .await;
    let err2 = discover_oauth_metadata(&reqwest::Client::new(), &format!("{base}/bad-auth"))
        .await
        .unwrap_err();
    assert!(matches!(err2, MailError::InvalidInput(_)));

    Mock::given(method("GET"))
        .and(path("/bad-revoke"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "issuer": base,
            "authorization_endpoint": format!("{base}/oauth/authorize"),
            "token_endpoint": format!("{base}/oauth/refresh"),
            "revocation_endpoint": "http://evil.example/oauth/revoke",
        })))
        .mount(&bad_server)
        .await;
    let err3 = discover_oauth_metadata(&reqwest::Client::new(), &format!("{base}/bad-revoke"))
        .await
        .unwrap_err();
    assert!(matches!(err3, MailError::InvalidInput(_)));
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
async fn full_flow_sends_rfc8707_resource_in_authorize_and_token_exchange() {
    let server = MockServer::start().await;
    let custom_resource = "https://api.fastmail.com/custom/jmap/session";
    let url = mount_metadata(
        &server,
        Some(vec!["https://caldav.fastmail.com/dav", custom_resource]),
    )
    .await;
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
        .and(body_string_contains(
            "resource=https%3A%2F%2Fapi.fastmail.com%2Fcustom%2Fjmap%2Fsession",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "acc", "refresh_token": "ref", "expires_in": 3600
        })))
        .expect(1)
        .mount(&server)
        .await;
    let seen = Arc::new(std::sync::Mutex::new(String::new()));
    let seen2 = seen.clone();
    let issuer = server.uri();
    let open = move |auth_url: &str| {
        *seen2.lock().unwrap() = auth_url.to_string();
        let u = url::Url::parse(auth_url).unwrap();
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        let mut cb = url::Url::parse(&q["redirect_uri"]).unwrap();
        cb.query_pairs_mut()
            .append_pair("code", "the-code")
            .append_pair("state", &q["state"])
            .append_pair("iss", &issuer);
        tokio::spawn(async move {
            let _ = reqwest::get(cb.as_str()).await;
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
    assert_eq!(cred.resource.as_deref(), Some(custom_resource));
    assert!(cred.expires_at_ms.unwrap() > now_ms());

    let auth = seen.lock().unwrap().clone();
    let parsed_auth = url::Url::parse(&auth).unwrap();
    let q: std::collections::HashMap<_, _> = parsed_auth.query_pairs().into_owned().collect();
    assert_eq!(
        q.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    assert_eq!(q.get("response_type").map(String::as_str), Some("code"));
    assert_eq!(q.get("resource").map(String::as_str), Some(custom_resource));
}

#[tokio::test]
async fn expiring_token_refreshes_with_resource_and_persists_rotated_refresh_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/refresh"))
        .and(body_string_contains("refresh_token=old-refresh"))
        .and(body_string_contains(
            "resource=https%3A%2F%2Fapi.fastmail.com%2Fjmap%2Fsession",
        ))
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
async fn staggered_and_concurrent_force_refresh_does_not_double_rotate() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/refresh"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(80))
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
        src.force_refresh("old-access"),
        src.force_refresh("old-access"),
        src.force_refresh("old-access")
    );
    assert_eq!(
        (a.unwrap(), b.unwrap(), c.unwrap()),
        ("n".into(), "n".into(), "n".into())
    );
    // A staggered 401 arriving AFTER the first refresh finished still passes "old-access"
    // and must reuse "n" without triggering a second rotation!
    let staggered = src.force_refresh("old-access").await.unwrap();
    assert_eq!(staggered, "n");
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
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"})))
        .mount(&server)
        .await;
    let dir = tempfile::TempDir::new().unwrap();
    let (src, _) = source(&dir, &cred(now_ms() - 1000, &server.uri()));
    assert!(matches!(
        src.force_refresh("old-access").await,
        Err(MailError::AuthRequired(_))
    ));
}

#[tokio::test]
async fn revoke_blocks_in_flight_refresh_from_rewriting_credential() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/refresh"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(120))
                .set_body_json(json!({
                    "access_token": "zombie", "refresh_token": "r-zombie", "expires_in": 3600
                })),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/oauth/revoke"))
        .and(body_string_contains("token=old-refresh"))
        .and(body_string_contains("client_id=cid"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;

    let dir = tempfile::TempDir::new().unwrap();
    let (src, store) = source(&dir, &cred(now_ms() - 1000, &server.uri()));
    let src = Arc::new(src);
    let src_refresh = src.clone();
    let refresh_task = tokio::spawn(async move { src_refresh.access_token().await });
    tokio::time::sleep(Duration::from_millis(20)).await;
    src.revoke().await.unwrap();
    let refresh_res = refresh_task.await.unwrap();
    assert!(matches!(refresh_res, Err(MailError::AuthRequired(_))));
    assert!(store.get("acc").unwrap().is_none());
}

#[tokio::test]
async fn token_request_rechecks_https_and_expires_in_saturates() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut insecure = cred(now_ms() - 1000, "http://evil.example");
    insecure.token_endpoint = Some("http://evil.example/oauth/refresh".into());
    let (src_bad, _) = source(&dir, &insecure);
    let err = src_bad.access_token().await.unwrap_err();
    assert!(matches!(err, MailError::InvalidInput(_)));

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/refresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "big", "expires_in": i64::MAX
        })))
        .mount(&server)
        .await;
    let dir2 = tempfile::TempDir::new().unwrap();
    let (src_ok, store_ok) = source(&dir2, &cred(now_ms() - 1000, &server.uri()));
    assert_eq!(src_ok.access_token().await.unwrap(), "big");
    assert_eq!(
        store_ok.get("acc").unwrap().unwrap().expires_at_ms,
        Some(i64::MAX)
    );
}
