use std::path::PathBuf;

use crate::harness::{build_main_prompt, PromptContext};
use crate::worker_types::{StartEnv, StartMode};

/// Resolve the directory used for native tool execution.
///
/// The identity `cwd` remains the fallback for old envelopes and narrowed
/// tenants; a present execution directory never changes that identity value.
pub(crate) fn execution_root(env: &StartEnv) -> PathBuf {
    PathBuf::from(env.execution_cwd.as_deref().unwrap_or(&env.cwd))
}

/// Load a resumed provider transcript and, for a main-session resume whose
/// execution directory differs from its identity, rebuild the directory-dependent
/// prompt. Explicit prompts and same-directory resumes remain untouched.
pub(crate) fn resume_transcript(env: &StartEnv, loop_: &mut crate::harness::AgentLoop) {
    loop_.load_transcript(env.transcript.clone().unwrap_or_default());
    if env.mode != StartMode::Resume
        || env.system_prompt.is_some()
        || env.execution_cwd.is_none()
        || env.execution_cwd.as_deref() == Some(env.cwd.as_str())
    {
        return;
    }
    let execution_cwd = execution_root(env);
    let agent_dir = archimedes_codes_harness_coding::skills::home_dir()
        .map(|home| home.join(".pi/agent"))
        .unwrap_or_default();
    let skills = archimedes_codes_harness_coding::skills::discover_skills(Some(&execution_cwd));
    let specs = loop_.advertised_specs();
    let prompt = build_main_prompt(&PromptContext {
        cwd: &execution_cwd,
        agent_dir: &agent_dir,
        tools: &specs,
        skills: &skills,
    });
    loop_.replace_system_prompt(prompt);
}

#[cfg(test)]
mod tests {
    use super::execution_root;
    use crate::worker::core::WorkerCore;
    use crate::worker::protocol::{Inbound, Outbound};
    use crate::worker_types::{StartEnv, StartMode};
    use archimedes_codes_harness_core::catalog::{Model, ModelCatalog};
    use archimedes_codes_harness_core::test_support::ScratchDir;
    use archimedes_codes_harness_mcp::NoOpenRequester;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn model() -> Model {
        Model {
            id: "m1".to_string(),
            provider: "fake".to_string(),
            base_url: "http://fake/v1".to_string(),
            api_key: "k".to_string(),
            context_window: 100_000,
            supports_tools: true,
            api: Some("openai-completions".to_string()),
            ..Default::default()
        }
    }

    fn env() -> StartEnv {
        let model = model();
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

    #[tokio::test]
    async fn resume_preserves_explicit_prompt_same_directory_and_child_transcripts() {
        let transcript = vec![crate::harness::ChatMessage {
            role: crate::harness::ChatRole::System,
            content: crate::harness::MessageContent::Text("existing prompt".to_string()),
            tool_call_id: None,
            tool_calls: None,
        }];
        for (mode, execution_cwd, system_prompt) in [
            (StartMode::Resume, Some("/identity"), None),
            (
                StartMode::Resume,
                Some("/execution"),
                Some("explicit prompt"),
            ),
            (StartMode::FreshChild, Some("/execution"), None),
        ] {
            let env = StartEnv::from_parts(
                "s1".to_string(),
                "/identity".to_string(),
                mode,
                Some(transcript.clone()),
                model(),
                ModelCatalog {
                    models: vec![model()],
                    ..Default::default()
                },
                None,
                true,
                None,
                "/config".to_string(),
                true,
                system_prompt.map(str::to_string),
                None,
            )
            .with_execution_cwd(execution_cwd.map(str::to_string));

            let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel();
            let (mut core, _in_tx) = WorkerCore::new(out_tx, Arc::new(NoOpenRequester));
            core.handle(Inbound::from(&env)).await;

            while let Ok(frame) = out_rx.try_recv() {
                assert!(
                    !matches!(frame, Outbound::TranscriptInsert { .. }),
                    "an unchanged resume must not rewrite its persisted transcript"
                );
            }
        }
    }

    #[tokio::test]
    async fn production_default_build_loop_uses_execution_root_in_the_start_prompt() {
        let identity = ScratchDir::in_env_temp("execution-identity-", "identity");
        let execution = ScratchDir::in_env_temp("execution-root-", "execution");
        let env = StartEnv::from_parts(
            "s1".to_string(),
            identity.path().display().to_string(),
            StartMode::Fresh,
            None,
            model(),
            ModelCatalog {
                models: vec![model()],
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
        .with_execution_cwd(Some(execution.path().display().to_string()));

        let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel();
        let (mut core, _in_tx) = WorkerCore::new(out_tx, Arc::new(NoOpenRequester));
        core.handle(Inbound::from(&env)).await;

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        let prompt = loop {
            let frame = tokio::time::timeout_at(deadline, out_rx.recv())
                .await
                .expect("the production start prompt arrives")
                .expect("the outbound channel remains open");
            if let Outbound::TranscriptInsert {
                seq: 0,
                role,
                content_json,
                ..
            } = frame
            {
                if role == "system" {
                    break content_json;
                }
            }
        };
        let prompt: serde_json::Value = serde_json::from_str(&prompt).expect("transcript JSON");
        let prompt = prompt["content"].as_str().expect("system text content");
        let execution_cwd = execution.path().to_string_lossy().replace('\\', "/");
        let identity_cwd = identity.path().to_string_lossy().replace('\\', "/");
        assert!(
            prompt.contains(&format!("<cwd>\n{execution_cwd}\n</cwd>")),
            "the real default_build_loop prompt uses execution cwd: {prompt}"
        );
        assert!(
            !prompt.contains(&format!("<cwd>\n{identity_cwd}\n</cwd>")),
            "identity cwd does not replace execution cwd in the prompt: {prompt}"
        );
    }
}
