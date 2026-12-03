//! Local Space awareness (`SpaceIndex`) and deterministic offline Tier-1
//! thread-to-Space heuristic matching.
//!
//! Tier-1 runs zero-token matching on sync ingest and thread open:
//! 1. Explicit `space_mail_rules` (`sender_domain`, `sender_email`,
//!    `subject_contains`) -> `source: Rule`, `confidence: 1.0`.
//! 2. Exact `org/repo` / GitHub-GitLab `[org/repo]` / `List-Id` + `#<number>`
//!    against active tasks -> `source: Heuristic`, `confidence: 0.9`.
//! 3. Stop-word-filtered token overlap against Space basename (>=4 chars) and
//!    active Task titles (>=2 distinct token hits) -> `source: Heuristic`,
//!    `confidence: 0.6`.
//!
//! Suggested links are persisted via [`MailDb::upsert_suggested_link`], which
//! strictly preserves existing `Confirmed` and `Dismissed` links.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::mail::db::MailDb;
use crate::mail::error::MailError;
use crate::mail::service::MailService;
use crate::mail::sync::current_time_ms;
use crate::mail::types::{
    MailSpaceLink, MailSpaceLinkSource, MailSpaceLinkState, MailThreadDetail, SpaceMailRule,
};
use crate::storage::Db;

const OVERVIEW_CHAR_LIMIT: usize = 1_500;
const RECENT_SESSIONS_LIMIT: usize = 5;
const RULE_CONFIDENCE: f32 = 1.0;
const REPO_CONFIDENCE: f32 = 0.9;
const AGENT_CONFIDENCE: f32 = 0.85;
const TOKEN_CONFIDENCE: f32 = 0.6;

const STOP_WORDS_RAW: &str = "\
about after again against all also and any are back been before best between both but can code \
com could dear default desktop did docs documents does doing done downloads each email folder for \
from fwd get had has have hello her here hey him his home how http https into its just let like \
mail mailto main make master may more most need net new next not now off old one only org other \
our out over please project put regards repo said same say see send sent she should some src \
subject such take temp test tests than thank thanks that the their them then there these they \
this those through time tmp too two update use used user users using var very want was way week \
were what when where which while who will with work would www you your";

fn stop_words() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| STOP_WORDS_RAW.split_whitespace().collect())
}

/// Parsed remote coordinate from a Space's `.git/config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRemote {
    pub host: String,
    pub org: String,
    pub repo: String,
}

/// Compact summary of an active (non-archived) Task in a Space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskSnippet {
    pub id: String,
    pub number: i64,
    pub title: String,
    pub stage_slug: String,
}

/// Read-only context snapshot for one coding Space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceContextEntry {
    pub space_path: String,
    pub name: String,
    pub git_remotes: Vec<GitRemote>,
    pub active_tasks: Vec<TaskSnippet>,
    pub recent_sessions: Vec<String>,
    pub overview_excerpt: Option<String>,
}

struct CachedRemotes {
    mtime: Option<SystemTime>,
    remotes: Vec<GitRemote>,
}

/// Read-only index over Archimedes Spaces, git remotes, active Tasks, and
/// recent Sessions for Tier-1 offline matching and Tier-2 Agent context tools.
pub struct SpaceIndex {
    db: Arc<Db>,
    // Per-space derived cache (independent per-key entries -> recover on poison).
    remote_cache: Mutex<HashMap<PathBuf, CachedRemotes>>,
}

impl SpaceIndex {
    pub fn new(db: Arc<Db>) -> Self {
        Self {
            db,
            remote_cache: Mutex::new(HashMap::new()),
        }
    }

    /// Snapshots all registered Spaces, their git remotes, active non-archived
    /// Tasks (via `Db::list_tasks` — never `Db::get_board`), and recent Session
    /// titles. Only reads `CONTEXT.md` / `README.md` when `include_overview` is
    /// `true` (Tier-2).
    pub fn snapshot(&self, include_overview: bool) -> Result<Vec<SpaceContextEntry>, MailError> {
        self.snapshot_filtered(None, include_overview)
    }

