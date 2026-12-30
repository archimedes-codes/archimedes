//! Focused contract tests for the shared additive-engine client identity.

use archimedes_codes_harness_core::ClientIdentity;

#[test]
fn default_identity_is_archimedes_with_the_core_crate_version() {
    let identity = ClientIdentity::default();

    assert_eq!(identity.name, "archimedes");
    assert_eq!(identity.version, env!("CARGO_PKG_VERSION"));
}

#[test]
fn client_identity_serializes_and_deserializes_for_future_start_env_use() {
    let identity = ClientIdentity {
        name: "custom-client".to_string(),
        version: "1.2.3".to_string(),
    };

    let json = serde_json::to_value(&identity).expect("identity serializes");
    assert_eq!(
        json,
        serde_json::json!({"name": "custom-client", "version": "1.2.3"})
    );
    let decoded: ClientIdentity = serde_json::from_value(json).expect("identity deserializes");

    assert_eq!(decoded, identity);
}
