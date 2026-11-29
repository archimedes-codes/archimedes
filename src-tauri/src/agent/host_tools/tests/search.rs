//! The `specstream_search` VERB cases — the behaviour half of ADR 0121's
//! desktop-owned Search provider (the mirror child of `exec/search.rs`).
//!
//! WHY ITS OWN FILE RATHER THAN MORE OF [`verbs`]. Two reasons, the first one a rule
//! and the second a measurement. (1) ADR 0113 gives a split production unit a mirror
//! test child, and this commit ADDS a production child — `exec/search.rs` — so the
//! verb cases that are that file's subject land beside its siblings rather than
//! appended to a file whose own header says it is the board-and-Session verb half.
//! (2) Appending them would take `verbs.rs` from 841 to 1,375 CODE lines, past the
//! test class's hard 1,000 gate (`scripts/check-file-size.sh`, ADR 0112), and the
//! ratchet's own refusal prints "split it by subject" before it prints "record it".
//! The split keeps both files inside the gate and grows no existing file at all.
//!
//! # THE ENVIRONMENT GUARD COMES FIRST, and it is not decoration
//!
//! Every case below that asserts anything about the STORED row takes `env_lock()` and
//! clears `SPECSTREAM_API_KEY` before it opens the `Db`, because the verb resolves
//! **env first, then the row** — the crate's own layering, the `Self { … }` build
//! inside `fulcrum-harness`'s `WebConfig::from_web_settings` (env-first for every
//! credential, unchanged 0.8.0 → the pinned 0.10.0) — so a developer's exported key
//! flips a "no key configured" assertion that is GREEN on CI. That is the failure class
//! ADR 0121 names in as many words, and the crate's defence against it (`clear_web_env`,
//! the test-only sibling of `from_web_settings` in the same crate module) is
//! `#[cfg(test)]` inside the crate and therefore unreachable
//! from `src-tauri`. The two guards in `storage/db/tests/search_providers.rs` and
//! `commands/settings.rs` are the in-tree copies; this is the third, and the verb's own
//! `exec/search.rs` module header states the resolution order this pins.
//!
//! `clear_search_env` clears TWO MORE vars than the key: `HTTPS_PROXY` and
//! `HTTP_PROXY`. The verb resolves those itself (it has no `config_dir` to load
//! `settings.web.proxy` from — see `exec/search.rs`), and a developer with a proxy
//! exported would have a loopback `wiremock` request routed OUT through it, reddening
//! the wire-shape cases on their machine and nowhere else. Same class, same cure.
//!
//! # WHY SOME CASES GO THROUGH [`run`] AND SOME THROUGH `exec::specstream_search_at`
//!
//! `run` is the door a model's call arrives at and it always targets the shipped
//! `const` endpoint, so it is the right door for every case whose subject is the
//! VERDICT (refused? with which sentence?). `specstream_search_at` is the same body
//! with the endpoint as an argument, and it exists for the cases whose subject is the
//! REQUEST BYTES — the clamp, the bearer header, the precedence — which nothing aimed
//! at a public vendor can observe. The `const` stays the only endpoint the shipped
//! binary can reach: `specstream_search` is a two-line wrapper that passes it, and the
//! door is compiled out of it entirely (`#[cfg(test)]`).

use std::sync::Arc;

use serde_json::json;

use super::verbs::text_of;
use crate::agent::host_tools::{exec, run};
use crate::storage::Db;

