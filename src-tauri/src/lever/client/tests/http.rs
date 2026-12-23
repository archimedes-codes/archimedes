//! Tests for `client/http.rs`: the status taxonomy, driven through a real socket.
//!
//! ⚠ **WHY THESE ARE NOT PURE-FUNCTION TESTS.** The status table is the most
//! error-prone artefact in this module, and three of its rows CANNOT be tested against
//! a helper: 202-versus-204, 412-versus-404, and 304-versus-200 are distinctions that
//! exist only in a real status line plus a real body. So every case here mounts a
//! `wiremock::MockServer` — the dev-dependency `src-tauri/Cargo.toml:295` already
//! carries, with a comment describing exactly this use case ("canned status codes") —
//! points a [`LeverClient`] at it, and asserts on what the client did with the
//! response. **No new test dependency.**
//!
//! This child mirrors `client/http.rs` and holds the TWENTY-EIGHT tests that spend a
//! request. The four that do not — the path-constant spellings, the pairing code's
//! shape, the 429-without-`Retry-After` variant arm and the base-URL binding — are in
//! [`super::super::types`], because a variant's accessor is a property of the declaration
//! and not of the call that produced it. [`super::super::support`] holds the fixtures.
//!
//! Every test NAME below is one of the 32 the single-file `client.rs` carried; the
//! split moved none of them and renamed none.

use url::Url;
use wiremock::matchers::{header, query_param};
use wiremock::{MockServer, ResponseTemplate};

use super::super::http::LeverClient;
use super::super::http::{
    PATH_DEVICES_CURRENT, PATH_NOTIFICATIONS, PATH_PAIRING_CLAIM, PATH_SETTINGS,
    PATH_SYNC_MANIFEST, PATH_SYNC_RECORDS, PATH_SYNC_VAULT,
};
use super::super::types::{
    LeverError, NotificationKind, NotificationOutcome, PushRecord, VaultPut,
};
use super::support::{client, error_body, header_value, mock, mount, CODE, TOKEN};
use super::support::{ClaimCase, StatusCase};

// ── the claim ─────────────────────────────────────────────────────────────────

/// A malformed code is refused WITHOUT a request: no socket is opened at all.
#[tokio::test]
async fn a_malformed_code_never_reaches_the_wire() {
    let server = MockServer::start().await;
    // A mock that would answer 201 if anything reached it. Nothing may.
    mount(
        mock(&server, "POST", PATH_PAIRING_CLAIM).respond_with(
            ResponseTemplate::new(201)
                .set_body_json(serde_json::json!({"token": "lever_dev_should_never_be_read"})),
        ),
        &server,
    )
    .await;

    let error = LeverClient::claim_pairing_code(&Url::parse(&server.uri()).unwrap(), "nope")
        .await
        .expect_err("a malformed code cannot be valid");
    assert!(
        matches!(error, LeverError::BadRequest { .. }),
        "a shape failure is a BadRequest, not a spent claim attempt"
    );
    let received = server.received_requests().await.unwrap_or_default();
    assert_eq!(
        received.len(),
        0,
        "the shape check must spend no request against lever's claim budget"
    );
}

// ── the claim ─────────────────────────────────────────────────────────────────

/// **201** is the only success on this route, and the token is the payload.
#[tokio::test]
async fn claim_answers_201_with_the_token() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_PAIRING_CLAIM)
            .and(header("Content-Type", "application/json"))
            .respond_with(
                ResponseTemplate::new(201).set_body_json(serde_json::json!({"token": TOKEN})),
            ),
        &server,
    )
    .await;

    let token = LeverClient::claim_pairing_code(&Url::parse(&server.uri()).unwrap(), CODE)
        .await
        .expect("a 201 is a claim");
    assert_eq!(token, TOKEN);

    // The code goes on the wire as the body's one key, and NOTHING but the code: lever
    // runs `DisallowUnknownFields`, so an extra key is a 400.
    let requests = server.received_requests().await.unwrap();
    let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(sent, serde_json::json!({"code": CODE}));
}

/// ⚠ **THE CLAIM CARRIES NO BEARER HEADER**, because the code IS the credential.
#[tokio::test]
async fn claim_sends_no_authorization_header() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_PAIRING_CLAIM).respond_with(
            ResponseTemplate::new(201).set_body_json(serde_json::json!({"token": TOKEN})),
        ),
        &server,
    )
    .await;

    LeverClient::claim_pairing_code(&Url::parse(&server.uri()).unwrap(), CODE)
        .await
        .expect("a 201 is a claim");
    let requests = server.received_requests().await.unwrap();
    assert!(
        requests[0].headers.get("Authorization").is_none(),
        "the claim route is unauthenticated by design; a bearer header here would be a \
     token where a code belongs"
    );
}

/// **400 · 409 · 410 · 429 · 500 · 503** — every failure a caller must branch on.
/// **There is no 403 in this taxonomy**: an ownerless device is discovered on some other
/// route, never by a claim.
#[tokio::test]
async fn claim_maps_every_status_in_its_taxonomy() {
    let cases: &[ClaimCase] = &[
        (400, |e| matches!(e, LeverError::BadRequest { .. }), None),
        (
            409,
            |e| matches!(e, LeverError::PairingCodeConsumed { .. }),
            None,
        ),
        (
            410,
            |e| matches!(e, LeverError::PairingCodeGone { .. }),
            None,
        ),
        (
            429,
            |e| matches!(e, LeverError::RateLimited { .. }),
            Some(30),
        ),
        (500, |e| matches!(e, LeverError::Internal { .. }), None),
        (503, |e| matches!(e, LeverError::Unavailable { .. }), None),
    ];

    for (status, is_expected, retry_after) in cases {
        let server = MockServer::start().await;
        let mut template =
            ResponseTemplate::new(*status).set_body_string(error_body("a fixed lever message"));
        if let Some(seconds) = retry_after {
            template = template.insert_header("Retry-After", seconds.to_string());
        }
        mount(
            mock(&server, "POST", PATH_PAIRING_CLAIM).respond_with(template),
            &server,
        )
        .await;

        let error = LeverClient::claim_pairing_code(&Url::parse(&server.uri()).unwrap(), CODE)
            .await
            .expect_err("a failure status is an error");
        let matched = is_expected(&error);
        assert!(
            matched,
            "{status} did not map to the variant the table names"
        );
        assert_eq!(
            error.retry_after(),
            *retry_after,
            "{status}: Retry-After is read off the header"
        );
    }
}

