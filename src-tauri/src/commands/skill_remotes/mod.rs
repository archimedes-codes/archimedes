//! Install, update, list, and remove skill/agent/workflow repositories from Git remotes.
//!
//! Clones live under `<app_data_dir>/skill-remotes/repos/<id>` with metadata in
//! `<app_data_dir>/skill-remotes/registry.json`. Discovered skills are synced to
//! `~/.agents/skills/<name>/`, optional agent definitions to `~/.agents/agents/<file>`,
//! and workflow documents to `~/.agents/workflows/<slug>/workflow.json`,
//! using regular file copies so Windows, macOS, and Linux behave identically without
//! requiring symlink privileges.
//!
//! The production unit is split by subject (ADR 0113):
//! - `registry.rs` — registry paths, load/save, URL normalization, name derivation, id slugify
//! - `assets.rs` — repository asset discovery (skills/agents/workflows) and sync/copy logic
//! - `commands.rs` — the `*_in` Rust seams and the four Tauri commands

pub mod assets;
pub mod commands;
pub mod registry;

#[cfg(test)]
mod tests;

// Tauri emits a hidden command-name macro and wrapper macro beside each
// `#[tauri::command]` function. `generate_handler!` resolves both through this
// module path, so re-export those generated macro imports explicitly along with
// the functions; a function-only `pub use` does not preserve them.
pub use commands::{
    __cmd__install_skill_remote, __cmd__list_skill_remotes, __cmd__remove_skill_remote,
    __cmd__update_skill_remote, __tauri_command_name_install_skill_remote,
    __tauri_command_name_list_skill_remotes, __tauri_command_name_remove_skill_remote,
    __tauri_command_name_update_skill_remote, install_skill_remote, install_skill_remote_in,
    list_skill_remotes, list_skill_remotes_in, remove_skill_remote, remove_skill_remote_in,
    update_skill_remote, update_skill_remote_in,
};
pub use registry::{derive_remote_name, normalize_remote_url, SkillRemoteDto};

use std::path::PathBuf;
use tokio::sync::Mutex;

/// Managed Tauri state holding `<app_data_dir>/skill-remotes` and an async lock
/// serializing registry mutations.
pub struct SkillRemotesState {
    pub root: PathBuf,
    lock: Mutex<()>,
}

impl SkillRemotesState {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            lock: Mutex::new(()),
        }
    }
}
