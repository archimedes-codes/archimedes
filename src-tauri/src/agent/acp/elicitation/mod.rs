//! ACP `elicitation/create` ↔ Archimedes native `ask` translation.
//!
//! Advertises `clientCapabilities.elicitation.form` so ACP harnesses such as
//! `agy acp` route their `ask_question` tool (and any standard MCP/ACP form
//! elicitation) through Archimedes' native `AskQuestionCard` (`interactive-request`
//! with `method: "ask"`), validates answers against `requestedSchema` before
//! accepting, and encodes `AskResponsePayload` back into ACP's
//! `{ "action": "accept", "content": { ... } }` or `{ "action": "cancel" }`
//! JSON-RPC result.

mod encode;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex as StdMutex};

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;

use super::client::AcpResponder;
use super::manager::{acp_err_to_session, AcpSessionManager};

/// Sentinel option label appended to explicitly optional schema fields so users
/// can skip them inside `AskQuestionCard` without cancelling the entire form.
pub const OPTIONAL_SKIP_LABEL: &str = "Skip (optional)";

/// Inbound ACP `elicitation/create` parameters.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpElicitationRequest {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
    #[serde(default)]
    pub requested_schema: Option<Value>,
}

/// One selectable option extracted from an ACP form schema property.
#[derive(Debug, Clone, PartialEq)]
pub struct ElicitationOption {
    /// Display label sent to `AskQuestionCard`.
    pub label: String,
    /// Original schema value returned in `content[key]` (e.g. `"1"` for `agy acp`).
    pub wire_value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ElicitationFieldKind {
    SingleSelect { options: Vec<ElicitationOption> },
    MultiSelect { options: Vec<ElicitationOption> },
    Boolean,
    FreeText,
    Number,
    Integer,
}

/// Mapping metadata for one schema property rendered as one `AskQuestionDto`.
#[derive(Debug, Clone, PartialEq)]
pub struct ElicitationFieldPlan {
    /// Property key in `requestedSchema.properties` (also used as `AskQuestionDto.id`).
    pub key: String,
    /// Optional companion free-form property (e.g. `q1_other` paired with `q1` in `agy acp`).
    pub other_key: Option<String>,
    /// Whether `requestedSchema.required` lists this field as mandatory.
    pub required: bool,
    /// Whether a `"Skip (optional)"` option was appended for this field.
    pub has_skip_option: bool,
    pub kind: ElicitationFieldKind,
}

/// Compiled translation plan for one pending ACP `elicitation/create` request.
#[derive(Debug, Clone)]
pub struct ElicitationPlan {
    pub fields: Vec<ElicitationFieldPlan>,
}

/// Pending ACP elicitation awaiting a human answer via `respond_interactive_request`.
pub(crate) struct PendingAcpElicitation {
    pub session_id: String,
    pub instance_id: u64,
    pub plan: ElicitationPlan,
    pub responder: AcpResponder,
    pub sink: Arc<dyn EventSink>,
}

/// Build the JSON-RPC `result` payload for a cancelled ACP elicitation.
pub fn elicitation_cancelled_result() -> Value {
    json!({ "action": "cancel" })
}

/// Build the JSON-RPC `result` payload for an accepted ACP elicitation.
pub fn elicitation_accepted_result(content: Map<String, Value>) -> Value {
    json!({
        "action": "accept",
        "content": Value::Object(content),
    })
}

/// Drain and cancel all pending elicitations belonging to `(session_id, instance_id)`.
pub(crate) fn drain_elicitations(
    pending_elicitations: &Arc<StdMutex<HashMap<String, PendingAcpElicitation>>>,
    session_id: &str,
    instance_id: u64,
) -> Vec<String> {
    let drained: Vec<(String, PendingAcpElicitation)> = {
        let mut guard = pending_elicitations
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let ids: Vec<String> = guard
            .iter()
            .filter(|(_, pending)| {
                pending.session_id == session_id && pending.instance_id == instance_id
            })
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| guard.remove(&id).map(|pending| (id, pending)))
            .collect()
    };
    for (request_id, pending) in &drained {
        let _ = pending.responder.respond_ok(elicitation_cancelled_result());
        pending.sink.emit(
            "interactive-request-close",
            json!({ "sessionId": session_id, "requestId": request_id }),
        );
    }
    drained.into_iter().map(|(id, _)| id).collect()
}

