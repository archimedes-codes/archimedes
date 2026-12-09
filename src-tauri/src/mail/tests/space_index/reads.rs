//! What `mail::space_index` READS: registered Spaces, their git remotes, active
//! Tasks, `recent_sessions`, the overview excerpt — and which Sessions that last
//! field is allowed to name.
//!
//! THE SUBJECT SPLIT this child comes from. `mail/tests/space_index.rs` was ONE
//! flat file over two subjects and measured 996 code lines against ADR 0112's
//! 1,000-line test gate with no ledger entry, so the guard test the Space-scoped
//! tenant exclusion needed could not land without a split. The boundary is what
//! each half is ABOUT: this child is `SpaceIndex`'s own reads (git-remote parsing,
//! the snapshot's fields, Tier-1's rule/repo/number/token matching), and
//! [`super::service`] is `MailService`'s wiring around that index (sync ingest,
//! thread open, taught rules, and the two path-normalisation guards).
//!
//! `space_index/matcher.rs` — the Tier-1 implementation half of this subject — is
//! covered here too, because the tests drive `SpaceIndex::match_thread_tier1`,
//! which is where the matcher is reached from.

use std::path::PathBuf;
use std::sync::Arc;

use tempfile::TempDir;

use super::super::support::{seed_mail_account_and_thread, seed_space_with_task};
use crate::mail::db::MailDb;
use crate::mail::error::MailError;
use crate::mail::space_index::{parse_git_config_remotes, GitRemote, SpaceIndex};
use crate::mail::types::{MailSpaceLink, MailSpaceLinkSource, MailSpaceLinkState, SpaceMailRule};
use crate::storage::Db;
use crate::types::SessionInfo;

