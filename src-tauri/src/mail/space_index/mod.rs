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
//! Suggested links are persisted via [`crate::mail::db::MailDb::upsert_suggested_link`],
//! which strictly preserves existing `Confirmed` and `Dismissed` links.

mod git;
mod matcher;

pub use git::{parse_git_config_remotes, GitRemote};

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::mail::error::MailError;
use crate::mail::service::MailService;
use crate::mail::sync::current_time_ms;
use crate::mail::types::{MailSpaceLink, MailSpaceLinkSource, MailSpaceLinkState};
use crate::storage::Db;

use git::{read_overview_excerpt, RemoteCache};

const RECENT_SESSIONS_LIMIT: usize = 5;
const AGENT_CONFIDENCE: f32 = 0.85;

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

/// Read-only index over Archimedes Spaces, git remotes, active Tasks, and
/// recent Sessions for Tier-1 offline matching and Tier-2 Agent context tools.
pub struct SpaceIndex {
    db: Arc<Db>,
    remote_cache: RemoteCache,
}

impl SpaceIndex {
    pub fn new(db: Arc<Db>) -> Self {
        Self {
            db,
            remote_cache: RemoteCache::new(),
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
            let git_remotes = self.remote_cache.get_or_parse(path);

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
