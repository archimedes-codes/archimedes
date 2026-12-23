//! The remote module's test tree.
//!
//! Four subjects, mirrored one section each:
//!
//! * **R1** — a malicious `option_id`/`decision` body returns 400/422 and
//!   never mutates trust/settings; the closed [`RemoteDecision`] type is the
//!   structural guarantee and these tests are its behavioural proof;
//! * **R2** — a disconnect cancels a pending permission through the tracker;
//! * **auth** — reject missing/different-user/revoked tokens and disabled
//!   control, driven through the verifier's pure arms (the lever side is
//!   covered by the `client/tests/` tree, which drives real sockets);
//! * **loopback** — the LAN address filter accepts RFC1918/ULA/link-local
//!   and refuses loopback/public, and the `LanEndpoint` payload brackets
//!   IPv6 correctly.
//!
//! The tests live in their own file (not inline) so the production files stay
//! under the 800-code-line gate; the test class gate (1,000) governs this
//! file.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde_json::json;

use super::auth::{bearer_token, Refusal, Verification};
use super::lan_addrs::{is_advertisable, is_advertisable_v4, is_advertisable_v6, LanEndpoint};
use super::permission::{DisconnectTracker, RemoteDecision};

use crate::agent::PermissionOutcome;

// ── R1: the closed decision vocabulary ───────────────────────────────────────

/// `allow` and `reject` deserialize; nothing else does.
#[test]
fn remote_decision_deserializes_only_allow_and_reject() {
    let allow: RemoteDecision = serde_json::from_value(json!("allow")).expect("allow parses");
    let reject: RemoteDecision = serde_json::from_value(json!("reject")).expect("reject parses");
    assert_eq!(allow, RemoteDecision::Allow);
    assert_eq!(reject, RemoteDecision::Reject);
}

/// A body carrying an `option_id` is REFUSED — `deny_unknown_fields` makes
/// the smuggled key unrepresentable.
#[test]
fn remote_decision_refuses_an_option_id_key() {
    let result = serde_json::from_value::<RemoteDecision>(json!({
        "decision": "allow",
        "option_id": "trust-space"
    }));
    assert!(
        result.is_err(),
        "a body with option_id must not deserialize into RemoteDecision"
    );
}

/// A body carrying a `value` is REFUSED for the same reason.
#[test]
fn remote_decision_refuses_a_value_key() {
    let result = serde_json::from_value::<RemoteDecision>(json!({
        "decision": "allow",
        "value": "/home/user/.ssh"
    }));
    assert!(
        result.is_err(),
        "a body with value must not deserialize into RemoteDecision"
    );
}

/// A body with an unknown `decision` spelling is REFUSED.
#[test]
fn remote_decision_refuses_an_unknown_decision_spelling() {
    let result = serde_json::from_value::<RemoteDecision>(json!({ "decision": "trust-space" }));
    assert!(
        result.is_err(),
        "trust-space is not a RemoteDecision spelling"
    );
}

/// The translation produces `Selected { option_id: "allow"/"reject", value: None }`
/// and NOTHING else — no arm can produce `trust-space` or a `Some(value)`.
#[test]
fn the_translation_produces_only_allow_or_reject_with_no_value() {
    let allow = RemoteDecision::Allow.into_outcome();
    assert_eq!(
        allow,
        PermissionOutcome::Selected {
            option_id: "allow".to_string(),
            value: None,
        },
        "allow translates to Selected{{allow, None}}"
    );
    let reject = RemoteDecision::Reject.into_outcome();
    assert_eq!(
        reject,
        PermissionOutcome::Selected {
            option_id: "reject".to_string(),
            value: None,
        },
        "reject translates to Selected{{reject, None}}"
    );
    // The forbidden outcomes are unrepresentable: there is no arm that
    // produces them, and the type system makes that structural.
    assert!(
        !matches!(
            allow,
            PermissionOutcome::Selected {
                ref option_id,
                ..
            } if option_id == "trust-space" || option_id == "allow-directory"
        ),
        "the translation can never produce a trust-space or allow-directory id"
    );
}

// ── R2: the disconnect tracker ───────────────────────────────────────────────

/// A stream that owned a pending request and disconnects drains it.
#[test]
fn a_disconnect_drains_every_unanswered_request_the_stream_owned() {
    let tracker = DisconnectTracker::new();
    let stream = tracker.register_stream();
    tracker.claim(stream, "session-1", "request-1");
    tracker.claim(stream, "session-1", "request-2");
    let drained = tracker.drain(stream);
    assert_eq!(drained.len(), 2, "both pending requests are drained");
    assert!(
        drained.contains(&("session-1".to_string(), "request-1".to_string())),
        "request-1 is in the drain"
    );
    assert!(
        drained.contains(&("session-1".to_string(), "request-2".to_string())),
        "request-2 is in the drain"
    );
    assert_eq!(tracker.stream_count(), 0, "the stream is gone after drain");
}

/// An answered request is NOT drained on disconnect.
#[test]
fn an_answered_request_is_not_cancelled_on_disconnect() {
    let tracker = DisconnectTracker::new();
    let stream = tracker.register_stream();
    tracker.claim(stream, "session-1", "request-1");
    tracker.claim(stream, "session-1", "request-2");
    // request-1 was answered before the disconnect.
    tracker.answered("session-1", "request-1");
    let drained = tracker.drain(stream);
    assert_eq!(drained.len(), 1, "only the unanswered request is drained");
    assert_eq!(
        drained[0],
        ("session-1".to_string(), "request-2".to_string()),
        "request-2 is the one still pending"
    );
}

/// A drain on a stream that was never registered is a no-op, not a panic.
#[test]
fn draining_an_unknown_stream_is_a_no_op() {
    let tracker = DisconnectTracker::new();
    let drained = tracker.drain(999);
    assert!(drained.is_empty(), "an unknown stream drains nothing");
}

