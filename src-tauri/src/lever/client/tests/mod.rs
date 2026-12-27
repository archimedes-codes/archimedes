//! The `client` test tree — the MIRROR of the production split, one child per
//! production sibling, same names, and [`support`] as the only fixture child that
//! mirrors nothing.
//!
//! ADR 0113's mirror rule names the FILE, not the verb, so [`http`] mirrors
//! `client/http.rs` and [`types`] mirrors `client/types.rs` — not one child per
//! route, because a route is not a file. [`support`] holds what more than one
//! child reads (the two wire constants, the device token, the four mock helpers)
//! plus the one production item that MOVED here, [`support::is_pairing_code_shaped`].
//!
//! The 32 test names are UNCHANGED by the split — a move is proven by name, not by
//! count, and the before/after `cargo test --lib lever::client -- --list` diff is
//! empty. Only the MODULE PATH moved: `lever::client::tests::<name>` became
//! `lever::client::tests::<child>::<name>`, which is what a mirror costs.
//!
//! ADOPTION ORDER, stated because it is the one thing a future edit to this tree
//! can get wrong: a test moved here must move with the SIBLING IT TESTS, not to
//! whichever child is shortest. [`types`] therefore holds the four pins that read
//! a DECLARATION or a pure function (`every_path_constant_has_no_trailing_slash`,
//! the code shape, the 429-without-`Retry-After` arm and the base-URL binding),
//! and [`http`] holds the twenty-eight that drive a route through a real socket.
//! The path-constant pin reads the constants in [`super::http`] but asserts on
//! their SPELLINGS, which is a shape question about the wire's route table and not
//! about any one request — the same reasoning that put
//! `the_task_card_view_wire_keys_are_frozen` in `storage/db/tests/rows.rs` rather
//! than in its former `board.rs` home.

mod control;
mod http;
mod snapshot;
mod support;
mod types;