    pub fn snapshot_filtered(
        &self,
        space_path: Option<&str>,
        include_overview: bool,
    ) -> Result<Vec<SpaceContextEntry>, MailError> {
        let mut spaces = self
            .db
            .list_spaces()
            .map_err(|e| MailError::Db(e.to_string()))?;

        if let Some(wanted) = space_path.map(str::trim).filter(|s| !s.is_empty()) {
            let canonical_wanted = std::fs::canonicalize(wanted)
                .ok()
                .map(|p| p.to_string_lossy().to_string());
            spaces.retain(|s| {
                s.path == wanted || canonical_wanted.as_deref() == Some(s.path.as_str())
            });
        }

        let sessions = self
            .db
            .list_sessions(false)
            .map_err(|e| MailError::Db(e.to_string()))?;
        let recency_map: HashMap<String, i64> = self
            .db
            .session_recency()
            .map_err(|e| MailError::Db(e.to_string()))?
            .into_iter()
            .map(|r| (r.session_id, r.last_active_at))
            .collect();

        let mut sessions_by_cwd: HashMap<&str, Vec<(i64, &str, &str)>> = HashMap::new();
        for sess in &sessions {
            let Some(title) = sess
                .title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            else {
                continue;
            };
            let last_active = recency_map
                .get(&sess.id)
                .copied()
                .unwrap_or(sess.created_at);
            sessions_by_cwd.entry(sess.cwd.as_str()).or_default().push((
                last_active,
                sess.id.as_str(),
                title,
            ));
        }

        let mut entries = Vec::with_capacity(spaces.len());
        for space in spaces {
            let path = Path::new(&space.path);
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| !n.is_empty())
                .unwrap_or(&space.path)
                .to_string();
            let git_remotes = self.cached_git_remotes(path);

            let active_tasks = self
                .db
                .list_tasks(&space.path)
                .map_err(|e| MailError::Db(e.to_string()))?
                .into_iter()
                .filter(|t| !t.archived)
                .map(|t| TaskSnippet {
                    id: t.id,
                    number: t.number,
                    title: t.title,
                    stage_slug: t.stage_slug,
                })
                .collect();

            let mut recent_sessions = Vec::new();
            if let Some(list) = sessions_by_cwd.get_mut(space.path.as_str()) {
                list.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(a.1)));
                for (_, _, title) in list.iter().take(RECENT_SESSIONS_LIMIT) {
                    recent_sessions.push((*title).to_string());
                }
            }

            let overview_excerpt = if include_overview {
                read_overview_excerpt(path)
            } else {
                None
            };

            entries.push(SpaceContextEntry {
                space_path: space.path,
                name,
                git_remotes,
                active_tasks,
                recent_sessions,
                overview_excerpt,
            });
        }
        Ok(entries)
    }

    /// Runs deterministic offline Tier-1 matching for `thread`, persisting any
    /// suggested links without overwriting `Confirmed` or `Dismissed` links,
    /// and returns the thread's current persisted Space links.
    pub fn match_thread_tier1(
        &self,
        mail_db: &MailDb,
        thread: &MailThreadDetail,
    ) -> Result<Vec<MailSpaceLink>, MailError> {
        self.match_thread_tier1_with_list_ids(mail_db, thread, &[])
    }

    pub fn match_thread_tier1_with_list_ids(
        &self,
        mail_db: &MailDb,
        thread: &MailThreadDetail,
        extra_list_ids: &[&str],
    ) -> Result<Vec<MailSpaceLink>, MailError> {
        let rules = mail_db.list_space_rules(None)?;
        let entries = self.snapshot(false)?;
        let corpus = ThreadCorpus::from_thread(thread, extra_list_ids);
        let now_ms = current_time_ms();

        let mut candidates: HashMap<String, MailSpaceLink> = HashMap::new();

        // 1. Explicit space_mail_rules (highest priority, confidence 1.0).
        for rule in &rules {
            if rule_matches(rule, &corpus) {
                candidates
                    .entry(rule.space_path.clone())
                    .or_insert_with(|| MailSpaceLink {
                        id: format!("lnk_{}", uuid::Uuid::new_v4().simple()),
                        account_id: thread.summary.account_id.clone(),
                        thread_id: thread.summary.id.clone(),
                        space_path: rule.space_path.clone(),
                        task_id: None,
                        state: MailSpaceLinkState::Suggested,
                        source: MailSpaceLinkSource::Rule,
                        reason: format!(
                            "Matched space rule ({}: {})",
                            rule.pattern_type, rule.pattern
                        ),
                        confidence: RULE_CONFIDENCE,
                        updated_at_ms: now_ms,
                    });
            }
        }

        // 2. Exact org/repo / [org/repo] / List-Id + #task-number (confidence 0.9).
        for entry in &entries {
            if candidates.contains_key(&entry.space_path) {
                continue;
            }
            if let Some(remote) = match_git_remote(&entry.git_remotes, &corpus) {
                let matched_task = match_task_number(&entry.active_tasks, &corpus.task_numbers);
                let reason = match matched_task {
                    Some(task) => format!(
                        "Matched repository {}/{} and task #{}",
                        remote.org, remote.repo, task.number
                    ),
                    None => format!("Matched repository {}/{}", remote.org, remote.repo),
                };
                candidates.insert(
                    entry.space_path.clone(),
                    MailSpaceLink {
                        id: format!("lnk_{}", uuid::Uuid::new_v4().simple()),
                        account_id: thread.summary.account_id.clone(),
                        thread_id: thread.summary.id.clone(),
                        space_path: entry.space_path.clone(),
                        task_id: matched_task.map(|t| t.id.clone()),
                        state: MailSpaceLinkState::Suggested,
                        source: MailSpaceLinkSource::Heuristic,
                        reason,
                        confidence: REPO_CONFIDENCE,
                        updated_at_ms: now_ms,
                    },
                );
            }
        }

        // 3. Stop-word-filtered token overlap against Space basename (>=4 chars)
        //    and active Task titles (>=2 distinct token hits) (confidence 0.6).
        for entry in &entries {
            if candidates.contains_key(&entry.space_path) {
                continue;
            }
            if let Some((task_id, reason)) = match_token_overlap(entry, &corpus) {
                candidates.insert(
                    entry.space_path.clone(),
                    MailSpaceLink {
                        id: format!("lnk_{}", uuid::Uuid::new_v4().simple()),
                        account_id: thread.summary.account_id.clone(),
                        thread_id: thread.summary.id.clone(),
                        space_path: entry.space_path.clone(),
                        task_id,
                        state: MailSpaceLinkState::Suggested,
                        source: MailSpaceLinkSource::Heuristic,
                        reason,
                        confidence: TOKEN_CONFIDENCE,
                        updated_at_ms: now_ms,
                    },
                );
            }
        }

        for link in candidates.values() {
            mail_db.upsert_suggested_link(link)?;
        }

        mail_db.list_links_for_thread(&thread.summary.account_id, &thread.summary.id)
    }

    fn cached_git_remotes(&self, space_path: &Path) -> Vec<GitRemote> {
        let mtime = resolve_git_config_path(space_path)
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok());
        {
            let guard = self.remote_cache.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(cached) = guard.get(space_path) {
                if cached.mtime == mtime {
                    return cached.remotes.clone();
                }
            }
        }
        let parsed = parse_git_config_remotes(space_path);
        let mut guard = self.remote_cache.lock().unwrap_or_else(|p| p.into_inner());
        guard.insert(
            space_path.to_path_buf(),
            CachedRemotes {
                mtime,
                remotes: parsed.clone(),
            },
        );
        parsed
    }
}

