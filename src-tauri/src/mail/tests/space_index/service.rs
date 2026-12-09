//! `MailService`'s wiring around [`super::reads`]' `SpaceIndex`: sync ingest,
//! thread open, taught Space rules, and the two path-normalisation guards on
//! `link_mail_to_space`.
//!
//! THE SUBJECT SPLIT this child comes from. `mail/tests/space_index.rs` was ONE
//! flat file over two subjects and measured 996 code lines against ADR 0112's
//! 1,000-line test gate with no ledger entry, so the guard test the Space-scoped
//! tenant exclusion needed could not land without a split. The boundary is what
//! each half is ABOUT: [`super::reads`] is `SpaceIndex`'s own reads (git-remote
//! parsing, the snapshot's fields, Tier-1's rule/repo/number/token matching), and
//! this child is the service layer around it — every test here builds a
//! `MailService`, drives `sync_account_now` / `get_thread` /
//! `link_mail_to_space`, and asserts on the links, alerts and refusals that come
//! back.
//!
//! The four `link_mail_to_space` / `get_thread` guards stay together because they
//! are ONE subject even though they read as three: each is an accept-or-refuse
//! boundary on the same verb, and two of them (`canonicalize`-unresolvable
//! spelling, symlinked `..` precedence) are two halves of one Windows-portability
//! argument whose doc comments cross-reference each other.

/// `Path`'s only user is `space_link_service`, which is `#[cfg(unix)]`, so an
/// ungated import is `unused_imports` on a Windows compile — see that fn's docblock.
#[cfg(unix)]
use std::path::Path;
use std::sync::Arc;

use tempfile::TempDir;

use super::super::support::{
    seed_mail_account_and_thread, seed_space_with_task, NoopSink, StubSyncProvider,
};
use crate::mail::auth::FileSecretStore;
use crate::mail::db::MailDb;
use crate::mail::error::MailError;
use crate::mail::provider::SyncDelta;
use crate::mail::service::MailService;
use crate::mail::types::{
    AccountSyncStatus, AuthKind, EmailAddress, MailAccount, MailSpaceLinkSource,
    MailSpaceLinkState, Mailbox, ProviderKind, RawMailMessage, SpaceMailRule,
};
use crate::storage::Db;
#[tokio::test]
async fn mail_service_runs_tier1_matching_on_sync_ingest_and_get_thread() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).unwrap());
    let mail_db = Arc::new(MailDb::open(&dir.path().join("mail.db")).unwrap());
    let secret_store = Arc::new(FileSecretStore::new(dir.path().join("auth.json")));
    let blobs = dir.path().join("blobs");
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&blobs).unwrap();
    std::fs::create_dir_all(&ws).unwrap();

    let space_dir = dir.path().join("zephyr");
    let (space_path, task_1) = seed_space_with_task(
        &db,
        &space_dir,
        Some("[remote \"origin\"]\n\turl = git@github.com:acme/zephyr.git\n"),
        "Fix scheduler race condition",
        1,
    );

    let svc = MailService::with_components(
        mail_db,
        secret_store,
        blobs,
        ws,
        Arc::new(NoopSink),
        reqwest::Client::new(),
    )
    .with_archimedes_db(db.clone());
    svc.db()
        .upsert_account(&MailAccount {
            id: "acc_1".into(),
            provider: ProviderKind::FastmailJmap,
            auth_kind: AuthKind::ApiToken,
            email: "dev@example.com".into(),
            display_name: None,
            jmap_account_id: Some("u1".into()),
            status: AccountSyncStatus::Idle,
            last_error: None,
            last_synced_at: None,
            credential_backend: "file".into(),
        })
        .unwrap();

    // Sync ingest with List-Id matching acme/zephyr + #1
    let provider = Arc::new(StubSyncProvider {
        delta: SyncDelta {
            mailbox_state: "m1".into(),
            thread_state: "t1".into(),
            email_state: "e1".into(),
            upserted_mailboxes: vec![Mailbox {
                id: "mb_inbox".into(),
                account_id: "acc_1".into(),
                name: "Inbox".into(),
                parent_id: None,
                role: Some("inbox".into()),
                sort_order: 0,
                total_emails: 1,
                unread_emails: 1,
                total_threads: 1,
                unread_threads: 1,
            }],
            destroyed_mailbox_ids: vec![],
            upserted_messages: vec![RawMailMessage {
                id: "m_sync".into(),
                thread_id: "th_sync".into(),
                mailbox_ids: vec!["mb_inbox".into()],
                from: vec![EmailAddress {
                    name: Some("GitHub".into()),
                    email: "notifications@github.com".into(),
                }],
                to: vec![],
                cc: vec![],
                bcc: vec![],
                reply_to: vec![],
                subject: "Build failed on #1".into(),
                received_at: 1_700_000_000_000,
                sent_at: None,
                preview: "See workflow logs".into(),
                text_body: Some("See workflow logs for #1".into()),
                html_body_raw: None,
                is_seen: false,
                is_flagged: false,
                is_draft: false,
                auth_results_header: None,
                list_unsubscribe: None,
                list_id: Some("<zephyr.acme.github.com>".into()),
                precedence: None,
                auto_submitted: None,
                message_id: None,
                in_reply_to: vec![],
                references: vec![],
                has_calendar_part: false,
                attachments: vec![],
            }],
            destroyed_email_ids: vec![],
            thread_email_map: vec![],
        },
    });
    svc.save_settings(&crate::mail::types::MailSettings {
        auto_suggest_spaces: true,
        ..crate::mail::types::MailSettings::default()
    })
    .unwrap();
    svc.register_provider("acc_1", provider).await;
    svc.sync_account_now("acc_1").await.unwrap();

    // Verify ingest already persisted the link BEFORE get_thread is called!
    let ingested_links = svc.db().list_links_for_thread("acc_1", "th_sync").unwrap();
    assert_eq!(ingested_links.len(), 1);
    assert_eq!(ingested_links[0].space_path, space_path);
    assert_eq!(
        ingested_links[0].task_id.as_deref(),
        Some(task_1.id.as_str())
    );

    // Now seed a thread directly (bypassing sync) and verify get_thread runs Tier-1 matching.
    seed_mail_account_and_thread(
        svc.db(),
        "th_open",
        "teammate@example.com",
        "Re: [acme/zephyr] question",
        "Checking on release status.",
    );
    assert!(svc
        .db()
        .list_links_for_thread("acc_1", "th_open")
        .unwrap()
        .is_empty());

    let opened = svc.get_thread("acc_1", "th_open").unwrap().unwrap();
    assert_eq!(opened.summary.space_links.len(), 1);
    assert_eq!(opened.summary.space_links[0].space_path, space_path);
}