/// `SPECSTREAM_API_KEY` / proxy restore guard — a copy of the private `RestoreEnv`
/// in `commands/settings.rs` and `storage/db/tests/search_providers.rs` (both are
/// private to their own module, and the restore must happen even when an assertion
/// panics). Caller must hold `crate::test_support::env_lock()`.
struct SearchRestoreEnv(&'static str, Option<std::ffi::OsString>);
impl Drop for SearchRestoreEnv {
    fn drop(&mut self) {
        match self.1.take() {
            // SAFETY: the `ENV_LOCK` is still held at drop time (this guard is
            // declared after the `_lock` guard and outlives it in reverse); no
            // other thread mutates the env concurrently.
            Some(v) => unsafe { std::env::set_var(self.0, v) },
            None => unsafe { std::env::remove_var(self.0) },
        }
    }
}

/// Unset `key` for the rest of the test. Caller must hold `env_lock()`.
fn remove_search_env(key: &'static str) -> SearchRestoreEnv {
    let prev = std::env::var_os(key);
    // SAFETY: `ENV_LOCK` is held by the caller.
    unsafe { std::env::remove_var(key) };
    SearchRestoreEnv(key, prev)
}

/// Set `key` for the rest of the test. Caller must hold `env_lock()`.
fn set_search_env(key: &'static str, value: &str) -> SearchRestoreEnv {
    let prev = std::env::var_os(key);
    // SAFETY: `ENV_LOCK` is held by the caller.
    unsafe { std::env::set_var(key, value) };
    SearchRestoreEnv(key, prev)
}

/// Clear every environment variable `specstream_search` resolves. Held for the
/// whole test by the returned guards (the `clear_web_env` shape, three vars).
fn clear_search_env() -> Vec<SearchRestoreEnv> {
    vec![
        remove_search_env("SPECSTREAM_API_KEY"),
        remove_search_env("HTTPS_PROXY"),
        remove_search_env("HTTP_PROXY"),
    ]
}

/// A `Db` with one Space and no cards — the Search verb touches no board state, so
/// it needs no seeded card and no linked Session (unlike the `mark_done` cases).
async fn search_db(prefix: &str) -> (crate::test_support::ScratchDir, Arc<Db>) {
    let dir = crate::test_support::ScratchDir::in_env_temp(prefix, "db");
    let db = Arc::new(Db::open(&dir.join("db.sqlite")).expect("a temp db opens"));
    (dir, db)
}

/// A `wiremock` server answering `POST /v1/web-search` with `status` + `body`.
///
/// Loopback on purpose: `safe_fetch` EXPLICITLY allows `127.0.0.0/8` and `::1`
/// (ADR 0057 — local dev access is essential for a coding agent) and accepts the
/// `http` scheme, so the hardened fetcher reaches a mock the same way the crate's
/// own provider tests reach theirs (`brave.rs` / `keenable.rs` point a
/// `with_base_url` at `server.uri()`). This is NOT a test that skips the SSRF
/// guard; it is the guard, aimed at an address it is designed to admit.
async fn mock_specstream(status: u16, body: serde_json::Value) -> wiremock::MockServer {
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path("/v1/web-search"))
        .respond_with(wiremock::ResponseTemplate::new(status).set_body_json(body))
        .mount(&server)
        .await;
    server
}

/// The mock's endpoint, at the path the verb posts to.
fn mock_endpoint(server: &wiremock::MockServer) -> String {
    format!("{}/v1/web-search", server.uri())
}

/// A `data.sources` payload with two sources — one carrying `published`, one
/// carrying whitespace-only `published` (the shape the `.filter` guard exists for).
fn two_source_body() -> serde_json::Value {
    json!({
        "data": {
            "request_id": "req_1",
            "query": "rust lifetimes",
            "took_ms": 412,
            "price_usd": 0.005,
            "sources": [
                {
                    "url": "https://example.dev/one",
                    "title": "One",
                    "snippet": "first snippet",
                    "published": "2026-01-02"
                },
                {
                    "url": "https://example.dev/two",
                    "title": "Two",
                    "snippet": "second snippet",
                    "published": "   "
                }
            ]
        }
    })
}

