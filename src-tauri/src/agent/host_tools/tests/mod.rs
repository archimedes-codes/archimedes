//! Tests for the desktop's host tools (ADR 0113's Mirror rule — this tree mirrors
//! `agent/host_tools/`).
//!
//!   * [`surface`] — the specs: names, parameter blocks, the disjoint census, and
//!     the `read`/`subagent` substring ban;
//!   * [`shape`] — THE SHAPE ASSERTION (`toStage` / `note` / `artifactKeys` on the
//!     decoded value), the pin the lossy-twin rule exists to justify;
//!   * [`mapping`] — every field's VALUE against the stored row, plus the two-state
//!     `FieldPatch` fold (carried over from `storage/db/tests/seams.rs`);
//!   * [`verbs`] — verb-by-verb behaviour, refusals, and the board-call deadline;
//!   * [`tags`] — the `tag_task` verb, on its own subject-boundary child rather than
//!     four more cases in [`verbs`]; the raw-pass-through pin that the SPLIT-AND-TRIM
//!     belongs to `Db::set_task_tags` and to no caller;
//!   * [`memories`] — the `remember` verb (ADR 0148), the mirror child of
//!     `exec/memories.rs`: the write under a threaded scope, the tenant boundary at the
//!     frame, the row cap as the VERB reports it, and the tenant gate on the Chat
//!     allowlist;
//!   * [`search`] — the `specstream_search` cases, the mirror child of
//!     `exec/search.rs` (ADR 0113), with the environment guard ADR 0121's "green on
//!     CI, wrong on a developer's machine" ruling demands.
mod mapping;
mod memories;
mod search;
mod session_context;
mod session_fixture;
mod session_history;
mod shape;
mod surface;
mod tags;
mod verbs;
