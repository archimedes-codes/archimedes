//! The Chat Client Mode's private `chat-workspace/` directory (ADR 0133).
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
//! [`crate::mail::workspace`] module is Mail's equivalent of it.
//!
//! # DESIGN (NOT YET IMPLEMENTED): `chat_workspace_cwd_keys`
//!
//! Task 7's tenant filter needs to answer "is this stored Session row's `cwd` the
//! Chat workspace?" WITHOUT creating anything, and it needs BOTH spellings. When
//! that lands it must be a **non-creating** variant, mirroring Mail's
//! [`crate::mail::workspace::WorkspaceCwdKeys`] two-spelling rule verbatim:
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
//! Two constraints the Mail original states and this design inherits:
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
/// `mail-workspace` (a `MailService` field built the same way).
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
}
