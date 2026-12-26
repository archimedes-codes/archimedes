use super::core::WorkerCore;
use super::protocol::{Inbound, Outbound};
use crate::worker_types::{StartEnv, StartMode};
use archimedes_codes_harness_core::catalog::{Model, ModelCatalog};
use archimedes_codes_harness_core::test_support::ScratchDir;
use archimedes_codes_harness_mcp::NoOpenRequester;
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
    assert!(
        prompt.contains(&format!("<cwd>\n{}\n</cwd>", execution.path().display())),
        "the real default_build_loop prompt uses execution cwd: {prompt}"
    );
    assert!(
        !prompt.contains(&format!("<cwd>\n{}\n</cwd>", identity.path().display())),
        "identity cwd does not replace execution cwd in the prompt: {prompt}"
    );
}
