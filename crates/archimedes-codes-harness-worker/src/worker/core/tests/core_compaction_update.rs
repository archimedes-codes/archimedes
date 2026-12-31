use super::*;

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