/// Handle an inbound `elicitation/create` request from an ACP process.
pub(crate) fn handle_elicitation_request(
    session_id: &str,
    instance_id: u64,
    request_id: String,
    params: Value,
    responder: AcpResponder,
    pending_elicitations: &Arc<StdMutex<HashMap<String, PendingAcpElicitation>>>,
    sink: &Arc<dyn EventSink>,
) {
    let Ok(req) = serde_json::from_value::<AcpElicitationRequest>(params) else {
        let _ = responder.respond_err(-32602, "invalid elicitation/create params");
        return;
    };
    match translate_elicitation_request(session_id, &request_id, &req) {
        Ok((payload, plan)) => {
            pending_elicitations
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(
                    request_id,
                    PendingAcpElicitation {
                        session_id: session_id.to_string(),
                        instance_id,
                        plan,
                        responder,
                        sink: Arc::clone(sink),
                    },
                );
            sink.emit("interactive-request", payload);
        }
        Err(msg) => {
            let _ = responder.respond_err(-32602, msg);
        }
    }
}

impl AcpSessionManager {
    #[allow(dead_code)] // Retained for ACP lifecycle assertions; restart callers were removed.
    pub(crate) fn has_pending_elicitation(&self, session_id: &str, instance_id: u64) -> bool {
        self.pending_elicitations
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .any(|p| p.session_id == session_id && p.instance_id == instance_id)
    }

    pub(crate) fn respond_elicitation_for_session(
        &self,
        session_id: &str,
        request_id: &str,
        raw_response: &Value,
    ) -> Result<bool, SessionError> {
        let scoped = {
            let guard = self
                .pending_elicitations
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            guard
                .get(request_id)
                .map(|p| (p.session_id.clone(), p.instance_id))
        };
        let Some((pending_session_id, instance_id)) = scoped else {
            return Ok(false);
        };
        if pending_session_id != session_id {
            return Ok(false);
        }
        self.respond_elicitation_for(session_id, instance_id, request_id, raw_response)
    }

    pub(crate) fn respond_elicitation_for(
        &self,
        session_id: &str,
        instance_id: u64,
        request_id: &str,
        raw_response: &Value,
    ) -> Result<bool, SessionError> {
        // Validate against `requestedSchema` BEFORE removing the pending entry
        // so an invalid answer stays open for correction instead of sending
        // schema-violating data or stranding the turn.
        let encoded_and_pending = {
            let mut guard = self
                .pending_elicitations
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let Some(pending) = guard.get(request_id) else {
                return Ok(false);
            };
            if pending.session_id != session_id || pending.instance_id != instance_id {
                return Ok(false);
            }
            let result = pending
                .plan
                .encode_response(raw_response)
                .map_err(|error| SessionError::Command { error })?;
            let removed = guard
                .remove(request_id)
                .expect("checked entry exists under held mutex");
            (result, removed)
        };
        let (result, pending) = encoded_and_pending;
        let response = pending.responder.respond_ok(result);
        pending.sink.emit(
            "interactive-request-close",
            json!({ "sessionId": session_id, "requestId": request_id }),
        );
        response.map_err(acp_err_to_session)?;
        Ok(true)
    }
}

