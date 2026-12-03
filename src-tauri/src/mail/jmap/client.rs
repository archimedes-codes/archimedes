//! JMAP (RFC 8620) transport: session discovery, authenticated calls with a
//! one-shot 401 refresh, id chunking, and blob upload/download.

use std::collections::HashMap;
use std::sync::Arc;

use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::mail::auth::fastmail::require_https;
use crate::mail::auth::TokenSource;
use crate::mail::error::MailError;

pub const CORE: &str = "urn:ietf:params:jmap:core";
pub const MAIL: &str = "urn:ietf:params:jmap:mail";
pub const SUBMISSION: &str = "urn:ietf:params:jmap:submission";
pub const MAX_ATTACHMENT_DOWNLOAD_BYTES: usize = 50 * 1024 * 1024;
const DEFAULT_LIMIT: usize = 500;
const DEFAULT_MAX_SIZE_UPLOAD: usize = 50 * 1024 * 1024;
const MAX_REDIRECTS: u8 = 5;

pub(super) fn net<E: std::fmt::Display>(e: E) -> MailError {
    MailError::Network(e.to_string())
}

/// Build one `[name, args, callId]` method call.
pub(super) fn method(name: &str, args: Value, id: &str) -> Value {
    json!([name, args, id])
}

/// A `#resultReference` object.
pub(super) fn reference(call_id: &str, name: &str, path: &str) -> Value {
    json!({ "resultOf": call_id, "name": name, "path": path })
}

/// Arguments of the response to `call_id`; a JMAP `error` response becomes
/// `MailError::Protocol`.
pub(super) fn response_args<'a>(resps: &'a [Value], call_id: &str) -> Result<&'a Value, MailError> {
    let r = resps
        .iter()
        .find(|r| r[2] == call_id)
        .ok_or_else(|| MailError::Protocol(format!("missing response for {call_id}")))?;
    if r[0] == "error" {
        let t = r[1]["type"].as_str().unwrap_or("unknown");
        let d = r[1]["description"].as_str().unwrap_or("");
        return Err(MailError::Protocol(format!("{t} {d}").trim().to_string()));
    }
    Ok(&r[1])
}

/// Session resource (RFC 8620 §2).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JmapSession {
    pub api_url: String,
    pub download_url: String,
    pub upload_url: String,
    pub event_source_url: String,
    #[serde(default)]
    pub primary_accounts: HashMap<String, String>,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub capabilities: HashMap<String, Value>,
}

impl JmapSession {
    pub fn mail_account_id(&self) -> Result<&str, MailError> {
        self.primary_accounts
            .get(MAIL)
            .map(String::as_str)
            .ok_or_else(|| MailError::Protocol("session has no primary mail account".into()))
    }

    pub fn supports_submission(&self) -> bool {
        self.capabilities.contains_key(SUBMISSION) && self.primary_accounts.contains_key(SUBMISSION)
    }

    pub fn submission_account_id(&self) -> Result<&str, MailError> {
        if !self.capabilities.contains_key(SUBMISSION) {
            return Err(MailError::Protocol(
                "session does not advertise JMAP submission capability".into(),
            ));
        }
        self.primary_accounts
            .get(SUBMISSION)
            .map(String::as_str)
            .ok_or_else(|| MailError::Protocol("session has no primary submission account".into()))
    }

    fn validate_endpoints(&self) -> Result<(), MailError> {
        require_https(&self.api_url)?;
        require_https(&self.download_url)?;
        require_https(&self.upload_url)?;
        require_https(&self.event_source_url)?;
        Ok(())
    }

    fn core_limit(&self, key: &str, default: usize) -> usize {
        self.capabilities
            .get(CORE)
            .and_then(|c| c[key].as_u64())
            .map_or(default, |n| n as usize)
    }

    pub fn max_calls_in_request(&self) -> usize {
        self.core_limit("maxCallsInRequest", DEFAULT_LIMIT)
    }
    pub fn max_objects_in_get(&self) -> usize {
        self.core_limit("maxObjectsInGet", DEFAULT_LIMIT)
    }
    pub fn max_objects_in_set(&self) -> usize {
        self.core_limit("maxObjectsInSet", DEFAULT_LIMIT)
    }
    pub fn max_size_upload(&self) -> usize {
        self.core_limit("maxSizeUpload", DEFAULT_MAX_SIZE_UPLOAD)
    }
}

/// Authenticated JMAP client bound to one account.
pub struct JmapClient {
    pub(super) http: reqwest::Client,
    pub(super) tokens: Arc<dyn TokenSource>,
    pub(super) session: JmapSession,
    /// Archimedes' own account id (stamped on returned DTOs).
    pub(super) local_account_id: String,
}

