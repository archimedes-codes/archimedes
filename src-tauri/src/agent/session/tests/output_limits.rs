//! Tests for `max_output_tokens` propagation through session start, resume,
//! metadata refresh, live refresh, and model switch (Task 1).

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;

use crate::agent::harness::catalog::{CompactionConfig, Model, ModelCatalog};
use crate::agent::session::tests::{
    build_worker_manager, native_test_catalog, temp_config_dir, TestSink,
};
use crate::agent::EventSink;
use crate::config::Settings;

/// A catalog `Model` with a known output limit.
fn model_with_output_limit(provider: &str, id: &str, max_output_tokens: Option<u32>) -> Model {
    Model {
        id: id.to_string(),
        provider: provider.to_string(),
        base_url: String::new(),
        api_key: "k".to_string(),
        context_window: 128_000,
        max_output_tokens,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: false,
        thinking_levels: Vec::new(),
        api: Some("openai-completions".to_string()),
    }
}

/// A main native resume uses the stored identity cwd even when the resume
/// command supplies a different existing directory.
#[tokio::test]
async fn native_resume_uses_stored_identity_cwd_not_the_command_cwd() {
    let dir = temp_config_dir();
    let (tx, _rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(TestSink { tx });
    let (manager, wm, _db) = build_worker_manager(&dir, native_test_catalog(), &sink);
    let identity = dir.join("identity");
    let other = dir.join("other");
    std::fs::create_dir(&identity).expect("identity dir");
    std::fs::create_dir(&other).expect("other dir");

    let info = manager
        .start_session(identity.clone(), &sink)
        .await
        .expect("the native session started");
    let _ = manager.close_session(&info.session_id).await;
    let resumed = manager
        .resume_session(&info.session_id, other, &sink)
        .await
        .expect("the native resume succeeded");
    let canonical_identity = std::fs::canonicalize(&identity).expect("canonical identity");
    assert_eq!(resumed.cwd, canonical_identity);
    let env = wm
        .test_env_for(&info.session_id)
        .expect("resumed worker envelope");
    assert_eq!(env.cwd, canonical_identity);
    assert_eq!(env.execution_cwd, None);
    let _ = manager.close_session(&info.session_id).await;
}

/// The global compaction headroom reaches the catalog used to start and
/// resume a session, without replacing the other compaction settings.
#[tokio::test]
async fn session_start_and_resume_apply_the_global_compaction_threshold() {
    let dir = temp_config_dir();
    crate::config::write_settings(
        dir.path(),
        &Settings {
            auto_compact_threshold_tokens: Some(64_000),
            ..Default::default()
        },
    )
    .unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(TestSink { tx });
    let catalog = ModelCatalog {
        models: vec![model_with_output_limit("fake", "m1", Some(32_768))],
        default_model: Some("fake/m1".to_string()),
        compaction: CompactionConfig {
            enabled: false,
            reserve_tokens: 123,
            keep_recent_tokens: 456,
            threshold_tokens: None,
        },
    };
    let (manager, wm, _db) = build_worker_manager(&dir, catalog, &sink);
    let info = manager
        .start_session(dir.to_path_buf(), &sink)
        .await
        .expect("the native session started");
    let started = wm
        .test_env_for(&info.session_id)
        .expect("the started Worker envelope");
    assert_eq!(started.catalog.compaction.threshold_tokens, Some(64_000));
    assert!(!started.catalog.compaction.enabled);
    assert_eq!(started.catalog.compaction.reserve_tokens, 123);
    assert_eq!(started.catalog.compaction.keep_recent_tokens, 456);
    let _ = manager.close_session(&info.session_id).await;

    let resumed = manager
        .resume_session(&info.session_id, dir.to_path_buf(), &sink)
        .await
        .expect("the native resume succeeded");
    let resumed_env = wm
        .test_env_for(&resumed.session_id)
        .expect("the resumed Worker envelope");
    assert_eq!(
        resumed_env.catalog.compaction.threshold_tokens,
        Some(64_000)
    );
    assert!(!resumed_env.catalog.compaction.enabled);
    assert_eq!(resumed_env.catalog.compaction.reserve_tokens, 123);
    assert_eq!(resumed_env.catalog.compaction.keep_recent_tokens, 456);
    let _ = manager.close_session(&resumed.session_id).await;
}

/// The desktop session start normalizes a programmatic `None` threshold into
/// the shared 32k headroom in the envelope delivered to the Worker.
#[tokio::test]
async fn session_start_normalizes_a_null_global_threshold_to_32k() {
    let dir = temp_config_dir();
    crate::config::write_settings(
        dir.path(),
        &Settings {
            auto_compact_threshold_tokens: None,
            ..Default::default()
        },
    )
    .unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(TestSink { tx });
    let (manager, wm, _db) = build_worker_manager(&dir, native_test_catalog(), &sink);
    let info = manager
        .start_session(dir.to_path_buf(), &sink)
        .await
        .expect("the native session started");
    let started = wm
        .test_env_for(&info.session_id)
        .expect("the started Worker envelope");
    assert_eq!(started.catalog.compaction.threshold_tokens, Some(32_000));
    let _ = manager.close_session(&info.session_id).await;
}

/// A session start carries the model's `max_output_tokens` into the
/// `config_state` mirror (the source `refresh_live_models` compares against).
#[tokio::test]
async fn session_start_carries_max_output_tokens_into_config_state() {
    let dir = temp_config_dir();
    let (tx, _rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(TestSink { tx });
    let catalog = ModelCatalog {
        models: vec![model_with_output_limit("fake", "m1", Some(32_768))],
        default_model: Some("fake/m1".to_string()),
        compaction: CompactionConfig::default(),
    };
    let (manager, _wm, _db) = build_worker_manager(&dir, catalog, &sink);
    let info = manager
        .start_session(dir.to_path_buf(), &sink)
        .await
        .expect("the native session started");
    let state = manager
        .with_session(&info.session_id, |s| s.config_state.clone())
        .flatten()
        .expect("the session is live");
    assert_eq!(
        state.model.max_output_tokens,
        Some(32_768),
        "the session start carries the model's output limit into the mirror"
    );
    let _ = manager.close_session(&info.session_id).await;
}

/// A session resume carries the model's `max_output_tokens` into the
/// `config_state` mirror.
#[tokio::test]
async fn session_resume_carries_max_output_tokens_into_config_state() {
    let dir = temp_config_dir();
    let (tx, _rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(TestSink { tx });
    let catalog = ModelCatalog {
        models: vec![model_with_output_limit("fake", "m1", Some(16_384))],
        default_model: Some("fake/m1".to_string()),
        compaction: CompactionConfig::default(),
    };
    let (manager, _wm, _db) = build_worker_manager(&dir, catalog, &sink);
    let info = manager
        .start_session(dir.to_path_buf(), &sink)
        .await
        .expect("the native session started");
    let _ = manager.close_session(&info.session_id).await;
    let resumed = manager
        .resume_session(&info.session_id, dir.to_path_buf(), &sink)
        .await
        .expect("the native resume succeeded");
    let state = manager
        .with_session(&resumed.session_id, |s| s.config_state.clone())
        .flatten()
        .expect("the resumed session is live");
    assert_eq!(
        state.model.max_output_tokens,
        Some(16_384),
        "the resume carries the model's output limit into the mirror"
    );
    let _ = manager.close_session(&resumed.session_id).await;
}

/// `refresh_live_models` triggers on an output-limit-only change (the context
/// window is unchanged) and copies the new value into the mirror.
#[tokio::test]
async fn refresh_live_models_triggers_on_output_limit_only_change() {
    let dir = temp_config_dir();
    let (tx, _rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(TestSink { tx });
    let catalog = ModelCatalog {
        models: vec![model_with_output_limit("fake", "m1", Some(8_192))],
        default_model: Some("fake/m1".to_string()),
        compaction: CompactionConfig::default(),
    };
    let (manager, _wm, _db) = build_worker_manager(&dir, catalog, &sink);
    let info = manager
        .start_session(dir.to_path_buf(), &sink)
        .await
        .expect("the native session started");

    // The refreshed model has the SAME context window but a DIFFERENT output
    // limit — the trigger must fire on the output-limit change alone.
    let fresh = model_with_output_limit("fake", "m1", Some(32_768));
    let pushed = manager.refresh_live_models(&[fresh]).await;
    assert_eq!(
        pushed, 1,
        "an output-limit-only change triggers a live refresh push"
    );
    let state = manager
        .with_session(&info.session_id, |s| s.config_state.clone())
        .flatten()
        .expect("the session is still live");
    assert_eq!(
        state.model.max_output_tokens,
        Some(32_768),
        "the mirror carries the refreshed output limit"
    );
    assert_eq!(
        state.model.context_window, 128_000,
        "the context window is unchanged"
    );
    let _ = manager.close_session(&info.session_id).await;
}

/// `refresh_live_models` does NOT trigger when neither the context window nor
/// the output limit changed (the no-op guard).
#[tokio::test]
async fn refresh_live_models_skips_unchanged_metadata() {
    let dir = temp_config_dir();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(TestSink { tx });
    let catalog = ModelCatalog {
        models: vec![model_with_output_limit("fake", "m1", Some(8_192))],
        default_model: Some("fake/m1".to_string()),
        compaction: CompactionConfig::default(),
    };
    let (manager, _wm, _db) = build_worker_manager(&dir, catalog, &sink);
    let info = manager
        .start_session(dir.to_path_buf(), &sink)
        .await
        .expect("the native session started");

    // The refreshed model is IDENTICAL to the session's model.
    let fresh = model_with_output_limit("fake", "m1", Some(8_192));
    let pushed = manager.refresh_live_models(&[fresh]).await;
    assert_eq!(pushed, 0, "unchanged metadata pushes nothing");
    assert!(
        rx.try_recv().is_err(),
        "no event was emitted for a no-op refresh"
    );
    let _ = manager.close_session(&info.session_id).await;
}

/// A mid-session model switch carries the NEW model's `max_output_tokens`
/// into the `config_state` mirror.
#[tokio::test]
async fn model_switch_carries_the_new_models_output_limit() {
    let dir = temp_config_dir();
    let (tx, _rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(TestSink { tx });
    let catalog = ModelCatalog {
        models: vec![
            model_with_output_limit("fake", "a", Some(8_192)),
            model_with_output_limit("fake", "b", Some(64_000)),
        ],
        default_model: Some("fake/a".to_string()),
        compaction: CompactionConfig::default(),
    };
    let (manager, _wm, _db) = build_worker_manager(&dir, catalog, &sink);
    let info = manager
        .start_session(dir.to_path_buf(), &sink)
        .await
        .expect("the native session started");

    let _ = manager
        .set_config_option(&info.session_id, "model", "fake/b", &sink)
        .await
        .expect("the model switch applies");
    let state = manager
        .with_session(&info.session_id, |s| s.config_state.clone())
        .flatten()
        .expect("the session is still live");
    assert_eq!(state.model.id, "b", "the switch changed the model id");
    assert_eq!(
        state.model.max_output_tokens,
        Some(64_000),
        "the switch carries the new model's output limit into the mirror"
    );
    let _ = manager.close_session(&info.session_id).await;
}

/// A Settings save pushes the global threshold to a live Worker and mirrors
/// the delivered value into the stored envelope used by future children.
#[tokio::test]
async fn save_settings_pushes_and_mirrors_the_compaction_threshold() {
    let dir = temp_config_dir();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(TestSink { tx });
    let (manager, wm, _db) = build_worker_manager(&dir, native_test_catalog(), &sink);
    let info = manager
        .start_session(dir.to_path_buf(), &sink)
        .await
        .expect("the native session started");

    let settings = Settings {
        auto_compact_threshold_tokens: Some(64_000),
        ..Settings::default()
    };
    assert_eq!(manager.push_config_update(&settings).await, 1);
    let ack = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let value = rx.recv().await.expect("the sink stays open");
            if value["event"] == "compaction-update-ack" {
                return value;
            }
        }
    })
    .await
    .expect("the fixture acknowledges the threshold frame");
    assert_eq!(ack["payload"]["thresholdTokens"], 64_000);
    assert_eq!(
        wm.test_env_for(&info.session_id)
            .expect("still attached")
            .catalog
            .compaction
            .threshold_tokens,
        Some(64_000),
        "future child envelopes inherit the delivered threshold"
    );
    let _ = manager.close_session(&info.session_id).await;
}

/// A null programmatic threshold is normalized at the router before it is
/// pushed, so both the live acknowledgement and the stored envelope carry 32k.
#[tokio::test]
async fn save_settings_normalizes_a_null_threshold_to_32k() {
    let dir = temp_config_dir();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(TestSink { tx });
    let (manager, wm, _db) = build_worker_manager(&dir, native_test_catalog(), &sink);
    let info = manager
        .start_session(dir.to_path_buf(), &sink)
        .await
        .expect("the native session started");

    let settings = Settings {
        auto_compact_threshold_tokens: None,
        ..Settings::default()
    };
    assert_eq!(manager.push_config_update(&settings).await, 1);
    let ack = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let value = rx.recv().await.expect("the sink stays open");
            if value["event"] == "compaction-update-ack" {
                return value;
            }
        }
    })
    .await
    .expect("the fixture acknowledges the threshold frame");
    assert_eq!(ack["payload"]["thresholdTokens"], 32_000);
    assert_eq!(
        wm.test_env_for(&info.session_id)
            .expect("still attached")
            .catalog
            .compaction
            .threshold_tokens,
        Some(32_000)
    );
    let _ = manager.close_session(&info.session_id).await;
}
