//! Focused wire tests for the additive MCP client identity API.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use archimedes_codes_harness_core::ClientIdentity;
use archimedes_codes_harness_mcp::http::HttpClient;
use archimedes_codes_harness_mcp::manager::{
    authenticate_server_with_identity, test_server_with_identity, McpManager,
};
use archimedes_codes_harness_mcp::oauth;
use archimedes_codes_harness_mcp::stdio::StdioClient;
use archimedes_codes_harness_mcp::{AuthSpec, HttpDef, OpenRequester, ServerDef, StdioDef};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn identity(name: &str) -> ClientIdentity {
    ClientIdentity {
        name: name.to_string(),
        version: "9.8.7".to_string(),
    }
}

fn http_def(url: String, auth: AuthSpec) -> HttpDef {
    HttpDef {
        url,
        headers: BTreeMap::new(),
        auth,
    }
}

fn client_credentials_auth(authorization_server_url: Option<String>) -> AuthSpec {
    AuthSpec::OAuth {
        grant_type: Some("client_credentials".to_string()),
        client_id: Some("client-id".to_string()),
        client_secret: None,
        scope: None,
        redirect_uri: None,
        client_name: None,
        authorization_server_url,
    }
}

fn canned_result(method: &str) -> Value {
    match method {
        "initialize" => json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "serverInfo": { "name": "fake", "version": "1" }
        }),
        "tools/list" => json!({ "tools": [] }),
        _ => json!({}),
    }
}

async fn mount_oauth_metadata(server: &MockServer, token_succeeds: bool) {
    Mock::given(method("GET"))
        .and(path("/.well-known/oauth-authorization-server"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authorization_endpoint": format!("{}/authorize", server.uri()),
            "token_endpoint": format!("{}/token", server.uri()),
            "registration_endpoint": format!("{}/register", server.uri()),
        })))
        .mount(server)
        .await;
    let token_response = if token_succeeds {
        ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "token",
            "expires_in": 3600
        }))
    } else {
        ResponseTemplate::new(500).set_body_string("deliberate test failure")
    };
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(token_response)
        .mount(server)
        .await;
}

async fn mount_mcp(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/mcp"))
        .respond_with(|request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).expect("JSON-RPC request");
            ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0",
                "id": body["id"],
                "result": canned_result(body["method"].as_str().unwrap_or_default())
            }))
        })
        .mount(server)
        .await;
}

async fn requests(server: &MockServer) -> Vec<Value> {
    server
        .received_requests()
        .await
        .expect("recorded requests")
        .iter()
        .filter_map(|request| serde_json::from_slice(&request.body).ok())
        .collect()
}

