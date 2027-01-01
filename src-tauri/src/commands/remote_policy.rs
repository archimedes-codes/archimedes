//! The Remote command boundary.
//!
//! The Target HTTP API intentionally exposes only session/space/history routes.
//! While this installation is acting as a controller, every other IPC command
//! that reads or writes this device's local data must not run against the
//! controller's database or filesystem. The frontend also disables the local
//! Tasks and Workflows views; this guard is the second line of defense for
//! direct IPC callers and for views mounted outside that UI.
//!
//! This is a deny-list of the known renderer local-data surface, not an
//! allowlist of everything else. Device-wide startup/settings reads,
//! window/update commands, the existing proxy routes, and `attention_disarm`
//! remain available so Remote launch, target switching, and cleanup do not
//! depend on local boot reads. New local commands must be added here when they
//! are introduced.

use std::sync::Arc;

use tauri::{Manager, Runtime};

use crate::lever::remote::controller::ActiveTargetState;

/// Commands which access this installation's local state while Remote.
///
/// The list is grouped by subject to make the boundary auditable. Commands with
/// an existing `/remote/v1` proxy are deliberately absent.
const LOCAL_DATA_COMMANDS: &[&str] = &[
    // Local session history and lifecycle.
    "rewind_session",
    "get_stalled_info",
    "delete_session",
    "reorder_sessions",
    // Local Space registry and filesystem-backed agent setup.
    "delete_space",
    "space_for_path",
    "set_space_trusted",
    "reorder_spaces",
    "ensure_agents_dir",
    // Task board, stages, artifacts, badges, and workflow run records.
    "get_board",
    "create_task",
    "get_task",
    "edit_task",
    "move_task",
    "reorder_tasks",
    "link_session",
    "task_numbers",
    "create_stage",
    "rename_stage",
    "set_stage_skill",
    "set_stage_next",
    "set_stage_auto",
    "set_stage_prompt_prefix",
    "set_stage_position",
    "reorder_stages",
    "delete_stage",
    "set_board_strict",
    "get_board_strict",
    "get_auto_guards",
    "set_auto_guards",
    "workflow_run_step",
    "workflow_advance_advice",
    "workflow_run_close",
    "write_artifact",
    "get_artifact",
    "start_task_session",
    "set_task_tags",
    "list_remote_task_sessions",
    "dispatch_task_to_remote",
    "send_session_to_remote",
    "lever_list_space_links",
    "lever_set_space_sync_key",
    // Workflows v2 graph, actions, loop runs, and workflow files.
    "get_workflow_graph",
    "upsert_workflow_edge",
    "update_workflow_edge",
    "delete_workflow_edge",
    "create_workflow_action",
    "update_workflow_action",
    "delete_workflow_action",
    "set_workflow_action_position",
    "update_task_session_stage",
    "step_workflow_loop",
    "record_workflow_loop_failure",
    "workflow_loop_run_for_session",
    "credit_workflow_loop_task_for_session",
    "release_workflow_loop_pick",
    "close_workflow_loop",
    "replace_workflow_graph",
    "list_workflow_files",
    "save_workflow_file",
    "delete_workflow_file",
    // Chat, Scratchpad, Task Assistant, and their local tenants.
    "task_assistant_start_session",
    "task_assistant_resume_session",
    "task_assistant_list_sessions",
    "chat_start_session",
    "chat_resume_session",
    "chat_list_sessions",
    "chat_ensure_scratchpad_session",
    "chat_promote_scratchpad_session",
    "chat_list_memories",
    "chat_update_memory",
    "chat_delete_memory",
    "chat_clear_memories",
    "scratchpad_ensure_session",
    "scratchpad_clear_session",
    "scratchpad_promote_session",
    // Local provider/settings catalogs and credentials.
    "save_settings",
    "get_provider_budget",
    "get_external_harness_usage",
    "prepare_codex",
    "list_tools",
    "list_known_providers",
    "test_mcp_server",
    "auth_mcp_server",
    "test_search_provider",
    "provider_login_oauth",
    "provider_login_sso_poll",
    "provider_login_sso_choose_team",
    "provider_login_paste_token",
    "provider_login_oidc",
    "get_search_provider_keys",
    "set_search_provider_key",
    "list_agent_definitions_for_space",
    "list_agent_definition_reports",
    "list_skills",
    "list_skill_remotes",
    "install_skill_remote",
    "update_skill_remote",
    "remove_skill_remote",
    // Lever administration reads and writes this installation's credential,
    // vault, and sync state — all 10 `lever_*` commands are uniformly local-only.
    // Target discovery/connect read the credential internally in Rust and do
    // not call renderer `lever_*` commands while Remote.
    "lever_pair",
    "lever_enrol",
    "lever_notify",
    "lever_sync_now",
    "lever_replace_corpus",
    "lever_status",
    "lever_unlock",
    "lever_lock",
    // Local filesystem, repository, clipboard, and path-based OS actions.
    "read_file_bytes",
    "inspect_attached_file",
    "list_space_listing",
    "list_completion_entries",
    "get_git_summary",
    "create_session_worktree",
    "read_clipboard_image",
    "external_open",
    // Local attention delivery is suppressed on Remote. `attention_disarm`
    // remains available so an already-armed countdown can be cancelled.
    "attention_arm",
    "play_alert_sound",
    // The model catalog is a local provider discovery read. Remote startup
    // skips its auxiliary refresh; direct callers get the same boundary.
    "list_models",
];