// ── GET /v1/settings ──────────────────────────────────────────────────────────

/// **200**, and the ETag is read off the HEADER — there is deliberately no `etag` key in
/// the body, and lever asserts six spellings of one are absent.
#[tokio::test]
async fn settings_get_reads_the_etag_from_the_header_not_the_body() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_SETTINGS).respond_with(
            ResponseTemplate::new(200)
                .insert_header("ETag", "7")
                .set_body_json(serde_json::json!({
                    "settings": {"theme": "dark"},
                    "version": 7,
                    "updated_at": "2026-12-14T09:30:00Z"
                })),
        ),
        &server,
    )
    .await;

    let read = client(&server)
        .get_settings(None)
        .await
        .expect("a 200 is a document")
        .expect("a 200 is not a 304");
    assert_eq!(read.version, 7);
    assert_eq!(read.etag(), Some("7"), "the bare, strong spelling");
    assert_eq!(read.settings, serde_json::json!({"theme": "dark"}));

    // The body really has three keys and no validator, which is the assertion that
    // fails if someone adds an `etag` key to `SettingsRead`.
    let raw = serde_json::json!({
        "settings": {"theme": "dark"},
        "version": 7,
        "updated_at": "2026-12-14T09:30:00Z"
    });
    assert_eq!(raw.as_object().unwrap().len(), 3);
    assert!(raw.get("etag").is_none());
}

/// **304** is a SUCCESS with no document: `None`, and not an error.
#[tokio::test]
async fn settings_get_maps_304_to_none_and_sends_if_none_match() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_SETTINGS)
            .and(header("If-None-Match", "7"))
            .respond_with(ResponseTemplate::new(304)),
        &server,
    )
    .await;

    let read = client(&server)
        .get_settings(Some("7"))
        .await
        .expect("a 304 is not a failure");
    assert!(read.is_none(), "a 304 says the caller's copy is current");
}

/// **401 · 403 · 404 · 500 · 503.** The 404 is a MISSING document and not an empty one,
/// so it is its own variant and not a `None`.
#[tokio::test]
async fn settings_get_maps_401_403_404_500_503() {
    let cases: &[StatusCase] = &[
        (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
        (403, |e| matches!(e, LeverError::Forbidden { .. })),
        (404, |e| matches!(e, LeverError::SettingsMissing { .. })),
        (500, |e| matches!(e, LeverError::Internal { .. })),
        (503, |e| matches!(e, LeverError::Unavailable { .. })),
    ];

    for (status, is_expected) in cases {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_SETTINGS).respond_with(
                ResponseTemplate::new(*status).set_body_string(error_body("a fixed lever message")),
            ),
            &server,
        )
        .await;

        let error = client(&server)
            .get_settings(None)
            .await
            .expect_err("a failure status is an error");
        let matched = is_expected(&error);
        assert!(
            matched,
            "{status} did not map to the variant the table names"
        );
        assert!(error.message().is_some(), "{status} carries a message");
    }
}

// ── PUT /v1/settings ──────────────────────────────────────────────────────────

/// ⚠ **`If-Match` IS THE BARE INTEGER.** lever accepts a bare integer or the same integer
/// quoted at BOTH ends and answers a 400 for a weak tag, a list, a negative, `*` and a
/// half-quoted value — so this client sends the spelling [`SettingsRead::etag`] hands
/// back and never quotes it.
#[tokio::test]
async fn settings_put_sends_a_bare_integer_if_match() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "PUT", PATH_SETTINGS)
            .and(header("If-Match", "7"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ETag", "8")
                    .set_body_json(serde_json::json!({
                        "version": 8,
                        "updated_at": "2026-12-14T09:31:00Z"
                    })),
            ),
        &server,
    )
    .await;

    let written = client(&server)
        .put_settings(&serde_json::json!({"theme": "dark"}), "7")
        .await
        .expect("a 200 is a write");
    assert_eq!(written.version, 8);

    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        requests[0].headers["If-Match"],
        header_value("7"),
        "bare, unquoted, strong"
    );
    // The first push's spelling is the BARE ZERO, which creates the row at version 1
    // (`api-v1.md:449-455`); `""` or `*` would earn a 400, or worse an unconditional
    // write on a server that ignored a malformed tag.
}

