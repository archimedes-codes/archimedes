use std::path::PathBuf;

use crate::worker_types::StartEnv;

/// Resolve the directory used for native tool execution.
///
/// The identity `cwd` remains the fallback for old envelopes and narrowed
/// tenants; a present execution directory never changes that identity value.
pub(crate) fn execution_root(env: &StartEnv) -> PathBuf {
    PathBuf::from(env.execution_cwd.as_deref().unwrap_or(&env.cwd))
}

#[cfg(test)]
mod tests {
    use super::execution_root;
    use crate::worker_types::{StartEnv, StartMode};
    use archimedes_codes_harness_core::catalog::{Model, ModelCatalog};
    use std::path::PathBuf;

    fn env() -> StartEnv {
        let model = Model {
            id: "m1".to_string(),
            provider: "fake".to_string(),
            base_url: "http://fake/v1".to_string(),
            api_key: "k".to_string(),
            context_window: 100_000,
            max_output_tokens: None,
            cost_per_mtok_in: 0.0,
            cost_per_mtok_out: 0.0,
            supports_tools: true,
            supports_thinking: false,
            thinking_levels: Vec::new(),
            api: Some("openai-completions".to_string()),
        };
        StartEnv::from_parts(
            "s1".to_string(),
            "/identity".to_string(),
            StartMode::Fresh,
            None,
            model.clone(),
            ModelCatalog {
                models: vec![model],
                ..Default::default()
            },
            None,
            true,
            None,
            "/config".to_string(),
            true,
            None,
            None,
        )
    }

    #[test]
    fn execution_root_prefers_execution_and_falls_back_to_identity() {
        let env = env();
        assert_eq!(execution_root(&env), PathBuf::from("/identity"));
        let env = env.with_execution_cwd(Some("/execution".to_string()));
        assert_eq!(execution_root(&env), PathBuf::from("/execution"));
        assert_eq!(env.cwd, "/identity");
    }
}
