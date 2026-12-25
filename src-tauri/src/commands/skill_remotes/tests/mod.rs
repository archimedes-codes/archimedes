//! Test tree for the skill-remotes pipeline. Mirrors the production children
//! (ADR 0113): one `tests/` child per production child, same name, plus
//! `support.rs` as the only non-mirror child for shared fixtures.

mod assets;
mod commands;
mod registry;
pub(crate) mod support;
