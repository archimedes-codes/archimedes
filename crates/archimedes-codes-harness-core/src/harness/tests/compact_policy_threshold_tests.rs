use super::*;
use crate::events::CompactionReason;
use crate::harness::catalog::Model;

fn model_with(
    max_output_tokens: Option<u32>,
    context_window: u32,
    api: Option<&str>,
    thinking_levels: &[&str],
) -> Model {
    Model {
        id: "m1".to_string(),
        provider: "fake".to_string(),
        base_url: String::new(),
        api_key: String::new(),
        context_window,
        max_output_tokens,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: !thinking_levels.is_empty(),
        thinking_levels: thinking_levels.iter().map(|s| s.to_string()).collect(),
        api: api.map(str::to_string),
    }
}

#[test]
fn a_custom_threshold_bounds_the_summary_policy() {
    let model = model_with(Some(512_000), 512_000, Some("openai-completions"), &[]);
    let policy = custom_threshold_summary_policy(&model, 64_000);
    assert_eq!(policy.wire_max_tokens, Some(8_192));
    assert_eq!(policy.input_reserve_tokens, 8_192);
    assert_eq!(
        custom_threshold_summary_input_budget(64_000, 16_384, 8_192),
        51_712
    );
    assert_eq!(
        custom_threshold_retention_budget(20_000, 64_000, 16_384, 8_192),
        20_000
    );
    assert_eq!(
        custom_threshold_retention_budget(80_000, 64_000, 16_384, 8_192),
        51_712
    );

    let tiny = custom_threshold_summary_policy(&model, 1);
    assert_eq!(tiny.wire_max_tokens, Some(1));
    assert_eq!(custom_threshold_summary_input_budget(1, 16_384, 1), 0);
}

#[test]
fn a_custom_threshold_does_not_force_high_reasoning_into_a_bounded_summary() {
    let model = model_with(Some(512_000), 512_000, Some("openai-responses"), &["high"]);
    let policy = custom_threshold_summary_policy(&model, 64_000);
    assert_eq!(policy.wire_max_tokens, Some(8_192));
    assert_eq!(policy.reasoning_effort, None);

    let automatic = summary_output_policy(&model, model.context_window, 16_384);
    assert_eq!(automatic.reasoning_effort.as_deref(), Some("high"));
}

#[test]
fn forced_threshold_compaction_does_not_opt_into_the_custom_policy() {
    assert!(!should_use_custom_threshold_policy(
        CompactionReason::Threshold,
        false,
        Some(64_000),
    ));
    assert!(should_use_custom_threshold_policy(
        CompactionReason::Threshold,
        true,
        Some(64_000),
    ));
    assert!(!should_use_custom_threshold_policy(
        CompactionReason::Manual,
        true,
        Some(64_000),
    ));
    assert!(!should_use_custom_threshold_policy(
        CompactionReason::Threshold,
        false,
        None,
    ));
}

#[test]
fn auto_compact_threshold_supports_an_exact_token_override() {
    assert_eq!(
        auto_compact_threshold_with_override(512_000, 16_384, Some(512_000), Some(64_000)),
        64_000
    );
    assert_eq!(
        auto_compact_threshold_with_override(128_000, 16_384, None, Some(96_000)),
        96_000
    );
    assert_eq!(
        auto_compact_threshold_with_override(512_000, 16_384, Some(512_000), None),
        256_000
    );
}
