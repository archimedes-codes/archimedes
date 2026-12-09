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
use std::path::{Component, Path, PathBuf};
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
    ///
    /// `recent_sessions` excludes the Space-scoped tenants (Task Assistant,
    /// Scratchpad): they run in a Space's own `cwd`, so `cwd` cannot tell them from
    /// an ordinary Session, and their titles reach `list_spaces_context`'s rendered
    /// output. See the exclusion in [`Self::snapshot_filtered`].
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
        // The Space-scoped tenants — Task Assistant AND Scratchpad — run INSIDE a
        // Space's own `cwd`, which is the ONE key `sessions_by_cwd` buckets on, so
        // their auto-titled rows bucket into that Space exactly like an ordinary
        // coding Session and their titles are rendered into `recent_sessions`, i.e.
        // into text a model reads (`list_spaces_context` → the `list_spaces_context`
        // host tool, which a Scratchpad Session is itself granted). The marker rows
        // are the only evidence distinguishing them, and `list_sessions(false)`'s
        // `false` is `include_archived` — an archive filter, never a tenant filter —
        // so the exclusion is read here and applied per session below.
        //
        // THE ERROR PROPAGATES, ON PURPOSE. `unwrap_or_default()` would be the
        // fail-open shape — an unreadable marker table becomes "no tenants are
        // hidden" and the leak returns silently — and this module is one of the
        // surfaces the tenant filter exists to protect, so a read failure is a
        // `MailError::Db` like the two reads beside it.
        //
        // `sessions` is deliberately NOT filtered: `recency_map` is built from the
        // same read, and filtering the vector here would also strip the rows every
        // future consumer of this snapshot that is NOT `recent_sessions` still has a
        // use for. The exclusion belongs to the FIELD, so it is applied to the
        // bucketing loop and nowhere else.
        let hidden_space_session_ids = self
            .db
            .hidden_space_session_ids()
            .map_err(|e| MailError::Db(e.to_string()))?;

        let mut sessions_by_cwd: HashMap<&str, Vec<(i64, &str, &str)>> = HashMap::new();
        for sess in &sessions {
            if hidden_space_session_ids.contains(&sess.id) {
                continue;
            }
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
    ///
    /// **`space_path` must name a REGISTERED Space**, and what is persisted is the
    /// registered Space's own stored path — not the caller's string. That is not
    /// validation for its own sake. This verb is reachable by the Mail Session,
    /// whose only input is a third-party email, so the string that arrives here is
    /// the most attacker-controlled path in the Mail surface: a prompt-injected
    /// body telling the Agent to "link this to `/home/daniel/.ssh`" would otherwise
    /// write an arbitrary path into `mail_space_links`, which the Mail UI then
    /// renders and which `mail_open_space_session` / `mail_create_task_in_space`
    /// sit one click behind. Requiring membership in `SpaceIndex`'s own read of
    /// `Db::list_spaces` means the link can only ever point at a folder the user
    /// has already opened as a Space, and taking the path from the SPACE ROW rather
    /// than from the argument also makes the stored key agree with the board's key
    /// (`Db::upsert_space` stores the canonical form, and `list_links_for_space`
    /// matches the stored string exactly).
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
        let registered = self.require_registered_space(space_path)?;

        let link = MailSpaceLink {
            id: format!("lnk_{}", uuid::Uuid::new_v4().simple()),
            account_id: account_id.to_string(),
            thread_id: thread_id.to_string(),
            space_path: registered,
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

    /// Lexically resolves `.` and `..` in a path WITHOUT touching the filesystem.
    ///
    /// `std::fs::canonicalize` normally does this itself — but only where the
    /// platform is willing to. On Windows a path carrying the `\\?\` verbatim prefix
    /// (which is exactly what `canonicalize` returns there, so any caller who builds
    /// on a stored Space path inherits it) is handed to the kernel UNNORMALIZED:
    /// `\\?\C:\Users\runner\space\.` and `…\space\missing\..` both fail to resolve,
    /// and an already-opened Space is then reported as "not a registered Archimedes
    /// Space". Collapsing the components here makes the check depend on the string
    /// rather than on which normalization a given platform happens to apply.
    ///
    /// A `..` that would climb past the root is kept rather than dropped: the result
    /// is only ever compared against registered Space paths, so an unresolvable
    /// spelling simply fails to match and is refused — the safe direction for a check
    /// whose argument arrives from inside an email body.
    fn collapse_relative_components(raw: &str) -> PathBuf {
        let mut out = PathBuf::new();
        for component in Path::new(raw).components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    if !out.pop() {
                        out.push(component.as_os_str());
                    }
                }
                other => out.push(other.as_os_str()),
            }
        }
        out
    }

    /// Resolve a caller-supplied path to a registered Space's STORED path.
    ///
    /// Reads `Db::list_spaces` through the index's own handle rather than
    /// [`SpaceIndex::snapshot`]: the snapshot also parses git remotes and lists
    /// every Space's Tasks, none of which this check needs, and a verification
    /// gate should not be the most expensive read on the path it gates.
    ///
    /// Compares canonically on both sides — the caller may spell the path with a
    /// symlink or a `..`, and a Space row written by an older build may carry a
    /// non-canonical spelling — but returns the ROW's string, because that is the
    /// key every other reader matches on.
    ///
    /// The ORIGINAL spelling decides, and the lexically-collapsed spelling is used
    /// ONLY when the original cannot be resolved at all. Trying both and taking the
    /// first registered Space that matched either (what this did) is wrong whenever
    /// the two spellings name different directories, which is exactly what a symlink
    /// inside one registered Space pointing into another produces: `…/A/link/..`
    /// resolves into Space B on the filesystem while collapsing its components names
    /// Space A, and the loop returned whichever row `list_spaces` happened to yield
    /// first. Preferring the resolved path keeps the answer about the directory the
    /// caller actually named; the collapse stays as the fallback because a Windows
    /// verbatim-prefixed path (see [`Self::collapse_relative_components`]) cannot be
    /// resolved by `canonicalize` at all, and refusing an open Space for that reason
    /// was wave 1's bug. When the original DOES resolve, a collapsed spelling that
    /// disagrees is not a second opinion worth taking — it is the misfiling.
    fn require_registered_space(&self, space_path: &str) -> Result<String, MailError> {
        let index = self.space_index().ok_or_else(|| {
            MailError::InvalidInput(
                "no Space index is configured, so a Space Link cannot be verified against \
                 a registered Space"
                    .into(),
            )
        })?;
        let spaces = index
            .db
            .list_spaces()
            .map_err(|e| MailError::Db(e.to_string()))?;
        let wanted: Option<PathBuf> = std::fs::canonicalize(space_path)
            .ok()
            .or_else(|| std::fs::canonicalize(Self::collapse_relative_components(space_path)).ok());
        for space in spaces {
            if space.path == space_path {
                return Ok(space.path);
            }
            let same = std::fs::canonicalize(&space.path)
                .ok()
                .is_some_and(|have| wanted.as_ref() == Some(&have));
            if same {
                return Ok(space.path);
            }
        }
        Err(MailError::InvalidInput(format!(
            "`space_path` `{space_path}` is not a registered Archimedes Space — a Mail \
             Session may only link a conversation to a Space the user has already opened"
        )))
    }
}
