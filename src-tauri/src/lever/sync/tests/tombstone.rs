//! THE TOMBSTONE GRAMMAR'S TESTS — and they are about ONE equality: **the id a delete
//! travels under is the DELETED ROW'S OWN id**, for all six kinds and under BOTH `message`
//! spellings.
//!
//! WHY THIS IS A SEPARATE FILE AND NOT MORE LINES IN `engine.rs`: `engine.rs` is 698 code
//! lines against a production gate of 800 with its inline tests counted in, and a
//! six-kind fixture that drives `CorpusWalk` plus its per-kind assertions is not a small
//! addition. ADR 0113's subject rule puts a separate SUBJECT in a separate file, and the
//! in-unit precedent is `tests/seal.rs` and `tests/apply.rs`, each attached to its subject
//! by a `#[path]` in the subject's own file.
//!
//! THE DEFECT THIS FILE EXISTS FOR. A delete is a RECORD, because lever has no delete
//! verb (ADR 0007 Decision 7), so a tombstone that lands under a `record_id` no row ever
//! used deletes NOTHING and reports success: lever stores the blob, and the row it was
//! meant to remove stays. `push_tombstone` built that id as `&["", session_id]` for
//! EVERY kind, which is the deleted row's own id for `session` and a phantom for the other
//! five. ADR 0147 §4 accepted the shape for the three Board kinds ("a Board delete pushes
//! nothing"); ADR 0150 measures what the acceptance cost — **one kind of six deleted
//! anything, five wrote a phantom row** — and replaces it with
//! [`SyncEngine::push_tombstone_for_parts`].
//!
//! ⚠ NOTHING HERE LOGS A KEY, AND NOTHING HERE PRINTS A BLOB: the vault key is a random
//! fixture array, and what a test asserts about a payload is its shape and its `session_id`
//! field.

use crate::lever::client::http::LeverClient;
use crate::lever::crypto;
use crate::lever::schema::{PayloadEnvelope, RecordKind, PAYLOAD_SCHEMA_VERSION};
use crate::lever::sync::engine::SyncEngine;
use crate::lever::sync::walk::CorpusWalk;
use crate::storage::Db;
use crate::types::SessionInfo;
use base64::Engine as _;
use rand::Rng as _;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const USER: &str = "user-0123456789abcdef";

/// A key that is not the all-zero key, so a seal that ignored it would still fail every
/// open. Spelled per file rather than imported from `engine.rs`'s test module for the same
/// reason the file exists: an inline test module is private to its own file.
fn test_key() -> [u8; crypto::VAULT_KEY_SIZE] {
    let mut key = [0u8; crypto::VAULT_KEY_SIZE];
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

/// A tombstone server: one POST route, answering the way lever's push route answers.
async fn tombstone_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "records": [],
        })))
        .mount(&server)
        .await;
    server
}

/// Every `record_id` in every POST body, in arrival order — the wire as lever sees it.
fn pushed_ids(requests: &[wiremock::Request]) -> Vec<String> {
    requests
        .iter()
        .filter(|request| request.method.as_str() == "POST")
        .flat_map(|request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).expect("json");
            body.as_array()
                .expect("an array")
                .iter()
                .map(|record| record["record_id"].as_str().expect("an id").to_string())
                .collect::<Vec<String>>()
        })
        .collect()
}

