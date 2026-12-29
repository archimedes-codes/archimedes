//! Small HTTP transport helpers shared by the streamable-HTTP client.

use std::time::Duration;

/// Build the reqwest client with the transport's idle read bound.
pub(crate) fn build_client(read_timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .read_timeout(read_timeout)
        .build()
        .expect("the reqwest client builds")
}

/// Build an HTTP `Authorization` value, adding `Bearer` exactly once.
pub(crate) fn authorization_value(auth: &Option<String>) -> Option<String> {
    let token = auth.as_deref()?;
    if token.trim().is_empty() {
        return None;
    }
    let has_scheme = token
        .split_whitespace()
        .next()
        .is_some_and(|first| first.eq_ignore_ascii_case("bearer"));
    if has_scheme {
        Some(token.to_string())
    } else {
        Some(format!("Bearer {token}"))
    }
}