#[tokio::test]
async fn default_settings_skip_heuristic_suggestions_but_apply_taught_rules_and_notify_on_delta() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).unwrap());
    let mail_db = Arc::new(MailDb::open(&dir.path().join("mail.db")).unwrap());
    let secret_store = Arc::new(FileSecretStore::new(dir.path().join("auth.json")));
    let blobs = dir.path().join("blobs");
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&blobs).unwrap();
    std::fs::create_dir_all(&ws).unwrap();

    let space_dir = dir.path().join("daniel");
    let (space_path, _task) = seed_space_with_task(
        &db,
        &space_dir,
        Some("[remote \"origin\"]\n\turl = git@github.com:acme/daniel.git\n"),
        "Write weekly newsletter notes",
        1,
    );

    let captured_alerts = Arc::new(std::sync::Mutex::new(
        Vec::<crate::attention::AlertText>::new(),
    ));
    let alerts_sink = captured_alerts.clone();
    let delivery: crate::attention::Delivery = Arc::new(move |alert| {
        alerts_sink.lock().unwrap().push(alert.clone());
    });

    let svc = MailService::with_components(
        mail_db,
        secret_store,
        blobs,
        ws,
        Arc::new(NoopSink),
        reqwest::Client::new(),
    )
    .with_archimedes_db(db.clone());
    svc.set_notification_delivery(delivery);
    svc.db()
        .upsert_account(&MailAccount {
            id: "acc_1".into(),
            provider: ProviderKind::FastmailJmap,
            auth_kind: AuthKind::ApiToken,
            email: "daniel@example.com".into(),
            display_name: Some("Daniel".into()),
            jmap_account_id: Some("u1".into()),
            status: AccountSyncStatus::Idle,
            last_error: None,
            last_synced_at: None,
            credential_backend: "file".into(),
        })
        .unwrap();

    // Seed an existing sync state so the sync runs as an incremental delta (not bootstrap).
    svc.db()
        .set_sync_state(&crate::mail::db::MailSyncState {
            account_id: "acc_1".into(),
            mailbox_state: "m0".into(),
            thread_state: "t0".into(),
            email_state: "e0".into(),
            updated_at_ms: 100,
        })
        .unwrap();

    // Teach an explicit Space rule for billing@vendor.io -> daniel space.
    svc.db()
        .save_space_rule(&SpaceMailRule {
            id: "r_vendor".into(),
            space_path: space_path.clone(),
            pattern_type: "sender_email".into(),
            pattern: "billing@vendor.io".into(),
            created_at_ms: 100,
        })
        .unwrap();

    let provider = Arc::new(StubSyncProvider {
        delta: SyncDelta {
            mailbox_state: "m1".into(),
            thread_state: "t1".into(),
            email_state: "e1".into(),
            upserted_mailboxes: vec![Mailbox {
                id: "mb_inbox".into(),
                account_id: "acc_1".into(),
                name: "Inbox".into(),
                parent_id: None,
                role: Some("inbox".into()),
                sort_order: 0,
                total_emails: 2,
                unread_emails: 2,
                total_threads: 2,
                unread_threads: 2,
            }],
            destroyed_mailbox_ids: vec![],
            upserted_messages: vec![
                RawMailMessage {
                    id: "m_unrelated".into(),
                    thread_id: "th_unrelated".into(),
                    mailbox_ids: vec!["mb_inbox".into()],
                    from: vec![EmailAddress {
                        name: Some("TrainingPeaks".into()),
                        email: "news@trainingpeaks.com".into(),
                    }],
                    to: vec![EmailAddress {
                        name: Some("Daniel".into()),
                        email: "daniel@example.com".into(),
                    }],
                    cc: vec![],
                    bcc: vec![],
                    reply_to: vec![],
                    subject: "3 ways to stay motivated".into(),
                    received_at: 1_700_000_001_000,
                    sent_at: None,
                    preview: "Weekly newsletter notes".into(),
                    text_body: Some("Weekly newsletter notes for Daniel".into()),
                    html_body_raw: None,
                    is_seen: false,
                    is_flagged: false,
                    is_draft: false,
                    auth_results_header: None,
                    list_unsubscribe: None,
                    list_id: None,
                    precedence: None,
                    auto_submitted: None,
                    message_id: None,
                    in_reply_to: vec![],
                    references: vec![],
                    has_calendar_part: false,
                    attachments: vec![],
                },
                RawMailMessage {
                    id: "m_rule".into(),
                    thread_id: "th_rule".into(),
                    mailbox_ids: vec!["mb_inbox".into()],
                    from: vec![EmailAddress {
                        name: Some("Vendor".into()),
                        email: "billing@vendor.io".into(),
                    }],
                    to: vec![],
                    cc: vec![],
                    bcc: vec![],
                    reply_to: vec![],
                    subject: "Invoice ready".into(),
                    received_at: 1_700_000_002_000,
                    sent_at: None,
                    preview: "See attached".into(),
                    text_body: Some("See attached".into()),
                    html_body_raw: None,
                    is_seen: false,
                    is_flagged: false,
                    is_draft: false,
                    auth_results_header: None,
                    list_unsubscribe: None,
                    list_id: None,
                    precedence: None,
                    auto_submitted: None,
                    message_id: None,
                    in_reply_to: vec![],
                    references: vec![],
                    has_calendar_part: false,
                    attachments: vec![],
                },
            ],
            destroyed_email_ids: vec![],
            thread_email_map: vec![],
        },
    });
    svc.register_provider("acc_1", provider).await;
    svc.sync_account_now("acc_1").await.unwrap();

    // Unrelated email must NOT get aggressively linked to `daniel`.
    let unrelated = svc.get_thread("acc_1", "th_unrelated").unwrap().unwrap();
    assert!(unrelated.summary.space_links.is_empty());

    // Explicitly taught rule MUST auto-link as Confirmed.
    let ruled = svc.get_thread("acc_1", "th_rule").unwrap().unwrap();
    assert_eq!(ruled.summary.space_links.len(), 1);
    assert_eq!(ruled.summary.space_links[0].space_path, space_path);
    assert_eq!(
        ruled.summary.space_links[0].state,
        MailSpaceLinkState::Confirmed
    );
    assert_eq!(
        ruled.summary.space_links[0].source,
        MailSpaceLinkSource::Rule
    );

    // Delta sync delivered one batched notification for the 2 new unread inbox emails.
    let alerts = captured_alerts.lock().unwrap();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].title, "2 new emails");
    assert!(alerts[0].body.contains("Invoice ready"));
    assert_eq!(alerts[0].click_token, "mail:acc_1:th_rule");
}

