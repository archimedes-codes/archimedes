//! `archimedes-codes-harness-worker` — out-of-process stdio JSONL Supervisor↔Worker
//! runtime, subagent orchestration, and the full desktop coding `AgentLoop`.

pub mod harness;
pub mod seams;
pub mod subagent;
pub mod subagent_types;
pub mod worker;
pub mod worker_types;

#[cfg(any(test, feature = "test-doubles"))]
#[doc(hidden)]
pub mod fixtures;

#[cfg(test)]
mod source_lints;

pub use seams::{Dispatcher, FulcrumPersistence, StoreError};
pub use worker::run_worker;
