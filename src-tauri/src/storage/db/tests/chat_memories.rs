//! Tests for `db/chat_memories.rs` — the Chat tenant's memory store: the round
//! trip, the order both readers share, the two refusals, the cap at the write, the
//! workspace scope as a TENANT BOUNDARY, and the deliberate absence of the cascade
//! every neighbouring marker table carries.
//!
//! The fixture setup mirrors [`chat_sessions`]'s (the `sessions` row a cascade test
//! needs is recorded the same way), and the LAST test is that sibling's
//! `deleting_session_cascades_the_chat_marker` read in the OTHER direction: same
//! fixture, opposite expectation, because a memory is what outlives the chat that
//! learned it.
//!
//! WHY THE KEYS ARE LITERALS AND NOT `space_key`s: every verb here takes the key
//! VERBATIM and the table stores it verbatim, so a test that canonicalised one side
//! would be testing a rule this layer does not have. The production caller derives
//! the key (`Db::chat_session_ids_with_scratchpads_for` shows the shape, through
//! `super::seams::space_key`); what is pinned here is that a second key is a second
//! scope, and no canonicalisation is needed to say so.

use std::path::PathBuf;

use crate::storage::db::*;
use crate::types::SessionInfo;

/// Two workspace keys, named for the two chat installations they stand in for. The
/// point of holding two is the tenant boundary test further down: a key is the
/// ENTIRE scope, so a second key must see an empty store.
const KEY_A: &str = "chat-workspace-alpha";
const KEY_B: &str = "chat-workspace-beta";

fn make_session(id: &str, cwd: &str) -> SessionInfo {
    SessionInfo {
        session_id: id.to_string(),
        cwd: PathBuf::from(cwd),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    }
}

fn open_db(tag: &str) -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-chat-memories-", tag);
    let db = Db::open(&dir.join("t.db")).expect("open db");
    (dir, db)
}

/// The round trip, with all three fields the row carries.
#[test]
fn add_then_list_round_trips_id_body_and_created_at() {
    let (_dir, db) = open_db("roundtrip");

    let added = db
        .add_chat_memory(KEY_A, "the deploy key lives in 1Password")
        .unwrap();

    assert!(added.id > 0, "the row's own id, read back not guessed");
    assert_eq!(
        added.body, "the deploy key lives in 1Password",
        "the verb answers with the row AS WRITTEN, not with the caller's `Ok(())`"
    );
    assert!(added.created_at > 0, "stamped by `now_ms()` at the write");

    let list = db.list_chat_memories(KEY_A).unwrap();
    assert_eq!(
        list,
        vec![ChatMemoryRow {
            id: added.id,
            body: "the deploy key lives in 1Password".to_string(),
            created_at: added.created_at,
        }],
        "the list read carries the same three fields the write answered with"
    );
    // THE WIRE SHAPE, because the panel mirrors this row: `rename_all = "camelCase"`
    // is what `src/lib/tauri/types.ts`'s `ChatMemoryRow` reads, and a rename here
    // is a silent break on the other side of the IPC boundary.
    let json = serde_json::to_value(&list[0]).unwrap();
    assert_eq!(
        serde_json::to_string(&json.get("createdAt").unwrap()).unwrap(),
        serde_json::to_string(&added.created_at).unwrap(),
        "the row serialises as `createdAt`, not `created_at`: {json:?}"
    );
}

/// Newest first — the digest's order (D9) AND the panel's, which is why one query
/// serves both and why the cap evicts in the same order.
#[test]
fn list_chat_memories_is_newest_first() {
    let (_dir, db) = open_db("newest-first");

    db.add_chat_memory(KEY_A, "first").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    db.add_chat_memory(KEY_A, "second").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    db.add_chat_memory(KEY_A, "third").unwrap();

    let bodies = db
        .list_chat_memories(KEY_A)
        .unwrap()
        .into_iter()
        .map(|row| row.body)
        .collect::<Vec<_>>();

    assert_eq!(
        bodies,
        vec!["third", "second", "first"],
        "newest first, so the digest's first row is the memory the user wrote last"
    );
}

