//! THE TRANSPORT BOUNDARY FOR PAIRING: which deployment base URLs a pairing exchange may
//! be sent to, and the rule that decides it.
//!
//! ⚠ THIS IS A SEPARATE FILE BECAUSE IT IS A SEPARATE SUBJECT, and the subject is not
//! "pairing" — pairing is `claim` plus the credential, and this is the one question asked
//! BEFORE either: is the deployment we are about to hand a one-use code to an encrypted
//! one? ADR 0113's rule is to split on a subject boundary, and `commands/lever.rs` had
//! crossed the 700-code-line seed with this gate inside it. Extracting is the repo's
//! default move over growing a ledger entry, and the gate is the cleanest thing in that
//! file to move: three functions, one caller, and no state.
//!
//! THE RULE IT ENFORCES, and it is `provider_auth::headers::validate_base_url`'s — the
//! insecure-HTTP gate the provider path already uses, mirrored rather than reinvented so
//! the two do not drift into different answers about the same deployment:
//!
//!   * `https` short-circuits before any DNS work;
//!   * plain `http` is allowed ONLY to a LOOPBACK host — ADR 0057's "local dev server
//!     access is essential" ruling, and the exception every wiremock fixture in this repo
//!     depends on (`http://127.0.0.1:<port>`);
//!   * every other scheme, a missing host, or an UNRESOLVABLE host is refused
//!     (fail-closed — the same discipline `provider_headers`' `is_loopback_host` uses: a
//!     host that fails to resolve is NOT loopback).
//!
//! There is NO `allow_insecure_http` hatch here on purpose: the pairing exchange puts a
//! one-use code and a long-lived bearer on the wire, and unlike a provider's read-only
//! API there is no documented "I accept the risk" setting for it.
//!
//! ⚠ AND IT RUNS AT THE CLAIM BOUNDARY, in `super::claim_through_installed_pairer`, and
//! not only inside `HttpPairer`: that is the one place every route to `pairer.claim`
//! passes through, so a stored credential or a second caller cannot bypass it and the code
//! is never claimed against a refused deployment.

use super::LeverPairError;
use url::Url;

/// THE INSECURE-HTTP GATE, and its rule is `provider_auth::headers::validate_base_url`'s
/// (the crate `provider_headers` module, aliased back into `provider_auth` for
/// `agent/session/mod.rs`'s two call sites) MIRRORED rather than called: that gate is
/// `async`, takes the provider config's `allow_insecure_http` escape hatch, and answers
/// `Result<(), String>`, while this one is the pairing family's own and answers this
/// family's own error kind. THE RULE IT MIRRORS:
///
///   * `https` short-circuits before any DNS work;
///   * plain `http` is allowed ONLY to a LOOPBACK host — ADR 0057's "local dev server
///     access is essential" ruling, and the exception every wiremock fixture in this repo
///     depends on (`http://127.0.0.1:<port>`);
///   * every other scheme, a missing host, or an UNRESOLVABLE host is refused
///     (fail-closed — the same discipline `provider_headers`' `is_loopback_host` uses: a
///     host that fails to resolve is NOT loopback).
///
/// There is NO `allow_insecure_http` hatch here on purpose: the pairing exchange puts a
/// one-use code and a long-lived bearer on the wire, and unlike a provider's read-only
/// API there is no documented "I accept the risk" setting for it.
///
/// ⚠ `IpAddr::is_loopback` IS THE ENTIRE LOOPBACK POLICY (ADR 0057) — `127.0.0.0/8` plus
/// `::1` — and IPv4-mapped IPv6 (`::ffff:127.0.0.1`) is unwrapped before the check,
/// exactly as `provider_headers`' `unwrap_mapped` does.
pub(crate) async fn check_pair_base_url(base_url: &str) -> Result<(), LeverPairError> {
    let url = Url::parse(base_url).map_err(|e| LeverPairError::BadUrl(format!("{e}")))?;
    let scheme = url.scheme();
    if scheme == "https" {
        return Ok(());
    }
    if scheme != "http" {
        // Fail-closed: lever speaks http(s) only, and `file:` et al are not deployments.
        return Err(LeverPairError::BadUrl(format!(
            "the base URL uses the `{scheme}` scheme; only http:// and https:// are supported"
        )));
    }
    let Some(host) = url.host_str() else {
        return Err(LeverPairError::InsecureHttp(
            "the base URL uses http:// with no host".into(),
        ));
    };
    if pair_base_url_is_loopback(host).await {
        return Ok(());
    }
    Err(LeverPairError::InsecureHttp(format!(
        "{base_url} — https:// only, or a loopback host for local development"
    )))
}

/// `true` when `host` can only resolve to loopback addresses — the
/// `provider_headers` gate's own discipline: a bare-IP `parse` first, then a lookup, an
/// empty or failing answer is NOT loopback (fail-closed), and IPv4-mapped IPv6 is
/// unwrapped before the check.
async fn pair_base_url_is_loopback(host: &str) -> bool {
    use std::net::IpAddr;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return unwrap_mapped_ip(ip).is_loopback();
    }
    // Port 0: only the addresses matter. An unresolvable name is `false`.
    let Ok(addrs) = tokio::net::lookup_host((host, 0)).await else {
        return false;
    };
    let mut saw = false;
    for sa in addrs {
        saw = true;
        if !unwrap_mapped_ip(sa.ip()).is_loopback() {
            return false;
        }
    }
    saw
}

/// Unwrap an IPv4-mapped IPv6 address, as `provider_headers`' `unwrap_mapped` does.
fn unwrap_mapped_ip(ip: std::net::IpAddr) -> std::net::IpAddr {
    match ip {
        std::net::IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => std::net::IpAddr::V4(v4),
            None => std::net::IpAddr::V6(v6),
        },
        other => other,
    }
}
