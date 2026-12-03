//! Single-turn tool-less LLM completion helper for inline Mail AI quick actions.
//!
//! Lives in its own child module of `agent::session` rather than extending
//! baselined `naming.rs` (2007/2007), while following the exact same
//! `effective_catalog` + `provider_factory` + `ModelRequest` + bounded
//! `ProviderEvent::TextDelta` stream-drain pattern.

use std::time::Duration;

use futures_util::StreamExt;

use crate::agent::errors::SessionError;
use crate::agent::harness::provider::{
    ChatMessage, ChatRole, FinishReason, MessageContent, ModelOptions, ModelRequest, ProviderEvent,
};
use crate::agent::harness::ModelKey;
use crate::config::load_settings;

use super::{resolve_composed_model, resolve_native_model, SessionManager};

impl SessionManager {
    /// Runs a single-turn, tool-less completion against the resolved model and
    /// returns the collected assistant text.
    pub async fn run_single_turn(
        &self,
        system_prompt: &str,
        user_prompt: &str,
        model_override: Option<&str>,
        session_tag: &str,
        timeout: Duration,
    ) -> Result<String, SessionError> {
        self.run_single_turn_with_model_id(
            system_prompt,
            user_prompt,
            model_override,
            session_tag,
            timeout,
        )
        .await
        .map(|(text, _)| text)
    }

    /// Runs a single-turn, tool-less completion and returns
    /// `(response_text, resolved_model_label)` so callers like
    /// `mail_translate_message` can accurately report `model_used`.
    pub async fn run_single_turn_with_model_id(
        &self,
        system_prompt: &str,
        user_prompt: &str,
        model_override: Option<&str>,
        session_tag: &str,
        timeout: Duration,
    ) -> Result<(String, String), SessionError> {
        let catalog = self.effective_catalog(None, true).await;
        let settings = load_settings(&self.config_dir);
        let model = match model_override.map(str::trim).filter(|k| !k.is_empty()) {
            Some(key) => resolve_composed_model(&catalog, key)
                .or_else(|| catalog.models.iter().find(|m| m.id == key).cloned())
                .unwrap_or(resolve_native_model(&catalog, &settings.default_model)?),
            None => resolve_native_model(&catalog, &settings.default_model)?,
        };
        let model_label = ModelKey::from(&model).to_string();
        if model.api_key.is_empty() {
            return Err(SessionError::Command {
                error: format!("no configured API key for model `{model_label}`"),
            });
        }

        let mut messages = Vec::with_capacity(2);
        if !system_prompt.trim().is_empty() {
            messages.push(ChatMessage {
                role: ChatRole::System,
                content: MessageContent::Text(system_prompt.to_string()),
                tool_call_id: None,
                tool_calls: None,
            });
        }
        messages.push(ChatMessage {
            role: ChatRole::User,
            content: MessageContent::Text(user_prompt.to_string()),
            tool_call_id: None,
            tool_calls: None,
        });

        let request = ModelRequest {
            model: model.id.clone(),
            messages,
            tools: Vec::new(),
            options: ModelOptions {
                temperature: Some(0.0),
                max_tokens: None,
                reasoning_effort: None,
                stream: true,
            },
            session_id: Some(format!("mail-{session_tag}")),
        };

        let provider = (self.provider_factory)(&model);
        let mut stream = provider
            .complete(&request)
            .await
            .map_err(|e| SessionError::Command {
                error: e.to_string(),
            })?;

        let mut text = String::new();
        let drained = tokio::time::timeout(timeout, async {
            while let Some(event) = stream.next().await {
                match event {
                    ProviderEvent::TextDelta(delta) => text.push_str(&delta),
                    ProviderEvent::Done(finish) => return Ok(finish),
                    ProviderEvent::Error(e) => {
                        return Err(SessionError::Command {
                            error: e.to_string(),
                        });
                    }
                    _ => {}
                }
            }
            Err(SessionError::Command {
                error: "single-turn stream ended without a finish_reason".to_string(),
            })
        })
        .await
        .map_err(|_| SessionError::Command {
            error: format!("single-turn request timed out after {timeout:?}"),
        })??;

        if drained == FinishReason::Error {
            return Err(SessionError::Command {
                error: "single-turn provider finished with error".to_string(),
            });
        }

        Ok((text, model_label))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use futures_util::stream::{self, BoxStream};
    use tempfile::TempDir;

    use crate::agent::harness::provider::{
        ChatRole, FinishReason, ModelRequest, Provider, ProviderError, ProviderEvent,
    };
    use crate::agent::harness::{Model, ModelCatalog};
    use crate::agent::SessionManager;

    struct ScriptedProvider {
        chunks: Vec<ProviderEvent>,
        delay: Option<Duration>,
        seen: Arc<Mutex<Vec<ModelRequest>>>,
    }

    #[async_trait::async_trait]
    impl Provider for ScriptedProvider {
        async fn complete(
            &self,
            req: &ModelRequest,
        ) -> Result<BoxStream<'static, ProviderEvent>, ProviderError> {
            self.seen.lock().unwrap().push(req.clone());
            let chunks = self.chunks.clone();
            let delay = self.delay;
            let s = stream::unfold(
                (chunks.into_iter(), delay),
                |(mut iter, delay)| async move {
                    if let Some(d) = delay {
                        tokio::time::sleep(d).await;
                    }
                    iter.next().map(|evt| (evt, (iter, None)))
                },
            );
            Ok(Box::pin(s))
        }
    }

