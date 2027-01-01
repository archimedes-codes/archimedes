//! The `get_session_history` host verb's cases — the mirror child of
//! `exec/history.rs` (ADR 0113's Mirror rule).
//!
//! The session-context, worktree, and `save_session` cases remain in
//! [`session_context`]. These cases share that module's database and facade
//! fixtures through [`session_fixture`].

use serde_json::json;

use super::session_fixture::{details_of, dir_identity, facaded, record_session, session_db};
use crate::agent::host_tools::{run_with_ctx, SessionContextFacade};

#[tokio::test]
async fn get_session_history_rejects_invalid_limits() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (_dir, db) = session_db("ht-hist-limit-", "s1", &identity);
    let data = _dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let facade = SessionContextFacade::for_test(db.clone(), data);

    // Missing session_id.
    let err = run_with_ctx(
        &facaded(&db, facade.clone()),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "limit": 10 }),
    )
    .await
    .expect_err("missing session_id must be refused");
    assert!(!err.is_empty());

    // Invalid limits (with a valid session_id).
    for params in [
        json!({ "session_id": "s1", "limit": 0 }),
        json!({ "session_id": "s1", "limit": -1 }),
        json!({ "session_id": "s1", "limit": 100000 }),
    ] {
        let err = run_with_ctx(
            &facaded(&db, facade.clone()),
            Some("s1"),
            false,
            "get_session_history",
            params.clone(),
        )
        .await
        .expect_err("an invalid or unbounded limit must be refused");
        assert!(!err.is_empty(), "params: {params}");
    }
}

#[tokio::test]
async fn get_session_history_refuses_other_space_target() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let other_identity = std::env::temp_dir().join("archimedes-ht-context-other-space");
    std::fs::create_dir_all(&other_identity).expect("other identity dir");
    let (dir, db) = session_db("ht-hist-space-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");

    // A session in a DIFFERENT Space.
    db.record_session(&crate::types::SessionInfo {
        session_id: "s2".to_string(),
        cwd: other_identity.clone(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record s2");

    let facade = SessionContextFacade::for_test(db.clone(), data);
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "limit": 10 }),
    )
    .await
    .expect_err("a different-Space target must be refused");
    assert!(err.contains("different Space") || err.contains("different-space"));
}

#[tokio::test]
async fn get_session_history_refuses_subagent_target() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-hist-sub-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");

    // A subagent session in the SAME Space.
    db.record_session(&crate::types::SessionInfo {
        session_id: "child".to_string(),
        cwd: identity.clone(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: true,
    })
    .expect("record child");

    let facade = SessionContextFacade::for_test(db.clone(), data);
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "child", "limit": 10 }),
    )
    .await
    .expect_err("a subagent target must be refused");
    assert!(err.contains("Subagent") || err.contains("subagent"));
}

#[tokio::test]
async fn get_session_history_refuses_archived_target() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-hist-arch-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");

    // An archived session in the SAME Space.
    db.record_session(&crate::types::SessionInfo {
        session_id: "s2".to_string(),
        cwd: identity.clone(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record s2");
    db.set_session_archived("s2", true).expect("archive s2");

    let facade = SessionContextFacade::for_test(db.clone(), data);
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "limit": 10 }),
    )
    .await
    .expect_err("an archived target must be refused");
    assert!(err.contains("archived") || err.contains("hidden"));
}

#[tokio::test]
async fn get_session_history_returns_bounded_single_session_rows() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-hist-page-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");

    // A second visible session in the SAME Space, with transcript rows.
    db.record_session(&crate::types::SessionInfo {
        session_id: "s2".to_string(),
        cwd: identity.clone(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record s2");
    for i in 0..5 {
        db.record_message(
            "s2",
            "agent-text",
            Some(&format!("msg-{i}")),
            &format!("{{\"text\":\"msg-{i}\"}}"),
        )
        .expect("record message");
    }

    let facade = SessionContextFacade::for_test(db.clone(), data);
    let result = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "limit": 2 }),
    )
    .await
    .expect("get_session_history over the host-tool path");

    assert!(!result.is_error);
    let history = details_of(&result)["sessionHistory"].clone();
    assert_eq!(history["sessionId"], "s2");
    let rows = history["rows"].as_array().expect("actual transcript rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["messageKey"], "msg-3");
    assert_eq!(rows[0]["payload"], "{\"text\":\"msg-3\"}");
    assert!(history["hasMore"].as_bool().expect("hasMore"));
    assert!(history["nextCursor"].is_number());
}

