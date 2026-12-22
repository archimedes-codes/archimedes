use std::sync::{Arc, Mutex as StdMutex};

use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::super::gate::PolicyDirection;
use super::super::*;
use super::support::*;
use crate::harness::retry::RetryPolicy;
use archimedes_codes_harness_core::test_support::ScratchDir;

fn loop_fixture() -> (
    ScratchDir,
    AgentLoop,
    mpsc::UnboundedReceiver<archimedes_codes_harness_core::events::RpcEvent>,
) {
    let (provider, _calls) = ScriptedProvider::new(vec![None]);
    let (events, receiver) = mpsc::unbounded_channel();
    let turn_cancel = Arc::new(StdMutex::new(CancellationToken::new()));
    let (settle_tx, _settle_rx) = watch::channel(0);
    let (space, loop_) = build_loop(
        Box::new(provider),
        events,
        turn_cancel,
        settle_tx,
        RetryPolicy::new(),
    );
    (space, loop_, receiver)
}

#[test]
fn setter_updates_the_executor_context_and_the_gate_boundary() {
    let (_space, mut loop_, _events) = loop_fixture();
    let results = ScratchDir::in_dir(
        &std::env::temp_dir()
            .canonicalize()
            .expect("the temporary directory exists"),
        "tool-results-loop-",
        "boundary",
    )
    .expect("a scratch directory can be created below the canonical temp root");
    let target = results.path().join("tool-results").join("session-a");
    let sibling = results.path().join("tool-results").join("session-b");
    std::fs::create_dir_all(&sibling).unwrap();
    std::fs::write(sibling.join("output.txt"), "sibling").unwrap();

    loop_.set_tool_results_dir(Some(target.clone()));
    let canonical = target.canonicalize().unwrap();
    let ctx = loop_
        .permissions
        .to_tool_ctx(loop_.space_cwd.clone(), CancellationToken::new());

    assert_eq!(ctx.tool_results_dir.as_deref(), Some(canonical.as_path()));
    assert!(ctx.boundary.contains(&canonical));
    assert!(
        loop_
            .direction_boundary(PolicyDirection::Read)
            .contains(&canonical),
        "the gate sees the same session directory as the executor"
    );
    assert!(
        !ctx.boundary.contains(&results.path().join("tool-results")),
        "the parent tool-results directory is never added"
    );
    assert!(
        loop_
            .beyond_error(PolicyDirection::Read, &target.join("output.txt"))
            .is_none(),
        "the current session's saved output is in bounds"
    );
    assert!(
        loop_
            .beyond_error(PolicyDirection::Read, &sibling.join("output.txt"))
            .is_some(),
        "a sibling session remains outside the boundary"
    );
}

#[cfg(unix)]
#[test]
fn setter_rejects_a_symlinked_ancestor_before_creating_anything() {
    let (_space, mut loop_, _events) = loop_fixture();
    let results = ScratchDir::in_dir(
        &std::env::temp_dir()
            .canonicalize()
            .expect("the temporary directory exists"),
        "tool-results-loop-",
        "symlink",
    )
    .expect("a scratch directory can be created below the canonical temp root");
    let real = results.path().join("real");
    std::fs::create_dir_all(&real).unwrap();
    let link = results.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let target = link.join("session-a");

    loop_.set_tool_results_dir(Some(target.clone()));

    assert!(loop_.permissions.tool_results_dir.is_none());
    assert!(!real.join("session-a").exists());
    assert!(!target.exists());
    assert!(
        !loop_
            .permissions
            .read_boundary
            .contains(&real.join("session-a")),
        "a rejected path is not added to the read boundary"
    );
}
