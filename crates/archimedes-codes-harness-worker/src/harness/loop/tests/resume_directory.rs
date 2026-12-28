use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::super::*;
use super::support::*;
use crate::worker::execution::resume_transcript;
use crate::worker_types::{StartEnv, StartMode};
use archimedes_codes_harness_core::test_support::ScratchDir;

fn resume_env(
    identity: &std::path::Path,
    execution: &std::path::Path,
    transcript: Vec<ChatMessage>,
) -> StartEnv {
    let model = fake_model("m1");
    StartEnv::from_parts(
        "s1".to_string(),
        identity.display().to_string(),
        StartMode::Resume,
        Some(transcript),
        model.clone(),
        crate::harness::ModelCatalog {
            models: vec![model.clone()],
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
    .with_execution_cwd(Some(execution.display().to_string()))
}

#[tokio::test]
async fn resume_rebuilds_the_directory_prompt_without_losing_transcript_context() {
    let identity = ScratchDir::in_env_temp("execution-resume-identity-", "identity");
    let execution = ScratchDir::in_env_temp("execution-resume-root-", "execution");
    std::fs::write(
        identity.path().join("AGENTS.md"),
        "old identity instructions",
    )
    .expect("old project instructions");
    std::fs::write(
        execution.path().join("AGENTS.md"),
        "new execution instructions",
    )
    .expect("new project instructions");
    let transcript = vec![
        ChatMessage {
            role: ChatRole::System,
            content: MessageContent::Text("old identity prompt".to_string()),
            tool_call_id: None,
            tool_calls: None,
        },
        ChatMessage {
            role: ChatRole::User,
            content: MessageContent::Text("keep this conversation".to_string()),
            tool_call_id: None,
            tool_calls: None,
        },
    ];
    let env = resume_env(identity.path(), execution.path(), transcript.clone());

    let (provider, _calls) = ScriptedProvider::new(vec![Some(Vec::new())]);
    let (_space, mut loop_, db) = build_loop_with_db(
        Box::new(provider),
        mpsc::unbounded_channel().0,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
        vec![fake_model("m1")],
        None,
    );
    resume_transcript(&env, &mut loop_);

    assert_eq!(loop_.messages.len(), transcript.len());
    assert!(matches!(
        &loop_.messages[1],
        ChatMessage {
            role: ChatRole::User,
            content: MessageContent::Text(text),
            ..
        } if text == "keep this conversation"
    ));
    let prompt = match &loop_.messages[0].content {
        MessageContent::Text(text) => text,
        other => panic!("expected text prompt: {other:?}"),
    };
    let execution_cwd = execution.path().to_string_lossy().replace('\\', "/");
    assert!(prompt.contains(&format!("<cwd>\n{execution_cwd}\n</cwd>")));
    assert!(prompt.contains("new execution instructions"));
    assert!(!prompt.contains("old identity prompt"));
    assert!(!prompt.contains("old identity instructions"));

    let rows = db.transcript(&loop_.session_id);
    let persisted_prompt = rows
        .iter()
        .find(|(seq, _, _)| *seq == 0)
        .map(|(_, _, content)| content)
        .expect("the replacement prompt is persisted");
    assert!(persisted_prompt.contains("new execution instructions"));
    assert!(!persisted_prompt.contains("old identity prompt"));
}

#[tokio::test]
async fn resume_preserves_a_legacy_compaction_summary() {
    let identity = ScratchDir::in_env_temp("execution-resume-summary-identity-", "identity");
    let execution = ScratchDir::in_env_temp("execution-resume-summary-root-", "execution");
    let summary = ChatMessage {
        role: ChatRole::System,
        content: MessageContent::Text(format!(
            "{}\nThe user asked about the deploy script.",
            compact::SUMMARY_PREFIX
        )),
        tool_call_id: None,
        tool_calls: None,
    };
    let env = resume_env(identity.path(), execution.path(), vec![summary.clone()]);
    let (provider, _calls) = ScriptedProvider::new(vec![Some(Vec::new())]);
    let (_space, mut loop_, db) = build_loop_with_db(
        Box::new(provider),
        mpsc::unbounded_channel().0,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
        vec![fake_model("m1")],
        None,
    );
    let summary_json = serde_json::to_string(&summary).expect("summary serializes");
    db.insert_message(&loop_.session_id, 0, "system", &summary_json)
        .expect("plant persisted summary");

    resume_transcript(&env, &mut loop_);

    assert_eq!(loop_.messages, vec![summary.clone()]);
    let rows = db.transcript(&loop_.session_id);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].2, summary_json);
}