impl MailService {
    /// Returns Tier-2 Space context snapshots (including project overview
    /// excerpts), optionally filtered to a single `space_path`.
    pub fn list_spaces_context(
        &self,
        space_path: Option<&str>,
    ) -> Result<Vec<SpaceContextEntry>, MailError> {
        let index = self.space_index().ok_or_else(|| {
            MailError::InvalidInput("space index is not configured on MailService".into())
        })?;
        index.snapshot_filtered(space_path, true)
    }

    /// Proposes an Agent-authored `Suggested` Space Link for a mail thread,
    /// preserving any existing `Confirmed` or `Dismissed` link.
    /// Returns `(link, persisted_or_updated)`.
    pub fn link_mail_to_space(
        &self,
        account_id: &str,
        thread_id: &str,
        space_path: &str,
        task_id: Option<&str>,
        reason: &str,
    ) -> Result<(MailSpaceLink, bool), MailError> {
        let account_id = account_id.trim();
        let thread_id = thread_id.trim();
        let space_path = space_path.trim();
        let reason = reason.trim();
        if account_id.is_empty()
            || thread_id.is_empty()
            || space_path.is_empty()
            || reason.is_empty()
        {
            return Err(MailError::InvalidInput(
                "account_id, conversation_id, space_path, and reason must be non-empty".into(),
            ));
        }
        if self.db().get_thread(account_id, thread_id)?.is_none() {
            return Err(MailError::NotFound(format!(
                "conversation `{thread_id}` not found in account `{account_id}`"
            )));
        }

        let link = MailSpaceLink {
            id: format!("lnk_{}", uuid::Uuid::new_v4().simple()),
            account_id: account_id.to_string(),
            thread_id: thread_id.to_string(),
            space_path: space_path.to_string(),
            task_id: task_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            state: MailSpaceLinkState::Suggested,
            source: MailSpaceLinkSource::Agent,
            reason: reason.to_string(),
            confidence: AGENT_CONFIDENCE,
            updated_at_ms: current_time_ms(),
        };
        let changed = self.db().upsert_suggested_link(&link)?;
        Ok((link, changed))
    }
}

