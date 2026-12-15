//! The Chat Client Mode's private `chat-workspace/` directory (ADR 0135).
//!
//! A Chat Session runs in ONE shared directory under the app data dir, the same
//! shape Mail's `mail-workspace/` has (ADR 0132): the tenant's isolation story
//! starts at its `cwd`, and the narrowed allowlist in [`super::chat_session`] is
//! what the session CANNOT do inside it. One directory for every Chat Session is
//! deliberate — a Chat Session belongs to no Space, so there is no per-Space path
//! to derive one from.
//!
//! This child module owns the directory's two spellings and nothing else, so the
//! question "where is the Chat workspace, and is it created?" has one home — the
//! Mail surface it was modelled on had the same one (`mail/workspace.rs`, deleted with
//! the email surface), and its surviving half lives in [`super::mail_workspace`],
//! which reads the mail workspace's spellings for ADR 0132's exclusion.
//!
//! # The two spellings, and why a filter needs both
//!
//! [`chat_workspace_cwd_keys`] answers "is this stored Session row's `cwd` the Chat
//! workspace?" WITHOUT creating anything, and it returns BOTH spellings, on the rule
//! [`super::mail_workspace`] states for the mail workspace and both modules share:
//!
//! * **canonical** — what `Db::record_session` actually stores, because
//!   [`ensure_chat_workspace`] canonicalizes before the row is written. This is
//!   the spelling a well-behaved row carries.
//! * **raw** — `chat_workspace_dir(app_data_dir)`, the configured spelling, the
//!   backstop for a row written by a path that skipped canonicalization: the
//!   crash window between `create_dir_all` and `canonicalize` leaves a real
//!   Chat Session whose stored `cwd` is the raw spelling. A filter that matched
//!   only the canonical form hides nothing in exactly the window where hiding
//!   matters (an unhidden Chat Session is a resumable Chat Session).
//!
//! Two constraints the Mail original states and this module inherits:
//!   * it MUST NOT create the directory — a read path (a list filter, a recency
//!     read) must not have the side effect of materializing a workspace;
//!   * it returns `None` when the workspace cannot be canonicalized, and a
//!     `None` means "no Chat Session was ever started here", NOT "hide every
//!     row". A filter that read `None` as "exclude everything" would empty the
//!     Spaces sidebar.
//!
//! Matching is PATH EQUALITY against the two keys (the `cwd_matches` rule in
//! `storage/db/tenant_filter.rs`) — never a prefix test, and never a
//! canonicalization of the row's own `cwd`.

use std::path::{Path, PathBuf};

use crate::agent::errors::SessionError;

/// The Chat workspace's directory name under the app data dir.
///
/// The ONE owner of the spelling, and it is the sibling of Mail's
/// `mail-workspace` — the directory [`super::mail_workspace`] derives its two
/// spellings from, joined onto the same app data dir by the same `lib.rs` value.
const CHAT_WORKSPACE_DIR_NAME: &str = "chat-workspace";

/// The configured path of the Chat workspace — a pure join, NO side effects.
///
/// The non-creating half of the pair, and the spelling the future
/// `chat_workspace_cwd_keys` (see the module header) contributes as the `raw`
/// key. Callers that need a directory they can `cd` into want
/// [`ensure_chat_workspace`].
pub(crate) fn chat_workspace_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(CHAT_WORKSPACE_DIR_NAME)
}

/// Create the Chat workspace if missing, then return its CANONICAL path.
///
/// The order is load-bearing and not interchangeable: `std::fs::canonicalize`
/// succeeds only on a path that ALREADY exists, so a fresh install — where no
/// Chat Session has ever run — would fail outright if `canonicalize` ran first.
/// `create_dir_all` therefore always runs first, and it is idempotent, so the
/// pair is what makes this safe to call on every start AND every resume.
///
/// Canonicalizing is not decoration: the canonical form is what
/// `Db::record_session` stores as the row's `cwd`, and that row is what the
/// tenant filter later compares against.
///
/// Both calls are real filesystem syscalls on the start/resume path, so the
/// async callers wrap this in `tauri::async_runtime::spawn_blocking` (the house
/// dialect, `commands/spaces.rs::space_for_path`) rather than running it inline
/// on a tokio worker.
pub(crate) fn ensure_chat_workspace(app_data_dir: &Path) -> Result<PathBuf, SessionError> {
    let dir = chat_workspace_dir(app_data_dir);
    std::fs::create_dir_all(&dir)
        .map_err(|e| SessionError::Io(format!("create chat workspace {}: {e}", dir.display())))?;
    std::fs::canonicalize(&dir).map_err(|e| {
        SessionError::Io(format!(
            "canonicalize chat workspace {}: {e}",
            dir.display()
        ))
    })
}

