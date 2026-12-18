//! The CURSOR: the pull loop, and the rule that `next_cursor` is ECHOED and never
//! computed.
//!
//! `next_cursor` is stored exactly as received and re-sent exactly as stored, with no
//! `+ 1`, no clamp, no floor and no `max` — `WHERE version > $cursor` is correct across
//! gaps by construction and a client's arithmetic is not (`docs/api-v1.md:656-661`). Lever
//! shipped a live bug where a caught-up poll answered `next_cursor: 0`; the fix is a floor
//! in its store (`store_sync.go`'s `nextCursor = afterVersion`, `4fe8eb0`), and a client
//! that honoured a 0 would rewind to 0 on every caught-up poll and re-pull its entire
//! corpus forever with no error anywhere. [`is_caught_up_echo`] is the one comparison in
//! this unit, and it refuses to move a stored cursor BACKWARDS on a page that carried no
//! records. The LOOP that calls it is [`super::engine::SyncEngine::pull_pages`], which
//! lives beside the engine rather than here: a `pub(super)` method is not reachable from
//! a sibling module, and splitting a type's `impl` across two files to satisfy a subject
//! boundary would be the worse of the two costs.
//!
//! ⚠ THE LOOP HANDS EACH PAGE TO ITS CALLER AS IT LANDS, and that is the whole reason
//! [`PullOutcome`]'s `records` field is gone. The old `pull_all` persisted each page's
//! cursor as it arrived and returned the records only at the END, so an error on page 3
//! lost pages 1–2 permanently — their cursor had already moved, and the pull is
//! forward-only, so they were never re-fetched. [`Page`] is the shape that closes it:
//! the records leave while their cursor is still the one being written.
//!
//! ⚠ `limit_bytes` IS A CEILING, NOT A PROMISE — "a single record whose payload is larger
//! than the bound is still returned" — so a page may exceed it and that is not a bug to
//! retry. An out-of-range value is CLAMPED BY LEVER and not refused, so nothing here
//! clamps or validates one.

use crate::lever::client::types::PulledRecord;

/// The `limit_bytes` a pull pages with: 1 MiB, lever's own default.
pub const DEFAULT_PULL_LIMIT_BYTES: i64 = 1024 * 1024;

/// The largest `limit_bytes` lever serves — 8 MiB, `sync_pull_clamps.go`'s cap.
///
/// ⚠ An out-of-range value is CLAMPED BY LEVER AND NOT REFUSED, so nothing here clamps or
/// validates one: the client sends what it is given and lever folds it into `[1, 8 MiB]`.
pub const PULL_MAX_LIMIT_BYTES: i64 = 8 * 1024 * 1024;

/// ONE PAGE AS IT ARRIVES, handed to the caller's callback BEFORE its cursor is
/// persisted.
///
/// ⚠ THE LIFETIME IS THE POINT. `records` borrows the page the loop is holding, so the
/// callback can read the records and NOTHING can outlive the page — which is what makes
/// the ordering rule below enforceable rather than a comment: the caller cannot hold the
/// records past the page's own cursor write, so it cannot accidentally apply them after
/// the position has moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page<'p> {
    /// The records lever returned on this page, in the order it returned them.
    pub records: &'p [PulledRecord],
    /// The `next_cursor` this page carried — the value the loop is ABOUT TO persist, and
    /// the one the echo rule compares against the STORED cursor.
    pub next_cursor: i64,
    /// Whether more records sit behind [`Self::next_cursor`].
    pub truncated: bool,
}

/// What one [`SyncEngine::pull_pages`] cycle answered with.
///
/// ⚠ NO `records` FIELD, and that is the fix rather than an omission: a summary that
/// carried the corpus would put the whole pull back into "accumulate, then act", which
/// is the defect this type replaced. What a caller needs after a pull is the POSITION
/// and the counts — and the records themselves reached the caller's callback page by
/// page, applied as they landed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PullSummary {
    /// The cursor the LAST page named — the one now stored and the one the next cycle
    /// will be given. Echoed, never computed.
    pub cursor: i64,
    /// How many requests the loop spent.
    pub pages: usize,
    /// How many records the callback APPLIED across every page. A page the callback
    /// refused or parked is not counted here, and the counts a caller reports come from
    /// [`super::apply::ApplyOutcome`], which the callback owns.
    pub applied: usize,
}