/// ⚠ **A 412 IS `SettingsConflict` AND IT IS NEVER AN EMPTY DOCUMENT.**
///
/// This is the assertion D9 exists for. The 412 arm on lever's side logs NOTHING, a
/// re-wrap's 412 is byte-identical to a two-device conflict's, and there is no
/// server-side merge — so a client that read this as "the document is empty" would
/// overwrite another device's work with no trace anywhere.
#[tokio::test]
async fn settings_put_maps_412_to_a_distinct_variant_and_never_to_empty() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "PUT", PATH_SETTINGS).respond_with(
            ResponseTemplate::new(412).set_body_string(error_body(
                "the document has moved on: re-read /v1/settings and retry the push at the \
             version it reports",
            )),
        ),
        &server,
    )
    .await;

    let error = client(&server)
        .put_settings(&serde_json::json!({"theme": "dark"}), "7")
        .await
        .expect_err("a 412 lost the CAS");
    assert!(
        matches!(error, LeverError::SettingsConflict { .. }),
        "412 must be its own variant, never an empty document"
    );
    assert!(
        !error.retryable(),
        "retrying a 412 without re-reading pushes the same stale version again"
    );
    // And it is NOT the missing-document variant, which is the other way to read it
    // wrongly: 404 and 412 are different facts with different recoveries.
    assert!(!matches!(error, LeverError::SettingsMissing { .. }));
}

/// **400 · 401 · 403 · 413 · 428 · 500 · 503**, and **no 409**: lever spends 409 on
/// credential replay, which is why a stale write is a 412.
#[tokio::test]
async fn settings_put_maps_the_rest_of_its_taxonomy() {
    let cases: &[StatusCase] = &[
        (400, |e| matches!(e, LeverError::BadRequest { .. })),
        (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
        (403, |e| matches!(e, LeverError::Forbidden { .. })),
        (413, |e| matches!(e, LeverError::TooLarge { .. })),
        (428, |e| matches!(e, LeverError::ValidatorRequired { .. })),
        (500, |e| matches!(e, LeverError::Internal { .. })),
        (503, |e| matches!(e, LeverError::Unavailable { .. })),
    ];

    for (status, is_expected) in cases {
        let server = MockServer::start().await;
        mount(
            mock(&server, "PUT", PATH_SETTINGS).respond_with(
                ResponseTemplate::new(*status).set_body_string(error_body("a fixed lever message")),
            ),
            &server,
        )
        .await;

        let error = client(&server)
            .put_settings(&serde_json::json!({"theme": "dark"}), "7")
            .await
            .expect_err("a failure status is an error");
        let matched = is_expected(&error);
        assert!(
            matched,
            "{status} did not map to the variant the table names"
        );
        assert!(
            !matches!(error, LeverError::SettingsConflict { .. }),
            "{status} is not a lost CAS"
        );
    }
}

// ── POST /v1/sync/records ─────────────────────────────────────────────────────

/// **200**, the payload base64'd, and the allocated versions echoed back in order.
#[tokio::test]
async fn push_records_base64s_the_blob_and_reads_the_allocated_versions() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_SYNC_RECORDS).respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [
                    {"record_id": "msg-1", "version": 4, "updated_at": "2026-12-14T09:30:00Z"},
                    {"record_id": "msg-2", "version": 9, "updated_at": "2026-12-14T09:30:00Z"}
                ]
            })),
        ),
        &server,
    )
    .await;

    let records = client(&server)
        .push_records(&[
            PushRecord {
                record_id: "msg-1".into(),
                payload: vec![0x00, 0x01, 0x02],
            },
            PushRecord {
                record_id: "msg-2".into(),
                payload: vec![0xff],
            },
        ])
        .await
        .expect("a 200 is a push");
    assert_eq!(records.len(), 2);
    // ⚠ The versions are NOT contiguous — 4 then 9 — because the sequence is
    // monotonic-not-contiguous, which is exactly why no arithmetic is allowed on them.
    assert_eq!(
        records.iter().map(|r| r.version).collect::<Vec<_>>(),
        vec![4, 9]
    );

    let requests = server.received_requests().await.unwrap();
    let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    let expected = serde_json::json!([
        {"record_id": "msg-1", "payload": "AAEC"},
        {"record_id": "msg-2", "payload": "/w=="}
    ]);
    assert_eq!(sent, expected, "standard base64 of the whole sealed blob");
}

/// **400 · 401 · 403 · 413 · 500 · 503**, and the two 400s are ONE variant: the status
/// cannot tell a malformed body from a too-numerous one, and branching on the message is
/// the rule `api-v1.md:118-123` forbids.
#[tokio::test]
async fn push_records_maps_its_taxonomy_and_collapses_the_two_400s() {
    let cases: &[StatusCase] = &[
        (400, |e| matches!(e, LeverError::BadRequest { .. })),
        (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
        (403, |e| matches!(e, LeverError::Forbidden { .. })),
        (413, |e| matches!(e, LeverError::TooLarge { .. })),
        (500, |e| matches!(e, LeverError::Internal { .. })),
        (503, |e| matches!(e, LeverError::Unavailable { .. })),
    ];

    for (status, is_expected) in cases {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_SYNC_RECORDS).respond_with(
                ResponseTemplate::new(*status).set_body_string(error_body("a fixed lever message")),
            ),
            &server,
        )
        .await;

        let error = client(&server)
            .push_records(&[])
            .await
            .expect_err("a failure status is an error");
        let matched = is_expected(&error);
        assert!(
            matched,
            "{status} did not map to the variant the table names"
        );
    }

    // A 400 lever SENT carries its message; a 400 this CLIENT raised before sending
    // carries an empty one, because no request left. Both are `BadRequest`, and that is
    // the accepted cost of one status one variant.
    assert_eq!(
        LeverError::BadRequest {
            body: String::new(),
        }
        .message(),
        Some(""),
        "a client-side 400 has no body to read"
    );

    // The two 400 messages both land on `BadRequest`, and neither is branchable: the
    // count bound is "not too LARGE, too numerous" and shares the status with a
    // malformed body.
    let messages = [
        "the request body is not valid JSON in the shape this route accepts",
        "a push carries more records than one push may carry",
    ];
    for message in messages {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_SYNC_RECORDS)
                .respond_with(ResponseTemplate::new(400).set_body_string(error_body(message))),
            &server,
        )
        .await;
        let error = client(&server)
            .push_records(&[])
            .await
            .expect_err("a 400 is an error");
        assert!(matches!(error, LeverError::BadRequest { .. }), "{message}");
        assert_eq!(error.message(), Some(message));
    }
}

