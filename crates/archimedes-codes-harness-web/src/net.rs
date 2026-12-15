use futures_util::StreamExt;
use ipnet::{Ipv4Net, Ipv6Net};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_LENGTH, CONTENT_TYPE, LOCATION};
use reqwest::Method;
use std::net::{IpAddr, SocketAddr};
use std::sync::LazyLock;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use url::Url;

pub const MAX_BODY_BYTES: usize = 5 * 1024 * 1024; // 5 MB
pub const MAX_REDIRECTS: usize = 5;
pub const OVERALL_TIMEOUT: Duration = Duration::from_secs(15);
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

static IPV4_BLOCKED: LazyLock<Vec<Ipv4Net>> = LazyLock::new(|| {
    vec![
        "0.0.0.0/8".parse().unwrap(),
        "10.0.0.0/8".parse().unwrap(),
        "100.64.0.0/10".parse().unwrap(),
        "169.254.0.0/16".parse().unwrap(),
        "172.16.0.0/12".parse().unwrap(),
        "192.0.0.0/24".parse().unwrap(),
        "192.168.0.0/16".parse().unwrap(),
        "198.18.0.0/15".parse().unwrap(),
        "224.0.0.0/4".parse().unwrap(),
        "240.0.0.0/4".parse().unwrap(),
    ]
});

static IPV6_BLOCKED: LazyLock<Vec<Ipv6Net>> = LazyLock::new(|| {
    vec![
        "::/128".parse().unwrap(),
        "fc00::/7".parse().unwrap(),
        "fe80::/10".parse().unwrap(),
        "ff00::/8".parse().unwrap(),
    ]
});

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("denied scheme `{0}`: only http and https are allowed")]
    DeniedScheme(String),
    #[error("cannot resolve host `{0}`")]
    Unresolved(String),
    #[error("blocked IP address `{0}`: SSRF protection")]
    BlockedAddress(String),
    #[error("too many redirects (max 5)")]
    TooManyRedirects,
    #[error("redirect missing location header")]
    MissingRedirectLocation,
    #[error("response body exceeded limit of 5 MB")]
    TooLarge,
    #[error("request timed out")]
    Timeout,
    #[error("operation cancelled")]
    Cancelled,
    #[error("network error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub struct FetchOutcome {
    pub status: u16,
    pub final_url: Url,
    pub content_type: String,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct FetchOpts {
    pub method: Method,
    pub headers: HeaderMap,
    pub body: Option<Vec<u8>>,
    pub proxy: Option<String>,
}

impl Default for FetchOpts {
    fn default() -> Self {
        Self {
            method: Method::GET,
            headers: HeaderMap::new(),
            body: None,
            proxy: None,
        }
    }
}

/// Methods a codemode `fetch()` may ask for.
const CODEMODE_FETCH_METHODS: [&str; 7] =
    ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

/// Headers the codemode `fetch()` refuses: exactly the four
/// [`strip_cross_origin_headers`] removes on a cross-origin redirect.
///
/// They are refused at BUILD time rather than merely stripped, because stripping
/// them silently would let a script believe its credential reached the origin it
/// asked for. Compared case-insensitively — HTTP header names are
/// case-insensitive and a JS caller can spell `Authorization`.
const CODEMODE_FETCH_REFUSED_HEADERS: [&str; 4] = [
    "authorization",
    "cookie",
    "x-api-key",
    "x-subscription-token",
];

