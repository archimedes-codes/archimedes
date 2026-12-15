//! The lever client: Archimedes' end-to-end-encrypted sync with a lever server.
//!
//! Every record on the wire is a natural key plus a sealed JSON envelope, and
//! TWO conventions in here are irreversible because lever binds them into the
//! authenticated AAD and has no delete verb and no GC: the `record_id`
//! delimiter (§2 of ADR 0147) and the payload's `v` byte (§3). Both are
//! settled in `docs/decisions/0147-lever-client-record-identity-and-payload-schema.md`
//! before this module's first caller exists, which is not ceremony — a
//! convention changed later leaves permanent undecryptable rows.
//!
//! The import direction between the two settled modules is one-way and is
//! recorded in the ADR's Consequences: `ids` imports `RecordKind` from
//! `schema`, and `schema` never imports from `ids`. The reverse edge is a
//! module cycle, which is a compile error with no obvious fix.

// Modules are declared by the task that CREATES them, not all up front: a
// `pub mod` for a file that does not exist yet is a compile error, and two
// tasks adding lines here in one wave is a merge collision. See
// docs/decisions/0147-lever-client-record-identity-and-payload-schema.md and
// the run record.
//
// FOUR lines, and deliberately not the six this feature will end up with:
// `client`, `sync`, `settings` and `sync_loop` are declared by LATER tasks in
// LATER waves, and each of them arrives with the file it names. `sync_loop` is
// spelled that way and not `loop` because `loop` is a Rust keyword — `rustc`
// rejects `pub mod loop;` with "expected identifier, found keyword".
pub mod client;
pub mod crypto;
pub mod ids;
// THE NOTIFIER (card #115's wiring half): the `impl Notifier` over
// `LeverClient::post_notification` and the `install` that `lib.rs`'s `.setup()`
// calls. It is declared HERE because this file created it, which is the rule stated
// above — and no sibling in this wave is editing this line.
pub mod notify;
pub mod schema;
pub mod settings;
pub mod store;
pub mod sync;
pub mod sync_loop;