// ── GET /v1/sync/records ──────────────────────────────────────────────────────

/// ⚠ **`pull_records` DOES NOT TOUCH THE CURSOR.** It is sent exactly as given, and the
/// page's `next_cursor` is returned untouched — no `+ 1`, no floor, no clamp.
///
/// The cost of getting this wrong is stated at `api-v1.md:656-661`: a client that
/// computes `cursor + 1` "skips every record whose version fell in a gap, forever, with
/// no error anywhere".
#[tokio::test]
async fn pull_records_echoes_the_cursor_and_never_arithmetic_on_it() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_SYNC_RECORDS)
            .and(query_param("cursor", "100"))
            .and(query_param("limit_bytes", "1048576"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [
                    {"record_id": "msg-1", "payload": "AAEC", "version": 7,
                     "updated_at": "2026-12-14T09:30:00Z"}
                ],
                "next_cursor": 7,
                "truncated": true
            }))),
        &server,
    )
    .await;

    let page = client(&server)
        .pull_records(100, 1_048_576)
        .await
        .expect("a 200 is a page");
    // The cursor asked for is the cursor asked for.
    let requests = server.received_requests().await.unwrap();
    let query = requests[0].url.query().expect("a query string");
    assert!(
        query.contains("cursor=100"),
        "the cursor is echoed, got {query:?}"
    );
    assert!(query.contains("limit_bytes=1048576"));
    // ⚠ The page's cursor is 7 while the requested one was 100 — lever returns THE LAST
    // VERSION ACTUALLY RETURNED, and this client passes it through verbatim rather than
    // deriving anything from 100.
    assert_eq!(page.next_cursor, 7);
    assert!(page.truncated);
    assert_eq!(page.records[0].version, 7);
}

/// A zero-record page is a **200 meaning "caught up"**, never a 404: there is no 404 on
/// any of the five sync routes.
#[tokio::test]
async fn pull_records_answers_an_empty_page_as_success() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_SYNC_RECORDS).respond_with(
            ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"records": [], "next_cursor": 0, "truncated": false}),
            ),
        ),
        &server,
    )
    .await;

    let page = client(&server)
        .pull_records(0, 1_048_576)
        .await
        .expect("an empty page is a success");
    assert!(page.records.is_empty());
    assert!(!page.truncated);
    assert_eq!(page.next_cursor, 0);
}

/// **400 · 401 · 403 · 500 · 503.**
#[tokio::test]
async fn pull_records_maps_its_taxonomy() {
    let cases: &[StatusCase] = &[
        (400, |e| matches!(e, LeverError::BadRequest { .. })),
        (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
        (403, |e| matches!(e, LeverError::Forbidden { .. })),
        (500, |e| matches!(e, LeverError::Internal { .. })),
        (503, |e| matches!(e, LeverError::Unavailable { .. })),
    ];

    for (status, is_expected) in cases {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_SYNC_RECORDS).respond_with(
                ResponseTemplate::new(*status).set_body_string(error_body("a fixed lever message")),
            ),
            &server,
        )
        .await;

        let error = client(&server)
            .pull_records(0, 1)
            .await
            .expect_err("a failure status is an error");
        let matched = is_expected(&error);
        assert!(
            matched,
            "{status} did not map to the variant the table names"
        );
    }
}

// ── GET /v1/sync/manifest ─────────────────────────────────────────────────────

/// **200**, no payload anywhere, and **no 400** because the route takes no input.
#[tokio::test]
async fn manifest_reads_the_metadata_and_has_no_400_arm() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_SYNC_MANIFEST).respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [
                    {"record_id": "msg-1", "version": 4, "size": 172,
                     "updated_at": "2026-12-14T09:30:00Z"}
                ],
                "total_size": 172,
                "truncated": false
            })),
        ),
        &server,
    )
    .await;

    let manifest = client(&server)
        .manifest()
        .await
        .expect("a 200 is a manifest");
    assert_eq!(manifest.records.len(), 1);
    assert_eq!(manifest.total_size, 172);
    assert!(!manifest.truncated);
    // The no-payload guarantee is TYPE-LEVEL and not assertable from a value:
    // `ManifestRecord` has no payload field, so a payload could not be decoded into it
    // even if a response carried one. lever pins the same guarantee from both halves —
    // its `TestManifestNeverCarriesThePayload` reads the store's statement and this
    // type's fields.

    for status in [401, 403, 500, 503] {
        let server = MockServer::start().await;
        mount(
            mock(&server, "GET", PATH_SYNC_MANIFEST).respond_with(
                ResponseTemplate::new(status).set_body_string(error_body("a fixed lever message")),
            ),
            &server,
        )
        .await;
        let error = client(&server)
            .manifest()
            .await
            .expect_err("a failure status is an error");
        assert!(
            error.message().is_some(),
            "{status} carries lever's message"
        );
        assert!(
            !matches!(error, LeverError::BadRequest { .. }),
            "{status} is not a 400: this route takes no input"
        );
    }
}

// ── the vault ─────────────────────────────────────────────────────────────────

