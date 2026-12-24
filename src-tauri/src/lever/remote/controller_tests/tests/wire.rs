//! Wire-format tests for SSE frames and target summaries.

use serde_json::json;

use super::super::{
    find_double_newline, parse_sse_event, summary_from_control_target, RemoteTargetSummary,
};
use crate::lever::client::control::ControlTarget;
use crate::lever::remote::events::RemoteEventFrame;

/// The byte-level delimiter scan must find `\n\n` at the right offset, including
/// when a multi-byte UTF-8 character sits immediately before the delimiter —
/// the scan operates on BYTES so a delimiter is never confused with part of a
/// character, which is exactly the corruption the per-chunk `from_utf8_lossy`
/// reader introduced.
#[test]
fn find_double_newline_locates_the_delimiter_in_raw_bytes() {
    assert_eq!(find_double_newline(b"data: x\n\n"), Some(7));
    assert_eq!(find_double_newline(b"no delimiter here"), None);
    // A multi-byte character (é = 0xC3 0xA9) directly before the delimiter.
    let mut buf = b"data: caf".to_vec();
    buf.extend_from_slice("é".as_bytes());
    buf.extend_from_slice(b"\n\n");
    let pos = find_double_newline(&buf).expect("delimiter present");
    assert_eq!(&buf[pos..], b"\n\n");
    // The bytes before the delimiter are exactly the event block, character
    // intact — no replacement characters.
    let event = String::from_utf8_lossy(&buf[..pos]);
    assert!(
        event.contains('é'),
        "the character survives intact: {event:?}"
    );
    assert!(!event.contains('\u{FFFD}'), "no replacement characters");
}

#[test]
fn parse_sse_event_extracts_a_frame_from_data_line() {
    let block = "data: {\"kind\":\"agent_start\",\"payload\":{\"sessionId\":\"s1\"}}\n\n";
    let frame = parse_sse_event(block).expect("should parse");
    assert_eq!(frame.kind, "agent_start");
    assert_eq!(frame.payload, json!({"sessionId": "s1"}));
}

#[test]
fn parse_sse_event_handles_wrapped_frame() {
    let block = "data: {\"kind\":\"turn_end\",\"payload\":{\"message\":{\"id\":\"m1\"}}}\n";
    let frame = parse_sse_event(block).expect("should parse wrapped");
    assert_eq!(frame.kind, "turn_end");
    assert_eq!(frame.payload, json!({"message": {"id": "m1"}}));
}

#[test]
fn parse_sse_event_returns_none_for_non_data_lines() {
    let block = "event: ping\nid: 123\n";
    assert!(parse_sse_event(block).is_none());
}

#[test]
fn parse_sse_event_returns_none_for_invalid_json() {
    let block = "data: not json at all\n";
    assert!(parse_sse_event(block).is_none());
}

#[test]
fn parse_sse_event_handles_multiple_data_lines() {
    // Only the first data line with valid JSON wins.
    let block = "data: {\"kind\":\"a\",\"payload\":1}\ndata: {\"kind\":\"b\",\"payload\":2}\n";
    let frame = parse_sse_event(block).expect("should parse first");
    assert_eq!(frame.kind, "a");
}

#[test]
fn remote_target_summary_serializes_camel_case() {
    let summary = RemoteTargetSummary {
        device_id: "dev-1".to_string(),
        name: "My Device".to_string(),
        lan_addrs: vec!["192.168.1.1:8080".to_string()],
        will: "offline".to_string(),
        expires_at: "2026-12-24T00:00:00Z".to_string(),
        tls_pin: None,
        is_self: false,
    };
    let value = serde_json::to_value(&summary).unwrap();
    assert!(value.get("deviceId").is_some(), "deviceId key");
    assert!(value.get("lanAddrs").is_some(), "lanAddrs key");
    assert!(value.get("isSelf").is_some(), "isSelf key");
    assert!(value.get("expiresAt").is_some(), "expiresAt key");
}

#[test]
fn remote_target_summary_deserializes_camel_case() {
    let value = json!({
        "deviceId": "dev-1",
        "name": "My Device",
        "lanAddrs": ["192.168.1.1:8080"],
        "will": "offline",
        "expiresAt": "2026-12-24T00:00:00Z",
        "isSelf": false,
    });
    let summary: RemoteTargetSummary = serde_json::from_value(value).unwrap();
    assert_eq!(summary.device_id, "dev-1");
    assert_eq!(summary.lan_addrs, vec!["192.168.1.1:8080"]);
    assert!(!summary.is_self);
}