/// (a) No stored row and no env var ⇒ `Invalid`, naming BOTH places a person can
/// put the key.
///
/// `Invalid` and not `Io`: the call was well-formed, the caller is simply not
/// admissible yet, and a model reacts to "go configure this" differently from "the
/// network failed". Both sentences are asserted because a refusal naming only
/// Settings is a dead end for a headless run and one naming only the env var is a
/// dead end for a person in the app.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn specstream_search_without_a_key_refuses_naming_both_places_one_lives() {
    let _lock = crate::test_support::env_lock();
    let _env = clear_search_env();
    let (_dir, db) = search_db("ht-verb-ss-nokey-").await;

    let err = run(
        &db,
        Some("sess-caller"),
        false,
        "specstream_search",
        json!({ "query": "rust lifetimes" }),
    )
    .await
    .expect_err("an unconfigured provider is a refusal, never an empty answer");

    assert!(
        err.contains("Settings"),
        "the refusal names the Settings screen — got {err}"
    );
    assert!(
        err.contains("SPECSTREAM_API_KEY"),
        "and the env var a headless run would set — got {err}"
    );
    assert!(
        !err.contains("network") && !err.contains("HTTP"),
        "and it is a CONFIG refusal, not a network one wearing a config sentence — \
         the two need different fixes and the model reads this verbatim; got {err}"
    );
    assert_no_banned_substrings(&err, "the no-key refusal");
}

/// The `read` / `subagent` ban, applied to a MODEL-FACING SENTENCE rather than to a
/// spec.
///
/// `surface.rs`'s `no_host_tool_spec_names_read_or_subagent` scans spec TEXT, and
/// `verbs.rs`'s forward-move case established that the same ban binds a refusal's
/// sentence, because a tool result reaches the model exactly as a spec does and
/// `worker_e2e`'s `!tools_section.contains("read")` assertion is only meaningful while
/// nothing the model can see contains it. A Search verb is the WORST-shaped one for
/// this rule — the obvious sentences are all "no pages FOUND to be read" — so every
/// sentence it can answer with goes through here. Nothing else in the tree checks these
/// strings, so a rewording that reaches for `ready` / `already` / `thread` would redden
/// only the Windows leg's grep, far from the edit that caused it.
fn assert_no_banned_substrings(text: &str, what: &str) {
    for banned in ["read", "subagent"] {
        assert!(
            !text.contains(banned),
            "{what} contains `{banned}`, which makes worker_e2e's \
             !tools_section.contains(\"{banned}\") assertion pass while proving nothing \
             — rewrite the SENTENCE, not this test (`ready`, `thread`, `already`, \
             `spread` and `reads` all contain the substring). Got: {text}"
        );
    }
}

/// (e) A missing `query` is `Invalid` naming the key, before any key resolution.
///
/// Order matters and is asserted: the parameter check runs FIRST, so a malformed
/// call gets the sentence the model can fix rather than a lecture about a key it
/// may well have configured.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn specstream_search_refuses_a_missing_query_before_it_asks_for_a_key() {
    let _lock = crate::test_support::env_lock();
    let _env = clear_search_env();
    let (_dir, db) = search_db("ht-verb-ss-noquery-").await;

    let err = run(
        &db,
        Some("sess-caller"),
        false,
        "specstream_search",
        json!({}),
    )
    .await
    .expect_err("`query` is required by the spec and by the executor");

    assert!(
        err.contains("query"),
        "the refusal names the KEY so the model can fix it (the `missing` helper's \
         rule, same as the board verbs) — got {err}"
    );
    assert!(
        !err.contains("SPECSTREAM_API_KEY"),
        "and it does NOT blame the key — the call never reached the key check, so a \
         model told to configure a credential it has already configured wastes a \
         turn; got {err}"
    );
    assert_no_banned_substrings(&err, "the missing-`query` refusal");
}

/// (b) A stored key ⇒ the call PROCEEDS: it gets past the key gate and fails
/// further out, at the vendor.
///
/// This case runs against the SHIPPED `const` endpoint on purpose — it is the only
/// case that proves `run` reaches the verb at all and that production's endpoint is
/// the constant. No mock, so no assertion about the response; the assertion is
/// about which gate the call stopped at.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn specstream_search_with_a_stored_key_gets_past_the_key_gate() {
    let _lock = crate::test_support::env_lock();
    let _env = clear_search_env();
    let (_dir, db) = search_db("ht-verb-ss-stored-").await;
    db.set_search_provider_api_key("specstream", "ss_test")
        .expect("store a key");

    let outcome = run(
        &db,
        Some("sess-caller"),
        false,
        "specstream_search",
        json!({ "query": "rust lifetimes" }),
    )
    .await;

    // Either a network/vendor failure (the expected answer with no real key) or —
    // if a machine has a genuine `ss_test`-shaped credential and a live vendor — an
    // `Ok`. What may NOT happen is the config refusal.
    let err = match outcome {
        Ok(result) => {
            assert!(
                !result.is_error || !text_of(&result).contains("no SpecStream API key"),
                "a call with a stored key is never told it has no key; got {:?}",
                text_of(&result)
            );
            return;
        }
        Err(err) => err,
    };
    assert!(
        !err.contains("no SpecStream API key"),
        "the stored row satisfied the key gate, so the failure must be further out \
         (vendor or network) — got {err}"
    );
    assert!(
        !err.contains("is not a host tool"),
        "and the dispatch knows the name — a dropped `match` arm would answer this \
         sentence and every case above would still pass; got {err}"
    );
}

