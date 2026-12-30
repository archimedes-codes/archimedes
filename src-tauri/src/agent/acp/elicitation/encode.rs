//! Schema-validated encoding of Archimedes' `AskResponsePayload` back into ACP
//! `elicitation/create` JSON-RPC results (`{ action: "accept", content }` or
//! `{ action: "cancel" }`).

use std::collections::HashMap;

use serde_json::{json, Map, Value};

use super::{
    elicitation_accepted_result, elicitation_cancelled_result, ElicitationFieldKind,
    ElicitationFieldPlan, ElicitationOption, ElicitationPlan, OPTIONAL_SKIP_LABEL,
};

impl ElicitationPlan {
    /// Validate and encode Archimedes' `AskResponsePayload` into an ACP
    /// `elicitation/create` JSON-RPC `result` object (`{ action: "accept", content }`
    /// or `{ action: "cancel" }`).
    ///
    /// Returns `Err(message)` when any field violates `requestedSchema` (such as
    /// free-form text on an enum with no companion `*_other` field, non-numeric
    /// text on an integer/number field, or an omitted required field).
    pub fn encode_response(&self, raw_response: &Value) -> Result<Value, String> {
        let cancelled = raw_response
            .get("cancelled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if cancelled {
            return Ok(elicitation_cancelled_result());
        }
        let Some(results) = raw_response.get("results").and_then(Value::as_array) else {
            return Ok(elicitation_cancelled_result());
        };

        let by_id: HashMap<&str, &Value> = results
            .iter()
            .filter_map(|r| r.get("id").and_then(Value::as_str).map(|id| (id, r)))
            .collect();

        let mut content = Map::new();
        for field in &self.fields {
            let Some(entry) = by_id.get(field.key.as_str()) else {
                if field.required {
                    return Err(format!("required field '{}' must be answered", field.key));
                }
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

            if field.has_skip_option
                && custom_input.is_none()
                && selected.iter().all(|s| is_skip_selection(s))
                && !selected.is_empty()
            {
                continue;
            }
            let selected: Vec<&str> = selected
                .into_iter()
                .filter(|s| !(field.has_skip_option && is_skip_selection(s)))
                .collect();

            if selected.is_empty() && custom_input.is_none() {
                if field.required {
                    return Err(format!("required field '{}' must be answered", field.key));
                }
                continue;
            }

            encode_field(field, &selected, custom_input, &mut content)?;
        }

        Ok(elicitation_accepted_result(content))
    }
}

fn is_skip_selection(selected: &str) -> bool {
    selected == OPTIONAL_SKIP_LABEL || selected.starts_with(&format!("{OPTIONAL_SKIP_LABEL} - "))
}

fn encode_field(
    field: &ElicitationFieldPlan,
    selected: &[&str],
    custom_input: Option<&str>,
    content: &mut Map<String, Value>,
) -> Result<(), String> {
    match &field.kind {
        ElicitationFieldKind::SingleSelect { options } => {
            let mut note_from_selection: Option<String> = None;
            if let Some(first) = selected.first() {
                if let Some((wire_val, note)) = match_option(options, first) {
                    if note.is_some() && field.other_key.is_none() {
                        return Err(format!(
                            "field '{}' does not accept free-form notes; pick one of the listed options",
                            field.key
                        ));
                    }
                    content.insert(field.key.clone(), wire_val);
                    note_from_selection = note;
                } else if field.other_key.is_some() {
                    note_from_selection = Some((*first).to_string());
                } else {
                    return Err(format!(
                        "field '{}' only accepts one of the listed options",
                        field.key
                    ));
                }
            }
            let combined_other = join_non_empty(custom_input, note_from_selection.as_deref());
            if let Some(other_text) = combined_other {
                if let Some(other_key) = &field.other_key {
                    content.insert(other_key.clone(), Value::String(other_text));
                } else {
                    return Err(format!(
                        "field '{}' only accepts one of the listed options (custom text is not allowed)",
                        field.key
                    ));
                }
            }
            Ok(())
        }
        ElicitationFieldKind::MultiSelect { options } => {
            let mut mapped: Vec<Value> = Vec::new();
            let mut notes: Vec<String> = Vec::new();
            for sel in selected {
                if let Some((wire_val, note)) = match_option(options, sel) {
                    if note.is_some() && field.other_key.is_none() {
                        return Err(format!(
                            "field '{}' does not accept free-form notes; pick from the listed options",
                            field.key
                        ));
                    }
                    mapped.push(wire_val);
                    if let Some(n) = note {
                        notes.push(n);
                    }
                } else if field.other_key.is_some() {
                    notes.push((*sel).to_string());
                } else {
                    return Err(format!("field '{}' only accepts listed options", field.key));
                }
            }
            if !mapped.is_empty() {
                content.insert(field.key.clone(), Value::Array(mapped));
            }
            let notes_joined = (!notes.is_empty()).then(|| notes.join(" — "));
            let combined_other = join_non_empty(custom_input, notes_joined.as_deref());
            if let Some(other_text) = combined_other {
                if let Some(other_key) = &field.other_key {
                    content.insert(other_key.clone(), Value::String(other_text));
                } else {
                    return Err(format!(
                        "field '{}' only accepts listed options (custom text is not allowed)",
                        field.key
                    ));
                }
            }
            Ok(())
        }
        ElicitationFieldKind::Boolean => {
            let raw = selected
                .first()
                .copied()
                .or(custom_input)
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();
            let val = match raw.as_str() {
                "yes" | "true" => true,
                "no" | "false" => false,
                _ => {
                    return Err(format!(
                        "field '{}' expects Yes/No (boolean), got '{raw}'",
                        field.key
                    ));
                }
            };
            content.insert(field.key.clone(), Value::Bool(val));
            Ok(())
        }
        ElicitationFieldKind::FreeText => {
            let text = custom_input.or_else(|| selected.first().copied());
            if let Some(t) = text {
                content.insert(field.key.clone(), Value::String(t.to_string()));
            }
            Ok(())
        }
        ElicitationFieldKind::Integer => {
            let raw = custom_input
                .or_else(|| selected.first().copied())
                .unwrap_or_default();
            let parsed = raw.trim().parse::<i64>().map_err(|_| {
                format!("field '{}' must be a valid integer, got '{raw}'", field.key)
            })?;
            content.insert(field.key.clone(), json!(parsed));
            Ok(())
        }
        ElicitationFieldKind::Number => {
            let raw = custom_input
                .or_else(|| selected.first().copied())
                .unwrap_or_default();
            let parsed = raw.trim().parse::<f64>().map_err(|_| {
                format!("field '{}' must be a valid number, got '{raw}'", field.key)
            })?;
            if !parsed.is_finite() {
                return Err(format!(
                    "field '{}' must be a finite number, got '{raw}'",
                    field.key
                ));
            }
            content.insert(field.key.clone(), json!(parsed));
            Ok(())
        }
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
fn match_option(options: &[ElicitationOption], selected: &str) -> Option<(Value, Option<String>)> {
    if let Some(opt) = options.iter().find(|o| o.label == selected) {
        return Some((opt.wire_value.clone(), None));
    }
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
