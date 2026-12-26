//! Pending controller-facing requests and their replay log.
//!
//! The Target SSE stream is a subscription, not a backlog. A permission or
//! interactive request that predates the stream must still reach the newly
//! connected controller, and requests that arrive during the handoff must not
//! be lost. This module retains every unanswered request, keyed by its stable
//! request id, and removes it when its answer or close frame is delivered.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::events::RemoteEventFrame;

/// The request frames a controller needs when it opens a stream.
#[derive(Clone, Default)]
pub struct PendingRequestLog {
    inner: Arc<Mutex<HashMap<RequestKey, RemoteEventFrame>>>,
}

/// Requests are distinct even when they share a session and kind.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct RequestKey {
    kind: RequestKind,
    session_id: String,
    request_id: String,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Ord, PartialOrd)]
enum RequestKind {
    Permission,
    Interactive,
}

impl PendingRequestLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Observe a request or close frame. Other frames are ignored.
    pub fn observe(&self, frame: &RemoteEventFrame) {
        let Some(session_id) = frame.payload.get("sessionId").and_then(Value::as_str) else {
            return;
        };
        if frame.kind == "session-closed" {
            self.session_closed(session_id);
            return;
        }
        let Some(request_id) = frame.payload.get("requestId").and_then(Value::as_str) else {
            return;
        };
        if session_id.is_empty() || request_id.is_empty() {
            return;
        }

        if frame.kind == "interactive-request-close"
            || frame.kind == "permission-request-close"
            || frame.kind == "permission-resolved"
        {
            self.close(session_id, request_id);
            return;
        }

        let Some(kind) = request_kind(&frame.kind) else {
            return;
        };
        let key = RequestKey {
            kind,
            session_id: session_id.to_string(),
            request_id: request_id.to_string(),
        };
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key, frame.clone());
    }

    /// Forget a request after its answer has been delivered.
    pub fn answered(&self, kind: &str, session_id: &str, request_id: &str) {
        let Some(kind) = request_kind(kind) else {
            return;
        };
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&RequestKey {
                kind,
                session_id: session_id.to_string(),
                request_id: request_id.to_string(),
            });
    }

    /// Forget every request belonging to a session that has closed.
    pub fn session_closed(&self, session_id: &str) {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|key, _| key.session_id != session_id);
    }

    /// Frames to send when a stream opens, in deterministic request order.
    pub fn replay(&self) -> Vec<RemoteEventFrame> {
        let pending = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut keys: Vec<_> = pending.keys().cloned().collect();
        keys.sort_by(|left, right| {
            (
                left.kind,
                left.session_id.as_str(),
                left.request_id.as_str(),
            )
                .cmp(&(
                    right.kind,
                    right.session_id.as_str(),
                    right.request_id.as_str(),
                ))
        });
        keys.into_iter()
            .filter_map(|key| pending.get(&key).cloned())
            .collect()
    }

    /// Close the matching request regardless of its kind. The production close
    /// frame is `interactive-request-close`, and it closes both permission and
    /// interactive cards by request id.
    fn close(&self, session_id: &str, request_id: &str) {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|key, _| key.session_id != session_id || key.request_id != request_id);
    }
}

fn request_kind(kind: &str) -> Option<RequestKind> {
    match kind {
        "permission-request" => Some(RequestKind::Permission),
        "interactive-request" => Some(RequestKind::Interactive),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn request(kind: &str, session: &str, id: &str) -> RemoteEventFrame {
        RemoteEventFrame::new(
            kind,
            json!({ "sessionId": session, "requestId": id, "payload": id }),
        )
    }

    #[test]
    fn replay_contains_pending_permission_and_interactive_requests() {
        let log = PendingRequestLog::new();
        log.observe(&request("permission-request", "s1", "p1"));
        log.observe(&request("interactive-request", "s2", "i2"));
        log.observe(&RemoteEventFrame::new("session-update", json!({})));

        let frames = log.replay();
        assert_eq!(frames.len(), 2);
        assert!(frames
            .iter()
            .any(|frame| frame.kind == "permission-request"));
        assert!(frames
            .iter()
            .any(|frame| frame.kind == "interactive-request"));
    }

    #[test]
    fn an_answer_removes_only_the_matching_request() {
        let log = PendingRequestLog::new();
        log.observe(&request("permission-request", "s1", "p1"));
        log.observe(&request("permission-request", "s1", "p2"));

        log.answered("permission-request", "s1", "p1");
        let frames = log.replay();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].payload["requestId"], "p2");
    }

    #[test]
    fn close_frames_remove_pending_requests() {
        let log = PendingRequestLog::new();
        log.observe(&request("permission-request", "s1", "p1"));
        log.observe(&request("interactive-request", "s1", "i1"));
        log.observe(&request("interactive-request-close", "s1", "i1"));
        log.observe(&request("permission-request", "s2", "p2"));
        log.observe(&RemoteEventFrame::new(
            "session-closed",
            json!({ "sessionId": "s2" }),
        ));
        // The fixture must close every request it opened. Permission prompts
        // use the same kind-agnostic close frame as interactive prompts.
        log.observe(&request("interactive-request-close", "s1", "p1"));

        assert!(log.replay().is_empty());
    }

    #[test]
    fn a_close_removes_a_permission_request_by_its_request_id() {
        let log = PendingRequestLog::new();
        log.observe(&request("permission-request", "s1", "p1"));
        log.observe(&request("interactive-request-close", "s1", "p1"));

        assert!(log.replay().is_empty());
    }

    #[test]
    fn replay_is_empty_before_any_request() {
        assert!(PendingRequestLog::new().replay().is_empty());
    }
}
