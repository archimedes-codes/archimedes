//! Narrow, model-specific wire compatibility quirks for OpenAI-compatible
//! Chat Completions requests.
//!
//! Kept in a small pure sibling module so `provider/openai.rs` stays under its
//! file-size baseline and every quirk is directly unit-tested.

use base64::Engine;
use serde_json::{json, Value};

use crate::provider_types::ModelOptions;

/// Strip an optional `provider/` prefix and trailing `:thinking` suffix,
/// returning a lowercased bare model id.
fn canonical_model_id(model: &str) -> String {
    let without_provider = match model.find('/') {
        Some(idx) => &model[idx + 1..],
        None => model,
    };
    let without_thinking = match without_provider.rfind(':') {
        Some(idx) => &without_provider[..idx],
        None => without_provider,
    };
    without_thinking.to_ascii_lowercase()
}

/// The GPT-5.5+ Chat-Completions quirk family (T3b / #131): OpenAI rejects
/// `reasoning_effort` alongside function tools on Chat Completions.
pub(crate) fn is_gpt_5_5_or_newer_completions_quirk(model: &str) -> bool {
    const PREFIXES: [&str; 3] = ["gpt-5.5", "gpt-5.6", "gpt-5.7"];
    let lower = model.to_ascii_lowercase();
    PREFIXES.iter().any(|p| lower.starts_with(p))
}

/// Mistral 5 Flash / Nano model identifiers (mirrors Mistral Vibe `v3.2.8`–`v3.2.9`
/// `_MISTRAL_5_IDS`): 1M context window, `low`/`high`/`max` reasoning efforts
/// (`can_turn_off = false`), and model-chosen sampling (`temperature` rejected).
pub(crate) fn is_mistral_5(model: &str) -> bool {
    const IDS: [&str; 8] = [
        "mistral-5-flash",
        "mistral-5-0-flash",
        "mistral-flash-5-0",
        "mistral-flash-5-0-2",
        "mistral-5-nano",
        "mistral-5-0-nano",
        "mistral-nano-5-0",
        "mistral-nano-5-0-2",
    ];
    let id = canonical_model_id(model);
    IDS.iter().any(|known| id == *known)
}

/// Models that pick their own sampling parameters and reject client-supplied
/// `temperature` (HTTP 400 / code 3051 on Mistral 5 Flash/Nano and Large 4).
pub(crate) fn picks_own_sampling(model: &str) -> bool {
    if is_mistral_5(model) {
        return true;
    }
    let id = canonical_model_id(model);
    matches!(id.as_str(), "mistral-large-4" | "mistral-large-4-0")
}

/// Clamp or map `reasoning_effort` to a level accepted by `model`.
///
/// Mistral 5 Nano/Flash accepts only `low`, `high`, and `max` and rejects
/// `none` / `off` / `minimal` / `medium` / `xhigh` with HTTP 400 (code 3051).
/// Other models pass through untouched.
pub(crate) fn normalize_reasoning_effort<'a>(model: &str, level: &'a str) -> &'a str {
    if !is_mistral_5(model) {
        return level;
    }
    match level.to_ascii_lowercase().as_str() {
        "off" | "none" | "minimal" | "low" => "low",
        "medium" | "high" => "high",
        "xhigh" | "max" => "max",
        _ => level,
    }
}

/// Apply `temperature`, `max_tokens`, and `reasoning_effort` to an OpenAI
/// Chat Completions body while honoring GPT-5.5+ and Mistral 5 wire quirks.
pub(crate) fn apply_openai_options(
    model: &str,
    has_tools: bool,
    options: &ModelOptions,
    body: &mut Value,
) {
    if let Some(t) = options.temperature {
        if !picks_own_sampling(model) {
            body["temperature"] = json!(t);
        }
    }
    if let Some(m) = options.max_tokens {
        body["max_tokens"] = json!(m);
    }
    let suppress_reasoning = is_gpt_5_5_or_newer_completions_quirk(model) && has_tools;
    if let Some(r) = &options.reasoning_effort {
        if !suppress_reasoning {
            body["reasoning_effort"] = json!(normalize_reasoning_effort(model, r));
        }
    }
}

/// Whether `model` belongs to the Mistral family (used to replace animated GIF
/// image parts with a request-only text placeholder).
pub(crate) fn is_mistral_model(model: &str) -> bool {
    let id = canonical_model_id(model);
    id.starts_with("mistral-")
        || id.starts_with("ministral-")
        || id.starts_with("magistral-")
        || id.starts_with("codestral-")
        || id.starts_with("devstral-")
}

/// Return `true` when `bytes` is a GIF containing more than one image frame.
pub(crate) fn is_animated_gif(bytes: &[u8]) -> bool {
    if bytes.len() < 13 || (&bytes[..6] != b"GIF87a" && &bytes[..6] != b"GIF89a") {
        return false;
    }
    let mut i = 13;
    let packed = bytes[10];
    if packed & 0x80 != 0 {
        let gct_entries = 1usize << ((packed & 0x07) + 1);
        i += 3 * gct_entries;
    }
    let mut frames = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            0x3B => break,
            0x2C => {
                frames += 1;
                if frames > 1 {
                    return true;
                }
                if i + 10 > bytes.len() {
                    break;
                }
                let local_packed = bytes[i + 9];
                i += 10;
                if local_packed & 0x80 != 0 {
                    let lct_entries = 1usize << ((local_packed & 0x07) + 1);
                    i += 3 * lct_entries;
                }
                if i >= bytes.len() {
                    break;
                }
                i += 1;
                while i < bytes.len() {
                    let sub_len = bytes[i] as usize;
                    i += 1;
                    if sub_len == 0 {
                        break;
                    }
                    i += sub_len;
                }
            }
            0x21 => {
                i += 2;
                while i < bytes.len() {
                    let sub_len = bytes[i] as usize;
                    i += 1;
                    if sub_len == 0 {
                        break;
                    }
                    i += sub_len;
                }
            }
            _ => break,
        }
    }
    false
}