/// The echo rule, and it is a FREE FUNCTION rather than a method so that a caller — and
/// the test that pins lever's `4fe8eb0` — can reach it without an engine, a database or a
/// client.
///
/// TRUE when the received value is BEHIND the stored one. That is the whole rule, and it
/// is a comparison against a VALUE THAT IS ALREADY STORED rather than an interpretation of
/// anything this unit computes — which is the difference between guarding lever's bug and
/// reproducing it.
///
/// ⚠ IT IS NOT A MONOTONICITY CHECK ON A PAGE THAT CARRIED RECORDS. Such a page is stored
/// whatever it says, because its cursor is "the last version actually returned" by
/// construction (`store_sync.go:374`). Clamping a real page would be exactly the client
/// arithmetic this unit exists to avoid.
pub fn is_caught_up_echo(received: i64, stored: i64) -> bool {
    received < stored
}

#[cfg(test)]
mod tests {
    //! The CURSOR's tests: the echo rule, the pull loop, and lever's `4fe8eb0`
    //! regression — a caught-up poll's `next_cursor: 0` cannot reset a stored cursor.
    use super::super::SyncEngine;
    use super::*;
    use crate::lever::client::http::LeverClient;
    use crate::lever::crypto::VAULT_KEY_SIZE;
    use crate::storage::Db;
    use base64::Engine as _;
    use rand::Rng as _;
    use url::Url;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const USER: &str = "user-0123456789abcdef";

    /// A key that is not the all-zero key, so a seal that ignored it would still fail
    /// every open.
    fn test_key() -> [u8; VAULT_KEY_SIZE] {
        let mut key = [0u8; VAULT_KEY_SIZE];
        rand::rng().fill(&mut key);
        key
    }

    /// A client pointed at `server`, carrying a device token.
    fn client(server: &MockServer) -> LeverClient {
        LeverClient::new(
            Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
            "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
        )
    }

    #[test]
    fn a_caught_up_zero_cannot_reset_a_stored_cursor() {
        assert!(
            is_caught_up_echo(0, 105),
            "a zero on a caught-up poll is a rewind and is refused"
        );
        assert!(
            !is_caught_up_echo(105, 105),
            "the same value twice is not a rewind — lever's own caught-up answer"
        );
        assert!(!is_caught_up_echo(106, 105), "a forward echo is stored");
        assert!(
            is_caught_up_echo(-1, 105),
            "and a backward echo from ANY value is refused, negatives included"
        );
    }

