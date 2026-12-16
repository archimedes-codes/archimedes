//! The `client` test tree's SHARED FIXTURES — one child per production sibling,
//! mirroring `storage/db/tests/`'s rule that the fixture child is the one that
//! mirrors nothing.
//!
//! It holds the seven things several children read: the two wire constants and the
//! device token, the `HeaderValue` builder, the client constructor, the error-body
//! builder, the mock builder and the mount helper. A child that drives a route
//! reads its fixtures from here, so `super::support::*` is the import every child
//! writes. Nothing here is production code; the shape check a child pins lives
//! beside its one caller, in `client/http.rs`.

use reqwest::header::HeaderValue;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockBuilder, MockServer};

use super::super::http::LeverClient;
use super::super::types::LeverError;

// ── the shared fixtures ───────────────────────────────────────────────────────

/// A device token, long enough to look like `lever_dev_` + 43 characters.
pub(super) const TOKEN: &str = "lever_dev_test-device-token-not-a-real-credential-00";

/// A well-shaped pairing code: `lever_pair_` plus 43 unpadded URL-safe base64
/// characters, 54 in total.
///
/// 43 and NOT 44 — `ceil(32 * 8 / 6)`, and the 44th character is the padding
/// `RawURLEncoding` strips. See [`PAIRING_CODE_BODY_LEN`].
pub(super) const CODE: &str = "lever_pair_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_______";

/// One row of a status-taxonomy table: the status to answer, and the predicate saying
/// whether the error that arrived is the variant the card's table names.
///
/// A type alias because `fn(&LeverError) -> bool` inside a tuple is over clippy's
/// complexity threshold — and the alias is also what makes the tables read as tables:
/// every case below is one row of one of lever's status taxonomies.
pub(super) type StatusCase = (u16, fn(&LeverError) -> bool);

/// The claim's table carries `Retry-After` beside the status, because 429 is the one
/// arm on that route whose failure carries a header a caller needs.
pub(super) type ClaimCase = (u16, fn(&LeverError) -> bool, Option<u64>);

/// A `HeaderValue`, built rather than parsed: `parse` on a bare string literal has no
/// type to infer, and this comparison is about the wire spelling and not about parsing.
pub(super) fn header_value(value: &str) -> HeaderValue {
    value
        .parse()
        .expect("a header value is a valid header value")
}

/// A client pointed at `server`, carrying [`TOKEN`].
pub(super) fn client(server: &MockServer) -> LeverClient {
    LeverClient::new(
        Url::parse(&server.uri()).expect("a wiremock URI is a valid URL"),
        TOKEN.to_string(),
    )
}

/// `{"error":"…"}`, the one shape every lever failure carries.
pub(super) fn error_body(message: &str) -> String {
    format!(r#"{{"error":"{message}"}}"#)
}

/// A method+path mock. The path matcher is EXACT, so a trailing slash in a path constant
/// would leave this unmatched and the request would fail as a wiremock 404 rather than
/// reaching the assertion — which is the second pin on the no-trailing-slash rule,
/// behind `every_path_constant_has_no_trailing_slash`.
pub(super) fn mock(_server: &MockServer, verb: &str, route: &str) -> MockBuilder {
    Mock::given(method(verb)).and(path(route))
}

/// Mount one mock. A helper rather than `.mount(&server).await` at every call site, so
/// the mock's own construction reads as the assertion it is.
pub(super) async fn mount(mock: Mock, server: &MockServer) {
    mock.mount(server).await;
}
