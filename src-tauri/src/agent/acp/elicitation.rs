//! ACP `elicitation/create` ↔ Archimedes native `ask` translation.
//!
//! Advertises `clientCapabilities.elicitation.form` so ACP harnesses such as
//! `agy acp` route their `ask_question` tool (and any standard MCP/ACP form
//! elicitation) through Archimedes' native `AskQuestionCard` (`interactive-request`
//! with `method: "ask"`), and encodes the user's `AskResponsePayload` back into
//! ACP's `{ "action": "accept", "content": { ... } }` or `{ "action": "cancel" }`
//! JSON-RPC result.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex as StdMutex};

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;

use super::client::AcpResponder;
use super::manager::{acp_err_to_session, AcpSessionManager};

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
        let pending = {
            let mut guard = self
                .pending_elicitations
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            match guard.get(request_id) {
                Some(pending)
                    if pending.session_id == session_id && pending.instance_id == instance_id =>
                {
                    guard.remove(request_id)
                }
                _ => None,
            }
        };
        let Some(pending) = pending else {
            return Ok(false);
        };
        let result = pending.plan.encode_response(raw_response);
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

            let (question_dto, field_plan) =
                build_question_and_plan(key, schema, other_key, &req.message);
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

impl ElicitationPlan {
    /// Encode Archimedes' `AskResponsePayload` into an ACP `elicitation/create`
    /// JSON-RPC `result` object (`{ action: "accept", content }` or `{ action: "cancel" }`).
    pub fn encode_response(&self, raw_response: &Value) -> Value {
        let cancelled = raw_response
            .get("cancelled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if cancelled {
            return elicitation_cancelled_result();
        }
        let Some(results) = raw_response.get("results").and_then(Value::as_array) else {
            return elicitation_cancelled_result();
        };

        let by_id: HashMap<&str, &Value> = results
            .iter()
            .filter_map(|r| r.get("id").and_then(Value::as_str).map(|id| (id, r)))
            .collect();

        let mut content = Map::new();
        for field in &self.fields {
            let Some(entry) = by_id.get(field.key.as_str()) else {
                continue;
            };
            let selected: Vec<&str> = entry
                .get("selectedOptions")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let custom_input = entry
                .get("customInput")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());

            match &field.kind {
                ElicitationFieldKind::SingleSelect { options } => {
                    let mut note_from_selection: Option<String> = None;
                    if let Some(first) = selected.first() {
                        if let Some((wire_val, note)) = match_option(options, first) {
                            content.insert(field.key.clone(), wire_val);
                            note_from_selection = note;
                        } else if field.other_key.is_none() {
                            content.insert(field.key.clone(), Value::String((*first).to_string()));
                        } else {
                            note_from_selection = Some((*first).to_string());
                        }
                    }
                    let combined_other =
                        join_non_empty(custom_input, note_from_selection.as_deref());
                    if let Some(other_text) = combined_other {
                        if let Some(other_key) = &field.other_key {
                            content.insert(other_key.clone(), Value::String(other_text));
                        } else if !content.contains_key(&field.key) {
                            content.insert(field.key.clone(), Value::String(other_text));
                        }
                    }
                }
                ElicitationFieldKind::MultiSelect { options } => {
                    let mut mapped: Vec<Value> = Vec::new();
                    let mut notes: Vec<String> = Vec::new();
                    for sel in &selected {
                        if let Some((wire_val, note)) = match_option(options, sel) {
                            mapped.push(wire_val);
                            if let Some(n) = note {
                                notes.push(n);
                            }
                        } else {
                            notes.push((*sel).to_string());
                        }
                    }
                    if !mapped.is_empty() {
                        content.insert(field.key.clone(), Value::Array(mapped));
                    }
                    let notes_joined = if notes.is_empty() {
                        None
                    } else {
                        Some(notes.join(" — "))
                    };
                    let combined_other = join_non_empty(custom_input, notes_joined.as_deref());
                    if let Some(other_text) = combined_other {
                        if let Some(other_key) = &field.other_key {
                            content.insert(other_key.clone(), Value::String(other_text));
                        }
                    }
                }
                ElicitationFieldKind::Boolean => {
                    let answer = selected
                        .first()
                        .copied()
                        .or(custom_input)
                        .map(|s| s.trim().to_ascii_lowercase());
                    if let Some(ans) = answer {
                        let bool_val = ans.starts_with("yes") || ans == "true";
                        content.insert(field.key.clone(), Value::Bool(bool_val));
                    }
                }
                ElicitationFieldKind::FreeText => {
                    let text = custom_input.or_else(|| selected.first().copied());
                    if let Some(t) = text {
                        content.insert(field.key.clone(), Value::String(t.to_string()));
                    }
                }
                ElicitationFieldKind::Integer => {
                    let raw = custom_input.or_else(|| selected.first().copied());
                    if let Some(t) = raw {
                        if let Ok(n) = t.trim().parse::<i64>() {
                            content.insert(field.key.clone(), json!(n));
                        } else {
                            content.insert(field.key.clone(), Value::String(t.to_string()));
                        }
                    }
                }
                ElicitationFieldKind::Number => {
                    let raw = custom_input.or_else(|| selected.first().copied());
                    if let Some(t) = raw {
                        if let Ok(n) = t.trim().parse::<f64>() {
                            if n.is_finite() {
                                content.insert(field.key.clone(), json!(n));
                            } else {
                                content.insert(field.key.clone(), Value::String(t.to_string()));
                            }
                        } else {
                            content.insert(field.key.clone(), Value::String(t.to_string()));
                        }
                    }
                }
            }
        }