impl FetchOpts {
    /// Build `FetchOpts` from a codemode `fetch()` request. `method` defaults to GET.
    ///
    /// Refuses `method` outside the allow-list and refuses the four headers
    /// [`strip_cross_origin_headers`] removes on a cross-origin redirect. Errors are
    /// `String` because this crosses a crate boundary where `NetError` is not
    /// nameable — `archimedes-codes-harness-codemode` depends on neither this crate
    /// nor `reqwest`, and `-worker` may name no `reqwest` type at all, so `String` is
    /// the only error type both sides can spell.
    ///
    /// Every `reqwest` conversion happens HERE, in the crate that owns those types,
    /// and never with `?`: `NetError` has exactly two `#[from]` impls
    /// (`reqwest::Error`, `std::io::Error`), so `http::InvalidMethod` and
    /// `http::header::InvalidHeaderValue` are neither and a `?` would not compile.
    ///
    /// `proxy` is deliberately NOT set — the caller does, from its own
    /// `WebConfig::proxy`.
    pub fn for_codemode_fetch(
        method: Option<&str>,
        headers: &[(String, String)],
    ) -> Result<Self, String> {
        let method = match method {
            None => Method::GET,
            Some(requested) => {
                let upper = requested.to_uppercase();
                if !CODEMODE_FETCH_METHODS.contains(&upper.as_str()) {
                    return Err(format!(
                        "fetch method `{requested}` is not allowed (allowed: {})",
                        CODEMODE_FETCH_METHODS.join(" ")
                    ));
                }
                // An allow-listed ASCII literal by the check above, so the parse
                // cannot fail; `map_err` keeps that a claim in the code rather than
                // an assumption, and `?` stays off a `http::` error type.
                upper
                    .parse::<Method>()
                    .map_err(|e| format!("fetch method `{requested}` is not a valid method: {e}"))?
            }
        };

        let mut header_map = HeaderMap::new();
        for (name, value) in headers {
            let lowered = name.trim().to_lowercase();
            if CODEMODE_FETCH_REFUSED_HEADERS.contains(&lowered.as_str()) {
                return Err(format!(
                    "fetch header `{name}` is refused: it is stripped on a cross-origin \
                     redirect, so it would not reach the origin you asked for"
                ));
            }
            if lowered.is_empty() {
                return Err("fetch has a header with an empty name".to_string());
            }
            // A runtime `String` key cannot go through `HeaderMap::insert`'s sealed
            // `IntoHeaderName` bound, so the name is parsed first and the resulting
            // `HeaderName` is what `insert` takes.
            let header_name = name.parse::<HeaderName>().map_err(|e| {
                format!("fetch header name `{name}` is not a valid header name: {e}")
            })?;
            let header_value = HeaderValue::from_str(value)
                .map_err(|e| format!("fetch header `{name}` has an invalid value: {e}"))?;
            header_map.insert(header_name, header_value);
        }

        Ok(Self {
            method,
            headers: header_map,
            body: None,
            proxy: None,
        })
    }
}

/// Checks whether an IP address is in a blocked private/reserved range.
///
/// Note: loopback (`127.0.0.0/8` and `::1`) is EXPLICITLY allowed (ADR 0057:
/// local dev server access is essential for a coding agent).
pub fn is_blocked_ip(ip: IpAddr) -> bool {
    // Unwrap IPv4-mapped IPv6 address (e.g. ::ffff:127.0.0.1 or ::ffff:10.0.0.1)
    let ip = match ip {
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                IpAddr::V4(v4)
            } else {
                IpAddr::V6(v6)
            }
        }
        IpAddr::V4(v4) => IpAddr::V4(v4),
    };

    match ip {
        IpAddr::V4(v4) => IPV4_BLOCKED.iter().any(|net| net.contains(&v4)),
        IpAddr::V6(v6) => IPV6_BLOCKED.iter().any(|net| net.contains(&v6)),
    }
}

/// Strip sensitive headers on cross-origin redirects.
///
/// Any provider authenticating by a custom header MUST add that header name here.
fn strip_cross_origin_headers(headers: &mut HeaderMap) {
    headers.remove("authorization");
    headers.remove("cookie");
    headers.remove("x-subscription-token");
    headers.remove("x-api-key");
}

fn is_cross_origin(a: &Url, b: &Url) -> bool {
    a.scheme() != b.scheme()
        || a.host_str() != b.host_str()
        || a.port_or_known_default() != b.port_or_known_default()
}

/// Resolve host to socket addresses and verify NONE of the addresses are blocked.
pub async fn resolve_and_verify_addrs(host: &str, port: u16) -> Result<Vec<SocketAddr>, NetError> {
    // If host is an IPv6 literal with brackets, strip them for lookup_host if needed
    let clean_host = host.trim_start_matches('[').trim_end_matches(']');

    // First try parsing as bare IP directly
    if let Ok(ip) = clean_host.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            return Err(NetError::BlockedAddress(ip.to_string()));
        }
        return Ok(vec![SocketAddr::new(ip, port)]);
    }

    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((clean_host, port))
        .await
        .map_err(|_| NetError::Unresolved(host.to_string()))?
        .collect();

    if addrs.is_empty() {
        return Err(NetError::Unresolved(host.to_string()));
    }

    for addr in &addrs {
        if is_blocked_ip(addr.ip()) {
            return Err(NetError::BlockedAddress(addr.ip().to_string()));
        }
    }

    Ok(addrs)
}