/// A whitespace-only body is refused, and the refusal writes NOTHING.
///
/// THE PREMISE IS ASSERTED SEPARATELY: the list is empty BEFORE the refusal, so the
/// "nothing was written" assertion below cannot pass on a store that already held
/// rows the refusal was never asked about.
#[test]
fn a_whitespace_only_body_is_refused_and_nothing_is_written() {
    let (_dir, db) = open_db("blank-refusal");

    assert!(
        db.list_chat_memories(KEY_A).unwrap().is_empty(),
        "the premise: the scope starts empty"
    );

    for body in ["", "   ", "\n\t\r  "] {
        let refused = db
            .add_chat_memory(KEY_A, body)
            .expect_err("a blank memory is not one");
        assert!(
            matches!(refused, DbError::Io(_)),
            "a refusal is a hand-built `DbError::Io`, the existing variant — \
             got {refused:?}"
        );
    }

    assert!(
        db.list_chat_memories(KEY_A).unwrap().is_empty(),
        "a refusal writes NOTHING — the predicate ran before the lock was taken"
    );
}

/// A body over `MAX_CHAT_MEMORY_BYTES` is refused, the message names BOTH figures,
/// and nothing was written.
#[test]
fn a_body_over_the_byte_cap_is_refused_and_nothing_is_written() {
    let (_dir, db) = open_db("oversize-refusal");

    // One byte OVER the cap, so the boundary is the cap and not an off-by-one next
    // to it: `MAX_CHAT_MEMORY_BYTES` itself is admitted by the test after.
    let too_long = "x".repeat(Db::MAX_CHAT_MEMORY_BYTES + 1);
    let refused = db
        .add_chat_memory(KEY_A, &too_long)
        .expect_err("a memory over the cap is not one");
    let message = refused.to_string();
    assert!(
        message.contains(&Db::MAX_CHAT_MEMORY_BYTES.to_string()),
        "the refusal names the cap: {message}"
    );
    assert!(
        message.contains(&(Db::MAX_CHAT_MEMORY_BYTES + 1).to_string()),
        "and the ACTUAL length, so the caller can see how far over it is: {message}"
    );

    assert!(
        db.list_chat_memories(KEY_A).unwrap().is_empty(),
        "a refusal writes NOTHING"
    );

    // THE BOUNDARY ITSELF, admitted: the cap is inclusive, so a caller that lands
    // exactly on it is not refused by an accident of `<` versus `<=`.
    let at_cap = "x".repeat(Db::MAX_CHAT_MEMORY_BYTES);
    db.add_chat_memory(KEY_A, &at_cap)
        .expect("a body exactly at the cap is within it");
    assert_eq!(db.list_chat_memories(KEY_A).unwrap().len(), 1);
}

