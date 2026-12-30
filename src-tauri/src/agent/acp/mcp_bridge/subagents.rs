//! Subagent delegation tools (`list_agents` and `subagent`) exposed to
//! non-subagent external ACP sessions over [`super::AcpMcpBridge`].
//!
//! Keeping this seam behind a trait avoids coupling `agent::acp` directly to
//! `SessionManager` while letting an external ACP parent (such as `agy acp`)
//! discover and invoke Archimedes' configured subagents (including `reviewer`,
//! `explorer`, etc., whether backed by native Fulcrum or another ACP harness).
//! Subagent ACP sessions never receive a bridge (`subagent_bridge: None`),
//! preserving the recursion guard at the MCP wire boundary.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;

use serde_json::{json, Value};

/// Supervisor-side bridge allowing an external ACP parent session to list and
/// dispatch Archimedes subagents through MCP `tools/call`.
pub trait AcpSubagentBridge: Send + Sync {
    fn list_agents<'a>(
        &'a self,
        parent_session_id: &'a str,
        identity_cwd: &'a Path,
        enabled_tools: &'a [String],
    ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>;

    fn dispatch_subagent<'a>(
        &'a self,
        parent_session_id: &'a str,
        identity_cwd: &'a Path,
        execution_cwd: &'a Path,
        enabled_tools: &'a [String],
        arguments: Value,
    ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>;
}

pub(super) const SUBAGENT_MCP_TOOL_NAMES: &[&str] = &["list_agents", "subagent"];

pub(super) fn is_subagent_mcp_tool(name: &str) -> bool {
    SUBAGENT_MCP_TOOL_NAMES.contains(&name)
}

pub(super) fn is_subagent_tool_enabled(name: &str, enabled_tools: &[String]) -> bool {
    is_subagent_mcp_tool(name)
        && (enabled_tools.is_empty() || enabled_tools.iter().any(|t| t == name))
}

/// MCP `tools/list` entries for `list_agents` and `subagent`.
pub(super) fn subagent_mcp_tools(enabled_tools: &[String]) -> Vec<Value> {
    let mut out = Vec::new();
    if is_subagent_tool_enabled("list_agents", enabled_tools) {
        out.push(json!({
            "name": "list_agents",
            "description": "List configured Archimedes subagents (name, scope, description, and model/thinking/tools overrides). Call before dispatching with `subagent` if unsure which Archimedes subagents exist.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }));
    }
    if is_subagent_tool_enabled("subagent", enabled_tools) {
        out.push(json!({
            "name": "subagent",
            "description": "Delegate a task to a configured Archimedes subagent (e.g. `reviewer`, `explorer`). Runs using the subagent's configured Archimedes model/harness (native or external ACP) and overrides, and returns its final output. `task` is required; prefer passing `agentName` from `list_agents`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "task": {
                        "type": "string",
                        "description": "The task prompt for the subagent to execute."
                    },
                    "agentName": {
                        "type": "string",
                        "description": "Name of a configured Archimedes subagent (from `list_agents`)."
                    },
                    "model": {
                        "type": "string",
                        "description": "Optional `<provider>/<model>` override for this dispatch."
                    },
                    "thinking": {
                        "type": "string",
                        "description": "Optional thinking level override (e.g. `low`, `medium`, `high`)."
                    },
                    "systemPrompt": {
                        "type": "string",
                        "description": "Optional system prompt (replaces the agent definition's body if set)."
                    },
                    "tools": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional tool allowlist override for this dispatch."
                    }
                },
                "required": ["task"]
            }
        }));
    }
    out
}
