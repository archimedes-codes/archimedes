//! Pending permission prompts for live external ACP sessions.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};

use serde_json::json;

use crate::agent::errors::SessionError;
use crate::agent::events::EventSink;
use crate::agent::permission::PermissionOutcome;

use super::client::AcpResponder;
use super::manager::{acp_err_to_session, AcpSessionManager};
use super::protocol::{permission_cancelled_result, permission_selected_result};

pub(crate) struct PendingAcpPermission {
    pub session_id: String,
    pub instance_id: u64,
    pub responder: AcpResponder,
    pub sink: Arc<dyn EventSink>,
}

impl AcpSessionManager {
    #[allow(dead_code)] // Retained for ACP lifecycle assertions; restart callers were removed.
    pub(crate) fn has_pending_permission(&self, session_id: &str, instance_id: u64) -> bool {
        self.pending_permissions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .any(|p| p.session_id == session_id && p.instance_id == instance_id)
    }

    pub fn respond_permission(
        &self,
        request_id: &str,
        outcome: &PermissionOutcome,
    ) -> Result<bool, SessionError> {
        let scoped = {
            let guard = self
                .pending_permissions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            guard
                .get(request_id)
                .map(|p| (p.session_id.clone(), p.instance_id))
        };
        let Some((session_id, instance_id)) = scoped else {
            return Ok(false);
        };
        self.respond_permission_for(&session_id, instance_id, request_id, outcome)
    }

    pub(crate) fn respond_permission_for_session(
        &self,
        session_id: &str,
        request_id: &str,
        outcome: &PermissionOutcome,
    ) -> Result<bool, SessionError> {
        let scoped = {
            let guard = self
                .pending_permissions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            guard
                .get(request_id)
                .map(|p| (p.session_id.clone(), p.instance_id))
        };
        let Some((pending_session_id, instance_id)) = scoped else {
            return Ok(false);
        };
        if pending_session_id != session_id {
            return Ok(false);
        }
        self.respond_permission_for(session_id, instance_id, request_id, outcome)
    }

    pub(crate) fn respond_permission_for(
        &self,
        session_id: &str,
        instance_id: u64,
        request_id: &str,
        outcome: &PermissionOutcome,
    ) -> Result<bool, SessionError> {
        let pending = {
            let mut guard = self
                .pending_permissions
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            match guard.get(request_id) {
                Some(pending)
                    if pending.session_id == session_id && pending.instance_id == instance_id =>
                {
                    guard.remove(request_id)
                }
                _ => None,
            }
        };
        let Some(pending) = pending else {
            return Ok(false);
        };
        let result = match outcome {
            PermissionOutcome::Selected { option_id, .. } => permission_selected_result(option_id),
            PermissionOutcome::Cancelled => permission_cancelled_result(),
        };
        let response = pending.responder.respond_ok(result);
        pending.sink.emit(
            "interactive-request-close",
            json!({ "sessionId": session_id, "requestId": request_id }),
        );
        response.map_err(acp_err_to_session)?;
        Ok(true)
    }
}

pub(crate) fn drain_permissions(
    pending_permissions: &Arc<StdMutex<HashMap<String, PendingAcpPermission>>>,
    session_id: &str,
    instance_id: u64,
) -> Vec<String> {
    let drained: Vec<(String, PendingAcpPermission)> = {
        let mut guard = pending_permissions
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let ids: Vec<String> = guard
            .iter()
            .filter(|(_, pending)| {
                pending.session_id == session_id && pending.instance_id == instance_id
            })
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| guard.remove(&id).map(|pending| (id, pending)))
            .collect()
    };
    for (request_id, pending) in &drained {
        let _ = pending.responder.respond_ok(permission_cancelled_result());
        pending.sink.emit(
            "interactive-request-close",
            json!({ "sessionId": session_id, "requestId": request_id }),
        );
    }
    drained.into_iter().map(|(id, _)| id).collect()
}
