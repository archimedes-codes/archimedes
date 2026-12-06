//! Tests for `db/task_assistant.rs` — per-Space Task Assistant sidecar session
//! tracking, space isolation, title join, and `ON DELETE CASCADE` on `sessions`.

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
fn record_list_lookup_and_ids_roundtrip_per_space() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-ta-", "roundtrip");
    let db = Db::open(&dir.join("t.db")).expect("open db");

    db.record_session(&make_session("s_a1", "/tmp/space-a"))
        .unwrap();
    db.record_session(&make_session("s_a2", "/tmp/space-a"))
        .unwrap();
    db.record_session(&make_session("s_b1", "/tmp/space-b"))
        .unwrap();
    db.record_session(&make_session("s_coding", "/tmp/space-a"))
        .unwrap();
    db.set_session_title("s_a1", "Scope onboarding tickets")
        .unwrap();

    db.record_task_assistant_session("s_a1", "/tmp/space-a")
        .unwrap();
    db.record_task_assistant_session("s_a2", "/tmp/space-a")
        .unwrap();
    db.record_task_assistant_session("s_b1", "/tmp/space-b")
        .unwrap();

    let a_list = db.list_task_assistant_sessions("/tmp/space-a").unwrap();
    assert_eq!(a_list.len(), 2);
    let a_ids: Vec<&str> = a_list.iter().map(|r| r.session_id.as_str()).collect();
    assert!(a_ids.contains(&"s_a1"));
    assert!(a_ids.contains(&"s_a2"));
    let s_a1 = a_list.iter().find(|r| r.session_id == "s_a1").unwrap();
    assert_eq!(s_a1.title.as_deref(), Some("Scope onboarding tickets"));

    let b_list = db.list_task_assistant_sessions("/tmp/space-b").unwrap();
    assert_eq!(b_list.len(), 1);
    assert_eq!(b_list[0].session_id, "s_b1");
    assert_eq!(b_list[0].title, None);

    let all_ids = db.task_assistant_session_ids().unwrap();
    assert_eq!(all_ids.len(), 3);
    assert!(all_ids.contains("s_a1"));
    assert!(all_ids.contains("s_a2"));
    assert!(all_ids.contains("s_b1"));
    assert!(!all_ids.contains("s_coding"));

    assert_eq!(
        db.task_assistant_session_space("s_a1").unwrap().as_deref(),
        Some("/tmp/space-a")
    );
    assert_eq!(db.task_assistant_session_space("s_coding").unwrap(), None);
}

#[test]
fn deleting_session_cascades_task_assistant_marker() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-ta-", "cascade");
    let db = Db::open(&dir.join("t.db")).expect("open db");

    db.record_session(&make_session("s_ta", "/tmp/space-a"))
        .unwrap();
    db.record_task_assistant_session("s_ta", "/tmp/space-a")
        .unwrap();
    assert!(db.task_assistant_session_ids().unwrap().contains("s_ta"));

    db.delete_session("s_ta").unwrap();

    assert!(!db.task_assistant_session_ids().unwrap().contains("s_ta"));
    assert!(db
        .list_task_assistant_sessions("/tmp/space-a")
        .unwrap()
        .is_empty());
}
