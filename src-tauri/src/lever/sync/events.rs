//! The sync-applied event: the one payload a pulled corpus change hands to the UI.
//!
//! The engine owns the database writes and the cadence loop owns the network. Neither
//! should know about Tauri: a unit test that drives a cycle must not need an app handle,
//! and a headless build must not spawn one. The sink is therefore a small trait with a
//! no-op implementation, and the Tauri implementation is the only adapter that knows the
//! event name.
//!
//! The payload deliberately carries DOMAIN FLAGS as well as Space paths. A pulled stage
//! belongs to both surfaces (the board's columns and the workflow canvas), while a task
//! artifact belongs to the board only. An empty `space_paths` means the affected Space
//! could not be determined (most commonly an artifact whose parent has not landed yet);
//! the renderer treats that as "refresh the active Space" rather than dropping the event.
//!
//! ## Remote-mode durability policy
//!
//! The background device [`crate::lever::sync_loop::SyncLoop`] keeps running while the
//! desktop is connected to a Remote target so THIS machine's local corpus stays durable.
//! However, [`TauriSyncEventSink`] routes webview delivery through
//! [`crate::lever::remote::events::with_local`], suppressing `lever-sync-applied` while
//! Remote so local corpus pulls never trigger refreshes against a target-scoped renderer.

use serde::Serialize;
use std::sync::Arc;
use tauri::Emitter;

use crate::lever::schema::RecordKind;
use crate::storage::Db;

/// The Tauri event emitted after one sync cycle applied or deleted pulled rows.
pub const LEVER_SYNC_APPLIED_EVENT: &str = "lever-sync-applied";

/// What one completed sync cycle changed in the local corpus.
///
/// `spacePaths` is deduplicated and may be empty when a changed record has no Space path
/// available locally. `tasks` and `workflows` are independent: a stage sets both, a task
/// or task artifact sets only `tasks`, and a workflow action or edge sets only
/// `workflows`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverSyncApplied {
    pub space_paths: Vec<String>,
    pub tasks: bool,
    pub workflows: bool,
}

impl LeverSyncApplied {
    /// Record one applied or deleted row for the UI refresh event.
    pub fn note_change(
        &mut self,
        db: &Db,
        kind: RecordKind,
        cells: Option<&[(String, serde_json::Value)]>,
        space_path: Option<&str>,
        record_id: Option<&str>,
    ) {
        let space = space_path
            .map(str::to_string)
            .or_else(|| cells.and_then(cell_space))
            .or_else(|| record_id.and_then(|id| space_from_record_id(kind, id)));
        if let Some(space) = space {
            self.add_space(&space);
        }
        match kind {
            RecordKind::Task | RecordKind::TaskArtifact | RecordKind::Stage => {
                self.tasks = true;
            }
            RecordKind::RemoteTaskSession => {
                self.tasks = true;
                if let Some(task_id) = cells.and_then(|cells| cell_text(cells, "task_id")) {
                    if let Ok(Some(task)) = db.get_task(&task_id) {
                        self.add_space(&task.space_path);
                    }
                }
            }
            _ => {}
        }
        match kind {
            RecordKind::Stage
            | RecordKind::WorkflowAction
            | RecordKind::WorkflowEdge
            | RecordKind::SpaceConfig => {
                self.workflows = true;
            }
            _ => {}
        }
        // A task artifact has no `space_path` column of its own. Its parent task is the
        // only local source of the Space, and the lookup is best-effort: an unknown Space
        // is represented by an empty path list, which the frontend treats as "active Space".
        if kind == RecordKind::TaskArtifact {
            let task_id = cells
                .and_then(|cells| cell_text(cells, "task_id"))
                .or_else(|| {
                    record_id.and_then(|id| {
                        crate::lever::ids::split_record_id(id)
                            .ok()
                            .and_then(|parts| parts.components.first().cloned())
                    })
                });
            if let Some(task_id) = task_id {
                if let Ok(Some(task)) = db.get_task(&task_id) {
                    self.add_space(&task.space_path);
                }
            }
        }
    }

    /// Add one affected Space, preserving first-seen order and removing duplicates.
    pub fn add_space(&mut self, space_path: &str) {
        if !space_path.is_empty() && !self.space_paths.iter().any(|space| space == space_path) {
            self.space_paths.push(space_path.to_string());
        }
    }

    /// Whether this payload reports any corpus change.
    pub fn has_changes(&self) -> bool {
        !self.space_paths.is_empty() || self.tasks || self.workflows
    }
}

fn cell_space(cells: &[(String, serde_json::Value)]) -> Option<String> {
    cell_text(cells, "space_path")
}

fn cell_text(cells: &[(String, serde_json::Value)], name: &str) -> Option<String> {
    cells
        .iter()
        .find(|(key, _)| key == name)
        .and_then(|(_, value)| value.as_str())
        .map(str::to_string)
}

fn space_from_record_id(kind: RecordKind, record_id: &str) -> Option<String> {
    let parts = crate::lever::ids::split_record_id(record_id).ok()?;
    match kind {
        RecordKind::Stage => parts.components.first().cloned(),
        RecordKind::Task => Some(parts.subject),
        _ => None,
    }
}

/// Merge one cycle's applied-event payload into a cycle's public tracking fields.
pub fn merge_cycle_event(cycle: &mut super::engine::SyncCycle, event: LeverSyncApplied) {
    for space in event.space_paths {
        if !cycle.affected_spaces.contains(&space) {
            cycle.affected_spaces.push(space);
        }
    }
    cycle.tasks_changed |= event.tasks;
    cycle.workflows_changed |= event.workflows;
}