#[tokio::test]
async fn get_session_history_tail_returns_last_n_rows() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-hist-tail-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");

    db.record_session(&crate::types::SessionInfo {
        session_id: "s2".to_string(),
        cwd: identity.clone(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record s2");
    for i in 0..10 {
        db.record_message(
            "s2",
            "agent-text",
            Some(&format!("msg-{i}")),
            &format!("{{\"text\":\"msg-{i}\"}}"),
        )
        .expect("record message");
    }

    let facade = SessionContextFacade::for_test(db.clone(), data);
    let result = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "tail": 3 }),
    )
    .await
    .expect("get_session_history tail over the host-tool path");

    assert!(!result.is_error);
    let history = details_of(&result)["sessionHistory"].clone();
    let rows = history["rows"].as_array().expect("actual transcript rows");
    assert_eq!(rows.len(), 3);
    let keys: Vec<&str> = rows
        .iter()
        .map(|row| row["messageKey"].as_str().expect("message key"))
        .collect();
    assert_eq!(keys, ["msg-7", "msg-8", "msg-9"]);
    assert!(history["hasMore"].as_bool().expect("hasMore"));
    assert_eq!(history["nextCursor"], rows[0]["id"]);
}

#[tokio::test]
async fn get_session_history_before_id_cursor_pages_older_rows() {
    let identity = dir_identity();
    std::fs::create_dir_all(&identity).expect("identity dir");
    let (dir, db) = session_db("ht-hist-cursor-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");

    db.record_session(&crate::types::SessionInfo {
        session_id: "s2".to_string(),
        cwd: identity.clone(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record s2");
    for i in 0..10 {
        db.record_message(
            "s2",
            "agent-text",
            Some(&format!("msg-{i}")),
            &format!("{{\"text\":\"msg-{i}\"}}"),
        )
        .expect("record message");
    }

    let facade = SessionContextFacade::for_test(db.clone(), data.clone());
    // First page: get the newest 3 rows.
    let first = run_with_ctx(
        &facaded(&db, facade.clone()),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "limit": 3 }),
    )
    .await
    .expect("first page");
    assert!(!first.is_error);
    let first_history = details_of(&first)["sessionHistory"].clone();
    let first_rows = first_history["rows"].as_array().expect("first page rows");
    assert_eq!(first_rows.len(), 3);
    assert_eq!(first_rows[0]["messageKey"], "msg-7");
    assert_eq!(first_rows[2]["messageKey"], "msg-9");
    assert_eq!(first_history["nextCursor"], first_rows[0]["id"]);
    assert!(first_history["hasMore"].as_bool().expect("hasMore"));

    let second = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "limit": 3, "before_id": first_history["nextCursor"] }),
    )
    .await
    .expect("second page");
    assert!(!second.is_error);
    let second_history = details_of(&second)["sessionHistory"].clone();
    let second_rows = second_history["rows"].as_array().expect("second page rows");
    assert_eq!(second_rows.len(), 3);
    assert_eq!(second_rows[0]["messageKey"], "msg-4");
    assert_eq!(second_rows[2]["messageKey"], "msg-6");
    assert_eq!(second_history["nextCursor"], second_rows[0]["id"]);
}

#[tokio::test]
async fn get_session_history_start_windows_forward_and_reports_next_start() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-hist-start-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    record_session(&db, "s2", &identity, false);
    for i in 0..5 {
        db.record_message("s2", "agent-text", Some(&format!("msg-{i}")), "{}")
            .expect("record message");
    }
    let facade = SessionContextFacade::for_test(db.clone(), data);
    let result = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "start": 1, "limit": 2 }),
    )
    .await
    .expect("forward window");
    let history = details_of(&result)["sessionHistory"].clone();
    let rows = history["rows"].as_array().expect("window rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["messageKey"], "msg-1");
    assert_eq!(rows[1]["messageKey"], "msg-2");
    assert_eq!(history["nextStart"], 3);
    assert!(history["nextCursor"].is_null());
    assert!(history["hasMore"].as_bool().expect("hasMore"));
}