/// A Space-scoped TENANT session — Task Assistant or Scratchpad — must never
/// appear in `recent_sessions`, even though it runs in that Space's own `cwd` and
/// so buckets into the Space exactly like an ordinary coding Session.
///
/// The bucketing is exact `cwd` equality (`sessions_by_cwd`), so `cwd` is the ONE
/// thing that cannot tell these apart: both tenants are `is_subagent = 0`, both are
/// auto-titled from the user's own conversation, and `record_session` is the same
/// write the ordinary Session uses. The only evidence distinguishing them is the
/// marker row, and the titles reach a model through `list_spaces_context`'s
/// `Recent sessions:` block — a Scratchpad Session is granted that host tool, so
/// what it says about itself is read back by a model.
///
/// WHY BOTH MARKERS, when the follow-up card names only Scratchpad: `snapshot` and
/// `snapshot_filtered` are the SAME function, so one call site serves every tenant,
/// and the card's own timeline is the reason this test insists on both — the card was
/// written and filed while Task Assistant was the only Space-scoped tenant, and
/// Scratchpad was added later without reading it. A fix that covered just the tenant
/// the card names would leave the tenant the card was filed about unguarded.
#[test]
fn snapshot_filtered_excludes_space_scoped_tenant_session_titles_from_recent_sessions() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).unwrap());
    let space_dir = dir.path().join("apollo-core");
    let (space_path, _task) = seed_space_with_task(
        &db,
        &space_dir,
        Some("[remote \"origin\"]\n\turl = git@github.com:acme/apollo.git\n"),
        "Implement OAuth PKCE handshake",
        1,
    );

    // One row per tenant, ALL THREE with the Space's own `cwd` — the equality the
    // bucketing loop keys on. The titles are the assertion's payload, so they name
    // the tenant that produced them and cannot be mistaken for the ordinary one.
    for (id, title) in [
        ("sess_ordinary", "Debug Fastmail sync"),
        ("sess_task_assistant", "Task Assistant: draft the PKCE plan"),
        ("sess_scratchpad", "Scratchpad: explore the auth flow"),
    ] {
        db.record_session(&SessionInfo {
            session_id: id.into(),
            cwd: PathBuf::from(&space_path),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .unwrap();
        db.set_session_title(id, title).unwrap();
    }
    db.record_task_assistant_session("sess_task_assistant", &space_path)
        .unwrap();
    db.record_scratchpad_session("sess_scratchpad", &space_path)
        .unwrap();

    // GUARD AGAINST A VACUOUSLY GREEN TEST: if either marker table is missing its
    // row the exclusion below has nothing to exclude and the two assertions pass
    // against a `recent_sessions` that leaked nothing but held nothing either. The
    // marker rows must exist AND the Session must still be readable for the test to
    // be measuring the leak rather than the fixture.
    let hidden = db.hidden_space_session_ids().unwrap();
    assert!(
        hidden.contains("sess_task_assistant") && hidden.contains("sess_scratchpad"),
        "both Space-scoped markers must be present for the assertion below to mean \
         anything; hidden set = {hidden:?}"
    );
    assert!(
        db.list_sessions(false)
            .unwrap()
            .iter()
            .any(|s| s.id == "sess_scratchpad"),
        "the fixture must reproduce the leak: a Scratchpad row must reach \
         `list_sessions(false)`, which is the raw read the bucketing loop consumes"
    );

    let index = SpaceIndex::new(db.clone());
    let entries = index.snapshot_filtered(None, true).unwrap();
    let entry = entries
        .iter()
        .find(|e| e.space_path == space_path)
        .expect("the seeded Space is registered");

    assert_eq!(
        entry.recent_sessions,
        vec!["Debug Fastmail sync".to_string()],
        "only the ordinary Session's title survives: a Space-scoped tenant Session's \
         title is not this Space's business, and `recent_sessions` is rendered into \
         text a model reads"
    );
    assert_eq!(
        entry.recent_sessions.len(),
        1,
        "the assertion above already names the survivor, so this is the belt: a fix \
         that dropped EVERY title would also satisfy a `len() <= 2`"
    );
}

#[test]
fn snapshot_filtered_propagates_a_marker_read_error_rather_than_publishing_every_title() {
    // THE FAIL-CLOSED HALF OF THE EXCLUSION ABOVE, and it is the half a passing
    // suite does NOT cover: the case beside this one only ever reads a marker table
    // that IS readable, so replacing `snapshot_filtered`'s propagation with
    // `.unwrap_or_default()` would leave it green while restoring the leak.
    // MEASURED, not assumed — that exact mutation was applied at this HEAD and all
    // twelve `space_index` tests still passed.
    //
    // WHY AN EMPTY HIDDEN-SET IS THE LEAK AND NOT A SAFE DEGRADE. The exclusion is
    // `if hidden.contains(&sess.id) { continue }`, so an EMPTY set excludes NOBODY
    // and every Space-scoped tenant's title is published into `recent_sessions` —
    // the exact payload the sibling case proves is withheld. The two cases together
    // are the whole contract: the readable-table half proves the exclusion WORKS,
    // this one proves it does not silently turn off when the evidence is unreadable.
    //
    // WHY A `DROP TABLE` AND NOT A HAND-BUILT ERROR. `Db::conn` is private, so a
    // test cannot inject a failure into the connection the `Db` holds; the repo's
    // one error-injection idiom is a SECOND raw connection to the same file, where
    // the drop lands on the file both share and the `Db`'s next `prepare` is the one
    // that refuses. `storage/db/tests/scratchpad.rs` argues this at length and pins
    // the same read at the storage layer — this case is the CALLER's half, proving
    // `SpaceIndex` propagates what that read returns rather than absorbing it.
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("archimedes.db");
    let db = Arc::new(Db::open(&db_path).unwrap());
    let space_dir = dir.path().join("apollo-core");
    let (space_path, _task) = seed_space_with_task(&db, &space_dir, None, "Fix the login bug", 1);

    for (id, title) in [
        ("sess_ordinary", "Debug Fastmail sync"),
        ("sess_scratchpad", "Scratchpad: explore the auth flow"),
    ] {
        db.record_session(&SessionInfo {
            session_id: id.into(),
            cwd: PathBuf::from(&space_path),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .unwrap();
        db.set_session_title(id, title).unwrap();
    }
    db.record_scratchpad_session("sess_scratchpad", &space_path)
        .unwrap();

    // A SECOND RAW CONNECTION, because `Db::conn` is private — see the block above.
    {
        let conn = rusqlite::Connection::open(&db_path).expect("raw open of the fixture db");
        conn.execute("DROP TABLE scratchpad_sessions", [])
            .expect("drop the marker table so the read refuses");
    }

    let index = SpaceIndex::new(db.clone());
    let result = index.snapshot_filtered(None, true);

    // THE ASSERTION: a refused marker read is an ERROR, not a snapshot with nobody
    // hidden. A `MailError::Db` here is what keeps the leak from being published as
    // a normal-looking answer; an `Ok` snapshot would carry every tenant's title.
    let err = result.expect_err(
        "a refused marker read must be an error: an empty hidden-set excludes nobody, \
         so an `Ok` snapshot here would publish every Space-scoped tenant's title",
    );
    assert!(
        matches!(err, MailError::Db(_)),
        "the failure must arrive as `MailError::Db`, which is the variant `space_index` \
         maps a storage read onto — got {err:?}"
    );
}

#[test]
fn parse_git_config_remotes_handles_https_ssh_and_ssh_url() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    std::fs::write(
        dir.path().join(".git/config"),
        r#"
[core]
    repositoryformatversion = 0
[remote "origin"]
    url = git@github.com:archimedes-codes/archimedes.git
    fetch = +refs/heads/*:refs/remotes/origin/*
[remote "upstream"]
    url = https://gitlab.com/acme-corp/billing/engine.git
[remote "mirror"]
    url = ssh://git@codeberg.org:2222/team-x/toolkit.git
[branch "main"]
    remote = origin
"#,
    )
    .unwrap();

    let remotes = parse_git_config_remotes(dir.path());
    assert_eq!(
        remotes,
        vec![
            GitRemote {
                host: "github.com".into(),
                org: "archimedes-codes".into(),
                repo: "archimedes".into(),
            },
            GitRemote {
                host: "gitlab.com".into(),
                org: "acme-corp/billing".into(),
                repo: "engine".into(),
            },
            GitRemote {
                host: "codeberg.org".into(),
                org: "team-x".into(),
                repo: "toolkit".into(),
            },
        ]
    );
}

#[test]
fn snapshot_reads_spaces_active_tasks_sessions_and_overview_without_seeding_stages() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).unwrap());
    let space_a = dir.path().join("apollo-core");
    let (path_a, task_a) = seed_space_with_task(
        &db,
        &space_a,
        Some("[remote \"origin\"]\n\turl = https://github.com/acme/apollo.git\n"),
        "Implement OAuth PKCE handshake",
        1,
    );
    let long_ctx = format!("# Apollo Context\n{}", "x".repeat(2000));
    std::fs::write(space_a.join("CONTEXT.md"), &long_ctx).unwrap();

    let space_b = dir.path().join("beacon");
    std::fs::create_dir_all(&space_b).unwrap();
    std::fs::write(
        space_b.join("README.md"),
        "# Beacon Readme\nMonitoring tool.",
    )
    .unwrap();
    let path_b = std::fs::canonicalize(&space_b)
        .unwrap()
        .to_string_lossy()
        .to_string();
    db.upsert_space(&path_b, false).unwrap();

    db.record_session(&SessionInfo {
        session_id: "sess_1".into(),
        cwd: PathBuf::from(&path_a),
        capabilities: serde_json::json!({}),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .unwrap();
    db.set_session_title("sess_1", "Debug Fastmail sync")
        .unwrap();

    let index = SpaceIndex::new(db.clone());
    let tier1_snap = index.snapshot(false).unwrap();
    assert_eq!(tier1_snap.len(), 2);
    assert!(
        tier1_snap.iter().all(|e| e.overview_excerpt.is_none()),
        "Tier-1 snapshot must not read CONTEXT.md / README.md"
    );
    assert!(
        db.list_stages(&path_b).unwrap().is_empty(),
        "snapshot must NEVER trigger lazy stage seeding via get_board"
    );

    let tier2_snap = index.snapshot(true).unwrap();
    let entry_a = tier2_snap.iter().find(|e| e.space_path == path_a).unwrap();
    assert_eq!(entry_a.name, "apollo-core");
    assert_eq!(entry_a.git_remotes.len(), 1);
    assert_eq!(entry_a.active_tasks.len(), 1);
    assert_eq!(entry_a.active_tasks[0].id, task_a.id);
    assert_eq!(entry_a.recent_sessions, vec!["Debug Fastmail sync"]);
    let ctx_excerpt = entry_a.overview_excerpt.as_deref().unwrap();
    assert!(ctx_excerpt.starts_with("# Apollo Context"));
    assert!(ctx_excerpt.chars().count() <= 1500);

    let entry_b = tier2_snap.iter().find(|e| e.space_path == path_b).unwrap();
    assert_eq!(
        entry_b.overview_excerpt.as_deref(),
        Some("# Beacon Readme\nMonitoring tool.")
    );
}

#[test]
fn tier1_matcher_applies_rule_then_repo_and_task_number_then_token_overlap() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).unwrap());
    let mail_db = MailDb::open(&dir.path().join("mail.db")).unwrap();

    let space_dir = dir.path().join("hyperion");
    let (space_path, task_42) = seed_space_with_task(
        &db,
        &space_dir,
        Some("[remote \"origin\"]\n\turl = git@github.com:acme/hyperion-api.git\n"),
        "Migrate stripe webhook signatures",
        42,
    );
    assert_eq!(task_42.number, 42);

    let index = SpaceIndex::new(db.clone());

    // 1. Explicit space_mail_rules -> Rule, confidence 1.0
    mail_db
        .save_space_rule(&SpaceMailRule {
            id: "rule_1".into(),
            space_path: space_path.clone(),
            pattern_type: "sender_domain".into(),
            pattern: "vendor-billing.io".into(),
            created_at_ms: 100,
        })
        .unwrap();
    let t_rule = seed_mail_account_and_thread(
        &mail_db,
        "t_rule",
        "alerts@vendor-billing.io",
        "Monthly statement",
        "Nothing else matches here.",
    );
    let links = index.match_thread_tier1(&mail_db, &t_rule).unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].space_path, space_path);
    assert_eq!(links[0].source, MailSpaceLinkSource::Rule);
    assert_eq!(links[0].state, MailSpaceLinkState::Confirmed);
    assert!((links[0].confidence - 1.0).abs() < f32::EPSILON);

    // 2. Exact org/repo + #42 -> Heuristic, confidence 0.9, task_id populated
    let t_repo = seed_mail_account_and_thread(
        &mail_db,
        "t_repo",
        "notifications@github.com",
        "[acme/hyperion-api] Fix retry backoff (#42)",
        "Comment on issue #42",
    );
    let links = index.match_thread_tier1(&mail_db, &t_repo).unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].source, MailSpaceLinkSource::Heuristic);
    assert!((links[0].confidence - 0.9).abs() < 1e-6);
    assert_eq!(links[0].task_id.as_deref(), Some(task_42.id.as_str()));

    // 2b. Reversed List-Id header + #42 -> Heuristic, confidence 0.9
    let t_list_id = seed_mail_account_and_thread(
        &mail_db,
        "t_list_id",
        "notifications@github.com",
        "CI failed on #42",
        "See build log.",
    );
    let links = index
        .match_thread_tier1_with_list_ids(&mail_db, &t_list_id, &["<hyperion-api.acme.github.com>"])
        .unwrap();
    assert_eq!(links.len(), 1);
    assert!((links[0].confidence - 0.9).abs() < 1e-6);
    assert_eq!(links[0].task_id.as_deref(), Some(task_42.id.as_str()));

    // 3. Token overlap against active task title (>=2 distinct tokens) -> Heuristic, 0.6
    let t_tokens = seed_mail_account_and_thread(
        &mail_db,
        "t_tokens",
        "teammate@company.org",
        "Question about stripe webhook rollout",
        "When are we updating the signatures?",
    );
    let links = index.match_thread_tier1(&mail_db, &t_tokens).unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].source, MailSpaceLinkSource::Heuristic);
    assert!((links[0].confidence - 0.6).abs() < 1e-6);
    assert_eq!(links[0].task_id.as_deref(), Some(task_42.id.as_str()));

    // 4. Space basename (>=4 chars) match without task hits -> Heuristic, 0.6
    let t_basename = seed_mail_account_and_thread(
        &mail_db,
        "t_basename",
        "pm@company.org",
        "Hyperion launch checklist",
        "Let's review dates next week.",
    );
    let links = index.match_thread_tier1(&mail_db, &t_basename).unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].source, MailSpaceLinkSource::Heuristic);
    assert!((links[0].confidence - 0.6).abs() < 1e-6);
    assert_eq!(links[0].task_id, None);
}

#[test]
fn tier1_matcher_never_overwrites_confirmed_or_dismissed_links() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).unwrap());
    let mail_db = MailDb::open(&dir.path().join("mail.db")).unwrap();

    let space_dir = dir.path().join("nebula");
    let (space_path, _task) = seed_space_with_task(
        &db,
        &space_dir,
        Some("[remote \"origin\"]\n\turl = https://github.com/acme/nebula.git\n"),
        "Build telemetry pipeline",
        1,
    );
    let index = SpaceIndex::new(db.clone());

    let t_confirmed = seed_mail_account_and_thread(
        &mail_db,
        "t_confirmed",
        "notifications@github.com",
        "[acme/nebula] Release v1 (#1)",
        "See #1",
    );
    mail_db
        .upsert_confirmed_link(&MailSpaceLink {
            id: "lnk_confirmed".into(),
            account_id: "acc_1".into(),
            thread_id: "t_confirmed".into(),
            space_path: space_path.clone(),
            task_id: None,
            state: MailSpaceLinkState::Confirmed,
            source: MailSpaceLinkSource::Manual,
            reason: "Pinned by user".into(),
            confidence: 1.0,
            updated_at_ms: 500,
        })
        .unwrap();

    let after_confirmed = index.match_thread_tier1(&mail_db, &t_confirmed).unwrap();
    assert_eq!(after_confirmed.len(), 1);
    assert_eq!(after_confirmed[0].state, MailSpaceLinkState::Confirmed);
    assert_eq!(after_confirmed[0].source, MailSpaceLinkSource::Manual);
    assert_eq!(after_confirmed[0].reason, "Pinned by user");

    let t_dismissed = seed_mail_account_and_thread(
        &mail_db,
        "t_dismissed",
        "notifications@github.com",
        "[acme/nebula] Noise (#1)",
        "See #1",
    );
    mail_db
        .upsert_suggested_link(&MailSpaceLink {
            id: "lnk_dismissed".into(),
            account_id: "acc_1".into(),
            thread_id: "t_dismissed".into(),
            space_path: space_path.clone(),
            task_id: None,
            state: MailSpaceLinkState::Suggested,
            source: MailSpaceLinkSource::Heuristic,
            reason: "Initial".into(),
            confidence: 0.6,
            updated_at_ms: 400,
        })
        .unwrap();
    mail_db
        .set_link_state("lnk_dismissed", MailSpaceLinkState::Dismissed, 500)
        .unwrap();

    let after_dismissed = index.match_thread_tier1(&mail_db, &t_dismissed).unwrap();
    assert_eq!(after_dismissed.len(), 1);
    assert_eq!(after_dismissed[0].state, MailSpaceLinkState::Dismissed);
    assert_eq!(after_dismissed[0].reason, "Initial");
}
