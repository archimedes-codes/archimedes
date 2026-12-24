//! Tests for `client/types.rs`: the wire vocabulary, at UNIT level.
//!
//! This child holds the four pins that read a DECLARATION or a pure function
//! rather than a socket: the no-trailing-slash rule over every path constant, the
//! pairing code's shape, the 429 arm whose `Retry-After` is absent, and the
//! base-URL binding at construction. The twenty-eight tests that drive a route
//! through a real `wiremock` socket are in [`super::super::http`], because a status
//! mapping is a property of the CALL and not of the type it answers with.
//!
//! ⚠ [`every_path_constant_has_no_trailing_slash`] reads the constants in
//! `super::http` and asserts on their SPELLINGS. That is a shape question about the
//! route table rather than about any one request, and it is the placement the
//! mirror rule asks for: `storage/db/tests/mod.rs` records the same correction
//! moving `the_task_card_view_wire_keys_are_frozen` into its `rows` child.

//! Tests for `client/types.rs`: the wire vocabulary, at UNIT level.
//!
//! This child holds the four pins that read a DECLARATION or a pure function
//! rather than a socket: the no-trailing-slash rule over every path constant, the
//! pairing code's shape, the 429 arm whose `Retry-After` is absent, and the
//! base-URL binding at construction. The twenty-eight tests that drive a route
//! through a real `wiremock` socket are in [`super::super::http`], because a status
//! mapping is a property of the CALL and not of the type it answers with.
//!
//! ⚠ [`every_path_constant_has_no_trailing_slash`] reads the constants in
//! `super::http` and asserts on their SPELLINGS. That is a shape question about the
//! route table rather than about any one request, and it is the placement the
//! mirror rule asks for: `storage/db/tests/mod.rs` records the same correction
//! moving `the_task_card_view_wire_keys_are_frozen` into its `rows` child.

use url::Url;
use wiremock::{MockServer, ResponseTemplate};

use super::super::http::is_pairing_code_shaped;
use super::super::http::LeverClient;
use super::super::http::{
    join, PATH_CONTROL_BEAT, PATH_CONTROL_COMMANDS, PATH_CONTROL_RECENT_COMMANDS,
    PATH_CONTROL_RELEASE, PATH_CONTROL_STREAM, PATH_CONTROL_TARGETS, PATH_DEVICES_CURRENT,
    PATH_NOTIFICATIONS, PATH_PAIRING_CLAIM, PATH_SETTINGS, PATH_SYNC_MANIFEST, PATH_SYNC_RECORDS,
    PATH_SYNC_VAULT, PATH_SYNC_VAULT_KEY,
};
use super::super::types::{LeverError, PAIRING_CODE_LEN};
use super::support::{error_body, mock, mount, CODE, TOKEN};

/// ⚠ **NO PATH CONSTANT ENDS IN A SLASH.**
///
/// `routes.go:141-212` measured what the trailing form costs, and it is not a 404:
/// `POST /v1/notifications/` matches no registered pattern, so `routeScopes` has no key
/// for it and `RequireDeviceToken` answers **503 `{"error":"route scope is not
/// declared"}` TO A VALID CREDENTIAL** — which reads as a broken deployment rather than
/// as a client bug. Every path is asserted here because a trailing slash introduced
/// later is invisible in review.
#[test]
fn every_path_constant_has_no_trailing_slash() {
    let paths = [
        PATH_PAIRING_CLAIM,
        PATH_DEVICES_CURRENT,
        PATH_SETTINGS,
        PATH_SYNC_RECORDS,
        PATH_SYNC_MANIFEST,
        PATH_SYNC_VAULT,
        PATH_SYNC_VAULT_KEY,
        PATH_NOTIFICATIONS,
        PATH_CONTROL_BEAT,
        PATH_CONTROL_RELEASE,
        PATH_CONTROL_TARGETS,
        PATH_CONTROL_STREAM,
        PATH_CONTROL_COMMANDS,
        PATH_CONTROL_RECENT_COMMANDS,
    ];
    assert_eq!(
        paths.len(),
        14,
        "fourteen routes: eight sync/settings routes plus six control-plane routes"
    );
    for route in paths {
        assert!(
            !route.ends_with('/'),
            "{route} ends in a slash: lever's router answers 503 to the nested form, \
             not 404, so this reads as a broken deployment"
        );
        assert!(route.starts_with("/v1/"), "{route} is not under /v1");
        assert!(!route.contains("//"), "{route} carries an empty segment");
    }
}

