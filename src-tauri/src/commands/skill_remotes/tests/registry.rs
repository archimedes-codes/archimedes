//! Tests for remote-identity helpers: URL normalization and name derivation.

use crate::commands::skill_remotes::registry::{derive_remote_name, normalize_remote_url};

#[test]
fn normalizes_shorthand_and_rejects_flag_injection() {
    let gh = "https://github.com/archimedes-codes/skills";
    assert_eq!(
        normalize_remote_url("archimedes-codes/skills").unwrap(),
        format!("{gh}.git")
    );
    assert_eq!(normalize_remote_url(gh).unwrap(), gh);
    assert!(normalize_remote_url("--upload-pack=evil").is_err());
    assert!(normalize_remote_url("   ").is_err());
    assert_eq!(
        derive_remote_name(&format!("{gh}.git")),
        "archimedes-codes/skills"
    );
    assert_eq!(
        derive_remote_name("git@github.com:archimedes-codes/skills.git"),
        "archimedes-codes/skills"
    );
}