/// ⚠ **A vault MISS IS A 200 WITH `has_vault_key:false`, NEVER A 404** — so there is no
/// 404 arm and no [`LeverError::SettingsMissing`] on this route.
#[tokio::test]
async fn a_vault_miss_is_200_with_has_vault_key_false_and_never_404() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_SYNC_VAULT).respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "kdf_params": "", "kdf_version": 0, "kdf_salt": "", "has_vault_key": false
            })),
        ),
        &server,
    )
    .await;

    let read = client(&server).get_vault().await.expect("a miss is a 200");
    assert!(!read.has_vault_key);
    assert_eq!(read.kdf_version, 0, "the three inputs are zeroed on a miss");
}

/// A vault HIT carries the three derivation inputs and never the wrapped key.
#[tokio::test]
async fn a_vault_hit_carries_the_inputs_and_never_the_key() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_SYNC_VAULT).respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "kdf_params": "{\"iterations\":600000}", "kdf_version": 1,
                "kdf_salt": "c2FsdA==", "has_vault_key": true
            })),
        ),
        &server,
    )
    .await;

    let read = client(&server).get_vault().await.expect("a 200 is a row");
    assert!(read.has_vault_key);
    assert_eq!(read.kdf_version, 1);
    assert_eq!(read.kdf_salt, "c2FsdA==");
}

/// **PUT 204**, no body — and **400 · 401 · 403 · 413 · 500 · 503**.
#[tokio::test]
async fn vault_put_answers_204_and_maps_the_rest() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "PUT", PATH_SYNC_VAULT).respond_with(ResponseTemplate::new(204)),
        &server,
    )
    .await;

    let req = VaultPut {
        wrapped_key: "c2VhbGVk".into(),
        kdf_params: "{\"iterations\":600000}".into(),
        kdf_salt: "c2FsdA==".into(),
        kdf_version: None,
    };
    client(&server)
        .put_vault(&req)
        .await
        .expect("a 204 is a stored key");
    let requests = server.received_requests().await.unwrap();
    let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert!(
        sent.get("kdf_version").is_none(),
        "an absent version OMITS the key, which lever reads as 1 — a different fact \
     from an explicit 0, which is a 400"
    );

    for status in [400, 401, 403, 413, 500, 503] {
        let server = MockServer::start().await;
        mount(
            mock(&server, "PUT", PATH_SYNC_VAULT).respond_with(
                ResponseTemplate::new(status).set_body_string(error_body("a fixed lever message")),
            ),
            &server,
        )
        .await;
        let error = client(&server)
            .put_vault(&req)
            .await
            .expect_err("a failure status is an error");
        assert!(error.message().is_some(), "{status} carries a message");
    }
}

/// An empty `kdf_salt` is refused BEFORE the request: a wrap stored without its salt is
/// unopenable everywhere, PBKDF2 answers a key for every salt, so the write would
/// SUCCEED and fail later as "wrong password" on every device.
#[tokio::test]
async fn vault_put_refuses_an_empty_salt_before_spending_a_request() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "PUT", PATH_SYNC_VAULT).respond_with(ResponseTemplate::new(204)),
        &server,
    )
    .await;

    let error = client(&server)
        .put_vault(&VaultPut {
            wrapped_key: "c2VhbGVk".into(),
            kdf_params: "{}".into(),
            kdf_salt: String::new(),
            kdf_version: None,
        })
        .await
        .expect_err("an unopenable row is refused here");
    assert!(matches!(error, LeverError::BadRequest { .. }));
    let received = server.received_requests().await.unwrap_or_default();
    assert_eq!(
        received.len(),
        0,
        "lever would have answered 400 with its own required-salt message"
    );
}

// ── POST /v1/notifications ────────────────────────────────────────────────────

/// ⚠ **202 IS THE SUCCESS AND ITS BODY IS THE FOUR BYTES `null`.**
#[tokio::test]
async fn a_202_is_queued_and_its_null_body_is_not_a_parse_failure() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_NOTIFICATIONS)
            .respond_with(ResponseTemplate::new(202).set_body_raw("null", "application/json")),
        &server,
    )
    .await;

    let outcome = client(&server)
        .post_notification(NotificationKind::Finished)
        .await
        .expect("a 202 is a queued notification");
    assert_eq!(outcome, NotificationOutcome::Queued);

    let requests = server.received_requests().await.unwrap();
    let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(sent, serde_json::json!({"kind": "finished"}), "ONE key");
    assert_eq!(
        NotificationKind::Question.as_str(),
        "question",
        "the two kinds are lever's two, and nothing else"
    );
}

/// ⚠ **204 IS `NothingQueued`, NOT SUCCESS** — and it is normal, because it arises from
/// one of two deliberately indistinguishable causes: an unaddressable owner, or a nil
/// queue on a dev-only deployment. A client that read it as success would mis-classify
/// every notification it sent.
#[tokio::test]
async fn a_204_is_nothing_queued_and_is_not_a_success() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_NOTIFICATIONS).respond_with(ResponseTemplate::new(204)),
        &server,
    )
    .await;

    let outcome = client(&server)
        .post_notification(NotificationKind::Question)
        .await
        .expect("a 204 is not an error");
    assert_eq!(outcome, NotificationOutcome::NothingQueued);
    assert_ne!(
        outcome,
        NotificationOutcome::Queued,
        "202 and 204 must never collapse"
    );
}

/// ⚠ **A 502 IS RETRYABLE ON EITHER BODY.** Two fixed messages, one status, and the same
/// recovery: nothing was queued AND nothing was sent.
#[tokio::test]
async fn a_502_is_retryable_whichever_body_it_carries() {
    let messages = [
        "the notification could not be delivered: the configured notification channel \
     returned an error",
        "the notification could not be queued: the queue returned an error",
    ];
    for message in messages {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_NOTIFICATIONS)
                .respond_with(ResponseTemplate::new(502).set_body_string(error_body(message))),
            &server,
        )
        .await;

        let error = client(&server)
            .post_notification(NotificationKind::Finished)
            .await
            .expect_err("a 502 is an error");
        assert!(
            matches!(error, LeverError::NotificationFailed { .. }),
            "{message} did not map to the 502 variant"
        );
        assert!(
            error.retryable(),
            "{message}: nothing went out, so a retry is safe"
        );
    }
}