/// Generate Tauri's handler list with the Remote local-data guard applied.
///
/// Keeping the wrapper inside a macro preserves the normal formatting of the
/// large command list in `lib.rs`; nesting `with_remote_guard(generate_handler![])`
/// directly makes rustfmt reformat every entry.
#[macro_export]
macro_rules! remote_invoke_handler {
    ($($command:path),* $(,)?) => {
        $crate::commands::remote_policy::with_remote_guard(
            tauri::generate_handler![$($command),*]
        )
    };
}

/// Whether a command is part of this device's local-data surface.
pub(crate) fn is_local_data_command(command: &str) -> bool {
    LOCAL_DATA_COMMANDS.contains(&command)
}

/// The error sent to the renderer for a refused local-data command.
fn remote_only_error(command: &str) -> serde_json::Value {
    serde_json::json!({
        "kind": "remote_read_only",
        "command": command,
        "message": format!(
            "{command} is not available on a remote target; disconnect to use this device's local data"
        ),
    })
}

/// Wrap Tauri's generated handler with the Remote local-data guard.
///
/// Local mode is unchanged. On Remote, a refused command resolves the invoke
/// with an error and returns `true`, so Tauri does not also report it as unknown.
pub fn with_remote_guard<R, F>(
    handler: F,
) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static
where
    R: Runtime,
    F: Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static,
{
    move |invoke| {
        let command = invoke.message.command();
        let remote = invoke
            .message
            .webview_ref()
            .try_state::<Arc<ActiveTargetState>>()
            .is_some_and(|state| state.inner().is_remote());
        if remote && is_local_data_command(command) {
            invoke.resolver.clone().reject(remote_only_error(command));
            return true;
        }
        handler(invoke)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_and_workflow_families_are_refused_on_remote() {
        for command in [
            "get_board",
            "create_task",
            "get_task",
            "edit_task",
            "move_task",
            "reorder_tasks",
            "link_session",
            "task_numbers",
            "create_stage",
            "rename_stage",
            "set_stage_skill",
            "set_stage_next",
            "set_stage_auto",
            "set_stage_prompt_prefix",
            "set_stage_position",
            "reorder_stages",
            "delete_stage",
            "set_board_strict",
            "get_board_strict",
            "get_auto_guards",
            "set_auto_guards",
            "workflow_run_step",
            "workflow_advance_advice",
            "workflow_run_close",
            "write_artifact",
            "get_artifact",
            "start_task_session",
            "set_task_tags",
            "list_remote_task_sessions",
            "dispatch_task_to_remote",
            "lever_list_space_links",
            "lever_set_space_sync_key",
            "get_workflow_graph",
            "upsert_workflow_edge",
            "update_workflow_edge",
            "delete_workflow_edge",
            "create_workflow_action",
            "update_workflow_action",
            "delete_workflow_action",
            "set_workflow_action_position",
            "update_task_session_stage",
            "step_workflow_loop",
            "record_workflow_loop_failure",
            "workflow_loop_run_for_session",
            "credit_workflow_loop_task_for_session",
            "release_workflow_loop_pick",
            "close_workflow_loop",
            "replace_workflow_graph",
            "list_workflow_files",
            "save_workflow_file",
            "delete_workflow_file",
        ] {
            assert!(is_local_data_command(command), "{command}");
        }
    }

    #[test]
    fn local_tenant_filesystem_and_provider_families_are_refused() {
        for command in [
            "rewind_session",
            "get_stalled_info",
            "delete_session",
            "reorder_sessions",
            "delete_space",
            "space_for_path",
            "set_space_trusted",
            "reorder_spaces",
            "ensure_agents_dir",
            "task_assistant_start_session",
            "task_assistant_resume_session",
            "task_assistant_list_sessions",
            "chat_start_session",
            "chat_resume_session",
            "chat_list_sessions",
            "chat_ensure_scratchpad_session",
            "chat_promote_scratchpad_session",
            "chat_list_memories",
            "chat_update_memory",
            "chat_delete_memory",
            "chat_clear_memories",
            "scratchpad_ensure_session",
            "scratchpad_clear_session",
            "scratchpad_promote_session",
            "save_settings",
            "get_provider_budget",
            "get_external_harness_usage",
            "prepare_codex",
            "list_tools",
            "list_known_providers",
            "test_mcp_server",
            "auth_mcp_server",
            "test_search_provider",
            "provider_login_oauth",
            "provider_login_sso_poll",
            "provider_login_sso_choose_team",
            "provider_login_paste_token",
            "provider_login_oidc",
            "get_search_provider_keys",
            "set_search_provider_key",
            "list_agent_definitions_for_space",
            "list_agent_definition_reports",
            "list_skills",
            "list_skill_remotes",
            "install_skill_remote",
            "update_skill_remote",
            "remove_skill_remote",
            "read_file_bytes",
            "inspect_attached_file",
            "list_space_listing",
            "list_completion_entries",
            "get_git_summary",
            "create_session_worktree",
            "read_clipboard_image",
            "external_open",
            "attention_arm",
            "play_alert_sound",
            "lever_pair",
            "lever_enrol",
            "lever_notify",
            "lever_sync_now",
            "lever_replace_corpus",
            "lever_status",
            "lever_unlock",
            "lever_lock",
            "list_models",
        ] {
            assert!(is_local_data_command(command), "{command}");
        }
    }

    #[test]
    fn proxy_lifecycle_and_device_commands_are_not_refused() {
        for command in [
            "start_session",
            "send_prompt",
            "close_session",
            "respond_permission",
            "respond_interactive_request",
            "resume_session",
            "change_session_execution_directory",
            "get_session_execution_directory",
            "get_session_git_summary",
            "set_session_config_option",
            "cancel_session",
            "compact_session",
            "list_sessions",
            "load_history",
            "session_recency",
            "list_spaces",
            "remote_list_targets",
            "remote_get_active_target",
            "remote_connect",
            "remote_disconnect",
            "app_info",
            "get_window_state",
            "raise_attention_window",
            "attention_disarm",
            "shell_sandbox_available",
            "check_update",
            "install_update",
            "relaunch_app",
            "get_settings",
        ] {
            assert!(!is_local_data_command(command), "{command}");
        }
    }

    #[test]
    fn all_ten_lever_commands_are_refused_on_remote() {
        let lever_commands = [
            "lever_pair",
            "lever_enrol",
            "lever_notify",
            "lever_sync_now",
            "lever_replace_corpus",
            "lever_status",
            "lever_unlock",
            "lever_lock",
            "lever_list_space_links",
            "lever_set_space_sync_key",
        ];
        assert_eq!(lever_commands.len(), 10);
        for command in lever_commands {
            assert!(is_local_data_command(command), "{command}");
        }
    }

    #[test]
    fn every_lever_command_registered_in_lib_is_refused_on_remote() {
        let lib = include_str!("../lib.rs");
        let mut registered = Vec::new();
        for line in lib.lines() {
            let line = line.trim();
            if !line.starts_with("commands::lever::") || !line.ends_with(',') {
                continue;
            }
            let command = line
                .trim_end_matches(',')
                .rsplit("::")
                .next()
                .expect("a registered command path");
            registered.push(command);
        }
        assert_eq!(
            registered.len(),
            10,
            "lib.rs registers ten lever commands; the policy must cover all of them"
        );
        for command in registered {
            assert!(
                is_local_data_command(command),
                "registered command {command} is missing from LOCAL_DATA_COMMANDS"
            );
        }
    }

    #[test]
    fn worktree_refusal_is_explicit_on_remote() {
        let error = remote_only_error("create_session_worktree");
        assert_eq!(error["kind"], "remote_read_only");
        assert_eq!(error["command"], "create_session_worktree");
        let message = error["message"].as_str().expect("message");
        assert!(message.contains("remote target"));
        assert!(message.contains("disconnect"));
        assert!(message.contains("local data"));
    }

    #[test]
    fn refusal_names_the_command_and_explains_the_recovery() {
        let error = remote_only_error("create_task");
        assert_eq!(error["kind"], "remote_read_only");
        assert_eq!(error["command"], "create_task");
        let message = error["message"].as_str().expect("message");
        assert!(message.contains("remote target"));
        assert!(message.contains("disconnect"));
        assert!(message.contains("local data"));
    }
}