#[tokio::test]
async fn get_session_history_refuses_conflicting_paging_modes() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-hist-modes-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    record_session(&db, "s2", &identity, false);
    let facade = SessionContextFacade::for_test(db.clone(), data);
    let err = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "tail": 2, "before_id": 10 }),
    )
    .await
    .expect_err("conflicting modes must be refused");
    assert!(err.contains("choose one history mode"));
}

#[tokio::test]
async fn get_session_history_rejects_conflicting_aliases_and_invalid_cursors() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-hist-alias-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    record_session(&db, "s2", &identity, false);
    for i in 0..5 {
        db.record_message("s2", "agent-text", Some(&format!("msg-{i}")), "{}")
            .expect("record message");
    }
    let facade = SessionContextFacade::for_test(db.clone(), data);

    for params in [
        json!({ "session_id": "s2", "before_id": 10, "end": 11 }),
        json!({ "session_id": "s2", "end": 10, "before": 11 }),
        json!({ "session_id": "s2", "start": 1, "offset": 2 }),
        json!({ "session_id": "s2", "before_id": 0 }),
        json!({ "session_id": "s2", "end": -1 }),
    ] {
        let err = run_with_ctx(
            &facaded(&db, facade.clone()),
            Some("s1"),
            false,
            "get_session_history",
            params.clone(),
        )
        .await
        .expect_err("conflicting aliases and non-positive cursors must be refused");
        assert!(!err.is_empty(), "params: {params}");
    }
}

#[tokio::test]
async fn get_session_history_treats_null_aliases_as_absent() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-hist-null-alias-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    record_session(&db, "s2", &identity, false);
    for i in 0..5 {
        db.record_message("s2", "agent-text", Some(&format!("msg-{i}")), "{}")
            .expect("record message");
    }
    let facade = SessionContextFacade::for_test(db.clone(), data);

    let before = run_with_ctx(
        &facaded(&db, facade.clone()),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "before_id": null, "end": null, "before": 3, "limit": 2 }),
    )
    .await
    .expect("a null primary and first alias fall through to the remaining alias");
    let before_details = details_of(&before);
    let before_rows = before_details["sessionHistory"]["rows"]
        .as_array()
        .expect("before rows");
    assert_eq!(before_rows.len(), 2);
    assert_eq!(before_rows[0]["messageKey"], "msg-0");
    assert_eq!(before_rows[1]["messageKey"], "msg-1");

    let forward = run_with_ctx(
        &facaded(&db, facade),
        Some("s1"),
        false,
        "get_session_history",
        json!({ "session_id": "s2", "start": null, "offset": 1, "limit": 2 }),
    )
    .await
    .expect("a null primary falls through to the remaining offset alias");
    let forward_details = details_of(&forward);
    let forward_rows = forward_details["sessionHistory"]["rows"]
        .as_array()
        .expect("forward rows");
    assert_eq!(forward_rows.len(), 2);
    assert_eq!(forward_rows[0]["messageKey"], "msg-1");
    assert_eq!(forward_rows[1]["messageKey"], "msg-2");
}

#[tokio::test]
async fn get_session_history_omits_continuation_metadata_on_terminal_pages() {
    let identity = dir_identity();
    let (dir, db) = session_db("ht-hist-terminal-", "s1", &identity);
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    record_session(&db, "s2", &identity, false);
    for i in 0..5 {
        db.record_message("s2", "agent-text", Some(&format!("msg-{i}")), "{}")
            .expect("record message");
    }
    let facade = SessionContextFacade::for_test(db.clone(), data);

    for params in [
        json!({ "session_id": "s2", "limit": 2, "before_id": 3 }),
        json!({ "session_id": "s2", "tail": 5 }),
        json!({ "session_id": "s2", "start": 3, "limit": 2 }),
    ] {
        let result = run_with_ctx(
            &facaded(&db, facade.clone()),
            Some("s1"),
            false,
            "get_session_history",
            params.clone(),
        )
        .await
        .expect("terminal page");
        let history = details_of(&result)["sessionHistory"].clone();
        assert_eq!(history["hasMore"], false, "params: {params}");
        assert!(
            history["nextCursor"].is_null(),
            "params: {params}, history: {history}"
        );
        assert!(
            history["nextStart"].is_null(),
            "params: {params}, history: {history}"
        );
    }
}