/// (c) `SPECSTREAM_API_KEY` wins over the stored row — the crate's precedence,
/// reproduced at the resolution site and not inside storage.
///
/// The trick that makes this observable OFFLINE and in both directions at once: the
/// stored key carries a newline, which no `HeaderValue` accepts. So whichever
/// credential the request was built from is whichever one the error names — the
/// stored key would fail at header construction, BEFORE the network, and the env
/// key gets that much further. A test that merely asserted "some error" would pass
/// with the precedence inverted; this one cannot.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn specstream_search_prefers_the_environment_key_over_the_stored_row() {
    let _lock = crate::test_support::env_lock();
    let _env = clear_search_env();
    let (_dir, db) = search_db("ht-verb-ss-envwins-").await;
    // Interior control character SURVIVES the store's edge-trim (that is the
    // storage contract: `a b` and `a\nb` are keys, only the edges are trimmed), so
    // the row really does hold a value a header cannot be built from.
    db.set_search_provider_api_key("specstream", "ss\nstored-row")
        .expect("store a header-hostile key");
    let _key = set_search_env("SPECSTREAM_API_KEY", "ss_env_wins");

    let err = run(
        &db,
        Some("sess-caller"),
        false,
        "specstream_search",
        json!({ "query": "rust lifetimes" }),
    )
    .await
    .expect_err("no live vendor is required to prove WHICH key was used");

    assert!(
        !err.contains("authorization header"),
        "the request was built from the ENV key, so it cannot have failed building a \
         header from the STORED one — the precedence inverted itself; got {err}"
    );
    assert!(
        !err.contains("no SpecStream API key"),
        "and a key WAS found; got {err}"
    );
    assert_no_banned_substrings(&err, "the header-construction refusal");
}

/// The mirror of (c): with no env var, the STORED row is what reaches the header.
///
/// Without this case (c) is half-blind — it proves the env key is usable, not that
/// the row is wired to the request at all. Here the row is the only candidate and
/// its newline must surface as the header failure, deterministically and with no
/// network at all.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn specstream_search_builds_the_header_from_the_stored_row_when_env_is_clear() {
    let _lock = crate::test_support::env_lock();
    let _env = clear_search_env();
    let (_dir, db) = search_db("ht-verb-ss-rowused-").await;
    db.set_search_provider_api_key("specstream", "ss\nstored-row")
        .expect("store a header-hostile key");

    let err = run(
        &db,
        Some("sess-caller"),
        false,
        "specstream_search",
        json!({ "query": "rust lifetimes" }),
    )
    .await
    .expect_err("a key a header cannot be built from is a failure, not a silent skip");

    assert!(
        err.contains("authorization header"),
        "the stored row reached the request — the failure is building a header from \
         it; got {err}"
    );
    assert_no_banned_substrings(&err, "the stored-row header refusal");
}