/// THE CAP, AT THE WRITE, IN ONE LOCK — add thirty and the scope holds the newest
/// twenty, which is the property that makes the digest bounded by multiplication.
#[test]
fn the_scope_never_exceeds_the_row_cap_after_any_number_of_adds() {
    let (_dir, db) = open_db("row-cap");

    // MORE than the cap by a wide margin: an off-by-one in the eviction's `LIMIT`
    // binding, or a `NOT IN` subquery that forgot its `ORDER BY`, shows up here and
    // nowhere else.
    let total = Db::MAX_CHAT_MEMORIES + 10;
    for i in 0..total {
        db.add_chat_memory(KEY_A, &format!("memory {i:03}"))
            .expect("every add is admitted — eviction, not refusal, is the cap");
    }

    let list = db.list_chat_memories(KEY_A).unwrap();
    assert_eq!(
        list.len(),
        Db::MAX_CHAT_MEMORIES,
        "the scope holds exactly the cap, not one row over it"
    );
    let bodies = list
        .iter()
        .map(|row| row.body.as_str())
        .collect::<Vec<&str>>();
    // The survivors are the NEWEST `MAX_CHAT_MEMORIES`, spelled from the constant
    // so the test follows the figure rather than hard-coding a second copy of it.
    let expected = (0..total)
        .rev()
        .take(Db::MAX_CHAT_MEMORIES)
        .map(|i| format!("memory {i:03}"))
        .collect::<Vec<String>>();
    assert_eq!(
        bodies,
        expected.iter().map(String::as_str).collect::<Vec<_>>(),
        "the survivors are the newest {total} memories, in the digest's order"
    );
    assert_eq!(
        bodies.len(),
        Db::MAX_CHAT_MEMORIES,
        "asserted again here so a reader sees the CAP and the ORDER as two \
         separate facts rather than one assertion carrying both"
    );
    assert_eq!(
        bodies[0],
        format!("memory {:03}", total - 1),
        "the newest memory is still FIRST after the eviction — the cap evicts the \
         OLDEST, in the digest's own order"
    );
    assert_eq!(
        bodies[bodies.len() - 1],
        format!("memory {:03}", total - Db::MAX_CHAT_MEMORIES),
        "the oldest SURVIVOR is the row `MAX_CHAT_MEMORIES` back, so exactly the \
         ten oldest went and none of the twenty that stayed"
    );
    assert!(
        !bodies.contains(&"memory 000"),
        "the oldest memories are what the cap evicts, not the newest"
    );
}

/// THE TENANT BOUNDARY AS A TEST: a second workspace key sees an empty list and
/// cannot update or delete the first's rows.
///
/// This is the one that makes the scoping reviewable rather than a paragraph in a
/// header — every verb's `workspace_key` predicate is asserted here, in the
/// direction that matters (D2/D7).
#[test]
fn a_second_workspace_key_sees_an_empty_list_and_cannot_touch_the_firsts_rows() {
    let (_dir, db) = open_db("tenant-boundary");

    let mine = db
        .add_chat_memory(KEY_A, "a fact about installation A")
        .unwrap();

    assert!(
        db.list_chat_memories(KEY_B).unwrap().is_empty(),
        "installation B's store is EMPTY — the scope is the key, not the table"
    );

    // A write under B's key is B's row, and it does not appear in A's list.
    db.add_chat_memory(KEY_B, "a fact about installation B")
        .unwrap();
    assert_eq!(db.list_chat_memories(KEY_A).unwrap().len(), 1);
    assert_eq!(db.list_chat_memories(KEY_B).unwrap().len(), 1);

    // The three verbs that take an id, each with A's row id and B's scope: the row
    // is INVISIBLE, not editable — never "found and rewritten under the wrong key".
    assert_eq!(
        db.update_chat_memory(KEY_B, mine.id, "rewritten by installation B")
            .unwrap(),
        None,
        "a row in another scope is invisible, not editable"
    );
    assert!(
        !db.delete_chat_memory(KEY_B, mine.id).unwrap(),
        "and not deletable from another scope either"
    );
    assert_eq!(
        db.clear_chat_memories(KEY_B).unwrap(),
        1,
        "clearing B removes B's row only"
    );

    let a_after = db.list_chat_memories(KEY_A).unwrap();
    assert_eq!(
        a_after,
        vec![mine],
        "A's row survived every one of B's verbs, byte for byte"
    );
}

