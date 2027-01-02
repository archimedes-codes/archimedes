//! The session CONTEXT directory pull API (ADR: session context and worktree
//! tools). This reads the `session_context_dirs` side table — the metadata-only
//! Git/Sidebar context directory — and NEVER touches `sessions.cwd`,
//! `StartEnv.execution_cwd`, the ACP process cwd, or the shell cwd. It is the
//! renderer's PULL form of the `session-context-directory` event: the event is
//! the instant push, this command is the reload backstop.
//!
//! There is NO identity fallback and NO remote proxy: the context directory is
//! metadata only, and `None` means "no context override" — never "the identity
//! cwd". Callers that need a fallback (the SidePane Git summary) make that
//! choice explicitly.

use std::sync::Arc;

use tauri::State;

use crate::storage::Db;

#[tauri::command]
pub async fn get_session_context_directory(
    db: State<'_, Arc<Db>>,
    session_id: String,
) -> Result<Option<String>, String> {
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        db.session_context_dir(&session_id)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    #[test]
    fn context_directory_command_delegates_its_sync_db_read_to_spawn_blocking() {
        let source = include_str!("context_directory.rs");
        let start = source
            .find("pub async fn get_session_context_directory")
            .expect("context-directory command");
        let end = source[start..]
            .find("#[cfg(test)]")
            .map(|offset| start + offset)
            .expect("test module after context-directory command");
        let command = &source[start..end];
        assert!(
            command.contains("spawn_blocking"),
            "the synchronous Db read must not run on the async worker"
        );
    }
}