/// Parses `.git/config` `[remote "..."]` `url =` lines into `(host, org, repo)`
/// tuples for HTTPS, `git@host:org/repo`, and `ssh://git@host/org/repo` remotes.
pub fn parse_git_config_remotes(space_path: &Path) -> Vec<GitRemote> {
    let Some(config_path) = resolve_git_config_path(space_path) else {
        return Vec::new();
    };
    let Ok(contents) = std::fs::read_to_string(config_path) else {
        return Vec::new();
    };

    let mut remotes = Vec::new();
    let mut seen: HashSet<(String, String, String)> = HashSet::new();
    let mut in_remote_section = false;

    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let lower = line.to_ascii_lowercase();
            in_remote_section = lower.starts_with("[remote ") || lower == "[remote]";
            continue;
        }
        if !in_remote_section {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("url") {
            continue;
        }
        let cleaned = val.trim().trim_matches('"').trim_matches('\'');
        if let Some(remote) = parse_remote_url(cleaned) {
            let dedupe_key = (
                remote.host.to_ascii_lowercase(),
                remote.org.to_ascii_lowercase(),
                remote.repo.to_ascii_lowercase(),
            );
            if seen.insert(dedupe_key) {
                remotes.push(remote);
            }
        }
    }
    remotes
}

fn resolve_git_config_path(space_path: &Path) -> Option<PathBuf> {
    let dot_git = space_path.join(".git");
    if dot_git.is_dir() {
        let cfg = dot_git.join("config");
        return cfg.is_file().then_some(cfg);
    }
    if dot_git.is_file() {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let raw = text
            .lines()
            .find_map(|l| l.trim().strip_prefix("gitdir:"))?
            .trim();
        let git_dir = if Path::new(raw).is_absolute() {
            PathBuf::from(raw)
        } else {
            space_path.join(raw)
        };
        let direct = git_dir.join("config");
        if direct.is_file() {
            return Some(direct);
        }
        if let Ok(common_raw) = std::fs::read_to_string(git_dir.join("commondir")) {
            let common = common_raw.trim();
            let common_dir = if Path::new(common).is_absolute() {
                PathBuf::from(common)
            } else {
                git_dir.join(common)
            };
            let cfg = common_dir.join("config");
            if cfg.is_file() {
                return Some(cfg);
            }
        }
    }
    None
}

fn parse_remote_url(url: &str) -> Option<GitRemote> {
    let (host_part, path_part) = if let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .or_else(|| url.strip_prefix("ssh://"))
    {
        let (authority, path) = rest.split_once('/')?;
        let host_with_port = authority
            .rsplit_once('@')
            .map(|(_, h)| h)
            .unwrap_or(authority);
        let host = host_with_port
            .split_once(':')
            .map(|(h, _)| h)
            .unwrap_or(host_with_port);
        (host, path)
    } else if !url.contains("://") {
        let (left, path) = url.split_once(':')?;
        if left.contains('/') {
            return None;
        }
        let host = left.rsplit_once('@').map(|(_, h)| h).unwrap_or(left);
        (host, path)
    } else {
        return None;
    };

    let host = host_part.trim().to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }

    let trimmed_path = path_part.trim().trim_matches('/');
    let without_git = trimmed_path
        .strip_suffix(".git")
        .or_else(|| trimmed_path.strip_suffix(".GIT"))
        .unwrap_or(trimmed_path);
    let segments: Vec<&str> = without_git
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if segments.len() < 2 {
        return None;
    }

    let repo = (*segments.last()?).to_string();
    let org = segments[..segments.len() - 1].join("/");
    if org.is_empty() || repo.is_empty() {
        return None;
    }
    Some(GitRemote { host, org, repo })
}

