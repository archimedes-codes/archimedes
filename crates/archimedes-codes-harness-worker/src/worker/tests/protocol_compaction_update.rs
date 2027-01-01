use super::*;

#[test]
fn compaction_update_routes_threshold_tokens_and_null_without_a_version_bump() {
    assert_eq!(PROTOCOL_VERSION, 1);
    for (line, expected) in [
        (
            r#"{"type":"compaction-update","thresholdTokens":64000}"#,
            Some(64_000),
        ),
        (
            r#"{"type":"compaction-update","thresholdTokens":null}"#,
            None,
        ),
    ] {
        match decode_inbound(line).expect("the additive frame decodes") {
            Inbound::CompactionUpdate { threshold_tokens } => {
                assert_eq!(threshold_tokens, expected);
            }
            other => panic!("expected CompactionUpdate, got {other:?}"),
        }
    }
    let encoded = encode_inbound(&Inbound::CompactionUpdate {
        threshold_tokens: Some(64_000),
    });
    assert!(encoded.contains(r#""type":"compaction-update""#));
    assert!(encoded.contains(r#""thresholdTokens":64000"#));
    assert!(!encoded.contains("threshold_tokens"));
}
