//! Construction parameters for [`super::AgentLoop`].
//!
//! Deliberately implements NO [`Default`] (neither derived nor manual): every
//! dependency — especially [`LoopParams::open_requester`] — must be supplied
//! explicitly at the call site so a production caller can never silently fall
//! back to a no-op opener or dummy store.

use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};

use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::SudoDeps;
use crate::harness::catalog::{Model, ModelCatalog};
use crate::harness::dispatch::SubagentDispatcher;
use crate::harness::provider::Provider;
use crate::harness::retry::RetryPolicy;
use crate::harness::store::Store;
use crate::harness::turn_primitives::PromptTurn;
use archimedes_codes_harness_coding::interactive::PendingInteractive;
use archimedes_codes_harness_coding::permission::PendingPermissions;
use archimedes_codes_harness_coding::trust::TrustSource;
use archimedes_codes_harness_core::events::{EventSink, RpcEvent};
use archimedes_codes_harness_core::todo::TodoStore;
use archimedes_codes_harness_mcp::OpenRequester;

/// Named parameters for [`super::AgentLoop::new`].
///
/// Replaces the historical 23-positional-argument signature while keeping every
/// dependency required at compile time (no `Default` impl).
pub struct LoopParams {
    pub session_id: String,
    pub space_cwd: PathBuf,
    pub model: Model,
    pub provider: Box<dyn Provider>,
    pub catalog: ModelCatalog,
    pub store: Arc<dyn Store>,
    pub events: mpsc::UnboundedSender<RpcEvent>,
    pub cancel: CancellationToken,
    pub turn_cancel: Arc<StdMutex<CancellationToken>>,
    pub settle_tx: watch::Sender<u64>,
    pub prompt_tx: mpsc::Sender<PromptTurn>,
    pub prompt_queue: mpsc::Receiver<PromptTurn>,
    pub pending_permissions: PendingPermissions,
    pub pending_bridge: PendingInteractive,
    pub trust: Option<Arc<dyn TrustSource>>,
    pub sink: Arc<dyn EventSink>,
    pub todo_store: Arc<TodoStore>,
    pub subagent: Option<Arc<dyn SubagentDispatcher>>,
    pub sudo: SudoDeps,
    pub retry: RetryPolicy,
    /// The stamp for this Worker's life (ADR 0049): every id the harness mints
    /// is prefixed with it so a Resume's loop cannot collide with its predecessor.
    pub incarnation: String,
    /// Required opener wired into both MCP managers (`AgentLoop::new` and
    /// `AgentLoop::set_desktop_config`). Non-`Option` by design so production
    /// callers must thread the host's real opener.
    pub open_requester: Arc<dyn OpenRequester>,
}