        elicitation_accepted_result(content)
    }
}

fn join_non_empty(a: Option<&str>, b: Option<&str>) -> Option<String> {
    match (a.filter(|s| !s.is_empty()), b.filter(|s| !s.is_empty())) {
        (Some(x), Some(y)) => Some(format!("{x} — {y}")),
        (Some(x), None) => Some(x.to_string()),
        (None, Some(y)) => Some(y.to_string()),
        (None, None) => None,
    }
}

/// Match an `AskQuestionCard` selected option string back to its schema wire value.
///
/// `AskQuestionCard` formats a single selected option with an inline note as
/// `"<label> - <note>"`; we check exact matches first and then prefix matches.
fn match_option(options: &[ElicitationOption], selected: &str) -> Option<(Value, Option<String>)> {
    if let Some(opt) = options.iter().find(|o| o.label == selected) {
        return Some((opt.wire_value.clone(), None));
    }
    // Check longest-label prefix first to avoid ambiguous short prefixes.
    let mut best: Option<(&ElicitationOption, &str)> = None;
    for opt in options {
        if let Some(rest) = selected.strip_prefix(&opt.label) {
            if let Some(note) = rest.strip_prefix(" - ") {
                if best.is_none_or(|(prev, _)| opt.label.len() > prev.label.len()) {
                    best = Some((opt, note));
                }
            }
        }
    }
    best.map(|(opt, note)| {
        let trimmed = note.trim();
        let note_opt = (!trimmed.is_empty()).then(|| trimmed.to_string());
        (opt.wire_value.clone(), note_opt)
    })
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

    let (kind, options_json, multi, recommended) = if !multi_opts.is_empty() {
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
            kind,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_agy_ask_question_schema_and_roundtrips_answers() {
        // Exact wire shape emitted by `agy acp` 1.6.6 for `ask_question`.
        let req: AcpElicitationRequest = serde_json::from_value(json!({
            "sessionId": "ext-1",
            "toolCallId": "call_123",
            "mode": "form",
            "message": "The agent has 2 questions.",
            "requestedSchema": {
                "type": "object",
                "properties": {
                    "q1": {
                        "type": "string",
                        "title": "Pick a color",
                        "oneOf": [
                            { "const": "1", "title": "(Recommended) Red" },
                            { "const": "2", "title": "Blue" }
                        ]
                    },
                    "q1_other": {
                        "type": "string",
                        "title": "Other",
                        "description": "Optional free-form answer to: Pick a color"
                    },
                    "q2": {
                        "type": "array",
                        "title": "Pick toppings",
                        "items": {
                            "anyOf": [
                                { "const": "1", "title": "Cheese" },
                                { "const": "2", "title": "Pepperoni" }
                            ]
                        }
                    },
                    "q2_other": {
                        "type": "string",
                        "title": "Other",
                        "description": "Optional free-form answer to: Pick toppings"
                    }
                }
            }
        }))
        .unwrap();

        let (payload, plan) = translate_elicitation_request("arch-1", "acp-ask-1", &req).unwrap();
        assert_eq!(payload["sessionId"], "arch-1");
        assert_eq!(payload["requestId"], "acp-ask-1");
        assert_eq!(payload["method"], "ask");
        assert_eq!(payload["source"], "acp");
        assert!(payload.get("toolCallId").is_none());

        let questions = payload["params"]["questions"].as_array().unwrap();
        assert_eq!(questions.len(), 2, "q1_other and q2_other must be folded");
        assert_eq!(questions[0]["id"], "q1");
        assert_eq!(questions[0]["question"], "Pick a color");
        assert_eq!(questions[0]["multi"], false);
        assert_eq!(questions[0]["recommended"], 0);
        assert_eq!(
            questions[0]["options"],
            json!([{ "label": "Red" }, { "label": "Blue" }])
        );
        assert_eq!(questions[1]["id"], "q2");
        assert_eq!(questions[1]["question"], "Pick toppings");
        assert_eq!(questions[1]["multi"], true);
        assert_eq!(
            questions[1]["options"],
            json!([{ "label": "Cheese" }, { "label": "Pepperoni" }])
        );

        // User chooses Red + inline note for q1, and Cheese + Pepperoni + Other "Olives" for q2.
        let encoded = plan.encode_response(&json!({
            "cancelled": false,
            "results": [
                { "id": "q1", "selectedOptions": ["Red - bright crimson"] },
                { "id": "q2", "selectedOptions": ["Cheese", "Pepperoni"], "customInput": "Olives" }
            ]
        }));
        assert_eq!(
            encoded,
            json!({
                "action": "accept",
                "content": {
                    "q1": "1",
                    "q1_other": "bright crimson",
                    "q2": ["1", "2"],
                    "q2_other": "Olives"
                }
            })
        );

        // User picks Other-only on q1.
        let encoded_other = plan.encode_response(&json!({
            "cancelled": false,
            "results": [
                { "id": "q1", "selectedOptions": [], "customInput": "Purple" }
            ]
        }));
        assert_eq!(
            encoded_other,
            json!({
                "action": "accept",
                "content": {
                    "q1_other": "Purple"
                }
            })
        );

        // User cancels.
        assert_eq!(
            plan.encode_response(&json!({ "cancelled": true, "results": [] })),
            json!({ "action": "cancel" })
        );
    }

    #[test]
    fn natural_key_order_keeps_q2_before_q10() {
        let req: AcpElicitationRequest = serde_json::from_value(json!({
            "mode": "form",
            "message": "Questions",
            "requestedSchema": {
                "type": "object",
                "properties": {
                    "q10": { "type": "string", "title": "Tenth" },
                    "q2": { "type": "string", "title": "Second" },
                    "q1": { "type": "string", "title": "First" }
                }
            }
        }))
        .unwrap();
        let (payload, _) = translate_elicitation_request("s1", "r1", &req).unwrap();
        let ids: Vec<&str> = payload["params"]["questions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|q| q["id"].as_str())
            .collect();
        assert_eq!(ids, vec!["q1", "q2", "q10"]);
    }

    #[test]
    fn rejects_non_form_mode_and_supports_generic_scalar_fields() {
        let url_req: AcpElicitationRequest = serde_json::from_value(json!({
            "mode": "url",
            "message": "Open OAuth",
            "url": "https://example.com"
        }))
        .unwrap();
        assert!(translate_elicitation_request("s1", "r1", &url_req).is_err());

        let generic: AcpElicitationRequest = serde_json::from_value(json!({
            "mode": "form",
            "message": "Configure",
            "requestedSchema": {
                "type": "object",
                "properties": {
                    "confirm": { "type": "boolean", "title": "Proceed?" },
                    "count": { "type": "integer", "title": "Retries" },
                    "username": { "type": "string", "title": "GitHub handle" }
                }
            }
        }))
        .unwrap();
        let (_, plan) = translate_elicitation_request("s1", "r2", &generic).unwrap();
        let encoded = plan.encode_response(&json!({
            "cancelled": false,
            "results": [
                { "id": "confirm", "selectedOptions": ["Yes"] },
                { "id": "count", "selectedOptions": [], "customInput": "3" },
                { "id": "username", "selectedOptions": [], "customInput": "octocat" }
            ]
        }));
        assert_eq!(
            encoded,
            json!({
                "action": "accept",
                "content": {
                    "confirm": true,
                    "count": 3,
                    "username": "octocat"
                }
            })
        );
    }
}