/// A registered Space spelled with a component `canonicalize` cannot resolve must
/// still link, and an unregistered one must still be refused.
///
/// `<space>/missing/..` is the portable stand-in for the Windows-only failure: on
/// Windows a `canonicalize()`d path carries the `\\?\` verbatim prefix, and under a
/// verbatim prefix Windows performs NO path normalization at all, so the trailing
/// `/.` the host tool test appends survives into `std::fs::canonicalize` and returns
/// `None` — refusing a Space the user has open. A missing intermediate segment
/// reproduces that same `None` on every platform, so the guard is exercised here
/// rather than only on a Windows runner.
#[test]
fn link_mail_to_space_accepts_a_registered_space_canonicalize_cannot_resolve() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).unwrap());
    let mail_db = Arc::new(MailDb::open(&dir.path().join("mail.db")).unwrap());
    let secret_store = Arc::new(FileSecretStore::new(dir.path().join("auth.json")));
    let blobs = dir.path().join("blobs");
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&blobs).unwrap();
    std::fs::create_dir_all(&ws).unwrap();

    let (space_path, _) = seed_space_with_task(
        &db,
        &dir.path().join("zephyr"),
        Some("[remote \"origin\"]\n\turl = git@github.com:acme/zephyr.git\n"),
        "Fix scheduler race condition",
        1,
    );

    let svc = MailService::with_components(
        mail_db,
        secret_store,
        blobs,
        ws,
        Arc::new(NoopSink),
        reqwest::Client::new(),
    )
    .with_archimedes_db(db.clone());
    seed_mail_account_and_thread(
        svc.db(),
        "th_link",
        "teammate@example.com",
        "Zephyr scheduler",
        "Can you look at the scheduler?",
    );

    // The premise: `canonicalize` cannot resolve this spelling anywhere, which is
    // exactly what the verbatim-prefixed `/.` does on Windows.
    let unresolvable = format!("{space_path}/missing/..");
    assert!(
        std::fs::canonicalize(&unresolvable).is_err(),
        "the premise of this test is that canonicalize() fails on this spelling"
    );

    let (link, changed) = svc
        .link_mail_to_space(
            "acc_1",
            "th_link",
            &unresolvable,
            None,
            "About the scheduler",
        )
        .expect("a registered Space links through a spelling canonicalize cannot resolve");
    assert!(changed);
    assert_eq!(
        link.space_path, space_path,
        "the stored key must be the Space row's own string"
    );

    // A trailing `.` (the host tool test's shape) keeps working too.
    let (link, _) = svc
        .link_mail_to_space(
            "acc_1",
            "th_link",
            &format!("{space_path}/."),
            None,
            "Same Space",
        )
        .expect("a trailing `.` still names the registered Space");
    assert_eq!(link.space_path, space_path);

    // THE SECURITY PROPERTY IS INTACT: a messy spelling of a folder that is NOT a
    // registered Space is still refused, and nothing is written.
    let foreign = dir.path().join("someone-elses-dotfiles");
    std::fs::create_dir_all(&foreign).unwrap();
    for messy in [
        foreign
            .join("missing")
            .join("..")
            .to_string_lossy()
            .to_string(),
        format!("{}/.", foreign.to_string_lossy()),
    ] {
        let err = svc
            .link_mail_to_space("acc_1", "th_link", &messy, None, "Link this instead")
            .expect_err("an unregistered Space must stay refused");
        assert!(matches!(err, MailError::InvalidInput(_)), "got {err:?}");
        assert!(
            err.to_string().to_ascii_lowercase().contains("registered"),
            "the refusal must say why: {err}"
        );
    }
    assert_eq!(
        svc.db()
            .list_links_for_thread("acc_1", "th_link")
            .unwrap()
            .iter()
            .map(|l| l.space_path.as_str())
            .collect::<Vec<_>>(),
        vec![space_path.as_str()],
        "the refusals must not have moved the link off the registered Space"
    );
}