fn same_origin(a: &url::Url, b: &url::Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

fn pct_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

impl JmapClient {
    /// Discover the session. `http` must not auto-follow redirects: the
    /// bearer token is replayed manually, and only on a same-origin hop.
    pub async fn connect(
        local_account_id: impl Into<String>,
        http: reqwest::Client,
        tokens: Arc<dyn TokenSource>,
        session_url: &str,
    ) -> Result<Self, MailError> {
        let session = fetch_session(&http, tokens.as_ref(), session_url).await?;
        Ok(Self {
            http,
            tokens,
            session,
            local_account_id: local_account_id.into(),
        })
    }

    pub fn account_id(&self) -> Result<&str, MailError> {
        self.session.mail_account_id()
    }

    pub(super) async fn send_authed(
        &self,
        make: impl Fn(&reqwest::Client, &str) -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, MailError> {
        let mut token = self.tokens.access_token().await?;
        let mut retried = false;
        loop {
            let resp = make(&self.http, &token).send().await.map_err(net)?;
            let status = resp.status();
            if status == reqwest::StatusCode::UNAUTHORIZED {
                if retried {
                    return Err(MailError::AuthRequired("server rejected token".into()));
                }
                retried = true;
                token = self.tokens.force_refresh(&token).await?;
                continue;
            }
            if !status.is_success() {
                return Err(MailError::Network(format!("HTTP {status}")));
            }
            return Ok(resp);
        }
    }

    /// POST a JMAP request; returns `methodResponses`.
    pub async fn call_jmap(
        &self,
        using: &[&str],
        method_calls: Vec<Value>,
    ) -> Result<Vec<Value>, MailError> {
        let body = json!({ "using": using, "methodCalls": method_calls });
        let resp = self
            .send_authed(|c, t| c.post(&self.session.api_url).bearer_auth(t).json(&body))
            .await?;
        let v: Value = resp.json().await.map_err(net)?;
        v["methodResponses"]
            .as_array()
            .cloned()
            .ok_or_else(|| MailError::Protocol("response lacks methodResponses".into()))
    }

    /// `call_jmap` with the mail capability.
    pub(super) async fn mail_call(&self, calls: Vec<Value>) -> Result<Vec<Value>, MailError> {
        self.call_jmap(&[CORE, MAIL], calls).await
    }

    pub(super) fn get_chunks<'a>(&self, ids: &'a [String]) -> std::slice::Chunks<'a, String> {
        ids.chunks(self.session.max_objects_in_get().max(1))
    }

    pub(super) fn set_chunks<'a>(&self, ids: &'a [String]) -> std::slice::Chunks<'a, String> {
        ids.chunks(self.session.max_objects_in_set().max(1))
    }

    fn expand(&self, template: &str, extra: &[(&str, &str)]) -> Result<String, MailError> {
        let mut s = template.replace("{accountId}", &pct_encode(self.account_id()?));
        for (k, v) in extra {
            s = s.replace(&format!("{{{k}}}"), &pct_encode(v));
        }
        Ok(s)
    }

    pub async fn upload_blob(&self, mime_type: &str, bytes: Vec<u8>) -> Result<String, MailError> {
        if bytes.len() > self.session.max_size_upload() {
            return Err(MailError::InvalidInput(
                "attachment exceeds maxSizeUpload".into(),
            ));
        }
        let url = self.expand(&self.session.upload_url, &[])?;
        let resp = self
            .send_authed(|c, t| {
                c.post(&url)
                    .bearer_auth(t)
                    .header("Content-Type", mime_type)
                    .body(bytes.clone())
            })
            .await?;
        let v: Value = resp.json().await.map_err(net)?;
        v["blobId"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| MailError::Protocol("upload response lacks blobId".into()))
    }

    pub async fn download_blob(&self, blob_id: &str, name: &str) -> Result<Vec<u8>, MailError> {
        let url = self.expand(
            &self.session.download_url,
            &[
                ("blobId", blob_id),
                ("name", name),
                ("type", "application/octet-stream"),
            ],
        )?;
        let resp = self.send_authed(|c, t| c.get(&url).bearer_auth(t)).await?;
        if let Some(len) = resp.content_length() {
            if len > MAX_ATTACHMENT_DOWNLOAD_BYTES as u64 {
                return Err(MailError::InvalidInput(
                    "attachment exceeds 50 MiB download limit".into(),
                ));
            }
        }
        let mut out = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(net)?;
            if out.len().saturating_add(chunk.len()) > MAX_ATTACHMENT_DOWNLOAD_BYTES {
                return Err(MailError::InvalidInput(
                    "attachment exceeds 50 MiB download limit".into(),
                ));
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
}

async fn fetch_session(
    http: &reqwest::Client,
    tokens: &dyn TokenSource,
    session_url: &str,
) -> Result<JmapSession, MailError> {
    require_https(session_url)?;
    let origin =
        url::Url::parse(session_url).map_err(|e| MailError::InvalidInput(e.to_string()))?;
    let mut url = origin.clone();
    let mut token = tokens.access_token().await?;
    let (mut refreshed, mut hops) = (false, 0u8);
    loop {
        let resp = http
            .get(url.clone())
            .bearer_auth(&token)
            .send()
            .await
            .map_err(net)?;
        let status = resp.status();
        if status.is_redirection() {
            hops += 1;
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|h| h.to_str().ok())
                .ok_or_else(|| MailError::Protocol("redirect without Location".into()))?;
            let next = url
                .join(loc)
                .map_err(|e| MailError::Protocol(e.to_string()))?;
            if hops > MAX_REDIRECTS || !same_origin(&origin, &next) {
                return Err(MailError::Protocol(
                    "refusing cross-origin session redirect".into(),
                ));
            }
            url = next;
            continue;
        }
        if status == reqwest::StatusCode::UNAUTHORIZED {
            if refreshed {
                return Err(MailError::AuthRequired("server rejected token".into()));
            }
            refreshed = true;
            token = tokens.force_refresh(&token).await?;
            continue;
        }
        if !status.is_success() {
            return Err(MailError::Network(format!("session HTTP {status}")));
        }
        let session: JmapSession = resp
            .json()
            .await
            .map_err(|e| MailError::Protocol(e.to_string()))?;
        session.validate_endpoints()?;
        return Ok(session);
    }
}