/// (d) `num_results` is CLAMPED to the advertised 1..=20 and never sent as `0`.
///
/// THE MUTATION THIS EXISTS FOR: forwarding the model's number. `0` is not a search
/// with zero results — on a metered API it is an unspecified request, and the spec
/// advertises 1 to 20, so anything outside that is the model reaching past its own
/// documented interface. Both bounds are asserted on the request BODY, which is the
/// only place the clamp exists.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn specstream_search_clamps_num_results_to_the_advertised_range() {
    let _lock = crate::test_support::env_lock();
    let _env = clear_search_env();
    let (_dir, db) = search_db("ht-verb-ss-clamp-").await;
    db.set_search_provider_api_key("specstream", "ss_test")
        .expect("store a key");

    for (sent, expected) in [(0u64, 1u64), (50, 20), (7, 7)] {
        let server = mock_specstream(200, two_source_body()).await;
        // The mock answers 200 with two sources whatever it is sent, so the ONLY
        // way to see the clamp is to ask the mock what arrived.
        let result = exec::specstream_search_at(
            &db,
            &json!({ "query": "rust lifetimes", "num_results": sent }),
            &mock_endpoint(&server),
        )
        .await
        .unwrap_or_else(|e| panic!("num_results {sent} should be accepted: {e}"));
        assert!(!result.is_error, "num_results {sent} is a legal call");

        let requests = server.received_requests().await.expect("recorded");
        let body: serde_json::Value =
            serde_json::from_slice(&requests[0].body).expect("a JSON request body");
        assert_eq!(
            body["num"],
            json!(expected),
            "`num_results: {sent}` must go out as `num: {expected}` — the clamp is \
             the difference between an advertised range and a forwarded typo"
        );
        assert_eq!(
            body["q"],
            json!("rust lifetimes"),
            "and OUR `query` maps to the VENDOR's `q` — a provider that renamed the \
             field is a 400, not a search"
        );
        assert_eq!(
            body["compact"],
            json!(true),
            "`compact: true` is what buys the title/url/snippet-only shape this \
             verb's formatting assumes"
        );
    }
}

/// `num_results` ABSENT sends the default, and a wrong-typed one is refused naming
/// the key — the `opt_str` rule applied to a number.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn specstream_search_defaults_num_results_and_refuses_a_wrong_typed_one() {
    let _lock = crate::test_support::env_lock();
    let _env = clear_search_env();
    let (_dir, db) = search_db("ht-verb-ss-default-").await;
    db.set_search_provider_api_key("specstream", "ss_test")
        .expect("store a key");

    let server = mock_specstream(200, two_source_body()).await;
    exec::specstream_search_at(
        &db,
        &json!({ "query": "rust lifetimes" }),
        &mock_endpoint(&server),
    )
    .await
    .expect("an absent num_results is legal — it is an optional parameter");
    let body: serde_json::Value =
        serde_json::from_slice(&server.received_requests().await.expect("recorded")[0].body)
            .expect("a JSON request body");
    let num = body["num"].as_u64().expect("`num` is an integer");
    assert!(
        (1..=20).contains(&num),
        "an absent `num_results` sends an in-range default, never `0`; got {body}"
    );

    let server = mock_specstream(200, two_source_body()).await;
    let err = exec::specstream_search_at(
        &db,
        &json!({ "query": "rust lifetimes", "num_results": "five" }),
        &mock_endpoint(&server),
    )
    .await
    .expect_err("`num_results: \"five\"` is a value the model meant to send");
    assert!(
        err.to_string().contains("num_results"),
        "and the refusal names the key; got {err}"
    );
    assert!(
        server
            .received_requests()
            .await
            .expect("recorded")
            .is_empty(),
        "and a refused parameter sends NOTHING — a metered call must not happen on \
         the way to saying the call was malformed"
    );
    assert_no_banned_substrings(&err.to_string(), "the wrong-typed-`num_results` refusal");
}

