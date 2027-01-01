use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::super::*;
use super::support::*;
use crate::harness::catalog::CompactionConfig;
use crate::harness::retry::RetryPolicy;

#[test]
fn a_threshold_update_preserves_the_running_policy_and_can_restore_the_default() {
    let (_space, mut loop_) = build_loop(
        Box::new(ScriptedProvider::new(vec![]).0),
        mpsc::unbounded_channel().0,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(1, Duration::from_millis(1)),
    );
    loop_.catalog.compaction = CompactionConfig {
        enabled: false,
        reserve_tokens: 123,
        keep_recent_tokens: 456,
        threshold_tokens: Some(64_000),
    };
    loop_.compactor = Compactor::for_model(
        CompactionConfig {
            enabled: true,
            reserve_tokens: 789,
            keep_recent_tokens: 101,
            threshold_tokens: Some(32_000),
        },
        &loop_.model,
    );

    loop_.apply_compaction_threshold_update(Some(16_000));
    assert_eq!(loop_.catalog.compaction.threshold_tokens, Some(16_000));
    assert!(!loop_.catalog.compaction.enabled);
    assert_eq!(loop_.catalog.compaction.reserve_tokens, 123);
    assert_eq!(loop_.catalog.compaction.keep_recent_tokens, 456);
    assert!(loop_.compactor.config().enabled);
    assert_eq!(loop_.compactor.config().reserve_tokens, 789);
    assert_eq!(loop_.compactor.config().keep_recent_tokens, 101);
    assert_eq!(loop_.compactor.config().threshold_tokens, Some(16_000));

    loop_.apply_compaction_threshold_update(None);
    assert_eq!(loop_.catalog.compaction.threshold_tokens, Some(32_000));
    assert!(!loop_.catalog.compaction.enabled);
    assert_eq!(loop_.catalog.compaction.reserve_tokens, 123);
    assert_eq!(loop_.catalog.compaction.keep_recent_tokens, 456);
    assert!(loop_.compactor.config().enabled);
    assert_eq!(loop_.compactor.config().reserve_tokens, 789);
    assert_eq!(loop_.compactor.config().keep_recent_tokens, 101);
    assert_eq!(loop_.compactor.config().threshold_tokens, Some(32_000));
}
