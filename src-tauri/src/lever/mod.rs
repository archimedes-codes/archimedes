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
// EIGHT lines, and each arrived with the file it names — a `pub mod` written
// before its module exists is a compile error, so no task may declare ahead of
// itself. `sync_loop` is spelled that way and not `loop` because `loop` is a Rust
// keyword — `rustc` rejects `pub mod loop;` with "expected identifier, found
// keyword".
pub mod client;
pub mod crypto;
pub mod ids;
// THE NOTIFIER (card #115's wiring half): the `impl Notifier` over
// `LeverClient::post_notification` and the `install` that `lib.rs`'s `.setup()`
// calls. It is declared HERE because this file created it, which is the rule stated
// above — and no sibling in this wave is editing this line.
pub mod notify;
// THE CONTROL PLANE's LOCAL event path (Task 2): `RemoteEventFrame`,
// `RemoteEventBus` and the `TeeEventSink` decorator that taps every session event
// onto the bus without changing the webview path. Declared here because this file
// owns the module tree; the control ROUTES live in `client/control.rs`.
pub mod remote;
pub mod schema;
pub mod settings;
pub mod store;
pub mod sync;
pub mod sync_loop;
// THE VAULT KEY'S OS-KEYRING SEAM (Task 1): `VaultKeyring`, `OsVaultKeyring`
// and the save/load/delete helpers that keep the random 32-byte WK in the OS
// credential store instead of SQLite or the device JSON. Declared here because
// this file owns the module tree.
pub mod vault_keyring;