/// The stored key goes out as `Authorization: Bearer <key>`, and nothing else.
///
/// `details` is asserted in the same case because it is the frozen-vocabulary
/// contract: EXACTLY `provider`, `resultCount`, `results`. A fourth key costs four
/// coordinated edits in `src/lib/toolDetailsRegistry.test.ts` plus its
/// `PRODUCER_KEYS.length` pin, and `exec/session.rs`'s "four coordinated edits"
/// comment undercounts that. And NO `responseId`: `web/cache.rs`'s `global_cache()`
/// is a `static OnceLock` in the WORKER, so a minted handle from this process is a
/// `get_search_content` link that can never resolve.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn specstream_search_sends_a_bearer_key_and_answers_the_three_frozen_detail_keys() {
    let _lock = crate::test_support::env_lock();
    let _env = clear_search_env();
    let (_dir, db) = search_db("ht-verb-ss-wire-").await;
    db.set_search_provider_api_key("specstream", "ss_test")
        .expect("store a key");

    let server = mock_specstream(200, two_source_body()).await;
    let result = exec::specstream_search_at(
        &db,
        &json!({ "query": "rust lifetimes", "num_results": 3 }),
        &mock_endpoint(&server),
    )
    .await
    .expect("a 200 with sources is an answer")
    .clone();

    let request = &server.received_requests().await.expect("recorded")[0];
    assert_eq!(
        request
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok()),
        Some("Bearer ss_test"),
        "the vendor's auth scheme is `Authorization: Bearer` — an `x-api-key` copy of \
         `keenable.rs` is a 401 here"
    );
    assert_eq!(
        request
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/json"),
        "and the POST body is JSON"
    );

    assert!(!result.is_error, "two sources is a success");
    let details = result.details.clone().expect("`details` rides the answer");
    let keys: Vec<String> = {
        let mut k: Vec<String> = details
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect();
        k.sort();
        k
    };
    assert_eq!(
        keys,
        vec!["provider", "resultCount", "results"],
        "`details` is EXACTLY the three already-frozen producer keys — a fourth is \
         four edits in toolDetailsRegistry.test.ts plus its length pin, and a \
         `responseId` is a link that can never resolve from this process"
    );
    assert_eq!(
        details["provider"], "specstream",
        "the id the UI badge shows"
    );
    assert_eq!(details["resultCount"], 2);

    let results = details["results"].as_array().expect("an array");
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["title"], "One");
    assert_eq!(results[0]["url"], "https://example.dev/one");
    assert_eq!(results[0]["snippet"], "first snippet");
    assert_eq!(
        results[0]["publishedDate"], "2026-01-02",
        "`published` is renamed `publishedDate` — the key the crate's own search \
         items already use, so the frontend needs no new reader"
    );
    assert!(
        results[1].get("publishedDate").is_none(),
        "a whitespace-only `published` is OMITTED, not shipped as `\"   \"` — the \
         `tavily.rs` / `keenable.rs` `.filter` guard, and an empty string here would \
         render an empty date chip"
    );

    let text = text_of(&result);
    assert!(
        text.contains("[One](https://example.dev/one)"),
        "the crate's own `[title](url)` shape; got {text}"
    );
    assert!(
        text.contains("first snippet"),
        "and the snippet under it; got {text}"
    );
    assert!(
        !text.contains("responseId"),
        "and the text mints no handle this process cannot back; got {text}"
    );
    assert_no_banned_substrings(&text, "the result text");
}

/// Zero results is an ANSWER, not an error — the repo's own rule (`board.rs`: an
/// absent card is `Ok`, because an `is_error` result invites a retry of the same
/// call), and here it is also the expensive rule: a metered call that legitimately
/// found nothing must not be re-spent by a model chasing an error.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn specstream_search_answers_zero_results_rather_than_failing() {
    let _lock = crate::test_support::env_lock();
    let _env = clear_search_env();
    let (_dir, db) = search_db("ht-verb-ss-empty-").await;
    db.set_search_provider_api_key("specstream", "ss_test")
        .expect("store a key");

    let server = mock_specstream(
        200,
        json!({ "data": { "request_id": "r", "query": "q", "took_ms": 9, "price_usd": 0.005, "sources": [] } }),
    )
    .await;
    let result = exec::specstream_search_at(
        &db,
        &json!({ "query": "a query nothing matches" }),
        &mock_endpoint(&server),
    )
    .await
    .expect("an empty result set is an answer");

    assert!(!result.is_error, "zero results is NOT a failed tool result");
    assert_eq!(
        result.details.as_ref().expect("details")["resultCount"],
        0,
        "and it says so in the payload the UI reads"
    );
    let text = text_of(&result);
    assert!(
        text.contains("no results"),
        "the sentence says nothing was found, plainly; got {text}"
    );
    assert!(
        !text.contains("error"),
        "and it does not read as a failure — a model that sees `error` here spends \
         another metered call; got {text}"
    );
    assert_no_banned_substrings(&text, "the zero-results sentence");
}