/// Both spellings a Chat row's `cwd` can carry, or `None` when the workspace does
/// not resolve on disk — the tenant filter's `cwd_keys`, and the twin of
/// [`super::mail_workspace::mail_workspace_cwd_keys`], which derives the same pair for
/// the mail workspace out of rows the app can no longer create.
///
/// NON-CREATING, deliberately: this is called from `list_sessions` and from the
/// recency read, both of which run on the boot path, and a read path that
/// materialized `chat-workspace/` would be creating a directory as a side effect of
/// asking where it is. That is also why the canonical half is a bare
/// `canonicalize` and not [`ensure_chat_workspace`].
///
/// `None` means **"no Chat Session was ever started here"**, not "exclude
/// everything": the start path CREATES the directory, so an absent workspace cannot
/// be any row's `cwd`. Both callers therefore hand it to `TenantFilter::cwd_keys`
/// unchanged, where `None` (like `Some(vec![])`) excludes nobody — a filter that
/// read an unreadable workspace as "hide it all" would empty the Spaces sidebar.
///
/// The `Vec` is the shape `TenantFilter::cwd_keys` takes, and both spellings go in
/// it: the canonical one is what `ensure_chat_workspace` → `Db::record_session`
/// stores, the raw one is the backstop for a row written between `create_dir_all`
/// and `canonicalize`. Matching is the `cwd_matches` path-equality rule — the
/// caller compares, and never canonicalizes the row's own `cwd`.
pub(crate) fn chat_workspace_cwd_keys(app_data_dir: &Path) -> Option<Vec<String>> {
    let canonical = std::fs::canonicalize(chat_workspace_dir(app_data_dir)).ok()?;
    let raw = chat_workspace_dir(app_data_dir);
    // Both spellings, canonical FIRST (the one a well-behaved row carries). A
    // spelling that is not UTF-8 cannot be stored in a `sessions.cwd` TEXT column
    // by `record_session` in the first place, so skipping one is not a hole.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::ScratchDir;

    #[test]
    fn chat_workspace_dir_joins_the_name_under_app_data() {
        let app_data = ScratchDir::in_env_temp("chat-session-", "appdata");
        let expected = app_data.path().join("chat-workspace");

        assert_eq!(chat_workspace_dir(app_data.path()), expected);
        // The pure half: `chat_workspace_dir` is a join, not a side effect. The
        // creating half is `ensure_chat_workspace`, and a caller that only wants
        // the SPELLING (the future `chat_workspace_cwd_keys`) must not be able to
        // materialize a directory by asking where it is.
        assert!(
            !expected.exists(),
            "chat_workspace_dir must not create the directory it names"
        );
    }

    #[test]
    fn ensure_chat_workspace_creates_then_canonicalizes() {
        let app_data = ScratchDir::in_env_temp("chat-session-", "appdata");
        let configured = chat_workspace_dir(app_data.path());
        assert!(
            !configured.exists(),
            "the fixture must start in the fresh-install state, or the create step \
             is not what makes this pass"
        );

        let workspace = ensure_chat_workspace(app_data.path()).expect("workspace created");

        assert!(workspace.is_dir());
        assert_eq!(
            workspace,
            std::fs::canonicalize(&configured).expect("the configured path now resolves"),
            "the return value is the CANONICAL spelling — the one `record_session` stores"
        );
        assert_eq!(
            workspace.file_name().and_then(|n| n.to_str()),
            Some("chat-workspace"),
            "canonicalizing must not change which directory this is"
        );

        // Idempotent, because the resume path calls it again on a directory the
        // start path already made.
        assert_eq!(
            ensure_chat_workspace(app_data.path()).expect("second call succeeds"),
            workspace,
            "a second call is the same canonical path, not a second directory"
        );
    }

    #[test]
    fn chat_workspace_cwd_keys_does_not_create_the_directory() {
        let app_data = ScratchDir::in_env_temp("chat-session-", "appdata");
        let configured = chat_workspace_dir(app_data.path());
        assert!(
            !configured.exists(),
            "the fixture must start in the fresh-install state, or the absence the \
             assertion below reads is not this function's doing"
        );

        // A fresh install has never started a Chat Session, so the workspace does
        // not exist and there is nothing to exclude: `None`, the "no Chat Session
        // was ever started here" spelling — NOT an empty key list a caller could
        // misread as "hide everything".
        assert_eq!(
            chat_workspace_cwd_keys(app_data.path()),
            None,
            "an uncreated workspace answers None"
        );

        assert!(
            !configured.exists(),
            "a LIST filter calls this on the boot path; if asking where the workspace \
             is created it, every boot would materialize `chat-workspace/`"
        );

        // And once it DOES exist, the same call reports it without changing it.
        std::fs::create_dir_all(&configured).unwrap();
        let keys = chat_workspace_cwd_keys(app_data.path()).expect("the workspace resolves");
        assert!(!keys.is_empty());
        assert!(
            configured.is_dir(),
            "creating it is `ensure_chat_workspace`'s job, and it was already a directory here"
        );
    }

    #[test]
    fn chat_workspace_cwd_keys_includes_the_canonical_and_the_raw_spelling() {
        let app_data = ScratchDir::in_env_temp("chat-session-", "appdata");
        let configured = chat_workspace_dir(app_data.path());
        let canonical = ensure_chat_workspace(app_data.path()).expect("workspace created");

        let keys = chat_workspace_cwd_keys(app_data.path()).expect("the workspace resolves");
        assert!(
            keys.iter().any(|k| k == configured.to_str().unwrap()),
            "the RAW configured spelling must be a key — it is the backstop for a row \
             written between `create_dir_all` and `canonicalize`: {keys:?}"
        );
        assert!(
            keys.iter().any(|k| k == canonical.to_str().unwrap()),
            "the CANONICAL spelling must be a key — it is what `record_session` \
             stores for every well-behaved row: {keys:?}"
        );
        assert!(
            keys.len() <= 2,
            "two spellings at most, one per spelling: {keys:?}"
        );
        // The canonical one comes FIRST: it is the spelling a well-behaved row
        // carries, so it is the one a reader comparing the list expects to see first.
        assert_eq!(
            keys[0],
            canonical.to_str().unwrap(),
            "canonical first: {keys:?}"
        );
        // PATH EQUALITY, never a prefix: a Space whose path merely starts with the
        // workspace's spelling is a different directory (the `cwd_matches` rule).
        let sub = canonical.join("subdir");
        assert!(
            !keys.iter().any(|k| Path::new(k) == sub.as_path()),
            "a directory INSIDE the workspace is not the workspace: {keys:?}"
        );
    }
}
