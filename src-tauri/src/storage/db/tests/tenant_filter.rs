//! Tests for `db/tenant_filter.rs` — the ONE generic narrowed-tenant exclusion.
//!
//! Two shipped surfaces have to agree on which Sessions a narrowed tenant owns:
//! `SessionManager::list_sessions`, whose rows CARRY their `cwd`, and
//! `commands/history.rs::session_recency_rows_filtered`, whose `SessionRecency`
//! rows do not. So the module has two filters and one resolver between them, and
//! this file exercises all three plus the `cwd_matches` spelling rule they share.
//!
//! The filters are hand-built here — that is the point of the split: the mechanism
//! knows nothing about engines, mailboxes or chat workspaces (it is deliberately
//! tenant-blind), so it needs no engine to test. Task 7 builds the same values at both
//! call sites.

use std::collections::HashSet;
use std::path::PathBuf;

use crate::storage::db::tenant_filter::{
    apply_tenant_exclusions, apply_tenant_exclusions_by_cwd, cwd_matches, fold_cwd_exclusions,
};
use crate::storage::db::{Db, SessionRecency, SessionRow, TenantFilter};
use crate::types::SessionInfo;

fn make_session(id: &str, cwd: &str, is_subagent: bool) -> SessionInfo {
    SessionInfo {
        session_id: id.to_string(),
        cwd: PathBuf::from(cwd),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent,
    }
}

/// The row type the `list_sessions` surface filters, built by the crate's OWN
/// mapper from a real `SELECT` off a real `sessions` table — so a test row cannot
/// drift from the shape production hands the filter (`id` + `cwd` and the eight
/// columns around them).
///
/// `list_sessions` orders by `sort_order`, which `record_session` assigns in
/// insertion order, so the rows come back in the order they were asked for.
fn session_rows(specs: &[(&str, &str)]) -> Vec<SessionRow> {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-tenant-", "rows");
    let db = Db::open(&dir.join("t.db")).expect("open db");
    for (id, cwd) in specs {
        db.record_session(&make_session(id, cwd, false)).unwrap();
    }
    db.list_sessions(true).unwrap()
}

fn recency(session_id: &str) -> SessionRecency {
    SessionRecency {
        session_id: session_id.to_string(),
        last_active_at: 1,
        sort_order: 0,
    }
}

fn ids_of(rows: &[SessionRow]) -> Vec<&str> {
    rows.iter().map(|r| r.id.as_str()).collect()
}

/// The owned form, for a test that must snapshot the ids BEFORE a `&mut` filter
/// call and compare them AFTER it: `ids_of` borrows the rows, so its return value
/// cannot outlive the borrow the filter needs.
fn owned_ids_of(rows: &[SessionRow]) -> Vec<String> {
    rows.iter().map(|r| r.id.clone()).collect()
}

fn recency_ids(rows: &[SessionRecency]) -> Vec<&str> {
    rows.iter().map(|r| r.session_id.as_str()).collect()
}

fn ids(ids: &[&str]) -> HashSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

#[test]
fn an_empty_filter_list_is_a_no_op() {
    let mut rows = session_rows(&[("s_a", "/tmp/space-a"), ("s_b", "/tmp/space-b")]);
    let before = owned_ids_of(&rows);

    apply_tenant_exclusions_by_cwd(
        &mut rows,
        &[],
        |r: &SessionRow| r.id.as_str(),
        |r: &SessionRow| r.cwd.as_str(),
    );
    assert_eq!(
        owned_ids_of(&rows),
        before,
        "no filters at all excludes nobody — an unwired tenant must not empty \
         the list"
    );

    let mut recency_rows = vec![recency("s_a"), recency("s_b")];
    apply_tenant_exclusions(&mut recency_rows, &[], |r: &SessionRecency| {
        r.session_id.as_str()
    });
    assert_eq!(recency_ids(&recency_rows), vec!["s_a", "s_b"]);
}

#[test]
fn ids_are_excluded() {
    let mut rows = session_rows(&[
        ("s_chat", "/tmp/chat-workspace"),
        ("s_coding", "/tmp/space-a"),
    ]);
    let filter = TenantFilter {
        session_ids: ids(&["s_chat"]),
        cwd_keys: None,
    };

    apply_tenant_exclusions_by_cwd(
        &mut rows,
        &[filter],
        |r: &SessionRow| r.id.as_str(),
        |r: &SessionRow| r.cwd.as_str(),
    );

    assert_eq!(ids_of(&rows), vec!["s_coding"]);
}

#[test]
fn a_matching_cwd_is_excluded_even_with_no_id() {
    // The window the `cwd` backstop exists for: the `sessions` row is written and
    // the marker row is not (a crash between the two), so the id set is EMPTY and
    // the only evidence left is where the Session runs.
    let mut rows = session_rows(&[
        ("s_orphan", "/tmp/chat-workspace"),
        ("s_coding", "/tmp/space-a"),
    ]);
    let filter = TenantFilter {
        session_ids: HashSet::new(),
        cwd_keys: Some(vec!["/tmp/chat-workspace".to_string()]),
    };

    apply_tenant_exclusions_by_cwd(
        &mut rows,
        &[filter],
        |r: &SessionRow| r.id.as_str(),
        |r: &SessionRow| r.cwd.as_str(),
    );

    assert_eq!(ids_of(&rows), vec!["s_coding"]);
}

