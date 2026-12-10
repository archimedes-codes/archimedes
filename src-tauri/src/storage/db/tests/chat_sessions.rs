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
