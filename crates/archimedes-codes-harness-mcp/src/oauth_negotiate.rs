//! OAuth 2.1 client-authentication method negotiation and `WWW-Authenticate`
//! header parsing for MCP HTTP servers.
//!
//! Extracted from [`super::oauth`] so `oauth.rs` stays under its file-size
//! baseline while supporting public PKCE servers (e.g. Blacksmith, which
//! advertises `token_endpoint_auth_methods_supported: ["none"]`) and
//! `client_secret_post`-only servers alongside `client_secret_basic`.

use serde_json::Value;

use super::oauth::{Credentials, ServerMetadata};
use super::types::{AuthSpec, HttpDef};

/// The `authenticate`-relevant `AuthSpec::OAuth` fields.
pub(crate) struct AuthFields {
    pub(crate) grant_type: Option<String>,
    pub(crate) client_id: Option<String>,
    pub(crate) client_secret: Option<String>,
    pub(crate) scope: Option<String>,
    pub(crate) client_name: Option<String>,
}

pub(crate) fn extract_auth_fields(def: &HttpDef) -> AuthFields {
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

/// Extract a quoted parameter `key="value"` from a `WWW-Authenticate` header.
fn www_authenticate_param(header: &str, key: &str) -> Option<String> {
    let marker = format!("{key}=\"");
    let start = header.find(&marker)? + marker.len();
    let rest = &header[start..];
    let end = rest.find('"')?;
    let val = &rest[..end];
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

/// Extract the `resource_metadata="url"` value from a `WWW-Authenticate`
/// header (RFC 9728 — the 401's pointer to the Protected Resource Metadata).
pub fn from_www_authenticate(header: &str) -> Option<String> {
    www_authenticate_param(header, "resource_metadata")
}

/// Extract the `scope="..."` challenge parameter from a `WWW-Authenticate`
/// header when present and non-empty.
pub fn scope_from_www_authenticate(header: &str) -> Option<String> {
    www_authenticate_param(header, "scope")
}

/// Parse `token_endpoint_auth_methods_supported` from RFC 8414 metadata JSON.
pub(crate) fn parse_auth_methods(v: &Value) -> Option<Vec<String>> {
    let arr = v
        .get("token_endpoint_auth_methods_supported")
        .and_then(Value::as_array)?;
    let methods: Vec<String> = arr
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    if methods.is_empty() {
        None
    } else {
        Some(methods)
    }
}

/// Choose the `token_endpoint_auth_method` to send in a DCR registration
/// request, honoring the authorization server's advertised methods.
///
/// Prefers `client_secret_basic` when advertised (or when the server omits the
/// field) to preserve existing confidential-client behavior, falls back to
/// `client_secret_post`, then `none` for public PKCE servers such as
/// Blacksmith.
pub fn dcr_auth_method(metadata: &ServerMetadata) -> &str {
    let Some(methods) = metadata.token_endpoint_auth_methods_supported.as_deref() else {
        return "client_secret_basic";
    };
    for preferred in ["client_secret_basic", "client_secret_post", "none"] {
        if methods.iter().any(|m| m == preferred) {
            return preferred;
        }
    }
    methods
        .first()
        .map(String::as_str)
        .unwrap_or("client_secret_basic")
}

/// Apply client authentication to a token-endpoint request, respecting the
/// server's advertised `token_endpoint_auth_methods_supported`.
pub(crate) fn apply_token_client_auth(
    metadata: &ServerMetadata,
    creds: &Credentials,
    form: &mut Vec<(&str, String)>,
    client: &reqwest::Client,
) -> reqwest::RequestBuilder {
    match &creds.client_secret {
        Some(secret) => {
            let prefer_post = metadata
                .token_endpoint_auth_methods_supported
                .as_deref()
                .is_some_and(|m| {
                    !m.iter().any(|s| s == "client_secret_basic")
                        && m.iter().any(|s| s == "client_secret_post")
                });
            if prefer_post {
                form.push(("client_id", creds.client_id.clone()));
                form.push(("client_secret", secret.clone()));
                client.post(&metadata.token_endpoint).form(form)
            } else {
                client
                    .post(&metadata.token_endpoint)
                    .form(form)
                    .basic_auth(&creds.client_id, Some(secret.as_str()))
            }
        }
        None => {
            form.push(("client_id", creds.client_id.clone()));
            client.post(&metadata.token_endpoint).form(form)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oauth::{authenticate, discover, refresh, register_client, StoredAuth};
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio_util::sync::CancellationToken;

    fn meta_with_methods(methods: Option<Vec<&str>>) -> ServerMetadata {
        ServerMetadata {
            authorization_endpoint: "https://auth.example/authorize".into(),
            token_endpoint: "https://auth.example/token".into(),
            registration_endpoint: Some("https://auth.example/register".into()),
            token_endpoint_auth_methods_supported: methods
                .map(|m| m.into_iter().map(str::to_string).collect()),
        }
    }

    #[test]
    fn dcr_auth_method_picks_none_for_public_pkce_only_server() {
        let meta = meta_with_methods(Some(vec!["none"]));
        assert_eq!(dcr_auth_method(&meta), "none");
    }

    #[test]
    fn dcr_auth_method_prefers_basic_when_advertised_or_omitted() {
        assert_eq!(
            dcr_auth_method(&meta_with_methods(None)),
            "client_secret_basic"
        );
        assert_eq!(
            dcr_auth_method(&meta_with_methods(Some(vec![
                "none",
                "client_secret_basic"
            ]))),
            "client_secret_basic"
        );
        assert_eq!(
            dcr_auth_method(&meta_with_methods(Some(vec!["client_secret_post", "none"]))),
            "client_secret_post"
        );
    }

    #[test]
    fn scope_from_www_authenticate_parses_blacksmith_challenge() {
        let header = r#"Bearer resource_metadata="https://mcp.blacksmith.sh/.well-known/oauth-protected-resource/mcp", scope="mcp mcp:write""#;
        assert_eq!(
            from_www_authenticate(header).as_deref(),
            Some("https://mcp.blacksmith.sh/.well-known/oauth-protected-resource/mcp")
        );
        assert_eq!(
            scope_from_www_authenticate(header).as_deref(),
            Some("mcp mcp:write")
        );
    }

    #[tokio::test]
    async fn refresh_uses_client_secret_post_when_basic_is_not_advertised() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let metadata = json!({
            "authorization_endpoint": format!("{}/authorize", server.uri()),
            "token_endpoint": format!("{}/token", server.uri()),
            "token_endpoint_auth_methods_supported": ["client_secret_post"],
        });
        Mock::given(method("GET"))
            .and(path("/.well-known/oauth-authorization-server"))
            .respond_with(ResponseTemplate::new(200).set_body_json(metadata))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "refreshed-access-token",
                "refresh_token": "rotated-refresh",
                "expires_in": 3600,
            })))
            .expect(1)
            .mount(&server)
            .await;

        let stored = StoredAuth {
            client_id: "post-client".into(),
            client_secret: Some("post-secret".into()),
            token: "expired-access-token".into(),
            refresh_token: Some("stale-refresh".into()),
            expires_at: Some(0),
            auth_server_url: server.uri(),
            scope: None,
        };
        let refreshed = refresh(&stored, &reqwest::Client::new()).await;

        let requests = server.received_requests().await.expect("requests recorded");
        let token_request = requests
            .iter()
            .find(|request| request.url.path() == "/token")
            .expect("the refresh request reached the token endpoint");
        let body = String::from_utf8_lossy(&token_request.body);
        assert!(
            body.contains("grant_type=refresh_token")
                && body.contains("refresh_token=stale-refresh"),
            "the refresh_token grant must reach the token endpoint: {body}"
        );
        assert!(
            body.contains("client_id=post-client")
                && body.contains("client_secret=post-secret"),
            "a client_secret_post-only refresh must send client_id and client_secret form fields: {body}"
        );
        assert!(
            !token_request.headers.contains_key("authorization"),
            "a client_secret_post-only refresh must not send a Basic Authorization header"
        );
        let refreshed = refreshed.expect("the refresh_token grant succeeds");
        assert_eq!(refreshed.token, "refreshed-access-token");
        assert_eq!(refreshed.refresh_token.as_deref(), Some("rotated-refresh"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn public_pkce_server_dcr_and_full_flow_succeed_with_none_auth_method() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().unwrap().port();
        let recorded: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::new()));
        let rec = recorded.clone();

        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let rec = rec.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let mut data = Vec::new();
                    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
                        let Ok(n) = stream.read(&mut buf).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        data.extend_from_slice(&buf[..n]);
                    }
                    let header_end = data.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
                    let headers = String::from_utf8_lossy(&data[..header_end + 4]).to_string();
                    let path = headers
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or_default()
                        .to_string();
                    let content_length = headers
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    let mut body = data[header_end + 4..].to_vec();
                    while body.len() < content_length {
                        let Ok(n) = stream.read(&mut buf).await else {
                            return;
                        };
                        if n == 0 {
                            break;
                        }
                        body.extend_from_slice(&buf[..n]);
                    }
                    let body_str = String::from_utf8_lossy(&body).to_string();
                    let base = format!("http://127.0.0.1:{port}");

                    let response = if path == "/mcp" {
                        format!(
                            "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource/mcp\", scope=\"mcp mcp:write\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                    } else if path == "/.well-known/oauth-protected-resource/mcp" {
                        let payload = json!({
                            "resource": format!("{base}/mcp"),
                            "authorization_servers": [base],
                        })
                        .to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                            payload.len()
                        )
                    } else if path == "/.well-known/oauth-authorization-server" {
                        let payload = json!({
                            "authorization_endpoint": format!("{base}/oauth/authorize"),
                            "token_endpoint": format!("{base}/oauth/token"),
                            "registration_endpoint": format!("{base}/oauth/register"),
                            "token_endpoint_auth_methods_supported": ["none"],
                        })
                        .to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                            payload.len()
                        )
                    } else if path == "/oauth/register" {
                        let v: Value = serde_json::from_str(&body_str).unwrap_or(Value::Null);
                        let method = v["token_endpoint_auth_method"]
                            .as_str()
                            .unwrap_or("")
                            .to_string();
                        rec.lock()
                            .unwrap()
                            .insert("dcr_auth_method".into(), method.clone());
                        if method != "none" {
                            let err = r#"{"error":"invalid_client_metadata","error_description":"only none is supported"}"#;
                            format!(
                                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{err}",
                                err.len()
                            )
                        } else {
                            let payload = json!({ "client_id": "public-cid" }).to_string();
                            format!(
                                "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                                payload.len()
                            )
                        }
                    } else if path == "/oauth/token" {
                        let has_basic = headers
                            .lines()
                            .any(|l| l.to_lowercase().starts_with("authorization:"));
                        rec.lock()
                            .unwrap()
                            .insert("token_has_basic".into(), has_basic.to_string());
                        rec.lock().unwrap().insert("token_body".into(), body_str);
                        let payload = json!({
                            "access_token": "blacksmith-tok",
                            "refresh_token": "blacksmith-rt",
                            "expires_in": 3600,
                        })
                        .to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                            payload.len()
                        )
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    };
                    let _ = stream.write_all(response.as_bytes()).await;
                });
            }
        });

        // Direct discover + register_client check
        let client = reqwest::Client::new();
        let meta = discover(&format!("http://127.0.0.1:{port}"), &client)
            .await
            .expect("discover succeeds");
        assert_eq!(
            meta.token_endpoint_auth_methods_supported,
            Some(vec!["none".to_string()])
        );
        let creds = register_client(
            &meta,
            Some("archimedes"),
            "http://127.0.0.1:9999/cb",
            &client,
        )
        .await
        .expect("public DCR succeeds");
        assert_eq!(creds.client_id, "public-cid");
        assert_eq!(creds.client_secret, None);

        // Full authenticate flow through 401 WWW-Authenticate discovery
        let def = HttpDef {
            url: format!("http://127.0.0.1:{port}/mcp"),
            headers: Default::default(),
            auth: AuthSpec::OAuth {
                grant_type: None,
                client_id: None,
                client_secret: None,
                scope: None,
                redirect_uri: None,
                client_name: None,
                authorization_server_url: None,
            },
        };
        let auth_url_seen: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let auth_url_capture = auth_url_seen.clone();
        let open_browser: Box<dyn Fn(&str) + Send + Sync> = Box::new(move |url: &str| {
            *auth_url_capture.lock().unwrap() = url.to_string();
            let query = url.split('?').nth(1).unwrap_or_default();
            let mut redirect_uri = String::new();
            let mut state = String::new();
            for pair in query.split('&') {
                let mut kv = pair.splitn(2, '=');
                let k = kv.next().unwrap_or_default();
                let v = kv.next().unwrap_or_default();
                if k == "redirect_uri" {
                    redirect_uri = v.replace("%3A", ":").replace("%2F", "/");
                } else if k == "state" {
                    state = v.to_string();
                }
            }
            let cb = format!("{redirect_uri}?code=bs-code&state={state}");
            tokio::spawn(async move {
                let _ = reqwest::Client::new().get(cb).send().await;
            });
        });

        let stored = authenticate(&def, None, &CancellationToken::new(), &open_browser)
            .await
            .expect("Blacksmith-shaped public PKCE OAuth succeeds");
        assert_eq!(stored.token, "blacksmith-tok");
        assert_eq!(stored.client_id, "public-cid");
        assert_eq!(stored.client_secret, None);
        assert_eq!(stored.scope.as_deref(), Some("mcp mcp:write"));
        assert!(auth_url_seen
            .lock()
            .unwrap()
            .contains("scope=mcp%20mcp%3Awrite"));
        let rec = recorded.lock().unwrap();
        assert_eq!(rec.get("dcr_auth_method").map(String::as_str), Some("none"));
        assert_eq!(
            rec.get("token_has_basic").map(String::as_str),
            Some("false")
        );
        assert!(rec
            .get("token_body")
            .is_some_and(|b| b.contains("client_id=public-cid")));

        handle.abort();
    }
}
