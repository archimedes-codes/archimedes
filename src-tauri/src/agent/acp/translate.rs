//! Translates ACP `session/update` notifications and `session/request_permission`
//! frames into Archimedes' frozen UI wire contract (`session-update` /
//! `permission-request`) and SQLite `messages` rows.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use archimedes_codes_harness::clock::now_ms;
use serde_json::{json, Map, Value};

use crate::agent::session::StopReason;

use super::protocol::AcpPermissionRequest;

static NEXT_INCARNATION: AtomicU64 = AtomicU64::new(1);

fn mint_incarnation() -> String {
    let seq = NEXT_INCARNATION.fetch_add(1, Ordering::Relaxed);
    format!("{}-{seq}", now_ms())
}

/// One row to upsert into SQLite `messages`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedAcpMessage {
    pub kind: String,
    pub message_key: String,
    pub payload_json: String,
}

/// Output of translating a single ACP `session/update` notification.
#[derive(Debug, Clone)]
pub struct TranslatedUpdate {
    /// Exact payload for `sink.emit("session-update", payload)`.
    pub ui_payload: Value,
    /// Optional row to upsert into SQLite `messages` for history/resume.
    pub db_row: Option<PersistedAcpMessage>,
}

/// Per-session accumulator that assigns unique, incarnation-stamped `messageId`s
/// to streamed ACP chunks so resumed sessions never overwrite saved replies.
#[derive(Debug)]
pub struct AcpTurnAccumulator {
    incarnation: String,
    turn_seq: u64,
    text_seq: u64,
    thought_seq: u64,
    active_text_id: Option<String>,
    active_text_buf: String,
    active_thought_id: Option<String>,
    active_thought_buf: String,
    tool_calls: HashMap<String, Value>,
}

impl Default for AcpTurnAccumulator {
    fn default() -> Self {
        Self {
            incarnation: mint_incarnation(),
            turn_seq: 0,
            text_seq: 0,
            thought_seq: 0,
            active_text_id: None,
            active_text_buf: String::new(),
            active_thought_id: None,
            active_thought_buf: String::new(),
            tool_calls: HashMap::new(),
        }
    }
}

impl AcpTurnAccumulator {
    /// Start a fresh turn (called before each `session/prompt`).
    pub fn begin_turn(&mut self) {
        self.turn_seq += 1;
        self.active_text_id = None;
        self.active_text_buf.clear();
        self.active_thought_id = None;
        self.active_thought_buf.clear();
    }

