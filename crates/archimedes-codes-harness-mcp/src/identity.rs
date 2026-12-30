//! Shared identity formatting for the MCP transports and OAuth client.
//!
//! The public entry points live beside their transport or OAuth implementation;
//! this module only keeps their wire representation in one place.

use archimedes_codes_harness_core::ClientIdentity;
use serde_json::{json, Value};

/// The MCP `clientInfo` object for an identity.
pub(crate) fn client_info(identity: &ClientIdentity) -> Value {
    json!({
        "name": identity.name,
        "version": identity.version,
    })
}

/// The legacy default presented by existing MCP entry points. The shared
/// identity defaults to the core crate version, but these APIs historically
/// presented the MCP crate version; retain that exact wire behavior.
pub(crate) fn default_client_identity() -> ClientIdentity {
    ClientIdentity {
        name: "archimedes".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

/// The DCR `client_name`: an explicit per-server `clientName` wins over the
/// injected identity.
pub(crate) fn registration_name<'a>(
    client_name: Option<&'a str>,
    identity: &'a ClientIdentity,
) -> &'a str {
    client_name.unwrap_or(identity.name.as_str())
}