/// A well-shaped code passes, and every near miss fails BEFORE a request is spent.
///
/// The budget is the reason: it is a plain token bucket with a real cost to spending, so
/// a typo must not be able to consume one.
#[test]
fn a_pairing_code_is_fifty_four_characters_and_nothing_else_passes() {
    assert_eq!(PAIRING_CODE_LEN, 54, "11 prefix + 43 unpadded base64url");
    assert_eq!(CODE.len(), PAIRING_CODE_LEN);
    assert!(is_pairing_code_shaped(CODE), "{} is well shaped", CODE);

    let cases = [
        "",
        "lever_pair_",
        // 44 characters: the spelling lever's own docs repeat, padding included.
        "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_______X",
        // 42 characters: one short.
        "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ______",
        // The standard alphabet, which `RawURLEncoding` never emits.
        "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ+_-___",
        // Padding, which the encoder strips.
        "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ______=",
        // The wrong prefix: a DEVICE token, not a pairing code.
        "lever_dev_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_______",
        // A leading or trailing space survives a copy-paste and is not the code.
        " lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_______",
        "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_______ ",
    ];
    for bad in cases {
        assert!(
            !is_pairing_code_shaped(bad),
            "{bad:?} is {} characters and must not pass a shape check",
            bad.chars().count()
        );
    }
}

/// A 429 with NO `Retry-After` is a legal answer, not a parse failure: lever omits the
/// header for a zero or an over-cap delay rather than promising a retry it has not
/// allowed (`respond.go:133-145`, `api-v1.md:168-169`).
///
/// It sits in the types child and not in [`super::super::http`]'s claim group because the arm
/// it pins is a VARIANT of [`LeverError`] — `retry_after()` answering `None` — and not
/// a mapping the client performed. No request is spent to read it.
#[tokio::test]
async fn a_429_without_retry_after_is_still_rate_limited() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_PAIRING_CLAIM).respond_with(
            ResponseTemplate::new(429).set_body_string(error_body("too many claim attempts")),
        ),
        &server,
    )
    .await;

    let error = LeverClient::claim_pairing_code(&Url::parse(&server.uri()).unwrap(), CODE)
        .await
        .expect_err("a 429 is an error");
    assert!(matches!(
        error,
        LeverError::RateLimited {
            retry_after: None,
            ..
        }
    ));
    assert!(error.retryable(), "a budget refusal is worth retrying");
}

/// The base URL is a parameter of CONSTRUCTION, so a caller cannot point one host's
/// token at another host by accident — and a trailing slash on the base is trimmed by
/// `join`, which is the one place a caller can still get the no-slash rule wrong
/// without editing this file.
#[test]
fn a_client_is_bound_to_the_base_url_it_was_constructed_with() {
    let client = LeverClient::new(
        Url::parse("https://lever.example.test/lever/").unwrap(),
        TOKEN.to_string(),
    );
    assert_eq!(
        client.base_url().as_str(),
        "https://lever.example.test/lever/",
        "the caller's own spelling is preserved"
    );
    assert_eq!(
        join(client.base_url(), PATH_SETTINGS).as_str(),
        "https://lever.example.test/lever/v1/settings"
    );
    assert_eq!(
        join(client.base_url(), PATH_NOTIFICATIONS).as_str(),
        "https://lever.example.test/lever/v1/notifications"
    );
}
