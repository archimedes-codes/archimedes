use std::io::Write;

use crate::worker::protocol::{stamp_outbound, Inbound, Outbound};

pub(super) fn emit_config_update_ack<W: Write>(
    stdout: &mut W,
    frame_seq: &std::sync::atomic::AtomicU64,
    session_id: &str,
    message: Inbound,
) {
    let Inbound::ConfigUpdate {
        file_policy,
        web,
        agent_overrides,
        enabled_tools,
        system_prompt,
    } = message
    else {
        return;
    };
    let mut payload = serde_json::json!({ "sessionId": session_id });
    if let Some(value) = file_policy {
        payload["filePolicy"] = serde_json::to_value(value).unwrap_or_default();
    }
    if let Some(value) = web {
        payload["web"] = serde_json::to_value(value).unwrap_or_default();
    }
    if let Some(value) = agent_overrides {
        payload["agentOverrides"] = serde_json::to_value(value).unwrap_or_default();
    }
    if let Some(value) = enabled_tools {
        payload["enabledTools"] = serde_json::to_value(value).unwrap_or_default();
    }
    if let Some(value) = system_prompt {
        payload["systemPrompt"] = serde_json::to_value(value).unwrap_or_default();
    }
    emit(stdout, frame_seq, "config-update-ack", payload);
}

pub(super) fn emit_compaction_update_ack<W: Write>(
    stdout: &mut W,
    frame_seq: &std::sync::atomic::AtomicU64,
    session_id: &str,
    threshold_tokens: Option<u32>,
) {
    emit(
        stdout,
        frame_seq,
        "compaction-update-ack",
        serde_json::json!({
            "sessionId": session_id,
            "thresholdTokens": threshold_tokens,
        }),
    );
}

fn emit<W: Write>(
    stdout: &mut W,
    frame_seq: &std::sync::atomic::AtomicU64,
    event: &str,
    payload: serde_json::Value,
) {
    let line = stamp_outbound(
        frame_seq,
        &Outbound::SinkFrame {
            event: event.to_string(),
            payload,
        },
    );
    let _ = stdout.write_all(line.as_bytes());
    let _ = stdout.flush();
}
