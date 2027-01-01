use super::*;
use crate::events::CompactionReason;
use crate::harness::catalog::{CompactionConfig, Model};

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
    ));
    assert!(should_use_custom_threshold_policy(
        CompactionReason::Threshold,
        true,
    ));
    assert!(!should_use_custom_threshold_policy(
        CompactionReason::Manual,
        true,
    ));
}

#[test]
fn auto_compact_threshold_treats_the_setting_as_context_headroom() {
    assert_eq!(
        auto_compact_threshold_with_override(512_000, Some(64_000)),
        448_000
    );
    assert_eq!(
        auto_compact_threshold_with_override(128_000, Some(96_000)),
        32_000
    );
    assert_eq!(auto_compact_threshold_with_override(512_000, None), 480_000);
}

#[test]
fn compactor_compacts_at_exactly_the_configured_headroom() {
    let model = model_with(Some(8_192), 128_000, None, &[]);
    let mut compactor = Compactor::for_model(
        CompactionConfig {
            threshold_tokens: Some(32_000),
            ..CompactionConfig::default()
        },
        &model,
    );

    compactor.record_usage(
        &crate::harness::provider::Usage {
            input_tokens: 96_000,
            output_tokens: 0,
        },
        &[],
    );
    assert!(compactor.should_compact());

    compactor.record_usage(
        &crate::harness::provider::Usage {
            input_tokens: 95_999,
            output_tokens: 0,
        },
        &[],
    );
    assert!(!compactor.should_compact());
}

#[test]
fn compactor_defaults_to_32k_tokens_of_headroom() {
    let model = model_with(Some(8_192), 128_000, None, &[]);
    let mut compactor = Compactor::for_model(CompactionConfig::default(), &model);
    assert_eq!(compactor.config().threshold_tokens, Some(32_000));

    compactor.record_usage(
        &crate::harness::provider::Usage {
            input_tokens: 96_000,
            output_tokens: 0,
        },
        &[],
    );
    assert!(compactor.should_compact());

    compactor.record_usage(
        &crate::harness::provider::Usage {
            input_tokens: 95_999,
            output_tokens: 0,
        },
        &[],
    );
    assert!(!compactor.should_compact());
}

#[test]
fn a_headroom_larger_than_the_window_clamps_the_target_to_a_viable_minimum() {
    // A 1,000-token window with a 32,000-token headroom would saturate the
    // target to 0. The clamp keeps the target at MIN_AUTO_COMPACT_TARGET_TOKENS
    // (100), so the trigger is context >= 100.
    let model = model_with(Some(8_192), 1_000, None, &[]);
    let mut compactor = Compactor::for_model(
        CompactionConfig {
            threshold_tokens: Some(32_000),
            ..CompactionConfig::default()
        },
        &model,
    );

    assert_eq!(compactor.context_tokens(), 0);
    assert!(!compactor.should_compact());

    compactor.record_usage(
        &crate::harness::provider::Usage {
            input_tokens: 1,
            output_tokens: 0,
        },
        &[],
    );
    assert_eq!(compactor.context_tokens(), 1);
    assert!(!compactor.should_compact(), "1 < 100 (the clamped target)");

    compactor.record_usage(
        &crate::harness::provider::Usage {
            input_tokens: 100,
            output_tokens: 0,
        },
        &[],
    );
    assert_eq!(compactor.context_tokens(), 100);
    assert!(
        compactor.should_compact(),
        "100 >= 100 (the clamped target)"
    );
}

#[test]
fn a_null_threshold_means_the_default_headroom_not_no_compaction() {
    assert_eq!(auto_compact_threshold_with_override(128_000, None), 96_000);
}

#[test]
fn clamp_auto_compact_headroom_keeps_the_target_viable() {
    use crate::harness::compact_policy::{
        clamp_auto_compact_headroom, MIN_AUTO_COMPACT_TARGET_TOKENS,
    };

    // Large window: headroom within bounds is untouched.
    assert_eq!(clamp_auto_compact_headroom(128_000, 32_000), 32_000);
    // Large window: headroom at the boundary is untouched.
    assert_eq!(clamp_auto_compact_headroom(128_000, 127_900), 127_900);
    // Large window: headroom above the boundary is clamped to leave
    // MIN_AUTO_COMPACT_TARGET_TOKENS (100).
    assert_eq!(clamp_auto_compact_headroom(128_000, 128_000), 127_900);
    assert_eq!(clamp_auto_compact_headroom(128_000, 999_999), 127_900);

    // Small window (1,000 > 2 * 100): the minimum target is MIN_TARGET
    // (100), so the maximum headroom is 900.
    assert_eq!(clamp_auto_compact_headroom(1_000, 32_000), 900);
    assert_eq!(clamp_auto_compact_headroom(1_000, 900), 900);
    assert_eq!(clamp_auto_compact_headroom(1_000, 899), 899);

    // Degenerate window (50 tokens): minimum target is half (25).
    assert_eq!(clamp_auto_compact_headroom(50, 50), 25);
    assert_eq!(clamp_auto_compact_headroom(50, 25), 25);

    // The minimum target constant.
    assert_eq!(MIN_AUTO_COMPACT_TARGET_TOKENS, 100);
    assert_eq!(
        clamp_auto_compact_headroom(512_000, 511_900),
        511_900,
        "a 100-token target on a 512k window is viable, no clamping"
    );
    assert_eq!(
        clamp_auto_compact_headroom(512_000, 511_901),
        511_900,
        "one token more is clamped to leave exactly 100"
    );
}
