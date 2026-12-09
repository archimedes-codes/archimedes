//! The `space_index` test tree, split BY SUBJECT out of the one flat
//! `tests/space_index.rs` it replaces — see the parent [`super`]'s header for why
//! the split happened and where each subject went.
//!
//! The two `mod` declarations are the whole point of this file being a directory
//! and not a rename: they keep the tests at their old PATHS
//! (`mail::tests::space_index::<name>`), so the split moves no test name and no
//! consumer's filter. Production stays one unit (`mail/space_index/`), so ADR 0113's
//! mirror has nothing to mirror here — the children are named by subject.
mod reads;
mod service;
