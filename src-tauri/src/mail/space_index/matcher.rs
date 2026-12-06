//! Deterministic offline Tier-1 thread-to-Space heuristic matcher.
//!
//! Runs zero-token matching in three priority tiers:
//! 1. Explicit `space_mail_rules` (`sender_domain`, `sender_email`,
//!    `subject_contains`) -> `source: Rule`, `confidence: 1.0`.
//! 2. Exact `org/repo` / GitHub-GitLab `[org/repo]` / `List-Id` + `#<number>`
//!    against active tasks -> `source: Heuristic`, `confidence: 0.9`.
//! 3. Stop-word-filtered token overlap against Space basename (>=4 chars) and
//!    active Task titles (>=2 distinct token hits) -> `source: Heuristic`,
//!    `confidence: 0.6`.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::mail::db::MailDb;
use crate::mail::error::MailError;
use crate::mail::sync::current_time_ms;
use crate::mail::types::{
    MailSpaceLink, MailSpaceLinkSource, MailSpaceLinkState, MailThreadDetail, SpaceMailRule,
};

use super::{GitRemote, SpaceContextEntry, SpaceIndex, TaskSnippet};

const RULE_CONFIDENCE: f32 = 1.0;
const REPO_CONFIDENCE: f32 = 0.9;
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

impl SpaceIndex {
    /// Matches ONLY explicit user-taught `space_mail_rules` (no fuzzy
    /// heuristics), persisting rule matches as `Confirmed` without overriding
    /// dismissed links. Used by default on sync/thread open when
    /// `MailSettings::auto_suggest_spaces` is `false`.
    pub fn match_thread_rules_only(
        &self,
        mail_db: &MailDb,
        thread: &MailThreadDetail,
    ) -> Result<Vec<MailSpaceLink>, MailError> {
        let rules = mail_db.list_space_rules(None)?;
        self.match_thread_rules_only_with_rules(mail_db, thread, &rules)
    }

    pub fn match_thread_rules_only_with_rules(
        &self,
        mail_db: &MailDb,
        thread: &MailThreadDetail,
        rules: &[SpaceMailRule],
    ) -> Result<Vec<MailSpaceLink>, MailError> {
        if !rules.is_empty() {
            let corpus = ThreadCorpus::from_thread(thread, &[]);
            let now_ms = current_time_ms();
            let mut matched_spaces: HashSet<String> = HashSet::new();
            for rule in rules {
                if !matched_spaces.contains(&rule.space_path) && rule_matches(rule, &corpus) {
                    matched_spaces.insert(rule.space_path.clone());
                    let link = MailSpaceLink {
                        id: format!("lnk_{}", uuid::Uuid::new_v4().simple()),
                        account_id: thread.summary.account_id.clone(),
                        thread_id: thread.summary.id.clone(),
                        space_path: rule.space_path.clone(),
                        task_id: None,
                        state: MailSpaceLinkState::Confirmed,
                        source: MailSpaceLinkSource::Rule,
                        reason: format!(
                            "Matched space rule ({}: {})",
                            rule.pattern_type, rule.pattern
                        ),
                        confidence: RULE_CONFIDENCE,
                        updated_at_ms: now_ms,
                    };
                    mail_db.upsert_rule_confirmed_link(&link)?;
                }
            }
        }
        mail_db.list_links_for_thread(&thread.summary.account_id, &thread.summary.id)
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
        self.match_thread_tier1_with_snapshot(mail_db, thread, extra_list_ids, &rules, &entries)
    }

    /// Runs Tier-1 matching using a pre-fetched rules + SpaceIndex snapshot so
    /// batch sync avoids repeating disk/DB snapshot work per thread.
    ///
    /// Explicit rules are persisted CONFIRMED (the same writer
    /// [`Self::match_thread_rules_only`] uses); only the heuristic tiers are
    /// persisted as suggestions, without overwriting `Confirmed` or
    /// `Dismissed` links. Returns the thread's current persisted Space links.
    pub fn match_thread_tier1_with_snapshot(
        &self,
        mail_db: &MailDb,
        thread: &MailThreadDetail,
        extra_list_ids: &[&str],
        rules: &[SpaceMailRule],
        entries: &[SpaceContextEntry],
    ) -> Result<Vec<MailSpaceLink>, MailError> {
        let corpus = ThreadCorpus::from_thread(thread, extra_list_ids);
        let now_ms = current_time_ms();

        // 1. Explicit space_mail_rules (highest priority, confidence 1.0) go
        //    through the CONFIRMED writer, exactly as the rules-only branch
        //    does: a taught rule is a standing instruction, so turning
        //    `auto_suggest_spaces` ON must not demote its matches to `Suggested`
        //    links that have to be re-accepted on every open. Their space paths
        //    seed `candidates` so the heuristic tiers below skip them, and the
        //    persist loop writes ONLY heuristic candidates — a rule-derived path
        //    is never written as Suggested from here.
        let mut candidates: HashMap<String, MailSpaceLink> = self
            .match_thread_rules_only_with_rules(mail_db, thread, rules)?
            .into_iter()
            .filter(|link| link.source == MailSpaceLinkSource::Rule)
            .map(|link| (link.space_path.clone(), link))
            .collect();

        // 2. Exact org/repo / [org/repo] / List-Id + #task-number (confidence 0.9).
        for entry in entries {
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
        for entry in entries {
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

        for link in candidates
            .values()
            .filter(|link| link.source == MailSpaceLinkSource::Heuristic)
        {
            mail_db.upsert_suggested_link(link)?;
        }

        mail_db.list_links_for_thread(&thread.summary.account_id, &thread.summary.id)
    }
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
                // Deliberately exclude `to` / `cc` / `reply_to` from the token
                // corpus: the recipient's own name/email appears on every
                // incoming message and would otherwise match any Space named
                // after the user on every single email in the inbox.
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
        start = idx + haystack[idx..].chars().next().map_or(1, char::len_utf8);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_bounded_handles_multibyte_utf8_without_panicking() {
        // Multi-byte needle after an ASCII identifier char fails boundary check
        // on the first occurrence and must advance by UTF-8 char length, not 1 byte.
        assert!(contains_bounded("xcafé and café", "café"));
        assert!(!contains_bounded("xcaféy", "café"));
        assert!(contains_bounded("a日本語と 日本語", "日本語"));
        assert!(!contains_bounded("a日本語b", "日本語"));
    }
}