/// Request-only placeholder replacement for animated GIFs on Mistral routes so
/// an animated GIF in a user attachment or MCP tool result cannot poison every
/// subsequent turn of the session.
pub(crate) fn sanitize_content_for_model(model: &str, content: Value) -> Value {
    if !is_mistral_model(model) {
        return content;
    }
    let Value::Array(parts) = content else {
        return content;
    };
    let sanitized = parts
        .into_iter()
        .map(|part| {
            let is_anim = part
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t == "image_url")
                && part
                    .get("image_url")
                    .and_then(|u| u.get("url"))
                    .and_then(Value::as_str)
                    .and_then(|url| url.strip_prefix("data:image/gif;base64,"))
                    .and_then(|b64| base64::engine::general_purpose::STANDARD.decode(b64).ok())
                    .is_some_and(|bytes| is_animated_gif(&bytes));
            if is_anim {
                json!({
                    "type": "text",
                    "text": "[Animated GIF omitted: unsupported by model]",
                })
            } else {
                part
            }
        })
        .collect();
    Value::Array(sanitized)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_gif(frames: usize) -> Vec<u8> {
        let mut out = b"GIF89a".to_vec();
        out.extend_from_slice(&[1, 0, 1, 0, 0, 0, 0]);
        for _ in 0..frames {
            out.push(0x2C);
            out.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0, 0]);
            out.push(2);
            out.push(2);
            out.extend_from_slice(&[0x4C, 0x01]);
            out.push(0);
        }
        out.push(0x3B);
        out
    }

    #[test]
    fn mistral_5_ids_and_sampling_match_all_known_aliases() {
        for id in [
            "mistral-5-nano",
            "mistral-5-0-nano",
            "mistral-nano-5-0",
            "mistral-nano-5-0-2",
            "mistral-5-flash",
            "mistral-5-0-flash",
            "mistral-flash-5-0",
            "mistral-flash-5-0-2",
            "wizards/mistral-5-nano:high",
        ] {
            assert!(is_mistral_5(id), "{id} should match mistral 5");
            assert!(picks_own_sampling(id), "{id} should suppress temperature");
        }
        assert!(picks_own_sampling("mistral-large-4"));
        assert!(!is_mistral_5("gpt-4o"));
        assert!(!picks_own_sampling("gpt-4o"));
    }

    #[test]
    fn mistral_5_clamps_unsupported_reasoning_levels() {
        assert_eq!(normalize_reasoning_effort("mistral-5-nano", "none"), "low");
        assert_eq!(normalize_reasoning_effort("mistral-5-nano", "off"), "low");
        assert_eq!(
            normalize_reasoning_effort("mistral-5-flash", "minimal"),
            "low"
        );
        assert_eq!(
            normalize_reasoning_effort("mistral-5-flash", "medium"),
            "high"
        );
        assert_eq!(normalize_reasoning_effort("mistral-5-nano", "xhigh"), "max");
        assert_eq!(normalize_reasoning_effort("mistral-5-nano", "low"), "low");
        assert_eq!(normalize_reasoning_effort("mistral-5-nano", "high"), "high");
        assert_eq!(normalize_reasoning_effort("mistral-5-nano", "max"), "max");
        assert_eq!(normalize_reasoning_effort("o3", "medium"), "medium");
        assert_eq!(normalize_reasoning_effort("o3", "none"), "none");
    }

    #[test]
    fn apply_openai_options_omits_temperature_and_clamps_reasoning_for_mistral_5() {
        let mut body = json!({});
        let opts = ModelOptions {
            temperature: Some(0.0),
            max_tokens: Some(4096),
            reasoning_effort: Some("none".to_string()),
            stream: true,
        };
        apply_openai_options("mistral-5-nano", false, &opts, &mut body);
        assert!(body.get("temperature").is_none());
        assert_eq!(body["max_tokens"], 4096);
        assert_eq!(body["reasoning_effort"], "low");

        let mut other = json!({});
        apply_openai_options("gpt-4o", false, &opts, &mut other);
        assert_eq!(other["temperature"], 0.0);
        assert_eq!(other["reasoning_effort"], "none");
    }

    #[test]
    fn animated_gif_detection_and_mistral_sanitization() {
        let static_gif = minimal_gif(1);
        let animated_gif = minimal_gif(2);
        assert!(!is_animated_gif(&static_gif));
        assert!(is_animated_gif(&animated_gif));

        let anim_b64 = base64::engine::general_purpose::STANDARD.encode(&animated_gif);
        let static_b64 = base64::engine::general_purpose::STANDARD.encode(&static_gif);
        let parts = json!([
            { "type": "image_url", "image_url": { "url": format!("data:image/gif;base64,{anim_b64}") } },
            { "type": "image_url", "image_url": { "url": format!("data:image/gif;base64,{static_b64}") } },
        ]);

        let mistral_out = sanitize_content_for_model("mistral-5-nano", parts.clone());
        assert_eq!(mistral_out[0]["type"], "text");
        assert!(mistral_out[0]["text"]
            .as_str()
            .unwrap()
            .contains("Animated GIF omitted"));
        assert_eq!(mistral_out[1]["type"], "image_url");

        let openai_out = sanitize_content_for_model("gpt-4o", parts);
        assert_eq!(openai_out[0]["type"], "image_url");
    }
}