#[test]
fn filters_compose_across_tenants() {
    let mut rows = session_rows(&[
        ("s_chat", "/tmp/chat-workspace"),
        ("s_mail", "/tmp/mail-workspace"),
        ("s_coding", "/tmp/space-a"),
    ]);
    let chat = TenantFilter {
        session_ids: ids(&["s_chat"]),
        // No private directory on the chat filter here: the row it owns is
        // excluded on its ID ALONE, which is what proves the filters are ANDed
        // across tenants rather than one tenant's evidence standing in for
        // another's.
        cwd_keys: None,
    };
    let mail = TenantFilter {
        session_ids: HashSet::new(),
        cwd_keys: Some(vec!["/tmp/mail-workspace".to_string()]),
    };

    apply_tenant_exclusions_by_cwd(
        &mut rows,
        &[chat, mail],
        |r: &SessionRow| r.id.as_str(),
        |r: &SessionRow| r.cwd.as_str(),
    );

    assert_eq!(ids_of(&rows), vec!["s_coding"]);
}

#[test]
fn a_tenant_with_no_cwd_keys_excludes_nobody_by_cwd() {
    // `cwd_keys: None` is a Space-scoped tenant: its cwd IS a real Space, so
    // excluding by cwd would hide the user's own work. An EMPTY `Vec` is the other
    // no-op spelling (a tenant with a private directory that does not resolve on
    // disk) and must behave the same way — a filter that emptied the list when its
    // own store was missing would turn "not configured" into "nothing to show".
    for keys in [None, Some(vec![])] {
        let mut rows = session_rows(&[("s_a", "/tmp/space-a"), ("s_b", "/tmp/space-b")]);
        let before = owned_ids_of(&rows);
        let filter = TenantFilter {
            session_ids: HashSet::new(),
            cwd_keys: keys.clone(),
        };

        apply_tenant_exclusions_by_cwd(
            &mut rows,
            &[filter],
            |r: &SessionRow| r.id.as_str(),
            |r: &SessionRow| r.cwd.as_str(),
        );

        assert_eq!(
            owned_ids_of(&rows),
            before,
            "`cwd_keys: {keys:?}` excludes nobody"
        );
    }
}

#[test]
fn cwd_matching_is_exact_not_prefix() {
    assert!(cwd_matches(
        &["/tmp/chat-workspace".to_string()],
        "/tmp/chat-workspace"
    ));
    assert!(
        !cwd_matches(
            &["/tmp/chat-workspace".to_string()],
            "/tmp/chat-workspace-2"
        ),
        "a prefix match would hide every Space whose path merely STARTS WITH the \
         private directory's spelling"
    );
    assert!(!cwd_matches(
        &["/tmp/chat-workspace".to_string()],
        "/tmp/chat"
    ));
    assert!(!cwd_matches(&[], "/tmp/chat-workspace"));
    // Both spellings a tenant may carry (the raw and the canonicalised form of one
    // directory) match, and the row still has to BE one of them exactly.
    let both = vec![
        "/tmp/chat-workspace".to_string(),
        "C:\\tmp\\chat-workspace".to_string(),
    ];
    assert!(cwd_matches(&both, "C:\\tmp\\chat-workspace"));
    assert!(!cwd_matches(&both, "C:\\tmp\\chat-workspace\\sub"));
}

#[test]
fn apply_tenant_exclusions_drops_ids_on_a_row_type_with_no_cwd() {
    // The recency surface's row type: `SessionRecency` carries `session_id`,
    // `last_active_at`, `sort_order` and NOTHING else, so once
    // `fold_cwd_exclusions` has resolved whatever cwd evidence exists, a plain
    // id-only `retain` is the complete filter.
    let mut rows = vec![recency("s_ta"), recency("s_mail"), recency("s_coding")];
    let filters = [
        TenantFilter {
            session_ids: ids(&["s_ta"]),
            cwd_keys: None,
        },
        TenantFilter {
            session_ids: ids(&["s_mail"]),
            cwd_keys: Some(vec!["/tmp/mail-workspace".to_string()]),
        },
    ];

    apply_tenant_exclusions(&mut rows, &filters, |r: &SessionRecency| {
        r.session_id.as_str()
    });

    assert_eq!(recency_ids(&rows), vec!["s_coding"]);
}

/// Opens a real `Db` with one ordinary Session, one Session in the private
/// workspace (marker row ABSENT — the cwd backstop is what must catch it), and one
/// SUBAGENT Session inside that same workspace.
///
/// Returns `(db, the private workspace's cwd spelling, the subagent's id)`.
fn seed_private_workspace_db(dir: &crate::test_support::ScratchDir) -> (Db, String, &'static str) {
    let db = Db::open(&dir.join("t.db")).expect("open db");
    let private = dir.join("private-workspace");
    let private_key = private.display().to_string();

    db.record_session(&make_session("s_coding", "/tmp/space-a", false))
        .unwrap();
    db.record_session(&make_session("s_orphan", &private_key, false))
        .unwrap();
    db.record_session(&make_session(
        "s_sub",
        &format!("{private_key}/subagent"),
        true,
    ))
    .unwrap();

    (db, private_key, "s_sub")
}

