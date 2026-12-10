//! Tests for `db/chat_sessions.rs` — the Chat tenant's marker table: the
//! round trip (with the title join), the id set the tenant filter reads, the
//! `ON DELETE CASCADE` on `sessions`, and the idempotence of a re-record.
//!
//! The shape mirrors [`task_assistant`]: the marker lives in `archimedes.db`
//! beside the row it describes, so it cannot outlive it and needs no hand-written
//! cleanup. What Chat has and Task Assistant does not is NO `space_path` — a Chat
//! session's private directory is its `cwd`, and the tenant filter (see
//! [`tenant_filter`]) is what turns that into an exclusion.

use std::path::PathBuf;

use crate::storage::db::*;
use crate::types::SessionInfo;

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

#[test]
fn record_and_list_round_trip_carries_the_title() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-chat-", "roundtrip");
    let db = Db::open(&dir.join("t.db")).expect("open db");

    db.record_session(&make_session("s_c1", "/tmp/chat-workspace"))
        .unwrap();
    db.record_session(&make_session("s_c2", "/tmp/chat-workspace"))
        .unwrap();
    db.record_session(&make_session("s_coding", "/tmp/space-a"))
        .unwrap();
    db.set_session_title("s_c1", "Summarise the attached thread")
        .unwrap();

    // `s_c1` first, then `s_c2`: the list is newest-first, so `s_c2` leads.
    db.record_chat_session("s_c1").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    db.record_chat_session("s_c2").unwrap();

    let list = db.list_chat_sessions().unwrap();
    assert_eq!(
        list.iter()
            .map(|r| r.session_id.as_str())
            .collect::<Vec<_>>(),
        vec!["s_c2", "s_c1"],
        "newest first, and a Session with no marker row is absent"
    );
    assert_eq!(
        list[1].title.as_deref(),
        Some("Summarise the attached thread"),
        "the title rides the LEFT JOIN on `sessions`"
    );
    assert_eq!(list[0].title, None);
    assert!(list[0].created_at >= list[1].created_at);
    assert!(list[0].created_at > 0);
}

#[test]
fn chat_session_ids_lists_every_chat_session_and_nothing_else() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-chat-", "ids");
    let db = Db::open(&dir.join("t.db")).expect("open db");

    db.record_session(&make_session("s_c1", "/tmp/chat-workspace"))
        .unwrap();
    db.record_session(&make_session("s_c2", "/tmp/chat-workspace"))
        .unwrap();
    db.record_session(&make_session("s_coding", "/tmp/space-a"))
        .unwrap();
    db.record_task_assistant_session("s_coding", "/tmp/space-a")
        .unwrap();

    assert!(db.chat_session_ids().unwrap().is_empty());

    db.record_chat_session("s_c1").unwrap();
    db.record_chat_session("s_c2").unwrap();

    let ids = db.chat_session_ids().unwrap();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains("s_c1"));
    assert!(ids.contains("s_c2"));
    assert!(
        !ids.contains("s_coding"),
        "a Task Assistant session is not a Chat session — the two tenants' \
         marker sets are disjoint facts, not one set"
    );
}

#[test]
fn deleting_session_cascades_the_chat_marker() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-chat-", "cascade");
    let db = Db::open(&dir.join("t.db")).expect("open db");

    db.record_session(&make_session("s_chat", "/tmp/chat-workspace"))
        .unwrap();
    db.record_chat_session("s_chat").unwrap();
    assert!(db.chat_session_ids().unwrap().contains("s_chat"));

    db.delete_session("s_chat").unwrap();

    assert!(!db.chat_session_ids().unwrap().contains("s_chat"));
    assert!(db.list_chat_sessions().unwrap().is_empty());
}