/// The destination for a completed corpus change.
///
/// Implementations must not panic or propagate an error: the event is a refresh hint, and
/// a renderer that is closing or a Tauri runtime that is already gone must not turn a
/// successful sync into a failed one.
pub trait SyncEventSink: Send + Sync {
    fn emit_applied(&self, payload: LeverSyncApplied);
}

/// The sink used by tests and by callers that do not have a renderer.
#[derive(Debug, Default)]
pub struct NoopSyncEventSink;

impl SyncEventSink for NoopSyncEventSink {
    fn emit_applied(&self, _payload: LeverSyncApplied) {}
}

/// The production sink: emit the event through Tauri's app handle.
pub struct TauriSyncEventSink<R: tauri::Runtime = tauri::Wry>(pub tauri::AppHandle<R>);

/// Build the production sink without adding Tauri construction to `lib.rs`.
pub fn tauri_sink<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Arc<dyn SyncEventSink> {
    Arc::new(TauriSyncEventSink(app.clone()))
}

/// The result of one park drain, including the UI event payload.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrainParkOutcome {
    pub applied: usize,
    pub deleted: usize,
    pub applied_event: Option<LeverSyncApplied>,
}

impl<R: tauri::Runtime> SyncEventSink for TauriSyncEventSink<R> {
    fn emit_applied(&self, payload: LeverSyncApplied) {
        // Durability policy: background SyncLoop continues running while Remote
        // for local machine durability, but webview `lever-sync-applied` events
        // are suppressed while Remote via `with_local` so local corpus writes do
        // not trigger refreshes in a target-scoped renderer.
        // A closed window or an already-shutting-down runtime is not a sync failure.
        crate::lever::remote::events::with_local(&self.0, || {
            let _ = self.0.emit(LEVER_SYNC_APPLIED_EVENT, payload);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::EventSink;
    use crate::lever::remote::controller::{ActiveTargetState, RemoteTargetSummary};
    use crate::lever::remote::events::{RemoteEventBus, TeeEventSink};
    use crate::lever::remote::{tls_identity, tls_listener};
    use crate::lever::store::LeverCredential;
    use tauri::{Listener, Manager};

    #[derive(Default)]
    struct NoopAgentEventSink;

    impl EventSink for NoopAgentEventSink {
        fn emit(&self, _event: &str, _payload: serde_json::Value) {}
    }

    async fn spawn_holding_tls_target() -> RemoteTargetSummary {
        use axum::response::sse::{Event, Sse};
        use axum::routing::get;
        use axum::Router;

        let identity = Arc::new(tls_identity::TlsIdentity::generate().expect("test tls identity"));
        let pin = identity.pin();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .with_no_client_auth()
            .with_single_cert(identity.certificate_chain(), identity.private_key())
            .expect("test certificate");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("loopback bind");
        let addr = listener.local_addr().expect("local addr");
        let app = Router::new()
            .route(
                "/remote/v1/spaces",
                get(|| async { axum::Json(serde_json::json!([])) }),
            )
            .route(
                "/remote/v1/events",
                get(|| async {
                    let stream =
                        futures_util::stream::pending::<Result<Event, std::convert::Infallible>>();
                    Sse::new(stream)
                }),
            );
        tokio::spawn(async move {
            let tls = tls_listener::TlsListener::new(listener, Arc::new(config));
            let _ = axum::serve(tls, app).await;
        });

        RemoteTargetSummary {
            device_id: "sync-events-target".to_string(),
            name: "Sync Events Target".to_string(),
            lan_addrs: vec![addr.to_string()],
            will: "offline".to_string(),
            expires_at: "2026-12-24T00:00:00Z".to_string(),
            tls_pin: Some(pin),
            is_self: false,
        }
    }

    #[tokio::test]
    async fn tauri_sync_event_sink_emits_when_local_and_suppresses_when_remote() {
        let ctx = tauri::test::mock_context(tauri::test::noop_assets());
        let app = tauri::test::mock_builder()
            .build(ctx)
            .expect("mock app builds");
        let state = Arc::new(ActiveTargetState::new());
        app.manage(state.clone());
        let handle = app.handle().clone();
        let sink = TauriSyncEventSink(handle.clone());

        let received = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = received.clone();
        let _listener = handle.listen(LEVER_SYNC_APPLIED_EVENT, move |event| {
            seen.lock().unwrap().push(event.payload().to_string());
        });

        let payload = LeverSyncApplied {
            space_paths: vec!["/work/local".to_string()],
            tasks: true,
            workflows: false,
        };

        // Local mode: event reaches the webview listener.
        sink.emit_applied(payload.clone());
        assert_eq!(received.lock().unwrap().len(), 1);

        // Remote mode: event is suppressed while the background loop keeps syncing locally.
        let target = spawn_holding_tls_target().await;
        let tee = Arc::new(TeeEventSink::new(
            Arc::new(NoopAgentEventSink),
            RemoteEventBus::new(),
        ));
        state
            .connect(
                target,
                LeverCredential {
                    base_url: "http://127.0.0.1:1".to_string(),
                    token: "dummy-token".to_string(),
                    owner_hint: "owner-1".to_string(),
                    paired_at: 0,
                },
                tee,
            )
            .await
            .expect("connect to loopback target");

        sink.emit_applied(payload.clone());
        assert_eq!(
            received.lock().unwrap().len(),
            1,
            "lever-sync-applied must be suppressed while Remote"
        );

        // Disconnecting back to Local restores webview delivery.
        state.disconnect();
        sink.emit_applied(payload);
        assert_eq!(received.lock().unwrap().len(), 2);
    }
}
