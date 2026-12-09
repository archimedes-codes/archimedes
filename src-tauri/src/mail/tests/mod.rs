//! The `mail` test tree. One child per production subject under `mail/`, plus
//! [`support`] — ADR 0113's one non-mirror child, the fixtures this tree shares.
//! Its own header states which of them meet its two-consumer admission rule and
//! which do not; it is not a claim that all of them do.
//!
//! `space_index` was ONE flat file (996 code lines, unledgered, against ADR 0112's
//! 1,000-line test gate) and is now a DIRECTORY split BY SUBJECT, which is the
//! sanctioned answer to that red — `docs/agents/test-counts-and-splits.md` names a
//! real subject split as the move the test gate exists to force, and forbids the
//! relocation dodge the gate was built to close. Its children:
//!
//!   * [`space_index::reads`] — what `SpaceIndex` READS: git-remote parsing, the
//!     snapshot's fields (including WHICH Sessions `recent_sessions` may name), and
//!     Tier-1's rule / repo+number / token-overlap matching. Covers
//!     `space_index/matcher.rs` too, reached through `SpaceIndex::match_thread_tier1`;
//!   * [`space_index::service`] — `MailService`'s wiring around that index: sync
//!     ingest, thread open, taught Space rules, and the two path-normalisation
//!     guards on `link_mail_to_space`;
//!   * [`space_index::mod`] — the `mod` declarations that make the two children
//!     `mail::tests::space_index::*`, so the test PATHS are unchanged and no test
//!     name moved.
//!
//! The production side stays ONE file (`mail/space_index/{mod,git,matcher}.rs`),
//! which ADR 0113 governs directly: "Where production is **one** file, the test
//! children are named by subject and there is nothing to mirror file-for-file",
//! citing `commands/tasks/tests/` as the precedent. `storage/db/tests/{advise,
//! advise_cost,advise_outcome}` is the same-shaped split inside a mirrored tree.
mod space_index;

mod auth;
mod resilience;
mod service;
mod support;
mod sync;