    /// Translate one ACP `update` object (from `session/update` `params.update`).
    pub fn translate_update(
        &mut self,
        archimedes_session_id: &str,
        raw_update: &Value,
    ) -> Option<TranslatedUpdate> {
        let obj = raw_update.as_object()?;
        let kind = obj.get("sessionUpdate").and_then(Value::as_str)?;

        match kind {
            "usage_update" => {
                let used = obj.get("used")?.as_u64()?;
                let size = obj.get("size")?.as_u64().filter(|size| *size > 0)?;
                Some(TranslatedUpdate {
                    ui_payload: json!({"sessionId": archimedes_session_id, "update": {
                        "sessionUpdate": "context_usage_update", "usedTokens": used, "windowTokens": size
                    }}),
                    db_row: None,
                })
            }
            "plan" => {
                // ACP sends replacement snapshots. Keep one completed board operation
                // per turn, even when some of its individual steps remain open.
                let steps = obj.get("entries")?.as_array()?;
                let id = format!("acp:{}:t{}:plan", self.incarnation, self.turn_seq);
                let update = if self.tool_calls.contains_key(&id) {
                    "tool_call_update"
                } else {
                    "tool_call"
                };
                self.translate_update(
                    archimedes_session_id,
                    &json!({
                        "sessionUpdate": update, "toolCallId": id, "title": "manage_todo_list",
                        "status": "completed", "rawInput": {"steps": steps},
                        "rawOutput": {"content": steps.iter().filter_map(|step| {
                            let text = step.get("content")?.as_str()?;
                            let status = step.get("status")?.as_str().unwrap_or("pending");
                            Some(json!({"type":"text","text": format!("{status}: {text}")}))
                        }).collect::<Vec<_>>()}
                    }),
                )
            }
            "agent_message_chunk" => {
                // Closing any open thought block when visible text begins.
                self.active_thought_id = None;
                self.active_thought_buf.clear();

                let text = extract_text_delta(obj);
                let msg_id = match obj.get("messageId").and_then(Value::as_str) {
                    Some(explicit_id) => {
                        if self.active_text_id.as_deref() != Some(explicit_id) {
                            self.active_text_id = Some(explicit_id.to_string());
                            self.active_text_buf.clear();
                        }
                        explicit_id.to_string()
                    }
                    None => {
                        if let Some(existing) = &self.active_text_id {
                            existing.clone()
                        } else {
                            self.text_seq += 1;
                            let id = format!(
                                "acp:{}:t{}:m{}",
                                self.incarnation, self.turn_seq, self.text_seq
                            );
                            self.active_text_id = Some(id.clone());
                            id
                        }
                    }
                };

                self.active_text_buf.push_str(&text);

                let mut ui_update = obj.clone();
                ui_update.insert("messageId".to_string(), Value::String(msg_id.clone()));

                let db_row = if self.active_text_buf.is_empty() {
                    None
                } else {
                    Some(PersistedAcpMessage {
                        kind: "agent-text".to_string(),
                        message_key: msg_id,
                        payload_json: json!({ "text": self.active_text_buf }).to_string(),
                    })
                };

                Some(TranslatedUpdate {
                    ui_payload: json!({
                        "sessionId": archimedes_session_id,
                        "update": Value::Object(ui_update),
                    }),
                    db_row,
                })
            }
            "agent_thought_chunk" => {
                // Closing any open visible text block when thought begins so
                // post-thought text starts a fresh bubble rather than merging
                // back into pre-thought text.
                self.active_text_id = None;
                self.active_text_buf.clear();

                let text = extract_text_delta(obj);
                let msg_id = match obj.get("messageId").and_then(Value::as_str) {
                    Some(explicit_id) => {
                        if self.active_thought_id.as_deref() != Some(explicit_id) {
                            self.active_thought_id = Some(explicit_id.to_string());
                            self.active_thought_buf.clear();
                        }
                        explicit_id.to_string()
                    }
                    None => {
                        if let Some(existing) = &self.active_thought_id {
                            existing.clone()
                        } else {
                            self.thought_seq += 1;
                            let id = format!(
                                "acp:{}:t{}:th{}",
                                self.incarnation, self.turn_seq, self.thought_seq
                            );
                            self.active_thought_id = Some(id.clone());
                            id
                        }
                    }
                };

                self.active_thought_buf.push_str(&text);

                let mut ui_update = obj.clone();
                ui_update.insert("messageId".to_string(), Value::String(msg_id.clone()));

                let db_row = if self.active_thought_buf.is_empty() {
                    None
                } else {
                    Some(PersistedAcpMessage {
                        kind: "agent-thought".to_string(),
                        message_key: msg_id,
                        payload_json: json!({ "text": self.active_thought_buf }).to_string(),
                    })
                };

                Some(TranslatedUpdate {
                    ui_payload: json!({
                        "sessionId": archimedes_session_id,
                        "update": Value::Object(ui_update),
                    }),
                    db_row,
                })
            }
            "tool_call" | "tool_call_update" => {
                // Break text/thought grouping across tool calls so post-tool
                // replies start a new message bubble.
                self.active_text_id = None;
                self.active_text_buf.clear();
                self.active_thought_id = None;
                self.active_thought_buf.clear();

                let tool_call_id = obj
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .unwrap_or("acp-tool")
                    .to_string();

                let merged = merge_tool_call(
                    self.tool_calls.get(&tool_call_id),
                    raw_update,
                    &tool_call_id,
                );
                self.tool_calls.insert(tool_call_id.clone(), merged.clone());

                Some(TranslatedUpdate {
                    ui_payload: json!({
                        "sessionId": archimedes_session_id,
                        "update": raw_update.clone(),
                    }),
                    db_row: Some(PersistedAcpMessage {
                        kind: "tool-call".to_string(),
                        message_key: tool_call_id,
                        payload_json: merged.to_string(),
                    }),
                })
            }
            // Deliberately do NOT forward raw ACP `config_option_update`: ACP
            // uses bare model IDs, whereas Archimedes' unified picker and
            // usage-left indicator expect `<harnessId>/<modelId>` options
            // synthesized by the Supervisor.
            "context_usage_update" | "compaction_update" => Some(TranslatedUpdate {
                ui_payload: json!({
                    "sessionId": archimedes_session_id,
                    "update": raw_update.clone(),
                }),
                db_row: None,
            }),
            _ => None,
        }
    }
}

