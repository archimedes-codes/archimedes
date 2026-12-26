//! Persistent per-Space Scratchpad IPC commands.
//!
//! THREE commands, no more, and the count is the point: `scratchpad_ensure_session`
//! both attaches an existing session and starts a fresh one, so an
//! `ensure`-shaped FOURTH command would be a second name for the same verb and
//! would invite a caller that skips the fresh-start fallback.
//!
//! The `_inner` seam is why this file has tests at all. The three commands used to
//! inline the manager call, which left the whole manager side of this tenant with
//! zero tests — the shape `commands/chat.rs` and `commands/task_assistant.rs`
//! already solve by putting the manager call behind a `pub(crate) async fn
//! <name>_inner(&SessionManager, …)` and leaving the `#[tauri::command]` wrapper as
//! nothing but argument marshalling.
//!
//! The rename is part of the same change: `start` no longer says what it does,
//! because it may RESUME. All four touch points — the command name here,
//! `lib.rs`'s `generate_handler!` entry, `src/lib/tauri/commands/scratchpad.ts` and
//! `src/lib/tauri.ts` + both `tauriBarrel.test.ts` arrays — land in ONE commit,
//! because `scripts/check-commands.sh` requires registered-and-consumed in both
//! directions.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::State;

use crate::agent::{EventSink, SessionError, SessionInfo, SessionManager};
use crate::lever::remote::controller::ActiveTargetState;

pub(crate) async fn scratchpad_ensure_session_inner(
    sessions: &SessionManager,
    sink: &Arc<dyn EventSink>,
    space_path: &str,
) -> Result<SessionInfo, SessionError> {
    sessions
        .start_scratchpad_session(PathBuf::from(space_path), sink)
        .await
}

pub(crate) async fn scratchpad_clear_session_inner(
    sessions: &SessionManager,
    session_id: &str,
) -> Result<(), SessionError> {
    sessions.clear_scratchpad_session(session_id).await
}

pub(crate) async fn scratchpad_promote_session_inner(
    sessions: &SessionManager,
    session_id: &str,
) -> Result<String, SessionError> {
    sessions.promote_scratchpad_session(session_id).await
}

#[tauri::command]
pub async fn scratchpad_ensure_session(
    sink: State<'_, Arc<dyn EventSink>>,
    sessions: State<'_, Arc<SessionManager>>,
    active: State<'_, Arc<ActiveTargetState>>,
    space_path: String,
) -> Result<SessionInfo, SessionError> {
    active
        .ensure_local("scratchpad_ensure_session")
        .map_err(SessionError::Io)?;
    scratchpad_ensure_session_inner(sessions.inner(), sink.inner(), &space_path).await
}

#[tauri::command]
pub async fn scratchpad_clear_session(
    sessions: State<'_, Arc<SessionManager>>,
    session_id: String,
) -> Result<(), SessionError> {
    scratchpad_clear_session_inner(sessions.inner(), &session_id).await
}

#[tauri::command]
pub async fn scratchpad_promote_session(
    sessions: State<'_, Arc<SessionManager>>,
    session_id: String,
) -> Result<String, SessionError> {
    scratchpad_promote_session_inner(sessions.inner(), &session_id).await
}

// INLINE, not a `tests/` directory: this file is a FILE, so a `mod tests;` inside
// it would resolve to a `commands/scratchpad/` directory that does not exist and
// the build would fail with `couldn't read …/commands/scratchpad/tests.rs`.
// `find src-tauri/src -name 'tests.rs'` returns 0 sites and
// `docs/agents/test-counts-and-splits.md` states the rule outright — "The shape
// that works is `mod tests;` + a `tests/` directory … not a `tests.rs` sibling".
// Inline is this directory's own idiom (`chat.rs`, `task_assistant.rs`, `spaces.rs`,
// `agents.rs`, `commands/mod.rs`), and at 35 lines this file is nowhere near the
// 800-code-line gate.
#[cfg(test)]
mod tests {
    use super::*;

