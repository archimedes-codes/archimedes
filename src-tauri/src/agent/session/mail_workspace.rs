//! The mail-workspace directory as the EXCLUSION EVIDENCE for rows that outlived the
//! email surface (ADR 0132) — this module implements no mail, and that is the point.
//!
//! ADR 0132 gave a Mail Session a private `cwd`, `<app_data_dir>/archimedes/
//! mail-workspace/`, deliberately NOT registered as a Space. Its isolation story was
//! that `cwd`: the tenant was invisible to the Spaces sidebar and to Settings →
//! Detached sessions because a filter hid its rows, and the deleted `mail_sessions`
//! marker table was the primary marker with this directory as the backstop.
//!
//! The email surface is gone, so nothing writes a `mail_sessions` row and nothing
//! creates the directory. `archimedes.db` on ANY machine that ever used Mail Mode
//! still holds `sessions` rows whose `cwd` is that directory — rows written while
//! Mail Mode existed, whose tenant code no longer exists to read them. With the
//! filter gone those rows are indistinguishable from ordinary coding Sessions:
//! `list_sessions` returns them, Settings → Detached sessions classifies them there
//! (their `cwd` matches no `spaces.path`, and `src/lib/storedSessionRows.ts` partitions
//! the snapshot by `archived` and live ids with no `cwd` filter at all), so
//! "Reopen Space" opens `mail-workspace` as a tab and "Clear all" wipes the
//! transcripts. Resuming one is worse: the coding path would apply the FULL toolset
//! to a session that was started with a mail allowlist that no longer resolves.
//!
//! So the directory's two spellings survive as a filter input and nothing else. This
//! is the twin of the Chat tenant's [`super::chat_workspace`], down to the shape of
//! the function, and it inherits both of that module's constraints unchanged:
//!
//!   * it MUST NOT create the directory. The Chat module's reason still holds — a
//!     list filter runs on the boot path and must not materialize a workspace as a
//!     side effect of asking where it is — and here the reason is stronger: creating
//!     `mail-workspace/` on a machine that never used Mail Mode would answer "a Mail
//!     Session once ran here" with a directory this module just made;
//!   * it answers `None` when the directory does not resolve on disk, and `None`
//!     means "no Mail Session ever ran here", NEVER "hide every row". The deleted
//!     Mail start path CREATED the directory, so an absent one is real evidence of an
//!     absence, and a filter that read it as "exclude everything" would empty the
//!     Spaces sidebar of every ordinary coding Session.
//!
//! Matching is the `cwd_matches` PATH-EQUALITY rule in `storage/db/tenant_filter.rs`
//! — the same two spellings for the same reason (a `cwd` column carries either), and
//! never a prefix test and never a canonicalization of the row's own `cwd`.
//!
//! Lives beside its Chat twin rather than folded into `mod.rs`'s filter block for
//! three reasons: `agent/session/` is a module-per-subject tree and the Chat half of
//! this pair already has one; the two spellings must have ONE owner (the deleted
//! `mail/workspace.rs` owned them for Mail, and a second copy at the call site is how
//! the pair drifts); and `mod.rs` is the tree's second-largest production file, which
//! is not where a rule with this much prose belongs. The deleted `mail_session.rs`
//! guard is deliberately NOT reinstated — the module it would have guarded is gone,
//! and a guard that refuses to resume an id whose tenant can no longer be started is
//! a door with no room behind it. What is restored here is the half of ADR 0132 that
//! protects rows the app can no longer create.

use std::path::Path;

/// The mail workspace's directory name under the app data dir — the spelling the
/// deleted `MailService::open` joined onto `app_data_dir`
/// (`git show 265c2a6c:src-tauri/src/mail/service.rs`), and the sibling of Chat's
/// `chat-workspace`.
///
/// The `archimedes` component ADR 0132 quotes in full (`<app_data_dir>/archimedes/
/// mail-workspace/`) is resolved ONCE, in `lib.rs`'s `setup()` — `app_data_dir` arrives
/// there as `dirs::data_dir().join("archimedes")` and the manager is handed that — so
/// this name is the whole of what a filter needs to derive.
const MAIL_WORKSPACE_DIR_NAME: &str = "mail-workspace";