fn extract_text_delta(obj: &Map<String, Value>) -> String {
    obj.get("content")
        .and_then(|c| c.get("text"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn merge_tool_call(existing: Option<&Value>, incoming: &Value, tool_call_id: &str) -> Value {
    let mut base = existing
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(inc) = incoming.as_object() {
        for (k, v) in inc {
            if !v.is_null() {
                base.insert(k.clone(), v.clone());
            }
        }
    }
    base.insert(
        "sessionUpdate".to_string(),
        Value::String("tool_call".to_string()),
    );
    base.insert(
        "toolCallId".to_string(),
        Value::String(tool_call_id.to_string()),
    );
    Value::Object(base)
}

/// Translate an ACP `session/request_permission` payload into Archimedes'
/// `permission-request` Tauri event payload.
pub fn translate_permission_request(
    archimedes_session_id: &str,
    request_id: &str,
    req: &AcpPermissionRequest,
) -> Value {
    let title = req
        .tool_call
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("External tool action")
        .to_string();
    let tool_call_id = req
        .tool_call
        .get("toolCallId")
        .and_then(Value::as_str)
        .map(str::to_string);

    let mut tool_call_obj = Map::new();
    tool_call_obj.insert("title".to_string(), Value::String(title));
    if let Some(id) = tool_call_id {
        tool_call_obj.insert("toolCallId".to_string(), Value::String(id));
    }

    let options: Vec<Value> = req
        .options
        .iter()
        .map(|o| {
            json!({
                "optionId": o.option_id,
                "name": o.name,
                "kind": o.kind,
            })
        })
        .collect();

    json!({
        "sessionId": archimedes_session_id,
        "requestId": request_id,
        "request": {
            "sessionId": archimedes_session_id,
            "toolCall": Value::Object(tool_call_obj),
            "options": options,
        }
    })
}

/// Map an ACP `stopReason` string into Archimedes' [`StopReason`].
pub fn map_stop_reason(raw: &str) -> StopReason {
    match raw {
        "end_turn" | "" => StopReason::EndTurn,
        "max_tokens" => StopReason::MaxTokens,
        "max_turn_requests" => StopReason::MaxTurnRequests,
        "refusal" => StopReason::Refusal,
        "cancelled" => StopReason::Cancelled,
        _ => StopReason::Error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::acp::protocol::AcpPermissionOption;

    #[test]
    fn text_chunks_coalesce_within_turn_and_split_across_tool_calls() {
        let mut acc = AcpTurnAccumulator::default();
        acc.begin_turn();

        let u1 = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "Hello " }
                }),
            )
            .unwrap();
        let u2 = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "world!" }
                }),
            )
            .unwrap();

        let r1 = u1.db_row.unwrap();
        let r2 = u2.db_row.unwrap();
        assert_eq!(r1.message_key, r2.message_key);
        assert_eq!(r2.kind, "agent-text");
        let persisted: Value = serde_json::from_str(&r2.payload_json).unwrap();
        assert_eq!(persisted, json!({ "text": "Hello world!" }));
        // Live UI transport stays on the raw ACP wire shape with delta text.
        assert_eq!(
            u1.ui_payload["update"]["sessionUpdate"],
            "agent_message_chunk"
        );
        assert_eq!(u1.ui_payload["update"]["content"]["text"], "Hello ");
        assert_eq!(u1.ui_payload["update"]["messageId"], r1.message_key);
        assert_eq!(
            u2.ui_payload["update"]["sessionUpdate"],
            "agent_message_chunk"
        );
        assert_eq!(u2.ui_payload["update"]["content"]["text"], "world!");
        assert_eq!(u2.ui_payload["update"]["messageId"], r2.message_key);

        // Tool call breaks text grouping.
        let tc = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "tool_call",
                    "toolCallId": "tc-1",
                    "title": "read_file",
                    "status": "in_progress"
                }),
            )
            .unwrap();
        let tc_done = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc-1",
                    "status": "completed",
                    "rawOutput": { "ok": true }
                }),
            )
            .unwrap();
        assert_eq!(tc.db_row.unwrap().message_key, "tc-1");
        let merged: Value = serde_json::from_str(&tc_done.db_row.unwrap().payload_json).unwrap();
        assert_eq!(merged["title"], "read_file");
        assert_eq!(merged["status"], "completed");
        assert_eq!(merged["rawOutput"]["ok"], true);

        // Next text chunk gets a new message_key.
        let u3 = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "Done." }
                }),
            )
            .unwrap();
        assert_ne!(u3.db_row.unwrap().message_key, r2.message_key);
    }

    #[test]
    fn permission_request_rewrites_session_id_to_archimedes_id() {
        let req = AcpPermissionRequest {
            session_id: "ext-99".to_string(),
            tool_call: json!({ "toolCallId": "tc-9", "title": "run_command" }),
            options: vec![AcpPermissionOption {
                option_id: "allow-once".to_string(),
                name: "Allow once".to_string(),
                kind: "allow_once".to_string(),
            }],
        };
        let payload = translate_permission_request("arch-1", "req-7", &req);
        assert_eq!(payload["sessionId"], "arch-1");
        assert_eq!(payload["requestId"], "req-7");
        assert_eq!(payload["request"]["sessionId"], "arch-1");
        assert_eq!(payload["request"]["toolCall"]["title"], "run_command");
        assert_eq!(payload["request"]["options"][0]["optionId"], "allow-once");
    }

    #[test]
    fn thought_chunks_persist_flat_text_keep_raw_ui_payload_and_split_text_blocks() {
        let mut acc = AcpTurnAccumulator::default();
        acc.begin_turn();

        let pre = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "Before" }
                }),
            )
            .unwrap();
        let pre_row = pre.db_row.unwrap();

        let th1 = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_thought_chunk",
                    "content": { "type": "text", "text": "Plan " }
                }),
            )
            .unwrap();
        let th2 = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_thought_chunk",
                    "content": { "type": "text", "text": "step 1" }
                }),
            )
            .unwrap();

        let tr1 = th1.db_row.unwrap();
        let tr2 = th2.db_row.unwrap();
        assert_eq!(tr1.kind, "agent-thought");
        assert_eq!(tr1.message_key, tr2.message_key);
        let persisted_thought: Value = serde_json::from_str(&tr2.payload_json).unwrap();
        assert_eq!(persisted_thought, json!({ "text": "Plan step 1" }));
        assert_eq!(
            th1.ui_payload["update"]["sessionUpdate"],
            "agent_thought_chunk"
        );
        assert_eq!(th1.ui_payload["update"]["content"]["text"], "Plan ");
        assert_eq!(
            th2.ui_payload["update"]["sessionUpdate"],
            "agent_thought_chunk"
        );
        assert_eq!(th2.ui_payload["update"]["content"]["text"], "step 1");
        assert_eq!(th2.ui_payload["update"]["messageId"], tr2.message_key);

        // Text arriving after a thought block must start a fresh message key
        // and buffer rather than merging back into pre-thought text.
        let post = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "After" }
                }),
            )
            .unwrap();
        let post_row = post.db_row.unwrap();
        assert_ne!(post_row.message_key, pre_row.message_key);
        let persisted_post: Value = serde_json::from_str(&post_row.payload_json).unwrap();
        assert_eq!(persisted_post, json!({ "text": "After" }));
    }

    #[test]
    fn explicit_message_id_change_resets_accumulated_buffer() {
        let mut acc = AcpTurnAccumulator::default();
        acc.begin_turn();

        let m1 = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_message_chunk",
                    "messageId": "msg-a",
                    "content": { "type": "text", "text": "First" }
                }),
            )
            .unwrap();
        let m2 = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_message_chunk",
                    "messageId": "msg-b",
                    "content": { "type": "text", "text": "Second" }
                }),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&m1.db_row.unwrap().payload_json).unwrap(),
            json!({ "text": "First" })
        );
        let m2_row = m2.db_row.unwrap();
        assert_eq!(m2_row.message_key, "msg-b");
        assert_eq!(
            serde_json::from_str::<Value>(&m2_row.payload_json).unwrap(),
            json!({ "text": "Second" })
        );

        let th1 = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_thought_chunk",
                    "messageId": "th-a",
                    "content": { "type": "text", "text": "Thought one" }
                }),
            )
            .unwrap();
        let th2 = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_thought_chunk",
                    "messageId": "th-b",
                    "content": { "type": "text", "text": "Thought two" }
                }),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&th1.db_row.unwrap().payload_json).unwrap(),
            json!({ "text": "Thought one" })
        );
        let th2_row = th2.db_row.unwrap();
        assert_eq!(th2_row.message_key, "th-b");
        assert_eq!(
            serde_json::from_str::<Value>(&th2_row.payload_json).unwrap(),
            json!({ "text": "Thought two" })
        );
    }

    #[test]
    fn empty_text_and_thought_chunks_do_not_persist_db_rows() {
        let mut acc = AcpTurnAccumulator::default();
        acc.begin_turn();

        let empty_text = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": "" }
                }),
            )
            .unwrap();
        assert!(empty_text.db_row.is_none());
        assert_eq!(
            empty_text.ui_payload["update"]["sessionUpdate"],
            "agent_message_chunk"
        );

        let empty_thought = acc
            .translate_update(
                "s1",
                &json!({
                    "sessionUpdate": "agent_thought_chunk",
                    "content": { "type": "text", "text": "" }
                }),
            )
            .unwrap();
        assert!(empty_thought.db_row.is_none());
        assert_eq!(
            empty_thought.ui_payload["update"]["sessionUpdate"],
            "agent_thought_chunk"
        );
    }

    #[test]
    fn stop_reason_mapping_covers_acp_values() {
        assert_eq!(map_stop_reason("end_turn"), StopReason::EndTurn);
        assert_eq!(map_stop_reason("max_tokens"), StopReason::MaxTokens);
        assert_eq!(map_stop_reason("cancelled"), StopReason::Cancelled);
        assert_eq!(map_stop_reason("refusal"), StopReason::Refusal);
        assert_eq!(map_stop_reason("unknown_err"), StopReason::Error);
    }

    #[test]
    fn codex_context_and_plan_reach_the_transcript() {
        let mut acc = AcpTurnAccumulator::default();
        let usage = acc
            .translate_update(
                "s",
                &json!({"sessionUpdate":"usage_update","used":42,"size":100}),
            )
            .unwrap();
        assert_eq!(
            usage.ui_payload["update"],
            json!({"sessionUpdate":"context_usage_update","usedTokens":42,"windowTokens":100})
        );
        let plan =
            json!({"sessionUpdate":"plan","entries":[{"content":"Check","status":"in_progress"}]});
        let first = acc.translate_update("s", &plan).unwrap();
        let second = acc.translate_update("s", &plan).unwrap();
        assert_eq!(first.ui_payload["update"]["title"], "manage_todo_list");
        assert_eq!(
            second.ui_payload["update"]["sessionUpdate"],
            "tool_call_update"
        );
        assert_eq!(
            first.db_row.unwrap().message_key,
            second.db_row.unwrap().message_key
        );
    }
}
