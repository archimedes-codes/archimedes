//! The identity an OAuth client presents when registering or identifying itself.
//!
//! The default describes this core crate; callers can inject a different name
//! (and, where the protocol carries it, version) without changing the login
//! entry point's existing signature or behavior.

use serde::{Deserialize, Serialize};

/// OAuth client identity shared by the platform-neutral harness crates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientIdentity {
    /// The client name sent to the authorization server.
    pub name: String,
    /// The client version associated with the identity.
    pub version: String,
}

impl Default for ClientIdentity {
    fn default() -> Self {
        Self {
            name: "archimedes".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }
}