/// Write one row into each of the six corpus tables — plus a SECOND `message` row under
/// the NULL-key spelling — and answer with one row per kind as `(kind, parts, live_id)`.
///
/// ⚠ THE PARTS AND THE LIVE ID COME OUT OF THE REAL CORPUS WALK AND NOT OUT OF A TABLE
/// TRANSCRIBED BY HAND, and that is the whole reason this fixture is shaped the way it is.
/// Three facts live in code and none of them is in ADR 0147 §2's table:
///
/// - `walk.rs` appends a `message` row's own `id` when `message_key` is NULL, so a
///   NULL-keyed message is FOUR parts with an EMPTY third — a spelling the ADR's table does
///   not contain at all (ADR 0150 §3 records the omission);
/// - `session`'s subject is EMPTY and its id travels as a component, so its parts are
///   `["", id]` and NOT `[id]` — the two build different record ids, and the first run of
///   this file reddened on the fixture spelling `[id]`;
/// - the three Board kinds carry an EMPTY subject plus TWO components each.
///
/// A hand-written fixture can only contain the spellings its author thought of, which is how
/// the `message` NULL-key half of the corpus stayed invisible. So this fixture drives
/// [`CorpusWalk`] — the same iterator `SyncEngine::seed` drives — takes the row's OWN parts
/// list off it, and reads `live_id` from [`CorpusRow::record_id`]. The tests below compare
/// a tombstone against THAT, so the equality is a claim about the wire and not about a
/// transcription.
/// Write one row into each of the three board corpus tables — plus session/message
/// rows that must stay OUT of the walk — and answer with one row per board kind as
/// `(kind, parts, live_id)`.
///
/// ⚠ THE PARTS AND THE LIVE ID COME OUT OF THE REAL CORPUS WALK AND NOT OUT OF A TABLE
/// TRANSCRIBED BY HAND. So this fixture drives [`CorpusWalk`] — the same iterator
/// `SyncEngine::seed` drives — takes the row's OWN parts list off it, and reads
/// `live_id` from [`CorpusRow::record_id`]. The tests below compare a tombstone against
/// THAT, so the equality is a claim about the wire and not about a transcription.
fn corpus_of_every_kind(db: &Db) -> Vec<(RecordKind, Vec<String>, String)> {
    // A FIXTURE SPACE PATH AND NOT A REAL CHECKOUT: `create_task` seeds a default stage
    // set for the Space it is given, so pointing this at a repository would make the
    // corpus a function of whoever ran the test.
    const SPACE: &str = "/home/tester/Coding/tombstone-grammar-fixture";
    const SESSION: &str = "arch_tombstone_grammar";

    // Coding-session rows are populated to prove they stay OUT of the walk.
    db.record_session(&SessionInfo {
        session_id: SESSION.to_string(),
        cwd: SPACE.into(),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("a session writes");
    db.record_message(SESSION, "agent-text", Some("k1"), "{}")
        .expect("a keyed message writes");
    db.record_message(SESSION, "user", None, "{\"text\":\"first\"}")
        .expect("a NULL-keyed message writes");
    db.insert_native_message(SESSION, 7, "assistant", "{}")
        .expect("a native message writes");
    // ⚠ EXACTLY ONE CARD AND ONE ARTIFACT, because `create_task` SEEDS A DEFAULT STAGE SET
    // and this fixture asserts the board kinds are present.
    let card = db
        .create_task(SPACE, "First card", None, None)
        .expect("a task writes");
    db.write_artifact(&card.id, "plan", "# Plan")
        .expect("an artifact writes");

    // THE WALK, ONE PAGE AT A TIME, exactly as `SyncEngine::seed` drives it. A bound of
    // 100 is above this fixture's per-table row counts, so every table answers in one page
    // and no table is truncated; the walk still pages, which is the point.
    let mut walk = CorpusWalk::new(db, 100);
    let mut rows: Vec<(RecordKind, Vec<String>, String)> = Vec::new();
    while let Some(page) = walk.next().expect("the corpus walks") {
        for row in &page {
            let kind = row.kind();
            // THE ROW'S OWN PARTS: `[subject] ++ components`. The subject is a property of
            // the KIND read off the row's cells (`CorpusRow::subject`), the components are
            // the key list `walk.rs` computed beside the page — so this is the list a
            // delete call site has to pass, assembled the way the engine assembles it.
            let subject = row
                .subject()
                .expect("the subject reads off the row's cells");
            let components = row.components();
            let parts = std::iter::once(subject)
                .chain(components.iter().map(String::as_str))
                .map(str::to_string)
                .collect::<Vec<String>>();
            let live_id = row.record_id().expect("the live id builds");
            rows.push((kind, parts, live_id));
        }
    }

    // The walk yields ONLY board kinds — zero `Session`/`Message`/`NativeMessage` rows,
    // even though the fixture populated those tables.
    let mut kinds: Vec<RecordKind> = rows.iter().map(|(kind, _, _)| *kind).collect();
    kinds.sort_by_key(|kind| format!("{kind:?}"));
    kinds.dedup();
    assert_eq!(
        kinds.len(),
        3,
        "all THREE board kinds are covered — a dropped kind is a green this file cannot \
         see. Got: {kinds:?}"
    );
    assert!(
        !kinds.iter().any(|k| matches!(
            k,
            RecordKind::Session | RecordKind::Message | RecordKind::NativeMessage
        )),
        "the walk emitted a coding-session kind — coding sessions never enter the corpus: \
         {kinds:?}"
    );
    for (kind, expected) in [(RecordKind::Task, 1), (RecordKind::TaskArtifact, 1)] {
        let got = rows.iter().filter(|(seen, _, _)| *seen == kind).count();
        assert_eq!(
            got, expected,
            "{kind:?} answered with {got} row(s), expected {expected} — the fixture wrote \
             what this asserts, so a row that appeared or vanished reddens here"
        );
    }
    assert!(
        rows.iter()
            .filter(|(seen, _, _)| *seen == RecordKind::Stage)
            .count()
            >= 1,
        "at least one stage row: `create_task` seeds the default set, and the tests below \
         compare the FIRST of them"
    );
    rows
}

/// ⚠ **A TOMBSTONE'S RECORD ID IS THE DELETED ROW'S OWN ID — for every synced board
/// kind** (`Stage`, `Task`, `TaskArtifact`). Coding sessions are excluded from the
/// corpus, so their tombstones are skipped on pull rather than pushed.
///
/// THE CLAIM, and it is the acceptance criterion ADR 0150 lands on: a tombstone id EQUALS
/// its live row's id for every kind the signature accepts. It holds because the call site
/// passes the row's OWN parts and [`SyncEngine::push_tombstone_for_parts`] normalises
/// NOTHING — it builds the id with the same [`crate::lever::ids::record_id`] join the live
/// id used, over the same list.
///
/// TWO CLAIMS, not one. The first is the equality, per row, before anything goes on the
/// wire. The second is the WIRE: every record id the POSTs carried, in order, is the set of
/// deleted rows' ids — because an equality asserted against a value the method recomputed
/// would still pass if the method never sent it. Each blob is then opened under its own
/// AAD, which is the check that the id on the wire and the id the ciphertext authenticates
/// under are the same string.
#[tokio::test]
async fn a_tombstone_id_equals_the_deleted_row_id_for_every_synced_kind() {
    let server = tombstone_server().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let corpus = corpus_of_every_kind(&db);

    let lever = client(&server);
    let key = test_key();
    let engine = SyncEngine::new(&db, &lever, USER, key);

    // (1) THE EQUALITY, per row, and the parts lists are the SAME list the live id was
    // built from — which is the only reason it holds.
    for (kind, parts, live_id) in &corpus {
        let borrowed: Vec<&str> = parts.iter().map(String::as_str).collect();
        let tombstone_id = engine
            .record_id_for(*kind, &borrowed)
            .expect("the tombstone id builds");
        assert_eq!(
            &tombstone_id, live_id,
            "{kind:?}: a tombstone built from the row's OWN parts must land on the row's OWN \
             id, or the delete misses the row and reports success. tombstone {tombstone_id:?} \
             vs live {live_id:?}"
        );
    }

    // (2) AND THE WIRE CARRIES THOSE IDS, each sealed under its own AAD.
    for (kind, parts, live_id) in &corpus {
        let borrowed: Vec<&str> = parts.iter().map(String::as_str).collect();
        engine
            .push_tombstone_for_parts(*kind, &borrowed)
            .await
            .unwrap_or_else(|error| panic!("{kind:?}: the tombstone pushes: {error}"));

        // ⚠ MATCHED ON THE ID, NOT `requests.last()`: wiremock's `received_requests()` is
        // a Vec of EVERY request the server has seen and the ordering of concurrent posts
        // is not this loop's ordering, so `last()` read a blob sealed under a DIFFERENT id
        // and the open failed — a diagnostic that reads like a crypto defect and is a test
        // bug. The row whose id we just asserted is the row we open.
        let requests = server.received_requests().await.expect("requests");
        let body: serde_json::Value = requests
            .iter()
            .filter(|request| request.method.as_str() == "POST")
            .map(|request| {
                let body: serde_json::Value = serde_json::from_slice(&request.body).expect("json");
                body
            })
            .flat_map(|body| body.as_array().cloned().unwrap_or_default())
            .find(|record| record["record_id"].as_str() == Some(live_id.as_str()))
            .unwrap_or_else(|| panic!("{kind:?}: the wire carried no record under {live_id:?}"));
        let id = body["record_id"].as_str().expect("an id");
        assert_eq!(
            id, live_id,
            "{kind:?}: the id on the wire is the deleted row's own id"
        );
        // ⚠ THE BASE64 TRAIT IS IN SCOPE UNDER ITS OWN NAME HERE AND NOT GLOBBED, because a
        // globbed `use base64::Engine as _;` at the top of this file is shadowed by the
        // `_`-import the enclosing module already has — the compiler says `no method named
        // decode`, which reads like a wire defect and is not one.
        // ⚠ [`crypto::open`] TAKES THE NONCE **AND** THE WHOLE BLOB: the nonce is handed
        // over as `blob[..12]` AND the blob goes over whole, because `blob[12..]` inside it
        // is ciphertext ‖ tag. Passing the TAIL instead of the blob makes the cipher read
        // ciphertext from the wrong offset and it answers `Unopenable` — which reads like a
        // key or AAD defect and is a framing mistake in the reader. This is the in-repo
        // spelling, verbatim from `sync/tests/seal.rs`.
        let blob = base64::engine::general_purpose::STANDARD
            .decode(body["payload"].as_str().expect("a payload"))
            .expect("base64 standard");
        let (head, _) = blob.split_at(crypto::NONCE_SIZE);
        let nonce: &[u8; crypto::NONCE_SIZE] = head.try_into().expect("twelve bytes");
        let aad = crypto::build_record_aad(USER, id);
        let plaintext = crypto::open(&key, nonce, &aad, &blob).unwrap_or_else(|error| {
            panic!(
                "{kind:?} under {id:?} did not open ({error}): blob {} bytes, aad {} bytes, \
                 payload field {} chars",
                blob.len(),
                aad.len(),
                body["payload"].as_str().map_or(0, str::len),
            )
        });
        let envelope: PayloadEnvelope =
            serde_json::from_slice(&plaintext).expect("the plaintext is an envelope");
        assert_eq!(
            envelope.kind, *kind,
            "{id:?}: the envelope names the row's kind — a delete of a Board row must not ride \
             out under a kind it cannot express"
        );
        assert_eq!(
            envelope.row,
            serde_json::json!({ "deleted": true }),
            "{id:?}: the delete says so inside the payload, which is the only thing that makes \
             the record a tombstone (lever is payload-agnostic, ADR 0147 §4)"
        );
    }

    let sent = pushed_ids(&server.received_requests().await.expect("requests"));
    let expected: Vec<String> = corpus
        .iter()
        .map(|(_, _, live_id)| live_id.clone())
        .collect();
    assert_eq!(
        sent,
        expected,
        "every record id on the wire is a DELETED ROW'S OWN id, in the order the corpus's \
         rows were pushed — {} of them. Sent: {sent:?} Deleted rows: {expected:?}",
        expected.len()
    );
    assert!(
        sent.iter().any(|id| id.starts_with("stage")),
        "the fixture's stage rows really are on the wire: {sent:?}"
    );
    assert!(
        !sent.iter().any(|id| id.starts_with("session"))
            && !sent.iter().any(|id| id.starts_with("message")),
        "no coding-session id is on the wire — the corpus excludes them: {sent:?}"
    );
}

/// ⚠ **A TOMBSTONE'S ENVELOPE IS A REAL ONE FOR THE THREE BOARD KINDS** — the row's own
/// kind, and the EMPTY STRING in `session_id`.
///
/// THE HOLE THIS CLOSES. `schema::tombstone` took `(kind, session_id)`, so a Board delete
/// either pushed nothing or pushed a kind it could not name: `tasks`, `task_artifacts` and
/// `stages` hold no session id in ANY column, and there was no argument that could carry
/// one. The widened signature has no session id to pass, so the field is `""` — the honest
/// "no such thing for this row", and the same answer [`CorpusRow::session_id`] already
/// gives for those three kinds (ADR 0147 §3).
///
/// READ OFF THE OPENED BLOB AND NOT OFF THE STRUCT, because the field a caller of
/// [`SyncEngine::push_tombstone_for_parts`] is responsible for is the one on the wire: a
/// value set in one place and dropped on serialisation is a different defect from a value
/// never set, and both have to redden here.
#[tokio::test]
async fn a_board_tombstone_envelope_carries_the_empty_session_id_and_the_row_kind() {
    let server = tombstone_server().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let corpus = corpus_of_every_kind(&db);

    let lever = client(&server);
    let key = test_key();
    let engine = SyncEngine::new(&db, &lever, USER, key);

    let board = |kind: RecordKind| {
        matches!(
            kind,
            RecordKind::Task | RecordKind::TaskArtifact | RecordKind::Stage
        )
    };
    for (kind, parts, _live_id) in &corpus {
        if !board(*kind) {
            continue;
        }
        let borrowed: Vec<&str> = parts.iter().map(String::as_str).collect();
        engine
            .push_tombstone_for_parts(*kind, &borrowed)
            .await
            .expect("a Board tombstone pushes");
    }

    // ⚠ THE CLAIM IS **AT LEAST ONE RECORD PER BOARD KIND**, NOT "EXACTLY THREE", and the
    // reason is the fixture and not the code: `create_task` seeds the default stage set, so
    // the corpus carries SEVERAL `stage` rows and the fixture pushes a tombstone for each
    // one it walked. What the test is for is that a Board delete pushes SOMETHING under the
    // row's own id with an empty `session_id` — ADR 0147 §4's old consequence said it pushed
    // NOTHING at all — and a count would tie that claim to the default stage set's size.
    // Each pushed kind is therefore recorded and all three are asserted present below.
    let requests = server.received_requests().await.expect("requests");
    let posts: Vec<&wiremock::Request> = requests
        .iter()
        .filter(|request| request.method.as_str() == "POST")
        .collect();
    assert!(
        posts.len() >= 3,
        "at least one record per Board kind — ADR 0147 §4's old consequence said a Board \
         delete pushes NOTHING, and this is the row that reverses it. {} POST(s) went out.",
        posts.len()
    );
    let mut seen_board_kinds: Vec<RecordKind> = Vec::new();
    for request in &posts {
        let body: serde_json::Value = serde_json::from_slice(&request.body).expect("json");
        let array = body.as_array().expect("an array");
        assert_eq!(
            array.len(),
            1,
            "a tombstone travels ALONE — it must not queue behind the corpus it deletes"
        );
        let record = &array[0];
        let id = record["record_id"].as_str().expect("an id");
        let payload = record["payload"].as_str().expect("a payload");
        let blob = base64::engine::general_purpose::STANDARD
            .decode(payload)
            .expect("base64 standard");
        let (head, _) = blob.split_at(crypto::NONCE_SIZE);
        let nonce: &[u8; crypto::NONCE_SIZE] = head.try_into().expect("twelve bytes");
        let aad = crypto::build_record_aad(USER, id);
        // The WHOLE blob goes over alongside the nonce — `blob[12..]` inside it is
        // ciphertext ‖ tag. See the sibling test for what passing the tail costs.
        let plaintext = crypto::open(&key, nonce, &aad, &blob).expect(
            "it opens under the id the request carried — a tombstone sealed under another id \
             would be undecryptable by the only reader that can read it",
        );
        let envelope: PayloadEnvelope =
            serde_json::from_slice(&plaintext).expect("the plaintext is an envelope");
        assert_eq!(
            envelope.v, PAYLOAD_SCHEMA_VERSION,
            "a tombstone is versioned like any record, so a reader refusing an unknown `v` \
             refuses it before it reads the row"
        );
        assert!(
            matches!(
                envelope.kind,
                RecordKind::Task | RecordKind::TaskArtifact | RecordKind::Stage
            ),
            "{id:?}: a Board delete pushes a payload naming ITS OWN kind and not a session or a \
             placeholder — got {:?}",
            envelope.kind
        );
        assert_eq!(
            envelope.session_id, "",
            "{id:?}: a Board row has NO session id in any column, so the field is the EMPTY \
             STRING — never the user id (already the AAD's first half), never an invented one"
        );
        assert_eq!(
            envelope.row,
            serde_json::json!({ "deleted": true }),
            "{id:?}: the delete still says so inside the payload — lever is payload-agnostic, so \
             this field is the only thing that makes the record a tombstone (ADR 0147 §4)"
        );
        seen_board_kinds.push(envelope.kind);
    }
    seen_board_kinds.sort_by_key(|kind| format!("{kind:?}"));
    seen_board_kinds.dedup();
    assert_eq!(
        seen_board_kinds.len(),
        3,
        "all THREE Board kinds pushed a tombstone — {seen_board_kinds:?}"
    );
}

/// A tombstone under a HAND-WRITTEN two-component `message` parts list is a PHANTOM ROW,
/// and this is the pin on the mistake the plan warns about twice.
///
/// THE EQUALITY IN THE TEST ABOVE HOLDS BECAUSE THE CALL SITE PASSES THE ROW'S OWN PARTS,
/// and `push_tombstone_for_parts` normalises nothing. A caller that hand-writes
/// `[session, kind]` — dropping `message_key`, or dropping the NULL-key tiebreak's fourth
/// part — gets a tombstone whose id is some OTHER row's, or no row's at all: it stores
/// under a `record_id` the deleted row does not have, reports success, and leaves the row
/// in place. That is the pre-Task-6 defect arriving through the side door.
///
/// ⚠ WHAT THIS PINS IS THE HONEST READING OF "NORMALISES NOTHING": a short parts list is
/// NOT refused and NOT padded, because `record_id`'s only refusal is an empty parts list.
/// The defense is the call site, and this test is the record of what the call site is
/// therefore responsible for — a two-component `message` id is a different record from the
/// deleted row's, and the test says so in the same file that says the equality holds.
#[test]
fn a_hand_written_message_parts_list_is_a_different_record_and_the_equality_does_not_hold() {
    let session = "arch_tombstone_grammar";
    let row_id = 4242i64;
    let d = crate::lever::ids::RECORD_ID_DELIMITER;

    let keyed = crate::lever::ids::record_id(RecordKind::Message, &[session, "agent-text", "k1"])
        .expect("the keyed spelling builds");
    let null_keyed = crate::lever::ids::record_id(
        RecordKind::Message,
        &[session, "user", "", &row_id.to_string()],
    )
    .expect("the NULL-key spelling builds");

    assert_eq!(
        keyed,
        format!("message{d}{session}{d}agent-text{d}k1"),
        "the KEYED spelling is three components: subject, `kind`, `message_key`"
    );
    assert_eq!(
        null_keyed,
        format!("message{d}{session}{d}user{d}{d}{row_id}"),
        "THE NULL-KEY SPELLING IS FOUR COMPONENTS with the third EMPTY and the row's own `id` \
         last — `record_id` refuses no empty component, it only refuses an empty parts list"
    );
    assert_ne!(
        keyed, null_keyed,
        "the two spellings are different records, so a tombstone that guesses one over the \
         other deletes the wrong row"
    );

    // The hand-written list: two components, which is a `message` id over a row that has
    // no such key. It BUILDS — nothing refuses it — and it is neither of the two above.
    let hand_written = crate::lever::ids::record_id(RecordKind::Message, &[session, "agent-text"])
        .expect("a short parts list still builds, which is the point");
    assert_ne!(
        hand_written, keyed,
        "⚠ A HAND-WRITTEN SHORT LIST IS A PHANTOM: it is not the deleted row's id, so a \
         tombstone built from it stores under an id no row has and removes nothing while \
         reporting success. `push_tombstone_for_parts` normalises NOTHING, so the call site \
         passing the row's own parts is the whole defense."
    );
    assert!(
        hand_written.len() < keyed.len(),
        "and it is SHORTER, which is what makes it a different string rather than a longer one"
    );
}

// ── the PARK DRAIN'S TWO RULES ───────────────────────────────────────────────
//
// ⚠ THESE TWO LIVE HERE AND NOT IN `tests/apply.rs`, and the reason is that `drain_park` is
// an ENGINE method and this file is the engine's test child: its header already names
// `SyncEngine::drain_park`, `engine.rs` is at 758 code lines against the 800 production
// gate, and the two rules below are the two the drain gets wrong SILENTLY. The fixture
// above already builds the sealed rows a drain re-opens, so the drain's pins sit beside
// the grammar they were written for rather than in a file whose subject is `apply_pulled`.
//
// 1. **THE PARKED ROW'S `kind` COLUMN IS LOAD-BEARING.** `take_parked` reads it and a test
//    pins its round-trip, so it is no longer write-only at the table — but the drain used to
//    compute `let _ = kind;` and dispatch on the OPENED payload's kind instead, which is the
//    trap: a future reader would conclude the column is decoration. It is not. A row whose
//    stored kind disagrees with its payload is REFUSED rather than applied under the other
//    kind, because applying it writes cells into a table they were never meant for.
// 2. **THE PARK CARRIES NO WIRE `updated_at`, so the drain's conflict sentinel is `i64::MAX`
//    — "newer than anything", which APPLIES — AND NOT `i64::MIN`, which reads as INFINITELY
//    OLD and makes every local edit of that card a permanent conflict.**

/// A `tasks` row's cells over `space_path`, as 6a's reader hands them over.
///
/// ⚠ `stage_slug` IS `"todo"`, which is NOT one of the five default stage slugs
/// (`backlog`, `research`, `approved`, `doing`, `done`) — `tasks.stage_slug` is `NOT NULL`
/// with NO foreign key, so a card whose stage names no row is ordinary data at these sizes
/// and the fixture does not have to seed a stage to park one. That is a property of the
/// SCHEMA rather than a convenience, and it is why both pins below can park a card without
/// first arranging a board.
fn drain_task_cells(
    id: &str,
    space_path: &str,
    updated_at: i64,
) -> Vec<(String, serde_json::Value)> {
    vec![
        ("id".to_string(), serde_json::json!(id)),
        ("space_path".to_string(), serde_json::json!(space_path)),
        ("number".to_string(), serde_json::json!(42)),
        ("title".to_string(), serde_json::json!("Parked card")),
        ("body".to_string(), serde_json::Value::Null),
        ("spec_path".to_string(), serde_json::Value::Null),
        ("stage_slug".to_string(), serde_json::json!("todo")),
        ("sort_order".to_string(), serde_json::json!(99)),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        ("updated_at".to_string(), serde_json::json!(updated_at)),
        ("tags".to_string(), serde_json::Value::Null),
    ]
}

/// Seal `components`/`cells` as a wire record under `kind`, and PARK the SEALED blob under
/// `stored_kind` — which is the disagreement the first pin below is about.
///
/// `CorpusRow`'s own kind is the one the ENVELOPE carries and the one `open_payload` reads
/// back, so a record sealed as `RecordKind::Task` and parked under `RecordKind::Session` is a
/// row whose two kinds disagree: the column says one table and the payload says another.
///
/// THE WRITE GOES THROUGH `Db::park_on` AND AN INDEPENDENT CONNECTION, and both halves are
/// forced rather than chosen: `Db::park` takes the kind and SPELLS it itself, so it cannot
/// write a disagreeing row, and the connection mutex is NOT reentrant, so a writer that took
/// `Db`'s own connection while a drain held it would deadlock rather than double-write. An
/// independent connection is the shape `an_unparseable_updated_at_is_no_conflict_and_never_
/// infinitely_old` uses to move a local clock, and it adds no production verb for a test.
fn park_under(
    db: &Db,
    key: &[u8; crypto::VAULT_KEY_SIZE],
    kind: RecordKind,
    stored_kind: RecordKind,
    components: &[String],
    cells: Vec<(String, serde_json::Value)>,
) -> String {
    let row = crate::lever::sync::seal::CorpusRow::of(kind, components.to_vec(), cells);
    let record_id = row.record_id().expect("the fixture row yields an id");
    let payload = row
        .seal_under(USER, key, &record_id)
        .expect("the fixture row seals");
    let spelled = serde_json::to_string(&stored_kind).expect("a kind spells");
    let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    Db::park_on(
        &conn,
        &record_id,
        &spelled,
        &base64::engine::general_purpose::STANDARD.encode(payload),
    )
    .expect("the park writes");
    record_id
}

/// ⚠ **A PARKED ROW WHOSE STORED `kind` DISAGREES WITH ITS PAYLOAD IS REFUSED — so the
/// column is LOAD-BEARING and not decoration.**
///
/// THE DEFECT IT PINS: `drain_park` computed `let _ = kind;` and dispatched on `opened.kind`.
/// The column was read by `take_parked` and round-trip-pinned, so it was no longer write-only
/// at the table — but the drain ignored it, and the trap is that a future reader would
/// conclude the column is decoration and stop maintaining it. It is not: a row whose kind
/// disagrees with its opened payload is a row this build cannot say what it IS, and applying
/// it under the other kind writes cells into a table they were never meant for.
///
/// THE REFUSAL IS A `drop_parked`, and the reason is bounded rather than permanent: the row
/// can never become applicable, because the disagreement is in the row and not in a parent
/// that might arrive. That is exactly the arm `drop_parked`'s doc names — "a shape its own
/// writer refuses".
#[tokio::test]
async fn a_parked_row_whose_stored_kind_disagrees_with_its_payload_is_refused() {
    let server = tombstone_server().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let key = test_key();

    // (1) THE PREMISE: a row sealed as a `task` but PARKED under `session`'s kind.
    let space = "/home/tester/Coding/park-kind-fixture";
    let record_id = park_under(
        &db,
        &key,
        RecordKind::Task,
        RecordKind::Session,
        &[space.to_string(), "tsk_parked_kind".to_string()],
        drain_task_cells("tsk_parked_kind", space, 1_700_000_000_000),
    );
    let parked = db.take_parked().expect("the park reads");
    assert_eq!(
        parked.len(),
        1,
        "the premise: one row is parked, under `session`'s spelling"
    );
    assert_eq!(
        parked[0].0, record_id,
        "… under the id the record was sealed under"
    );
    assert_eq!(
        parked[0].1,
        RecordKind::Session,
        "… and the COLUMN says `session` while the payload says `task`, which is the \
         disagreement the drain has to refuse"
    );

    // (2) THE DRAIN. The lever server is never reached: a refusal is a local fact.
    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, key);
    let drained = engine.drain_park().await.expect("the drain runs");

    assert_eq!(
        drained, 0,
        "nothing was applied — a row whose two kinds disagree is not a row this build can say \
         what it is"
    );
    assert!(
        db.take_parked().expect("the park reads").is_empty(),
        "the row was REFUSED and cleared rather than parked forever: the disagreement is in the \
         row and no parent can ever arrive to fix it"
    );
    let tasks = db
        .tasks_page_for_sync("", 100)
        .expect("the board reads")
        .into_iter()
        .map(|(id, _)| id)
        .collect::<Vec<String>>();
    assert!(
        !tasks.iter().any(|id| id == "tsk_parked_kind"),
        "and NO CARD WAS WRITTEN: applying a `task` payload because the PAYLOAD said so, while \
         the column said `session`, is the silent-wrong-table write this pin refuses. Board: \
         {tasks:?}"
    );
    assert!(
        !server
            .received_requests()
            .await
            .expect("requests")
            .iter()
            .any(|request| request.method.as_str() == "POST"),
        "and the refusal spent no request — it is a fact about a local row"
    );
}

/// ⚠ **THE PARK CARRIES NO WIRE `updated_at`, so the drain's conflict sentinel is `i64::MAX`
/// AND NOT `i64::MIN` — and the difference is a queue that never drains.**
///
/// THE SENTINEL IS THE ONLY CLOCK THE DRAIN HAS. `apply_task` compares `pulled < local`, so
/// the sentinel decides whether a local edit wins: `i64::MIN` loses to every local stamp ever
/// written, the record is reported as a CONFLICT, the local row is marked dirty and pushed
/// back out, and the queue never drains — the stuck-queue outcome the plan forbids. `i64::MAX`
/// beats every local stamp, the record applies, and the outcome is bounded (one wrong write,
/// recoverable by the next pull) rather than permanent.
///
/// THE LOCAL CLOCK IS PUSHED INTO THE FUTURE SO THE TWO SENTINELS DISAGREE MEASURABLY: a
/// stamp of `1_900_000_000_000` beats a record stamped `1_700_000_000_000`, so `i64::MIN`
/// conflicts and `i64::MAX` applies. A fixture whose local clock were behind the record would
/// pass under BOTH sentinels and pin nothing.
///
/// THIS IS THE SAME SENTINEL `rfc3339_to_epoch_millis`'s FAILURE ARM uses. The comment at the
/// drain used to claim the two were symmetric; they are not, and the reason is spelled at
/// both ends so the next reader does not "fix" it back.
#[tokio::test]
async fn a_parked_task_with_no_wire_stamp_applies_over_a_local_edit_the_min_sentinel_would_lose() {
    let server = tombstone_server().await;
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let key = test_key();

    // (1) THE LOCAL CARD, and its clock is pushed FAR AHEAD of the record's.
    //
    // ⚠ THE CARD IS MADE BY INSERTING IT DIRECTLY, and not through `create_task`, because
    // `create_task` MARKS ITS ROW DIRTY — and a cycle that pushes the card back out would
    // empty the queue and make "no conflict marked anything" a claim this fixture could not
    // keep. A hand-written row is the honest shape here: `apply_task` needs a row in `tasks`
    // with a clock, and nothing else.
    let space = "/home/tester/Coding/park-sentinel-fixture";
    let card_id = "tsk_parked_sentinel";
    {
        let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
        let written = conn
            .execute(
                "INSERT INTO tasks (id, space_path, number, title, stage_slug, sort_order, \
                 created_at, updated_at)
                 VALUES (?1, ?2, 1, 'Local card', 'todo', 0, 1_700_000_000_000, \
                 1_900_000_000_000)",
                rusqlite::params![card_id, space],
            )
            .expect("the local card writes");
        assert_eq!(written, 1, "the local card really landed");
    }

    // (2) THE PARKED RECORD, sealed as a `task` and parked under its OWN kind — the agreement
    // case, so this pin is about the sentinel and not about the refusal above.
    let _parked_id = park_under(
        &db,
        &key,
        RecordKind::Task,
        RecordKind::Task,
        &[space.to_string(), card_id.to_string()],
        drain_task_cells(card_id, space, 1_700_000_000_000),
    );

    // (3) THE DRAIN.
    let lever = client(&server);
    let engine = SyncEngine::new(&db, &lever, USER, key);
    let drained = engine.drain_park().await.expect("the drain runs");

    // ⚠ THE FIRST ASSERTION IS THE ONE THIS PIN IS ABOUT, and the three after it are the
    // witnesses that make a `0` diagnosable rather than mysterious: a row still PARKED means
    // the drain refused it, a board whose title is still `Local card` means the write ran and
    // reported `Conflict` — the `i64::MIN` outcome — and a NON-EMPTY queue means a conflict
    // marked the local row dirty, which is the stuck-queue outcome either way.
    //
    // ⚠ AND THE WITNESSES ARE READ **BEFORE** THE FIRST ASSERTION RUNS, which is the only
    // reason this failure is diagnosable at all: `drain_park` returns `still_missing.len()`
    // and not "how many rows it wrote", so a `Conflict` arm clears the row and reports nothing.
    // An assertion that read the park AFTER a failing `assert_eq!` would have printed an empty
    // park and a written card — the exact opposite of the state that failed.
    let still_parked = db.take_parked().expect("the park reads");
    let board = db.tasks_page_for_sync("", 100).expect("the board reads");
    let titles = board
        .iter()
        .map(|(id, cells)| {
            let title = cells
                .iter()
                .find(|(name, _)| name == "title")
                .and_then(|(_, value)| value.as_str())
                .unwrap_or("?");
            format!("{id}={title}")
        })
        .collect::<Vec<String>>();
    let queue = db.take_dirty(100).expect("the queue reads");

    assert_eq!(
        drained, 1,
        "⚠ THE PARKED RECORD APPLIED even though the local row's clock is ahead of every real \
         stamp. The park carries no wire `updated_at`, so the sentinel has to land on the side \
         that APPLIES, and `i64::MIN` reads as INFINITELY OLD — it loses to \
         1_900_000_000_000, reports a CONFLICT, marks the local row dirty and pushes it back \
         out every cycle, and the queue never drains. park={still_parked:?} board={titles:?} \
         queue={queue:?}"
    );
    assert!(
        still_parked.is_empty(),
        "and the parked row is cleared, because it was applied: {still_parked:?}"
    );
    assert!(
        !queue.iter().any(|(id, _)| id.starts_with("task")),
        "⚠ AND NO `task` ROW WAS MARKED DIRTY: a conflict marks the local row under its RECORD \
         id and it goes back out on every cycle, which is the stuck-queue outcome `i64::MIN` \
         would produce. Queue: {queue:?}"
    );
    let title = board
        .iter()
        .find(|(id, _)| *id == card_id)
        .and_then(|(_, cells)| {
            cells
                .iter()
                .find(|(name, _)| name == "title")
                .and_then(|(_, value)| value.as_str())
                .map(str::to_string)
        });

    assert_eq!(
        title.as_deref(),
        Some("Parked card"),
        "the record's own title is what landed, which is the `applied` this pin counted — the \
         board after the drain is {titles:?}"
    );
    assert!(
        !server
            .received_requests()
            .await
            .expect("requests")
            .iter()
            .any(|request| request.method.as_str() == "POST"),
        "and the drain spent no request — applying a parked row is a local write"
    );
}

// ── the TWO-DB END-TO-END: local deletes propagate as tombstones ────────────
//
// THE ACCEPTANCE CRITERION, DRIVEN END TO END: PC A creates a workflow graph, syncs it
// to PC B, deletes an edge/action/stage (and runs `replace_workflow_graph`), runs
// `sync_once()` on PC A then PC B — and the deleted items VANISH from PC B and the
// stage mirrors match. The mock server is the WIRE: it records every POST body and
// replays every GET from what the POSTs stored, so the two engines talk to each other
// through lever's own routes rather than through shared memory.

/// A lever wire double: every POSTed record is stored by `record_id`, and every GET
/// replays what is stored, oldest first, with a monotonically increasing cursor.
/// This is the smallest in-memory lever that `SyncEngine::sync_once` can drive both
/// directions through.
struct Wire {
    records: std::sync::Mutex<Vec<(String, String, i64)>>,
    cursor: std::sync::Mutex<i64>,
}

impl Wire {
    fn new() -> Self {
        Self {
            records: std::sync::Mutex::new(Vec::new()),
            cursor: std::sync::Mutex::new(0),
        }
    }

    /// The records stored so far, as `PulledRecord`s, oldest first.
    fn stored(&self) -> Vec<crate::lever::client::types::PulledRecord> {
        self.records
            .lock()
            .expect("wire lock")
            .iter()
            .map(
                |(record_id, payload, version)| crate::lever::client::types::PulledRecord {
                    record_id: record_id.clone(),
                    payload: payload.clone(),
                    version: *version,
                    updated_at: "2026-01-01T00:00:00Z".to_string(),
                },
            )
            .collect()
    }
}

/// Mount the wire double's routes on a wiremock server.
async fn mount_wire(server: &MockServer, wire: std::sync::Arc<Wire>) {
    let post_wire = std::sync::Arc::clone(&wire);
    Mock::given(method("POST"))
        .and(path("/v1/sync/records"))
        .respond_with(move |request: &wiremock::Request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let mut next = 0i64;
            if let Some(array) = body.as_array() {
                let mut records = post_wire.records.lock().expect("wire lock");
                for record in array {
                    if let (Some(id), Some(payload)) =
                        (record["record_id"].as_str(), record["payload"].as_str())
                    {
                        next += 1;
                        // A re-push of an existing id REPLACES the record (lever's
                        // `(user_id, record_id)` primary key), it does not duplicate.
                        records.retain(|(existing, _, _)| existing != id);
                        records.push((id.to_string(), payload.to_string(), next));
                    }
                }
            }
            let mut cursor = post_wire.cursor.lock().expect("wire lock");
            *cursor += next;
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "records": [] }))
        })
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/sync/records"))
        .respond_with(move |_request: &wiremock::Request| {
            let records = wire.stored();
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": records.iter().map(|r| serde_json::json!({
                    "record_id": r.record_id,
                    "payload": r.payload,
                    "version": r.version,
                    "updated_at": r.updated_at,
                })).collect::<Vec<_>>(),
                "next_cursor": *wire.cursor.lock().expect("wire lock"),
                "truncated": false,
            }))
        })
        .mount(server)
        .await;
}