/// Translate an ACP `elicitation/create` (`mode == "form"`) request into
/// Archimedes' native `interactive-request` (`method: "ask"`) payload plus the
/// reverse-mapping [`ElicitationPlan`].
///
/// Returns `Err(message)` when the request is not `mode == "form"` or produces
/// zero usable questions.
pub fn translate_elicitation_request(
    archimedes_session_id: &str,
    request_id: &str,
    req: &AcpElicitationRequest,
) -> Result<(Value, ElicitationPlan), String> {
    if req.mode != "form" {
        return Err(format!(
            "unsupported elicitation mode '{}' (only 'form' is advertised)",
            req.mode
        ));
    }

    let required_set: HashSet<String> = req
        .requested_schema
        .as_ref()
        .and_then(|s| s.get("required"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let has_explicit_required = !required_set.is_empty();

    let properties = req
        .requested_schema
        .as_ref()
        .and_then(|s| s.get("properties"))
        .and_then(Value::as_object);

    let mut fields = Vec::new();
    let mut questions = Vec::new();

    if let Some(props) = properties {
        let mut keys: Vec<&String> = props.keys().collect();
        keys.sort_by(|a, b| natural_key_cmp(a, b));

        // Identify companion `*_other` free-text string properties paired with a
        // primary choice question (the exact layout `agy acp` emits for `ask_question`).
        let mut consumed_other: HashSet<String> = HashSet::new();
        for key in &keys {
            let candidate = format!("{key}_other");
            if let Some(other_schema) = props.get(&candidate) {
                if is_companion_other_schema(other_schema) && has_choice_options(&props[*key]) {
                    consumed_other.insert(candidate);
                }
            }
        }

        for key in keys {
            if consumed_other.contains(key) {
                continue;
            }
            let schema = &props[key];
            let other_key = {
                let candidate = format!("{key}_other");
                consumed_other.contains(&candidate).then_some(candidate)
            };
            let is_required = required_set.contains(key);
            let add_skip_option = has_explicit_required && !is_required;

            let (question_dto, field_plan) = build_question_and_plan(
                key,
                schema,
                other_key,
                is_required,
                add_skip_option,
                &req.message,
            );
            questions.push(question_dto);
            fields.push(field_plan);
        }
    }

    // Fallback when a form elicitation omits `properties` but carries a `message`.
    if questions.is_empty() && !req.message.trim().is_empty() {
        questions.push(json!({
            "id": "answer",
            "question": req.message.trim(),
            "options": [],
            "multi": false,
        }));
        fields.push(ElicitationFieldPlan {
            key: "answer".to_string(),
            other_key: None,
            required: false,
            has_skip_option: false,
            kind: ElicitationFieldKind::FreeText,
        });
    }

    if questions.is_empty() {
        return Err("elicitation form contains no usable questions".to_string());
    }

    let payload = json!({
        "sessionId": archimedes_session_id,
        "requestId": request_id,
        "method": "ask",
        "source": "acp",
        "params": {
            "questions": questions,
        },
    });

    Ok((payload, ElicitationPlan { fields }))
}

fn natural_key_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    match (parse_q_index(a), parse_q_index(b)) {
        (Some((na, sa)), Some((nb, sb))) => na.cmp(&nb).then_with(|| sa.cmp(sb)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.cmp(b),
    }
}

fn parse_q_index(key: &str) -> Option<(u64, &str)> {
    let rest = key.strip_prefix('q')?;
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return None;
    }
    let num = rest[..digits_len].parse::<u64>().ok()?;
    Some((num, &rest[digits_len..]))
}

fn is_companion_other_schema(schema: &Value) -> bool {
    let Some(obj) = schema.as_object() else {
        return false;
    };
    obj.get("type").and_then(Value::as_str) == Some("string")
        && obj.get("enum").is_none()
        && obj.get("oneOf").is_none()
        && obj.get("anyOf").is_none()
}

fn has_choice_options(schema: &Value) -> bool {
    !extract_single_options(schema).0.is_empty() || !extract_multi_options(schema).0.is_empty()
}

fn strip_recommended_prefix(raw: &str) -> (String, bool) {
    for prefix in ["(Recommended) ", "(recommended) ", "[Recommended] "] {
        if let Some(stripped) = raw.strip_prefix(prefix) {
            let trimmed = stripped.trim();
            if !trimmed.is_empty() {
                return (trimmed.to_string(), true);
            }
        }
    }
    (raw.trim().to_string(), false)
}

fn extract_choice_array(entries: &[Value]) -> (Vec<ElicitationOption>, Option<usize>) {
    let mut out = Vec::new();
    let mut recommended = None;
    for entry in entries {
        if let Some(obj) = entry.as_object() {
            let wire_value = obj
                .get("const")
                .cloned()
                .or_else(|| obj.get("value").cloned())
                .or_else(|| obj.get("title").cloned());
            let Some(wire_value) = wire_value else {
                continue;
            };
            let raw_label = obj
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| value_to_label(&wire_value));
            let (label, is_rec) = strip_recommended_prefix(&raw_label);
            if label.is_empty() {
                continue;
            }
            if is_rec && recommended.is_none() {
                recommended = Some(out.len());
            }
            out.push(ElicitationOption { label, wire_value });
        }
    }
    (out, recommended)
}

fn extract_enum_array(
    entries: &[Value],
    enum_names: Option<&[Value]>,
) -> (Vec<ElicitationOption>, Option<usize>) {
    let mut out = Vec::new();
    let mut recommended = None;
    for (idx, val) in entries.iter().enumerate() {
        let raw_label = enum_names
            .and_then(|names| names.get(idx))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| value_to_label(val));
        let (label, is_rec) = strip_recommended_prefix(&raw_label);
        if label.is_empty() {
            continue;
        }
        if is_rec && recommended.is_none() {
            recommended = Some(out.len());
        }
        out.push(ElicitationOption {
            label,
            wire_value: val.clone(),
        });
    }
    (out, recommended)
}

