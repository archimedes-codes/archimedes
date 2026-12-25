//! Tests for repository asset discovery and sync (`assets.rs`).
//!
//! Mirror child of the `assets.rs` production module (ADR 0113). The discovery
//! and copy/sync behavior is pinned end-to-end by the install/update/remove
//! tests in `commands.rs`; this child exists so the test tree mirrors the
//! production tree child-for-child.