fn read_overview_excerpt(space_path: &Path) -> Option<String> {
    for filename in ["CONTEXT.md", "README.md"] {
        let candidate = space_path.join(filename);
        let Ok(raw) = std::fs::read_to_string(&candidate) else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let excerpt: String = trimmed.chars().take(OVERVIEW_CHAR_LIMIT).collect();
        return Some(excerpt);
    }
    None
}

struct ThreadCorpus {
    sender_emails: Vec<String>,
    sender_domains: Vec<String>,
    subjects: Vec<String>,
    combined_lower: String,
    tokens: HashSet<String>,
    task_numbers: Vec<i64>,
}

impl ThreadCorpus {
    fn from_thread(thread: &MailThreadDetail, extra_list_ids: &[&str]) -> Self {
        let mut sender_emails = Vec::new();
        let mut sender_domains = Vec::new();
        let mut subjects = Vec::new();
        let mut combined = String::new();

        if !thread.summary.subject.is_empty() {
            subjects.push(thread.summary.subject.to_ascii_lowercase());
            combined.push_str(&thread.summary.subject);
            combined.push('\n');
        }
        if !thread.summary.snippet.is_empty() {
            combined.push_str(&thread.summary.snippet);
            combined.push('\n');
        }

        let mut push_sender = |email: &str| {
            let lower = email.trim().to_ascii_lowercase();
            if lower.is_empty() {
                return;
            }
            if let Some((_, domain)) = lower.rsplit_once('@') {
                if !domain.is_empty() {
                    sender_domains.push(domain.to_string());
                }
            }
            sender_emails.push(lower);
        };

        if thread.messages.is_empty() {
            for addr in &thread.summary.participants {
                push_sender(&addr.email);
                combined.push_str(&addr.email);
                combined.push(' ');
            }
        } else {
            for msg in &thread.messages {
                for addr in &msg.from {
                    push_sender(&addr.email);
                    combined.push_str(&addr.email);
                    combined.push(' ');
                    if let Some(name) = &addr.name {
                        combined.push_str(name);
                        combined.push(' ');
                    }
                }
                for addr in msg.to.iter().chain(&msg.cc).chain(&msg.reply_to) {
                    combined.push_str(&addr.email);
                    combined.push(' ');
                }
                if !msg.subject.is_empty() {
                    subjects.push(msg.subject.to_ascii_lowercase());
                    combined.push_str(&msg.subject);
                    combined.push('\n');
                }
                if let Some(text) = &msg.text_body {
                    combined.push_str(text);
                    combined.push('\n');
                } else if !msg.preview.is_empty() {
                    combined.push_str(&msg.preview);
                    combined.push('\n');
                }
                if let Some(unsub) = &msg.list_unsubscribe {
                    combined.push_str(unsub);
                    combined.push('\n');
                }
            }
        }

        for list_id in extra_list_ids {
            combined.push_str(list_id);
            combined.push('\n');
        }

        let combined_lower = combined.to_ascii_lowercase();
        let tokens = tokenize(&combined_lower, 3);
        let task_numbers = extract_task_numbers(&combined_lower);

        Self {
            sender_emails,
            sender_domains,
            subjects,
            combined_lower,
            tokens,
            task_numbers,
        }
    }
}

fn rule_matches(rule: &SpaceMailRule, corpus: &ThreadCorpus) -> bool {
    let pat = rule.pattern.trim().to_ascii_lowercase();
    if pat.is_empty() {
        return false;
    }
    match rule.pattern_type.trim().to_ascii_lowercase().as_str() {
        "sender_domain" => {
            let domain_pat = pat.trim_start_matches('@');
            corpus.sender_domains.iter().any(|d| d == domain_pat)
        }
        "sender_email" => corpus.sender_emails.iter().any(|e| e == &pat),
        "subject_contains" => corpus.subjects.iter().any(|s| s.contains(&pat)),
        _ => false,
    }
}