    /// The pull loop ECHOES the cursor and stops on `truncated: false`: two pages, the
    #[tokio::test]
    async fn the_pull_loop_echoes_the_cursor_and_stops_on_the_last_page() {
        let server = MockServer::start().await;
        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
        db.set_lever_sync_state(USER, 105, 1)
            .expect("the seed cursor writes");

        for (cursor, next, truncated) in [(105i64, 106i64, true), (106, 107, false)] {
            Mock::given(method("GET"))
                .and(path("/v1/sync/records"))
                .and(query_param("cursor", cursor.to_string()))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "records": [], "next_cursor": next, "truncated": truncated,
                })))
                .mount(&server)
                .await;
        }

        let lever = client(&server);
        let engine = SyncEngine::new(&db, &lever, USER, test_key());
        let summary = engine
            .pull_pages(DEFAULT_PULL_LIMIT_BYTES, |_| Ok(0))
            .await
            .expect("two pages, then caught up");
        assert_eq!(summary.pages, 2, "the loop stopped on `truncated: false`");
        assert_eq!(summary.cursor, 107, "… and answered the last cursor it saw");
        let (stored, _) = db
            .lever_sync_state(USER)
            .expect("the cursor reads")
            .expect("… and one exists");
        assert_eq!(
            stored, 107,
            "the stored cursor is the RECEIVED `next_cursor`, verbatim — no `+ 1`, no floor"
        );
    }

    /// … and the caught-up arm end to end: an empty page whose `next_cursor` is 0 leaves
    #[tokio::test]
    async fn a_caught_up_page_echoing_zero_leaves_the_stored_cursor_alone() {
        let server = MockServer::start().await;
        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
        db.set_lever_sync_state(USER, 105, 1)
            .expect("the seed cursor writes");
        Mock::given(method("GET"))
            .and(path("/v1/sync/records"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [], "next_cursor": 0, "truncated": false,
            })))
            .mount(&server)
            .await;

        let lever = client(&server);
        let engine = SyncEngine::new(&db, &lever, USER, test_key());
        let summary = engine
            .pull_pages(DEFAULT_PULL_LIMIT_BYTES, |_| Ok(0))
            .await
            .expect("one caught-up page");
        assert_eq!(summary.pages, 1);
        let (stored, _) = db
            .lever_sync_state(USER)
            .expect("the cursor reads")
            .expect("… and it was never removed");
        assert_eq!(
            stored, 105,
            "⚠ THE `4fe8eb0` REGRESSION: a caught-up poll answered `next_cursor: 0`, and a \
             client that honoured it would rewind to 0 and re-pull its entire corpus \
             forever, with no error anywhere"
        );
    }

    #[tokio::test]
    async fn a_first_pairing_pulls_from_zero() {
        let server = MockServer::start().await;
        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
        Mock::given(method("GET"))
            .and(path("/v1/sync/records"))
            .and(query_param("cursor", "0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [{
                    "record_id": "session\u{1}\u{1}arch_0d9f",
                    "payload": base64::engine::general_purpose::STANDARD.encode([0u8; 28]),
                    "version": 9,
                    "updated_at": "2026-12-16T00:00:00Z",
                }],
                "next_cursor": 9,
                "truncated": false,
            })))
            .mount(&server)
            .await;

        let lever = client(&server);
        let engine = SyncEngine::new(&db, &lever, USER, test_key());
        // THE RECORDS LEAVE THROUGH THE CALLBACK, and that is the shape change this test
        // exists to carry: `PullSummary` has no `records` field, so a caller that wants
        // them takes them page by page while the cursor is still the one before it.
        let mut seen = 0usize;
        let summary = engine
            .pull_pages(DEFAULT_PULL_LIMIT_BYTES, |page| {
                seen += page.records.len();
                Ok(page.records.len())
            })
            .await
            .expect("a first pull");
        assert_eq!(
            seen, 1,
            "the page carried a record, and the callback saw it"
        );
        assert_eq!(
            summary.applied, 1,
            "… and the callback's count is the summary's"
        );
        assert_eq!(summary.cursor, 9);
        assert_eq!(
            db.lever_sync_state(USER)
                .expect("reads")
                .map(|(version, _)| version),
            Some(9),
            "and the position is stored"
        );
    }

    /// ⚠ **A CARRIED PAGE NAMES THE CURSOR IT LANDS ON — and the rewind itself is
    /// refused by the compare-and-set below.** Two overlapping passes each read the
    /// stored cursor once at the top; the older one starts from an older position, and
    /// its first page CARRIES records, so the old persist (`set_lever_sync_state`, a
    /// plain UPSERT that compares nothing) stored its older `next_cursor` over the
    /// newer one the newer pass had already written. The next pass then re-pulled the
    /// range between the two cursors, and four of the six kinds have no conflict rule
    /// at all — they were blind-overwritten on the re-pull.
    ///
    /// THE FIXTURE IS ONE PASS STARTING FROM A STALE POSITION, and the stale position
    /// is what the overlap leaves on the older engine: `pull_pages` reads the stored
    /// cursor at the top of the pass, so the row is installed at the stale 100 — the
    /// position the older pass read when it started — and the pass's first request is
    /// for `cursor = 100`. The page it gets back CARRIES a record and names
    /// `next_cursor: 150`. The assertion here is the echo half — the carried page's own
    /// cursor is what gets stored — and the REFUSAL half is pinned by the verb's own
    /// test below, which drives `advance_lever_sync_state` directly: a carried page
    /// naming a cursor BEHIND the stored one must not move the row backward.
    #[tokio::test]
    async fn a_carried_page_stores_the_cursor_it_lands_on() {
        let server = MockServer::start().await;
        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
        // THE STALE PASS'S REQUEST — `cursor = 100`, the position the older pass read
        // when it started — answered with a CARRIED page whose `next_cursor` is the
        // position the next pass will have moved past.
        Mock::given(method("GET"))
            .and(path("/v1/sync/records"))
            .and(query_param("cursor", "100"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [{
                    "record_id": "session\u{1}\u{1}arch_stale_pass",
                    "payload": base64::engine::general_purpose::STANDARD.encode([0u8; 28]),
                    "version": 9,
                    "updated_at": "2026-12-16T00:00:00Z",
                }],
                "next_cursor": 150,
                "truncated": false,
            })))
            .mount(&server)
            .await;

        let lever = client(&server);
        // THE STALE POSITION, installed before the pass reads it: this is the state
        // the overlap leaves on the older engine.
        db.set_lever_sync_state(USER, 100, 1)
            .expect("the stale position installs");
        let engine = SyncEngine::new(&db, &lever, USER, test_key());
        engine
            .pull_pages(DEFAULT_PULL_LIMIT_BYTES, |_| Ok(0))
            .await
            .expect("the stale pass ran");

        let (stored, _) = db
            .lever_sync_state(USER)
            .expect("the cursor reads")
            .expect("… and it was never removed");
        assert_eq!(
            stored, 150,
            "the carried page's own cursor is stored — the echo of the page that landed. \
             The REFUSAL of a backward move is pinned by the verb's own test below: a \
             carried page naming a cursor BEHIND the stored one must not move the row \
             backward, and `advance_lever_sync_state` is the compare-and-set that \
             refuses it."
        );
    }

    /// THE STORAGE HALF OF THE SAME CLAIM, on the verb itself: a compare-and-set that
    /// refuses to move the stored cursor BACKWARD. The engine-side test above drives
    /// `pull_pages`; this one drives the verb directly, because the verb is the layer
    /// the fix lands in and a caller that reaches past the engine must get the same
    /// answer.
    #[test]
    fn a_compare_and_set_refuses_to_move_the_stored_cursor_backward() {
        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");

        // THE FIRST WRITE LANDS — there is no row yet, so the compare passes trivially.
        db.advance_lever_sync_state(USER, 105, 1)
            .expect("the first write lands");
        // A FORWARD WRITE LANDS, and moves the position.
        db.advance_lever_sync_state(USER, 210, 2)
            .expect("the forward write lands");
        assert_eq!(
            db.lever_sync_state(USER)
                .expect("reads")
                .map(|(version, _)| version),
            Some(210),
            "the forward write moved the position"
        );
        // ⚠ THE BACKWARD WRITE IS REFUSED, and the row is untouched: the stale pass's
        // older cursor must not be able to rewind what the newer pass stored.
        db.advance_lever_sync_state(USER, 150, 3)
            .expect("the backward write is refused, not errored");
        assert_eq!(
            db.lever_sync_state(USER)
                .expect("reads")
                .map(|(version, _)| version),
            Some(210),
            "⚠ THE STORED CURSOR DID NOT GO BACKWARD: a compare-and-set stores only when the \
             new version is not behind the stored one"
        );
        // AND AN EQUAL WRITE LANDS — the same value twice is lever's own caught-up answer
        // and is not a rewind.
        db.advance_lever_sync_state(USER, 210, 4)
            .expect("the equal write lands");
        assert_eq!(
            db.lever_sync_state(USER)
                .expect("reads")
                .map(|(version, _)| version),
            Some(210),
            "the same value twice is not a rewind"
        );
    }
}
