//! Unit & integration tests for `mail::space_index` (`SpaceIndex`, git remote
//! parsing, Tier-1 offline matching, and `MailService` ingest/open wiring).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use futures_util::stream::BoxStream;
use serde_json::Value;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

use crate::agent::EventSink;
use crate::mail::auth::FileSecretStore;
use crate::mail::db::MailDb;
use crate::mail::error::MailError;
use crate::mail::provider::{ChangeSignal, MailProvider, SyncChangesOutcome, SyncDelta};
use crate::mail::service::MailService;
use crate::mail::space_index::{parse_git_config_remotes, GitRemote, SpaceIndex};
use crate::mail::types::{
    AccountSyncStatus, AuthKind, DiscoveredAccount, DraftInput, EmailAddress, MailAccount,
    MailMessage, MailMutation, MailSpaceLink, MailSpaceLinkSource, MailSpaceLinkState,
    MailThreadDetail, Mailbox, ProviderCapabilities, ProviderKind, RawMailMessage, SavedDraft,
    SearchHit, SmartCategory, SpaceMailRule,
};
use crate::storage::{Db, MoveAuthor};
use crate::types::SessionInfo;

struct NoopSink;
impl EventSink for NoopSink {
    fn emit(&self, _event: &str, _payload: Value) {}
}

struct StubSyncProvider {
    delta: SyncDelta,
}

#[async_trait]
impl MailProvider for StubSyncProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            server_threads: true,
            delta_sync: true,
            push_events: false,
            search_snippets: true,
            identities: true,
            can_submit: true,
            batch_mutations: true,
        }
    }

    async fn discover(&self) -> Result<DiscoveredAccount, MailError> {
        Err(MailError::Protocol("unused".into()))
    }

    async fn sync_mailboxes(&self) -> Result<(String, Vec<Mailbox>), MailError> {
        Ok(("m0".into(), Vec::new()))
    }

    async fn bootstrap_sync(
        &self,
        _since_ms: i64,
        _max_threads: u32,
    ) -> Result<SyncDelta, MailError> {
        Ok(self.delta.clone())
    }

    async fn sync_changes(
        &self,
        _mailbox_state: &str,
        _thread_state: &str,
        _email_state: &str,
    ) -> Result<SyncChangesOutcome, MailError> {
        Ok(SyncChangesOutcome::Delta(self.delta.clone()))
    }

    async fn fetch_thread(&self, _thread_id: &str) -> Result<Vec<RawMailMessage>, MailError> {
        Ok(Vec::new())
    }

    async fn fetch_emails(&self, _ids: &[String]) -> Result<Vec<RawMailMessage>, MailError> {
        Ok(Vec::new())
    }

    async fn search(
        &self,
        _query: &str,
        _mailbox_id: Option<&str>,
        _limit: u32,
    ) -> Result<Vec<SearchHit>, MailError> {
        Ok(Vec::new())
    }

    async fn apply_mutations(
        &self,
        _email_ids: &[String],
        _mutation: &MailMutation,
    ) -> Result<(), MailError> {
        Ok(())
    }

    async fn save_draft(&self, _draft: &DraftInput) -> Result<SavedDraft, MailError> {
        Err(MailError::Protocol("unused".into()))
    }

    async fn delete_draft(&self, _email_id: &str) -> Result<(), MailError> {
        Err(MailError::Protocol("unused".into()))
    }

    async fn submit_draft(
        &self,
        _draft_email_id: &str,
        _identity_id: &str,
    ) -> Result<String, MailError> {
        Err(MailError::Protocol("unused".into()))
    }

    async fn upload_blob(&self, _mime_type: &str, _bytes: Vec<u8>) -> Result<String, MailError> {
        Err(MailError::Protocol("unused".into()))
    }

    async fn download_blob(&self, _blob_id: &str, _name: &str) -> Result<Vec<u8>, MailError> {
        Err(MailError::Protocol("unused".into()))
    }

    async fn subscribe_changes(
        &self,
        _cancel: CancellationToken,
    ) -> Result<Option<BoxStream<'static, ChangeSignal>>, MailError> {
        Ok(None)
    }
}

fn seed_mail_account_and_thread(
    mail_db: &MailDb,
    thread_id: &str,
    from_email: &str,
    subject: &str,
    body: &str,
) -> MailThreadDetail {
    mail_db
        .upsert_account(&MailAccount {
            id: "acc_1".into(),
            provider: ProviderKind::FastmailJmap,
            auth_kind: AuthKind::ApiToken,
            email: "dev@example.com".into(),
            display_name: Some("Dev".into()),
            jmap_account_id: Some("u1".into()),
            status: AccountSyncStatus::Idle,
            last_error: None,
            last_synced_at: None,
            credential_backend: "file".into(),
        })
        .unwrap();
    mail_db
        .upsert_messages_and_rebuild_threads(
            "acc_1",
            &[MailMessage {
                id: format!("msg_{thread_id}"),
                account_id: "acc_1".into(),
                thread_id: thread_id.into(),
                mailbox_ids: vec!["mb_inbox".into()],
                from: vec![EmailAddress {
                    name: Some("Sender".into()),
                    email: from_email.into(),
                }],
                to: vec![EmailAddress {
                    name: None,
                    email: "dev@example.com".into(),
                }],
                cc: vec![],
                bcc: vec![],
                reply_to: vec![],
                subject: subject.into(),
                received_at: 1_700_000_000_000,
                sent_at: None,
                preview: body.chars().take(120).collect(),
                text_body: Some(body.into()),
                html_body_sanitized: None,
                has_remote_images: false,
                is_seen: false,
                is_flagged: false,
                is_draft: false,
                smart_category: SmartCategory::People,
                auth_results: None,
                list_unsubscribe: None,
                message_id: None,
                in_reply_to: vec![],
                references: vec![],
                attachments: vec![],
            }],
        )
        .unwrap();
    mail_db.get_thread("acc_1", thread_id).unwrap().unwrap()
}

fn seed_space_with_task(
    db: &Db,
    dir: &Path,
    git_config: Option<&str>,
    task_title: &str,
    task_number_target: i64,
) -> (String, crate::storage::TaskRow) {
    std::fs::create_dir_all(dir).unwrap();
    if let Some(cfg) = git_config {
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git").join("config"), cfg).unwrap();
    }
    let canonical = std::fs::canonicalize(dir).unwrap();
    let space_path = canonical.to_string_lossy().to_string();
    db.upsert_space(&space_path, false).unwrap();

    let mut last_task = None;
    for i in 1..=task_number_target {
        let title = if i == task_number_target {
            task_title.to_string()
        } else {
            format!("Placeholder item {i}")
        };
        let task = db
            .create_task(&space_path, &title, None, Some("backlog"))
            .unwrap();
        if i < task_number_target {
            db.move_task(&space_path, &task.id, "archive", MoveAuthor::Person)
                .unwrap();
        }
        last_task = Some(task);
    }
    (space_path, last_task.unwrap())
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
