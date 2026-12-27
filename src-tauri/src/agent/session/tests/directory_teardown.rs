//! The expected-exit teardown on a STALLED row clears the `directory` slice
//! along with the other live slices (`live` / `config_state` / `naming` /
//! `enabled_tools`). The accepted execution directory is persisted separately
//! in the `session_execution_dirs` side table, so clearing the in-memory slice
//! does NOT break a later resume — the DB row is the resume source of truth.
//!
//! This test lives in the `tests/` child (ADR 0113's shape) rather than in
//! `router.rs`'s inline test module: `router.rs` is on the file-size ratchet
//! with ZERO headroom, and this test is the only new code the review asked for
//! there.

use std::path::PathBuf;

use super::*;
use crate::agent::session::{LiveWorkerSession, SessionDirectoryContext, StalledInfo};

#[test]
fn a_stalled_row_expected_exit_clears_the_directory_slice() {
    let manager = SessionManager::new(PathBuf::from("/tmp"));
    let sid = "stalled-session";
    manager.with_session_entry(sid, |row| {
        row.stalled = Some(StalledInfo {
            at: 0,
            crash_log: None,
        });
        row.live = Some(LiveWorkerSession::fresh(PathBuf::from("/tmp")));
        row.directory = Some(SessionDirectoryContext {
            identity_cwd: PathBuf::from("/tmp/identity"),
            execution_cwd: PathBuf::from("/tmp/execution"),
        });
    });

    manager.test_clear_live_slices_on_stalled_expected_exit(sid);

    let (live, directory, stalled) = manager
        .with_session(sid, |row| {
            (
                row.live.is_some(),
                row.directory.is_some(),
                row.stalled.is_some(),
            )
        })
        .unwrap_or((false, false, false));
    assert!(!live, "the live slice is cleared");
    assert!(
        !directory,
        "the directory slice is cleared with the other live slices"
    );
    assert!(
        stalled,
        "the stalled attribution is deliberately retained (ADR 0025)"
    );
}