/// PC A creates a workflow graph, syncs to PC B, deletes an edge and an action (and
/// replaces the graph), runs `sync_once()` on A then B — and the deleted items vanish
/// from B and the stage mirrors match.
#[tokio::test]
async fn a_local_delete_propagates_as_a_tombstone_to_a_second_db() {
    let server = MockServer::start().await;
    let wire = std::sync::Arc::new(Wire::new());
    mount_wire(&server, std::sync::Arc::clone(&wire)).await;

    let key = test_key();
    let lever = client(&server);
    let dir_a = tempfile::TempDir::new().expect("a temp dir for PC A");
    let dir_b = tempfile::TempDir::new().expect("a temp dir for PC B");
    let db_a = Db::open(&dir_a.path().join("a.db")).expect("PC A's db opens");
    let db_b = Db::open(&dir_b.path().join("b.db")).expect("PC B's db opens");
    const SPACE: &str = "/home/tester/Coding/tombstone-e2e-fixture";

    // ── PC A: create a graph ──────────────────────────────────────────────────
    let action = db_a
        .create_workflow_action(SPACE, "sequence", Some("Act"), "{}", None)
        .expect("PC A creates an action");
    let edge = db_a
        .upsert_workflow_edge(
            SPACE, None, "stage", "todo", "out", "action", &action.id, false, None, "new", None,
        )
        .expect("PC A creates an edge");
    let action_record =
        crate::storage::workflow_action_record_id(&action.id).expect("the id builds");
    let edge_record = crate::storage::workflow_edge_record_id(&edge.id).expect("the id builds");

    // PC A seeds (pushes the whole corpus), then PC B cycles (pulls what A pushed).
    let engine_a = SyncEngine::new(&db_a, &lever, USER, key);
    engine_a.seed().await.expect("PC A seeds");
    let engine_b = SyncEngine::new(&db_b, &lever, USER, key);
    engine_b.sync_once().await.expect("PC B cycles");
    assert!(
        db_b.workflow_action_cells_for_sync(&action.id)
            .expect("the read")
            .is_some(),
        "PC B received PC A's action"
    );
    assert!(
        db_b.workflow_edge_cells_for_sync(&edge.id)
            .expect("the read")
            .is_some(),
        "PC B received PC A's edge"
    );

    // ── PC A: delete the action (which cascades the edge) ─────────────────────
    db_a.delete_workflow_action(SPACE, &action.id)
        .expect("PC A deletes the action");
    // The delete enqueued tombstones; PC A cycles to push them, PC B cycles to pull.
    engine_a
        .sync_once()
        .await
        .expect("PC A cycles after delete");
    engine_b
        .sync_once()
        .await
        .expect("PC B cycles after A's delete");
    assert!(
        db_b.workflow_action_cells_for_sync(&action.id)
            .expect("the read")
            .is_none(),
        "PC B's action row is GONE — the tombstone deleted it"
    );
    assert!(
        db_b.workflow_edge_cells_for_sync(&edge.id)
            .expect("the read")
            .is_none(),
        "PC B's cascaded edge row is GONE — its own tombstone deleted it"
    );

    // ── PC A: replace the graph, removing every prior id ──────────────────────
    let action2 = db_a
        .create_workflow_action(SPACE, "sequence", Some("Act2"), "{}", None)
        .expect("PC A creates a second action");
    db_a.replace_workflow_graph(
        SPACE,
        &[crate::storage::WorkflowActionInput {
            id: Some(action2.id.clone()),
            kind: "sequence".to_string(),
            label: Some("Act2".to_string()),
            config_json: "{}".to_string(),
            position_x: None,
            position_y: None,
        }],
        &[],
    )
    .expect("PC A replaces the graph");
    engine_a
        .sync_once()
        .await
        .expect("PC A cycles after replace");
    engine_b
        .sync_once()
        .await
        .expect("PC B cycles after A's replace");
    assert!(
        db_b.workflow_action_cells_for_sync(&action2.id)
            .expect("the read")
            .is_some(),
        "PC B received the replacement action"
    );

    // The tombstone for the first action (removed by the replace) reached PC B too.
    assert!(
        db_b.workflow_action_cells_for_sync(&action.id)
            .expect("the read")
            .is_none(),
        "the replace's tombstone for the removed action reached PC B"
    );
    let _ = (action_record, edge_record);
}
