//! Focused wire-contract tests for the additive LiteLLM client identity API.

use archimedes_codes_harness_core::provider_auth::litellm_oauth::{login, login_with_identity};
use archimedes_codes_harness_core::ClientIdentity;
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn registered_client_name(identity: Option<ClientIdentity>) -> String {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/.well-known/litellm-cli-auth"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "contract_version": 1,
            "issuer": base,
            "authorization_endpoint": format!("{base}/authorize"),
            "token_endpoint": format!("{base}/token"),
            "registration_endpoint": format!("{base}/register"),
            "code_challenge_methods_supported": ["S256"]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/register"))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "client_id": "registered-client"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().expect("scratch directory");
    let store_path = dir.path().join("provider-auth.json");
    let cancel = CancellationToken::new();
    cancel.cancel();
    let open_browser = |_url: &str| {};
    let result = match identity {
        Some(identity) => {
            login_with_identity("gw", &base, &store_path, &open_browser, &cancel, &identity).await
        }
        None => login("gw", &base, &store_path, &open_browser, &cancel).await,
    };
    assert!(result.is_err(), "the cancelled login must not authenticate");

    let requests = server.received_requests().await.expect("recorded requests");
    let registration = requests
        .iter()
        .find(|request| request.url.path() == "/register")
        .expect("the DCR request was sent");
    let body: serde_json::Value =
        serde_json::from_slice(&registration.body).expect("the DCR body is JSON");
    body["client_name"]
        .as_str()
        .expect("client_name is a string")
        .to_string()
}

#[tokio::test]
async fn login_preserves_the_default_identity_and_injects_a_custom_one() {
    assert_eq!(registered_client_name(None).await, "archimedes");

    let identity = ClientIdentity {
        name: "archimedes-worker".to_string(),
        version: "2.0.0".to_string(),
    };
    assert_eq!(
        registered_client_name(Some(identity)).await,
        "archimedes-worker"
    );
}
