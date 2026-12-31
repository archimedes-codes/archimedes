use super::*;
use crate::harness::model_key::ModelKey;

fn full_model(id: &str, provider: &str) -> Model {
    Model {
        id: id.to_string(),
        provider: provider.to_string(),
        base_url: "https://x/v1".to_string(),
        api_key: "k".to_string(),
        context_window: DEFAULT_CONTEXT_WINDOW,
        max_output_tokens: None,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: false,
        thinking_levels: Vec::new(),
        api: Some("openai-completions".to_string()),
    }
}

#[test]
fn merge_catalog_replaces_shadowed_providers_even_with_zero_models() {
    let base = ModelCatalog {
        models: vec![full_model("a", "p"), full_model("b", "q")],
        default_model: Some("p/a".to_string()),
        ..Default::default()
    };
    let user = vec![full_model("x", "p")];
    let merged = merge_catalog(&base, &user, &["p".to_string()]);
    let mut keys: Vec<String> = merged
        .models
        .iter()
        .map(|m| ModelKey::from(m).to_string())
        .collect();
    keys.sort();
    assert_eq!(keys, vec!["p/x".to_string(), "q/b".to_string()]);
    assert_eq!(merged.default_model, None);

    let merged = merge_catalog(&base, &[], &["p".to_string()]);
    let keys: Vec<String> = merged
        .models
        .iter()
        .map(|m| ModelKey::from(m).to_string())
        .collect();
    assert_eq!(keys, vec!["q/b".to_string()]);
    assert_eq!(merged.default_model, None);
    assert_eq!(merged.compaction, base.compaction);
}

#[test]
fn merge_catalog_with_no_user_providers_is_the_base_catalog() {
    let base = ModelCatalog {
        models: vec![full_model("a", "p")],
        default_model: Some("p/a".to_string()),
        compaction: CompactionConfig {
            enabled: false,
            reserve_tokens: 1,
            keep_recent_tokens: 2,
            threshold_tokens: None,
        },
    };
    let merged = merge_catalog(&base, &[], &[]);
    assert_eq!(merged, base);
}
