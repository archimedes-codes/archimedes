use super::*;

/// Every `Inbound` variant round-trips through `encode_line` +
/// `decode_inbound` (including the `PermissionResponse` carrying
/// `Selected { option_id: "trust-space" }` and the
/// `SubagentResult` carrying each `SubagentOutcome` variant).
#[test]
fn every_inbound_variant_round_trips() {
    let cases = vec![
        start_inbound(),
        Inbound::Prompt {
            text: "hello".to_string(),
            images: vec![],
        },
        Inbound::Config {
            model: Some(test_model()),
            thinking: Some("low".to_string()),
            clear_thinking: false,
            trusted: Some(true),
        },
        Inbound::Compact {
            instructions: Some("keep the tests".to_string()),
        },
        Inbound::CompactionUpdate {
            threshold_tokens: Some(64_000),
        },
        Inbound::CompactionUpdate {
            threshold_tokens: None,
        },
        Inbound::Abort,
        Inbound::Close,
        Inbound::PermissionResponse {
            id: "r1".to_string(),
            outcome: PermissionOutcome::Selected {
                option_id: "trust-space".to_string(),
                value: None,
            },
        },
        Inbound::PermissionResponse {
            id: "r2".to_string(),
            outcome: PermissionOutcome::Cancelled,
        },
        // The guard prompt's `allow-directory` carries the directory as
        // the outcome's `value` (the Supervisor persists it — Task 4), so
        // the NEW shape is part of the crate-wide round-trip pin.
        Inbound::PermissionResponse {
            id: "r2b".to_string(),
            outcome: PermissionOutcome::Selected {
                option_id: "allow-directory".to_string(),
                value: Some("/home/u/.pi/agent/agents".to_string()),
            },
        },
        Inbound::InteractiveResponse {
            id: "r3".to_string(),
            value: serde_json::json!({ "confirmed": true }),
        },
        Inbound::SubagentResult {
            id: "sub1".to_string(),
            outcome: SubagentOutcome::Completed {
                output: "done".to_string(),
                metrics: SubagentMetrics {
                    output: "done".to_string(),
                    input_tokens: 10,
                    output_tokens: 2,
                    cost: Some(0.001),
                    duration_ms: 42,
                },
            },
        },
        Inbound::SubagentResult {
            id: "sub2".to_string(),
            outcome: SubagentOutcome::Failed {
                reason: SubagentFailureReason::Crashed,
                error: "boom".to_string(),
                output: "partial".to_string(),
                metrics: SubagentMetrics {
                    output: "partial".to_string(),
                    input_tokens: 7,
                    output_tokens: 3,
                    cost: Some(0.0),
                    duration_ms: 99,
                },
            },
        },
        // (Fulcrum T3) The live-reload push, with all three fields set.
        Inbound::ConfigUpdate {
            file_policy: Some(archimedes_codes_harness_coding::policy::FilePolicy {
                reads: archimedes_codes_harness_coding::policy::AccessPolicy::Ask,
                writes: archimedes_codes_harness_coding::policy::AccessPolicy::Ask,
                shell: archimedes_codes_harness_coding::policy::AccessPolicy::Sandboxed,
                rules: Vec::new(),
            }),
            web: Some(archimedes_codes_harness_web::config::WebSettings {
                brave_api_key: "b".to_string(),
                ..archimedes_codes_harness_web::config::WebSettings::default()
            }),
            agent_overrides: Some(std::collections::HashMap::from([(
                "scout".to_string(),
                archimedes_codes_harness_core::config_types::AgentOverrideFields {
                    model: Some("fake/m3".to_string()),
                    thinking: Some("low".to_string()),
                    tools: Some(vec!["read".to_string()]),
                },
            )])),
            // (ADR 0140) BOTH new fields set here. This case list is a
            // `vec![]` enumerated by hand, so a field omitted from it is
            // a round-trip hole the codec would hide.
            enabled_tools: Some(vec!["read".to_string(), "write".to_string()]),
            system_prompt: Some("a rendered prompt".to_string()),
        },
        // (ADR 0102 / issue #183 F2) The generic host-tool answer. This list is
        // enumerated BY HAND — see the warning at `every_outbound_variant_round_trips`
        // — so a variant nobody added here is a coverage hole the codec would hide
        // (a `rename` typo decodes to `Unknown` and every test stays green). Both
        // `Result` arms are here, not one: the `Err` half is the one whose payload
        // type (`String`, not a `kind`-carrying enum) a reader would least expect to
        // need pinning, and `ToolResult`'s own camelCase (`isError`) lives inside the
        // `Ok` half.
        Inbound::HostToolResponse {
            request_id: "host-1".to_string(),
            result: Ok(archimedes_codes_harness_coding::tools::ToolResult::ok_text(
                "marked ready".to_string(),
                Some(serde_json::json!({ "board": { "spacePath": "/s" } })),
            )),
        },
        Inbound::HostToolResponse {
            request_id: "host-2".to_string(),
            result: Err("this session has no board host".to_string()),
        },
    ];
    for case in cases {
        let line = encode_inbound(&case);
        assert!(line.ends_with('\n'), "the frame is one JSON line");
        let decoded = decode_inbound(&line).expect("the frame decodes");
        assert_eq!(case, decoded, "the frame round-trips verbatim");
    }
}