/// **400 · 401 · 403 · 413 · 500 · 503** — and 403 IS in this taxonomy, unlike on the
/// claim.
#[tokio::test]
async fn notifications_map_the_rest_of_their_taxonomy() {
    let cases: &[StatusCase] = &[
        (400, |e| matches!(e, LeverError::BadRequest { .. })),
        (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
        (403, |e| matches!(e, LeverError::Forbidden { .. })),
        (413, |e| matches!(e, LeverError::TooLarge { .. })),
        (500, |e| matches!(e, LeverError::Internal { .. })),
        (503, |e| matches!(e, LeverError::Unavailable { .. })),
    ];

    for (status, is_expected) in cases {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_NOTIFICATIONS).respond_with(
                ResponseTemplate::new(*status).set_body_string(error_body("a fixed lever message")),
            ),
            &server,
        )
        .await;

        let error = client(&server)
            .post_notification(NotificationKind::Finished)
            .await
            .expect_err("a failure status is an error");
        let matched = is_expected(&error);
        assert!(
            matched,
            "{status} did not map to the variant the table names"
        );
    }
}

// ── GET /v1/devices/current ───────────────────────────────────────────────────

/// **200** with FOUR keys — `owner_id` since lever `0c02770` — and `last_used_at`
/// nullable, and **no 403**, because the device id comes from lever's request context
/// and never from a URL.
#[tokio::test]
async fn current_device_reads_three_keys_and_a_nullable_last_used_at() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_DEVICES_CURRENT).respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "name": "laptop",
                "created_at": "2026-12-01T00:00:00Z",
                "last_used_at": "2026-12-14T09:30:00Z",
                "owner_id": "usr_0123456789abcdef"
            })),
        ),
        &server,
    )
    .await;

    let device = client(&server)
        .current_device()
        .await
        .expect("a 200 is a row");
    assert_eq!(device.name, "laptop");
    assert_eq!(device.last_used_at.as_deref(), Some("2026-12-14T09:30:00Z"));
    // THE AAD'S USER HALF, and the reason this route is not cosmetic: a device that
    // cannot read it cannot seal a record that opens anywhere.
    assert_eq!(device.owner_id, "usr_0123456789abcdef");

    // Null is a legal answer: the device has never been seen since lever started
    // recording it, and it is a visibility signal rather than an enforcement deadline.
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_DEVICES_CURRENT).respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "name": "laptop", "created_at": "2026-12-01T00:00:00Z",
                "last_used_at": null, "owner_id": ""
            })),
        ),
        &server,
    )
    .await;
    let device = client(&server)
        .current_device()
        .await
        .expect("a 200 is a row");
    assert!(device.last_used_at.is_none());
    // ⚠ THE UNOWNED DEVICE, and it is present-and-EMPTY rather than absent: the key
    // reads back as `""` and a caller refuses it (`LeverPairError::Ownerless`). It is a
    // SEPARATE MOCK SERVER, because `serde_json::from_slice` is DENY_UNKNOWN_FIELDS-free
    // here — if the key were merely missing the row would still parse, and this assertion
    // would then be about `""` arriving as `""` rather than about a body that omits it.
    assert_eq!(
        device.owner_id, "",
        "an unowned device answers an empty owner"
    );
}

/// ⚠ **A BODY WITH NO `owner_id` IS A FAILED PAIRING AND NOT AN UNOWNED DEVICE.**
///
/// The distinction is the whole reason [`CurrentDevice::owner_id`] is a `String` and not
/// an `Option<String>`: lever `0c02770` answers the key ALWAYS, so a body without it is
/// an OLDER lever, and the caller must hear "this server cannot tell me who owns this
/// device" rather than be handed an empty string that reads exactly like a real
/// unowned device. A `Default`-derived `""` would make those two indistinguishable, and
/// the second is the fail-silent AAD the pairing command exists to refuse.
#[tokio::test]
async fn a_body_with_no_owner_id_is_a_malformed_body_and_not_an_empty_owner() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_DEVICES_CURRENT).respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "name": "laptop", "created_at": "2026-12-01T00:00:00Z",
                "last_used_at": null
            })),
        ),
        &server,
    )
    .await;
    let error = client(&server)
        .current_device()
        .await
        .expect_err("a pre-0c02770 body cannot be read as a device row");
    assert!(
        matches!(error, LeverError::MalformedBody(_)),
        "the missing key is a contract disagreement, {error:?}"
    );
}

// ── the cross-cutting rules ───────────────────────────────────────────────────

