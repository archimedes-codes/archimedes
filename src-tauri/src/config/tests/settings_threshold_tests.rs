use super::*;

#[test]
fn auto_compact_threshold_tokens_defaults_to_32k_headroom_and_round_trips() {
    let legacy: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(legacy.auto_compact_threshold_tokens, Some(32_000));

    let explicit_null: Settings =
        serde_json::from_str(r#"{"autoCompactThresholdTokens":null}"#).unwrap();
    assert_eq!(explicit_null.auto_compact_threshold_tokens, Some(32_000));

    let configured = Settings {
        auto_compact_threshold_tokens: Some(64_000),
        ..Settings::default()
    };
    let json = serde_json::to_string(&configured).unwrap();
    assert!(json.contains("\"autoCompactThresholdTokens\":64000"));
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back.auto_compact_threshold_tokens, Some(64_000));
}
