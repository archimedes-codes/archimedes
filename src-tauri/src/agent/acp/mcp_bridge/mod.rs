//! Embedded loopback Streamable HTTP MCP server exposing Archimedes host tools
//! to external ACP harnesses (such as `agy acp`).
//!
//! Each live ACP session registers a per-session CSPRNG Bearer token bound to
//! `(session_id, cwd, db, enabled_tools)`. When the ACP harness advertises
//! `mcpCapabilities.http == true`, Archimedes passes this loopback endpoint in
//! `session/new` / `session/load`'s `mcpServers` list.
//!
//! Tool execution delegates directly to [`crate::agent::host_tools::run_with_ctx`]
//! inside the Supervisor, preserving ADR 0025 (single SQLite writer) and
//! un-spoofable session identity for `mark_done`.

mod http;
mod subagents;

#[cfg(test)]
mod tests;

pub use subagents::AcpSubagentBridge;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};

use rand::RngCore;
use serde_json::{json, Value};
use tokio::net::TcpListener;

use crate::agent::events::EventSink;
use crate::agent::host_tools::{
    host_tool_specs, run_with_ctx, HostToolContext, SessionContextFacade,
};
use crate::agent::tools::ContentBlock;
use crate::storage::Db;

use super::protocol::{AcpHttpHeader, AcpMcpServer};

/// MCP server name advertised to ACP harnesses in `mcpServers`.
pub const ARCHIMEDES_MCP_SERVER_NAME: &str = "archimedes";

pub(super) const MCP_PATH: &str = "/mcp";
const DEFAULT_MCP_PROTOCOL_VERSION: &str = "2025-03-26";

/// Host tools that must never be exposed over ACP (external ACP harnesses are
/// blocked from Chat sessions, and `save_session` / `get_session_history` stay
/// native-only because they require `SessionManager` lifecycle ownership).
const EXCLUDED_ACP_HOST_TOOLS: &[&str] = &["remember", "get_session_history", "save_session"];

/// Per-session state bound to an MCP Bearer token.
#[derive(Clone)]
pub struct RegisteredAcpSession {
    pub session_id: String,
    /// Space identity used only for MCP `space_path` defaults/descriptions.
    pub identity_cwd: PathBuf,
    /// Accepted execution directory for subagent dispatches.
    pub execution_cwd: PathBuf,
    pub db: Arc<Db>,
    pub enabled_tools: Vec<String>,
    /// Optional event sink used to forward `mark_done`'s `advanceAdvice` on the
    /// existing `session-update` event (ADR 0134) and `session-context-directory`
    /// updates from context/worktree tools.
    pub sink: Option<Arc<dyn EventSink>>,
    /// Whether this ACP session is itself a subagent (blocks `mark_done` and
    /// omits `subagent` / `list_agents` for recursion safety).
    pub is_subagent: bool,
    /// Non-subagent bridge exposing Archimedes' `list_agents` and `subagent`
    /// delegation tools to external ACP parents.
    pub subagent_bridge: Option<Arc<dyn AcpSubagentBridge>>,
    /// Supervisor app-data root, used by `create_session_worktree` and
    /// Scratchpad/tenant verification in `change_session_directory` /
    /// `list_session_worktrees`.
    pub app_data_dir: Option<PathBuf>,
    /// Retired Mail workspace `cwd` spellings for narrowed-tenant refusal.
    pub mail_workspace_cwd_keys: Option<Vec<String>>,
}

/// Loopback Streamable HTTP MCP server shared by all live ACP sessions.
pub struct AcpMcpBridge {
    port: u16,
    sessions: Arc<StdMutex<HashMap<String, RegisteredAcpSession>>>,
    accept_task: tokio::task::JoinHandle<()>,
}

