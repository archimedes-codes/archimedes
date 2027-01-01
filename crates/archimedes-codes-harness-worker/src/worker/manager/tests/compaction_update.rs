use std::time::Duration;

use crate::worker::client::WorkerInboundEvent;

use super::support::{
    dispatch_child_task, make_manager, register_sink, test_env, wait_for_child_id, wait_for_event,
    LIVENESS_DEAD_BOUND,
};

/// A Settings threshold update reaches an in-flight native subagent Worker,
/// not just the parent's registry row. The child's acknowledgement is the
/// observation point: a stdin write alone does not prove the loop received it.
#[tokio::test]
async fn compaction_threshold_update_reaches_live_subagent_workers() {
    let (manager, _crashes, events, sinks) = make_manager(Some(LIVENESS_DEAD_BOUND));
    manager
        .attach("p1", &test_env("p1", Some(vec!["bash".to_string()])))
        .await
        .expect("the parent attach completes");
    let parent_events = register_sink(&sinks, "p1");
    dispatch_child_task(&manager, "p1", "__long_stream__");
    let child_id = wait_for_child_id(&parent_events).await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while manager.handle_for(&child_id).is_none() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the child drive never published its Worker handle"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let delivered = manager.send_compaction_update_to_all(Some(64_000));
    assert_eq!(delivered.get(&child_id), Some(&true));

    let got = wait_for_event(&events, "p1", |event| {
        matches!(event, WorkerInboundEvent::SinkFrame { event, payload }
            if event == "compaction-update-ack" && payload["sessionId"] == child_id)
    })
    .await;
    assert!(
        got.iter().any(|(_, event)| matches!(event,
            WorkerInboundEvent::SinkFrame { event, payload }
                if event == "compaction-update-ack" && payload["thresholdTokens"] == 64_000)),
        "the child acknowledged the delivered threshold: {got:?}"
    );
    manager.reap_all().await;
}