#[test]
fn fold_cwd_exclusions_resolves_a_private_workspaces_cwd_into_ids() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-tenant-", "fold");
    let (db, private_key, _) = seed_private_workspace_db(&dir);

    let mut filters = vec![TenantFilter {
        session_ids: HashSet::new(),
        cwd_keys: Some(vec![private_key]),
    }];
    fold_cwd_exclusions(&db, &mut filters).unwrap();

    assert!(
        filters[0].session_ids.contains("s_orphan"),
        "the cwd evidence became an id, which is what makes the id-only filter \
         complete for a row type that carries no cwd"
    );
    assert!(!filters[0].session_ids.contains("s_coding"));

    let mut rows = vec![recency("s_coding"), recency("s_orphan")];
    apply_tenant_exclusions(&mut rows, &filters, |r: &SessionRecency| {
        r.session_id.as_str()
    });
    assert_eq!(recency_ids(&rows), vec!["s_coding"]);
}

#[test]
fn fold_cwd_exclusions_leaves_a_filter_with_no_cwd_keys_untouched() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-tenant-", "fold-none");
    let (db, _, _) = seed_private_workspace_db(&dir);

    let mut filters = vec![
        TenantFilter {
            session_ids: ids(&["s_coding"]),
            cwd_keys: None,
        },
        TenantFilter {
            session_ids: HashSet::new(),
            cwd_keys: Some(vec![]),
        },
    ];
    fold_cwd_exclusions(&db, &mut filters).unwrap();

    assert_eq!(filters[0].session_ids, ids(&["s_coding"]));
    assert!(filters[1].session_ids.is_empty());
}

/// ⚠️ **The two surfaces are NOT identical, and this pins the difference instead
/// of hiding it.**
///
/// `Db::session_cwds()` filters `is_subagent = 0`; the inline `cwd` test in
/// `list_sessions` runs over every row `db.list_sessions()` hands it. So a Subagent
/// row inside a private workspace is excluded by the cwd path and NOT by the fold.
///
/// Measured at this commit the difference is UNREACHABLE through either shipped
/// read: `db.list_sessions()`, `db.session_recency()` and `db.session_cwds()` all
/// carry `WHERE is_subagent = 0`, so that row is in no set either filter is handed.
/// It is pinned at the mechanism level anyway, because a future caller feeding
/// either function an unfiltered row set inherits the difference — and because the
/// honest answer to "are the two paths identical?" is "they agree on every row
/// either surface can return", not "they are the same computation".
#[test]
fn the_subagent_row_in_the_private_workspace_is_the_two_paths_one_difference() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-tenant-", "subagent");
    let (db, private_key, subagent_id) = seed_private_workspace_db(&dir);
    let private_subagent = format!("{private_key}/subagent");

    // What the three shipped reads say about the subagent row: none of them sees it.
    assert!(db
        .list_sessions(true)
        .unwrap()
        .into_iter()
        .all(|r| r.id != subagent_id));
    assert!(db
        .session_recency()
        .unwrap()
        .into_iter()
        .all(|r| r.session_id != subagent_id));
    assert!(db
        .session_cwds()
        .unwrap()
        .into_iter()
        .all(|(id, _)| id != subagent_id));

    // The cwd path (the `list_sessions` shape) excludes a row whose cwd is the
    // private subdirectory, whoever the row is.
    let mut cwd_rows = session_rows(&[("s_coding", "/tmp/space-a")]);
    cwd_rows.push({
        let mut row = session_rows(&[("s_sub", &private_subagent)])
            .into_iter()
            .next()
            .expect("the row just recorded");
        row.is_subagent = true;
        row
    });
    let filter = TenantFilter {
        session_ids: HashSet::new(),
        cwd_keys: Some(vec![private_subagent.clone()]),
    };
    apply_tenant_exclusions_by_cwd(
        &mut cwd_rows,
        &[filter],
        |r: &SessionRow| r.id.as_str(),
        |r: &SessionRow| r.cwd.as_str(),
    );
    assert_eq!(ids_of(&cwd_rows), vec!["s_coding"]);

    // …and the fold (the recency shape) does NOT resolve it, because
    // `session_cwds()` filtered it out before the match could run.
    let mut filters = vec![TenantFilter {
        session_ids: HashSet::new(),
        cwd_keys: Some(vec![private_subagent]),
    }];
    fold_cwd_exclusions(&db, &mut filters).unwrap();
    assert!(
        !filters[0].session_ids.contains(subagent_id),
        "documented asymmetry: `session_cwds()` filters `is_subagent = 0`, so the \
         fold resolves FEWER ids than the inline cwd test excludes"
    );
}
