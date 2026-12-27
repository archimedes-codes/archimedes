//! The session's identity and execution directories, retained across a
//! native Worker restart.
//!
//! Space identity (`identity_cwd`) is the canonical `sessions.cwd` value used
//! for Space membership, tenant isolation and persistence; the execution
//! directory (`execution_cwd`) is where the Worker actually runs. They start
//! equal and diverge only through
//! [`SessionManager::change_execution_directory`]. Retained on
//! [`SessionState`] next to `start_overrides` so a rewind / resume /
//! restart rebuilds the envelope with both values.
//!
//! Kept in its own sibling module (not inline in `mod.rs`) so the
//! `agent/session/mod.rs` file stays under its size-ratchet baseline; the
//! type is `pub(crate)` and re-exported from `mod.rs` so every existing
//! import site (`directory.rs`, `external/restart.rs`) compiles unchanged.

use std::path::PathBuf;

/// The session's identity and execution directories, retained across a
/// native Worker restart. See the module header.
#[derive(Clone)]
pub(crate) struct SessionDirectoryContext {
    pub(crate) identity_cwd: PathBuf,
    pub(crate) execution_cwd: PathBuf,
}

use std::collections::HashSet;
use std::sync::{Arc, Mutex as StdMutex};

impl super::LiveWorkerSession {
    pub(crate) fn fresh(cwd: PathBuf) -> Self {
        Self {
            cwd,
            close_kind: Arc::new(StdMutex::new(None)),
            pending_turn: Arc::new(StdMutex::new(None)),
            cancel_requested: Arc::new(StdMutex::new(false)),
            disposition: Arc::new(StdMutex::new(None)),
            pending_modal_ids: StdMutex::new(HashSet::new()),
        }
    }
}
