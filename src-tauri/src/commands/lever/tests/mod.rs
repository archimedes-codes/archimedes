//! `commands/lever.rs`'s unit tree — the repo's `mod tests;` + `tests/` directory
//! shape (AGENTS.md: NOT a `tests.rs` sibling), split BY SUBJECT the way
//! `commands/tasks/tests/` and `commands/files/tests/` are:
//!
//!   * [`pair`] — the total-sync PAIRING entry point's tests: the pairing-code shape,
//!     the seven error kinds and their sentences, the **ownerless refusal** (no
//!     credential written), the `owner_hint`-is-the-owner-id claim, the
//!     doubled-component regression, the write-failure arm, the unregistered-pairer
//!     arm, and the production pairer's two dead-code statuses over a real socket.
//!   * [`enrol`] — the total-sync VAULT ENROLMENT command's tests: the ADR 0149 claim
//!     that **the key the command seals is the key the session store holds**, that no
//!     password / key / blob reaches disk, that the wrap seals the RANDOM key at the
//!     row's own salt and count, and the eight refusals' kinds. The command itself
//!     lives in `commands/lever/enrol.rs`, split out of the parent on ADR 0113's
//!     subject-boundary rule because the parent was at 582 of 800 code lines.
//!
//! The NOTIFIER's tests are NOT here: they are still the inline
//! `commands/lever.rs::notify_tests` block, and moving them is a size decision that
//! belongs with the file that carries them rather than with this feature.
//!
//! ⚠ `super` inside a child of this tree is `tests`, NOT `commands::lever`, so a
//! child spells the parent's items `crate::commands::lever::…` (the
//! `commands/tasks/tests/board.rs` precedent states the same rule).

mod enrol;
pub(crate) use enrol::key_slot_guard;
/// THE OS KEYRING SEAM's tests (Task 3) — opt-in save, restart restore,
/// no-overwrite, Lock/Forget, and failing-keyring graceful fallback. Split into
/// its own file because `tests/enrol.rs` was at its 1000-line hard gate.
mod keyring;
pub(crate) use keyring::keyring_guard;
pub(crate) mod pair;
/// THE REPLACE command's tests — `lever_replace_corpus`, the destructive
/// confirmation-only recovery's refusals and outcome contract.
mod replace;
/// THE TRIGGER's tests — `lever_sync_now`, the refusal the residue report calls the
/// worst UX shape available, and the plan's `done-when` driven end to end over a
/// wiremock server.
mod sync;
mod unlock;