/// A non-2xx is a readable error NAMING THE STATUS. The vendor documents `402`
/// ("No key: the x402 PaymentRequired answer for this one call") and a `default`
/// error envelope, and both must arrive as a sentence rather than a panic or an
/// empty success.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn specstream_search_names_the_vendor_status_on_a_non_2xx() {
    let _lock = crate::test_support::env_lock();
    let _env = clear_search_env();
    let (_dir, db) = search_db("ht-verb-ss-402-").await;
    db.set_search_provider_api_key("specstream", "ss_test")
        .expect("store a key");

    let server = mock_specstream(
        402,
        json!({ "error": { "code": "payment_required", "message": "no payment method" } }),
    )
    .await;
    let err = exec::specstream_search_at(
        &db,
        &json!({ "query": "rust lifetimes" }),
        &mock_endpoint(&server),
    )
    .await
    .expect_err("402 is a failure, not an empty answer");

    assert!(
        err.to_string().contains("402"),
        "the refusal names the STATUS — a metered provider's 402 and its 401 need \
         different fixes and the model can only relay what it is told; got {err}"
    );
    assert!(
        !err.to_string().contains("no SpecStream API key"),
        "and it is not mistaken for the config refusal; got {err}"
    );
    assert_no_banned_substrings(&err.to_string(), "the vendor-status refusal");
}

/// The metered cost rides the TEXT, because that is the half of the result that
/// reaches a person through the model. It is deliberately NOT a `details` key —
/// a fourth producer key is four coordinated edits in the frozen TS vocabulary, and
/// a cost a user can be told about does not need a renderer.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn specstream_search_reports_what_the_call_cost_in_the_text() {
    let _lock = crate::test_support::env_lock();
    let _env = clear_search_env();
    let (_dir, db) = search_db("ht-verb-ss-cost-").await;
    db.set_search_provider_api_key("specstream", "ss_test")
        .expect("store a key");

    let server = mock_specstream(200, two_source_body()).await;
    let result = exec::specstream_search_at(
        &db,
        &json!({ "query": "rust lifetimes" }),
        &mock_endpoint(&server),
    )
    .await
    .expect("a 200 is an answer");

    let text = text_of(&result);
    assert!(
        text.contains("$0.005"),
        "the vendor's `data.price_usd` is quoted in the text so the model can tell \
         the user what the call cost — this verb is the first Search path in this app \
         that spends money per call; got {text}"
    );
    assert_eq!(
        result
            .details
            .as_ref()
            .expect("details")
            .as_object()
            .expect("an object")
            .len(),
        3,
        "and the cost is NOT a fourth `details` key"
    );
    assert_no_banned_substrings(&text, "the cost sentence");
}

/// The Settings half, on the same door the user sees (the `mark_done` precedent):
/// a verb the model is advertised that Settings cannot see cannot be disabled.
#[tokio::test]
async fn list_tools_advertises_specstream_search_to_settings() {
    let names = crate::commands::settings::list_tools()
        .await
        .expect("the composed tool list builds");
    assert!(
        names.iter().any(|n| n == "specstream_search"),
        "`specstream_search` must be in the Settings list or the user cannot disable \
         a metered verb — got {names:?}"
    );
    // And DISJOINT, which the length check below cannot see on its own: a host spec
    // spelled `web_search` would leave `names.len()` at 19 + 9 and this list carrying
    // one name TWICE, so the checkbox list shows one row whose enabled-state is
    // ambiguous. Dedup length == length is the arm that catches it.
    let mut deduped = names.clone();
    deduped.dedup();
    assert_eq!(
        deduped.len(),
        names.len(),
        "no name appears twice in the Settings list — got {names:?}"
    );
    assert_eq!(
        names.len(),
        crate::agent::harness::tool_specs().len()
            + crate::agent::host_tools::host_tool_specs().len(),
        "and the Settings list is still exactly engine ++ host, each name once"
    );
}