fn match_git_remote<'a>(remotes: &'a [GitRemote], corpus: &ThreadCorpus) -> Option<&'a GitRemote> {
    for remote in remotes {
        let org_repo = format!("{}/{}", remote.org, remote.repo).to_ascii_lowercase();
        if contains_bounded(&corpus.combined_lower, &org_repo) {
            return Some(remote);
        }
        // GitHub / GitLab `List-Id` reversed form: `<repo.org.host>`
        let reversed_org = remote.org.split('/').rev().collect::<Vec<_>>().join(".");
        let list_id_needle =
            format!("{}.{}.{}", remote.repo, reversed_org, remote.host).to_ascii_lowercase();
        if contains_bounded(&corpus.combined_lower, &list_id_needle) {
            return Some(remote);
        }
    }
    None
}

fn contains_bounded(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(needle) {
        let idx = start + rel;
        let end = idx + needle.len();
        let before_ok = idx == 0 || !is_ident_byte(bytes[idx - 1]);
        let after_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
        if before_ok && after_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn extract_task_numbers(text: &str) -> Vec<i64> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let after_ok = j == bytes.len() || !bytes[j].is_ascii_alphanumeric();
            if before_ok && j > i + 1 && after_ok {
                if let Ok(num) = text[i + 1..j].parse::<i64>() {
                    if !out.contains(&num) {
                        out.push(num);
                    }
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

fn match_task_number<'a>(tasks: &'a [TaskSnippet], numbers: &[i64]) -> Option<&'a TaskSnippet> {
    for &num in numbers {
        if let Some(found) = tasks.iter().find(|t| t.number == num) {
            return Some(found);
        }
    }
    None
}

fn match_token_overlap(
    entry: &SpaceContextEntry,
    corpus: &ThreadCorpus,
) -> Option<(Option<String>, String)> {
    // Check active Task titles for >= 2 distinct non-stopword token hits.
    let mut best_task: Option<(&TaskSnippet, Vec<String>)> = None;
    for task in &entry.active_tasks {
        let title_tokens = tokenize(&task.title.to_ascii_lowercase(), 3);
        let mut hits: Vec<String> = title_tokens
            .into_iter()
            .filter(|tok| corpus.tokens.contains(tok))
            .collect();
        if hits.len() >= 2 {
            hits.sort();
            let replace = match &best_task {
                None => true,
                Some((prev, prev_hits)) => {
                    hits.len() > prev_hits.len()
                        || (hits.len() == prev_hits.len() && task.number < prev.number)
                }
            };
            if replace {
                best_task = Some((task, hits));
            }
        }
    }

    // Check Space basename (>= 4 chars, non-stopword).
    let basename_lower = entry.name.to_ascii_lowercase();
    let basename_whole_hit = basename_lower.chars().count() >= 4
        && !is_stop_word(&basename_lower)
        && contains_bounded(&corpus.combined_lower, &basename_lower);
    let basename_token_hit = tokenize(&basename_lower, 4)
        .into_iter()
        .find(|tok| corpus.tokens.contains(tok));
    let basename_hit = if basename_whole_hit {
        Some(entry.name.clone())
    } else {
        basename_token_hit
    };

    match (best_task, basename_hit) {
        (Some((task, hits)), Some(base)) => Some((
            Some(task.id.clone()),
            format!(
                "Matched space `{base}` and task #{} keywords ({})",
                task.number,
                hits.join(", ")
            ),
        )),
        (Some((task, hits)), None) => Some((
            Some(task.id.clone()),
            format!(
                "Matched task #{} keywords ({})",
                task.number,
                hits.join(", ")
            ),
        )),
        (None, Some(base)) => Some((None, format!("Matched space name `{base}`"))),
        (None, None) => None,
    }
}

fn tokenize(text: &str, min_len: usize) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|tok| tok.chars().count() >= min_len && !is_stop_word(tok))
        .map(str::to_string)
        .collect()
}

fn is_stop_word(token: &str) -> bool {
    stop_words().contains(token)
}
