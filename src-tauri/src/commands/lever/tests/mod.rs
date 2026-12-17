//! `commands/lever.rs`'s unit tree — the repo's `mod tests;` + `tests/` directory
//! shape (AGENTS.md: NOT a `tests.rs` sibling), split BY SUBJECT the way
//! `commands/tasks/tests/` and `commands/files/tests/` are:
//!
//!   * [`pair`] — the total-sync PAIRING entry point's tests: the pairing-code shape,
//!     the seven error kinds and their sentences, the **ownerless refusal** (no
//!     credential written), the `owner_hint`-is-the-owner-id claim, the
//!     doubled-component regression, the write-failure arm, the unregistered-pairer
//!     arm, and the production pairer's two dead-code statuses over a real socket.
//!
//! The NOTIFIER's tests are NOT here: they are still the inline
//! `commands/lever.rs::notify_tests` block, and moving them is a size decision that
//! belongs with the file that carries them rather than with this feature.
//!
//! ⚠ `super` inside a child of this tree is `tests`, NOT `commands::lever`, so a
//! child spells the parent's items `crate::commands::lever::…` (the
//! `commands/tasks/tests/board.rs` precedent states the same rule).

mod pair;
