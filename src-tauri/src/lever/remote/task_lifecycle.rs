//! Target lifecycle projection for remote Task-session links.
//!
//! The event bus remains an observability channel: this subscriber only translates
//! local session lifecycle frames into the small `remote_task_sessions` status
//! vocabulary. It never changes event delivery or pending-request handling.

use std::sync::Arc;

use crate::lever::remote::events::{RemoteEventBus, RemoteEventFrame};
use crate::storage::Db;

/// The lifecycle event kinds that can change a remote Task link's status.
pub const LIFECYCLE_EVENTS: [&str; 4] = [
    "session-closed",
    "session-stalled",
    "agent_settled",
    "interactive-event",
];

/// Apply one frame for the Target's own device. Returns `Ok(false)` for frames
/// that do not own a matching row, so callers can treat them as no-ops.
pub async fn apply_event(
    db: &Arc<Db>,
    device_id: &str,
    frame: &RemoteEventFrame,
) -> Result<bool, String> {
    let Some((session_id, status)) = lifecycle_status(frame) else {
        return Ok(false);
    };
    let db = db.clone();
    let device_id = device_id.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        update_owned_row(&db, &device_id, &session_id, status)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
}

/// Consume the dedicated ordered lifecycle stream for the Target server.
///
/// The general `RemoteEventBus` remains lossy for observability, but lifecycle
/// subscribers use an unbounded MPSC queue and therefore cannot lag behind a
/// session-update burst.
pub fn install(
    bus: &RemoteEventBus,
    db: Arc<Db>,
    device_id: String,
    shutdown: tokio_util::sync::CancellationToken,
) -> tokio::task::JoinHandle<()> {
    let mut receiver = bus.subscribe_lifecycle();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => return,
                frame = receiver.recv() => {
                    let Some(frame) = frame else { return; };
                    if let Err(error) = apply_event(&db, &device_id, &frame).await {
                        crate::agent::debuglog::log(&format!(
                            "lever remote: task lifecycle update failed: {error}"
                        ));
                    }
                }
            }
        }
    })
}

fn lifecycle_status(frame: &RemoteEventFrame) -> Option<(String, &'static str)> {
    let session_id = frame
        .payload
        .get("sessionId")
        .and_then(serde_json::Value::as_str)?
        .to_string();
    let status = match frame.kind.as_str() {
        "session-closed" => "closed",
        "session-stalled" => "stalled",
        "agent_settled" => "settled",
        "interactive-event"
            if frame
                .payload
                .get("event")
                .and_then(serde_json::Value::as_str)
                == Some("idle") =>
        {
            "settled"
        }
        _ => return None,
    };
    Some((session_id, status))
}

fn update_owned_row(
    db: &Db,
    device_id: &str,
    session_id: &str,
    status: &str,
) -> Result<bool, crate::storage::BoardError> {
    let rows = db.list_remote_task_sessions_for_device_session(device_id, session_id)?;
    let mut changed = false;
    for row in rows {
        // A delayed settle from an earlier turn must not resurrect a closed link.
        // Session ids are unique per start, so a new start uses a new row/id.
        if row.status == "closed" && status == "settled" {
            continue;
        }
        changed |= db.update_remote_task_session_status(
            &row.task_id,
            &row.device_id,
            &row.session_id,
            status,
        )?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lifecycle_vocabulary_is_stable() {
        let cases = [
            ("session-closed", json!({ "sessionId": "s1" }), "closed"),
            ("session-stalled", json!({ "sessionId": "s1" }), "stalled"),
            ("agent_settled", json!({ "sessionId": "s1" }), "settled"),
            (
                "interactive-event",
                json!({ "sessionId": "s1", "event": "idle" }),
                "settled",
            ),
        ];
        for (kind, payload, status) in cases {
            let frame = RemoteEventFrame::new(kind, payload);
            assert_eq!(
                lifecycle_status(&frame),
                Some(("s1".to_string(), status)),
                "{kind} maps to {status}"
            );
        }
        let unrelated = RemoteEventFrame::new(
            "interactive-event",
            serde_json::json!({ "sessionId": "s1", "event": "permission-request" }),
        );
        assert_eq!(lifecycle_status(&unrelated), None);
    }

    #[tokio::test]
    async fn a_later_closed_event_supersedes_stalled() {
        let dir = crate::test_support::ScratchDir::in_env_temp("lifecycle-order-", "scratch");
        let db = Arc::new(Db::open(&dir.join("archimedes.db")).expect("test db"));
        let space = dir.path().join("space");
        std::fs::create_dir(&space).expect("space directory");
        let space = space.to_string_lossy().to_string();
        db.upsert_space(&space, true).expect("space row");
        let task = db
            .create_task(&space, "Lifecycle ordering", None, Some("research"))
            .expect("task row");
        db.upsert_remote_task_session(&crate::storage::RemoteTaskSessionRow {
            task_id: task.id,
            device_id: "device-b".to_string(),
            device_name: "PC B".to_string(),
            session_id: "arch_lifecycle".to_string(),
            stage_slug: Some("research".to_string()),
            status: "running".to_string(),
            updated_at: 1,
        })
        .expect("remote link");

        apply_event(
            &db,
            "device-b",
            &RemoteEventFrame::new(
                "session-stalled",
                serde_json::json!({ "sessionId": "arch_lifecycle" }),
            ),
        )
        .await
        .expect("stalled projection");
        apply_event(
            &db,
            "device-b",
            &RemoteEventFrame::new(
                "session-closed",
                serde_json::json!({ "sessionId": "arch_lifecycle" }),
            ),
        )
        .await
        .expect("delayed close projection");

        let rows = db
            .list_remote_task_sessions_for_device_session("device-b", "arch_lifecycle")
            .expect("remote link status");
        assert_eq!(rows[0].status, "closed");
    }

    #[tokio::test]
    async fn a_delayed_settled_event_cannot_overwrite_closed() {
        let dir = crate::test_support::ScratchDir::in_env_temp("lifecycle-settled-", "scratch");
        let db = Arc::new(Db::open(&dir.join("archimedes.db")).expect("test db"));
        let space = dir.path().join("space");
        std::fs::create_dir(&space).expect("space directory");
        let space = space.to_string_lossy().to_string();
        db.upsert_space(&space, true).expect("space row");
        let task = db
            .create_task(&space, "Lifecycle close", None, Some("research"))
            .expect("task row");
        db.upsert_remote_task_session(&crate::storage::RemoteTaskSessionRow {
            task_id: task.id,
            device_id: "device-b".to_string(),
            device_name: "PC B".to_string(),
            session_id: "arch_closed".to_string(),
            stage_slug: Some("research".to_string()),
            status: "running".to_string(),
            updated_at: 1,
        })
        .expect("remote link");

        apply_event(
            &db,
            "device-b",
            &RemoteEventFrame::new(
                "session-closed",
                serde_json::json!({ "sessionId": "arch_closed" }),
            ),
        )
        .await
        .expect("closed projection");
        apply_event(
            &db,
            "device-b",
            &RemoteEventFrame::new(
                "agent_settled",
                serde_json::json!({ "sessionId": "arch_closed" }),
            ),
        )
        .await
        .expect("late settle projection");

        let rows = db
            .list_remote_task_sessions_for_device_session("device-b", "arch_closed")
            .expect("remote link status");
        assert_eq!(rows[0].status, "closed");
    }
}
