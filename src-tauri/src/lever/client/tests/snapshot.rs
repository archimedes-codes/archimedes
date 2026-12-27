//! Tests for the snapshot client: `POST /v1/sync/snapshots` (creation) and
//! `GET /v1/sync/snapshots/{id}/records` (one bounded keyset page).
//!
//! ⚠ **THESE DRIVE A REAL SOCKET** through `wiremock`, exactly like `http.rs`'s tests —
//! the status taxonomy is the most error-prone artefact in this module, and the
//! distinctions that matter (404 for an unknown/foreign/replaced snapshot, 400 for a
//! bad cursor, 503 for an unsupported deployment) exist only in a real status line plus
//! a real body. No new test dependency: `wiremock` is already a dev-dependency.
//!
//! The wire contract is read from the Lever checkout at `ec0fb01`
//! (`internal/server/handlers_sync_snapshots.go` and `docs/api-v1.md` §§12–13):
//!
//! * creation returns exactly four keys: `snapshot_id`, `base_version`, `record_count`,
//!   `digest`;
//! * each page returns exactly seven keys: the four metadata keys plus `records`,
//!   `next_ordinal` and `has_more`;
//! * each record carries exactly five keys: `ordinal`, `record_id`, `payload`,
//!   `version`, `updated_at`;
//! * the 404 for an unknown, foreign or replaced snapshot is ONE answer for all three —
//!   the store's owner predicate makes "not yours" and "not found" indistinguishable;
//! * `after_ordinal` absent means 0; a non-integer or negative value is a 400 with the
//!   value never echoed.

use url::Url;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::super::http::{
    LeverClient, PATH_SYNC_SNAPSHOTS, PATH_SYNC_SNAPSHOT_RECORDS,
};
use super::super::types::LeverError;
use super::support::{client, error_body, mock, mount, StatusCase};

/// The snapshot id the fixtures use — 32 hex chars, as lever generates.
const SNAPSHOT_ID: &str = "0123456789abcdef0123456789abcdef";

/// A creation response body with the four keys lever sends.
fn create_body() -> serde_json::Value {
    serde_json::json!({
        "snapshot_id": SNAPSHOT_ID,
        "base_version": 7,
        "record_count": 2,
        "digest": "a".repeat(64),
    })
}

/// One page body with the seven keys lever sends.
fn page_body(records: serde_json::Value, next_ordinal: i64, has_more: bool) -> serde_json::Value {
    serde_json::json!({
        "snapshot_id": SNAPSHOT_ID,
        "base_version": 7,
        "record_count": 2,
        "digest": "a".repeat(64),
        "records": records,
        "next_ordinal": next_ordinal,
        "has_more": has_more,
    })
}

/// One record with the five keys lever sends.
fn record_body(ordinal: i64, record_id: &str) -> serde_json::Value {
    serde_json::json!({
        "ordinal": ordinal,
        "record_id": record_id,
        "payload": "c2VhbGVkLWJsb2I=",
        "version": ordinal as i64 + 2,
        "updated_at": "2026-12-14T09:30:00.123456Z",
    })
}

// ── creation: POST /v1/sync/snapshots ────────────────────────────────────────

/// **200** returns the four-key metadata, and the request carries the bearer token and
/// NO body (the owner comes from the credential, never from a payload field).
#[tokio::test]
async fn create_snapshot_answers_200_with_the_four_key_metadata() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_SYNC_SNAPSHOTS)
            .respond_with(ResponseTemplate::new(200).set_body_json(create_body())),
        &server,
    )
    .await;

    let created = client(&server)
        .create_snapshot()
        .await
        .expect("a 200 is a snapshot creation");
    assert_eq!(created.snapshot_id, SNAPSHOT_ID);
    assert_eq!(created.base_version, 7);
    assert_eq!(created.record_count, 2);
    assert_eq!(created.digest, "a".repeat(64));

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0].headers.get("Authorization").is_some(),
        "the snapshot route is authenticated: a bearer token rides it"
    );
    assert!(
        requests[0].body.is_empty(),
        "creation takes no input: the owner comes from the credential and nowhere else"
    );
}