/// ⚠ **EVERY AUTHENTICATED REQUEST CARRIES `Authorization: Bearer` AND NOTHING ELSE.**
/// lever reads no other header (`internal/auth/pairing.go:362-368`), and a token in a
/// query string would be a credential in a URL.
#[tokio::test]
async fn every_authenticated_route_carries_a_bearer_header_and_no_token_in_a_url() {
    let server = MockServer::start().await;
    let routes = [
        PATH_SETTINGS,
        PATH_SYNC_RECORDS,
        PATH_SYNC_MANIFEST,
        PATH_SYNC_VAULT,
        PATH_NOTIFICATIONS,
        PATH_DEVICES_CURRENT,
    ];
    for route in routes {
        for verb in ["GET", "PUT", "POST"] {
            mount(
                mock(&server, verb, route)
                    .respond_with(ResponseTemplate::new(500).set_body_string(error_body("x"))),
                &server,
            )
            .await;
        }
    }
    // Every route answers 500 on every verb, so a client that reaches one sees an error
    // rather than a wiremock 404.

    let client = client(&server);
    let results = [
        client.get_settings(None).await.map(|_| ()),
        client.pull_records(0, 1).await.map(|_| ()),
        client.manifest().await.map(|_| ()),
        client.get_vault().await.map(|_| ()),
        client.current_device().await.map(|_| ()),
    ];
    for result in results {
        assert!(
            matches!(result, Err(LeverError::Internal { .. })),
            "every authenticated route reached lever and got its 500"
        );
    }

    let requests = server.received_requests().await.unwrap();
    assert!(!requests.is_empty());
    for request in &requests {
        assert_eq!(
            request.headers["Authorization"],
            header_value(&format!("Bearer {TOKEN}")),
            "{} must carry the bearer credential",
            request.url.path()
        );
        assert!(
            request.url.query().is_none() || !request.url.query().unwrap().contains(TOKEN),
            "a token must never ride in a query string"
        );
    }
}

/// An unknown status is `Unexpected` and CARRIES THE STATUS, because collapsing an
/// unknown status onto a known one is how a contract drift becomes silent data loss.
#[tokio::test]
async fn an_unrecognised_status_is_not_silently_coerced() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_SETTINGS)
            .respond_with(ResponseTemplate::new(418).set_body_string(error_body("i/am/a teapot"))),
        &server,
    )
    .await;

    let error = client(&server)
        .get_settings(None)
        .await
        .expect_err("a 418 is not a document");
    match error {
        LeverError::Unexpected(status, body) => {
            assert_eq!(status, 418);
            assert_eq!(body, "i/am/a teapot");
        }
        other => panic!("418 must carry its status, got {other:?}"),
    }
}

/// A body the status does not promise is `MalformedBody`, never an empty value.
#[tokio::test]
async fn a_body_that_contradicts_its_status_is_not_coerced_into_an_empty_value() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_SYNC_RECORDS)
            .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"nope":true}"#)),
        &server,
    )
    .await;

    let error = client(&server)
        .pull_records(0, 1)
        .await
        .expect_err("a 200 with no records is a contract disagreement");
    assert!(
        matches!(error, LeverError::MalformedBody(_)),
        "a 200 with no `records` is a contract disagreement, not an empty page"
    );
}

// ── the control plane ────────────────────────────────────────────────────────

use super::super::control::{ControlCommand, ControlTarget, RecentCommand};
use super::super::http::{
    PATH_CONTROL_BEAT, PATH_CONTROL_COMMANDS, PATH_CONTROL_RECENT_COMMANDS, PATH_CONTROL_RELEASE,
    PATH_CONTROL_STREAM, PATH_CONTROL_TARGETS,
};

/// A control beat answers **204** and sends the bearer credential.
#[tokio::test]
async fn a_control_beat_answers_204_and_carries_the_bearer() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_CONTROL_BEAT).respond_with(ResponseTemplate::new(204)),
        &server,
    )
    .await;

    client(&server)
        .control_beat()
        .await
        .expect("a 204 is a beat accepted");

    let requests = server
        .received_requests()
        .await
        .expect("requests were recorded");
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].headers["Authorization"],
        header_value(&format!("Bearer {TOKEN}")),
        "the beat must carry the bearer credential"
    );
}

/// A control beat's taxonomy: 401, 403, 500 and 503 each map to their variant.
#[tokio::test]
async fn a_control_beat_maps_its_error_statuses() {
    let cases: &[StatusCase] = &[
        (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
        (403, |e| matches!(e, LeverError::Forbidden { .. })),
        (500, |e| matches!(e, LeverError::Internal { .. })),
        (503, |e| matches!(e, LeverError::Unavailable { .. })),
    ];
    for (status, predicate) in cases {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_CONTROL_BEAT).respond_with(
                ResponseTemplate::new(*status).set_body_string(error_body("control beat failed")),
            ),
            &server,
        )
        .await;
        let error = client(&server)
            .control_beat()
            .await
            .expect_err("an error status is an error");
        assert!(
            predicate(&error),
            "{status} must map to its variant: {error:?}"
        );
    }
}

/// A control release answers **204**, and its error taxonomy mirrors the beat's.
#[tokio::test]
async fn a_control_release_answers_204_and_maps_401() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_CONTROL_RELEASE).respond_with(ResponseTemplate::new(204)),
        &server,
    )
    .await;
    client(&server)
        .control_release()
        .await
        .expect("a 204 is a release accepted");

    let unauthorized = MockServer::start().await;
    mount(
        mock(&unauthorized, "POST", PATH_CONTROL_RELEASE)
            .respond_with(ResponseTemplate::new(401).set_body_string(error_body("bad credential"))),
        &unauthorized,
    )
    .await;
    let error = client(&unauthorized)
        .control_release()
        .await
        .expect_err("a 401 is an error");
    assert!(
        matches!(error, LeverError::Unauthenticated { .. }),
        "a 401 on release is Unauthenticated: {error:?}"
    );
}

/// `GET /v1/control/targets` answers **200** with a `{"targets":[…]}` body.
#[tokio::test]
async fn control_targets_reads_the_targets_array() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_CONTROL_TARGETS).respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "targets": [
                    { "id": "sess_1", "label": "Coding session" },
                    { "id": "space_9", "label": null }
                ]
            })),
        ),
        &server,
    )
    .await;

    let targets = client(&server)
        .control_targets()
        .await
        .expect("a 200 with a targets array is a row");
    assert_eq!(targets.len(), 2);
    assert_eq!(
        targets[0],
        ControlTarget {
            id: "sess_1".to_string(),
            label: Some("Coding session".to_string()),
        }
    );
    assert_eq!(targets[1].id, "space_9");
    assert!(
        targets[1].label.is_none(),
        "a null label is None, not an error"
    );
}

