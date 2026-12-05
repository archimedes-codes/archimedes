pub mod agents;
pub mod attention;
// The Chat Client Mode's three session commands (ADR 0133). Alphabetical: `chat`
// sorts before `clipboard` (`h` < `l`).
pub mod chat;
pub mod clipboard;
pub mod files;
pub mod history;
pub mod key_focus;
pub mod mail;
pub mod mcp;
pub mod open;
// The desktop-owned Search-provider key (ADR 0121): the read/write pair the Settings
// row uses. Alphabetical, between `open` and `sessions`.
pub mod search_providers;
pub mod sessions;
pub mod settings;
pub mod skill_remotes;
pub mod skills;
pub mod spaces;
pub mod task_assistant;
pub mod tasks;
pub mod update;
pub mod update_progress;
pub mod update_release_notes;
pub mod window_state;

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
