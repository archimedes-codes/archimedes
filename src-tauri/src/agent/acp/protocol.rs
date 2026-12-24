//! ACP (Agent Client Protocol) JSON-RPC 2.0 wire types.
//!
//! Designed around ACP `protocolVersion: 1` (newline-delimited JSON-RPC 2.0 over
//! stdio), supporting both modern `configOptions` (used by `agy acp`) and the
//! older `models.availableModels` fallback.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Current ACP protocol version advertised during `initialize`.
pub const ACP_PROTOCOL_VERSION: u32 = 1;

/// Outbound JSON-RPC 2.0 request (expects a response with matching `id`).
#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: &'static str,
    pub id: u64,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// Outbound JSON-RPC 2.0 notification (no `id`, no response expected).
#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcNotification {
    pub jsonrpc: &'static str,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// Outbound JSON-RPC 2.0 response to a server-initiated request (e.g.
/// `session/request_permission`).
#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcOutboundResponse {
    pub jsonrpc: &'static str,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

/// JSON-RPC 2.0 error payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// Decoded inbound JSON-RPC 2.0 message from the ACP server's stdout.
#[derive(Debug, Clone, PartialEq)]
pub enum InboundJsonRpc {
    /// Response to one of our requests (`id` present, `method` absent).
    Response {
        id: u64,
        result: Option<Value>,
        error: Option<JsonRpcError>,
    },
    /// Server-initiated request (`id` present, `method` present).
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// Server-initiated notification (`id` absent, `method` present).
    Notification { method: String, params: Value },
}

/// Parse a single JSON line from the ACP server into an [`InboundJsonRpc`].
pub fn parse_inbound_line(line: &str) -> Result<InboundJsonRpc, String> {
    let val: Value = serde_json::from_str(line).map_err(|e| format!("invalid JSON: {e}"))?;
    let obj = val
        .as_object()
        .ok_or_else(|| "JSON-RPC message must be an object".to_string())?;

    let method = obj
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_string);
    let id = obj.get("id").cloned();

    match (method, id) {
        (Some(method), Some(id)) => Ok(InboundJsonRpc::Request {
            id,
            method,
            params: obj.get("params").cloned().unwrap_or(Value::Null),
        }),
        (Some(method), None) => Ok(InboundJsonRpc::Notification {
            method,
            params: obj.get("params").cloned().unwrap_or(Value::Null),
        }),
        (None, Some(id_val)) => {
            let id = id_val
                .as_u64()
                .ok_or_else(|| format!("response id must be u64, got {id_val}"))?;
            let error = obj
                .get("error")
                .filter(|v| !v.is_null())
                .map(|v| serde_json::from_value::<JsonRpcError>(v.clone()))
                .transpose()
                .map_err(|e| format!("invalid JSON-RPC error object: {e}"))?;
            let result = obj.get("result").cloned();
            Ok(InboundJsonRpc::Response { id, result, error })
        }
        (None, None) => Err("JSON-RPC message has neither method nor id".to_string()),
    }
}

// ── `initialize` ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub protocol_version: u32,
    pub client_capabilities: Value,
    pub client_info: ClientInfo,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    #[serde(default)]
    pub protocol_version: u32,
    #[serde(default)]
    pub agent_capabilities: AgentCapabilities,
    #[serde(default)]
    pub agent_info: Option<AgentInfo>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCapabilities {
    #[serde(default)]
    pub load_session: bool,
    #[serde(default)]
    pub prompt_capabilities: PromptCapabilities,
    #[serde(default)]
    pub mcp_capabilities: McpCapabilities,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpCapabilities {
    #[serde(default)]
    pub http: bool,
    #[serde(default)]
    pub sse: bool,
}

/// Custom HTTP header entry in an ACP `McpServer` HTTP descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpHttpHeader {
    pub name: String,
    pub value: String,
}

/// An MCP server descriptor passed in ACP `session/new` and `session/load`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AcpMcpServer {
    Http {
        name: String,
        url: String,
        #[serde(default)]
        headers: Vec<AcpHttpHeader>,
    },
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptCapabilities {
    #[serde(default)]
    pub image: bool,
    #[serde(default)]
    pub audio: bool,
    #[serde(default)]
    pub embedded_context: bool,
}