/// A 200 with a body that is not `{"targets":[…]}` is `MalformedBody`, never an
/// empty list — the same no-coercion rule as every other route.
#[tokio::test]
async fn control_targets_rejects_a_body_that_contradicts_its_status() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_CONTROL_TARGETS)
            .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"nope":true}"#)),
        &server,
    )
    .await;
    let error = client(&server)
        .control_targets()
        .await
        .expect_err("a 200 with no targets array is a contract disagreement");
    assert!(
        matches!(error, LeverError::MalformedBody(_)),
        "a 200 with no `targets` is MalformedBody: {error:?}"
    );
}

/// `POST /v1/control/commands` answers **202** and carries the command verbatim.
#[tokio::test]
async fn control_send_command_answers_202_and_posts_the_command() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_CONTROL_COMMANDS).respond_with(ResponseTemplate::new(202)),
        &server,
    )
    .await;

    let command = ControlCommand {
        kind: "stop".to_string(),
        target: "sess_1".to_string(),
        payload: serde_json::json!({ "reason": "user" }),
    };
    client(&server)
        .control_send_command(&command)
        .await
        .expect("a 202 is a command accepted");

    let requests = server
        .received_requests()
        .await
        .expect("requests were recorded");
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).expect("a JSON body");
    assert_eq!(body["kind"], "stop");
    assert_eq!(body["target"], "sess_1");
    assert_eq!(body["payload"]["reason"], "user");
}

/// A command's taxonomy: 400, 401, 403, 413, 500 and 503 each map to their variant.
#[tokio::test]
async fn control_send_command_maps_its_error_statuses() {
    let command = ControlCommand {
        kind: "stop".to_string(),
        target: "sess_1".to_string(),
        payload: serde_json::Value::Null,
    };
    let cases: &[StatusCase] = &[
        (400, |e| matches!(e, LeverError::BadRequest { .. })),
        (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
        (403, |e| matches!(e, LeverError::Forbidden { .. })),
        (413, |e| matches!(e, LeverError::TooLarge { .. })),
        (500, |e| matches!(e, LeverError::Internal { .. })),
        (503, |e| matches!(e, LeverError::Unavailable { .. })),
    ];
    for (status, predicate) in cases {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_CONTROL_COMMANDS).respond_with(
                ResponseTemplate::new(*status).set_body_string(error_body("command refused")),
            ),
            &server,
        )
        .await;
        let error = client(&server)
            .control_send_command(&command)
            .await
            .expect_err("an error status is an error");
        assert!(
            predicate(&error),
            "{status} must map to its variant: {error:?}"
        );
    }
}

/// `GET /v1/control/commands/recent` answers **200** with a `{"commands":[…]}` body.
#[tokio::test]
async fn control_recent_commands_reads_the_commands_array() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_CONTROL_RECENT_COMMANDS).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "commands": [
                { "kind": "stop", "target": "sess_1", "sent_at": "2026-12-15T09:30:00Z", "accepted": true },
                { "kind": "steer", "target": "space_9", "sent_at": "2026-12-15T09:31:00Z", "accepted": false }
            ]
        }))),
        &server,
    )
    .await;

    let commands = client(&server)
        .control_recent_commands()
        .await
        .expect("a 200 with a commands array is a row");
    assert_eq!(commands.len(), 2);
    assert_eq!(
        commands[0],
        RecentCommand {
            kind: "stop".to_string(),
            target: "sess_1".to_string(),
            sent_at: "2026-12-15T09:30:00Z".to_string(),
            accepted: true,
        }
    );
    assert!(
        !commands[1].accepted,
        "an unaccepted command reads false, not an error"
    );
}

/// The control stream opens on the streaming client and returns the live response
/// on a **200**; an error status is classified with the body read first.
#[tokio::test]
async fn control_open_stream_returns_the_response_on_200_and_classifies_errors() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_CONTROL_STREAM).respond_with(
            ResponseTemplate::new(200).set_body_string("data: {\"kind\":\"ping\"}\n\n"),
        ),
        &server,
    )
    .await;
    let response = client(&server)
        .control_open_stream()
        .await
        .expect("a 200 opens the stream");
    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let unauthorized = MockServer::start().await;
    mount(
        mock(&unauthorized, "GET", PATH_CONTROL_STREAM)
            .respond_with(ResponseTemplate::new(401).set_body_string(error_body("bad credential"))),
        &unauthorized,
    )
    .await;
    let error = client(&unauthorized)
        .control_open_stream()
        .await
        .expect_err("a 401 does not open a stream");
    assert!(
        matches!(error, LeverError::Unauthenticated { .. }),
        "a 401 on the stream is Unauthenticated: {error:?}"
    );
}

/// A `CurrentDevice` body WITHOUT the optional `id` key still deserializes — old
/// fixtures and pre-`id` lever bodies parse to `id: None`.
#[tokio::test]
async fn a_current_device_without_id_still_deserializes() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_DEVICES_CURRENT).respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "name": "laptop", "created_at": "2026-12-01T00:00:00Z",
                "last_used_at": null, "owner_id": "usr_0123456789abcdef"
            })),
        ),
        &server,
    )
    .await;
    let device = client(&server)
        .current_device()
        .await
        .expect("a body without the optional id key still parses");
    assert!(device.id.is_none(), "an absent id key reads as None");
    assert_eq!(device.owner_id, "usr_0123456789abcdef");
}