/// Outbound fetch guarded against SSRF and DNS rebinding.
///
/// Features:
/// 1. Only http and https schemes.
/// 2. Pre-resolves host and verifies all resolved IPs against the SSRF blocklist.
/// 3. Pins resolved addresses into reqwest per-request to defeat DNS rebinding.
/// 4. Handles up to 5 redirects manually, re-checking SSRF at each hop.
/// 5. Strips credentials and downgrades method appropriately across origins.
/// 6. Streams response body and enforces a strict 5 MB limit.
/// 7. 15s overall timeout, 10s connect timeout, integrated with cancellation token.
pub async fn safe_fetch(
    url_str: &str,
    opts: &FetchOpts,
    cancel: &CancellationToken,
) -> Result<FetchOutcome, NetError> {
    tokio::select! {
        _ = cancel.cancelled() => Err(NetError::Cancelled),
        _ = tokio::time::sleep(OVERALL_TIMEOUT) => Err(NetError::Timeout),
        res = safe_fetch_inner(url_str, opts, cancel) => res,
    }
}

async fn safe_fetch_inner(
    url_str: &str,
    opts: &FetchOpts,
    cancel: &CancellationToken,
) -> Result<FetchOutcome, NetError> {
    let mut current_url = Url::parse(url_str).map_err(|e| NetError::InvalidUrl(e.to_string()))?;
    let mut current_method = opts.method.clone();
    let mut current_headers = opts.headers.clone();
    let mut current_body = opts.body.clone();

    // If proxy is given, verify it as well
    let verified_proxy = if let Some(ref proxy_str) = opts.proxy {
        let proxy_url = Url::parse(proxy_str).map_err(|e| NetError::InvalidUrl(e.to_string()))?;
        if proxy_url.scheme() != "http" && proxy_url.scheme() != "https" {
            return Err(NetError::DeniedScheme(proxy_url.scheme().to_string()));
        }
        let proxy_host = proxy_url
            .host_str()
            .ok_or_else(|| NetError::InvalidUrl("proxy missing host".to_string()))?;
        let proxy_port =
            proxy_url
                .port_or_known_default()
                .unwrap_or(if proxy_url.scheme() == "https" {
                    443
                } else {
                    80
                });
        let proxy_addrs = resolve_and_verify_addrs(proxy_host, proxy_port).await?;
        let clean_proxy_host = proxy_host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        Some((clean_proxy_host, proxy_addrs))
    } else {
        None
    };

    let mut redirects = 0;

    loop {
        if cancel.is_cancelled() {
            return Err(NetError::Cancelled);
        }

        if current_url.scheme() != "http" && current_url.scheme() != "https" {
            return Err(NetError::DeniedScheme(current_url.scheme().to_string()));
        }

        let host = current_url
            .host_str()
            .ok_or_else(|| NetError::InvalidUrl("missing host".to_string()))?;
        let port =
            current_url
                .port_or_known_default()
                .unwrap_or(if current_url.scheme() == "https" {
                    443
                } else {
                    80
                });

        let verified_addrs = resolve_and_verify_addrs(host, port).await?;

        let clean_host = host.trim_start_matches('[').trim_end_matches(']');
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .resolve_to_addrs(clean_host, &verified_addrs);

        if let Some(ref proxy_str) = opts.proxy {
            builder = builder.proxy(reqwest::Proxy::all(proxy_str)?);
            if let Some((clean_proxy_host, proxy_addrs)) = &verified_proxy {
                builder = builder.resolve_to_addrs(clean_proxy_host, proxy_addrs);
            }
        } else {
            builder = builder.no_proxy();
        }

        let client = builder.build()?;

        let mut req = client.request(current_method.clone(), current_url.clone());
        req = req.headers(current_headers.clone());
        if let Some(ref body) = current_body {
            req = req.body(body.clone());
        }

        let resp = req.send().await?;
        let status = resp.status();

        if status.is_redirection() {
            if redirects >= MAX_REDIRECTS {
                return Err(NetError::TooManyRedirects);
            }

            let loc_header = resp
                .headers()
                .get(LOCATION)
                .ok_or(NetError::MissingRedirectLocation)?
                .to_str()
                .map_err(|_| NetError::MissingRedirectLocation)?;

            let next_url = current_url
                .join(loc_header)
                .map_err(|e| NetError::InvalidUrl(e.to_string()))?;

            let cross = is_cross_origin(&current_url, &next_url);
            if cross {
                strip_cross_origin_headers(&mut current_headers);
                // 307/308 keep method but never carry body cross-origin
                if status == reqwest::StatusCode::TEMPORARY_REDIRECT
                    || status == reqwest::StatusCode::PERMANENT_REDIRECT
                {
                    current_body = None;
                    current_headers.remove(CONTENT_TYPE);
                    current_headers.remove(CONTENT_LENGTH);
                }
            }

            // 301, 302, 303 downgrade to GET and drop body
            if status == reqwest::StatusCode::MOVED_PERMANENTLY
                || status == reqwest::StatusCode::FOUND
                || status == reqwest::StatusCode::SEE_OTHER
            {
                current_method = Method::GET;
                current_body = None;
                current_headers.remove(CONTENT_TYPE);
                current_headers.remove(CONTENT_LENGTH);
            }

            current_url = next_url;
            redirects += 1;
            continue;
        }

        // Check Content-Length if present
        if let Some(cl_val) = resp.headers().get(CONTENT_LENGTH) {
            if let Ok(cl_str) = cl_val.to_str() {
                if let Ok(cl) = cl_str.parse::<usize>() {
                    if cl > MAX_BODY_BYTES {
                        return Err(NetError::TooLarge);
                    }
                }
            }
        }

        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();

        let status_code = status.as_u16();

        // Stream body with 5 MB cap
        let mut stream = resp.bytes_stream();
        let mut body = Vec::new();

        while let Some(chunk_res) = stream.next().await {
            if cancel.is_cancelled() {
                return Err(NetError::Cancelled);
            }
            let chunk = chunk_res?;
            if body.len() + chunk.len() > MAX_BODY_BYTES {
                return Err(NetError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }

        return Ok(FetchOutcome {
            status: status_code,
            final_url: current_url,
            content_type,
            body,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn test_is_blocked_ip_blocks_private_and_reserved() {
        // IPv4 blocked
        assert!(is_blocked_ip("10.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("10.255.255.255".parse().unwrap()));
        assert!(is_blocked_ip("172.16.0.1".parse().unwrap()));
        assert!(is_blocked_ip("172.31.255.255".parse().unwrap()));
        assert!(is_blocked_ip("192.168.0.1".parse().unwrap()));
        assert!(is_blocked_ip("192.168.255.255".parse().unwrap()));
        assert!(is_blocked_ip("169.254.169.254".parse().unwrap()));
        assert!(is_blocked_ip("100.64.0.1".parse().unwrap()));
        assert!(is_blocked_ip("0.0.0.0".parse().unwrap()));
        assert!(is_blocked_ip("192.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("198.18.0.1".parse().unwrap()));
        assert!(is_blocked_ip("224.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("240.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("255.255.255.255".parse().unwrap()));

        // IPv6 blocked
        assert!(is_blocked_ip("::".parse().unwrap()));
        assert!(is_blocked_ip("fc00::1".parse().unwrap()));
        assert!(is_blocked_ip("fe80::1".parse().unwrap()));
        assert!(is_blocked_ip("ff02::1".parse().unwrap()));

        // IPv4-mapped IPv6 blocked
        assert!(is_blocked_ip("::ffff:10.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("::ffff:169.254.169.254".parse().unwrap()));
        assert!(is_blocked_ip("::ffff:192.168.1.1".parse().unwrap()));
    }

    #[test]
    fn test_is_blocked_ip_allows_loopback_and_public() {
        // Loopback allowed (ADR 0057)
        assert!(!is_blocked_ip("127.0.0.1".parse().unwrap()));
        assert!(!is_blocked_ip("127.255.255.254".parse().unwrap()));
        assert!(!is_blocked_ip("::1".parse().unwrap()));
        assert!(!is_blocked_ip("::ffff:127.0.0.1".parse().unwrap()));
        assert!(!is_blocked_ip("::ffff:7f00:1".parse().unwrap()));

        // Public allowed
        assert!(!is_blocked_ip("8.8.8.8".parse().unwrap()));
        assert!(!is_blocked_ip("1.1.1.1".parse().unwrap()));
        assert!(!is_blocked_ip("172.32.0.1".parse().unwrap()));
        assert!(!is_blocked_ip("2607:f8b0:4005:805::200e".parse().unwrap()));
        assert!(!is_blocked_ip("::ffff:8.8.8.8".parse().unwrap()));
    }

    #[tokio::test]
    async fn test_safe_fetch_denies_schemes() {
        let cancel = CancellationToken::new();
        let opts = FetchOpts::default();

        let res = safe_fetch("file:///etc/passwd", &opts, &cancel).await;
        match res {
            Err(NetError::DeniedScheme(s)) => assert_eq!(s, "file"),
            other => panic!("expected DeniedScheme, got {other:?}"),
        }

        let res = safe_fetch("ftp://example.com/test", &opts, &cancel).await;
        match res {
            Err(NetError::DeniedScheme(s)) => assert_eq!(s, "ftp"),
            other => panic!("expected DeniedScheme, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_safe_fetch_blocks_private_ip() {
        let cancel = CancellationToken::new();
        let opts = FetchOpts::default();

        let res = safe_fetch("http://10.0.0.1/secret", &opts, &cancel).await;
        match res {
            Err(NetError::BlockedAddress(addr)) => assert_eq!(addr, "10.0.0.1"),
            other => panic!("expected BlockedAddress, got {other:?}"),
        }

        let res = safe_fetch("http://169.254.169.254/latest/meta-data", &opts, &cancel).await;
        match res {
            Err(NetError::BlockedAddress(addr)) => assert_eq!(addr, "169.254.169.254"),
            other => panic!("expected BlockedAddress, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_safe_fetch_success_and_cancellation() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/hello"))
            .respond_with(ResponseTemplate::new(200).set_body_string("hello world"))
            .mount(&server)
            .await;

        let cancel = CancellationToken::new();
        let opts = FetchOpts::default();
        let url = format!("{}/hello", server.uri());

        let outcome = safe_fetch(&url, &opts, &cancel).await.unwrap();
        assert_eq!(outcome.status, 200);
        assert_eq!(String::from_utf8(outcome.body).unwrap(), "hello world");

        // Cancelled before execution
        let pre_cancelled = CancellationToken::new();
        pre_cancelled.cancel();
        let err = safe_fetch(&url, &opts, &pre_cancelled).await.unwrap_err();
        match err {
            NetError::Cancelled => {}
            other => panic!("expected Cancelled, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_safe_fetch_redirect_and_cross_origin_header_stripping() {
        let server1 = MockServer::start().await;
        let server2 = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/redirect"))
            .respond_with(
                ResponseTemplate::new(302)
                    .insert_header("Location", format!("{}/dest", server2.uri())),
            )
            .mount(&server1)
            .await;

        // Server2 should NOT receive the Authorization header because it's a cross-origin redirect
        Mock::given(method("GET"))
            .and(path("/dest"))
            .respond_with(ResponseTemplate::new(200).set_body_string("reached destination"))
            .mount(&server2)
            .await;

        let mut headers = HeaderMap::new();
        headers.insert(
            "Authorization",
            HeaderValue::from_static("Bearer secret-token"),
        );
        headers.insert(
            "X-Subscription-Token",
            HeaderValue::from_static("api-key-123"),
        );
        headers.insert("X-Api-Key", HeaderValue::from_static("keen-test-secret"));
        headers.insert("Cookie", HeaderValue::from_static("session=secret-cookie"));
        let opts = FetchOpts {
            method: Method::POST,
            headers,
            body: Some(b"post body".to_vec()),
            proxy: None,
        };

        let cancel = CancellationToken::new();
        let url = format!("{}/redirect", server1.uri());
        let outcome = safe_fetch(&url, &opts, &cancel).await.unwrap();

        assert_eq!(outcome.status, 200);
        assert_eq!(
            outcome.final_url.as_str(),
            &format!("{}/dest", server2.uri())
        );
        assert_eq!(
            String::from_utf8(outcome.body).unwrap(),
            "reached destination"
        );

        // Verify requests received at server2 didn't have Authorization
        let requests = server2.received_requests().await.unwrap();
        assert_eq!(requests.len(), 1);
        let req = &requests[0];
        assert_eq!(req.method, "GET"); // 302 downgraded POST to GET
        assert!(req.headers.get("authorization").is_none());
        assert!(req.headers.get("x-subscription-token").is_none());
        assert!(
            req.headers.get("x-api-key").is_none(),
            "x-api-key leaked across a cross-origin redirect"
        );
        assert!(
            req.headers.get("cookie").is_none(),
            "cookie leaked across a cross-origin redirect"
        );
        assert!(req.body.is_empty()); // Body was dropped
    }

    #[tokio::test]
    async fn test_safe_fetch_redirect_limit() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/loop"))
            .respond_with(ResponseTemplate::new(302).insert_header("Location", "/loop"))
            .mount(&server)
            .await;

        let cancel = CancellationToken::new();
        let opts = FetchOpts::default();
        let url = format!("{}/loop", server.uri());

        let res = safe_fetch(&url, &opts, &cancel).await;
        match res {
            Err(NetError::TooManyRedirects) => {}
            other => panic!("expected TooManyRedirects, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_safe_fetch_proxy_blocks_private_ip() {
        let cancel = CancellationToken::new();
        let opts = FetchOpts {
            proxy: Some("http://10.0.0.1:8080".into()),
            ..Default::default()
        };
        let res = safe_fetch("http://127.0.0.1/test", &opts, &cancel).await;
        match res {
            Err(NetError::BlockedAddress(addr)) => assert_eq!(addr, "10.0.0.1"),
            other => panic!("expected BlockedAddress, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_safe_fetch_max_body_bytes() {
        let server = MockServer::start().await;
        // Body larger than 5 MB
        let big_body = vec![b'a'; MAX_BODY_BYTES + 10];
        Mock::given(method("GET"))
            .and(path("/toolarge"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(big_body))
            .mount(&server)
            .await;

        let cancel = CancellationToken::new();
        let opts = FetchOpts::default();
        let url = format!("{}/toolarge", server.uri());

        let res = safe_fetch(&url, &opts, &cancel).await;
        match res {
            Err(NetError::TooLarge) => {}
            other => panic!("expected TooLarge, got {other:?}"),
        }
    }

    // ---- `FetchOpts::for_codemode_fetch` (the codemode `fetch()` global's builder) ----
    //
    // Pure construction tests: no `MockServer`, because nothing here reaches the
    // network. What they pin is the allow-list and the refused-header set — the two
    // rules the builder owns — plus the two invariants the caller in
    // `-worker/harness/loop/codemode.rs` depends on (`proxy` left unset, `body` left
    // empty for the caller to fill).

    /// Every allow-listed method constructs, and a lowercase spelling is accepted
    /// because HTTP methods are matched case-insensitively by every server.
    #[test]
    fn for_codemode_fetch_accepts_every_allow_listed_method() {
        for name in ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
            let opts = FetchOpts::for_codemode_fetch(Some(name), &[]).expect("allow-listed");
            assert_eq!(opts.method.as_str(), name, "`{name}` constructs");
        }
        let lowercase = FetchOpts::for_codemode_fetch(Some("post"), &[]).expect("case-insensitive");
        assert_eq!(lowercase.method.as_str(), "POST");
    }

    /// A missing method is a GET — the JS wrapper's `{}` default.
    #[test]
    fn for_codemode_fetch_defaults_to_get() {
        let opts = FetchOpts::for_codemode_fetch(None, &[]).expect("None is a GET");
        assert_eq!(opts.method, Method::GET);
    }

    /// A method outside the allow-list is refused, and the refusal NAMES it (plus the
    /// set that would have been accepted, so a script can correct itself).
    #[test]
    fn for_codemode_fetch_refuses_a_method_outside_the_allow_list() {
        let err = FetchOpts::for_codemode_fetch(Some("TRACE"), &[]).expect_err("TRACE refuses");
        assert!(err.contains("TRACE"), "the refusal names the method: {err}");
        assert!(
            err.contains("GET") && err.contains("OPTIONS"),
            "and lists the set: {err}"
        );

        let connect =
            FetchOpts::for_codemode_fetch(Some("CONNECT"), &[]).expect_err("CONNECT refuses");
        assert!(connect.contains("CONNECT"), "{connect}");

        // THE REFUSAL DIRECTION, in LOWER CASE. The accepting direction is already
        // pinned — `for_codemode_fetch_accepts_every_allow_listed_method` proves
        // `'post'` constructs as `POST` — but the refusing direction was pinned only in
        // UPPER case, which left the case-normalisation asymmetry unpinned: a builder
        // that upper-cased before the allow-list check and one that checked first and
        // upper-cased after would differ ONLY here, and only in the direction that
        // matters for safety. `'trace'` must refuse for the same reason `'TRACE'` does.
        for requested in ["trace", "Trace", "tRaCe", "connect", "Connect"] {
            let refusal = FetchOpts::for_codemode_fetch(Some(requested), &[])
                .expect_err(&format!("`{requested}` must refuse, in that spelling"));
            assert!(
                refusal.contains(requested),
                "the refusal for `{requested}` NAMES the spelling the caller used, so a \
                 script can correct itself: {refusal}"
            );
        }
    }

    /// The four refused headers are exactly the four `strip_cross_origin_headers`
    /// removes on a cross-origin redirect — in BOTH spellings, because HTTP header
    /// names are case-insensitive and a JS caller can spell `Authorization`.
    #[test]
    fn for_codemode_fetch_refuses_the_headers_the_funnel_strips_on_redirect() {
        for name in [
            "authorization",
            "cookie",
            "x-api-key",
            "x-subscription-token",
        ] {
            let upper = name.to_uppercase();
            for spelling in [name.to_string(), upper.clone(), capitalize(name)] {
                let headers: Vec<(String, String)> = vec![(spelling.clone(), "value".to_string())];
                let err = FetchOpts::for_codemode_fetch(None, &headers)
                    .expect_err(&format!("`{spelling}` must refuse"));
                assert!(err.contains(&spelling), "the refusal names it: {err}");
            }
        }
    }

    /// A valid pair constructs, with the name and value the caller supplied.
    #[test]
    fn for_codemode_fetch_constructs_a_valid_header_pair() {
        let headers = vec![
            ("content-type".to_string(), "text/html".to_string()),
            ("X-Custom".to_string(), "1".to_string()),
        ];
        let opts = FetchOpts::for_codemode_fetch(Some("POST"), &headers).expect("valid");
        assert_eq!(
            opts.headers
                .get("content-type")
                .and_then(|v| v.to_str().ok()),
            Some("text/html")
        );
        assert_eq!(
            opts.headers.get("x-custom").and_then(|v| v.to_str().ok()),
            Some("1")
        );
    }

    /// The two fields the CALLER owns are left empty, and an unusable header name or
    /// value is a refusal rather than a panic or a silent drop.
    #[test]
    fn for_codemode_fetch_leaves_proxy_and_body_to_the_caller() {
        let opts = FetchOpts::for_codemode_fetch(None, &[]).expect("constructs");
        assert_eq!(opts.proxy, None, "the caller sets the proxy from WebConfig");
        assert_eq!(opts.body, None, "the caller sets the body from the request");

        let bad_name = [("\u{7f}bad".to_string(), "value".to_string())];
        assert!(FetchOpts::for_codemode_fetch(None, &bad_name).is_err());
        let bad_value = [("x-good".to_string(), "has\nnewline".to_string())];
        assert!(FetchOpts::for_codemode_fetch(None, &bad_value).is_err());
        let empty_name = [(String::new(), "value".to_string())];
        assert!(FetchOpts::for_codemode_fetch(None, &empty_name).is_err());
    }

    /// `Authorization` from a lowercase `a` — the third spelling the case-insensitive
    /// comparison has to catch.
    fn capitalize(name: &str) -> String {
        let mut chars = name.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => String::new(),
        }
    }
}
