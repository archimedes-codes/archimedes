//! Tests for the desktop's host tools (ADR 0113's Mirror rule — this tree mirrors
//! `agent/host_tools/`).
//!
//!   * [`surface`] — the seventeen specs: names, parameter blocks, the disjoint +
//!     36-name census, and the `read`/`subagent` substring ban;
//!   * [`shape`] — THE SHAPE ASSERTION (`toStage` / `note` / `artifactKeys` on the
//!     decoded value), the pin the lossy-twin rule exists to justify;
//!   * [`mapping`] — every field's VALUE against the stored row, plus the two-state
//!     `FieldPatch` fold (carried over from `storage/db/tests/seams.rs`);
//!   * [`verbs`] — verb-by-verb behaviour, refusals, and the board-call deadline;
//!   * [`search`] — the `specstream_search` cases, the mirror child of
//!     `exec/search.rs` (ADR 0113), with the environment guard ADR 0121's "green on
//!     CI, wrong on a developer's machine" ruling demands.
mod mail;
mod mail_spaces;
mod mapping;
mod search;
mod shape;
mod support;
mod surface;
mod verbs;