fn initialize_client_info(bodies: &[Value]) -> Vec<Value> {
    bodies
        .iter()
        .filter(|body| body["method"] == "initialize")
        .map(|body| body["params"]["clientInfo"].clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_default_and_injected_identity_reach_initialize() {
    let server = MockServer::start().await;
    mount_mcp(&server).await;
    let def = http_def(format!("{}/mcp", server.uri()), AuthSpec::None);
    let cancel = CancellationToken::new();

    HttpClient::connect(&def, Duration::from_secs(5), &cancel, None)
        .await
        .expect("default handshake");
    HttpClient::connect_with_identity(
        &def,
        Duration::from_secs(5),
        &cancel,
        None,
        &identity("worker-client"),
    )
    .await
    .expect("injected handshake");

    let initialize = initialize_client_info(&requests(&server).await);
    assert_eq!(initialize.len(), 2);
    assert_eq!(initialize[0]["name"], "archimedes");
    assert_eq!(initialize[0]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        initialize[1],
        json!({"name": "worker-client", "version": "9.8.7"})
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_default_and_injected_identity_reach_initialize() {
    let directory = tempfile::tempdir().expect("temp directory");
    let output = directory.path().join("client-info.json");
    let binary =
        archimedes_codes_harness_core::test_support::target_debug_dir().join("fake_mcp_stdio_core");
    let def = StdioDef {
        command: binary.display().to_string(),
        args: vec![format!("--record-client-info={}", output.display())],
        env: BTreeMap::new(),
        cwd: Some(directory.path().to_path_buf()),
    };
    let cancel = CancellationToken::new();

    StdioClient::connect(&def, directory.path(), Duration::from_secs(5), &cancel)
        .await
        .expect("default stdio handshake");
    let first: Value = serde_json::from_str(
        &std::fs::read_to_string(&output).expect("fixture recorded clientInfo"),
    )
    .expect("recorded JSON");
    assert_eq!(first["name"], "archimedes");
    assert_eq!(first["version"], env!("CARGO_PKG_VERSION"));

    StdioClient::connect_with_identity(
        &def,
        directory.path(),
        Duration::from_secs(5),
        &cancel,
        &identity("worker-client"),
    )
    .await
    .expect("injected stdio handshake");
    let second: Value = serde_json::from_str(
        &std::fs::read_to_string(&output).expect("fixture recorded clientInfo"),
    )
    .expect("recorded JSON");
    assert_eq!(second, json!({"name": "worker-client", "version": "9.8.7"}));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_shot_and_manager_propagate_the_stored_identity() {
    let server = MockServer::start().await;
    mount_mcp(&server).await;
    let def = ServerDef::Http(http_def(format!("{}/mcp", server.uri()), AuthSpec::None));
    test_server_with_identity(
        None,
        &def,
        Path::new("."),
        Duration::from_secs(5),
        &identity("oneshot-client"),
    )
    .await
    .expect("one-shot test");
    assert_eq!(
        initialize_client_info(&requests(&server).await),
        vec![json!({"name": "oneshot-client", "version": "9.8.7"})]
    );

    let server = MockServer::start().await;
    mount_mcp(&server).await;
    let directory = tempfile::tempdir().expect("temp directory");
    let config = directory.path().join(".pi/agent/mcp.json");
    std::fs::create_dir_all(config.parent().expect("config parent")).expect("create config dir");
    std::fs::write(
        &config,
        json!({"mcpServers": {"a": {"url": format!("{}/mcp", server.uri())}}}).to_string(),
    )
    .expect("write manager config");
    let manager = McpManager::new(
        directory.path().to_path_buf(),
        directory.path().to_path_buf(),
        None,
    )
    .with_identity(identity("manager-client"));
    manager
        .connect("a", &CancellationToken::new(), Duration::from_secs(5))
        .await
        .expect("manager connect");
    assert_eq!(
        initialize_client_info(&requests(&server).await),
        vec![json!({"name": "manager-client", "version": "9.8.7"})]
    );
    manager.close_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oauth_registration_uses_identity_and_client_name_precedence() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/register"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "client_id": "registered",
            "client_secret": "secret"
        })))
        .mount(&server)
        .await;
    let metadata = oauth::ServerMetadata {
        authorization_endpoint: format!("{}/authorize", server.uri()),
        token_endpoint: format!("{}/token", server.uri()),
        registration_endpoint: Some(format!("{}/register", server.uri())),
        token_endpoint_auth_methods_supported: None,
    };
    let client = reqwest::Client::new();

    oauth::register_client_with_identity(
        &metadata,
        None,
        "http://127.0.0.1/callback",
        &client,
        &identity("injected-client"),
    )
    .await
    .expect("register with identity");
    oauth::register_client_with_identity(
        &metadata,
        Some("configured-client"),
        "http://127.0.0.1/callback",
        &client,
        &identity("injected-client"),
    )
    .await
    .expect("register with configured name");

    let bodies = requests(&server).await;
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[0]["client_name"], "injected-client");
    assert_eq!(bodies[1]["client_name"], "configured-client");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_oauth_entry_point_keeps_the_legacy_discovery_probe() {
    let server = MockServer::start().await;
    mount_oauth_metadata(&server, true).await;
    Mock::given(method("POST"))
        .and(path("/mcp"))
        .respond_with(ResponseTemplate::new(401).append_header(
            "WWW-Authenticate",
            format!(
                "resource_metadata=\"{}/.well-known/oauth-protected-resource\"",
                server.uri()
            ),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/.well-known/oauth-protected-resource"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authorization_servers": [server.uri()]
        })))
        .mount(&server)
        .await;
    let definition = http_def(
        format!("{}/mcp", server.uri()),
        client_credentials_auth(None),
    );

    oauth::authenticate(
        &definition,
        None,
        &CancellationToken::new(),
        &|_url: &str| {},
    )
    .await
    .expect("legacy discovery and client credentials flow");

    let bodies = requests(&server).await;
    let probe = bodies
        .iter()
        .find(|body| body["method"] == "initialize")
        .expect("legacy discovery probe");
    assert_eq!(
        probe["params"]["clientInfo"],
        json!({"name": "archimedes", "version": "0.1.0"})
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn discovery_probe_uses_the_injected_identity() {
    let server = MockServer::start().await;
    mount_oauth_metadata(&server, true).await;
    Mock::given(method("POST"))
        .and(path("/mcp"))
        .respond_with(ResponseTemplate::new(401).append_header(
            "WWW-Authenticate",
            format!(
                "resource_metadata=\"{}/.well-known/oauth-protected-resource\"",
                server.uri()
            ),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/.well-known/oauth-protected-resource"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authorization_servers": [server.uri()]
        })))
        .mount(&server)
        .await;
    let definition = http_def(
        format!("{}/mcp", server.uri()),
        client_credentials_auth(None),
    );

    let stored = oauth::authenticate_with_identity(
        &definition,
        None,
        &CancellationToken::new(),
        &|_url: &str| {},
        &identity("discovery-client"),
    )
    .await
    .expect("discovery and client credentials flow");
    assert_eq!(stored.token, "token");

    let bodies = requests(&server).await;
    let probe = bodies
        .iter()
        .find(|body| body["method"] == "initialize")
        .expect("discovery probe");
    assert_eq!(
        probe["params"]["clientInfo"],
        json!({"name": "discovery-client", "version": "9.8.7"})
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn manager_oauth_flow_uses_the_stored_identity_for_discovery() {
    let mcp = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/mcp"))
        .respond_with(ResponseTemplate::new(401).append_header(
            "WWW-Authenticate",
            format!(
                "resource_metadata=\"{}/.well-known/oauth-protected-resource\"",
                mcp.uri()
            ),
        ))
        .mount(&mcp)
        .await;
    Mock::given(method("GET"))
        .and(path("/.well-known/oauth-protected-resource"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authorization_servers": [mcp.uri()]
        })))
        .mount(&mcp)
        .await;
    mount_oauth_metadata(&mcp, false).await;

    let directory = tempfile::tempdir().expect("temp directory");
    let config = directory.path().join(".pi/agent/mcp.json");
    std::fs::create_dir_all(config.parent().expect("config parent")).expect("create config dir");
    std::fs::write(
        &config,
        json!({"mcpServers": {"a": {
            "url": format!("{}/mcp", mcp.uri()),
            "auth": {
                "grantType": "client_credentials",
                "clientId": "client-id"
            }
        }}})
        .to_string(),
    )
    .expect("write manager config");
    let manager = McpManager::new(
        directory.path().to_path_buf(),
        directory.path().to_path_buf(),
        None,
    )
    .with_client_identity(identity("manager-oauth-client"));
    // Authentication writes through the production path in this public API;
    // use a failing token endpoint to keep the test away from user credentials.
    // The discovery probe is asserted before that write is attempted.
    let result = manager.authenticate("a", &CancellationToken::new()).await;
    assert!(
        result.is_err(),
        "the deliberately failing token endpoint must prevent a credential write: {result:?}"
    );
    let bodies = requests(&mcp).await;
    let probe = bodies
        .iter()
        .find(|body| body["method"] == "initialize")
        .expect("manager discovery probe");
    assert_eq!(
        probe["params"]["clientInfo"]["name"],
        "manager-oauth-client"
    );
}

