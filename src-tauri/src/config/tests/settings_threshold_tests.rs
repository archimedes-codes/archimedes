use super::*;

#[test]
fn auto_compact_threshold_tokens_defaults_to_automatic_and_round_trips() {
    let automatic: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(automatic.auto_compact_threshold_tokens, None);

    let configured = Settings {
        auto_compact_threshold_tokens: Some(64_000),
        ..Settings::default()
    };
    let json = serde_json::to_string(&configured).unwrap();
    assert!(json.contains("\"autoCompactThresholdTokens\":64000"));
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back.auto_compact_threshold_tokens, Some(64_000));
}
