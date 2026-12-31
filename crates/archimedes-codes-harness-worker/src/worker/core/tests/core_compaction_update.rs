use super::*;

#[tokio::test]
async fn compaction_update_before_start_is_carried_into_the_start_envelope() {
    let (out_tx, _out_rx) = mpsc::unbounded_channel();
    let (core, _in_tx) = WorkerCore::new(out_tx.clone(), test_open_requester());
    let observed = Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed_for_build = observed.clone();
    let mut core = core.with_build_loop(move |env: &StartEnv| {
        observed_for_build
            .lock()
            .unwrap()
            .push(env.catalog.compaction.threshold_tokens);
        stub_handles(env, out_tx.clone())
    });

    core.handle(Inbound::CompactionUpdate {
        threshold_tokens: Some(64_000),
    })
    .await;
    core.handle(Inbound::CompactionUpdate {
        threshold_tokens: Some(32_000),
    })
    .await;
    let mut env = test_env(StartMode::Fresh, None, None);
    env.catalog.compaction.threshold_tokens = Some(16_000);
    core.handle(Inbound::from(&env)).await;

    assert_eq!(
        *observed.lock().unwrap(),
        vec![Some(32_000)],
        "the latest pre-Start update must reach the loop through its Start envelope"
    );
}

#[tokio::test]
async fn compaction_update_reaches_the_loop_control_queue() {
    let (mut core, _out_rx, _in_tx) = stub_core();
    let (control_tx, mut control_rx) = mpsc::channel(8);
    core.loop_control = Some(LoopControl {
        prompt_tx: mpsc::channel(1).0,
        control_tx,
        turn_cancel: Arc::new(std::sync::Mutex::new(
            tokio_util::sync::CancellationToken::new(),
        )),
        cancel: tokio_util::sync::CancellationToken::new(),
    });

    core.handle(Inbound::CompactionUpdate {
        threshold_tokens: Some(64_000),
    })
    .await;
    core.handle(Inbound::CompactionUpdate {
        threshold_tokens: None,
    })
    .await;

    assert!(matches!(
        control_rx.recv().await,
        Some(ControlCmd::CompactionUpdate {
            threshold_tokens: Some(64_000)
        })
    ));
    assert!(matches!(
        control_rx.recv().await,
        Some(ControlCmd::CompactionUpdate {
            threshold_tokens: None
        })
    ));
}