#[test]
fn re_recording_a_chat_session_does_not_move_it() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-chat-", "rerecord");
    let db = Db::open(&dir.join("t.db")).expect("open db");

    db.record_session(&make_session("s_old", "/tmp/chat-workspace"))
        .unwrap();
    db.record_session(&make_session("s_new", "/tmp/chat-workspace"))
        .unwrap();

    db.record_chat_session("s_old").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    db.record_chat_session("s_new").unwrap();
    let before = db.list_chat_sessions().unwrap();
    let first_created = before[0].created_at;
    let second_created = before[1].created_at;
    assert_ne!(
        first_created, second_created,
        "the fixture must produce two DISTINCT timestamps, or the assertion \
         below passes for a clock that cannot tell them apart"
    );

    // Resume the OLDER session: the marker is re-recorded, and the list must not
    // reorder — a resume is not a creation, and a session that jumped to the top
    // of the list on resume would silently rewrite the user's ordering.
    db.record_chat_session("s_old").unwrap();

    let after = db.list_chat_sessions().unwrap();
    assert_eq!(
        after, before,
        "a re-record keeps the row's own `created_at` — the ON CONFLICT arm \
         re-states the stored value rather than taking `excluded`"
    );
    assert_eq!(db.chat_session_ids().unwrap().len(), 2);
}

#[test]
fn list_chat_sessions_carries_the_sessions_archived_flag() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-chat-", "archived");
    let db = Db::open(&dir.join("t.db")).expect("open db");

    db.record_session(&make_session("s_active", "/tmp/chat-workspace"))
        .unwrap();
    db.record_session(&make_session("s_arch", "/tmp/chat-workspace"))
        .unwrap();
    db.record_chat_session("s_active").unwrap();
    db.record_chat_session("s_arch").unwrap();

    assert!(db.list_chat_sessions().unwrap().iter().all(|r| !r.archived));

    db.set_session_archived("s_arch", true).unwrap();
    let list = db.list_chat_sessions().unwrap();
    let arch_row = list.iter().find(|r| r.session_id == "s_arch").unwrap();
    let active_row = list.iter().find(|r| r.session_id == "s_active").unwrap();
    assert!(arch_row.archived);
    assert!(!active_row.archived);

    db.set_session_archived("s_arch", false).unwrap();
    assert!(db.list_chat_sessions().unwrap().iter().all(|r| !r.archived));
}