/// **401 · 403 · 500 · 503** — every failure a caller must branch on. There is no 404
/// on creation: the route creates or replaces, it does not read a named resource.
#[tokio::test]
async fn create_snapshot_maps_every_status_in_its_taxonomy() {
    let cases: &[StatusCase] = &[
        (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
        (403, |e| matches!(e, LeverError::Forbidden { .. })),
        (500, |e| matches!(e, LeverError::Internal { .. })),
        (503, |e| matches!(e, LeverError::Unavailable { .. })),
    ];

    for (status, is_expected) in cases {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_SYNC_SNAPSHOTS).respond_with(
                ResponseTemplate::new(*status).set_body_string(error_body("a fixed lever message")),
            ),
            &server,
        )
        .await;

        let error = client(&server)
            .create_snapshot()
            .await
            .expect_err("a failure status is an error");
        assert!(
            is_expected(&error),
            "{status} did not map to the variant the table names"
        );
    }
}

/// **A deployment without the endpoint answers 404** (chi has no registered pattern), and
/// the client must surface that as an explicit refusal rather than an unexpected status —
/// Replace cannot fall back to a live pull when the snapshot API is missing.
#[tokio::test]
async fn create_snapshot_maps_a_missing_endpoint_to_snapshot_unsupported() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_SYNC_SNAPSHOTS).respond_with(
            ResponseTemplate::new(404).set_body_string(error_body("404 page not found")),
        ),
        &server,
    )
    .await;

    let error = client(&server)
        .create_snapshot()
        .await
        .expect_err("a deployment without the snapshot endpoint refuses creation");
    assert!(
        matches!(error, LeverError::SnapshotUnsupported { .. }),
        "a 404 on the creation route means the deployment lacks the endpoint, not that a \
         snapshot is missing — Replace must fail with upgrade guidance, never fall back to a \
         live pull"
    );
}

// ── one page: GET /v1/sync/snapshots/{id}/records ────────────────────────────

/// **200** returns the seven-key page, and `after_ordinal` goes on the wire as a query
/// parameter — absent means 0, and the client always sends the cursor it was given.
#[tokio::test]
async fn snapshot_page_answers_200_with_the_seven_key_page() {
    let server = MockServer::start().await;
    mount(
        Mock::given(method("GET"))
            .and(path(format!(
                "{PATH_SYNC_SNAPSHOT_RECORDS}",
                PATH_SYNC_SNAPSHOT_RECORDS = PATH_SYNC_SNAPSHOT_RECORDS
            )))
            .and(query_param("after_ordinal", "0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(page_body(
                serde_json::json!([record_body(1, "r1"), record_body(2, "r2")]),
                2,
                false,
            ))),
        &server,
    )
    .await;

    let page = client(&server)
        .snapshot_page(SNAPSHOT_ID, 0, 8 * 1024 * 1024)
        .await
        .expect("a 200 is a page");
    assert_eq!(page.snapshot_id, SNAPSHOT_ID);
    assert_eq!(page.base_version, 7);
    assert_eq!(page.record_count, 2);
    assert_eq!(page.digest, "a".repeat(64));
    assert_eq!(page.records.len(), 2);
    assert_eq!(page.records[0].ordinal, 1);
    assert_eq!(page.records[0].record_id, "r1");
    assert_eq!(page.records[0].payload, "c2VhbGVkLWJsb2I=");
    assert_eq!(page.records[0].version, 3);
    assert_eq!(page.records[0].updated_at, "2026-12-14T09:30:00.123456Z");
    assert_eq!(page.next_ordinal, 2);
    assert!(!page.has_more);
}

/// **404** for an unknown, foreign or replaced snapshot is ONE answer for all three. The
/// client maps it to a distinct variant — never to a live pull, never to an empty page.
#[tokio::test]
async fn snapshot_page_maps_404_to_snapshot_not_found() {
    let server = MockServer::start().await;
    mount(
        Mock::given(method("GET"))
            .and(path(format!(
                "/v1/sync/snapshots/{SNAPSHOT_ID}/records"
            )))
            .respond_with(
                ResponseTemplate::new(404)
                    .set_body_string(error_body("the sync snapshot was not found")),
            ),
        &server,
    )
    .await;

    let error = client(&server)
        .snapshot_page(SNAPSHOT_ID, 0, 8 * 1024 * 1024)
        .await
        .expect_err("a 404 is not a page");
    assert!(
        matches!(error, LeverError::SnapshotNotFound { .. }),
        "an unknown, foreign or replaced snapshot is one 404 answer; the client must treat \
         it as incomplete/invalid, never as permission to fall back to a live pull"
    );
}

