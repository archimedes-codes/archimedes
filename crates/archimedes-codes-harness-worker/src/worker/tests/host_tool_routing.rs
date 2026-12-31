//! (ADR 0102 / issue #183 F2) `route_outbound`'s handling of the generic frame.
//!
//! A separate module because the file's own `mod tests` is the display-upsert log
//! summary's, and these are about the ROUTING table — the thing that decides whether
//! a consumer EVER sees a host tool call.
use super::*;
use crate::worker::protocol::{decode_outbound, PROTOCOL_VERSION};

/// The frame routes to its OWN event with all four fields intact — including the
/// ORIGIN, which is the field a consumer must not lose (losing it is how a reply
/// ends up addressed at the pump's delivery id, i.e. the parent's process).
#[test]
fn route_outbound_carries_a_host_tool_call_into_its_own_event() {
    let line = r#"{"type":"host-tool-call","requestId":"host-9","sessionId":"child-4","tool":"mark_ready","params":{"note":"hi"}}"#;
    let frame = decode_outbound(line).expect("the frame decodes");
    let evt = route_outbound(frame).expect("and routes to an event, not `None`");
    assert_eq!(
        evt,
        WorkerInboundEvent::HostToolCall {
            request_id: "host-9".to_string(),
            session_id: Some("child-4".to_string()),
            tool: "mark_ready".to_string(),
            params: serde_json::json!({ "note": "hi" }),
        },
        "every field rides VERBATIM — a re-keyed or dropped `session_id` here is a \
             consumer answering the wrong process (ADR 0117: a delivery address is a \
             UI-scope key, never a reply address)"
    );
}

/// The `None`-origin shape survives the routing too (an honest absence, not a
/// guessed id — the consumer must behave as it does today rather than invent one).
#[test]
fn a_host_tool_call_with_no_origin_still_routes_with_none() {
    let evt = route_outbound(Outbound::HostToolCall {
        request_id: "host-9".to_string(),
        session_id: None,
        tool: "list_board".to_string(),
        params: serde_json::json!({}),
    })
    .expect("routes");
    match evt {
        WorkerInboundEvent::HostToolCall { session_id, .. } => assert_eq!(
            session_id, None,
            "`None` stays `None` — it is not replaced by the empty string (an empty \
                 string is addressable; `None` is the honest absence)"
        ),
        other => panic!("expected `HostToolCall`, got {other:?}"),
    }
}

/// THE CONTRAST that keeps the two assertions above from being a tautology about
/// "everything routes": the two frames with no consumer-facing meaning still return
/// `None`, while the one request frame the vocabulary carries does route.
///
/// (F3) This test used to end with a second half proving the host event and the
/// task event were DISTINCT variants, and it went with `TaskRequest`. What it
/// still proves — and the reason it is not just deleted — is the negative: `Hello`
/// and `Unknown` must NEVER reach the desktop's exhaustive `route_event`, because
/// a variant added to this vocabulary for a frame the UI never sees forces both
/// consumers to account for it.
#[test]
fn hello_and_unknown_still_route_to_nothing_and_the_request_event_does() {
    assert!(
        route_outbound(Outbound::Hello {
            protocol_version: PROTOCOL_VERSION,
            client_version: env!("CARGO_PKG_VERSION").to_string(),
        })
        .is_none(),
        "`Hello` stays off the event vocabulary (it lands on the version watch)"
    );
    assert!(
        route_outbound(Outbound::Unknown {
            raw: serde_json::json!({ "type": "from-the-future" }),
        })
        .is_none(),
        "`Unknown` stays ignored — the permissive-decoder contract"
    );
    let host = route_outbound(Outbound::HostToolCall {
        request_id: "host-1".to_string(),
        session_id: None,
        tool: "mark_ready".to_string(),
        params: serde_json::json!({}),
    })
    .expect("routes");
    assert!(
        matches!(host, WorkerInboundEvent::HostToolCall { .. }),
        "and the host frame DOES route — since F3 it is the only request event the \
             vocabulary carries, so if this returns `None` the desktop's `route_event` \
             stops being able to answer a board verb at all"
    );
}