fn value_to_label(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

fn extract_single_options(schema: &Value) -> (Vec<ElicitationOption>, Option<usize>) {
    if let Some(one_of) = schema.get("oneOf").and_then(Value::as_array) {
        return extract_choice_array(one_of);
    }
    if let Some(any_of) = schema.get("anyOf").and_then(Value::as_array) {
        return extract_choice_array(any_of);
    }
    if let Some(en) = schema.get("enum").and_then(Value::as_array) {
        let enum_names = schema.get("enumNames").and_then(Value::as_array);
        return extract_enum_array(en, enum_names.map(Vec::as_slice));
    }
    (Vec::new(), None)
}

fn extract_multi_options(schema: &Value) -> (Vec<ElicitationOption>, Option<usize>) {
    if schema.get("type").and_then(Value::as_str) != Some("array") {
        return (Vec::new(), None);
    }
    let Some(items) = schema.get("items") else {
        return (Vec::new(), None);
    };
    if let Some(any_of) = items.get("anyOf").and_then(Value::as_array) {
        return extract_choice_array(any_of);
    }
    if let Some(one_of) = items.get("oneOf").and_then(Value::as_array) {
        return extract_choice_array(one_of);
    }
    if let Some(en) = items.get("enum").and_then(Value::as_array) {
        let enum_names = items.get("enumNames").and_then(Value::as_array);
        return extract_enum_array(en, enum_names.map(Vec::as_slice));
    }
    (Vec::new(), None)
}

fn build_question_and_plan(
    key: &str,
    schema: &Value,
    other_key: Option<String>,
    required: bool,
    add_skip_option: bool,
    fallback_message: &str,
) -> (Value, ElicitationFieldPlan) {
    let title = schema
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let desc = schema
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let question_text = title
        .or(desc)
        .or_else(|| {
            let m = fallback_message.trim();
            (!m.is_empty()).then_some(m)
        })
        .unwrap_or(key);
    let description = desc.filter(|d| *d != question_text);

    let schema_type = schema.get("type").and_then(Value::as_str).unwrap_or("");
    let (multi_opts, multi_rec) = extract_multi_options(schema);
    let (single_opts, single_rec) = extract_single_options(schema);

    let (kind, mut options_json, multi, recommended) = if !multi_opts.is_empty() {
        let opts: Vec<Value> = multi_opts
            .iter()
            .map(|o| json!({ "label": o.label }))
            .collect();
        (
            ElicitationFieldKind::MultiSelect {
                options: multi_opts,
            },
            opts,
            true,
            multi_rec,
        )
    } else if !single_opts.is_empty() {
        let opts: Vec<Value> = single_opts
            .iter()
            .map(|o| json!({ "label": o.label }))
            .collect();
        (
            ElicitationFieldKind::SingleSelect {
                options: single_opts,
            },
            opts,
            false,
            single_rec,
        )
    } else if schema_type == "boolean" {
        (
            ElicitationFieldKind::Boolean,
            vec![json!({ "label": "Yes" }), json!({ "label": "No" })],
            false,
            None,
        )
    } else if schema_type == "integer" {
        (ElicitationFieldKind::Integer, Vec::new(), false, None)
    } else if schema_type == "number" {
        (ElicitationFieldKind::Number, Vec::new(), false, None)
    } else {
        (ElicitationFieldKind::FreeText, Vec::new(), false, None)
    };

    if add_skip_option {
        options_json.push(json!({ "label": OPTIONAL_SKIP_LABEL }));
    }

    let mut dto = Map::new();
    dto.insert("id".to_string(), json!(key));
    dto.insert("question".to_string(), json!(question_text));
    if let Some(d) = description {
        dto.insert("description".to_string(), json!(d));
    }
    dto.insert("options".to_string(), Value::Array(options_json));
    dto.insert("multi".to_string(), Value::Bool(multi));
    if let Some(rec) = recommended {
        dto.insert("recommended".to_string(), json!(rec));
    }

    (
        Value::Object(dto),
        ElicitationFieldPlan {
            key: key.to_string(),
            other_key,
            required,
            has_skip_option: add_skip_option,
            kind,
        },
    )
}