/// The mail workspace's configured path — a pure join, NO side effects, and NOT
/// creating the directory: it is the `raw` key
/// [`mail_workspace_cwd_keys`] contributes, and it is read on the boot path.
pub(super) fn mail_workspace_dir(app_data_dir: &Path) -> std::path::PathBuf {
    app_data_dir.join(MAIL_WORKSPACE_DIR_NAME)
}

/// Both spellings a stored Mail-Session row's `cwd` can carry, or `None` when the
/// directory does not resolve on disk — the `cwd_keys` for a tenant filter's mail
/// leg, and the twin of
/// [`super::chat_workspace::chat_workspace_cwd_keys`].
///
/// `pub(crate)`, and only because the second filter site is outside this tree:
/// [`SessionManager::mail_workspace_cwd_keys`] (`chat_session.rs`) is the door
/// `commands/history.rs`'s recency read uses, exactly as its Chat twin is the door
/// for the same read. Production callers do not name THIS function — both filter
/// blocks go through the manager, so the app data dir keeps its one resolution.
///
/// NON-CREATING, and the reason is stated in the module header: this is called from a
/// boot-path list read, so the canonical half is a bare `canonicalize` and not an
/// ensure-and-return. There is no Chat-style `ensure_*` twin on purpose — nothing
/// creates this directory any more, and a creating half here would be the first code
/// in the tree to materialize it.
///
/// `None` means **"no Mail Session ever ran here"**, not "exclude everything" (both
/// reasons are in the module header). The caller hands it to
/// [`crate::storage::TenantFilter::cwd_keys`] unchanged, where `None` — like
/// `Some(vec![])` — excludes nobody.
///
/// Canonical FIRST, then raw: the canonical one is what the deleted start path stored
/// (it canonicalized before `Db::record_session`, so a well-behaved row carries it),
/// the raw configured one is the backstop for a row written by a path that skipped
/// canonicalization. A spelling that is not UTF-8 cannot have been stored in a
/// `sessions.cwd` TEXT column in the first place, so skipping one is not a hole.
pub(crate) fn mail_workspace_cwd_keys(app_data_dir: &Path) -> Option<Vec<String>> {
    let canonical = std::fs::canonicalize(mail_workspace_dir(app_data_dir)).ok()?;
    let raw = mail_workspace_dir(app_data_dir);
    let mut keys = Vec::with_capacity(2);
    for path in [&canonical, raw.as_path()] {
        if let Some(key) = path.to_str() {
            let key = key.to_string();
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    (!keys.is_empty()).then_some(keys)
}

/// [`mail_workspace_cwd_keys`] applied to the app data dir a manager was handed, or
/// `None` when there was none.
///
/// Kept as the module's OWN door so the "unwired manager" half of the contract is
/// testable next to the rule it implements rather than only through
/// `SessionManager::list_sessions`: `None` in, `None` out, so a manager whose builder
/// was never handed a data dir contributes an empty filter and hides nothing rather
/// than guessing. Production does not call it - `mod.rs`'s filter block is already
/// inside the `if let Some(app_data)` the guard gives it - and that is the point: the
/// guard's behaviour is pinned here, once, without a second copy of the resolution.
#[cfg(test)]
pub(super) fn manager_mail_workspace_cwd_keys(app_data_dir: Option<&Path>) -> Option<Vec<String>> {
    app_data_dir.and_then(mail_workspace_cwd_keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::SessionManager;
    use crate::test_support::ScratchDir;

    #[test]
    fn the_directory_is_the_mail_workspace_spelling_and_asking_does_not_create_it() {
        let app_data = ScratchDir::in_env_temp("mail-workspace-", "appdata");
        let configured = mail_workspace_dir(app_data.path());

        assert_eq!(
            configured.file_name().and_then(|n| n.to_str()),
            Some("mail-workspace"),
            "the name must be the one the deleted `MailService::open` joined onto the app \
             data dir, or every pre-existing row's `cwd` stops matching and ADR 0132's \
             exclusion silently returns to being off"
        );
        assert!(
            !configured.exists(),
            "the fixture must start in the state a machine that never used Mail Mode is in"
        );

        assert_eq!(
            mail_workspace_cwd_keys(app_data.path()),
            None,
            "an absent directory answers None - 'no Mail Session ever ran here'"
        );
        assert!(
            !configured.exists(),
            "a LIST filter calls this on the boot path; a filter that materialized \
             `mail-workspace/` would make its own `None` unreachable on the very machines \
             it exists for"
        );
    }

    #[test]
    fn both_spellings_are_reported_and_the_canonical_one_comes_first() {
        let app_data = ScratchDir::in_env_temp("mail-workspace-", "appdata");
        let configured = mail_workspace_dir(app_data.path());
        // The shape a row that once ran here leaves behind: the directory exists (the
        // deleted start path created it) and this module never has to create anything.
        std::fs::create_dir_all(&configured).unwrap();
        let canonical = std::fs::canonicalize(&configured).unwrap();

        let keys = mail_workspace_cwd_keys(app_data.path()).expect("the directory resolves");
        assert_eq!(
            keys[0],
            canonical.display().to_string(),
            "canonical FIRST - the spelling a well-behaved row carries: {keys:?}"
        );
        assert!(
            keys.iter()
                .any(|k| k == configured.to_str().expect("a temp path is UTF-8")),
            "the RAW configured spelling must be a key - the backstop for a row written \
             by a path that skipped canonicalization: {keys:?}"
        );
        assert!(
            keys.len() <= 2,
            "two spellings at most, one per spelling: {keys:?}"
        );
    }

    #[test]
    fn the_door_the_recency_read_goes_through_excludes_nobody_when_unwired() {
        // The SAME rule as the test above, read through the door
        // `commands/history.rs`'s recency filter is handed:
        // `SessionManager::mail_workspace_cwd_keys()` answers `None` for a manager
        // with no data dir wired, so the mail leg contributes an empty filter and the
        // recency read excludes nobody rather than hiding every row on a guess.
        // `list_sessions` reaches the same answer through its own
        // `if let Some(app_data)` guard, and the two must not diverge: the surfaces
        // agree on WHICH rows are Mail's or the exclusion is only half applied.
        let manager = SessionManager::new(std::env::temp_dir());
        assert_eq!(
            manager.mail_workspace_cwd_keys(),
            None,
            "an unwired manager has no mail workspace to exclude"
        );

        let app_data = ScratchDir::in_env_temp("mail-workspace-", "appdata");
        manager.attach_chat_workspace(app_data.path().to_path_buf());
        assert_eq!(
            manager.mail_workspace_cwd_keys(),
            None,
            "a wired manager whose directory is absent answers `None` - 'no Mail \
             Session ever ran here' - and created nothing on the way to that answer"
        );
        assert!(
            !mail_workspace_dir(app_data.path()).exists(),
            "the recency read is a boot-path read and must not materialize the \
             directory it is asking about"
        );
    }

    #[test]
    fn an_unwired_manager_is_the_absent_directory_and_not_a_guess() {
        // The leg the filter block pushes is guarded by `if let Some(app_data)`, and
        // this is the half of that guard's contract that lives here: `None` in, `None`
        // out, so a manager whose builder was never handed a data dir contributes an
        // empty filter and hides nothing rather than panicking or excluding everyone.
        assert_eq!(manager_mail_workspace_cwd_keys(None), None);

        let app_data = ScratchDir::in_env_temp("mail-workspace-", "appdata");
        assert_eq!(manager_mail_workspace_cwd_keys(Some(app_data.path())), None);
        assert!(
            !mail_workspace_dir(app_data.path()).exists(),
            "and answering `None` created nothing"
        );
    }
}