#[cfg(test)]
pub(super) mod test_support {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use crate::mail::auth::fastmail::no_redirect_client;
    use wiremock::ResponseTemplate;

    pub struct FakeTokens {
        token: Mutex<String>,
        pub refreshes: AtomicUsize,
    }

    impl FakeTokens {
        pub fn new() -> Arc<Self> {
            Arc::new(Self {
                token: Mutex::new("old".into()),
                refreshes: AtomicUsize::new(0),
            })
        }
    }

    #[async_trait::async_trait]
    impl TokenSource for FakeTokens {
        async fn access_token(&self) -> Result<String, MailError> {
            Ok(self.token.lock().unwrap().clone())
        }
        async fn force_refresh(&self, _rejected_token: &str) -> Result<String, MailError> {
            self.refreshes.fetch_add(1, Ordering::SeqCst);
            *self.token.lock().unwrap() = "new".into();
            Ok("new".into())
        }
        async fn revoke(&self) -> Result<(), MailError> {
            Ok(())
        }
    }

    pub fn session_json(base: &str) -> Value {
        json!({
            "apiUrl": format!("{base}/api"),
            "downloadUrl": format!("{base}/dl/{{accountId}}/{{blobId}}/{{name}}?type={{type}}"),
            "uploadUrl": format!("{base}/up/{{accountId}}/"),
            "eventSourceUrl": format!("{base}/events?types={{types}}&closeafter={{closeafter}}&ping={{ping}}"),
            "username": "me@example.com",
            "primaryAccounts": { MAIL: "u1", SUBMISSION: "u1" },
            "capabilities": {
                CORE: { "maxObjectsInGet": 2, "maxObjectsInSet": 2 },
                MAIL: {},
                SUBMISSION: {}
            }
        })
    }

    pub async fn client(server: &wiremock::MockServer, tokens: Arc<FakeTokens>) -> JmapClient {
        use wiremock::matchers::{method, path};
        use wiremock::Mock;
        Mock::given(method("GET"))
            .and(path("/session"))
            .respond_with(ResponseTemplate::new(200).set_body_json(session_json(&server.uri())))
            .mount(server)
            .await;
        JmapClient::connect(
            "acc",
            no_redirect_client().unwrap(),
            tokens,
            &format!("{}/session", server.uri()),
        )
        .await
        .unwrap()
    }