struct NoopOpener;

impl OpenRequester for NoopOpener {
    fn open(&self, _url: &str) -> Result<(), String> {
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_shot_auth_api_uses_the_injected_identity_for_discovery() {
    let server = MockServer::start().await;
    mount_oauth_metadata(&server, false).await;
    Mock::given(method("POST"))
        .and(path("/mcp"))
        .respond_with(ResponseTemplate::new(401).append_header(
            "WWW-Authenticate",
            format!(
                "resource_metadata=\"{}/.well-known/oauth-protected-resource\"",
                server.uri()
            ),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/.well-known/oauth-protected-resource"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authorization_servers": [server.uri()]
        })))
        .mount(&server)
        .await;
    let definition = ServerDef::Http(http_def(
        format!("{}/mcp", server.uri()),
        client_credentials_auth(None),
    ));

    let error = authenticate_server_with_identity(
        "a",
        &definition,
        &NoopOpener,
        &identity("oneshot-auth-client"),
    )
    .await
    .expect_err("the deliberately failing token endpoint prevents a credential write");
    assert!(
        error.contains("a:"),
        "the server name is preserved: {error}"
    );

    let bodies = requests(&server).await;
    let probe = bodies
        .iter()
        .find(|body| body["method"] == "initialize")
        .expect("one-shot discovery probe");
    assert_eq!(
        probe["params"]["clientInfo"],
        json!({"name": "oneshot-auth-client", "version": "9.8.7"})
    );
}
