use super::*;
use crate::agent::acp::manager::tests::CaptureSink;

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
    let encoded = plan
        .encode_response(&json!({
            "cancelled": false,
            "results": [
                { "id": "q1", "selectedOptions": ["Red - bright crimson"] },
                { "id": "q2", "selectedOptions": ["Cheese", "Pepperoni"], "customInput": "Olives" }
            ]
        }))
        .unwrap();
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
    let encoded_other = plan
        .encode_response(&json!({
            "cancelled": false,
            "results": [
                { "id": "q1", "selectedOptions": [], "customInput": "Purple" }
            ]
        }))
        .unwrap();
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
        plan.encode_response(&json!({ "cancelled": true, "results": [] }))
            .unwrap(),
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
    let encoded = plan
        .encode_response(&json!({
            "cancelled": false,
            "results": [
                { "id": "confirm", "selectedOptions": ["Yes"] },
                { "id": "count", "selectedOptions": [], "customInput": "3" },
                { "id": "username", "selectedOptions": [], "customInput": "octocat" }
            ]
        }))
        .unwrap();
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

#[test]
fn schema_validation_rejects_invalid_answers_and_preserves_optional_skip() {
    let req: AcpElicitationRequest = serde_json::from_value(json!({
        "mode": "form",
        "message": "Deploy config",
        "requestedSchema": {
            "type": "object",
            "required": ["env", "retries"],
            "properties": {
                "env": {
                    "type": "string",
                    "title": "Environment",
                    "enum": ["staging", "prod"]
                },
                "tags": {
                    "type": "array",
                    "title": "Tags",
                    "items": { "enum": ["fast", "canary"] }
                },
                "retries": {
                    "type": "integer",
                    "title": "Retries"
                },
                "comment": {
                    "type": "string",
                    "title": "Optional comment"
                }
            }
        }
    }))
    .unwrap();

    let (payload, plan) = translate_elicitation_request("s1", "r3", &req).unwrap();
    let qs = payload["params"]["questions"].as_array().unwrap();
    let comment_q = qs.iter().find(|q| q["id"] == "comment").unwrap();
    assert_eq!(
        comment_q["options"],
        json!([{ "label": OPTIONAL_SKIP_LABEL }])
    );
    let env_q = qs.iter().find(|q| q["id"] == "env").unwrap();
    assert_eq!(
        env_q["options"],
        json!([{ "label": "staging" }, { "label": "prod" }])
    );

    // 1. Custom free-form text on enum without `_other` must fail.
    assert!(plan
        .encode_response(&json!({
            "cancelled": false,
            "results": [
                { "id": "env", "selectedOptions": [], "customInput": "dev" },
                { "id": "retries", "selectedOptions": [], "customInput": "2" }
            ]
        }))
        .is_err());

    // 2. Custom free-form text on multi-select without `_other` must fail.
    assert!(plan
        .encode_response(&json!({
            "cancelled": false,
            "results": [
                { "id": "env", "selectedOptions": ["prod"] },
                { "id": "tags", "selectedOptions": ["fast"], "customInput": "bogus" },
                { "id": "retries", "selectedOptions": [], "customInput": "2" }
            ]
        }))
        .is_err());

    // 3. Non-integer text on integer field must fail (never encode string).
    assert!(plan
        .encode_response(&json!({
            "cancelled": false,
            "results": [
                { "id": "env", "selectedOptions": ["prod"] },
                { "id": "retries", "selectedOptions": [], "customInput": "abc" }
            ]
        }))
        .is_err());

    // 4. Omitting required field fails.
    assert!(plan
        .encode_response(&json!({
            "cancelled": false,
            "results": [
                { "id": "env", "selectedOptions": ["prod"] }
            ]
        }))
        .is_err());

    // 5. Skipping optional fields omits them cleanly from `content`.
    let valid = plan
        .encode_response(&json!({
            "cancelled": false,
            "results": [
                { "id": "env", "selectedOptions": ["staging"] },
                { "id": "tags", "selectedOptions": [OPTIONAL_SKIP_LABEL] },
                { "id": "retries", "selectedOptions": [], "customInput": "3" },
                { "id": "comment", "selectedOptions": [OPTIONAL_SKIP_LABEL] }
            ]
        }))
        .unwrap();
    assert_eq!(
        valid,
        json!({
            "action": "accept",
            "content": {
                "env": "staging",
                "retries": 3
            }
        })
    );
}

#[test]
fn invalid_response_keeps_pending_elicitation_open_for_retry() {
    let mgr = AcpSessionManager::new();
    let capture_sink = Arc::new(CaptureSink::default());
    let sink: Arc<dyn EventSink> = capture_sink.clone();
    let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let responder = AcpResponder::new_for_test(json!("elic-val"), out_tx);

    handle_elicitation_request(
        "s-val",
        1,
        "req-val".to_string(),
        json!({
            "mode": "form",
            "message": "Enter retries",
            "requestedSchema": {
                "type": "object",
                "required": ["retries"],
                "properties": {
                    "retries": { "type": "integer", "title": "Retries" }
                }
            }
        }),
        responder,
        &mgr.pending_elicitations,
        &sink,
    );

    // Invalid answer fails and leaves the pending request registered.
    let err = mgr
        .respond_elicitation_for(
            "s-val",
            1,
            "req-val",
            &json!({
                "cancelled": false,
                "results": [{ "id": "retries", "selectedOptions": [], "customInput": "not-a-number" }]
            }),
        )
        .unwrap_err();
    assert!(err.to_string().contains("integer"), "err={err}");
    assert!(mgr
        .pending_elicitations
        .lock()
        .unwrap()
        .values()
        .any(|pending| pending.session_id == "s-val" && pending.instance_id == 1));
    assert!(out_rx.try_recv().is_err());

    // Valid retry succeeds and closes the request.
    let hit = mgr
        .respond_elicitation_for(
            "s-val",
            1,
            "req-val",
            &json!({
                "cancelled": false,
                "results": [{ "id": "retries", "selectedOptions": [], "customInput": "5" }]
            }),
        )
        .unwrap();
    assert!(hit);
    assert!(!mgr
        .pending_elicitations
        .lock()
        .unwrap()
        .values()
        .any(|pending| pending.session_id == "s-val" && pending.instance_id == 1));
    let line = out_rx.try_recv().unwrap();
    let parsed: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        parsed["result"],
        json!({ "action": "accept", "content": { "retries": 5 } })
    );
}
