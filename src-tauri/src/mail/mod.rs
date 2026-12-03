//! Provider-agnostic email domain types, error vocabulary, and provider seam.

pub mod error;
pub mod provider;
pub mod types;

pub use error::MailError;
pub use provider::{ChangeSignal, MailProvider, SyncChangesOutcome, SyncDelta};
pub use types::*;