    pub fn api_ok(responses: Value) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({ "methodResponses": responses }))
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use std::sync::atomic::Ordering;
    use wiremock::matchers::{header, method as http_method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn session_discovery_follows_same_origin_302_with_bearer() {
        let server = MockServer::start().await;
        Mock::given(http_method("GET"))
            .and(path("/.well-known/jmap"))
            .respond_with(ResponseTemplate::new(302).insert_header("Location", "/jmap/session"))
            .mount(&server)
            .await;
        Mock::given(http_method("GET"))
            .and(path("/jmap/session"))
            .and(header("Authorization", "Bearer old"))
            .respond_with(ResponseTemplate::new(200).set_body_json(session_json(&server.uri())))
            .mount(&server)
            .await;
        let c = JmapClient::connect(
            "acc",
            crate::mail::auth::fastmail::no_redirect_client().unwrap(),
            FakeTokens::new(),
            &format!("{}/.well-known/jmap", server.uri()),
        )
        .await
        .unwrap();
        assert_eq!(c.account_id().unwrap(), "u1");
        assert_eq!(c.session.username, "me@example.com");
        assert_eq!(c.session.max_objects_in_get(), 2);
        assert_eq!(c.session.max_calls_in_request(), DEFAULT_LIMIT);
    }

    #[tokio::test]
    async fn session_refuses_cross_origin_redirect() {
        let server = MockServer::start().await;
        Mock::given(http_method("GET"))
            .respond_with(
                ResponseTemplate::new(302).insert_header("Location", "http://localhost:1/x"),
            )
            .mount(&server)
            .await;
        let r = JmapClient::connect(
            "acc",
            crate::mail::auth::fastmail::no_redirect_client().unwrap(),
            FakeTokens::new(),
            &format!("{}/s", server.uri()),
        )
        .await;
        assert!(matches!(r, Err(MailError::Protocol(_))));
    }

    #[tokio::test]
    async fn call_jmap_refreshes_once_on_401_and_retries() {
        let server = MockServer::start().await;
        let tokens = FakeTokens::new();
        let c = client(&server, tokens.clone()).await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(header("Authorization", "Bearer old"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(header("Authorization", "Bearer new"))
            .respond_with(api_ok(json!([["Core/echo", {"a": 1}, "c0"]])))
            .mount(&server)
            .await;
        let r = c
            .call_jmap(&[CORE], vec![method("Core/echo", json!({"a": 1}), "c0")])
            .await
            .unwrap();
        assert_eq!(r[0][1]["a"], 1);
        assert_eq!(tokens.refreshes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn persistent_401_surfaces_auth_required() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        Mock::given(http_method("POST"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
        let r = c.call_jmap(&[CORE], vec![]).await;
        assert!(matches!(r, Err(MailError::AuthRequired(_))));
    }

    #[tokio::test]
    async fn blobs_round_trip_through_templates() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        Mock::given(http_method("POST"))
            .and(path("/up/u1/"))
            .and(header("Content-Type", "text/plain"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({"blobId": "B1"})))
            .mount(&server)
            .await;
        Mock::given(http_method("GET"))
            .and(path("/dl/u1/B1/a%20b.txt"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"hello".to_vec()))
            .mount(&server)
            .await;
        assert_eq!(
            c.upload_blob("text/plain", b"x".to_vec()).await.unwrap(),
            "B1"
        );
        assert_eq!(c.download_blob("B1", "a b.txt").await.unwrap(), b"hello");
    }

    #[tokio::test]
    async fn upload_blob_allows_default_50mib_and_enforces_advertised_max_size_upload() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        assert_eq!(c.session.max_size_upload(), 50 * 1024 * 1024);

        let mut small_session = session_json(&server.uri());
        small_session["capabilities"][CORE]["maxSizeUpload"] = json!(4);
        Mock::given(http_method("GET"))
            .and(path("/small-session"))
            .respond_with(ResponseTemplate::new(200).set_body_json(small_session))
            .mount(&server)
            .await;
        let c_small = JmapClient::connect(
            "acc",
            crate::mail::auth::fastmail::no_redirect_client().unwrap(),
            FakeTokens::new(),
            &format!("{}/small-session", server.uri()),
        )
        .await
        .unwrap();
        assert_eq!(c_small.session.max_size_upload(), 4);
        let err = c_small
            .upload_blob("application/octet-stream", vec![0u8; 5])
            .await;
        assert!(matches!(err, Err(MailError::InvalidInput(_))));
    }

    #[tokio::test]
    async fn session_rejects_non_https_session_url_and_discovered_endpoints() {
        let err = JmapClient::connect(
            "acc",
            crate::mail::auth::fastmail::no_redirect_client().unwrap(),
            FakeTokens::new(),
            "http://example.com/.well-known/jmap",
        )
        .await;
        assert!(matches!(err, Err(MailError::InvalidInput(_))));

        let server = MockServer::start().await;
        let mut bad = session_json(&server.uri());
        bad["apiUrl"] = json!("http://evil.example/api");
        Mock::given(http_method("GET"))
            .and(path("/bad-session"))
            .respond_with(ResponseTemplate::new(200).set_body_json(bad))
            .mount(&server)
            .await;
        let err2 = JmapClient::connect(
            "acc",
            crate::mail::auth::fastmail::no_redirect_client().unwrap(),
            FakeTokens::new(),
            &format!("{}/bad-session", server.uri()),
        )
        .await;
        assert!(matches!(err2, Err(MailError::InvalidInput(_))));
    }
}