    fn two_model_catalog() -> ModelCatalog {
        let mk = |id: &str| Model {
            id: id.to_string(),
            provider: "fake".to_string(),
            base_url: "http://fake".to_string(),
            api_key: "sk-test".to_string(),
            context_window: 128_000,
            cost_per_mtok_in: 0.0,
            cost_per_mtok_out: 0.0,
            supports_tools: true,
            supports_thinking: false,
            thinking_levels: Vec::new(),
            api: Some("openai-completions".to_string()),
        };
        ModelCatalog {
            models: vec![mk("default-model"), mk("fast-translate")],
            default_model: Some("fake/default-model".to_string()),
            compaction: crate::agent::harness::catalog::CompactionConfig::default(),
        }
    }

    #[tokio::test]
    async fn run_single_turn_drains_text_deltas_and_honors_model_override_and_session_tag() {
        let dir = TempDir::new().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = seen.clone();

        let mut sm = SessionManager::new(dir.path().to_path_buf());
        sm.set_catalog(two_model_catalog());
        sm.set_provider_factory(move |_m: &Model| {
            Box::new(ScriptedProvider {
                chunks: vec![
                    ProviderEvent::TextDelta("{\"ok\":".into()),
                    ProviderEvent::TextDelta("true}".into()),
                    ProviderEvent::Done(FinishReason::Stop),
                ],
                delay: None,
                seen: seen_clone.clone(),
            })
        });

        let (text, model_used) = sm
            .run_single_turn_with_model_id(
                "System instructions",
                "User payload",
                Some("fake/fast-translate"),
                "translate",
                Duration::from_secs(5),
            )
            .await
            .expect("single turn succeeds");

        assert_eq!(text, r#"{"ok":true}"#);
        assert_eq!(model_used, "fake/fast-translate");

        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].model, "fast-translate");
        assert!(reqs[0].tools.is_empty());
        assert!(reqs[0].options.stream);
        assert_eq!(reqs[0].session_id.as_deref(), Some("mail-translate"));
        assert_eq!(reqs[0].messages.len(), 2);
        assert_eq!(reqs[0].messages[0].role, ChatRole::System);
        assert_eq!(reqs[0].messages[1].role, ChatRole::User);
    }

    #[tokio::test]
    async fn run_single_turn_errors_on_timeout_and_provider_error() {
        let dir = TempDir::new().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = seen.clone();

        let mut sm = SessionManager::new(dir.path().to_path_buf());
        sm.set_catalog(two_model_catalog());
        sm.set_provider_factory(move |_m: &Model| {
            Box::new(ScriptedProvider {
                chunks: vec![ProviderEvent::Done(FinishReason::Stop)],
                delay: Some(Duration::from_millis(250)),
                seen: seen_clone.clone(),
            })
        });

        let err = sm
            .run_single_turn("sys", "user", None, "slow", Duration::from_millis(25))
            .await
            .expect_err("timeout must error");
        assert!(err.to_string().to_lowercase().contains("timed out"));

        let seen2 = Arc::new(Mutex::new(Vec::new()));
        let mut sm2 = SessionManager::new(dir.path().to_path_buf());
        sm2.set_catalog(two_model_catalog());
        sm2.set_provider_factory(move |_m: &Model| {
            Box::new(ScriptedProvider {
                chunks: vec![ProviderEvent::Error(ProviderError::Fatal(
                    "upstream 502".into(),
                ))],
                delay: None,
                seen: seen2.clone(),
            })
        });
        let err2 = sm2
            .run_single_turn("sys", "user", None, "err", Duration::from_secs(5))
            .await
            .expect_err("provider error must surface");
        assert!(err2.to_string().contains("502"));
    }
}