/// Builds a `MailService` over a fresh Archimedes + mail DB pair.
///
/// `#[cfg(unix)]` because its only caller is the path-precedence test below, which
/// is itself Unix-only. Left ungated it is an unused function on a Windows compile,
/// and `cargo clippy --all-targets -- -D warnings` — which CI runs on
/// `windows-latest` — fails the build on `dead_code`. Gate the caller and this
/// together; splitting them reddens Windows.
#[cfg(unix)]
fn space_link_service(dir: &Path, db: Arc<Db>) -> (Arc<MailService>, Arc<Db>) {
    let mail_db = Arc::new(MailDb::open(&dir.join("mail.db")).unwrap());
    let svc = MailService::with_components(
        mail_db,
        Arc::new(FileSecretStore::new(dir.join("auth.json"))),
        dir.join("blobs"),
        dir.join("ws"),
        Arc::new(NoopSink),
        reqwest::Client::new(),
    )
    .with_archimedes_db(db.clone());
    (Arc::new(svc), db)
}

/// THE BUG THIS CLOSES (round 2, P2). Wave 1 made the registered-Space check try
/// BOTH the lexically-collapsed spelling and the raw spelling of a caller-supplied
/// path, and return whichever registered Space matched FIRST in `list_spaces` order
/// (`sort_order ASC, path ASC`). When a symlink inside one registered Space points
/// into another registered Space, the two spellings name DIFFERENT Spaces, and the
/// lexical one wins on string order rather than on meaning.
///
/// `/root/A/link/..` is the case: POSIX resolves `..` against the SYMLINK's real
/// parent, so the path physically names Space B, while collapsing the components
/// without touching the filesystem names Space A. `list_spaces` returns A first, so
/// the link was misfiled onto A — the wrong Space, silently.
///
/// This is misfiling, not an authorization bypass: both candidates are registered
/// Spaces the user already opened, so the security property the check exists for is
/// not what breaks.
///
/// ## Why this is `#[cfg(unix)]`, and what Windows therefore does NOT cover
///
/// The symlink is load-bearing, not decoration, and that was tested rather than
/// assumed. The obvious cross-platform stand-in — two REAL directories and a `..`,
/// i.e. `{space_a}/real/..` — was built and run against the pre-fix implementation
/// (the "try both spellings, take whichever registered Space matches first" loop,
/// restored from `52fb5b73^`) to see whether it would catch the bug. It did not: it
/// PASSES on the broken code. On a real directory `..` resolves to exactly the
/// component the lexical collapse produces, so the two spellings agree by
/// construction and the fixture cannot distinguish the two implementations — it
/// asserts a property the bug never broke.
///
/// Making the two spellings name different directories requires a component whose
/// resolution differs from its spelling. With plain directories that is impossible
/// on any platform (the experiment above is the measurement); it takes a symlink —
/// or a Windows junction, which `std` cannot create and which could not be verified
/// from the Linux box that wrote this. Shipping the agreeing fixture as a Windows
/// "test" would buy a green checkmark and zero coverage, which is worse than an
/// honest gate.
///
/// So on Windows this precedence rule is NOT covered by a running test. What Windows
/// does keep: the sibling test
/// [`link_mail_to_space_accepts_a_registered_space_canonicalize_cannot_resolve`]
/// runs on every platform and covers the OTHER half of the same function — the
/// lexical-collapse fallback, whose real-world trigger (`\\?\` verbatim paths that
/// `canonicalize` refuses to normalize) is a Windows-only condition reproduced by a
/// missing intermediate segment — and `cargo clippy --all-targets` plus the Windows
/// CI compile prove the code builds there. Closing the coverage gap for real needs a
/// Windows fixture that can create a link without elevation (a junction via `mklink
/// /J`), which is its own piece of work and belongs on a card, not smuggled in here.
#[cfg(unix)]
#[test]
fn link_mail_to_space_prefers_the_resolved_path_over_the_lexical_collapsing() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).unwrap());

    // Two registered Space roots, alphabetically ordered so A is listed first —
    // the order that made the lexical spelling win.
    let (space_a, _) = seed_space_with_task(
        &db,
        &dir.path().join("root").join("A"),
        None,
        "Alpha task",
        1,
    );
    let (space_b, _) = seed_space_with_task(
        &db,
        &dir.path().join("root").join("B"),
        None,
        "Bravo task",
        1,
    );
    assert!(
        space_a < space_b,
        "the fixture depends on A sorting before B: {space_a} / {space_b}"
    );

    // A symlink INSIDE Space A pointing into Space B, so `A/link/..` resolves into B.
    // No inner `#[cfg(unix)]` here: the whole test is Unix-only now (see the doc
    // comment), and a per-line gate would re-create the half-gated shape that let a
    // Windows run reach the assertions with no link at all.
    std::fs::create_dir_all(dir.path().join("root").join("B").join("inner")).unwrap();
    std::os::unix::fs::symlink(
        dir.path().join("root").join("B").join("inner"),
        dir.path().join("root").join("A").join("link"),
    )
    .unwrap();

    let (svc, _db) = space_link_service(dir.path(), db.clone());
    seed_mail_account_and_thread(
        svc.db(),
        "th_sym",
        "teammate@example.com",
        "Which Space",
        "body",
    );

    let messy = format!("{space_a}/link/..");
    // The premise, checked rather than assumed: the two spellings disagree.
    let resolved = std::fs::canonicalize(&messy).unwrap();
    assert_eq!(
        resolved.to_string_lossy().as_ref(),
        space_b.as_str(),
        "the premise is that the ORIGINAL path resolves into Space B"
    );

    let (link, _) = svc
        .link_mail_to_space("acc_1", "th_sym", &messy, None, "About Bravo")
        .expect("a registered Space resolves through a symlinked `..`");
    assert_eq!(
        link.space_path, space_b,
        "`{messy}` names Space B on the filesystem, so it must land on B — not on \
         whichever registered Space its lexically-collapsed spelling happens to match first"
    );
}