/// THE SQL HALF OF THE PUSH'S TENANT SCOPE (Greptile #271, the second half of D2).
///
/// `chat_session_ids_with_scratchpads` used to take NO argument and union in
/// `scratchpad_session_ids` — `SELECT session_id FROM scratchpad_sessions` with no
/// predicate — so EVERY Space Scratchpad's marker joined the Chat tenant and the
/// Settings push replaced that Worker's GLOBAL `file_policy` with `settings.chat`'s.
/// The fix filters by the workspace the Chat Scratchpad claimed its marker with, and
/// the two halves of that filter are what this test pins: the Chat workspace's
/// marker is IN, and a Space Scratchpad's marker in a DIFFERENT directory is OUT.
///
/// The unfiltered read is asserted FIRST as the premise. Without it this test would
/// pass on a table that held no Space Scratchpad at all — absence from a set that
/// was never populated proves nothing.
///
/// WHY HERE AND NOT ONLY THROUGH `push_config_update`: the routing test
/// (`agent/session/tests/chat_settings.rs`'s
/// `push_config_update_leaves_a_space_scratchpad_on_the_global_policy`) proves the
/// CONSEQUENCE at the push, but it does so through a fixture whose Chat Scratchpad
/// and Space Scratchpad happen to differ in path. This test pins the predicate
/// itself, so a future edit that drops the `WHERE` reddens here even if the push
/// fixture is rewritten.
#[test]
fn the_scratchpad_half_of_the_push_union_is_scoped_to_one_workspace() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-chat-", "scratchpad-scope");
    let db = Db::open(&dir.join("t.db")).expect("open db");

    // A real Chat workspace and a real Space directory, so `space_key`'s
    // `canonicalize` resolves both and the stored keys are the canonical spellings
    // `claim_scratchpad_session` would write.
    let app_data = dir.join("appdata");
    // `chat-workspace` is spelled as a LITERAL on purpose. The production verb
    // (`Db::chat_session_ids_with_scratchpads_for`) spells it too, and it CANNOT
    // import the module that owns the constant — `agent`'s `mod session;` is
    // private, so a fixture reading `CHAT_WORKSPACE_DIR_NAME` would agree with the
    // constant while the verb still drifted. The literal is what makes this test
    // read the verb's own spelling; the pin that ties the two together lives in
    // `agent/session/tests/chat_settings.rs`, which can reach both.
    let workspace = app_data.join("chat-workspace");
    let space = dir.join("space");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&space).unwrap();

    let workspace_str = workspace.display().to_string();
    let space_str = space.display().to_string();
    db.record_session(&make_session("s_chat_pad", &workspace_str))
        .unwrap();
    db.record_session(&make_session("s_space_pad", &space_str))
        .unwrap();
    db.record_session(&make_session("s_chat_listed", &workspace_str))
        .unwrap();

    // Both markers, each in the directory its own tenant started it in — the shape
    // `start_chat_scratchpad_session` and `start_scratchpad_session` leave behind.
    // CLAIMED, not merely recorded: the caller's path is the one under test, so the
    // claim is what pins that the stored key is the canonical spelling.
    db.claim_scratchpad_session("s_chat_pad", &workspace_str)
        .unwrap();
    db.claim_scratchpad_session("s_space_pad", &space_str)
        .unwrap();
    db.record_chat_session("s_chat_listed").unwrap();

    // THE PREMISE: the unfiltered read sees BOTH markers.
    let all = db.scratchpad_session_ids().unwrap();
    assert!(
        all.contains("s_chat_pad") && all.contains("s_space_pad"),
        "premise: `scratchpad_sessions` holds one Chat and one Space marker — the table \
         an UNFILTERED union extended from: {all:?}"
    );

    // THE PRODUCTION ENTRY POINT, which spells the workspace dir itself because
    // `agent::session` is PRIVATE and it cannot import the constant above.
    let production_ids = db
        .chat_session_ids_with_scratchpads_for(&app_data)
        .expect("the production entry point reads");
    assert!(
        production_ids.contains("s_chat_pad")
            && production_ids.contains("s_chat_listed")
            && !production_ids.contains("s_space_pad"),
        "the PRODUCTION entry point derives the SAME key and lands the same two Chat rows: \
         {production_ids:?}"
    );

    let key_only = std::fs::canonicalize(&workspace)
        .expect("the workspace canonicalizes in this fixture")
        .display()
        .to_string();
    assert_eq!(
        production_ids.len(),
        db.chat_session_ids_with_scratchpads(&key_only)
            .expect("the same read through the primitive")
            .len(),
        "the derived key and the canonical workspace path are the SAME key — a mismatch \
         here is the silent-empty-set failure"
    );
    let ids = db
        .chat_session_ids_with_scratchpads(&key_only)
        .expect("the scoped union reads");
    assert!(
        ids.contains("s_chat_pad"),
        "the Chat Scratchpad's marker is IN the Chat tenant — this is the D2 fix, and a \
         key derivation that missed it would silently empty the set: {ids:?}"
    );
    assert!(
        ids.contains("s_chat_listed"),
        "a listed Chat session is still in the tenant — the union is additive, not a \
         replacement of `chat_session_ids`: {ids:?}"
    );
    assert_eq!(
        ids.len(),
        2,
        "and NOTHING else: exactly the two Chat rows, so the Space Scratchpad did not \
         join. A third member is a Space Scratchpad leaking into the scoped branch"
    );
    assert!(
        !ids.contains("s_space_pad"),
        "a Space Scratchpad runs the GLOBAL `file_policy` by design, so it must NOT be in \
         the Chat tenant's pushed set: {ids:?}"
    );
    // THE PER-VERB HALF: the scoped read alone is the marker filter, so the raw
    // unfiltered verb still answers for every Space (the sidebar exclusion reads
    // it) while this one answers for one workspace only.
    assert_eq!(
        db.chat_scratchpad_session_ids(&key_only)
            .expect("the scoped marker read"),
        ["s_chat_pad".to_string()].into_iter().collect(),
        "the scoped verb is the marker filter on its own, with no `chat_sessions` rows"
    );
}