impl AcpMcpBridge {
    /// Bind an ephemeral `127.0.0.1:0` listener and start serving MCP requests.
    pub async fn start() -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| format!("failed to bind ACP MCP bridge on loopback: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("failed to read ACP MCP bridge address: {e}"))?
            .port();

        let sessions: Arc<StdMutex<HashMap<String, RegisteredAcpSession>>> =
            Arc::new(StdMutex::new(HashMap::new()));
        let sessions_loop = Arc::clone(&sessions);

        let accept_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _addr)) = listener.accept().await else {
                    break;
                };
                let sessions_conn = Arc::clone(&sessions_loop);
                tokio::spawn(async move {
                    http::handle_connection(stream, sessions_conn).await;
                });
            }
        });

        Ok(Self {
            port,
            sessions,
            accept_task,
        })
    }

    /// Register a live ACP session, returning its cleanup token and the ACP
    /// `mcpServers` entry to pass in `session/new` / `session/load`.
    pub fn register(&self, session: RegisteredAcpSession) -> (String, AcpMcpServer) {
        let token = mint_bearer_token();
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(token.clone(), session);

        let server = AcpMcpServer::Http {
            name: ARCHIMEDES_MCP_SERVER_NAME.to_string(),
            url: format!("http://127.0.0.1:{}{MCP_PATH}", self.port),
            headers: vec![AcpHttpHeader {
                name: "Authorization".to_string(),
                value: format!("Bearer {token}"),
            }],
        };
        (token, server)
    }

    /// Revoke a session's Bearer token when the ACP session closes or exits.
    pub fn unregister(&self, token: &str) {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(token);
    }
}

impl Drop for AcpMcpBridge {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

#[cfg(test)]
impl AcpMcpBridge {
    /// Loopback TCP port this bridge is listening on.
    pub fn port(&self) -> u16 {
        self.port
    }
}

fn mint_bearer_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn is_tool_allowed(name: &str, session: &RegisteredAcpSession) -> bool {
    if EXCLUDED_ACP_HOST_TOOLS.contains(&name) {
        return false;
    }
    // For subagent sessions, `enabled_tools` is already the resolved exact
    // allowlist (empty means ZERO tools — e.g. `tools: ["subagent"]` stripped
    // by the recursion guard — never "all tools"). For main sessions, an empty
    // `settings.enabled_tools` retains the workspace convention of "all tools".
    if (session.is_subagent || !session.enabled_tools.is_empty())
        && !session.enabled_tools.iter().any(|t| t == name)
    {
        return false;
    }
    if subagents::is_subagent_mcp_tool(name) {
        return !session.is_subagent && session.subagent_bridge.is_some();
    }
    host_tool_specs().iter().any(|spec| spec.name == name)
}

fn tool_has_space_path_param(name: &str) -> bool {
    host_tool_specs().into_iter().any(|spec| {
        spec.name == name
            && spec
                .parameters
                .get("properties")
                .and_then(|p| p.get("space_path"))
                .is_some()
    })
}

/// Build the MCP `tools/list` entries for a registered ACP session.
///
/// Adapts `space_path` to be optional (defaulting to the session's Space `cwd`)
/// so external harnesses that don't carry Archimedes's native system prompt can
/// still invoke board tools without guessing the workspace path.
fn mcp_tools_for_session(session: &RegisteredAcpSession) -> Vec<Value> {
    let cwd_display = session.identity_cwd.to_string_lossy();
    let mut tools: Vec<Value> = host_tool_specs()
        .into_iter()
        .filter(|spec| is_tool_allowed(&spec.name, session))
        .map(|spec| {
            let mut schema = spec.parameters;
            if let Some(obj) = schema.as_object_mut() {
                let has_space_path = obj
                    .get("properties")
                    .and_then(Value::as_object)
                    .is_some_and(|props| props.contains_key("space_path"));

                if has_space_path {
                    if let Some(req) = obj.get_mut("required").and_then(Value::as_array_mut) {
                        req.retain(|v| v.as_str() != Some("space_path"));
                    }
                    if let Some(desc) = obj
                        .get_mut("properties")
                        .and_then(Value::as_object_mut)
                        .and_then(|props| props.get_mut("space_path"))
                        .and_then(Value::as_object_mut)
                    {
                        let base = desc
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("The space path");
                        desc.insert(
                            "description".to_string(),
                            Value::String(format!(
                                "{base} (optional; defaults to this session's Space: {cwd_display})"
                            )),
                        );
                    }
                }
            }

            json!({
                "name": spec.name,
                "description": spec.description,
                "inputSchema": schema,
            })
        })
        .collect();
    if !session.is_subagent && session.subagent_bridge.is_some() {
        tools.extend(subagents::subagent_mcp_tools(&session.enabled_tools));
    }
    tools
}

// ── MCP JSON-RPC 2.0 dispatch ───────────────────────────────────────────────

pub(super) async fn handle_mcp_message(
    session: &RegisteredAcpSession,
    msg: Value,
) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": Value::Null,
            "error": { "code": -32600, "message": "Invalid Request" }
        }));
    };

    let id = obj.get("id").cloned();
    let method = obj.get("method").and_then(Value::as_str);

    // Notifications carry no `id` and expect HTTP 202 with no JSON-RPC body.
    let id = id?;

    let Some(method) = method else {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32600, "message": "Invalid Request: missing method" }
        }));
    };

    let params = obj.get("params").cloned().unwrap_or(Value::Null);

    match method {
        "initialize" => {
            let negotiated_version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())
                .unwrap_or(DEFAULT_MCP_PROTOCOL_VERSION);
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": negotiated_version,
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": ARCHIMEDES_MCP_SERVER_NAME,
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }))
        }
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": mcp_tools_for_session(session)
            }
        })),
        "tools/call" => Some(handle_tools_call(session, id, params).await),
        other => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {other}") }
        })),
    }
}

