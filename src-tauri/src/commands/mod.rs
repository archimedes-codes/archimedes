// The launch-at-login decisions (card #106): the argv marker, the pure
// hide/reveal predicates and the three `AppHandle`-taking functions that act on
// their answers. Alphabetical, below `attention`: the two names share `a`, and
// index 1 decides — `u` (0x75) is above `t` (0x74), so `autostart_launch` sorts
// AFTER `attention`. Same reasoning the `chat`/`clipboard` comment below applies.
pub mod acp;
pub mod agents;
pub mod attention;
pub mod autostart_launch;
// The Chat Client Mode's three session commands (ADR 0135). Alphabetical: `chat`
// sorts before `clipboard` (`h` < `l`).
pub mod chat;
// The Chat memory PANEL's four commands (list / update / delete / clear), and the
// subject the Chat memory table gives them a file of their own — ADR 0113's
// split-on-a-subject-boundary rule, the rule that gave `task_tags` its file beside
// `tasks` below. Alphabetical: `chat` < `chat_memories` < `clipboard` on the
// first differing character, `_` 0x5F being below `l` 0x6C — the same reasoning the
// `task_tags`/`tasks` pair carries further down.
pub mod chat_memories;
pub mod clipboard;
/// The session CONTEXT directory pull command (metadata-only Git/Sidebar
/// context directory; never touches `sessions.cwd` or runtime execution cwd).
pub mod context_directory;
pub mod files;
pub mod git;
pub mod history;
pub mod key_focus;
// The lever notification command (card #115, plan D6). Alphabetical, between
// `key_focus` and `open`: `ke` < `op` on the first differing character (`e`
// 0x65 < `o` 0x6F), so `key_focus` sorts before `lever` and `lever` before
// `open`. It carries NO `lever/` module of its own — the client it hands a
// validated kind to is `crate::lever`, declared by a different task, and the seam
// this command sends through is declared HERE (see the file's header for the
// wiring).
pub mod lever;
pub mod open;
// The remote-switcher controller commands (Task 4): list targets, get active
// target, connect, disconnect. Alphabetical: `open` < `remote` < `scratchpad`.
pub mod remote;
/// C5 transport contracts for the retained remote session Git-summary surface.
/// No Tauri commands or target routes live here; the Git-summary long-running
/// POST transport is retained.
pub mod remote_execution;
/// The Remote local-data command boundary, separate from the controller
/// commands so its policy can be tested without Tauri `State` values.
pub mod remote_policy;
/// The remote Task-session commands, separate from controller lifecycle commands.
pub mod remote_tasks;
pub mod scratchpad;
// The desktop-owned Search-provider key (ADR 0121): the read/write pair the Settings
// row uses. Alphabetical, between `open` and `sessions`.
pub mod search_providers;
pub mod sessions;
pub mod settings;
pub mod skill_remotes;
pub mod skills;
pub mod spaces;
pub mod task_assistant;
// The card TAGS command (a card's tag set, replaced wholesale). Its own file rather
// than a fourth `edit_task` parameter because `tasks` sits at its size baseline, and
// because a wholesale replace has no three-state for `edit_task`'s `Request` probe to
// disambiguate — the file's own header states both. Alphabetical: `task_assistant`
// sorts before `task_tags` (`a` < `t`), and both before `tasks` (`_` 0x5F is below
// `s` 0x73 in ASCII, the same reason `chat` sorts before `clipboard` above).
pub mod task_tags;
pub mod tasks;
// The system-tray icon (left-click-restore on all three platforms). Alphabetical:
// `tasks` (`s`) sorts before `tray` (`r`).
pub mod tray;
// The pure tray-presence decisions: the decision-time handle adapter and the
// reduced close table. Alphabetical: `tray` < `tray_presence` < `tray_watcher`.
pub mod tray_presence;
#[cfg(target_os = "linux")]
pub mod tray_watcher;
pub mod update;
pub mod update_install;
pub mod update_progress;
pub mod update_release_notes;
pub mod window_state;
pub mod workflow_file_store;
pub mod workflow_files;
pub mod workflow_v2;
/// Local-only Git worktree creation/reuse for ordinary sessions.
pub mod worktree;

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub platform: String,
}

#[tauri::command]
pub fn app_info() -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        platform: std::env::consts::OS.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_info_reports_crate_version_and_platform() {
        let info = app_info();
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
        assert!(!info.platform.is_empty());
    }
}
