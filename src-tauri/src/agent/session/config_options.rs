//! Model resolution, capability envelope, and `configOptions` synthesis for
//! `SessionManager` (shared by native Fulcrum sessions and external ACP
//! sessions).

use serde_json::{json, Value};

use crate::agent::errors::SessionError;
use crate::agent::harness::{Model, ModelCatalog, ModelKey};

use super::resolve_composed_model;

/// Resolve a session's model from `Settings.default_model`, falling through to
/// `catalog.default_model` and then the first selectable model.
pub(super) fn resolve_native_model(
    catalog: &ModelCatalog,
    settings_default: &Option<String>,
) -> Result<Model, SessionError> {
    for key in [
        settings_default.as_deref(),
        catalog.default_model.as_deref(),
    ]
    .iter()
    .flatten()
    {
        if let Some(model) = resolve_composed_model(catalog, key) {
            return Ok(model);
        }
    }
    catalog
        .selectable()
        .first()
        .copied()
        .cloned()
        .ok_or_else(|| SessionError::Command {
            error: "no models available for the native session".to_string(),
        })
}

/// Capability envelope persisted in `sessions.capabilities_json`.
pub(super) fn native_capabilities(model: &Model, thinking_level: Option<&str>) -> Value {
    let mut caps = json!({
        "native": true,
        "model": ModelKey::from(model).to_string(),
        "loadSession": true,
        "promptCapabilities": { "image": true, "audio": false, "embeddedContext": false },
    });
    if let Some(level) = thinking_level {
        caps["thinkingLevel"] = Value::String(level.to_string());
    }
    caps
}

/// Synthesize a session's unified `configOptions` (model + thinking-level
/// selectors) from the effective `ModelCatalog`.
pub(super) fn synthesize_catalog_config_options(
    catalog: &ModelCatalog,
    current: &Model,
    thinking_level: Option<&str>,
) -> Option<Vec<Value>> {
    let mut out: Vec<Value> = Vec::new();
    let options: Vec<Value> = catalog
        .selectable()
        .iter()
        .map(|m| {
            json!({
                "value": ModelKey::from(*m).to_string(),
                "name": m.id.clone(),
            })
        })
        .collect();
    out.push(json!({
        "id": "model",
        "name": "Model",
        "category": "model",
        "type": "select",
        "currentValue": ModelKey::from(current).to_string(),
        "options": options,
    }));
    if !current.thinking_levels.is_empty() {
        let options: Vec<Value> = current
            .thinking_levels
            .iter()
            .map(|s| {
                let mut name = s.clone();
                if let Some(c0) = name.chars().next() {
                    name = format!("{}{}", c0.to_uppercase(), &name[c0.len_utf8()..]);
                }
                json!({ "value": s, "name": name })
            })
            .collect();
        out.push(json!({
            "id": "thought_level",
            "name": "Thinking",
            "category": "thought_level",
            "type": "select",
            "currentValue": thinking_level.unwrap_or_default(),
            "options": options,
        }));
    }
    (!out.is_empty()).then_some(out)
}