// ── `session/new` & `session/load` ──────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionNewParams {
    pub cwd: String,
    pub mcp_servers: Vec<AcpMcpServer>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionLoadParams {
    pub session_id: String,
    pub cwd: String,
    pub mcp_servers: Vec<AcpMcpServer>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionNewResult {
    pub session_id: String,
    #[serde(default)]
    pub config_options: Vec<AcpConfigOption>,
    #[serde(default)]
    pub models: Option<AcpModelsInfo>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionLoadResult {
    #[serde(default)]
    pub config_options: Vec<AcpConfigOption>,
    #[serde(default)]
    pub models: Option<AcpModelsInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpConfigOption {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(rename = "type", default)]
    pub option_type: Option<String>,
    #[serde(default)]
    pub current_value: String,
    #[serde(default)]
    pub options: Vec<AcpConfigOptionValue>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpConfigOptionValue {
    pub value: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpModelsInfo {
    #[serde(default)]
    pub current_model_id: Option<String>,
    #[serde(default)]
    pub available_models: Vec<AcpAvailableModel>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpAvailableModel {
    pub model_id: String,
    #[serde(default)]
    pub name: String,
}

/// One model discovered from an ACP harness (`session/new`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredAcpModel {
    pub id: String,
    pub name: String,
    pub thinking_levels: Vec<String>,
}

/// Extract discovered models from a `session/new` result.
///
/// Prefers `configOptions` (where `id == "model"` and `id == "thought_level"`,
/// as returned by `agy acp`), falling back to legacy `models.availableModels`.
pub fn extract_discovered_models(result: &SessionNewResult) -> Vec<DiscoveredAcpModel> {
    let thought_levels: Vec<String> = result
        .config_options
        .iter()
        .find(|o| o.id == "thought_level" || o.category.as_deref() == Some("thought_level"))
        .map(|o| o.options.iter().map(|v| v.value.clone()).collect())
        .unwrap_or_default();

    if let Some(model_opt) = result
        .config_options
        .iter()
        .find(|o| o.id == "model" || o.category.as_deref() == Some("model"))
    {
        if !model_opt.options.is_empty() {
            return model_opt
                .options
                .iter()
                .map(|opt| DiscoveredAcpModel {
                    id: opt.value.clone(),
                    name: if opt.name.is_empty() {
                        opt.value.clone()
                    } else {
                        opt.name.clone()
                    },
                    thinking_levels: thought_levels.clone(),
                })
                .collect();
        }
    }

    if let Some(models) = &result.models {
        return models
            .available_models
            .iter()
            .map(|m| DiscoveredAcpModel {
                id: m.model_id.clone(),
                name: if m.name.is_empty() {
                    m.model_id.clone()
                } else {
                    m.name.clone()
                },
                thinking_levels: thought_levels.clone(),
            })
            .collect();
    }

    Vec::new()
}

// ── `session/prompt`, `session/cancel`, `session/set_config_option` ─────────

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AcpContentBlock {
    Text {
        text: String,
    },
    Image {
        data: String,
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptParams {
    pub session_id: String,
    pub prompt: Vec<AcpContentBlock>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptResult {
    #[serde(default)]
    pub stop_reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCancelParams {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCloseParams {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSetConfigOptionParams {
    pub session_id: String,
    pub config_id: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSetConfigOptionResult {
    #[serde(default)]
    pub config_options: Vec<AcpConfigOption>,
}

// ── Inbound `session/request_permission` ────────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpPermissionRequest {
    pub session_id: String,
    #[serde(default)]
    pub tool_call: Value,
    #[serde(default)]
    pub options: Vec<AcpPermissionOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpPermissionOption {
    pub option_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: String,
}

/// Build the JSON-RPC `result` payload for `session/request_permission`.
pub fn permission_selected_result(option_id: &str) -> Value {
    serde_json::json!({
        "outcome": {
            "outcome": "selected",
            "optionId": option_id,
        }
    })
}

/// Build the JSON-RPC `result` payload for a cancelled permission request.
pub fn permission_cancelled_result() -> Value {
    serde_json::json!({
        "outcome": {
            "outcome": "cancelled",
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_inbound_distinguishes_response_request_and_notification() {
        let resp = parse_inbound_line(r#"{"jsonrpc":"2.0","id":7,"result":{"ok":true}}"#).unwrap();
        assert_eq!(
            resp,
            InboundJsonRpc::Response {
                id: 7,
                result: Some(json!({"ok": true})),
                error: None,
            }
        );

        let req = parse_inbound_line(
            r#"{"jsonrpc":"2.0","id":"perm-1","method":"session/request_permission","params":{"sessionId":"s1"}}"#,
        )
        .unwrap();
        assert_eq!(
            req,
            InboundJsonRpc::Request {
                id: json!("perm-1"),
                method: "session/request_permission".to_string(),
                params: json!({"sessionId": "s1"}),
            }
        );

        let notif = parse_inbound_line(
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk"}}}"#,
        )
        .unwrap();
        assert_eq!(
            notif,
            InboundJsonRpc::Notification {
                method: "session/update".to_string(),
                params: json!({"sessionId": "s1", "update": {"sessionUpdate": "agent_message_chunk"}}),
            }
        );
    }

    #[test]
    fn extract_discovered_models_prefers_config_options_with_thought_levels() {
        let raw = json!({
            "sessionId": "s-1",
            "models": {
                "currentModelId": "gemini-4-neon-high",
                "availableModels": [
                    { "modelId": "gemini-4-neon-high", "name": "Gemini 4 Neon (High)" }
                ]
            },
            "configOptions": [
                {
                    "id": "model",
                    "name": "Model",
                    "category": "model",
                    "type": "select",
                    "currentValue": "gemini-4-neon",
                    "options": [
                        { "value": "gemini-4-neon", "name": "Gemini 4 Neon" },
                        { "value": "claude-opus-5-5", "name": "Claude Opus 5.5" }
                    ]
                },
                {
                    "id": "thought_level",
                    "name": "Thinking Level",
                    "category": "thought_level",
                    "type": "select",
                    "currentValue": "high",
                    "options": [
                        { "value": "low", "name": "Low" },
                        { "value": "medium", "name": "Medium" },
                        { "value": "high", "name": "High" },
                        { "value": "xhigh", "name": "Extra" }
                    ]
                }
            ]
        });

        let parsed: SessionNewResult = serde_json::from_value(raw).unwrap();
        let models = extract_discovered_models(&parsed);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "gemini-4-neon");
        assert_eq!(models[0].name, "Gemini 4 Neon");
        assert_eq!(
            models[0].thinking_levels,
            vec!["low", "medium", "high", "xhigh"]
        );
        assert_eq!(models[1].id, "claude-opus-5-5");
    }

    #[test]
    fn extract_discovered_models_falls_back_to_available_models() {
        let raw = json!({
            "sessionId": "s-2",
            "models": {
                "availableModels": [
                    { "modelId": "gpt-5", "name": "GPT-5" },
                    { "modelId": "o4", "name": "" }
                ]
            }
        });

        let parsed: SessionNewResult = serde_json::from_value(raw).unwrap();
        let models = extract_discovered_models(&parsed);
        assert_eq!(
            models,
            vec![
                DiscoveredAcpModel {
                    id: "gpt-5".to_string(),
                    name: "GPT-5".to_string(),
                    thinking_levels: vec![],
                },
                DiscoveredAcpModel {
                    id: "o4".to_string(),
                    name: "o4".to_string(),
                    thinking_levels: vec![],
                },
            ]
        );
    }

    #[test]
    fn initialize_result_deserializes_mcp_capabilities_and_serializes_http_server() {
        // Real `agy acp` emits BOTH camelCase and snake_case keys simultaneously
        // (`loadSession` + `load_session`, `mcpCapabilities` + `mcp_capabilities`).
        // A serde `alias` on the same field fails with `duplicate field`.
        let init: InitializeResult = serde_json::from_value(json!({
            "protocolVersion": 1,
            "agentCapabilities": {
                "loadSession": true,
                "load_session": true,
                "promptCapabilities": { "image": true, "audio": true, "embeddedContext": true },
                "mcpCapabilities": { "http": true, "sse": false },
                "mcp_capabilities": { "http": true, "sse": false }
            }
        }))
        .unwrap();
        assert!(init.agent_capabilities.load_session);
        assert!(init.agent_capabilities.mcp_capabilities.http);
        assert!(!init.agent_capabilities.mcp_capabilities.sse);

        let params = SessionNewParams {
            cwd: "/workspace".to_string(),
            mcp_servers: vec![AcpMcpServer::Http {
                name: "archimedes".to_string(),
                url: "http://127.0.0.1:4242/mcp".to_string(),
                headers: vec![AcpHttpHeader {
                    name: "Authorization".to_string(),
                    value: "Bearer secret".to_string(),
                }],
            }],
        };
        let encoded = serde_json::to_value(&params).unwrap();
        assert_eq!(
            encoded,
            json!({
                "cwd": "/workspace",
                "mcpServers": [{
                    "type": "http",
                    "name": "archimedes",
                    "url": "http://127.0.0.1:4242/mcp",
                    "headers": [{ "name": "Authorization", "value": "Bearer secret" }]
                }]
            })
        );
    }
}