    /// The command is registered in `lib.rs`'s `generate_handler!` list (the
    /// ADR-0086 source-text pin precedent, `commands/tasks/tests/seed.rs`). An
    /// unregistered command is a `command not found` in the app and NOTHING in the
    /// Rust suite can see it, because `tests/ipc.rs` declares its OWN handler list.
    ///
    /// NO `scratchpad_*` command had a pin before this one. The negative half — the
    /// `scratchpad_start_session` name being GONE — is pinned by the same assertion,
    /// because the rename is what this commit is about and a stale registration
    /// would leave two wire names for one verb.
    /// `CARGO_MANIFEST_DIR` is `…/src-tauri`, so this reads `…/src-tauri/src/lib.rs`.
    #[test]
    fn scratchpad_ensure_session_is_registered_in_the_invoke_handler() {
        let lib = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs"))
            .expect("src/lib.rs reads");
        assert!(
            lib.contains("commands::scratchpad::scratchpad_ensure_session,"),
            "`scratchpad_ensure_session` is missing from lib.rs's generate_handler! list — \
             the wrapper would reject at runtime with `command not found`"
        );
        assert!(
            !lib.contains("commands::scratchpad::scratchpad_start_session,"),
            "the pre-rename `scratchpad_start_session` registration is still in \
             lib.rs — the rename must land in the same commit as the wire rename or \
             `check-commands.sh` reddens and the app carries two names for one verb"
        );
    }

    /// THE SINK IS THREADED, and this is the assertion that keeps the re-attach
    /// visible in the UI. A Worker frame with no `sink` is a frame nobody sees, and
    /// `start_scratchpad_session` RESUMES internally — so if this wrapper ever
    /// dropped `sink.inner()`, the resume would run and report nothing.
    ///
    /// Source-text, because the alternative is a `State<'_, …>` parameter, which
    /// cannot be constructed outside a Tauri runtime. The `_inner` seam below it is
    /// what makes the manager side testable; this pin is the one thing only the
    /// source can answer.
    #[test]
    fn the_ensure_wrapper_threads_the_sink_into_the_inner_seam() {
        let src = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/commands/scratchpad.rs"
        ))
        .expect("commands/scratchpad.rs reads");
        assert!(
            src.contains(
                "scratchpad_ensure_session_inner(sessions.inner(), sink.inner(), &space_path)"
            ),
            "the renamed command must pass `sink.inner()` into the inner seam — \
             the resume inside `start_scratchpad_session` streams through it"
        );
    }

    /// The manager side of all THREE verbs, through the seams. The manager is bare
    /// (no `Db`), so each call must fail on the ATTACHED-DATABASE precondition
    /// rather than panicking — which is what proves the seam reaches the manager at
    /// all and passes its arguments through in the right order.
    #[tokio::test]
    async fn the_three_inner_seams_reach_the_manager() {
        let dir = tempfile::tempdir().expect("tempdir");
        let space = tempfile::tempdir().expect("tempdir");
        let manager = SessionManager::new(dir.path().to_path_buf());
        let sink: Arc<dyn EventSink> = Arc::new(NoopSink);

        let err = scratchpad_ensure_session_inner(&manager, &sink, space.path().to_str().unwrap())
            .await
            .expect_err("a manager with no Db cannot start a Scratchpad");
        assert!(
            err.to_string().contains("attached database"),
            "the ensure seam reached the manager and failed on the Db precondition, \
             got: {err}"
        );

        // Clear with no Worker and no `Db` is an Ok no-op — `close_session`
        // swallows its own miss and the `if let Some(db)` skips the delete. That
        // is the assertion: the seam returns the manager's `()` rather than
        // panicking on the absent `Db`.
        scratchpad_clear_session_inner(&manager, "s_nope")
            .await
            .expect("a clear over an unwired manager is an Ok no-op, not a panic");

        let err = scratchpad_promote_session_inner(&manager, "s_nope")
            .await
            .expect_err("a manager with no Db cannot promote");
        assert!(
            err.to_string().contains("attached database"),
            "the promote seam reached the manager, got: {err}"
        );
    }

    struct NoopSink;

    impl EventSink for NoopSink {
        fn emit(&self, _event: &str, _payload: serde_json::Value) {}
    }
}
