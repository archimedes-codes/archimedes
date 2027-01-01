//! Shared fixtures for the session-context and session-history host-tool tests.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::json;

use crate::agent::host_tools::{HostToolContext, SessionContextFacade};
use crate::storage::Db;

/// A context carrying the facade — the shape `host_dispatch.rs` builds for a
/// native frame with a live `SessionManager`.
pub(super) fn facaded(db: &Arc<Db>, facade: SessionContextFacade) -> HostToolContext {
    HostToolContext {
        db: db.clone(),
        workspace_key: None,
        session: Some(facade),
    }
}

#[cfg(test)]
pub(super) fn facade_for_test(app_data_dir: PathBuf) -> SessionContextFacade {
    SessionContextFacade {
        app_data_dir: Some(app_data_dir),
        sink: None,
        manager: None,
        mail_workspace_cwd_keys: None,
    }
}

pub(super) fn record_session(db: &Db, id: &str, cwd: &Path, subagent: bool) {
    db.record_session(&crate::types::SessionInfo {
        session_id: id.to_string(),
        cwd: cwd.to_path_buf(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: subagent,
    })
    .expect("record session");
}

pub(super) fn details_of(result: &crate::agent::tools::ToolResult) -> serde_json::Value {
    result.details.clone().expect("structured details")
}

/// Seed a temp db with one ordinary session whose identity cwd is a real dir.
pub(super) fn session_db(
    tag: &str,
    id: &str,
    cwd: &Path,
) -> (crate::test_support::ScratchDir, Arc<Db>) {
    let dir = crate::test_support::ScratchDir::in_env_temp(tag, "db");
    let db = Arc::new(Db::open(&dir.join("db.sqlite")).expect("a temp db opens"));
    db.record_session(&crate::types::SessionInfo {
        session_id: id.to_string(),
        cwd: cwd.to_path_buf(),
        capabilities: json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record session");
    (dir, db)
}

pub(super) fn dir_identity() -> crate::test_support::ScratchDir {
    // Owned by the test: `ScratchDir` removes the unique identity directory on
    // drop, including when an assertion panics.
    crate::test_support::ScratchDir::in_env_temp("archimedes-ht-context-identity-", "cwd")
}

#[cfg(test)]
mod tests {
    use super::dir_identity;

    #[test]
    fn identity_fixture_removes_its_directory_when_dropped() {
        let path = {
            let identity = dir_identity();
            assert!(identity.is_dir());
            identity.to_path_buf()
        };

        assert!(!path.exists(), "identity fixture leaked {}", path.display());
    }
}