/// **400** for a non-integer or negative `after_ordinal` — the value is never echoed.
#[tokio::test]
async fn snapshot_page_maps_400_to_bad_request() {
    let server = MockServer::start().await;
    mount(
        Mock::given(method("GET"))
            .and(path(format!(
                "/v1/sync/snapshots/{SNAPSHOT_ID}/records"
            )))
            .respond_with(
                ResponseTemplate::new(400)
                    .set_body_string(error_body("after_ordinal must be a non-negative integer")),
            ),
        &server,
    )
    .await;

    let error = client(&server)
        .snapshot_page(SNAPSHOT_ID, 0, 8 * 1024 * 1024)
        .await
        .expect_err("a 400 is not a page");
    assert!(
        matches!(error, LeverError::BadRequest { .. }),
        "a bad cursor is the caller's own input, refused with 400"
    );
}

/// **401 · 403 · 500 · 503** — the same degrade order as every other authenticated route.
#[tokio::test]
async fn snapshot_page_maps_the_remaining_statuses() {
    let cases: &[StatusCase] = &[
        (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
        (403, |e| matches!(e, LeverError::Forbidden { .. })),
        (500, |e| matches!(e, LeverError::Internal { .. })),
        (503, |e| matches!(e, LeverError::Unavailable { .. })),
    ];

    for (status, is_expected) in cases {
        let server = MockServer::start().await;
        mount(
            Mock::given(method("GET"))
                .and(path(format!(
                    "/v1/sync/snapshots/{SNAPSHOT_ID}/records"
                )))
                .respond_with(ResponseTemplate::new(*status).set_body_string(error_body(
                    "a fixed lever message",
                ))),
            &server,
        )
        .await;

        let error = client(&server)
            .snapshot_page(SNAPSHOT_ID, 0, 8 * 1024 * 1024)
            .await
            .expect_err("a failure status is an error");
        assert!(
            is_expected(&error),
            "{status} did not map to the variant the table names"
        );
    }
}

/// **A deployment without the page endpoint answers 404 on the member path** — chi has no
/// registered pattern, so the route is indistinguishable from an unknown snapshot id at the
/// status line. The client must surface this as `SnapshotUnsupported` on creation (which is
/// where Replace starts) and treat a 404 mid-download as replacement, never as a live pull.
#[tokio::test]
async fn snapshot_page_on_a_deployment_without_the_endpoint_is_not_a_live_pull() {
    let server = MockServer::start().await;
    // No mock mounted at all: wiremock answers 404 for every unmatched request, which is
    // exactly what chi answers for an unregistered pattern.
    let error = client(&server)
        .snapshot_page(SNAPSHOT_ID, 0, 8 * 1024 * 1024)
        .await
        .expect_err("an unmatched route is not a page");
    assert!(
        matches!(
            error,
            LeverError::SnapshotNotFound { .. } | LeverError::Unexpected(404, _)
        ),
        "a 404 from an unmatched route is either the snapshot-not-found variant or an \
         unexpected status carrying the 404 — in BOTH cases it is a refusal, never a live pull"
    );
}

/// The path constant for the member route carries the `{id}` placeholder, and the client
/// substitutes the snapshot id into it. This pin guards the substitution: a client that
/// sent the literal placeholder would 404 against every real deployment.
#[tokio::test]
async fn snapshot_page_substitutes_the_id_into_the_member_path() {
    let server = MockServer::start().await;
    mount(
        Mock::given(method("GET"))
            .and(path(format!(
                "/v1/sync/snapshots/{SNAPSHOT_ID}/records"
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json(page_body(
                serde_json::json!([]),
                0,
                false,
            ))),
        &server,
    )
    .await;

    client(&server)
        .snapshot_page(SNAPSHOT_ID, 0, 8 * 1024 * 1024)
        .await
        .expect("the substituted path matches the mock");

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0].url.path().contains(SNAPSHOT_ID),
        "the snapshot id is substituted into the member path, not sent as a literal \
         `{id}` placeholder"
    );
    assert!(
        !requests[0].url.path().contains("{id}"),
        "the literal placeholder must never reach the wire"
    );
}