/// A taught rule must land `Confirmed` through `MailService::get_thread` on BOTH
/// `auto_suggest_spaces` branches: the flag decides whether HEURISTIC guesses are
/// surfaced, not whether an instruction the user taught is trusted.
#[test]
fn get_thread_confirms_a_taught_rule_on_both_auto_suggest_branches() {
    for auto_suggest in [false, true] {
        let dir = TempDir::new().unwrap();
        let db = Arc::new(Db::open(&dir.path().join("archimedes.db")).unwrap());
        let mail_db = MailDb::open(&dir.path().join("mail.db")).unwrap();
        let space_dir = dir.path().join("vendor-hub");
        let (space_path, _task) = seed_space_with_task(
            &db,
            &space_dir,
            Some("[remote \"origin\"]\n\turl = git@github.com:acme/vendor-hub.git\n"),
            "Track vendor invoices",
            7,
        );
        let svc = MailService::with_components(
            Arc::new(mail_db),
            Arc::new(FileSecretStore::new(dir.path().join("auth.json"))),
            dir.path().join("blobs"),
            dir.path().join("ws"),
            Arc::new(NoopSink),
            reqwest::Client::new(),
        )
        .with_archimedes_db(db.clone());
        svc.save_settings(&crate::mail::types::MailSettings {
            auto_suggest_spaces: auto_suggest,
            ..crate::mail::types::MailSettings::default()
        })
        .unwrap();
        svc.db()
            .save_space_rule(&SpaceMailRule {
                id: "r_vendor_hub".into(),
                space_path: space_path.clone(),
                pattern_type: "sender_email".into(),
                pattern: "billing@vendor.io".into(),
                created_at_ms: 100,
            })
            .unwrap();
        seed_mail_account_and_thread(
            svc.db(),
            "th_taught",
            "billing@vendor.io",
            "Invoice for this month",
            "Payable within 30 days.",
        );

        let opened = svc.get_thread("acc_1", "th_taught").unwrap().unwrap();
        assert_eq!(
            opened.summary.space_links.len(),
            1,
            "auto_suggest_spaces={auto_suggest}"
        );
        assert_eq!(opened.summary.space_links[0].space_path, space_path);
        assert_eq!(
            opened.summary.space_links[0].state,
            MailSpaceLinkState::Confirmed,
            "auto_suggest_spaces={auto_suggest}: a taught rule is a standing instruction"
        );
        assert_eq!(
            opened.summary.space_links[0].source,
            MailSpaceLinkSource::Rule
        );
    }
}
