//! External Agent Client Protocol (ACP) harness client.
//!
//! Supervises external ACP-speaking agent binaries (e.g. `agy acp`) over
//! newline-delimited JSON-RPC 2.0 on stdio, allowing Archimedes to drive
//! external harnesses through the same unified model picker and UI contract as
//! the native `archimedes-codes-harness` worker.

pub mod client;
pub mod discovery;
pub mod elicitation;
pub mod handoff;
pub mod managed_codex;
pub mod manager;
pub mod mcp_bridge;
pub(crate) mod permissions;
pub mod protocol;
pub(crate) mod restart;
pub mod translate;
pub mod usage;