async fn handle_tools_call(session: &RegisteredAcpSession, id: Value, params: Value) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32602, "message": "Invalid params: missing tool `name`" }
        });
    };

    if !is_tool_allowed(name, session) {
        return json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32602, "message": format!("Unknown or disabled tool: `{name}`") }
        });
    }

    let mut arguments = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(v) if v.is_object() => v.clone(),
        Some(_) => {
            return json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32602, "message": "Invalid params: `arguments` must be an object" }
            });
        }
    };

    if subagents::is_subagent_mcp_tool(name) {
        let Some(bridge) = &session.subagent_bridge else {
            return json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32602, "message": format!("Unknown or disabled tool: `{name}`") }
            });
        };
        let outcome = match name {
            "list_agents" => {
                bridge
                    .list_agents(
                        &session.session_id,
                        &session.identity_cwd,
                        &session.enabled_tools,
                    )
                    .await
            }
            "subagent" => {
                bridge
                    .dispatch_subagent(
                        &session.session_id,
                        &session.identity_cwd,
                        &session.execution_cwd,
                        &session.enabled_tools,
                        arguments,
                    )
                    .await
            }
            _ => unreachable!(),
        };
        return match outcome {
            Ok(text) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                }
            }),
            Err(err_msg) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{ "type": "text", "text": err_msg }],
                    "isError": true
                }
            }),
        };
    }

    if tool_has_space_path_param(name) {
        if let Some(map) = arguments.as_object_mut() {
            let needs_default = match map.get("space_path") {
                None | Some(Value::Null) => true,
                Some(Value::String(s)) => s.trim().is_empty(),
                _ => false,
            };
            if needs_default {
                map.insert(
                    "space_path".to_string(),
                    Value::String(session.identity_cwd.to_string_lossy().to_string()),
                );
            }
        }
    }

    let ctx = HostToolContext {
        db: Arc::clone(&session.db),
        workspace_key: None,
        session: Some(SessionContextFacade {
            app_data_dir: session.app_data_dir.clone(),
            sink: session.sink.clone(),
            mail_workspace_cwd_keys: session.mail_workspace_cwd_keys.clone(),
            manager: None,
        }),
    };

    match run_with_ctx(
        &ctx,
        Some(&session.session_id),
        session.is_subagent,
        name,
        arguments,
    )
    .await
    {
        Ok(result) => {
            if !result.is_error {
                if let (Some(sink), Some(advice)) = (
                    session.sink.as_ref(),
                    result.details.as_ref().and_then(|d| d.get("advanceAdvice")),
                ) {
                    sink.emit(
                        "session-update",
                        json!({
                            "sessionId": session.session_id,
                            "update": {
                                "sessionUpdate": "advance_advice",
                                "advanceAdvice": advice,
                            }
                        }),
                    );
                }
            }
            let content: Vec<Value> = result
                .content
                .into_iter()
                .map(|block| match block {
                    ContentBlock::Text { text } => json!({ "type": "text", "text": text }),
                    ContentBlock::Image { image } => json!({
                        "type": "image",
                        "data": image.data,
                        "mimeType": image.mime_type
                    }),
                })
                .collect();
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": content,
                    "isError": result.is_error
                }
            })
        }
        Err(err_msg) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{ "type": "text", "text": err_msg }],
                "isError": true
            }
        }),
    }
}