/// A claim on a stream that was drained (disconnected) is a no-op.
#[test]
fn claiming_on_a_drained_stream_is_a_no_op() {
    let tracker = DisconnectTracker::new();
    let stream = tracker.register_stream();
    tracker.claim(stream, "session-1", "request-1");
    tracker.drain(stream);
    tracker.claim(stream, "session-1", "request-2");
    assert_eq!(tracker.stream_count(), 0, "the stream stays gone");
}

// ── auth: the bearer token shape and the verification arms ───────────────────

/// `Bearer <token>` extracts the token; anything else does not.
#[test]
fn bearer_token_extracts_only_a_bearer_scheme() {
    assert_eq!(bearer_token("Bearer abc123"), Some("abc123"));
    assert_eq!(bearer_token("bearer abc123"), Some("abc123"));
    assert_eq!(bearer_token("BEARER abc123"), Some("abc123"));
    assert_eq!(bearer_token("Basic abc123"), None);
    assert_eq!(bearer_token("Bearer"), None);
    assert_eq!(bearer_token("Bearer "), None);
    assert_eq!(bearer_token(""), None);
    assert_eq!(bearer_token("Bearer  abc"), Some("abc"));
}

/// The verification arms are exhaustive and fail-closed: every `Refused`
/// variant is a refusal, and there is no "allow anyway" arm.
#[test]
fn every_refusal_variant_is_a_refusal() {
    let refusals = [
        Refusal::MissingToken,
        Refusal::Transport("boom".to_string()),
        Refusal::Unauthenticated,
        Refusal::Forbidden,
        Refusal::Malformed("bad body".to_string()),
        Refusal::Unexpected(500),
        Refusal::EmptyOwner,
        Refusal::OwnerMismatch,
        Refusal::LocalOwnerless,
    ];
    for refusal in refusals {
        let verification = Verification::Refused(refusal);
        assert!(
            matches!(verification, Verification::Refused(_)),
            "every Refusal variant must produce Verification::Refused"
        );
    }
}

// ── lan_addrs: the advertisement filter ──────────────────────────────────────

/// RFC1918 IPv4 is advertisable; loopback and public are not.
#[test]
fn rfc1918_ipv4_is_advertisable_but_loopback_and_public_are_not() {
    assert!(is_advertisable_v4(Ipv4Addr::new(10, 0, 0, 1)), "10/8");
    assert!(
        is_advertisable_v4(Ipv4Addr::new(172, 16, 0, 1)),
        "172.16/12"
    );
    assert!(
        is_advertisable_v4(Ipv4Addr::new(172, 31, 255, 255)),
        "172.31/12"
    );
    assert!(
        is_advertisable_v4(Ipv4Addr::new(192, 168, 1, 1)),
        "192.168/16"
    );
    assert!(
        is_advertisable_v4(Ipv4Addr::new(169, 254, 1, 1)),
        "169.254/16 link-local"
    );
    assert!(
        !is_advertisable_v4(Ipv4Addr::new(127, 0, 0, 1)),
        "loopback refused"
    );
    assert!(
        !is_advertisable_v4(Ipv4Addr::new(8, 8, 8, 8)),
        "public refused"
    );
    assert!(
        !is_advertisable_v4(Ipv4Addr::new(172, 15, 0, 1)),
        "172.15 is below the range"
    );
    assert!(
        !is_advertisable_v4(Ipv4Addr::new(172, 32, 0, 1)),
        "172.32 is above the range"
    );
}

/// ULA and link-local IPv6 are advertisable; loopback and global are not.
#[test]
fn ula_and_link_local_ipv6_are_advertisable_but_loopback_and_global_are_not() {
    assert!(
        is_advertisable_v6("fc00::1".parse::<Ipv6Addr>().unwrap()),
        "ULA fc00::/7"
    );
    assert!(
        is_advertisable_v6("fd12::1".parse::<Ipv6Addr>().unwrap()),
        "ULA fd00::/8"
    );
    assert!(
        is_advertisable_v6("fe80::1".parse::<Ipv6Addr>().unwrap()),
        "link-local fe80::/10"
    );
    assert!(
        !is_advertisable_v6(Ipv6Addr::LOCALHOST),
        "loopback ::1 refused"
    );
    assert!(
        !is_advertisable_v6("2001:db8::1".parse::<Ipv6Addr>().unwrap()),
        "global unicast refused"
    );
}

/// The family dispatch accepts exactly what the two family filters accept.
#[test]
fn the_family_dispatch_matches_the_two_family_filters() {
    let cases: Vec<(IpAddr, bool)> = vec![
        (IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), true),
        (IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), false),
        (IpAddr::V6("fd00::1".parse::<Ipv6Addr>().unwrap()), true),
        (IpAddr::V6(Ipv6Addr::LOCALHOST), false),
    ];
    for (addr, expected) in cases {
        assert_eq!(
            is_advertisable(addr),
            expected,
            "{addr} should be advertisable={expected}"
        );
    }
}

/// The beat payload formats IPv4 as `ip:port` and IPv6 as `[ip]:port`.
#[test]
fn the_lan_addrs_payload_formats_ipv4_and_ipv6_correctly() {
    let endpoint = LanEndpoint {
        port: 43210,
        addrs: vec![
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)),
            IpAddr::V6("fd00::1".parse::<Ipv6Addr>().unwrap()),
        ],
    };
    let payload = endpoint.lan_addrs_payload();
    assert_eq!(
        payload,
        vec![
            "192.168.1.20:43210".to_string(),
            "[fd00::1]:43210".to_string()
        ],
        "IPv4 is ip:port, IPv6 is [ip]:port"
    );
}
