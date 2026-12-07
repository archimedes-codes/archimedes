//! `refresh.rs`'s unit tree — the repo's `mod tests;` + `tests/` directory shape
//! (AGENTS.md: NOT a `tests.rs` sibling, and the `foo.rs` + `foo/tests/` spelling
//! `agent/session/mod.rs` + `agent/session/tests/` already uses), split BY SUBJECT
//! the way `commands/tasks/tests/` and `storage/db/tests/` are.
//!
//! WHY THIS EXISTS AT ALL, and it is not a taste call: `refresh.rs` is carried by
//! its `scripts/file-size-baseline.txt` entry, and `scripts/check-file-size.sh`
//! states what that buys and what it forbids — *"grandfathered, may not grow"* (the
//! comment above `exemption_table`). The inline region had reached exactly its
//! 866-code-line baseline, and the instrument COUNTS an inline `#[cfg(test)] mod
//! tests` (ADR 0112), so the two log-locking fixes PR #257 needed for
//! `commands/tasks/tests/stages.rs`' compaction guard — 8 code lines in
//! `refresh.rs` — could not land without `bash scripts/check-file-size.sh` refusing
//! the tree. `AGENTS.md`'s size bullet allows exactly two answers to a baselined
//! file that gained code lines: justify an `--update` diff, or undo. The ledger
//! comment closes the first, so the region shrank instead.
//!
//! THE CHILDREN, named BY SUBJECT — ADR 0113's rule for a production unit that is
//! ONE file ("Where production is **one** file, the test children are named by
//! subject and there is nothing to mirror file-for-file"):
//!
//!   * [`loop_and_oauth`] — the refresher's own sleep math, its stoppability and
//!     its missing-runtime declines, the earliest-expiry targeting test, and the
//!     OAuth token-endpoint exchange pair (8 test attributes);
//!   * [`cadence`] — the budget-poller cadence subject (issue #132): the denial
//!     re-arm, the empty-provider sleep, the cancel-wakes-the-select, the backoff
//!     cap on both paths, and the denied-endpoint suppression that reads the debug
//!     log (5 test attributes). It was the section `refresh.rs` already delimited
//!     with its own `── T7's budget-poller cadence ──` banner, which is what made it
//!     able to leave whole rather than half a test.
//!
//! TEST COUNT IS NOT THE REASON: 13 attributes across two children, against
//! `docs/agents/test-counts-and-splits.md`'s ~25-unrelated-tests-per-block
//! tripwire. The driver is the code-line ratchet and nothing else — every test here
//! moved VERBATIM, and the only edits are each child's module docs and its `use`
//! block (a child's `super::*` is `tests`, not `refresh`).
#![allow(missing_docs)]

mod cadence;
mod loop_and_oauth;