#[test]
fn lever_target_pin_wire_is_snake_case_and_omission_is_compatible() {
    let valid = json!({
        "id": "dev-pin",
        "name": "Pinned Target",
        "expires_at": "2026-12-15T10:00:45Z",
        "will": "offline",
        "tls_spki_pin_sha256": "sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    });
    let target: ControlTarget = serde_json::from_value(valid).expect("Lever pin reads");
    assert!(target.tls_pin.is_some());
    let summary = summary_from_control_target(target);
    let rendered = serde_json::to_value(summary).expect("summary serializes");
    assert_eq!(
        rendered["tlsSpkiPinSha256"],
        "sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    );
    assert!(rendered.get("tls_spki_pin_sha256").is_none());

    let legacy: ControlTarget = serde_json::from_value(json!({
        "id": "dev-old", "name": "Old Target", "expires_at": "2026-12-15T10:00:45Z",
        "will": "offline"
    }))
    .expect("old target without a pin remains readable");
    assert!(legacy.tls_pin.is_none());
    assert!(serde_json::from_value::<ControlTarget>(json!({
        "id": "dev-null", "name": "Bad Target", "expires_at": "2026-12-15T10:00:45Z",
        "will": "offline", "tls_spki_pin_sha256": null
    }))
    .is_err());
}

/// A lever `controlTargetResponse` JSON body with LAN hints deserializes into a
/// [`ControlTarget`] and maps to a [`RemoteTargetSummary`] that CARRIES the
/// hints — nothing is hardcoded to an empty vec.
#[test]
fn control_target_with_lan_hints_maps_to_summary() {
    // lever's actual controlTargetResponse shape (handlers_control_presence.go).
    let wire = json!({
        "id": "dev_lan",
        "name": "LAN Target",
        "expires_at": "2026-12-15T10:00:45Z",
        "will": "offline",
        "lan_addrs": ["192.168.1.20:43210", "[fd00::1]:43210"]
    });
    let target: ControlTarget = serde_json::from_value(wire).expect("lever target response parses");
    let summary = summary_from_control_target(target);
    assert_eq!(summary.device_id, "dev_lan");
    assert_eq!(summary.name, "LAN Target");
    assert_eq!(
        summary.lan_addrs,
        vec![
            "192.168.1.20:43210".to_string(),
            "[fd00::1]:43210".to_string()
        ],
        "the LAN hints must reach the summary, not be replaced with Vec::new()"
    );
    assert_eq!(summary.will, "offline");
    assert_eq!(summary.expires_at, "2026-12-15T10:00:45Z");
    assert!(!summary.is_self);
}

/// A target response with no `lan_addrs` key (lever's `omitempty`) maps to an
/// empty vec, and the legacy `label` key is accepted as a name alias.
#[test]
fn control_target_without_lan_hints_maps_with_defaults() {
    let wire = json!({
        "id": "dev_plain",
        "label": "Legacy Label",
        "expires_at": "2026-12-15T10:00:45Z",
        "will": "busy"
    });
    let target: ControlTarget = serde_json::from_value(wire).expect("lever target response parses");
    let summary = summary_from_control_target(target);
    assert_eq!(summary.device_id, "dev_plain");
    assert_eq!(
        summary.name, "Legacy Label",
        "the label alias fills the name"
    );
    assert!(summary.lan_addrs.is_empty(), "an absent lan_addrs is empty");
    assert_eq!(summary.will, "busy");
    assert_eq!(summary.expires_at, "2026-12-15T10:00:45Z");
}

/// When both `name` and `label` are present, `name` wins.
#[test]
fn control_target_name_prefers_over_label() {
    let wire = json!({
        "id": "dev_both",
        "name": "Device Name",
        "label": "Legacy Label",
        "expires_at": "2026-12-15T10:00:45Z",
        "will": "shutdown"
    });
    let target: ControlTarget = serde_json::from_value(wire).expect("lever target response parses");
    let summary = summary_from_control_target(target);
    assert_eq!(summary.name, "Device Name", "name is preferred over label");
}

#[test]
fn remote_event_frame_round_trips_through_json() {
    let frame = RemoteEventFrame::new("agent_start", json!({"sessionId": "s1"}));
    let wire = frame.to_wire();
    let back: RemoteEventFrame = serde_json::from_value(wire).unwrap();
    assert_eq!(back, frame);
}

#[test]
fn remote_event_frame_to_wire_produces_kind_and_payload() {
    let frame = RemoteEventFrame::new("turn_end", json!({"message": {"id": "m1"}}));
    let wire = frame.to_wire();
    assert_eq!(wire["kind"], "turn_end");
    assert_eq!(wire["payload"]["message"]["id"], "m1");
}