/// `update_chat_memory` on a missing id is `None`, and writes nothing.
#[test]
fn updating_a_missing_memory_is_none_and_writes_nothing() {
    let (_dir, db) = open_db("update-missing");

    let missing = 4242;
    assert_eq!(
        db.update_chat_memory(KEY_A, missing, "a body for a row that does not exist")
            .unwrap(),
        None,
        "absence is an answer, not an error — and never a silent insert"
    );

    // The same id once the scope DOES hold rows: still `None`, so the answer is the
    // row's absence and not an accident of an empty table.
    db.add_chat_memory(KEY_A, "an unrelated memory").unwrap();
    assert_eq!(
        db.update_chat_memory(KEY_A, missing, "still nothing")
            .unwrap(),
        None
    );
    assert_eq!(
        db.list_chat_memories(KEY_A).unwrap().len(),
        1,
        "a refused update wrote NOTHING — no row was created by it"
    );

    // And the same TWO refusals as `add_chat_memory`, on the same predicate: an
    // update may not smuggle in a blank or an oversized body.
    let existing = db.list_chat_memories(KEY_A).unwrap().remove(0);
    assert!(
        db.update_chat_memory(KEY_A, existing.id, "   ").is_err(),
        "a whitespace-only body is refused by `update_chat_memory` too"
    );
    let too_long = "x".repeat(Db::MAX_CHAT_MEMORY_BYTES + 1);
    assert!(
        db.update_chat_memory(KEY_A, existing.id, &too_long)
            .is_err(),
        "and so is a body over the cap"
    );
    assert_eq!(
        db.list_chat_memories(KEY_A).unwrap(),
        vec![existing],
        "both refusals left the stored row exactly as it was"
    );
}

/// `delete_chat_memory` is `true` the first time and `false` after.
#[test]
fn delete_chat_memory_is_true_then_false() {
    let (_dir, db) = open_db("delete-twice");

    let row = db
        .add_chat_memory(KEY_A, "a fact worth forgetting")
        .unwrap();

    assert!(
        db.delete_chat_memory(KEY_A, row.id).unwrap(),
        "the first delete removed a row"
    );
    assert!(
        !db.delete_chat_memory(KEY_A, row.id).unwrap(),
        "the second found nothing to remove"
    );
    assert!(db.list_chat_memories(KEY_A).unwrap().is_empty());
}

/// `clear_chat_memories` answers the count it removed and leaves the other scope
/// standing.
#[test]
fn clear_reports_the_count_removed_and_leaves_the_other_scope_intact() {
    let (_dir, db) = open_db("clear-count");

    db.add_chat_memory(KEY_A, "a").unwrap();
    db.add_chat_memory(KEY_A, "b").unwrap();
    db.add_chat_memory(KEY_A, "c").unwrap();
    db.add_chat_memory(KEY_B, "untouched").unwrap();

    assert_eq!(
        db.clear_chat_memories(KEY_A).unwrap(),
        3,
        "the count of ROWS REMOVED, so a caller cannot report a clear it did not see"
    );
    assert_eq!(
        db.clear_chat_memories(KEY_A).unwrap(),
        0,
        "and a second clear removes none"
    );
    assert_eq!(
        db.list_chat_memories(KEY_B).unwrap().len(),
        1,
        "the other scope is intact — the same predicate every verb carries"
    );
}

/// THE DELIBERATE ABSENCE OF THE CASCADE — the inverse of
/// `chat_sessions.rs`'s `deleting_session_cascades_the_chat_marker`, on the same
/// fixture.
///
/// Every neighbouring marker table carries `REFERENCES sessions(id) ON DELETE
/// CASCADE`; this one must not, because a memory is what SURVIVES the chat that
/// learned it. If someone adds the clause, this test is what reddens.
#[test]
fn deleting_a_session_does_not_delete_memories() {
    let (_dir, db) = open_db("no-cascade");

    db.record_session(&make_session("s_chat_mem", "/tmp/chat-workspace"))
        .unwrap();
    db.record_chat_session("s_chat_mem").unwrap();
    let row = db
        .add_chat_memory(KEY_A, "what the chat taught me")
        .unwrap();

    assert!(
        db.chat_session_ids().unwrap().contains("s_chat_mem"),
        "the premise: the marker table really does hold this Session"
    );

    db.delete_session("s_chat_mem").unwrap();

    assert!(
        db.list_chat_memories(KEY_A).unwrap().contains(&row),
        "the memory outlives the chat that learned it — no cascade, and that is \
         the entire feature"
    );
}
