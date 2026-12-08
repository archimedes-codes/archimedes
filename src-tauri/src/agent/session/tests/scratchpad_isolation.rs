//! The Scratchpad tenant's cross-resume isolation guard — the FOURTH one on
//! `SessionManager::resume_session`, beside Mail, Task Assistant and Chat.
//!
//! WHY A CHILD FILE: `agent/session/mod.rs` is BASELINED with two code lines of
//! headroom and the guard call inside `resume_session` is one of them, so nothing
//! else may be added to it. `mod.rs:3266-3267` declares `#[cfg(test)] mod tests;`
//! resolving to THIS directory, and the guard walks each file separately — so these
//! pins cost `mod.rs` zero code lines here.
//!
//! THE MARKER-ONLY SHAPE, and why no `cwd` backstop: a Scratchpad session runs IN
//! the active Space's `cwd` and owns no private directory, so its
//! `scratchpad_sessions` row is the whole evidence — the Task Assistant exception
//! in `isolation.rs`'s header, extended. It is marker-only for a second reason: the
//! marker is written by the same `start_scratchpad_session` that records the
//! `sessions` row, so there is no "session exists, marker does not" window of the
//! kind the Chat guard's `cwd` backstop covers.
//!
//! WHAT THE GUARD PREVENTS, in one sentence: `resume_session` applies
//! `SessionStartOverrides::default_main()` with `skip_upsert_space: false`, so one
//! Scratchpad id opened through the coding surface would hand a session started with
//! the Scratchpad's own overrides the full toolset and rewrite the Space row from
//! the resume side. Harmless while the boot purge deleted every marker at startup;
//! not harmless once transcripts persist.

use std::sync::Arc;

use serde_json::Value;

use super::{build_worker_manager, native_test_catalog, temp_config_dir, SessionManager};
use crate::agent::EventSink;
use crate::test_support::ScratchDir;
use crate::types::SessionInfo;

/// A no-op sink — nothing here asserts on emitted frames; the load-bearing
/// observation is the refusal (or its absence).
struct NoopSink;

impl EventSink for NoopSink {
    fn emit(&self, _event: &str, _payload: Value) {}
}

/// The Scratchpad fixture: `build_worker_manager` (a real `Db`, the `fake_worker`
/// factory, the `fake/m1` catalog) and nothing else — the tenant needs no app data
/// dir, which is the shape fact that makes it marker-only.
struct ScratchEnv {
    _dir: ScratchDir,
    manager: Arc<SessionManager>,
    db: Arc<crate::storage::Db>,
    sink: Arc<dyn EventSink>,
}

fn scratch_env() -> ScratchEnv {
    let dir = temp_config_dir();
    let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
    let (manager, _wm, db) = build_worker_manager(&dir, native_test_catalog(), &sink);
    ScratchEnv {
        _dir: dir,
        manager,
        db,
        sink,
    }
}

fn seed_row(env: &ScratchEnv, id: &str, cwd: &std::path::Path) {
    env.db
        .record_session(&SessionInfo {
            session_id: id.to_string(),
            cwd: cwd.to_path_buf(),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("seed the session row");
}

/// A marked Scratchpad session is REFUSED by the coding resume path, with a
/// sentence that names the tenant rather than a generic failure.
#[tokio::test]
async fn a_scratchpad_session_is_refused_by_the_coding_resume_path() {
    let env = scratch_env();
    let space = ScratchDir::in_env_temp("scratchpad-isolation-", "space");
    seed_row(&env, "s_sp_guard", space.path());
    env.db
        .record_scratchpad_session("s_sp_guard", space.path().to_str().unwrap())
        .expect("record the marker");

    let err = env
        .manager
        .resume_session("s_sp_guard", space.path().to_path_buf(), &env.sink)
        .await
        .expect_err("a marked Scratchpad session must not resume through the coding path");
    let msg = err.to_string();
    assert!(
        msg.contains("Scratchpad"),
        "the refusal must name the tenant so the UI can route the user back, got: {msg}"
    );
    assert!(
        msg.contains("s_sp_guard"),
        "and it must name the session, got: {msg}"
    );
}

/// A plain coding session in the SAME directory is NOT refused — the guard reads
/// the MARKER, not the `cwd`, so it cannot swallow the ordinary resume. This is the
/// arm a `cwd`-shaped guard would get wrong.
#[tokio::test]
async fn a_plain_coding_session_in_the_same_space_still_resumes() {
    let env = scratch_env();
    let space = ScratchDir::in_env_temp("scratchpad-isolation-", "plain");
    seed_row(&env, "s_plain_guard", space.path());

    // The catalog has no model for a resume to resolve, so this must fail on the
    // MODEL — which is downstream of every guard. Reaching that error at all is
    // the assertion: a refused session fails on the tenant sentence instead.
    let err = env
        .manager
        .resume_session("s_plain_guard", space.path().to_path_buf(), &env.sink)
        .await
        .expect_err("the fake catalog has no model to resolve");
    let msg = err.to_string();
    assert!(
        !msg.contains("Scratchpad"),
        "an unmarked session in a Space must not be refused as a Scratchpad, got: {msg}"
    );
}

/// The guard FAILS OPEN with no `Db` attached, like the Task Assistant one: with no
/// database there is no marker to read, and a guard that refused in that state
/// would break every resume in a manager that was never wired. Asserted directly on
/// the guard rather than through `resume_session`, because a bare manager has no
/// catalog and would fail downstream on the model instead.
#[tokio::test]
async fn the_guard_fails_open_with_no_database_attached() {
    let dir = temp_config_dir();
    // A bare manager: no `attach_db`, no worker manager, no catalog.
    let manager = SessionManager::new(dir.path().to_path_buf());
    manager
        .assert_not_scratchpad_session("s_anything")
        .await
        .expect("an unwired manager has no marker to read, so it must not refuse");
}
